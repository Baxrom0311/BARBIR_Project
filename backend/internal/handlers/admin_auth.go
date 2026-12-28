package handlers

import (
	"context"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"encoding/json"
	"errors"
	"log"
	"mime"
	"net/http"
	"net/url"
	"strings"
	"sync"
	"time"
	"unicode/utf8"

	"github.com/Vafoyev/baribr-backend/internal/adminauth"
	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/skip2/go-qrcode"
)

// Vendor admin panel authentication (/api/v1/admin/auth/*) and the admin gate used by every /api/v1/admin route.
//
// Two credentials open the admin API:
//   - LICENSE_ADMIN_TOKEN as a Bearer token (unchanged, scripts and curl; acts with the owner role);
//   - an admin session cookie (bz_admin, Path=/api/v1/admin, HttpOnly, Secure, SameSite=Strict) from
//     POST /api/v1/admin/auth/login with email + password (+ TOTP code once enabled).
//
// A request that carries an Authorization header is always checked as a token request, so a script never depends
// on a browser cookie. Cookie requests that change state must come from an allowed Origin with a JSON body (CSRF).
// readonly admins cannot change anything, support admins cannot manage admins or revoke / create licenses. Every
// state-changing admin call writes one admin_audit_log entry (migration 029, append-only).

const (
	adminCookie       = "bz_admin"
	adminCookiePath   = "/api/v1/admin"
	adminSessionTTL   = 8 * time.Hour // absolute session length from login
	adminIdleTimeout  = 2 * time.Hour // a session unused this long is dead
	adminTouchEvery   = time.Minute
	adminLoginPerIP   = 20 // failed logins per client address in authWindow
	adminLoginPerMail = 10 // failed logins per email in authWindow
	adminTOTPPerAdmin = 5  // failed TOTP verifications per admin in authWindow
	adminMinPassword  = 12
	adminMaxPassword  = 128
	adminTOTPIssuer   = "Bari Biz Admin"
	adminDevOrigin    = "http://localhost:5174"
	adminMaxBody      = 8 << 10
	adminJanitorEvery = 6 * time.Hour
)

// adminPrincipal is who is calling an admin route.
type adminPrincipal struct {
	Actor     string // "admin:<email>" or "token"
	Role      string
	User      *db.AdminUser // nil for the token
	SessionID string
	audit     adminAuditNote
}

// adminAuditNote lets a handler add details to the gate's audit entry, or mark it as already written (handlers
// that audit inside their own transaction).
type adminAuditNote struct {
	done    bool
	tenant  string
	details map[string]any
}

type adminCtxKey struct{}

func adminFrom(ctx context.Context) *adminPrincipal {
	p, _ := ctx.Value(adminCtxKey{}).(*adminPrincipal)
	return p
}

// noteAudit adds a detail to the pending audit entry of the request (no-op outside the gate).
func noteAudit(r *http.Request, key string, v any) {
	if p := adminFrom(r.Context()); p != nil {
		if p.audit.details == nil {
			p.audit.details = map[string]any{}
		}
		p.audit.details[key] = v
	}
}

// adminLimiter holds the in-memory failure counters of the admin login and TOTP checks.
type adminLimiter struct {
	fails *failLimiter
}

func (a *API) adminLim() *adminLimiter {
	a.adminInit.Do(func() { a.adminLimits = &adminLimiter{fails: newFailLimiter(authWindow)} })
	return a.adminLimits
}

func (a *API) nowAdmin() time.Time {
	if a.adminNow != nil {
		return a.adminNow()
	}
	return time.Now()
}

func (a *API) adminTOTPRequired() bool { return !a.AdminAllowNoTOTP }

func (a *API) totpBox() *adminauth.SecretBox {
	if a.AdminTOTPBox != nil {
		return a.AdminTOTPBox
	}
	return &adminauth.SecretBox{}
}

