package handlers

import (
	"crypto/subtle"
	"encoding/json"
	"errors"
	"net"
	"net/http"
	"strings"
	"sync"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/license"
)

const maxLicenseBody = 8 << 10

// MinAdminTokenLen is the shortest accepted LICENSE_ADMIN_TOKEN; a shorter one keeps the admin API disabled.
const MinAdminTokenLen = 32

// adminMaxFailsPer15Min bounds wrong admin tokens per client address.
const adminMaxFailsPer15Min = 10

// ipLimiter is a tiny fixed-window per-IP counter (public license endpoints must not be brute-forceable).
type ipLimiter struct {
	mu     sync.Mutex
	hits   map[string][]time.Time
	limit  int
	window time.Duration
}

func newIPLimiter(limit int, window time.Duration) *ipLimiter {
	return &ipLimiter{hits: map[string][]time.Time{}, limit: limit, window: window}
}

func (l *ipLimiter) allow(ip string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	now := time.Now()
	kept := l.hits[ip][:0]
	for _, t := range l.hits[ip] {
		if now.Sub(t) < l.window {
			kept = append(kept, t)
		}
	}
	if len(kept) >= l.limit {
		l.hits[ip] = kept
		return false
	}
	l.hits[ip] = append(kept, now)
	if len(l.hits) > 10000 { // bound memory under scanning
		for k, v := range l.hits {
			if len(v) == 0 || now.Sub(v[len(v)-1]) > l.window {
				delete(l.hits, k)
			}
		}
	}
	return true
}

func (a *API) initLicenseLimiter() {
	a.licenseInit.Do(func() { a.licenseLimiter = newIPLimiter(30, time.Minute) })
}

// clientIP returns the caller's address for rate limiting and trial-farming checks.
// With LICENSE_TRUST_PROXY=true the RIGHTMOST X-Forwarded-For entry is used: that is the hop appended by
// our own trusted reverse proxy, whereas the leftmost entries are client-controlled and spoofable. This
// assumes exactly one trusted proxy in front of the server. Without trust-proxy the header is ignored.
func (a *API) clientIP(r *http.Request) string {
	if a.LicenseTrustProxy {
		if xff := r.Header.Get("X-Forwarded-For"); xff != "" {
			if i := strings.LastIndexByte(xff, ','); i >= 0 {
				xff = xff[i+1:]
			}
			if ip := strings.TrimSpace(xff); net.ParseIP(ip) != nil {
				return ip
			}
		}
	}
	host, _, err := net.SplitHostPort(r.RemoteAddr)
	if err != nil {
		return r.RemoteAddr
	}
	return host
}

type licenseRequest struct {
	Key         string              `json:"key"`
	DeviceID    string              `json:"device_id"`
	Fingerprint license.Fingerprint `json:"fingerprint"`
}

func (a *API) licenseReady(w http.ResponseWriter) bool {
	if a.License == nil {
		writeJSON(w, http.StatusServiceUnavailable, map[string]string{"error": "license_not_configured"})
		return false
	}
	return true
}

func (a *API) licenseGate(w http.ResponseWriter, r *http.Request) (licenseRequest, bool) {
	var req licenseRequest
	if !a.licenseReady(w) {
		return req, false
	}
	a.initLicenseLimiter() // idempotent and synchronized; the field is never read outside the Once
	if !a.licenseLimiter.allow(a.clientKey(r)) {
		writeJSON(w, http.StatusTooManyRequests, map[string]string{"error": "rate_limited"})
		return req, false
	}
	r.Body = http.MaxBytesReader(w, r.Body, maxLicenseBody)
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "bad_request"})
		return req, false
	}
	req.DeviceID = strings.TrimSpace(req.DeviceID)
	if len(req.DeviceID) > 80 {
		req.DeviceID = req.DeviceID[:80]
	}
	return req, true
}

