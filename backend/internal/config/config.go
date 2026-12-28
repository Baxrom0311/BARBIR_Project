package config

import (
	"bufio"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"
)

const DefaultPublicBaseURL = "https://pos.baribiz.uz"

type Config struct {
	Port                string
	PublicBaseURL       string
	DatabaseURL         string
	LocalStorePath      string
	UpdatesDir          string
	SyncToken           string
	TelegramBotToken    string
	TelegramOwnerChatID int64

	LicenseStorePath   string
	LicenseSigningKey  string
	LicenseAdminToken  string
	LicenseTrustProxy  bool
	LicenseEnforceSync bool

	// LegacyShopTokens keeps the stateless per-shop bz1.* tokens working (LEGACY_SHOP_TOKENS, default true).
	// Set it to false once every client runs on per-device session tokens (bd1.*).
	LegacyShopTokens bool

	// Website cabinet (cookie sessions, /api/v1/web/*).
	WebAllowedOrigins []string // WEB_ALLOWED_ORIGINS, comma separated, default https://baribiz.uz
	WebDev            bool     // WEB_DEV=1 also allows http://localhost:5173
	WebMaxShops       int      // WEB_MAX_SHOPS_PER_ACCOUNT, default 10

	// AI receipt intake (see internal/ai). No key means the feature is off (503 ai_not_configured).
	AIProvider         string
	DeepSeekAPIKey     string // never logged
	AIModel            string
	AIBaseURL          string
	AIFreeMonthlyLimit int
	AITextMonthlyLimit int // AI text calls (analytics classifier + narrative) per shop and month
	AIMaxImageBytes    int
	AIAssistantEnabled bool
	AIAssistantDaily   int // AI assistant requests per shop and day

	// TelegramShopID is the one shop the owner bot (commands, alerts, digest, heartbeat alerts) reports on
	// (TELEGRAM_SHOP_ID, default "default" = the original shop served by the global SYNC_TOKEN).
	TelegramShopID string

	// DBQueryTimeout bounds every PostgreSQL call made by the Store (DB_QUERY_TIMEOUT, Go duration, default 10s,
	// "0" disables). DBStatementTimeout is the server-side statement_timeout set on every pooled connection
	// (DB_STATEMENT_TIMEOUT, default 30s, "0" disables); it is the backstop when the client side cannot cancel.
	DBQueryTimeout     time.Duration
	DBStatementTimeout time.Duration
}

func Load() Config {
	// Load optional %LOCALAPPDATA%\BariBiz\server.env so monoblock owners can configure
	// PostgreSQL or Telegram Bot token without touching terminal env vars!
	dataDir := resolveDataDir()
	loadEnvFile(filepath.Join(dataDir, "server.env"))

	port := getEnv("PORT", "8080")
	publicBaseURL := strings.TrimRight(strings.TrimSpace(getEnv("PUBLIC_BASE_URL", DefaultPublicBaseURL)), "/")
	dbURL := os.Getenv("DATABASE_URL")
	localPath := getEnv("LOCAL_STORE_PATH", filepath.Join(dataDir, "server_sync_data.json"))
	updatesDir := getEnv("UPDATES_DIR", filepath.Join(dataDir, "updates"))
	syncToken := strings.TrimSpace(os.Getenv("SYNC_TOKEN"))
	tgToken := os.Getenv("TELEGRAM_BOT_TOKEN")

	var chatID int64
	if raw := os.Getenv("TELEGRAM_OWNER_CHAT_ID"); raw != "" {
		if parsed, err := strconv.ParseInt(raw, 10, 64); err == nil {
			chatID = parsed
		}
	}

	licensePath := getEnv("LICENSE_STORE_PATH", filepath.Join(dataDir, "licenses.json"))

	return Config{
		AIProvider:          strings.ToLower(strings.TrimSpace(getEnv("AI_PROVIDER", "deepseek"))),
		DeepSeekAPIKey:      strings.TrimSpace(os.Getenv("DEEPSEEK_API_KEY")),
		AIModel:             strings.TrimSpace(getEnv("AI_MODEL", "deepseek-flash")),
		AIBaseURL:           strings.TrimRight(strings.TrimSpace(getEnv("AI_BASE_URL", "https://api.deepseek.com")), "/"),
		AIFreeMonthlyLimit:  getEnvInt("AI_FREE_MONTHLY_LIMIT", 10, 0),
		AITextMonthlyLimit:  getEnvInt("AI_TEXT_MONTHLY_LIMIT", 100, 0),
		AIMaxImageBytes:     getEnvInt("AI_MAX_IMAGE_BYTES", 8<<20, 1),
		AIAssistantEnabled:  strings.EqualFold(strings.TrimSpace(os.Getenv("AI_ASSISTANT_ENABLED")), "true"),
		AIAssistantDaily:    getEnvInt("AI_ASSISTANT_DAILY_LIMIT", 60, 1),
		WebAllowedOrigins:   splitList(getEnv("WEB_ALLOWED_ORIGINS", "https://baribiz.uz")),
		WebDev:              os.Getenv("WEB_DEV") == "1",
		WebMaxShops:         getEnvInt("WEB_MAX_SHOPS_PER_ACCOUNT", 10, 1),
		LicenseStorePath:    licensePath,
		LicenseSigningKey:   strings.TrimSpace(os.Getenv("LICENSE_SIGNING_KEY")),
		LicenseAdminToken:   strings.TrimSpace(os.Getenv("LICENSE_ADMIN_TOKEN")),
		LicenseTrustProxy:   os.Getenv("LICENSE_TRUST_PROXY") == "true",
		LicenseEnforceSync:  os.Getenv("LICENSE_ENFORCE_SYNC") == "true",
		LegacyShopTokens:    os.Getenv("LEGACY_SHOP_TOKENS") != "false",
		Port:                port,
		PublicBaseURL:       publicBaseURL,
		DatabaseURL:         dbURL,
		LocalStorePath:      localPath,
		UpdatesDir:          updatesDir,
		SyncToken:           syncToken,
		TelegramBotToken:    tgToken,
		TelegramOwnerChatID: chatID,
		TelegramShopID:      strings.TrimSpace(getEnv("TELEGRAM_SHOP_ID", "default")),
		DBQueryTimeout:      getEnvDuration("DB_QUERY_TIMEOUT", 10*time.Second),
		DBStatementTimeout:  getEnvDuration("DB_STATEMENT_TIMEOUT", 30*time.Second),
	}
}