// adminStore returns the PostgreSQL admin store, answering 501 itself otherwise.
func (a *API) adminStore(w http.ResponseWriter) (db.AdminStore, bool) {
	if st, ok := a.Store.(db.AdminStore); ok && a.multiShop() {
		return st, true
	}
	writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "admin_requires_postgresql"})
	return nil, false
}

func setAdminCookie(w http.ResponseWriter, token string, maxAge time.Duration) {
	http.SetCookie(w, &http.Cookie{
		Name: adminCookie, Value: token, Path: adminCookiePath, MaxAge: int(maxAge.Seconds()),
		HttpOnly: true, Secure: true, SameSite: http.SameSiteStrictMode,
	})
}

func clearAdminCookie(w http.ResponseWriter) {
	http.SetCookie(w, &http.Cookie{
		Name: adminCookie, Value: "", Path: adminCookiePath, MaxAge: -1,
		HttpOnly: true, Secure: true, SameSite: http.SameSiteStrictMode,
	})
}

func isMutating(r *http.Request) bool {
	return r.Method != http.MethodGet && r.Method != http.MethodHead
}

// adminOriginAllowed: ADMIN_ALLOWED_ORIGINS (default https://admin.baribiz.uz), the dev server with WEB_DEV, or
// the server's own origin (the panel served by ADMIN_STATIC_DIR at /admin/).
func (a *API) adminOriginAllowed(r *http.Request) bool {
	origin := r.Header.Get("Origin")
	if origin == "" {
		return false
	}
	allowed := a.AdminAllowedOrigins
	if len(allowed) == 0 {
		allowed = []string{"https://admin.baribiz.uz"}
	}
	for _, o := range allowed {
		if subtle.ConstantTimeCompare([]byte(o), []byte(origin)) == 1 {
			return true
		}
	}
	if a.WebDev && origin == adminDevOrigin {
		return true
	}
	u, err := url.Parse(origin)
	return err == nil && u.Host != "" && strings.EqualFold(u.Host, r.Host)
}

// adminCSRF guards cookie requests that change state: allowed Origin and a declared JSON body.
func (a *API) adminCSRF(w http.ResponseWriter, r *http.Request) bool {
	if !isMutating(r) {
		return true
	}
	if !a.adminOriginAllowed(r) {
		writeJSON(w, http.StatusForbidden, map[string]string{"error": "bad_origin"})
		return false
	}
	if mt, _, err := mime.ParseMediaType(r.Header.Get("Content-Type")); err != nil || mt != "application/json" {
		writeJSON(w, http.StatusUnsupportedMediaType, map[string]string{"error": "unsupported_media_type"})
		return false
	}
	return true
}

func adminTokenHash(token string) ([]byte, bool) {
	if token == "" || len(token) > 128 {
		return nil, false
	}
	raw, err := base64.RawURLEncoding.DecodeString(token)
	if err != nil || len(raw) != 32 {
		return nil, false
	}
	h := sha256.Sum256([]byte(token))
	return h[:], true
}

// resolveAdminSession maps the cookie to a live session of an enabled admin.
func (a *API) resolveAdminSession(r *http.Request, st db.AdminStore) (db.AdminSession, db.AdminUser, bool) {
	c, err := r.Cookie(adminCookie)
	if err != nil {
		return db.AdminSession{}, db.AdminUser{}, false
	}
	hash, ok := adminTokenHash(c.Value)
	if !ok {
		return db.AdminSession{}, db.AdminUser{}, false
	}
	sess, user, err := st.LookupAdminSession(r.Context(), hash)
	if err != nil {
		if !errors.Is(err, db.ErrAdminSessionNotFound) {
			log.Printf("[admin] session lookup failed: %v", err)
		}
		return db.AdminSession{}, db.AdminUser{}, false
	}
	now := a.nowAdmin()
	if sess.Revoked || user.Disabled || !now.Before(sess.ExpiresAt) || now.Sub(sess.LastSeen) > adminIdleTimeout {
		return db.AdminSession{}, db.AdminUser{}, false
	}
	if now.Sub(sess.LastSeen) > adminTouchEvery {
		if err := st.TouchAdminSession(r.Context(), sess.ID, now); err != nil {
			log.Printf("[admin] touch session failed: %v", err)
		}
	}
	return sess, user, true
}

