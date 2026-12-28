package handlers

import (
	"compress/gzip"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"io"
	"log"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"time"
	"unicode/utf8"

	"github.com/Vafoyev/baribr-backend/internal/adminauth"
	"github.com/Vafoyev/baribr-backend/internal/ai"
	"github.com/Vafoyev/baribr-backend/internal/billing"
	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/license"
	"github.com/Vafoyev/baribr-backend/internal/metrics"
	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/Vafoyev/baribr-backend/internal/telegram"
	"github.com/Vafoyev/baribr-backend/internal/version"
)

// defaultProductsLimit is the page size of GET /products without ?limit= (old clients rely on it);
// maxProductsLimit is the largest ?limit= that is honoured (clients ask for 2000 to load a whole catalog).
const (
	defaultProductsLimit = 200
	maxProductsLimit     = 2000
)

// healthPingTimeout bounds the database ping of /health.
const healthPingTimeout = 3 * time.Second

// pushPerMinute is the per-shop token bucket of POST /sync/push (a POS pushes every ~10 s).
const pushPerMinute = 120

const maxSyncBodyBytes = 4 << 20 // 4 MB safety cap per sync request

// maxPushEvents caps the events of one push request (413 too_many_events); clients batch smaller than this.
const maxPushEvents = 500

// singleShopStore is implemented by stores that ignore the shop id (the JSON-file LocalStore).
type singleShopStore interface{ SingleShop() bool }

// multiShop reports whether per-shop tokens may be accepted: false for a single-shop store, where every shop id
// would land in the same data, so only the legacy SYNC_TOKEN (shop "default") is allowed.
func (a *API) multiShop() bool {
	if ss, ok := a.Store.(singleShopStore); ok && ss.SingleShop() {
		return false
	}
	return true
}

type API struct {
	Store         db.Repository
	Bot           *telegram.Bot
	SyncToken     string
	Port          string
	PublicBaseURL string
	UpdatesDir    string
	StartedAt     time.Time

	// AI is the receipt-reading provider (nil: POST /ai/receipt answers 503 ai_not_configured).
	AI              ai.Provider
	AIMaxImageBytes int // per image, default 8 MiB
	// AssistantEnabled (AI_ASSISTANT_ENABLED=true) switches the owner chat on; it also needs AI != nil.
	AssistantEnabled    bool
	AssistantDailyLimit int // requests per shop and day, default 60
	assistantUse        assistantCounter

	License           *license.Service
	LicenseAdminToken string
	// Billing is the subscription service (PostgreSQL only; nil: billing endpoints answer 501, webhooks 503,
	// and every shop keeps its cloud features).
	Billing           *billing.Service
	LicenseTrustProxy bool
	// LicenseEnforceSync makes /sync/push require a valid X-License-Token from desktop POS terminals.
	LicenseEnforceSync bool
	licenseLimiter     *ipLimiter
	licenseInit        sync.Once
	authFails          *failLimiter
	authInit           sync.Once
	signupSt           *signupState
	signupInit         sync.Once
	deviceSt           *deviceState // onboarding code limiters (device_codes.go)
	deviceInit         sync.Once

	// DisableLegacyShopTokens turns the stateless bz1.* shop tokens off (LEGACY_SHOP_TOKENS=false). The default
	// (false here) keeps them working so old POS / phone builds are not locked out.
	DisableLegacyShopTokens bool

	// Website cabinet (see web.go). WebAllowedOrigins defaults to https://baribiz.uz; WebDev also allows
	// http://localhost:5173; WebMaxShops caps shops per account (default 10).
	WebAllowedOrigins []string
	WebDev            bool
	WebMaxShops       int
	webNow            func() time.Time // injectable clock (tests)

	// Analytics ("Tahlil"): in-memory result cache per (shop, window), 15 minutes by default (see analytics.go).
	analyticsMu    sync.Mutex
	analyticsCache map[string]*analyticsEntry
	analyticsTTL   time.Duration
	analyticsNow   func() time.Time // injectable clock (tests)
	webShopMu      sync.Mutex

	hashSem    chan struct{} // bounds simultaneous argon2 operations
	hashInit   sync.Once
	hashWait   time.Duration // max wait for an argon2 slot (default 1s); tests shorten it
	verifyHook func(password, hash string) bool

	shopCheckTTL time.Duration // 0 = shopUsableTTL, <0 = no caching (tests)
	shopMu       sync.Mutex
	shopCache    map[string]shopCacheEntry
	touchMu      sync.Mutex
	touched      map[string]time.Time
	legacyMu     sync.Mutex
	legacySeen   map[string]time.Time

	// Public QR menu (qrmenu.go): rendered-page cache and the per-IP miss limiter.
	qrMenuInit sync.Once
	qrMenu     *qrMenuCache

	// Prometheus metrics (see metrics.go). Metrics nil: one is created on first use. MetricsToken
	// (METRICS_TOKEN) opens GET /metrics to Bearer callers; without it only direct loopback requests get it.
	// BackupStatusDir (BACKUP_STATUS_DIR) holds the <kind>.last_success files written by the backup scripts.
	Metrics         *metrics.Registry
	MetricsToken    string
	BackupStatusDir string
	metricsInit     sync.Once

	// Vendor admin panel (admin_auth.go). AdminAllowedOrigins (ADMIN_ALLOWED_ORIGINS, default
	// https://admin.baribiz.uz) are the panel origins allowed to change state with a session cookie;
	// AdminAllowNoTOTP (ADMIN_ALLOW_NO_TOTP=true) lets admins without TOTP use the API; AdminTOTPBox seals TOTP
	// secrets (ADMIN_TOTP_KEY); AdminStaticDir (ADMIN_STATIC_DIR) serves the built panel at /admin/.
	AdminAllowedOrigins []string
	AdminAllowNoTOTP    bool
	AdminTOTPBox        *adminauth.SecretBox
	AdminStaticDir      string
	adminState
	// Data lifecycle (lifecycle.go). ExportDir (EXPORT_DIR) is the export store: owner export ZIPs and the
	// sync_log retention archive; empty disables both. ExportSigningKey (EXPORT_SIGNING_KEY) signs the
	// short-lived download links (empty: a random per-process key, links then end with a restart).
	// SyncLogRetentionDays (SYNC_LOG_RETENTION_DAYS, 0 = keep forever) enables the sync_log janitor.
	ExportDir            string
	ExportSigningKey     string
	SyncLogRetentionDays int
	exportInit           sync.Once
	exportKey            []byte
	exportSem            chan struct{}
	exportNow            func() time.Time // injectable clock (tests)
}

