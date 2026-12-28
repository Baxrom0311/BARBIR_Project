package handlers

import (
	"context"
	"crypto/sha256"
	"crypto/subtle"
	"errors"
	"log"
	"net/http"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
)

// Per-device session tokens: bd1.<session uuid>.<base64url(32 random bytes)>. The server stores only
// SHA-256(secret); the token is verified by lookup and a constant-time hash comparison, and can be revoked.
// Legacy stateless shop tokens (bz1.*) are still accepted unless LEGACY_SHOP_TOKENS=false.
const (
	sessionTokenPrefix = "bd1"
	defaultDeviceName  = "Qurilma"
	shopUsableTTL      = 30 * time.Second
)

var errNoToken = errors.New("license_not_configured")

type sessionCtxKey struct{}

// sessionFrom returns the id of the session that authenticated the request ("" for legacy / global tokens).
func sessionFrom(ctx context.Context) string {
	id, _ := ctx.Value(sessionCtxKey{}).(string)
	return id
}

// deviceInfo describes the device a session is minted for.
type deviceInfo struct{ ID, Name, Kind string }

// parseDevice validates the optional device fields: a missing id gets a random one, a missing / unprintable
// name becomes "Qurilma", an unknown kind "unknown". Only a present-but-invalid id is an error.
func parseDevice(id, name, kind string) (deviceInfo, error) {
	d := deviceInfo{ID: strings.TrimSpace(id), Kind: "unknown"}
	if d.ID == "" {
		rnd, err := randomB64(12)
		if err != nil {
			return d, err
		}
		d.ID = "dev-" + rnd
	} else if !validDeviceID(d.ID) {
		return d, errors.New("invalid_device_id")
	}
	d.Name = defaultDeviceName
	if n, ok := cleanText(name, 60); ok {
		d.Name = n
	}
	switch k := strings.ToLower(strings.TrimSpace(kind)); k {
	case "pos", "phone":
		d.Kind = k
	}
	return d, nil
}

// mintToken creates the credential of a shop for a device: a new session token on PostgreSQL, the stateless
// shop token when the store has no session support. via is the login path ("login", "signup", "claim", "qr").
func (a *API) mintToken(ctx context.Context, shop string, d deviceInfo, via, maskedIP string) (string, error) {
	ss, ok := a.Store.(db.SessionStore)
	if !ok || !a.multiShop() {
		if a.License == nil {
			return "", errNoToken
		}
		tok := a.License.MintSyncToken(shop)
		if tok == "" {
			return "", errNoToken
		}
		return tok, nil
	}
	secret, err := randomB64(32)
	if err != nil {
		return "", err
	}
	hash := sha256.Sum256([]byte(secret))
	sess, err := ss.CreateSession(ctx, db.Session{
		ShopID: shop, DeviceID: d.ID, DeviceName: d.Name, Kind: d.Kind, CreatedVia: via, LastIP: maskedIP,
	}, hash[:])
	if err != nil {
		return "", err
	}
	// "New device" signal: log only (no Telegram: public flows must not flood the owner), no secrets.
	log.Printf("[session] new device shop=%s kind=%s via=%s ip=%s", shop, d.Kind, via, maskedIP)
	return sessionTokenPrefix + "." + sess.ID + "." + secret, nil
}

// writeMintError answers the HTTP error of a failed mintToken; false when the error is not a known one.
func writeMintError(w http.ResponseWriter, err error) bool {
	switch {
	case errors.Is(err, db.ErrTooManyDevices):
		authErr(w, http.StatusConflict, "too_many_devices")
	case writeBusy(w, err):
	case errors.Is(err, errNoToken):
		authErr(w, http.StatusServiceUnavailable, "license_not_configured")
	default:
		log.Printf("[session] mint failed: %v", err)
		authErr(w, http.StatusInternalServerError, "internal_error")
	}
	return true
}