// sessionPrincipal authenticates a cookie request. enforceTOTP refuses admins without TOTP while it is required
// (only the auth endpoints that set TOTP up skip it).
func (a *API) sessionPrincipal(w http.ResponseWriter, r *http.Request, enforceTOTP bool) (*adminPrincipal, db.AdminStore, bool) {
	st, ok := a.adminStore(w)
	if !ok {
		return nil, nil, false
	}
	if !a.adminCSRF(w, r) {
		return nil, nil, false
	}
	sess, user, ok := a.resolveAdminSession(r, st)
	if !ok {
		clearAdminCookie(w)
		writeJSON(w, http.StatusUnauthorized, map[string]string{"error": "not_logged_in"})
		return nil, nil, false
	}
	if enforceTOTP && a.adminTOTPRequired() && !user.TOTPEnabled {
		writeJSON(w, http.StatusForbidden, map[string]string{"error": "totp_setup_required"})
		return nil, nil, false
	}
	u := user
	return &adminPrincipal{Actor: "admin:" + user.Email, Role: user.Role, User: &u, SessionID: sess.ID}, st, true
}

// tokenPrincipal checks LICENSE_ADMIN_TOKEN exactly as before the admin panel existed (fail closed below 32
// characters, failure limiter per client, constant-time compare).
func (a *API) tokenPrincipal(w http.ResponseWriter, r *http.Request) (*adminPrincipal, bool) {
	want := strings.TrimSpace(a.LicenseAdminToken)
	if len(want) < MinAdminTokenLen {
		writeJSON(w, http.StatusServiceUnavailable, map[string]string{"error": "license_admin_disabled"})
		return nil, false
	}
	key := "a:" + a.clientKey(r)
	f := a.signup().admin
	if ok, wait := f.reserve(key, adminMaxFailsPer15Min); !ok {
		tooMany(w, wait)
		return nil, false
	}
	got := strings.TrimPrefix(r.Header.Get("Authorization"), "Bearer ")
	if subtle.ConstantTimeCompare([]byte(got), []byte(want)) != 1 {
		writeJSON(w, http.StatusUnauthorized, map[string]string{"error": "unauthorized"})
		return nil, false
	}
	f.refund(key)
	return &adminPrincipal{Actor: "token", Role: db.AdminRoleOwner}, true
}

func (a *API) adminAuthenticate(w http.ResponseWriter, r *http.Request) (*adminPrincipal, bool) {
	if r.Header.Get("Authorization") == "" {
		if c, err := r.Cookie(adminCookie); err == nil && c.Value != "" {
			p, _, ok := a.sessionPrincipal(w, r, true)
			return p, ok
		}
	}
	return a.tokenPrincipal(w, r)
}

// adminGate protects one admin route: minRole is the weakest role allowed, action the audit action name of a
// state-changing call, needLicense requires the license registry first (license routes, as before).
func (a *API) adminGate(minRole, action string, needLicense bool, next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		if needLicense && !a.licenseReady(w) {
			return
		}
		p, ok := a.adminAuthenticate(w, r)
		if !ok {
			return
		}
		need := db.AdminRoleRank(minRole)
		if isMutating(r) && need < db.AdminRoleRank(db.AdminRoleSupport) {
			need = db.AdminRoleRank(db.AdminRoleSupport) // readonly never changes anything
		}
		if db.AdminRoleRank(p.Role) < need {
			writeJSON(w, http.StatusForbidden, map[string]string{"error": "forbidden_role"})
			return
		}
		r = r.WithContext(context.WithValue(r.Context(), adminCtxKey{}, p))
		if !isMutating(r) {
			next(w, r)
			return
		}
		rec := &statusRecorder{ResponseWriter: w}
		next(rec, r)
		a.writeAdminAudit(r, p, action, rec.code())
	}
}

