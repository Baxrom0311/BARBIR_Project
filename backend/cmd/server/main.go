package main

import (
	"context"
	"errors"
	"log"
	"net/http"
	"os"
	"os/signal"
	"strings"
	"syscall"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/ai"
	"github.com/Vafoyev/baribr-backend/internal/alerts"
	"github.com/Vafoyev/baribr-backend/internal/config"
	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/entitlements"
	"github.com/Vafoyev/baribr-backend/internal/handlers"
	"github.com/Vafoyev/baribr-backend/internal/license"
	"github.com/Vafoyev/baribr-backend/internal/telegram"
	"github.com/Vafoyev/baribr-backend/internal/tenantbackup"
	"github.com/Vafoyev/baribr-backend/internal/version"
)

func main() {
	cfg := config.Load()
	if err := cfg.Validate(); err != nil {
		log.Fatalf("Server sozlamasi xato: %v", err)
	}

	log.Printf("baribiz-server %s", version.Version)

	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM)
	defer stop()

	var store db.Repository
	if cfg.DatabaseURL != "" {
		// PostgreSQL is configured: never silently fall back to the local JSON store (that would split the
		// data across two databases). Retry with backoff, then fail hard so the supervisor restarts us.
		pgStore, err := connectWithRetry(ctx, cfg.DatabaseURL)
		if err != nil {
			log.Fatalf("PostgreSQL ulanmadi (DATABASE_URL berilgan, lokal rejimga o'tilmaydi): %v", err)
		}
		store = pgStore
		log.Println("PostgreSQL ma'lumotlar bazasiga ulandi")
	} else {
		localStore, err := db.OpenLocal(cfg.LocalStorePath)
		if err != nil {
			log.Fatalf("Lokal server bazasi xatosi: %v", err)
		}
		store = localStore
		log.Printf("Lokal avtonom server bazasi ishga tushdi: %s", cfg.LocalStorePath)
	}
	defer store.Close()

	// Daily per-tenant export (PostgreSQL only; off unless TENANT_BACKUP_DIR is set).
	if pg, ok := store.(*db.Store); ok {
		if bcfg, on, err := tenantbackup.ConfigFromEnv(os.Getenv); err != nil {
			log.Printf("Tenant zaxirasi O'CHIQ (sozlama xato): %v", err)
		} else if on {
			go tenantbackup.Run(ctx, pg.Pool(), bcfg)
			log.Printf("Tenant zaxirasi yoqildi: %s, har kuni %02d:%02d, %d ta fayl saqlanadi, shifrlash=%v", bcfg.Dir, bcfg.Hour, bcfg.Minute, bcfg.Keep, bcfg.AgeRecipient != "")
		}
	}

	bot, err := telegram.New(cfg.TelegramBotToken, cfg.TelegramOwnerChatID, store)
	if err != nil {
		log.Printf("Telegram bot xatosi (server bot'siz davom etadi): %v", err)
	} else {
		bot.Start()
		defer bot.Stop()
	}

	var licSvc *license.Service
	if signer, err := license.NewSigner(cfg.LicenseSigningKey); err != nil {
		log.Printf("Litsenziya tizimi O'CHIQ: %v", err)
	} else if svc, err := license.NewService(cfg.LicenseStorePath, signer, bot.Alert); err != nil {
		log.Fatalf("Litsenziya reyestri ochilmadi (fayl buzilgan bo'lishi mumkin, sinovlar qayta boshlanmasligi uchun to'xtatildi): %v", err)
	} else {
		licSvc = svc
		if cfg.DatabaseURL == "" {
			log.Printf("Eslatma: lokal JSON rejimi bitta do'kon uchun; faqat SYNC_TOKEN qabul qilinadi (do'kon tokenlari o'chirilgan, litsenziya javobida sync_token bo'sh)")
		}
		bot.SetLicense(svc)
		log.Printf("Litsenziya tizimi faol: %s", cfg.LicenseStorePath)
	}

	if t := strings.TrimSpace(cfg.LicenseAdminToken); t != "" && len(t) < handlers.MinAdminTokenLen {
		log.Printf("LICENSE_ADMIN_TOKEN juda qisqa (%d belgi, kamida %d kerak): admin API O'CHIQ", len(t), handlers.MinAdminTokenLen)
	}
	if !cfg.LegacyShopTokens {
		log.Printf("LEGACY_SHOP_TOKENS=false: eski bz1.* do'kon tokenlari rad etiladi")
	}

	aiProv, err := ai.NewProvider(ai.Settings{Provider: cfg.AIProvider, APIKey: cfg.DeepSeekAPIKey, Model: cfg.AIModel, BaseURL: cfg.AIBaseURL})
	switch {
	case err == nil:
		log.Printf("AI chekdan kirim yoqildi: provider=%s model=%s, oyiga %d ta bepul skaner", aiProv.Name(), cfg.AIModel, cfg.AIFreeMonthlyLimit)
	case errors.Is(err, ai.ErrNotConfigured):
		aiProv = nil
		log.Printf("AI chekdan kirim O'CHIQ (DEEPSEEK_API_KEY berilmagan)")
	default:
		aiProv = nil
		log.Printf("AI chekdan kirim O'CHIQ: %v", err)
	}
	entitlements.SetAIFreeMonthlyLimit(cfg.AIFreeMonthlyLimit)
	entitlements.SetAITextCallsLimit(cfg.AITextMonthlyLimit)

	api := &handlers.API{
		AI:                  aiProv,
		AIMaxImageBytes:     cfg.AIMaxImageBytes,
		AssistantEnabled:    cfg.AIAssistantEnabled,
		AssistantDailyLimit: cfg.AIAssistantDaily,
		License:             licSvc,
		LicenseAdminToken:   cfg.LicenseAdminToken,
		LicenseTrustProxy:   cfg.LicenseTrustProxy,
		LicenseEnforceSync:  cfg.LicenseEnforceSync,

		WebAllowedOrigins:       cfg.WebAllowedOrigins,
		WebDev:                  cfg.WebDev,
		WebMaxShops:             cfg.WebMaxShops,
		DisableLegacyShopTokens: !cfg.LegacyShopTokens,
		Store:                   store,
		Bot:                     bot,
		SyncToken:               cfg.SyncToken,
		Port:                    cfg.Port,
		PublicBaseURL:           cfg.PublicBaseURL,
		UpdatesDir:              cfg.UpdatesDir,
		StartedAt:               time.Now(),
	}

	go api.RunWebJanitor(ctx)
	if strings.EqualFold(strings.TrimSpace(os.Getenv("HEARTBEAT_ALERTS")), "true") {
		go api.RunHeartbeatAlerts(ctx)
	}
	if strings.EqualFold(strings.TrimSpace(os.Getenv("ALERTS_ENGINE")), "true") {
		startAlertEngine(ctx, store, bot, licSvc)
	}
	if strings.EqualFold(strings.TrimSpace(os.Getenv("DAILY_DIGEST")), "true") && bot != nil {
		go bot.RunDailyDigest(ctx, telegram.DigestHourFromEnv(os.Getenv("DIGEST_HOUR")), telegram.DigestLocation())
	}

	srv := &http.Server{
		Addr:              os.Getenv("BIND_HOST") + ":" + cfg.Port, // BIND_HOST=127.0.0.1 behind a reverse proxy
		Handler:           api.Routes(),
		ReadHeaderTimeout: 5 * time.Second,
		ReadTimeout:       15 * time.Second,
		WriteTimeout:      15 * time.Second,
		IdleTimeout:       60 * time.Second,
	}

	go func() {
		log.Printf("Bari Biz! Cloud Sync Server listening on :%s (base_url=%s)", cfg.Port, cfg.PublicBaseURL)
		log.Printf("Mobil ilovani QR orqali ulash: %s/pair", cfg.PublicBaseURL)
		if err := srv.ListenAndServe(); err != nil && !errors.Is(err, http.ErrServerClosed) {
			log.Fatalf("HTTP server xatosi: %v", err)
		}
	}()

	<-ctx.Done()
	log.Println("Server to'xtatilmoqda...")
	shutdownCtx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	_ = srv.Shutdown(shutdownCtx)
}

