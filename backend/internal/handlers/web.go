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
	"strings"
	"time"
	"unicode/utf8"

	"github.com/Vafoyev/baribr-backend/internal/accounts"
	"github.com/Vafoyev/baribr-backend/internal/db"
)

// Website account API (/api/v1/web/*): cookie sessions for the baribiz.uz cabinet. The cookie holds an opaque
// 32-byte token; only its SHA-256 is stored. It is a different credential from the device Bearer tokens: the
// two never work on each other's endpoints, and no web response ever carries a sync token.
const (
	webCookie        = "bz_web"
	webSessionTTL    = 7 * 24 * time.Hour
	webSessionMaxAge = 30 * 24 * time.Hour // absolute cap from created_at
	webExtendAfter   = time.Hour
	webMaxShopsDay   = 3
	webMaxShopsTotal = 10
	webJanitorEvery  = 24 * time.Hour
	webPurgeGrace    = 24 * time.Hour
	devLocalOrigin   = "http://localhost:5173"
)

type webCtxKey struct{}

func (a *API) nowWeb() time.Time {
	if a.webNow != nil {
		return a.webNow()
	}
	return time.Now()
}

func (a *API) webOrigins() []string {
	if len(a.WebAllowedOrigins) == 0 {
		return []string{"https://baribiz.uz"}
	}
	return a.WebAllowedOrigins
}

func (a *API) originAllowed(origin string) bool {
	if origin == "" {
		return false
	}
	if a.WebDev && origin == devLocalOrigin {
		return true
	}
	for _, o := range a.webOrigins() {
		if subtle.ConstantTimeCompare([]byte(o), []byte(origin)) == 1 {
			return true
		}
	}
	return false
}

func (a *API) webStores(w http.ResponseWriter) (db.WebStore, db.AccountStore, bool) {
	as, ok := a.accountStore(w)
	if !ok {
		return nil, nil, false
	}
	ws, ok := a.Store.(db.WebStore)
	if !ok {
		authErr(w, http.StatusNotImplemented, "accounts_require_postgresql")
		return nil, nil, false
	}
	return ws, as, true
}

func setWebCookie(w http.ResponseWriter, token string, maxAge time.Duration) {
	http.SetCookie(w, &http.Cookie{
		Name: webCookie, Value: token, Path: "/", MaxAge: int(maxAge.Seconds()),
		HttpOnly: true, Secure: true, SameSite: http.SameSiteLaxMode,
	})
}

func clearWebCookie(w http.ResponseWriter) {
	http.SetCookie(w, &http.Cookie{
		Name: webCookie, Value: "", Path: "/", MaxAge: -1,
		HttpOnly: true, Secure: true, SameSite: http.SameSiteLaxMode,
	})
}

// webGuard enforces the CSRF rules on state-changing methods: Origin must be an allowed site origin and the body
// must be declared JSON. GETs pass untouched (they never change state).
func (a *API) webGuard(w http.ResponseWriter, r *http.Request) bool {
	if r.Method == http.MethodGet || r.Method == http.MethodHead {
		return true
	}
	if !a.originAllowed(r.Header.Get("Origin")) {
		authErr(w, http.StatusForbidden, "bad_origin")
		return false
	}
	if mt, _, err := mime.ParseMediaType(r.Header.Get("Content-Type")); err != nil || mt != "application/json" {
		authErr(w, http.StatusUnsupportedMediaType, "unsupported_media_type")
		return false
	}
	return true
}

// webSess is the authenticated website session of a request.
type webSess struct {
	db.WebSession
	store db.WebStore
	acc   db.AccountStore
}

// newWebToken returns a random opaque token and its SHA-256.
func newWebToken() (string, []byte, error) {
	tok, err := randomB64(32)
	if err != nil {
		return "", nil, err
	}
	h := sha256.Sum256([]byte(tok))
	return tok, h[:], nil
}