// writeAdminAudit records one state-changing admin call (best effort: the change already happened; a failure is
// logged). Never records secrets: license keys appear as their last four characters only.
func (a *API) writeAdminAudit(r *http.Request, p *adminPrincipal, action string, status int) {
	if p.audit.done {
		return
	}
	st, ok := a.Store.(db.AdminStore)
	if !ok {
		log.Printf("[admin-audit] %s %s status=%d (no PostgreSQL: not stored)", p.Actor, action, status)
		return
	}
	details := map[string]any{}
	for k, v := range p.audit.details {
		details[k] = v
	}
	details["status"] = status
	details["method"] = r.Method
	details["ip"] = maskIP(a.clientIP(r))
	if k := r.PathValue("key"); k != "" {
		details["key_last4"] = keyTail(k)
	}
	for _, name := range []string{"id"} {
		if v := r.PathValue(name); v != "" && utf8.ValidString(v) && len(v) <= 128 {
			details[name] = v
		}
	}
	tenant := p.audit.tenant
	if tenant == "" {
		tenant = strings.TrimSpace(r.PathValue("shop"))
	}
	if len(tenant) > 200 || !utf8.ValidString(tenant) {
		tenant = ""
	}
	ctx, cancel := context.WithTimeout(context.WithoutCancel(r.Context()), 3*time.Second)
	defer cancel()
	if err := st.AppendAdminAudit(ctx, p.Actor, action, tenant, details); err != nil {
		log.Printf("[admin-audit] write %s %s failed: %v", p.Actor, action, err)
	}
}

// keyTail is the last four characters of a license key (dashes ignored), for audit and support.
func keyTail(key string) string {
	k := strings.ReplaceAll(key, "-", "")
	if len(k) <= 4 {
		return ""
	}
	return k[len(k)-4:]
}

// ---- auth endpoints ----

type adminMeJSON struct {
	ID           string     `json:"id"`
	Email        string     `json:"email"`
	Name         string     `json:"name"`
	Role         string     `json:"role"`
	TOTPEnabled  bool       `json:"totp_enabled"`
	TOTPRequired bool       `json:"totp_required"`
	LastLoginAt  *time.Time `json:"last_login_at"`
}

func (a *API) adminMe(u db.AdminUser) adminMeJSON {
	return adminMeJSON{ID: u.ID, Email: u.Email, Name: u.Name, Role: u.Role, TOTPEnabled: u.TOTPEnabled,
		TOTPRequired: a.adminTOTPRequired(), LastLoginAt: u.LastLoginAt}
}

func readAdminBody(w http.ResponseWriter, r *http.Request, v any) bool {
	r.Body = http.MaxBytesReader(w, r.Body, adminMaxBody)
	if err := json.NewDecoder(r.Body).Decode(v); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "bad_request"})
		return false
	}
	return true
}

// adminName cleans an optional display name (empty is fine, at most 80 characters).
func adminName(raw string) (string, bool) {
	if strings.TrimSpace(raw) == "" {
		return "", true
	}
	return cleanText(raw, 80)
}

func validAdminPassword(p string) bool {
	n := utf8.RuneCountInString(p)
	return n >= adminMinPassword && n <= adminMaxPassword && len(p) <= adminMaxPassword*4
}