func licenseError(w http.ResponseWriter, err error) {
	code, status := "internal_error", http.StatusInternalServerError
	switch {
	case errors.Is(err, license.ErrInvalidFingerprint):
		code, status = "fingerprint_invalid", http.StatusBadRequest
	case errors.Is(err, license.ErrTrialLimit):
		code, status = "trial_limit", http.StatusTooManyRequests
	case errors.Is(err, license.ErrInvalidKey):
		code, status = "license_invalid", http.StatusNotFound
	case errors.Is(err, license.ErrRevoked):
		code, status = "license_revoked", http.StatusForbidden
	case errors.Is(err, license.ErrExpired):
		code, status = "license_expired", http.StatusPaymentRequired
	case errors.Is(err, license.ErrDeviceLimit):
		code, status = "device_limit", http.StatusConflict
	case errors.Is(err, license.ErrNotActivated):
		code, status = "not_activated", http.StatusForbidden
	case errors.Is(err, license.ErrBlocked):
		code, status = "device_blocked", http.StatusForbidden
	case errors.Is(err, license.ErrNotConfigured):
		code, status = "license_not_configured", http.StatusServiceUnavailable
	}
	writeJSON(w, status, map[string]string{"error": code})
}

// forStore drops the per-shop sync token when the server runs on the single-shop JSON store: that store only
// accepts the legacy SYNC_TOKEN, so a per-shop token would just yield 401s.
func (a *API) forStore(res license.Result) license.Result {
	if !a.multiShop() {
		res.SyncToken = ""
	}
	return res
}

func (a *API) handleLicenseTrial(w http.ResponseWriter, r *http.Request) {
	req, ok := a.licenseGate(w, r)
	if !ok {
		return
	}
	res, err := a.License.StartTrial(a.clientIP(r), req.DeviceID, req.Fingerprint)
	if err != nil {
		licenseError(w, err)
		return
	}
	writeJSON(w, http.StatusOK, a.forStore(res))
}

func (a *API) handleLicenseActivate(w http.ResponseWriter, r *http.Request) {
	a.licenseActivate(w, r, true)
}

func (a *API) handleLicenseRefresh(w http.ResponseWriter, r *http.Request) {
	a.licenseActivate(w, r, false)
}

func (a *API) licenseActivate(w http.ResponseWriter, r *http.Request, allowNew bool) {
	req, ok := a.licenseGate(w, r)
	if !ok {
		return
	}
	res, err := a.License.Activate(req.Key, a.clientIP(r), req.DeviceID, req.Fingerprint, allowNew)
	if err != nil {
		licenseError(w, err)
		return
	}
	writeJSON(w, http.StatusOK, a.forStore(res))
}

// ---- admin ----

func (a *API) requireLicenseAdmin(next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		if !a.licenseReady(w) {
			return
		}
		want := strings.TrimSpace(a.LicenseAdminToken)
		if len(want) < MinAdminTokenLen { // fail closed: admin API stays off until a strong token is configured
			writeJSON(w, http.StatusServiceUnavailable, map[string]string{"error": "license_admin_disabled"})
			return
		}
		// Failed-attempt limiter per client: reserve first (parallel guesses cannot race past it), refund on success.
		key := "a:" + a.clientKey(r)
		f := a.signup().admin
		if ok, wait := f.reserve(key, adminMaxFailsPer15Min); !ok {
			tooMany(w, wait)
			return
		}
		got := strings.TrimPrefix(r.Header.Get("Authorization"), "Bearer ")
		if subtle.ConstantTimeCompare([]byte(got), []byte(want)) != 1 {
			writeJSON(w, http.StatusUnauthorized, map[string]string{"error": "unauthorized"})
			return
		}
		f.refund(key)
		next(w, r)
	}
}

func (a *API) handleAdminCreateLicense(w http.ResponseWriter, r *http.Request) {
	var req struct {
		Customer   string `json:"customer"`
		Days       int    `json:"days"`
		MaxDevices int    `json:"max_devices"`
	}
	r.Body = http.MaxBytesReader(w, r.Body, maxLicenseBody)
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "bad_request"})
		return
	}
	lic, err := a.License.CreateLicense(req.Customer, req.Days, req.MaxDevices)
	if err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": err.Error()})
		return
	}
	writeJSON(w, http.StatusCreated, lic)
}

func (a *API) handleAdminListLicenses(w http.ResponseWriter, r *http.Request) {
	writeJSON(w, http.StatusOK, a.License.ListLicenses())
}

func (a *API) handleAdminRevokeLicense(w http.ResponseWriter, r *http.Request) {
	if err := a.License.Revoke(r.PathValue("key")); err != nil {
		licenseError(w, err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]string{"status": "revoked"})
}