func (a *API) Routes() http.Handler {
	if a.StartedAt.IsZero() {
		a.StartedAt = time.Now()
	}
	a.initLicenseLimiter()
	mux := http.NewServeMux()
	a.registerRoutes(func(pattern string, h func(http.ResponseWriter, *http.Request)) {
		mux.HandleFunc(pattern, withRoute(pattern, h))
	})
	// Operator endpoint, outside registerRoutes on purpose: it is not part of the public API (openapi.yaml).
	mux.HandleFunc("GET /metrics", withRoute("GET /metrics", a.handleMetrics))
	// Built admin panel (ADMIN_STATIC_DIR, optional): a static file server with SPA fallback at /admin/.
	if a.AdminStaticDir != "" {
		mux.HandleFunc("GET /admin", withRoute("GET /admin", a.handleAdminRedirect))
		mux.HandleFunc("GET /admin/", withRoute("GET /admin/", a.handleAdminStatic))
	}
	return a.metricsMiddleware(a.recoverMiddleware(securityHeaders(a.corsMiddleware(a.gzipMiddleware(mux)))))
}

// registerRoutes registers every route through handle (the real mux, or a collector in tests).
func (a *API) registerRoutes(handle func(pattern string, h func(http.ResponseWriter, *http.Request))) {
	mux := struct {
		HandleFunc func(string, func(http.ResponseWriter, *http.Request))
	}{handle}
	mux.HandleFunc("GET /{$}", a.handleRoot)
	mux.HandleFunc("GET /health", a.handleHealth)
	mux.HandleFunc("GET /pair", a.handlePairingPage)
	mux.HandleFunc("GET /menu/{token}", a.handleQRMenu)
	mux.HandleFunc("POST /menu/{token}/call", a.handleQRCall)
	mux.HandleFunc("GET /api/v1/pairing", a.requireAuth(a.handlePairingJSON))
	mux.HandleFunc("POST /api/v1/sync/push", a.requireAuth(a.handleSyncPush))
	mux.HandleFunc("GET /api/v1/sync/pull", a.requireAuth(a.handleSyncPull))
	mux.HandleFunc("GET /api/v1/devices", a.requireAuth(a.handleListDevices))
	mux.HandleFunc("POST /api/v1/devices/kassa-no", a.requireAuth(a.handleKassaNo))
	mux.HandleFunc("POST /api/v1/heartbeat", a.requireAuth(a.handleHeartbeat))
	mux.HandleFunc("POST /api/v1/devices/diagnostics", a.requireAuth(a.handleDiagnosticsUpload))
	mux.HandleFunc("POST /api/v1/devices/{id}/diagnostics", a.requireAuth(a.handleRequestDiagnostics))
	mux.HandleFunc("GET /api/v1/devices/{id}/diagnostics", a.requireAuth(a.handleListDiagnostics))
	mux.HandleFunc("GET /api/v1/reports/today", a.requireAuth(a.handleReportToday))
	mux.HandleFunc("GET /api/v1/reports/reorder", a.requireAuth(a.handleReportReorder))
	mux.HandleFunc("GET /api/v1/reports/forecast", a.requireAuth(a.handleReportForecast))
	mux.HandleFunc("GET /api/v1/sessions", a.requireAuth(a.handleListSessions))
	mux.HandleFunc("DELETE /api/v1/sessions/{id}", a.requireAuth(a.handleRevokeSession))
	mux.HandleFunc("POST /api/v1/sessions/revoke-others", a.requireAuth(a.handleRevokeOtherSessions))
	mux.HandleFunc("GET /api/v1/restore/snapshot", a.requireAuth(a.handleRestoreSnapshot))
	mux.HandleFunc("POST /api/v1/telemetry/crash", a.requireAuth(a.handleTelemetryCrash))
	mux.HandleFunc("GET /api/v1/telemetry/crashes", a.requireAuth(a.handleListCrashReports))
	mux.HandleFunc("GET /api/v1/updates/latest", a.requireAuth(a.handleLatestUpdate))
	mux.HandleFunc("GET /api/v1/updates/download/{filename}", a.requireAuth(a.handleDownloadUpdate))
	mux.HandleFunc("GET /api/v1/dashboard/today", a.requireAuth(a.handleTodaySummary))
	mux.HandleFunc("GET /api/v1/dashboard/low-stock", a.requireAuth(a.handleLowStock))
	mux.HandleFunc("GET /api/v1/dashboard/debts", a.requireAuth(a.handleDebts))
	mux.HandleFunc("GET /api/v1/dashboard/stats", a.requireAuth(a.handleStats))
	mux.HandleFunc("GET /api/v1/products", a.requireAuth(a.handleSearchProducts))
	mux.HandleFunc("POST /api/v1/products", a.requireAuth(a.handleUpsertProduct))
	mux.HandleFunc("GET /api/v1/movements", a.requireAuth(a.handleListMovements))
	mux.HandleFunc("POST /api/v1/ai/receipt", a.requireAuth(a.handleAIReceipt))
	mux.HandleFunc("GET /api/v1/ai/usage", a.requireAuth(a.handleAIUsage))
	mux.HandleFunc("GET /api/v1/ai/assistant/status", a.requireAuth(a.handleAssistantStatus))
	mux.HandleFunc("POST /api/v1/ai/assistant", a.requireAuth(a.handleAssistant))
	mux.HandleFunc("GET /api/v1/analytics/products", a.requireAuth(a.handleAnalyticsProducts))
	mux.HandleFunc("GET /api/v1/analytics/products/{id}", a.requireAuth(a.handleAnalyticsProduct))
	mux.HandleFunc("GET /api/v1/analytics/insights", a.requireAuth(a.handleAnalyticsInsights))
	mux.HandleFunc("GET /api/v1/analytics/whatif", a.requireAuth(a.handleAnalyticsWhatIf))
	mux.HandleFunc("GET /api/v1/shifts", a.requireAuth(a.handleListShifts))
	mux.HandleFunc("GET /api/v1/shifts/summary", a.requireAuth(a.handleShiftsSummary))
	mux.HandleFunc("GET /api/v1/shifts/{id}", a.requireAuth(a.handleGetShift))
	mux.HandleFunc("POST /api/v1/shifts/{id}/accept", a.requireAuth(a.handleAcceptShift))
	mux.HandleFunc("GET /api/v1/shop/features", a.requireAuth(a.handleGetShopFeatures))
	mux.HandleFunc("PUT /api/v1/shop/features", a.requireAuth(a.handlePutShopFeatures))
	mux.HandleFunc("GET /api/v1/shop/modules", a.requireAuth(a.handleGetShopModules))
	mux.HandleFunc("PUT /api/v1/shop/modules", a.requireAuth(a.handlePutShopModules))
	mux.HandleFunc("GET /api/v1/price-lists", a.requireAuth(a.handleListPriceLists))
	mux.HandleFunc("GET /api/v1/price-lists/{id}/prices", a.requireAuth(a.handleListProductPrices))
	mux.HandleFunc("GET /api/v1/cafe/stats", a.requireAuth(a.handleCafeStats))
	mux.HandleFunc("GET /api/v1/loyalty/{phone}", a.requireAuth(a.handleLoyaltyBalance))
	mux.HandleFunc("GET /api/v1/cafe/calls", a.requireAuth(a.handleQRCallsList))
	mux.HandleFunc("POST /api/v1/cafe/calls/ack", a.requireAuth(a.handleQRCallsAck))

	// Licensing: public (the POS has no token before activation) but IP rate-limited; admin needs LICENSE_ADMIN_TOKEN.
	mux.HandleFunc("POST /api/v1/license/trial", a.handleLicenseTrial)
	mux.HandleFunc("POST /api/v1/license/activate", a.handleLicenseActivate)
	mux.HandleFunc("POST /api/v1/license/refresh", a.handleLicenseRefresh)
	// Vendor admin API: LICENSE_ADMIN_TOKEN (Bearer, acts as owner) or an admin session cookie (admin_auth.go).
	// adminGate(min role, audit action, needs license registry, handler); state-changing calls are audited.
	const ro, sup, own = db.AdminRoleReadonly, db.AdminRoleSupport, db.AdminRoleOwner
	mux.HandleFunc("POST /api/v1/admin/licenses", a.adminGate(own, "license.create", true, a.handleAdminCreateLicense))
	mux.HandleFunc("GET /api/v1/admin/licenses", a.adminGate(ro, "", true, a.handleAdminListLicenses))
	mux.HandleFunc("POST /api/v1/admin/licenses/{key}/revoke", a.adminGate(own, "license.revoke", true, a.handleAdminRevokeLicense))
	mux.HandleFunc("POST /api/v1/admin/licenses/{key}/extend", a.adminGate(sup, "license.extend", true, a.handleAdminExtendLicense))
	mux.HandleFunc("POST /api/v1/admin/licenses/{key}/profile", a.adminGate(own, "license.profile", true, a.handleAdminSetProfile))
	mux.HandleFunc("POST /api/v1/admin/licenses/{key}/release", a.adminGate(sup, "license.release", true, a.handleAdminReleaseDevices))
	// Vendor view of any shop's kassas: latest telemetry and remote diagnostics.
	mux.HandleFunc("GET /api/v1/admin/shops/{shop}/devices", a.adminGate(ro, "", true, a.adminShopScope(a.handleListDevices)))
	mux.HandleFunc("POST /api/v1/admin/shops/{shop}/devices/{id}/diagnostics", a.adminGate(sup, "device.diagnostics_request", true, a.adminShopScope(a.handleRequestDiagnostics)))
	mux.HandleFunc("GET /api/v1/admin/shops/{shop}/devices/{id}/diagnostics", a.adminGate(ro, "", true, a.adminShopScope(a.handleListDiagnostics)))
	// Vendor view / change of any shop's business type and modules.
	mux.HandleFunc("GET /api/v1/admin/shops/{shop}/modules", a.adminGate(ro, "", true, a.adminShopScope(a.handleGetShopModules)))
	mux.HandleFunc("PUT /api/v1/admin/shops/{shop}/modules", a.adminGate(sup, "shop.modules_update", true, a.adminShopScope(a.handleAdminPutShopModules)))
	// Vendor alerts and fleet view (PostgreSQL only; the license registry is not needed).
	mux.HandleFunc("GET /api/v1/admin/alerts", a.adminGate(ro, "", false, a.handleAdminAlerts))
	mux.HandleFunc("POST /api/v1/admin/alerts/{id}/ack", a.adminGate(sup, "alert.ack", false, a.handleAdminAckAlert))
	mux.HandleFunc("GET /api/v1/admin/fleet", a.adminGate(ro, "", false, a.handleAdminFleet))
	// Admin panel: customers (tenants), audit log, admin accounts.
	mux.HandleFunc("GET /api/v1/admin/tenants", a.adminGate(ro, "", false, a.handleAdminTenants))
	mux.HandleFunc("GET /api/v1/admin/tenants/{shop}", a.adminGate(ro, "", false, a.adminShopScope(a.handleAdminTenant)))
	mux.HandleFunc("PATCH /api/v1/admin/tenants/{shop}", a.adminGate(sup, "tenant.update", false, a.adminShopScope(a.handleAdminPatchTenant)))
	mux.HandleFunc("GET /api/v1/admin/audit", a.adminGate(ro, "", false, a.handleAdminAudit))
	mux.HandleFunc("GET /api/v1/admin/users", a.adminGate(own, "", false, a.handleAdminListUsers))
	mux.HandleFunc("POST /api/v1/admin/users", a.adminGate(own, "admin_user.create", false, a.handleAdminCreateUser))
	mux.HandleFunc("PATCH /api/v1/admin/users/{id}", a.adminGate(own, "admin_user.update", false, a.handleAdminUpdateUser))
	// Admin panel sign-in (session cookie; rate limited; TOTP per RFC 6238).
	mux.HandleFunc("POST /api/v1/admin/auth/login", a.handleAdminLogin)
	mux.HandleFunc("POST /api/v1/admin/auth/logout", a.handleAdminLogout)
	mux.HandleFunc("GET /api/v1/admin/auth/me", a.handleAdminMe)
	mux.HandleFunc("POST /api/v1/admin/auth/totp/setup", a.handleAdminTOTPSetup)
	mux.HandleFunc("POST /api/v1/admin/auth/totp/verify", a.handleAdminTOTPVerify)
	// Tenant deletion (lifecycle.go): request -> 30-day window -> purge, every step in admin_audit_log (written in
	// the store transaction; the gate audits refused calls).
	mux.HandleFunc("POST /api/v1/admin/tenants/{shop}/deletion", a.adminGate(sup, "tenant.deletion_request", false, a.handleAdminTenantDeletionRequest))
	mux.HandleFunc("DELETE /api/v1/admin/tenants/{shop}/deletion", a.adminGate(sup, "tenant.deletion_cancel", false, a.handleAdminTenantDeletionCancel))
	mux.HandleFunc("POST /api/v1/admin/tenants/{shop}/purge", a.adminGate(own, "tenant.purge", false, a.handleAdminTenantPurge))

	// Accounts (phone+password, PostgreSQL only). Register needs a shop sync token; login is public.
	mux.HandleFunc("POST /api/v1/auth/register", a.handleAuthRegister)
	mux.HandleFunc("POST /api/v1/auth/login", a.handleAuthLogin)
	mux.HandleFunc("POST /api/v1/auth/signup", a.handleAuthSignup)
	mux.HandleFunc("POST /api/v1/auth/logout", a.requireAuth(a.handleLogout))
	mux.HandleFunc("POST /api/v1/auth/link/offer", a.requireAuth(a.handleLinkOffer))
	mux.HandleFunc("POST /api/v1/auth/link/claim", a.handleLinkClaim)
	mux.HandleFunc("POST /api/v1/auth/qr/start", a.handleQRStart)
	mux.HandleFunc("POST /api/v1/auth/qr/status", a.handleQRStatus)
	mux.HandleFunc("GET /api/v1/auth/qr/info", a.requireAuth(a.handleQRInfo))
	mux.HandleFunc("POST /api/v1/auth/qr/approve", a.requireAuth(a.handleQRApprove))
	// Device onboarding (device_codes.go): public, rate limited; the website approves (web/device-codes/*).
	mux.HandleFunc("POST /api/v1/device/codes", a.handleDeviceCodeStart)
	mux.HandleFunc("POST /api/v1/device/token", a.handleDeviceCodePoll)

	// API docs (public, no auth): OpenAPI spec, Redoc page and its vendored script.
	mux.HandleFunc("GET /api/v1/openapi.yaml", a.handleOpenAPISpec)
	a.registerWebRoutes(mux.HandleFunc)
	a.registerBillingRoutes(mux.HandleFunc)

	mux.HandleFunc("GET /api/docs", a.handleDocsPage)
	mux.HandleFunc("GET /api/docs/redoc.js", a.handleRedocJS)
}