// resolveToken maps a bearer token to its shop. session is the session id ("" for global / legacy tokens);
// revoked is true for a correct token of a revoked session.
func (a *API) resolveToken(ctx context.Context, token string) (shop, session string, ok, revoked bool) {
	if a.SyncToken == "" || token == "" {
		return "", "", false, false
	}
	if strings.HasPrefix(token, sessionTokenPrefix+".") {
		ss, isStore := a.Store.(db.SessionStore)
		parts := strings.SplitN(token, ".", 3)
		if !isStore || !a.multiShop() || len(parts) != 3 {
			return "", "", false, false
		}
		sess, hash, err := ss.LookupSession(ctx, parts[1])
		if err != nil {
			if !errors.Is(err, db.ErrSessionNotFound) {
				log.Printf("[auth] session lookup failed: %v", err)
			}
			return "", "", false, false
		}
		got := sha256.Sum256([]byte(parts[2]))
		if subtle.ConstantTimeCompare(got[:], hash) != 1 {
			return "", "", false, false
		}
		if sess.Revoked {
			return sess.ShopID, sess.ID, false, true
		}
		return sess.ShopID, sess.ID, true, false
	}
	if subtle.ConstantTimeCompare([]byte(token), []byte(a.SyncToken)) == 1 {
		return db.DefaultShop, "", true, false
	}
	if a.License != nil && a.multiShop() && !a.DisableLegacyShopTokens {
		if shop, ok := a.License.VerifySyncToken(token); ok {
			a.noteLegacyToken(shop)
			return shop, "", true, false
		}
	}
	return "", "", false, false
}

// authenticate resolves the shop a presented token belongs to (kept for callers that need only the shop).
func (a *API) authenticate(token string) (string, bool) {
	shop, _, ok, _ := a.resolveToken(context.Background(), token)
	return shop, ok
}

// noteLegacyToken logs, at most once an hour per shop, that a stateless (non-revocable) shop token is in use.
func (a *API) noteLegacyToken(shop string) {
	a.legacyMu.Lock()
	defer a.legacyMu.Unlock()
	if a.legacySeen == nil || len(a.legacySeen) > 10000 {
		a.legacySeen = map[string]time.Time{}
	}
	if t, ok := a.legacySeen[shop]; ok && time.Since(t) < time.Hour {
		return
	}
	a.legacySeen[shop] = time.Now()
	log.Printf("[auth] legacy shop token used shop=%s (not revocable per device)", shop)
}

type shopCacheEntry struct {
	revoked bool
	at      time.Time
}

// shopBlocked reports whether the registry hard-revoked / blocked the shop (cached shopUsableTTL). Expiry and
// the X-License-Token requirement are NOT part of this check (LICENSE_ENFORCE_SYNC stays a separate opt-in).
func (a *API) shopBlocked(shop string) bool {
	if shop == db.DefaultShop || a.License == nil {
		return false
	}
	ttl := shopUsableTTL
	if a.shopCheckTTL != 0 {
		ttl = a.shopCheckTTL
	}
	now := time.Now()
	a.shopMu.Lock()
	if e, ok := a.shopCache[shop]; ok && ttl > 0 && now.Sub(e.at) < ttl {
		a.shopMu.Unlock()
		return e.revoked
	}
	a.shopMu.Unlock()
	revoked := a.License.ShopHardRevoked(shop)
	a.shopMu.Lock()
	if a.shopCache == nil || len(a.shopCache) > 10000 {
		a.shopCache = map[string]shopCacheEntry{}
	}
	a.shopCache[shop] = shopCacheEntry{revoked: revoked, at: now}
	a.shopMu.Unlock()
	return revoked
}

func (a *API) requireAuth(next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		// Fail closed: a server without a configured token must never serve data.
		if a.SyncToken == "" {
			writeJSON(w, http.StatusServiceUnavailable, map[string]string{"error": "server token is not configured"})
			return
		}
		shop, session, ok, revoked := a.resolveToken(r.Context(), bearer(r))
		if revoked {
			writeJSON(w, http.StatusUnauthorized, map[string]string{"error": "session_revoked"})
			return
		}
		if !ok {
			writeJSON(w, http.StatusUnauthorized, map[string]string{"error": "unauthorized"})
			return
		}
		// Fail closed: a token that resolves to no shop never falls through to any shop's data (the original
		// shop is reached only by the global SYNC_TOKEN, which resolveToken maps to db.DefaultShop explicitly).
		if shop == "" {
			writeJSON(w, http.StatusUnauthorized, map[string]string{"error": "shop_context_missing"})
			return
		}
		if a.shopBlocked(shop) {
			writeJSON(w, http.StatusForbidden, map[string]string{"error": "shop_revoked"})
			return
		}
		ctx := db.WithShop(r.Context(), shop)
		if session != "" {
			ctx = context.WithValue(ctx, sessionCtxKey{}, session)
			a.touchSession(ctx, session, maskIP(a.clientIP(r)))
		}
		next(w, r.WithContext(ctx))
	}
}