func (a *API) handleAdminExtendLicense(w http.ResponseWriter, r *http.Request) {
	var req struct {
		Days int `json:"days"`
	}
	r.Body = http.MaxBytesReader(w, r.Body, maxLicenseBody)
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "bad_request"})
		return
	}
	if err := a.License.Extend(r.PathValue("key"), req.Days); err != nil {
		if errors.Is(err, license.ErrInvalidKey) || errors.Is(err, license.ErrRevoked) {
			licenseError(w, err)
			return
		}
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": err.Error()})
		return
	}
	writeJSON(w, http.StatusOK, map[string]string{"status": "extended"})
}

func (a *API) handleAdminSetProfile(w http.ResponseWriter, r *http.Request) {
	p := license.Profile{EnforceMarking: true, Fiscal: license.FiscalProfile{Provider: "off"}}
	r.Body = http.MaxBytesReader(w, r.Body, maxLicenseBody)
	if err := json.NewDecoder(r.Body).Decode(&p); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "bad_request"})
		return
	}
	if err := a.License.SetProfile(r.PathValue("key"), p); err != nil {
		if errors.Is(err, license.ErrInvalidKey) {
			licenseError(w, err)
			return
		}
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": err.Error()})
		return
	}
	writeJSON(w, http.StatusOK, map[string]string{"status": "profile_set"})
}

func (a *API) handleAdminReleaseDevices(w http.ResponseWriter, r *http.Request) {
	if err := a.License.ReleaseDevices(r.PathValue("key")); err != nil {
		licenseError(w, err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]string{"status": "released"})
}

// isMobileDevice: the Flutter companion carries the SHOP's license token (learned from the POS over Wi-Fi),
// which is bound to the desktop's device id, so the device-binding check is skipped for phones only.
func isMobileDevice(deviceID string) bool {
	return strings.HasPrefix(deviceID, "mob-") || strings.HasPrefix(deviceID, "baribiz-mob")
}

const maxFingerprintHeader = 1024

// headerFingerprint reads X-Device-Fingerprint (JSON object, field -> hex SHA-256). Missing or malformed
// yields an empty fingerprint, which matches nothing.
func headerFingerprint(r *http.Request) license.Fingerprint {
	raw := r.Header.Get("X-Device-Fingerprint")
	var fp license.Fingerprint
	if len(raw) > maxFingerprintHeader || json.Unmarshal([]byte(raw), &fp) != nil {
		return nil
	}
	return fp
}

// checkLicenseForSync enforces licensing on cloud sync when LICENSE_ENFORCE_SYNC=true.
// X-Device-ID and X-Device-Fingerprint are mandatory for desktops: a missing header can no longer be used
// to dodge the device binding.
// Phones (mobile ids) are verified separately: they present the shop's token, so only signature, expiry,
// revocation and block state are checked, not the desktop device binding.
func (a *API) checkLicenseForSync(w http.ResponseWriter, r *http.Request) bool {
	if !a.LicenseEnforceSync || a.License == nil {
		return true
	}
	deviceID := strings.TrimSpace(r.Header.Get("X-Device-ID"))
	token := r.Header.Get("X-License-Token")
	shop := db.ShopFrom(r.Context())
	mobile := isMobileDevice(deviceID)
	var claims license.Claims
	var err error
	switch {
	case deviceID == "":
		err = license.ErrNotActivated
	case mobile:
		claims, err = a.License.ShopClaims(token)
	default:
		claims, err = a.License.ClientClaims(token, deviceID, headerFingerprint(r))
	}
	// Per-shop bearers: sync tokens are stateless, so revocation / expiry / blocking must be looked up for the
	// bearer's own shop on every call. Desktop tokens must also belong to that shop; a phone presents the shop's
	// token learned from the POS, so only the bearer's shop is checked (another shop's valid trial token can
	// never stand in for a revoked shop). The legacy SYNC_TOKEN (shop "default") has no registry entry: there
	// the token checks above are all that applies, as before.
	if err == nil && shop != db.DefaultShop {
		if !mobile && a.License.ShopIDFor(claims) != shop {
			err = license.ErrNotActivated
		} else {
			err = a.License.CheckShop(shop)
		}
	}
	if err != nil {
		writeJSON(w, http.StatusPaymentRequired, map[string]string{"error": "license_required"})
		return false
	}
	return true
}