func (a *API) corsMiddleware(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		// The website API is same-origin only (cookie auth): no CORS headers at all, never a wildcard.
		if strings.HasPrefix(r.URL.Path, "/api/v1/web/") {
			next.ServeHTTP(w, r)
			return
		}
		w.Header().Set("Access-Control-Allow-Origin", "*")
		w.Header().Set("Access-Control-Allow-Methods", "GET, POST, PUT, DELETE, OPTIONS")
		w.Header().Set("Access-Control-Allow-Headers", "Authorization, Content-Type, X-Device-ID, X-Kassa-No, X-App-Version, X-License-Token, X-Device-Fingerprint")
		if r.Method == http.MethodOptions {
			w.WriteHeader(http.StatusNoContent)
			return
		}
		next.ServeHTTP(w, r)
	})
}

func (a *API) recoverMiddleware(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		start := time.Now()
		defer func() {
			if rec := recover(); rec != nil {
				log.Printf("[PANIC] %s %s: %v", r.Method, logPath(r.URL.Path), rec)
				writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
			}
		}()
		next.ServeHTTP(w, r)
		if r.URL.Path != "/health" {
			log.Printf("%s %s (%s)", r.Method, logPath(r.URL.Path), time.Since(start).Round(time.Microsecond))
		}
	})
}