// handleAdminLogin: POST /api/v1/admin/auth/login {email, password, totp_code}. A correct password of an admin
// with TOTP but without a code answers 401 totp_required (not counted as a failure); the client asks for the
// code and sends all three again.
func (a *API) handleAdminLogin(w http.ResponseWriter, r *http.Request) {
	st, ok := a.adminStore(w)
	if !ok {
		return
	}
	if r.Header.Get("Origin") != "" && !a.adminCSRF(w, r) {
		return
	}
	var body struct {
		Email    string `json:"email"`
		Password string `json:"password"`
		TOTPCode string `json:"totp_code"`
	}
	if !readAdminBody(w, r, &body) {
		return
	}
	email := db.NormalizeAdminEmail(body.Email)
	if email == "" || body.Password == "" || len(body.Password) > adminMaxPassword*4 {
		writeJSON(w, http.StatusUnauthorized, map[string]string{"error": "invalid_credentials"})
		return
	}
	lim := a.adminLim().fails
	ipKey, mailKey := "ali:"+a.clientKey(r), "alm:"+email
	if ok, wait := lim.reserve(ipKey, adminLoginPerIP); !ok {
		tooMany(w, wait)
		return
	}
	if ok, wait := lim.reserve(mailKey, adminLoginPerMail); !ok {
		lim.refund(ipKey)
		tooMany(w, wait)
		return
	}
	user, err := st.AdminUserByEmail(r.Context(), email)
	if err != nil && !errors.Is(err, db.ErrAdminNotFound) {
		lim.refund(ipKey)
		lim.refund(mailKey)
		log.Printf("[admin] login lookup failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal_error"})
		return
	}
	if err != nil || user.Disabled {
		if a.burnPW(w, body.Password) { // timing equalizer; 503 already written when busy
			log.Printf("[admin] login refused for unknown or disabled admin from %s", maskIP(a.clientIP(r)))
			writeJSON(w, http.StatusUnauthorized, map[string]string{"error": "invalid_credentials"})
		}
		return
	}
	match, ok := a.verifyPW(w, body.Password, user.PasswordHash)
	if !ok {
		lim.refund(ipKey)
		lim.refund(mailKey)
		return
	}
	if !match {
		log.Printf("[admin] wrong password for %s from %s", email, maskIP(a.clientIP(r)))
		writeJSON(w, http.StatusUnauthorized, map[string]string{"error": "invalid_credentials"})
		return
	}
	if user.TOTPEnabled {
		code := strings.TrimSpace(body.TOTPCode)
		if code == "" {
			lim.refund(ipKey)
			lim.refund(mailKey)
			writeJSON(w, http.StatusUnauthorized, map[string]string{"error": "totp_required"})
			return
		}
		if !a.checkTOTP(w, r, st, user, code) {
			return
		}
	}
	lim.refund(ipKey)
	lim.reset(mailKey)
	if !a.startAdminSession(w, r, st, user) {
		return
	}
	now := a.nowAdmin()
	if err := st.TouchAdminLogin(r.Context(), user.ID, now); err != nil {
		log.Printf("[admin] touch login failed: %v", err)
	}
	user.LastLoginAt = &now
	if err := st.AppendAdminAudit(r.Context(), "admin:"+user.Email, "admin.login", "", map[string]any{
		"ip": maskIP(a.clientIP(r)), "totp": user.TOTPEnabled,
	}); err != nil {
		log.Printf("[admin-audit] login entry failed: %v", err)
	}
	writeJSON(w, http.StatusOK, map[string]any{"admin": a.adminMe(user)})
}

// checkTOTP verifies a code against the admin's secret and consumes its time step (single use). It writes the
// error answer itself.
func (a *API) checkTOTP(w http.ResponseWriter, r *http.Request, st db.AdminStore, user db.AdminUser, code string) bool {
	secret, err := a.totpBox().Open(user.TOTPSecret)
	if err != nil {
		log.Printf("[admin] totp secret of %s unreadable: %v", user.Email, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "totp_unavailable"})
		return false
	}
	key, err := adminauth.DecodeSecret(secret)
	if err != nil {
		log.Printf("[admin] totp secret of %s invalid: %v", user.Email, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "totp_unavailable"})
		return false
	}
	step, ok := adminauth.Verify(key, code, a.nowAdmin())
	if !ok {
		writeJSON(w, http.StatusUnauthorized, map[string]string{"error": "invalid_totp"})
		return false
	}
	fresh, err := st.UseAdminTOTPStep(r.Context(), user.ID, step)
	if err != nil {
		log.Printf("[admin] totp step update failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal_error"})
		return false
	}
	if !fresh { // the same code (or an older one) was already used
		writeJSON(w, http.StatusUnauthorized, map[string]string{"error": "invalid_totp"})
		return false
	}
	return true
}