// startWebSession creates a session for the account and sets the cookie.
func (a *API) startWebSession(w http.ResponseWriter, r *http.Request, ws db.WebStore, accountID string) bool {
	tok, hash, err := newWebToken()
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return false
	}
	now := a.nowWeb()
	ua, _ := cleanText(r.UserAgent(), 80)
	_, err = ws.CreateWebSession(r.Context(), db.WebSession{
		AccountID: accountID, CreatedAt: now, ExpiresAt: now.Add(webSessionTTL),
		IPMasked: maskIP(a.clientIP(r)), UAShort: ua,
	}, hash)
	if err != nil {
		log.Printf("[web] create session failed: %v", err)
		authErr(w, http.StatusInternalServerError, "internal_error")
		return false
	}
	setWebCookie(w, tok, webSessionTTL)
	return true
}

// resolveWebSession maps the cookie to a live session, extending it when due. The error is "not logged in" for any
// unknown / revoked / expired cookie.
func (a *API) resolveWebSession(r *http.Request, w http.ResponseWriter, ws db.WebStore) (db.WebSession, bool) {
	c, err := r.Cookie(webCookie)
	if err != nil || c.Value == "" || len(c.Value) > 128 {
		return db.WebSession{}, false
	}
	raw, err := base64.RawURLEncoding.DecodeString(c.Value)
	if err != nil || len(raw) != 32 {
		return db.WebSession{}, false
	}
	hash := sha256.Sum256([]byte(c.Value))
	sess, stored, err := ws.LookupWebSession(r.Context(), hash[:])
	if err != nil {
		if !errors.Is(err, db.ErrWebSessionNotFound) {
			log.Printf("[web] session lookup failed: %v", err)
		}
		return db.WebSession{}, false
	}
	if subtle.ConstantTimeCompare(hash[:], stored) != 1 {
		return db.WebSession{}, false
	}
	now := a.nowWeb()
	hardEnd := sess.CreatedAt.Add(webSessionMaxAge)
	if sess.Revoked || !now.Before(sess.ExpiresAt) || !now.Before(hardEnd) {
		return db.WebSession{}, false
	}
	// Sliding expiry: renew when the last renewal is more than an hour old, never past the absolute cap.
	if sess.ExpiresAt.Sub(now) < webSessionTTL-webExtendAfter {
		newEnd := now.Add(webSessionTTL)
		if newEnd.After(hardEnd) {
			newEnd = hardEnd
		}
		if err := ws.ExtendWebSession(r.Context(), sess.ID, now, newEnd); err != nil {
			log.Printf("[web] extend session failed: %v", err)
		} else {
			sess.LastSeen, sess.ExpiresAt = now, newEnd
			setWebCookie(w, c.Value, newEnd.Sub(now))
		}
	}
	return sess, true
}

// webAuth wraps a handler that needs a logged-in website session (and applies the CSRF guard).
func (a *API) webAuth(next func(http.ResponseWriter, *http.Request, *webSess)) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		if !a.webGuard(w, r) {
			return
		}
		ws, as, ok := a.webStores(w)
		if !ok {
			return
		}
		sess, ok := a.resolveWebSession(r, w, ws)
		if !ok {
			clearWebCookie(w)
			authErr(w, http.StatusUnauthorized, "not_logged_in")
			return
		}
		next(w, r, &webSess{WebSession: sess, store: ws, acc: as})
	}
}

// webPublic wraps a handler without a session (register / login) but with the CSRF guard.
func (a *API) webPublic(next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		if !a.webGuard(w, r) {
			return
		}
		next(w, r)
	}
}