type gzipResponseWriter struct {
	http.ResponseWriter
	gz          *gzip.Writer
	wroteHeader bool
	bypass      bool
}

// Unwrap lets http.NewResponseController reach the real connection (per-request deadlines).
func (g *gzipResponseWriter) Unwrap() http.ResponseWriter { return g.ResponseWriter }

func (g *gzipResponseWriter) WriteHeader(status int) {
	if g.wroteHeader {
		return
	}
	g.wroteHeader = true
	// Never wrap bodyless responses (204 No Content, 304 Not Modified, 1xx) in gzip
	if status == http.StatusNoContent || status == http.StatusNotModified || (status >= 100 && status < 200) {
		g.bypass = true
		g.Header().Del("Content-Encoding")
		g.ResponseWriter.WriteHeader(status)
		return
	}
	g.Header().Set("Content-Encoding", "gzip")
	g.Header().Add("Vary", "Accept-Encoding")
	g.Header().Del("Content-Length")
	g.ResponseWriter.WriteHeader(status)
}

func (g *gzipResponseWriter) Write(b []byte) (int, error) {
	if !g.wroteHeader {
		g.WriteHeader(http.StatusOK)
	}
	if g.bypass {
		return g.ResponseWriter.Write(b)
	}
	if g.gz == nil {
		g.gz = gzip.NewWriter(g.ResponseWriter)
	}
	return g.gz.Write(b)
}