func (a *API) startAdminSession(w http.ResponseWriter, r *http.Request, st db.AdminStore, user db.AdminUser) bool {
	tok, hash, err := newWebToken()
	if err != nil {
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal_error"})
		return false
	}
	now := a.nowAdmin()
	ua, _ := cleanText(r.UserAgent(), 120)
	if _, err := st.CreateAdminSession(r.Context(), db.AdminSession{
		AdminID: user.ID, CreatedAt: now, ExpiresAt: now.Add(adminSessionTTL), IP: maskIP(a.clientIP(r)), UA: ua,
	}, hash); err != nil {
		log.Printf("[admin] create session failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal_error"})
		return false
	}
	setAdminCookie(w, tok, adminSessionTTL)
	return true
}

// handleAdminLogout: POST /api/v1/admin/auth/logout. Idempotent: 200 and the cookie is cleared whatever it was.
func (a *API) handleAdminLogout(w http.ResponseWriter, r *http.Request) {
	if st, ok := a.Store.(db.AdminStore); ok && a.multiShop() {
		if sess, user, ok := a.resolveAdminSession(r, st); ok {
			if err := st.RevokeAdminSession(r.Context(), sess.ID, a.nowAdmin()); err != nil {
				writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal_error"})
				return
			}
			if err := st.AppendAdminAudit(r.Context(), "admin:"+user.Email, "admin.logout", "", map[string]any{"ip": maskIP(a.clientIP(r))}); err != nil {
				log.Printf("[admin-audit] logout entry failed: %v", err)
			}
		}
	}
	clearAdminCookie(w)
	writeJSON(w, http.StatusOK, map[string]any{"ok": true})
}

// handleAdminMe: GET /api/v1/admin/auth/me (session only; works before TOTP is set up).
func (a *API) handleAdminMe(w http.ResponseWriter, r *http.Request) {
	p, _, ok := a.sessionPrincipal(w, r, false)
	if !ok {
		return
	}
	writeJSON(w, http.StatusOK, a.adminMe(*p.User))
}

// handleAdminTOTPSetup: POST /api/v1/admin/auth/totp/setup. Creates a new pending secret (TOTP stays off until
// /totp/verify) and returns it with the otpauth:// URI and a QR code PNG.
func (a *API) handleAdminTOTPSetup(w http.ResponseWriter, r *http.Request) {
	p, st, ok := a.sessionPrincipal(w, r, false)
	if !ok {
		return
	}
	if p.User.TOTPEnabled {
		writeJSON(w, http.StatusConflict, map[string]string{"error": "totp_already_enabled"})
		return
	}
	secret, err := adminauth.NewSecret()
	if err != nil {
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal_error"})
		return
	}
	sealed, err := a.totpBox().Seal(secret)
	if err != nil {
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal_error"})
		return
	}
	if err := st.SetAdminTOTPSecret(r.Context(), p.User.ID, sealed); err != nil {
		log.Printf("[admin] store totp secret failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal_error"})
		return
	}
	uri := adminauth.OTPAuthURL(adminTOTPIssuer, p.User.Email, secret)
	out := map[string]any{"secret": secret, "otpauth_url": uri}
	if png, err := qrcode.Encode(uri, qrcode.Medium, 256); err == nil {
		out["qr_png_base64"] = base64.StdEncoding.EncodeToString(png)
	}
	if err := st.AppendAdminAudit(r.Context(), p.Actor, "admin.totp_setup", "", map[string]any{"ip": maskIP(a.clientIP(r))}); err != nil {
		log.Printf("[admin-audit] totp setup entry failed: %v", err)
	}
	writeJSON(w, http.StatusOK, out)
}