func (a *API) registerWebRoutes(handle func(string, func(http.ResponseWriter, *http.Request))) {
	handle("POST /api/v1/web/auth/register", a.webPublic(a.handleWebRegister))
	handle("POST /api/v1/web/auth/login", a.webPublic(a.handleWebLogin))
	handle("POST /api/v1/web/auth/logout", a.webPublic(a.handleWebLogout))
	handle("GET /api/v1/web/me", a.webAuth(a.handleWebMe))
	handle("POST /api/v1/web/shops", a.webAuth(a.handleWebAddShop))
	handle("GET /api/v1/web/shops/{shop_id}/sessions", a.webAuth(a.handleWebShopSessions))
	handle("DELETE /api/v1/web/shops/{shop_id}/sessions/{id}", a.webAuth(a.handleWebRevokeShopSession))
	handle("GET /api/v1/web/sessions", a.webAuth(a.handleWebListSessions))
	handle("DELETE /api/v1/web/sessions/{id}", a.webAuth(a.handleWebRevokeSession))
	handle("GET /api/v1/web/device-codes", a.webAuth(a.handleWebDeviceCodeInfo))
	handle("POST /api/v1/web/device-codes/approve", a.webAuth(a.handleWebDeviceCodeApprove))
	handle("POST /api/v1/web/device-codes/deny", a.webAuth(a.handleWebDeviceCodeDeny))
	a.registerBackofficeRoutes(handle)
	a.registerProfileRoutes(handle)
	// Data portability (lifecycle.go): the download link is signed and short-lived, it needs no cookie.
	handle("POST /api/v1/web/shops/{shop_id}/export", a.webAuth(a.handleWebExportStart))
	handle("GET /api/v1/web/shops/{shop_id}/export/{id}", a.webAuth(a.handleWebExportStatus))
	handle("GET /api/v1/web/shops/{shop_id}/export/{id}/download", a.handleExportDownload)
}

type webShopJSON struct {
	ShopID    string `json:"shop_id"`
	StoreName string `json:"store_name"`
}

func webShops(list []db.AccountShop) []webShopJSON {
	out := make([]webShopJSON, 0, len(list))
	for _, s := range list {
		out = append(out, webShopJSON{ShopID: s.ShopID, StoreName: s.StoreName})
	}
	return out
}

func readWebBody(w http.ResponseWriter, r *http.Request, v any) bool {
	r.Body = http.MaxBytesReader(w, r.Body, maxAuthBodyBytes)
	if err := json.NewDecoder(r.Body).Decode(v); err != nil {
		authErr(w, http.StatusBadRequest, "bad_request")
		return false
	}
	return true
}

func (a *API) handleWebRegister(w http.ResponseWriter, r *http.Request) {
	wst, _, ok := a.webStores(w)
	if !ok {
		return
	}
	as, ss, ok := a.signupStores(w)
	if !ok {
		return
	}
	c, phone, ok := readCredentials(w, r)
	if !ok {
		return
	}
	storeName, ok := validSignupFields(w, c)
	if !ok {
		return
	}
	acc, shopID, ok := a.createSignup(w, r, as, ss, phone, c.Password, storeName)
	if !ok {
		return
	}
	if !a.startWebSession(w, r, wst, acc.ID) {
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"phone": acc.Phone, "shops": []webShopJSON{{ShopID: shopID, StoreName: storeName}}})
}

func (a *API) handleWebLogin(w http.ResponseWriter, r *http.Request) {
	wst, as, ok := a.webStores(w)
	if !ok {
		return
	}
	c, phone, ok := readCredentials(w, r)
	if !ok {
		return
	}
	acc, list, ok := a.passwordLogin(w, r, as, phone, c.Password)
	if !ok {
		return
	}
	if !a.startWebSession(w, r, wst, acc.ID) {
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"phone": acc.Phone, "shops": webShops(list)})
}

// handleWebLogout is idempotent: whatever the cookie, the answer is 200 and the cookie is cleared.
func (a *API) handleWebLogout(w http.ResponseWriter, r *http.Request) {
	if wst, ok := a.Store.(db.WebStore); ok && a.multiShop() {
		if sess, ok := a.resolveWebSession(r, w, wst); ok {
			if _, err := wst.RevokeWebSession(r.Context(), sess.AccountID, sess.ID, a.nowWeb()); err != nil {
				authErr(w, http.StatusInternalServerError, "internal_error")
				return
			}
		}
	}
	clearWebCookie(w)
	writeJSON(w, http.StatusOK, map[string]any{"ok": true})
}

type webLicenseJSON struct {
	State     string  `json:"state"`
	Plan      string  `json:"plan"`
	ExpiresAt *string `json:"expires_at"`
	DaysLeft  *int    `json:"days_left"`
}

type webDevicesJSON struct {
	Active int `json:"active"`
	Limit  int `json:"limit"`
}