func (g *gzipResponseWriter) Close() {
	if g.gz != nil {
		_ = g.gz.Close()
	}
}

func (a *API) gzipMiddleware(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		// Transparently decompress gzip-encoded sync payloads from POS terminals
		if strings.EqualFold(r.Header.Get("Content-Encoding"), "gzip") {
			gzr, err := gzip.NewReader(r.Body)
			if err != nil {
				writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid gzip body"})
				return
			}
			defer gzr.Close()
			// Cap the DECOMPRESSED size too (gzip-bomb protection)
			r.Body = http.MaxBytesReader(w, gzr, maxSyncBodyBytes)
		}

		// Do NOT gzip binary OTA executable downloads (preserves Content-Length, Range, and SHA-256 stream speed)
		if strings.HasPrefix(r.URL.Path, "/api/v1/updates/download/") {
			next.ServeHTTP(w, r)
			return
		}

		// Compress JSON/HTML responses when client supports gzip
		if strings.Contains(r.Header.Get("Accept-Encoding"), "gzip") {
			grw := &gzipResponseWriter{ResponseWriter: w}
			defer grw.Close()
			next.ServeHTTP(grw, r)
			return
		}
		next.ServeHTTP(w, r)
	})
}

// bearer extracts the Bearer token of a request.
func bearer(r *http.Request) string {
	return strings.TrimSpace(strings.TrimPrefix(r.Header.Get("Authorization"), "Bearer "))
}

func (a *API) handleHealth(w http.ResponseWriter, r *http.Request) {
	engine := "none"
	dbStatus := "ok"
	status := http.StatusOK
	if a.Store != nil {
		engine = a.Store.EngineName()
		ctx, cancel := context.WithTimeout(r.Context(), healthPingTimeout)
		err := a.Store.Ping(ctx)
		cancel()
		if err != nil {
			// A server that cannot reach its database is not healthy: load balancers and the deploy
			// script must see a 5xx, not a green "ok".
			dbStatus = "down"
			status = http.StatusServiceUnavailable
		}
	}
	overall := "ok"
	if status != http.StatusOK {
		overall = "degraded"
	}
	body := map[string]any{
		"status":     overall,
		"service":    "baribiz-server",
		"version":    version.Version,
		"storage":    engine,
		"db_status":  dbStatus,
		"uptime_sec": int64(time.Since(a.StartedAt).Seconds()),
	}
	if status == http.StatusOK {
		if epoch := a.writeDataEpoch(r.Context(), w); epoch != "" {
			body["data_epoch"] = epoch
		}
	}
	writeJSON(w, status, body)
}

// dataEpochHeader carries the server data epoch on /health and /sync/push replies (same value as data_epoch).
const dataEpochHeader = "X-Data-Epoch"

// epochStore is implemented by stores that keep a server data epoch (PostgreSQL: table server_epoch).
type epochStore interface {
	DataEpoch(ctx context.Context) (string, error)
}

// writeDataEpoch reads the server data epoch, sets the X-Data-Epoch header and returns the value. It returns ""
// (and sets nothing) when the store has no epoch or it cannot be read: a kassa then simply keeps the epoch it
// knows, so an unreadable epoch never triggers a re-send.
func (a *API) writeDataEpoch(ctx context.Context, w http.ResponseWriter) string {
	es, ok := a.Store.(epochStore)
	if !ok {
		return ""
	}
	ectx, cancel := context.WithTimeout(ctx, healthPingTimeout)
	defer cancel()
	epoch, err := es.DataEpoch(ectx)
	if err != nil {
		log.Printf("[sync] data epoch not readable: %v", err)
		return ""
	}
	if epoch != "" {
		w.Header().Set(dataEpochHeader, epoch)
	}
	return epoch
}

