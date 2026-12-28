package main

import (
	"context"
	"errors"
	"flag"
	"log"
	"net/http"
	"os"
	"os/signal"
	"strconv"
	"strings"
	"syscall"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/ai"
	"github.com/Vafoyev/baribr-backend/internal/alerts"
	"github.com/Vafoyev/baribr-backend/internal/billing"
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
	importLicensesOnly := flag.Bool("import-licenses", false, "copy licenses.json (LICENSE_STORE_PATH) into the PostgreSQL control tables once, then exit")
	createAdmin := flag.String("create-admin", "", "create a vendor admin panel account with this email (password from ADMIN_BOOTSTRAP_PASSWORD or stdin), then exit")
	adminRole := flag.String("admin-role", "owner", "role of the -create-admin account: owner | support | readonly")
	adminName := flag.String("admin-name", "", "display name of the -create-admin account")
	flag.Parse()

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
		pgStore, err := connectWithRetry(ctx, cfg.DatabaseURL, poolOptions(cfg))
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
	if *createAdmin != "" {
		code := runCreateAdmin(ctx, store, *createAdmin, *adminRole, *adminName, os.Stdin)
		store.Close()
		os.Exit(code)
	}
	if *importLicensesOnly {
		code := runLicenseImportOnly(ctx, cfg, store)
		store.Close()
		os.Exit(code)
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
		bot.SetShop(cfg.TelegramShopID)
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

	startLicenseControlPlane(ctx, store, licSvc)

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
	billSvc := startBilling(ctx, store, licSvc)

	api := &handlers.API{
		AI:                  aiProv,
		AIMaxImageBytes:     cfg.AIMaxImageBytes,
		AssistantEnabled:    cfg.AIAssistantEnabled,
		AssistantDailyLimit: cfg.AIAssistantDaily,
		License:             licSvc,
		Billing:             billSvc,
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
		MetricsToken:            strings.TrimSpace(os.Getenv("METRICS_TOKEN")),
		BackupStatusDir:         backupStatusDir(),
		AdminAllowedOrigins:     splitList(os.Getenv("ADMIN_ALLOWED_ORIGINS")),
		AdminAllowNoTOTP:        envTrue("ADMIN_ALLOW_NO_TOTP"),
		AdminTOTPBox:            adminTOTPBox(),
		AdminStaticDir:          strings.TrimSpace(os.Getenv("ADMIN_STATIC_DIR")),
		ExportDir:               strings.TrimSpace(os.Getenv("EXPORT_DIR")),
		ExportSigningKey:        strings.TrimSpace(os.Getenv("EXPORT_SIGNING_KEY")),
		SyncLogRetentionDays:    syncLogRetentionDays(),
	}
	if api.AdminAllowNoTOTP {
		log.Printf("ADMIN_ALLOW_NO_TOTP=true: admin panel TOTP majburiy emas (faqat sinov uchun)")
	}
	if api.AdminStaticDir != "" {
		log.Printf("Admin panel /admin/ dan beriladi: %s", api.AdminStaticDir)
	}
	switch t := api.MetricsToken; {
	case t == "":
		log.Printf("/metrics: faqat localhost (METRICS_TOKEN berilmagan)")
	case len(t) < handlers.MinMetricsTokenLen:
		log.Printf("METRICS_TOKEN juda qisqa (%d belgi, kamida %d kerak): /metrics YOPIQ", len(t), handlers.MinMetricsTokenLen)
	default:
		log.Printf("/metrics: Bearer METRICS_TOKEN bilan ochiq")
	}

	go api.RunWebJanitor(ctx)
	go api.RunAdminJanitor(ctx)
	go api.RunTelemetryJanitor(ctx)
	go api.RunExportJanitor(ctx)
	go api.RunSyncLogRetention(ctx)
	if api.ExportDir == "" {
		log.Printf("Eksport O'CHIQ: EXPORT_DIR berilmagan (egasi eksporti va sync_log arxivi ishlamaydi)")
	}
	if strings.EqualFold(strings.TrimSpace(os.Getenv("HEARTBEAT_ALERTS")), "true") {
		go api.RunHeartbeatAlerts(ctx)
	}
	// Cafe "nazorat" alerts: always running, each shop opts in with /nazorat on (PostgreSQL + Telegram only).
	if bot != nil {
		go bot.RunCafeAlerts(ctx)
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

// poolOptions maps DB_QUERY_TIMEOUT / DB_STATEMENT_TIMEOUT onto the pool ("0" in the env disables a bound).
// Row-Level Security (docs/ops/RLS-ROLLOUT.md): DB_RLS_CONTEXT=true sets app.shop_id on every shop-scoped call,
// DB_RLS_FORCE=true also FORCEs the policies on the owning role (implies the context). DB_PLATFORM_URL is an
// optional separate DSN for the cross-shop platform pool.
func poolOptions(cfg config.Config) db.PoolOptions {
	opts := db.PoolOptions{QueryTimeout: cfg.DBQueryTimeout, StatementTimeout: cfg.DBStatementTimeout,
		RLSContext: envTrue("DB_RLS_CONTEXT"), SetRLSForce: true, RLSForce: envTrue("DB_RLS_FORCE"),
		PlatformURL: strings.TrimSpace(os.Getenv("DB_PLATFORM_URL"))}
	if opts.QueryTimeout == 0 {
		opts.QueryTimeout = -1
	}
	if opts.StatementTimeout == 0 {
		opts.StatementTimeout = -1
	}
	return opts
}

// syncLogRetentionDays reads SYNC_LOG_RETENTION_DAYS (0 or unset = keep sync_log forever).
func syncLogRetentionDays() int {
	raw := strings.TrimSpace(os.Getenv("SYNC_LOG_RETENTION_DAYS"))
	if raw == "" {
		return 0
	}
	n, err := strconv.Atoi(raw)
	if err != nil || n < 0 {
		log.Printf("SYNC_LOG_RETENTION_DAYS=%q noto'g'ri: sync_log abadiy saqlanadi", raw)
		return 0
	}
	if n > 0 && n < 30 {
		log.Printf("SYNC_LOG_RETENTION_DAYS=%d juda kichik (kassa 30 kun oflayn ishlaydi): 30 ishlatiladi", n)
		n = 30
	}
	return n
}

func envTrue(name string) bool {
	return strings.EqualFold(strings.TrimSpace(os.Getenv(name)), "true")
}

// startLicenseControlPlane copies the JSON license registry into the PostgreSQL control tables when asked to
// (LICENSE_DB_IMPORT=true: once at start-up; LICENSE_DB_MIRROR=true: after every registry change). Both are off
// by default and neither changes any license decision: licenses.json stays the source of truth. A failure is
// logged and the server keeps running.
func startLicenseControlPlane(ctx context.Context, store db.Repository, licSvc *license.Service) {
	doImport, doMirror := envTrue("LICENSE_DB_IMPORT"), envTrue("LICENSE_DB_MIRROR")
	if !doImport && !doMirror {
		return
	}
	pg, ok := store.(*db.Store)
	if !ok || licSvc == nil {
		log.Printf("LICENSE_DB_IMPORT / LICENSE_DB_MIRROR e'tiborsiz qoldirildi: DATABASE_URL va LICENSE_SIGNING_KEY kerak")
		return
	}
	if doImport {
		if err := importLicenses(ctx, pg, licSvc); err != nil {
			log.Printf("Litsenziya reyestri PostgreSQL ga ko'chirilmadi (JSON reyestr ishlashda davom etadi): %v", err)
		}
	}
	if doMirror {
		licSvc.StartMirror(ctx, func(mctx context.Context, snap license.Snapshot) error {
			_, err := pg.ImportLicenseRegistry(mctx, snap, "")
			return err
		})
		log.Printf("Litsenziya reyestri PostgreSQL ga nusxalanmoqda (LICENSE_DB_MIRROR=true; manba hali ham JSON)")
	}
}

// importLicenses copies the whole registry once (idempotent; the JSON file is only read).
func importLicenses(ctx context.Context, pg *db.Store, licSvc *license.Service) error {
	snap, err := licSvc.Snapshot()
	if err != nil {
		return err
	}
	ictx, cancel := context.WithTimeout(ctx, 2*time.Minute)
	defer cancel()
	st, err := pg.ImportLicenseRegistry(ictx, snap, "system:license-import")
	if err != nil {
		return err
	}
	log.Printf("Litsenziya reyestri PostgreSQL ga ko'chirildi: %d litsenziya, %d sinov; o'zgargan: %d tenant, %d litsenziya, %d qurilma; o'tkazib yuborildi: %d",
		len(snap.Licenses), len(snap.Trials), st.Tenants, st.Licenses, st.Devices, st.Skipped)
	return nil
}

// runLicenseImportOnly implements -import-licenses: open the registry read-only (no alerts, no saves), import
// it, and report an exit code.
func runLicenseImportOnly(ctx context.Context, cfg config.Config, store db.Repository) int {
	pg, ok := store.(*db.Store)
	if !ok {
		log.Printf("-import-licenses: DATABASE_URL kerak")
		return 2
	}
	signer, err := license.NewSigner(cfg.LicenseSigningKey)
	if err != nil {
		log.Printf("-import-licenses: LICENSE_SIGNING_KEY: %v", err)
		return 2
	}
	svc, err := license.NewService(cfg.LicenseStorePath, signer, nil)
	if err != nil {
		log.Printf("-import-licenses: %s ochilmadi: %v", cfg.LicenseStorePath, err)
		return 1
	}
	if err := importLicenses(ctx, pg, svc); err != nil {
		log.Printf("-import-licenses: %v", err)
		return 1
	}
	return 0
}

// defaultBackupStatusDir is where the backup scripts (docs/ops) write their <kind>.last_success files.
const defaultBackupStatusDir = "/var/lib/baribiz/backup-status"

// backupStatusDir returns BACKUP_STATUS_DIR, or the default. "off" disables the backup metric.
func backupStatusDir() string {
	v := strings.TrimSpace(os.Getenv("BACKUP_STATUS_DIR"))
	switch {
	case v == "":
		return defaultBackupStatusDir
	case strings.EqualFold(v, "off"):
		return ""
	}
	return v
}

// startBilling builds the subscription billing service (PostgreSQL only) and starts its hourly status job.
// Suspended shops keep selling: billing only gates cloud features (402 subscription_required).
func startBilling(ctx context.Context, store db.Repository, licSvc *license.Service) *billing.Service {
	pg, ok := store.(*db.Store)
	if !ok {
		log.Printf("Obuna billing O'CHIQ: PostgreSQL kerak (DATABASE_URL)")
		return nil
	}
	bcfg := billing.ConfigFromEnv(os.Getenv)
	var lic billing.LicenseExtender
	if licSvc != nil {
		lic = licSvc
	}
	svc := billing.NewService(pg.Pool(), bcfg, lic)
	entitlements.SetCloudResolver(svc.CloudAllowed)
	go svc.Run(ctx)
	log.Printf("Obuna billing faol: grace %d kun, litsenziya sinxroni=%v, Payme=%v (test=%v), Click=%v",
		bcfg.GraceDays, bcfg.LicenseSync && licSvc != nil, bcfg.PaymeEnabled(), bcfg.PaymeTest, bcfg.ClickEnabled())
	return svc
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
func connectWithRetry(ctx context.Context, url string, opts db.PoolOptions) (*db.Store, error) {
	const attempts = 8
	delay := time.Second
	var lastErr error
	for i := 1; i <= attempts; i++ {
		st, err := db.ConnectOpts(ctx, url, opts)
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