// handleAdminTOTPVerify: POST /api/v1/admin/auth/totp/verify {code}. The first correct code switches TOTP on.
func (a *API) handleAdminTOTPVerify(w http.ResponseWriter, r *http.Request) {
	p, st, ok := a.sessionPrincipal(w, r, false)
	if !ok {
		return
	}
	var body struct {
		Code string `json:"code"`
	}
	if !readAdminBody(w, r, &body) {
		return
	}
	if p.User.TOTPEnabled {
		writeJSON(w, http.StatusConflict, map[string]string{"error": "totp_already_enabled"})
		return
	}
	if p.User.TOTPSecret == "" {
		writeJSON(w, http.StatusConflict, map[string]string{"error": "totp_not_started"})
		return
	}
	lim := a.adminLim().fails
	key := "atv:" + p.User.ID
	if ok, wait := lim.reserve(key, adminTOTPPerAdmin); !ok {
		tooMany(w, wait)
		return
	}
	secret, err := a.totpBox().Open(p.User.TOTPSecret)
	if err != nil {
		lim.refund(key)
		log.Printf("[admin] totp secret of %s unreadable: %v", p.User.Email, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "totp_unavailable"})
		return
	}
	k, err := adminauth.DecodeSecret(secret)
	if err != nil {
		lim.refund(key)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "totp_unavailable"})
		return
	}
	step, ok := adminauth.Verify(k, body.Code, a.nowAdmin())
	if !ok {
		writeJSON(w, http.StatusUnauthorized, map[string]string{"error": "invalid_totp"})
		return
	}
	if err := st.EnableAdminTOTP(r.Context(), p.User.ID, step); err != nil {
		lim.refund(key)
		log.Printf("[admin] enable totp failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal_error"})
		return
	}
	lim.reset(key)
	if err := st.AppendAdminAudit(r.Context(), p.Actor, "admin.totp_enabled", "", map[string]any{"ip": maskIP(a.clientIP(r))}); err != nil {
		log.Printf("[admin-audit] totp enabled entry failed: %v", err)
	}
	u := *p.User
	u.TOTPEnabled = true
	writeJSON(w, http.StatusOK, map[string]any{"ok": true, "admin": a.adminMe(u)})
}

// ---- admin users (owner) ----