func (a *API) handleSyncPush(w http.ResponseWriter, r *http.Request) {
	if ok, wait := a.signup().push.take("s:"+db.ShopFrom(r.Context()), pushPerMinute); !ok {
		tooManyRequests(w, wait)
		return
	}
	if !a.checkLicenseForSync(w, r) {
		return
	}
	r.Body = http.MaxBytesReader(w, r.Body, maxSyncBodyBytes)
	var req models.SyncPushRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid json payload"})
		return
	}
	if len(req.Events) > maxPushEvents {
		writeJSON(w, http.StatusRequestEntityTooLarge, map[string]string{"error": "too_many_events"})
		return
	}

	deviceID := strings.TrimSpace(r.Header.Get("X-Device-ID"))
	if deviceID == "" {
		deviceID = strings.TrimSpace(req.DeviceID)
	}
	if !a.touchDevice(w, r, deviceID) {
		return
	}

	if len(req.Events) == 0 {
		writeJSON(w, http.StatusOK, models.SyncPushResponse{
			AcceptedIDs: []string{},
			Processed:   0,
			DataEpoch:   a.writeDataEpoch(r.Context(), w),
		})
		return
	}

	if deviceID == "" {
		deviceID = "unknown-terminal"
	}

	effects, err := a.Store.ProcessSyncBatch(r.Context(), deviceID, req.Events)
	if err != nil {
		a.metricsRegistry().AddSyncEvents("failed", len(req.Events))
		if writeBusy(w, err) {
			return
		}
		log.Printf("[sync] ProcessSyncBatch device=%s failed: %v", deviceID, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "sync processing failed"})
		return
	}

	if len(effects.RejectedIDs) > 0 {
		a.recordSyncRejections(r.Context(), deviceID, len(effects.RejectedIDs))
	}

	// Fire real-time Telegram alerts asynchronously without blocking POS HTTP response.
	// The bot serves the owner of its one configured shop (TELEGRAM_SHOP_ID): other shops' events never reach that chat.
	if a.Bot != nil && db.ShopFrom(r.Context()) == a.Bot.Shop() && (len(effects.Intakes) > 0 || len(effects.LowStock) > 0 || len(effects.ClosedShift) > 0 || len(effects.InventoryAudits) > 0) {
		go func() {
			for _, rec := range effects.Intakes {
				a.Bot.NotifyIntake(rec)
			}
			for _, p := range effects.LowStock {
				a.Bot.NotifyLowStock(p)
			}
			for _, sh := range effects.ClosedShift {
				a.Bot.NotifyShiftClosed(sh)
			}
			for _, audit := range effects.InventoryAudits {
				a.Bot.NotifyInventoryAudit(audit)
			}
		}()
	}

	a.metricsRegistry().AddSyncEvents("accepted", len(effects.AcceptedIDs))
	a.metricsRegistry().AddSyncEvents("rejected", len(effects.RejectedIDs))

	writeJSON(w, http.StatusOK, models.SyncPushResponse{
		AcceptedIDs: effects.AcceptedIDs,
		RejectedIDs: effects.RejectedIDs,
		Processed:   len(effects.AcceptedIDs),
		DataEpoch:   a.writeDataEpoch(r.Context(), w),
	})
}

const maxDeviceIDLen = 128

// writeStoreError answers a failed Store call: the well-known errors via writeBusy, anything else as 500 msg.
func writeStoreError(w http.ResponseWriter, err error, msg string) {
	if writeBusy(w, err) {
		return
	}
	writeJSON(w, http.StatusInternalServerError, map[string]string{"error": msg})
}

// writeBusy answers the Store's well-known errors: 503 {"error":"busy"} when a per-shop lock could not be taken
// in time, 500 {"error":"shop_context_missing"} when a shop-scoped call reached the Store without a shop
// (a server bug: the Store refused to run it, so no shop's data was read or written).
func writeBusy(w http.ResponseWriter, err error) bool {
	if errors.Is(err, db.ErrShopContextMissing) {
		log.Printf("[tenant] shop-scoped store call without shop context")
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "shop_context_missing"})
		return true
	}
	if !errors.Is(err, db.ErrBusy) {
		return false
	}
	w.Header().Set("Retry-After", "2")
	writeJSON(w, http.StatusServiceUnavailable, map[string]string{"error": "busy"})
	return true
}

// validDeviceID rejects empty, oversized, invalid-UTF-8 or control-character ids (PostgreSQL would refuse
// such text, which must surface as 400, never as a 500).
func validDeviceID(id string) bool {
	if id == "" || len(id) > maxDeviceIDLen || !utf8.ValidString(id) {
		return false
	}
	for _, c := range id {
		if c < 0x20 || c == 0x7f {
			return false
		}
	}
	return true
}

// touchDevice records the caller in the shop's device registry (X-Kassa-No / X-App-Version are optional and
// ignored when malformed). It answers 400 / 409 itself and returns false when the request must stop.
// An empty id (legacy clients that send no device id) is simply not registered. Registry storage errors are
// logged only: they must never block selling.
func (a *API) touchDevice(w http.ResponseWriter, r *http.Request, deviceID string) bool {
	if deviceID == "" || a.Store == nil {
		return true
	}
	if !validDeviceID(deviceID) {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_device_id"})
		return false
	}
	d := models.Device{DeviceID: deviceID}
	if n, err := strconv.Atoi(strings.TrimSpace(r.Header.Get("X-Kassa-No"))); err == nil && n >= 1 && n <= 999 {
		d.KassaNo = n
	}
	if v := strings.TrimSpace(r.Header.Get("X-App-Version")); v != "" && len(v) <= 32 && validDeviceID(v) && utf8.ValidString(v) {
		d.AppVersion = v
	}
	if err := a.Store.TouchDevice(r.Context(), d); err != nil {
		if errors.Is(err, db.ErrTooManyDevices) {
			writeJSON(w, http.StatusConflict, map[string]string{"error": "too_many_devices"})
			return false
		}
		if writeBusy(w, err) {
			return false
		}
		log.Printf("[devices] touch %s failed: %v", deviceID, err)
	}
	return true
}