// touchSession records last_seen / last_ip at most once a minute per session (in memory first, so a busy
// session costs no query; the store throttles again for multi-process safety).
func (a *API) touchSession(ctx context.Context, id, maskedIP string) {
	ss, ok := a.Store.(db.SessionStore)
	if !ok {
		return
	}
	now := time.Now()
	a.touchMu.Lock()
	if a.touched == nil || len(a.touched) > 10000 {
		a.touched = map[string]time.Time{}
	}
	if t, seen := a.touched[id]; seen && now.Sub(t) < db.SessionTouchEvery {
		a.touchMu.Unlock()
		return
	}
	a.touched[id] = now
	a.touchMu.Unlock()
	if err := ss.TouchSession(ctx, id, maskedIP); err != nil {
		log.Printf("[session] touch failed: %v", err)
	}
}

func (a *API) sessionStore(w http.ResponseWriter) (db.SessionStore, bool) {
	if ss, ok := a.Store.(db.SessionStore); ok && a.multiShop() {
		return ss, true
	}
	authErr(w, http.StatusNotImplemented, "sessions_require_postgresql")
	return nil, false
}

type sessionJSON struct {
	ID         string `json:"id"`
	DeviceName string `json:"device_name"`
	Kind       string `json:"kind"`
	CreatedAt  string `json:"created_at"`
	LastSeen   string `json:"last_seen"`
	IPMasked   string `json:"ip_masked"`
	Via        string `json:"via"`
	Current    bool   `json:"current"`
}

func (a *API) handleListSessions(w http.ResponseWriter, r *http.Request) {
	ss, ok := a.sessionStore(w)
	if !ok {
		return
	}
	list, err := ss.ListSessions(r.Context())
	if err != nil {
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	cur := sessionFrom(r.Context())
	out := make([]sessionJSON, 0, len(list))
	for _, s := range list {
		out = append(out, sessionJSON{
			ID: s.ID, DeviceName: s.DeviceName, Kind: s.Kind, IPMasked: s.LastIP, Via: s.CreatedVia,
			CreatedAt: s.CreatedAt.UTC().Format(time.RFC3339), LastSeen: s.LastSeen.UTC().Format(time.RFC3339),
			Current: cur != "" && s.ID == cur,
		})
	}
	writeJSON(w, http.StatusOK, map[string]any{"sessions": out})
}

func (a *API) handleRevokeSession(w http.ResponseWriter, r *http.Request) {
	ss, ok := a.sessionStore(w)
	if !ok {
		return
	}
	found, err := ss.RevokeSession(r.Context(), r.PathValue("id"))
	if err != nil {
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	if !found {
		writeJSON(w, http.StatusNotFound, map[string]string{"error": "not_found"})
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true})
}

func (a *API) handleRevokeOtherSessions(w http.ResponseWriter, r *http.Request) {
	ss, ok := a.sessionStore(w)
	if !ok {
		return
	}
	n, err := ss.RevokeOtherSessions(r.Context(), sessionFrom(r.Context()))
	if err != nil {
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true, "revoked": n})
}

// handleLogout revokes the caller's own session. A legacy / global token has no session: 200 no-op.
func (a *API) handleLogout(w http.ResponseWriter, r *http.Request) {
	cur := sessionFrom(r.Context())
	if cur != "" {
		if ss, ok := a.Store.(db.SessionStore); ok {
			if _, err := ss.RevokeSession(r.Context(), cur); err != nil {
				writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
				return
			}
		}
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true})
}