func (a *API) handleWebMe(w http.ResponseWriter, r *http.Request, s *webSess) {
	list, err := s.acc.ListAccountShops(r.Context(), s.AccountID)
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return
	}
	shops := make([]map[string]any, 0, len(list))
	for _, sh := range list {
		lic := webLicenseJSON{State: "unknown", Plan: "unknown"}
		if a.License != nil {
			info := a.License.ShopInfo(sh.ShopID)
			lic.State, lic.Plan, lic.DaysLeft = info.State, info.Plan, info.DaysLeft
			if info.EndsAt != nil {
				e := info.EndsAt.Format(time.RFC3339)
				lic.ExpiresAt = &e
			}
		}
		n, err := s.store.ShopDeviceCount(r.Context(), sh.ShopID)
		if err != nil {
			authErr(w, http.StatusInternalServerError, "internal_error")
			return
		}
		shops = append(shops, map[string]any{
			"shop_id": sh.ShopID, "store_name": sh.StoreName, "license": lic,
			"devices": webDevicesJSON{Active: n, Limit: db.MaxDevicesPerShop},
		})
	}
	writeJSON(w, http.StatusOK, map[string]any{"account_id": s.AccountID, "phone": s.Phone, "shops": shops})
}

func (a *API) maxShops() int {
	if a.WebMaxShops > 0 {
		return a.WebMaxShops
	}
	return webMaxShopsTotal
}

func (a *API) handleWebAddShop(w http.ResponseWriter, r *http.Request, s *webSess) {
	if a.License == nil || a.License.ShopTokenKey() == nil {
		authErr(w, http.StatusServiceUnavailable, "license_not_configured")
		return
	}
	var body struct {
		StoreName string `json:"store_name"`
	}
	if !readWebBody(w, r, &body) {
		return
	}
	storeName, ok := validStoreName(w, body.StoreName)
	if !ok {
		return
	}
	shopID, ok := a.createAccountShop(w, r, s, storeName)
	if !ok {
		return
	}
	writeJSON(w, http.StatusOK, webShopJSON{ShopID: shopID, StoreName: storeName})
}

// validStoreName trims and checks a store name; it answers 400 invalid_store_name itself.
func validStoreName(w http.ResponseWriter, raw string) (string, bool) {
	storeName := strings.TrimSpace(raw)
	if n := utf8.RuneCountInString(storeName); n < minStoreName || n > accounts.MaxStoreName || !utf8.ValidString(storeName) {
		authErr(w, http.StatusBadRequest, "invalid_store_name")
		return "", false
	}
	return storeName, true
}

// createAccountShop mints a new trial shop and links it to the logged-in account, applying every cap (global
// signup rate, shops per account, new shops per day). It answers every error itself; ok=false means the response
// is written. The caller has checked that the license service can mint shop tokens.
func (a *API) createAccountShop(w http.ResponseWriter, r *http.Request, s *webSess, storeName string) (string, bool) {
	if ok, wait := a.signup().signupAll.take("all", signupGlobalMax); !ok {
		tooMany(w, wait)
		return "", false
	}
	ctx := r.Context()
	// One at a time: the cap check and the link must not interleave between concurrent requests.
	a.webShopMu.Lock()
	defer a.webShopMu.Unlock()
	list, err := s.acc.ListAccountShops(ctx, s.AccountID)
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return "", false
	}
	if len(list) >= a.maxShops() {
		authErr(w, http.StatusConflict, "too_many_shops")
		return "", false
	}
	day, err := s.store.CountAccountShopsSince(ctx, s.AccountID, a.nowWeb().Add(-24*time.Hour))
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return "", false
	}
	if day >= webMaxShopsDay {
		w.Header().Set("Retry-After", "3600")
		authErr(w, http.StatusTooManyRequests, "too_many_shops_today")
		return "", false
	}
	shopID, err := a.License.CreateTrialShop(a.clientIP(r))
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return "", false
	}
	if err := s.acc.LinkShop(ctx, s.AccountID, shopID, storeName); err != nil {
		a.License.DiscardTrialShop(shopID)
		authErr(w, http.StatusInternalServerError, "internal_error")
		return "", false
	}
	return shopID, true
}