// handleSyncPull serves protocol v2 pull: events other devices of the same shop pushed after the cursor.
func (a *API) handleSyncPull(w http.ResponseWriter, r *http.Request) {
	deviceID := strings.TrimSpace(r.Header.Get("X-Device-ID"))
	if deviceID == "" {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "device_id_required"})
		return
	}
	if !validDeviceID(deviceID) {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_device_id"})
		return
	}
	if !a.checkLicenseForSync(w, r) {
		return
	}
	if !a.touchDevice(w, r, deviceID) {
		return
	}
	q := r.URL.Query()
	var cursor int64
	if raw := strings.TrimSpace(q.Get("cursor")); raw != "" {
		c, err := strconv.ParseInt(raw, 10, 64)
		if err != nil || c < 0 {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_cursor"})
			return
		}
		cursor = c
	}
	limit := 0 // store default (200); values above 500 are clamped
	if raw := strings.TrimSpace(q.Get("limit")); raw != "" {
		n, err := strconv.Atoi(raw)
		if err != nil {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_limit"})
			return
		}
		limit = n
	}
	var resp *models.PullResponse
	var err error
	// include_self=1|true: also return the caller's own events (restore of a reinstalled kassa). Default: off.
	includeSelf := false
	switch strings.ToLower(strings.TrimSpace(q.Get("include_self"))) {
	case "1", "true":
		includeSelf = true
	}
	if sp, can := a.Store.(db.SelfPuller); includeSelf && can {
		resp, err = sp.PullEventsOpts(r.Context(), deviceID, cursor, limit, true)
	} else {
		resp, err = a.Store.PullEvents(r.Context(), deviceID, cursor, limit)
	}
	if err != nil {
		log.Printf("[sync] pull device=%s failed: %v", deviceID, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "sync processing failed"})
		return
	}
	writeJSON(w, http.StatusOK, resp)
}

func (a *API) handleListDevices(w http.ResponseWriter, r *http.Request) {
	list, err := a.Store.ListDevices(r.Context())
	if err != nil {
		writeStoreError(w, err, "internal server error")
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"devices": list})
}

func (a *API) handleTodaySummary(w http.ResponseWriter, r *http.Request) {
	sum, err := a.Store.GetTodaySummary(r.Context())
	if err != nil {
		writeStoreError(w, err, "internal server error")
		return
	}
	writeJSON(w, http.StatusOK, sum)
}

func (a *API) handleLowStock(w http.ResponseWriter, r *http.Request) {
	items, err := a.Store.GetLowStockProducts(r.Context())
	if err != nil {
		writeStoreError(w, err, "internal server error")
		return
	}
	writeJSON(w, http.StatusOK, items)
}

func (a *API) handleDebts(w http.ResponseWriter, r *http.Request) {
	debts, err := a.Store.GetDebtSummary(r.Context())
	if err != nil {
		writeStoreError(w, err, "internal server error")
		return
	}
	writeJSON(w, http.StatusOK, debts)
}

func (a *API) handleStats(w http.ResponseWriter, r *http.Request) {
	stats, err := a.Store.GetServerStats(r.Context())
	if err != nil {
		writeStoreError(w, err, "internal server error")
		return
	}
	writeJSON(w, http.StatusOK, stats)
}

func (a *API) handleSearchProducts(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query().Get("q")
	limit := defaultProductsLimit
	if raw := strings.TrimSpace(r.URL.Query().Get("limit")); raw != "" {
		if parsed, err := strconv.Atoi(raw); err == nil && parsed > 0 {
			limit = parsed
			if limit > maxProductsLimit {
				limit = maxProductsLimit
			}
		}
	}
	var items []models.Product
	var err error
	if rawAfter := strings.TrimSpace(r.URL.Query().Get("after")); rawAfter != "" {
		afterName, afterID, ok := decodeProductCursor(rawAfter)
		if !ok {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_cursor"})
			return
		}
		if pager, can := a.Store.(db.ProductPager); can {
			items, err = pager.ListProductsPage(r.Context(), q, limit, afterName, afterID)
		} else {
			// A store without keyset support: take the largest page and cut it after the cursor.
			var all []models.Product
			all, err = a.Store.ListProducts(r.Context(), q, maxProductsLimit)
			for _, p := range all {
				if len(items) < limit && db.ProductAfter(p.Name, p.ID, afterName, afterID) {
					items = append(items, p)
				}
			}
		}
	} else {
		items, err = a.Store.ListProducts(r.Context(), q, limit)
	}
	if err != nil {
		writeStoreError(w, err, "internal server error")
		return
	}
	// A full page may have a successor: hand out the cursor of its last row. The body stays a plain JSON array
	// (old clients), the cursor travels in X-Next-Cursor; ?envelope=1 wraps it as {"items":[...],"next":"..."}.
	next := ""
	if n := len(items); n > 0 && n >= limit {
		next = encodeProductCursor(items[n-1].Name, items[n-1].ID)
		w.Header().Set("X-Next-Cursor", next)
	}
	if len(items) == 0 {
		items = []models.Product{}
	}
	// Clothing module: each product carries its active size / colour variants (one query for the whole page).
	if vl, ok := a.Store.(db.VariantLister); ok && len(items) > 0 {
		ids := make([]string, len(items))
		for i := range items {
			ids[i] = items[i].ID
		}
		byProduct, verr := vl.ListProductVariants(r.Context(), ids)
		if verr != nil {
			writeStoreError(w, verr, "internal server error")
			return
		}
		for i := range items {
			items[i].Variants = byProduct[items[i].ID]
		}
	}
	if r.URL.Query().Get("envelope") == "1" {
		writeJSON(w, http.StatusOK, map[string]any{"items": items, "next": next})
		return
	}
	writeJSON(w, http.StatusOK, items)
}