// handleAdminListUsers: GET /api/v1/admin/users.
func (a *API) handleAdminListUsers(w http.ResponseWriter, r *http.Request) {
	st, ok := a.adminStore(w)
	if !ok {
		return
	}
	list, err := st.ListAdminUsers(r.Context())
	if err != nil {
		log.Printf("[admin] list users failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"admins": list})
}

// handleAdminCreateUser: POST /api/v1/admin/users {email, name, role, password}.
func (a *API) handleAdminCreateUser(w http.ResponseWriter, r *http.Request) {
	st, ok := a.adminStore(w)
	if !ok {
		return
	}
	var body struct {
		Email    string `json:"email"`
		Name     string `json:"name"`
		Role     string `json:"role"`
		Password string `json:"password"`
	}
	if !readAdminBody(w, r, &body) {
		return
	}
	email := db.NormalizeAdminEmail(body.Email)
	if email == "" {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_email"})
		return
	}
	if db.AdminRoleRank(body.Role) == 0 {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_role"})
		return
	}
	name, ok := adminName(body.Name)
	if !ok {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_name"})
		return
	}
	if !validAdminPassword(body.Password) {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_password"})
		return
	}
	hash, err, ok := a.hashPW(w, body.Password)
	if !ok {
		return
	}
	if err != nil {
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal_error"})
		return
	}
	u, err := st.CreateAdminUser(r.Context(), db.AdminUser{Email: email, Name: name, Role: body.Role, PasswordHash: hash})
	if errors.Is(err, db.ErrAdminEmailTaken) {
		writeJSON(w, http.StatusConflict, map[string]string{"error": "admin_email_taken"})
		return
	}
	if err != nil {
		log.Printf("[admin] create user failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal_error"})
		return
	}
	noteAudit(r, "admin_id", u.ID)
	noteAudit(r, "email", u.Email)
	noteAudit(r, "role", u.Role)
	writeJSON(w, http.StatusCreated, u)
}

// handleAdminUpdateUser: PATCH /api/v1/admin/users/{id} {name?, role?, disabled?, password?, reset_totp?}.
func (a *API) handleAdminUpdateUser(w http.ResponseWriter, r *http.Request) {
	st, ok := a.adminStore(w)
	if !ok {
		return
	}
	id := strings.TrimSpace(r.PathValue("id"))
	var body struct {
		Name      *string `json:"name"`
		Role      *string `json:"role"`
		Disabled  *bool   `json:"disabled"`
		Password  *string `json:"password"`
		ResetTOTP bool    `json:"reset_totp"`
	}
	if !readAdminBody(w, r, &body) {
		return
	}
	upd := db.AdminUserUpdate{Role: body.Role, Disabled: body.Disabled, ResetTOTP: body.ResetTOTP}
	if body.Name != nil {
		name, ok := adminName(*body.Name)
		if !ok {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_name"})
			return
		}
		upd.Name = &name
	}
	if body.Role != nil && db.AdminRoleRank(*body.Role) == 0 {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_role"})
		return
	}
	p := adminFrom(r.Context())
	if p != nil && p.User != nil && p.User.ID == id && body.Disabled != nil && *body.Disabled {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "cannot_disable_self"})
		return
	}
	if body.Password != nil {
		if !validAdminPassword(*body.Password) {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_password"})
			return
		}
		hash, err, ok := a.hashPW(w, *body.Password)
		if !ok {
			return
		}
		if err != nil {
			writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal_error"})
			return
		}
		upd.PasswordHash = &hash
	}
	actor := "token"
	if p != nil {
		actor = p.Actor
	}
	u, err := st.UpdateAdminUser(r.Context(), id, upd, actor, map[string]any{"ip": maskIP(a.clientIP(r))})
	switch {
	case errors.Is(err, db.ErrAdminNotFound):
		writeJSON(w, http.StatusNotFound, map[string]string{"error": "admin_not_found"})
		return
	case errors.Is(err, db.ErrLastOwner):
		writeJSON(w, http.StatusConflict, map[string]string{"error": "last_owner"})
		return
	case err != nil:
		log.Printf("[admin] update user failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal_error"})
		return
	}
	if p != nil {
		p.audit.done = true // written in the same transaction as the change
	}
	writeJSON(w, http.StatusOK, u)
}

// RunAdminJanitor deletes admin sessions that ended more than a day ago, every few hours until ctx ends.
func (a *API) RunAdminJanitor(ctx context.Context) {
	st, ok := a.Store.(db.AdminStore)
	if !ok || !a.multiShop() {
		return
	}
	run := func() {
		n, err := st.CleanupAdminSessions(ctx, time.Now().Add(-24*time.Hour))
		if err != nil {
			log.Printf("[admin] session cleanup failed: %v", err)
		} else if n > 0 {
			log.Printf("[admin] removed %d old admin sessions", n)
		}
	}
	run()
	t := time.NewTicker(adminJanitorEvery)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
			run()
		}
	}
}

// adminState groups the lazily created admin panel helpers of API.
type adminState struct {
	adminInit   sync.Once
	adminLimits *adminLimiter
	adminNow    func() time.Time // injectable clock (tests)
}