// startAlertEngine starts the vendor alert engine (ALERTS_ENGINE=true, PostgreSQL only). Messages go to
// VENDOR_TELEGRAM_CHAT_ID through the existing bot token, never to the shop owner chat.
func startAlertEngine(ctx context.Context, store db.Repository, bot *telegram.Bot, licSvc *license.Service) {
	pg, ok := store.(*db.Store)
	if !ok {
		log.Printf("Vendor alertlari O'CHIQ: PostgreSQL kerak (DATABASE_URL)")
		return
	}
	acfg, err := alerts.ConfigFromEnv(os.Getenv)
	if err != nil {
		log.Printf("Vendor alertlari O'CHIQ (sozlama xato): %v", err)
		return
	}
	var send alerts.Sender
	if bot.Enabled() {
		send = bot.SendTo
	}
	var lic alerts.LicenseLookup
	if licSvc != nil {
		lic = func(shopID string) alerts.LicenseState {
			i := licSvc.ShopInfo(shopID)
			return alerts.LicenseState{State: i.State, Plan: i.Plan, EndsAt: i.EndsAt, DaysLeft: i.DaysLeft}
		}
	}
	go alerts.NewEngine(pg.Pool(), acfg, send, lic).Run(ctx)
}

// connectWithRetry tries to reach PostgreSQL with exponential backoff (1s, 2s, 4s, ... capped at 15s).
func connectWithRetry(ctx context.Context, url string) (*db.Store, error) {
	const attempts = 8
	delay := time.Second
	var lastErr error
	for i := 1; i <= attempts; i++ {
		st, err := db.Connect(ctx, url)
		if err == nil {
			return st, nil
		}
		lastErr = err
		if i == attempts {
			break
		}
		log.Printf("PostgreSQL ulanmadi (%d/%d): %v — %s dan keyin qayta uriniladi", i, attempts, err, delay)
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-time.After(delay):
		}
		if delay *= 2; delay > 15*time.Second {
			delay = 15 * time.Second
		}
	}
	return nil, lastErr
}