// encodeProductCursor / decodeProductCursor: the opaque keyset cursor of GET /products (name and id of the last
// row of the previous page, URL-safe base64).
func encodeProductCursor(name, id string) string {
	return base64.RawURLEncoding.EncodeToString([]byte(name + "\x00" + id))
}

func decodeProductCursor(c string) (name, id string, ok bool) {
	raw, err := base64.RawURLEncoding.DecodeString(c)
	if err != nil {
		return "", "", false
	}
	i := strings.IndexByte(string(raw), 0)
	if i < 0 || i == len(raw)-1 {
		return "", "", false
	}
	return string(raw[:i]), string(raw[i+1:]), true
}

func (a *API) handleUpsertProduct(w http.ResponseWriter, r *http.Request) {
	// A cloud edit (phone / web), never used by a kassa (kassas sync through /sync/push, which is never gated).
	if !a.requireCloud(w, r) {
		return
	}
	r.Body = http.MaxBytesReader(w, r.Body, 1<<20)
	rawBody, err := io.ReadAll(r.Body)
	if err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid product json"})
		return
	}
	var p models.Product
	if err := json.Unmarshal(rawBody, &p); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid product json"})
		return
	}
	// Remember which optional fields the client really sent: on an existing product an omitted cost_price
	// or is_active must not zero/reactivate it (the store keeps the stored value when they are absent).
	var present map[string]json.RawMessage
	_ = json.Unmarshal(rawBody, &present)
	_, hasCost := present["cost_price"]
	_, hasActive := present["is_active"]
	_, hasWeighed := present["is_weighed"]
	_, hasUnit := present["unit"]
	p.Name = strings.TrimSpace(p.Name)
	p.Barcode = strings.TrimSpace(p.Barcode)
	if p.Name == "" || p.Barcode == "" {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "name and barcode are required"})
		return
	}
	now := time.Now().UTC().Format(time.RFC3339Nano)
	if strings.TrimSpace(p.ID) == "" {
		p.ID = "prod-" + strconv.FormatInt(time.Now().UnixNano(), 36)
	}
	if strings.TrimSpace(p.Category) == "" {
		p.Category = "Ichimliklar"
	}
	if p.PackQty < 1 {
		p.PackQty = 1
	}
	if strings.TrimSpace(p.CreatedAt) == "" {
		p.CreatedAt = now
	}
	p.UpdatedAt = now
	if !hasActive {
		p.IsActive = true
	}

	payload, err := marshalProductPayload(p, hasCost, hasActive, hasWeighed, hasUnit)
	if err != nil {
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	deviceID := strings.TrimSpace(r.Header.Get("X-Device-ID"))
	// Same device validation and registry bookkeeping as push/pull (no header: the call is not registered).
	if !a.touchDevice(w, r, deviceID) {
		return
	}
	if deviceID == "" {
		deviceID = "api-client"
	}
	evID := "direct-pu-" + strconv.FormatInt(time.Now().UnixNano(), 36)
	effects, err := a.Store.ProcessSyncBatch(r.Context(), deviceID, []models.OutboxEvent{{
		ID:        evID,
		EventType: "product_upsert",
		EntityID:  p.ID,
		Payload:   payload,
		CreatedAt: now,
	}})
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[products] upsert device=%s failed: %v", deviceID, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	if effects == nil || !containsString(effects.AcceptedIDs, evID) {
		writeJSON(w, http.StatusUnprocessableEntity, map[string]string{"error": "product_rejected"})
		return
	}
	// Answer with the stored product: stock_qty is server owned (ignored in upserts) and the barcode may have
	// resolved to an existing product id.
	p.StockQty = 0
	if stored, err := a.Store.ListProducts(r.Context(), p.Barcode, 50); err == nil {
		for _, sp := range stored {
			if sp.Barcode == p.Barcode {
				p = sp
				break
			}
		}
	}
	writeJSON(w, http.StatusOK, p)
}

func containsString(list []string, v string) bool {
	for _, x := range list {
		if x == v {
			return true
		}
	}
	return false
}

// marshalProductPayload encodes the product and drops the optional fields the client omitted (cost_price,
// is_active, is_weighed, unit), so the store can tell "not provided" from an explicit value. The read-only
// expiry fields never go into an event. An omitted unit is derived from is_weighed and vice versa by the store.
func marshalProductPayload(p models.Product, hasCost, hasActive, hasWeighed, hasUnit bool) ([]byte, error) {
	full, err := json.Marshal(p)
	if err != nil {
		return nil, err
	}
	var m map[string]json.RawMessage
	if err := json.Unmarshal(full, &m); err != nil {
		return nil, err
	}
	delete(m, "expiry_date")
	delete(m, "expiry_days")
	delete(m, "variants") // read-only: variants travel as product_variant_upsert events
	if !hasCost {
		delete(m, "cost_price")
	}
	if !hasActive {
		delete(m, "is_active")
	}
	if !hasWeighed {
		delete(m, "is_weighed")
	}
	if !hasUnit {
		delete(m, "unit")
	}
	return json.Marshal(m)
}

func (a *API) handleListMovements(w http.ResponseWriter, r *http.Request) {
	limit := 50
	if raw := strings.TrimSpace(r.URL.Query().Get("limit")); raw != "" {
		if parsed, err := strconv.Atoi(raw); err == nil && parsed > 0 {
			limit = parsed
		}
	}
	items, err := a.Store.ListMovements(r.Context(), limit)
	if err != nil {
		writeStoreError(w, err, "internal server error")
		return
	}
	writeJSON(w, http.StatusOK, items)
}

func writeJSON(w http.ResponseWriter, status int, payload any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(payload)
}