// ownedShop answers 404 unless the shop is linked to the logged-in account (tenant isolation: never 403, so a
// foreign shop id is indistinguishable from a missing one).
func (a *API) ownedShop(w http.ResponseWriter, r *http.Request, s *webSess) (context.Context, bool) {
	shop := r.PathValue("shop_id")
	list, err := s.acc.ListAccountShops(r.Context(), s.AccountID)
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return nil, false
	}
	for _, x := range list {
		if x.ShopID == shop {
			return db.WithShop(r.Context(), shop), true
		}
	}
	authErr(w, http.StatusNotFound, "not_found")
	return nil, false
}

func (a *API) handleWebShopSessions(w http.ResponseWriter, r *http.Request, s *webSess) {
	ctx, ok := a.ownedShop(w, r, s)
	if !ok {
		return
	}
	ss, ok := a.sessionStore(w)
	if !ok {
		return
	}
	list, err := ss.ListSessions(ctx)
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return
	}
	active := map[string]bool{}
	out := make([]sessionJSON, 0, len(list))
	for _, x := range list {
		active[x.DeviceID] = true
		out = append(out, sessionJSON{
			ID: x.ID, DeviceName: x.DeviceName, Kind: x.Kind, IPMasked: x.LastIP, Via: x.CreatedVia,
			CreatedAt: x.CreatedAt.UTC().Format(time.RFC3339), LastSeen: x.LastSeen.UTC().Format(time.RFC3339),
		})
	}
	devs, err := a.Store.ListDevices(ctx)
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return
	}
	legacy := make([]any, 0, len(devs))
	for _, d := range devs {
		if !active[d.DeviceID] { // kassas that still use an old shop token (no device session)
			legacy = append(legacy, d)
		}
	}
	writeJSON(w, http.StatusOK, map[string]any{"sessions": out, "legacy_devices": legacy})
}

func (a *API) handleWebRevokeShopSession(w http.ResponseWriter, r *http.Request, s *webSess) {
	ctx, ok := a.ownedShop(w, r, s)
	if !ok {
		return
	}
	ss, ok := a.sessionStore(w)
	if !ok {
		return
	}
	found, err := ss.RevokeSession(ctx, r.PathValue("id"))
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return
	}
	if !found {
		authErr(w, http.StatusNotFound, "not_found")
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true})
}

func (a *API) handleWebListSessions(w http.ResponseWriter, r *http.Request, s *webSess) {
	list, err := s.store.ListWebSessions(r.Context(), s.AccountID, a.nowWeb())
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return
	}
	out := make([]map[string]any, 0, len(list))
	for _, x := range list {
		out = append(out, map[string]any{
			"id": x.ID, "created_at": x.CreatedAt.UTC().Format(time.RFC3339), "last_seen": x.LastSeen.UTC().Format(time.RFC3339),
			"ip_masked": x.IPMasked, "ua_short": x.UAShort, "current": x.ID == s.ID,
		})
	}
	writeJSON(w, http.StatusOK, map[string]any{"sessions": out})
}

func (a *API) handleWebRevokeSession(w http.ResponseWriter, r *http.Request, s *webSess) {
	found, err := s.store.RevokeWebSession(r.Context(), s.AccountID, r.PathValue("id"), a.nowWeb())
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return
	}
	if !found {
		authErr(w, http.StatusNotFound, "not_found")
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true})
}

// RunWebJanitor deletes expired / long-revoked website sessions once a day (and once at start) until ctx ends.
func (a *API) RunWebJanitor(ctx context.Context) {
	ws, ok := a.Store.(db.WebStore)
	if !ok {
		return
	}
	run := func() {
		n, err := ws.PurgeWebSessions(ctx, a.nowWeb().Add(-webPurgeGrace))
		if err != nil {
			log.Printf("[web] session cleanup failed: %v", err)
		} else if n > 0 {
			log.Printf("[web] removed %d expired web sessions", n)
		}
		if ds, ok := a.Store.(db.DeviceCodeStore); ok {
			if n, err := ds.PurgeDeviceCodes(ctx, a.nowWeb().Add(-webPurgeGrace)); err != nil {
				log.Printf("[device] code cleanup failed: %v", err)
			} else if n > 0 {
				log.Printf("[device] removed %d expired onboarding codes", n)
			}
		}
	}
	run()
	t := time.NewTicker(webJanitorEvery)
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