// InsecureDevToken is the legacy well-known default. It is rejected unless ALLOW_INSECURE_DEV=true.
const InsecureDevToken = "baribr-dev-token"

// Validate refuses to start with a missing, trivial or well-known SYNC_TOKEN.
func (c Config) Validate() error {
	if os.Getenv("ALLOW_INSECURE_DEV") == "true" {
		return nil
	}
	tok := strings.TrimSpace(c.SyncToken)
	if tok == "" || tok == InsecureDevToken {
		return fmt.Errorf("SYNC_TOKEN is not set (or is the public default); set a random secret of at least 16 characters, e.g. `openssl rand -hex 24`")
	}
	if len(tok) < 16 {
		return fmt.Errorf("SYNC_TOKEN is too short (%d chars); use at least 16", len(tok))
	}
	return nil
}

func resolveDataDir() string {
	if local := os.Getenv("LOCALAPPDATA"); local != "" {
		return filepath.Join(local, "BariBiz")
	}
	return "."
}

func loadEnvFile(path string) {
	f, err := os.Open(path)
	if err != nil {
		return
	}
	defer f.Close()
	sc := bufio.NewScanner(f)
	for sc.Scan() {
		line := strings.TrimSpace(sc.Text())
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		if k, v, ok := strings.Cut(line, "="); ok {
			k = strings.TrimSpace(k)
			v = strings.Trim(strings.TrimSpace(v), `"'`)
			if k != "" && os.Getenv(k) == "" {
				_ = os.Setenv(k, v)
			}
		}
	}
}

func getEnv(key, fallback string) string {
	if v := os.Getenv(key); v != "" {
		return v
	}
	return fallback
}

// getEnvInt reads an integer env var; unset, malformed or below min falls back to the default.
func getEnvInt(key string, fallback, min int) int {
	if raw := strings.TrimSpace(os.Getenv(key)); raw != "" {
		if n, err := strconv.Atoi(raw); err == nil && n >= min {
			return n
		}
	}
	return fallback
}

// getEnvDuration reads a Go duration ("10s", "1m"); "0" means 0 (disabled). Unset, malformed or negative
// values fall back to the default.
func getEnvDuration(key string, fallback time.Duration) time.Duration {
	if raw := strings.TrimSpace(os.Getenv(key)); raw != "" {
		if raw == "0" {
			return 0
		}
		if d, err := time.ParseDuration(raw); err == nil && d >= 0 {
			return d
		}
	}
	return fallback
}

// splitList splits a comma separated list, trimming blanks and trailing slashes.
func splitList(raw string) []string {
	var out []string
	for _, p := range strings.Split(raw, ",") {
		if p = strings.TrimRight(strings.TrimSpace(p), "/"); p != "" {
			out = append(out, p)
		}
	}
	return out
}
