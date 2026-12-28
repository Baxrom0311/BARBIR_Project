package handlers

import (
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"
	"encoding/json"
	"errors"
	"log"
	"net/http"
	"net/url"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/license"
)

// Device onboarding, modelled on the OAuth 2.0 device authorization grant (RFC 8628):
//
//  1. A fresh kassa calls POST /api/v1/device/codes with its device id and hardware fingerprint. It gets a secret
//     device_code (kept on the kassa only; the server stores its SHA-256), a 6-character user_code and the
//     verification URL https://<site>/ulash?code=XXXXXX, which it shows as a QR code.
//  2. The owner scans it, signs up / logs in on the website, picks an existing shop or creates one, a business
//     type and a plan, and approves (POST /api/v1/web/device-codes/approve). Only a pending, unexpired code can be
//     decided, exactly once.
//  3. The kassa polls POST /api/v1/device/token (device_code + the SAME device id and fingerprint) every
//     `interval` seconds. Once approved, the first poll mints the kassa's device session for the chosen shop and
//     returns it (status "approved"); the code is then consumed. No credential is ever stored in device_codes.
//
// Brute force: 32^6 codes, 15 minutes, failed website lookups are limited per account and per IP, code requests
// and polls per IP, polls per code. Requires PostgreSQL (accounts, sessions, device_codes).
const (
	userCodeLen          = 6
	deviceCodeTTL        = 15 * time.Minute
	devicePollInterval   = 5 // seconds
	deviceSlowInterval   = 10
	deviceStartPerMinute = 6
	deviceStartPerHour   = 30
	devicePollPerMinute  = 120 // per IP (several kassas of a shop share one NAT address)
	devicePollPerCode    = 30  // per code and minute: twice the advertised rate before "slow_down"
	deviceLookupFails    = 10  // failed website lookups per account / 15 min
	deviceLookupFailsIP  = 20  // failed website lookups per IP / 15 min
	deviceLookupWindow   = 15 * time.Minute
	maxDeviceCodeLen     = 128
)

// deviceBusinessTypes are the module registry codes a shop can be onboarded as (the registry itself is being
// built in parallel; only the code is stored here).
var deviceBusinessTypes = []struct{ Code, Name string }{
	{"grocery", "Oziq-ovqat do'koni"},
	{"cafe", "Kafe / restoran"},
	{"fastfood", "Fast-food"},
	{"clothing", "Kiyim-kechak do'koni"},
	{"building", "Qurilish mollari"},
}

// devicePlans mirror the seeded plans table (migration 029). No payment yet: the choice is recorded, the shop
// runs its trial.
var devicePlans = []struct{ Code, Name string }{
	{"bepul", "Bepul"},
	{"dokon", "Do'kon"},
	{"biznes", "Biznes"},
	{"tarmoq", "Tarmoq"},
}

func knownBusinessType(c string) bool {
	for _, b := range deviceBusinessTypes {
		if b.Code == c {
			return true
		}
	}
	return false
}

func knownPlan(c string) bool {
	for _, p := range devicePlans {
		if p.Code == c {
			return true
		}
	}
	return false
}

type deviceState struct {
	startMin  *hitLimiter
	startHour *hitLimiter
	pollIP    *hitLimiter
	pollCode  *hitLimiter
	lookup    *failLimiter
}

func (a *API) devices() *deviceState {
	a.deviceInit.Do(func() {
		a.deviceSt = &deviceState{
			startMin:  newHitLimiter(time.Minute),
			startHour: newHitLimiter(time.Hour),
			pollIP:    newHitLimiter(time.Minute),
			pollCode:  newHitLimiter(time.Minute),
			lookup:    newFailLimiter(deviceLookupWindow),
		}
	})
	return a.deviceSt
}

// deviceCodeStore returns the onboarding store, or answers 501 (no PostgreSQL) / 503 (no license signer).
func (a *API) deviceCodeStore(w http.ResponseWriter) (db.DeviceCodeStore, bool) {
	ds, ok := a.Store.(db.DeviceCodeStore)
	if !ok || !a.multiShop() {
		authErr(w, http.StatusNotImplemented, "accounts_require_postgresql")
		return nil, false
	}
	if a.License == nil || a.License.ShopTokenKey() == nil {
		authErr(w, http.StatusServiceUnavailable, "license_not_configured")
		return nil, false
	}
	return ds, true
}

// newUserCode returns 6 symbols of linkAlphabet (no 0/O/1/I; 32 symbols, so byte&31 is unbiased).
func newUserCode() (string, error) {
	var raw [userCodeLen]byte
	if _, err := rand.Read(raw[:]); err != nil {
		return "", err
	}
	out := make([]byte, userCodeLen)
	for i, b := range raw {
		out[i] = linkAlphabet[b&31]
	}
	return string(out), nil
}

// normalizeUserCode uppercases and drops spaces / dashes; anything else that is not in the alphabet makes the
// code invalid ("" is returned).
func normalizeUserCode(in string) string {
	norm := normalizeLinkCode(in)
	if len(norm) != userCodeLen {
		return ""
	}
	for _, c := range norm {
		if !strings.ContainsRune(linkAlphabet, c) {
			return ""
		}
	}
	return norm
}

// fingerprintHash is the SHA-256 (hex) of the cleaned fingerprint's canonical JSON (map keys sorted).
func fingerprintHash(fp license.Fingerprint) (string, error) {
	clean, err := license.CleanFingerprint(fp)
	if err != nil {
		return "", err
	}
	raw, err := json.Marshal(clean)
	if err != nil {
		return "", err
	}
	sum := sha256.Sum256(raw)
	return hex.EncodeToString(sum[:]), nil
}

// verificationBase is the website the owner opens (the first allowed web origin, https://baribiz.uz by default).
func (a *API) verificationBase() string {
	return strings.TrimRight(a.webOrigins()[0], "/") + "/ulash"
}

type deviceCodeRequest struct {
	DeviceID    string              `json:"device_id"`
	DeviceName  string              `json:"device_name"`
	Fingerprint license.Fingerprint `json:"fingerprint"`
}

func (a *API) handleDeviceCodeStart(w http.ResponseWriter, r *http.Request) {
	ds, ok := a.deviceCodeStore(w)
	if !ok {
		return
	}
	var body deviceCodeRequest
	r.Body = http.MaxBytesReader(w, r.Body, maxLicenseBody)
	if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
		authErr(w, http.StatusBadRequest, "bad_request")
		return
	}
	did := strings.TrimSpace(body.DeviceID)
	if len(did) < 8 || !validDeviceID(did) || strings.ContainsAny(did, " \t") {
		authErr(w, http.StatusBadRequest, "invalid_device_id")
		return
	}
	fph, err := fingerprintHash(body.Fingerprint)
	if err != nil {
		authErr(w, http.StatusBadRequest, "fingerprint_invalid")
		return
	}
	name, ok := cleanText(body.DeviceName, 60)
	if !ok {
		name = "Kassa"
	}
	st := a.devices()
	key := "i:" + a.clientKey(r)
	if ok, wait := st.startMin.take(key, deviceStartPerMinute); !ok {
		tooMany(w, wait)
		return
	}
	if ok, wait := st.startHour.take(key, deviceStartPerHour); !ok {
		tooMany(w, wait)
		return
	}
	secret, err := randomB64(32)
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return
	}
	hash := sha256.Sum256([]byte(secret))
	now := a.nowWeb().UTC()
	var dc db.DeviceCode
	for try := 0; ; try++ {
		code, err := newUserCode()
		if err != nil {
			authErr(w, http.StatusInternalServerError, "internal_error")
			return
		}
		dc, err = ds.CreateDeviceCode(r.Context(), db.DeviceCode{
			UserCode: code, DeviceID: did, DeviceName: name, Kind: "pos", FingerprintHash: fph,
			IPMasked: maskIP(a.clientIP(r)), CreatedAt: now, ExpiresAt: now.Add(deviceCodeTTL),
		}, hash[:])
		if err == nil {
			break
		}
		if errors.Is(err, db.ErrUserCodeTaken) && try < 4 {
			continue
		}
		if !writeBusy(w, err) {
			log.Printf("[device] create code failed: %v", err)
			authErr(w, http.StatusInternalServerError, "internal_error")
		}
		return
	}
	base := a.verificationBase()
	writeJSON(w, http.StatusOK, map[string]any{
		"device_code":               secret,
		"user_code":                 dc.UserCode,
		"verification_url":          base,
		"verification_url_complete": base + "?code=" + url.QueryEscape(dc.UserCode),
		"expires_in":                int(deviceCodeTTL.Seconds()),
		"interval":                  devicePollInterval,
	})
}

type devicePollRequest struct {
	DeviceCode  string              `json:"device_code"`
	DeviceID    string              `json:"device_id"`
	Fingerprint license.Fingerprint `json:"fingerprint"`
}

// devicePollState answers a poll without credentials.
func devicePollState(w http.ResponseWriter, status string, extra map[string]any) {
	out := map[string]any{"status": status}
	for k, v := range extra {
		out[k] = v
	}
	writeJSON(w, http.StatusOK, out)
}

func (a *API) handleDeviceCodePoll(w http.ResponseWriter, r *http.Request) {
	ds, ok := a.deviceCodeStore(w)
	if !ok {
		return
	}
	st := a.devices()
	if ok, wait := st.pollIP.take("i:"+a.clientKey(r), devicePollPerMinute); !ok {
		tooMany(w, wait)
		return
	}
	var body devicePollRequest
	r.Body = http.MaxBytesReader(w, r.Body, maxLicenseBody)
	if err := json.NewDecoder(r.Body).Decode(&body); err != nil || body.DeviceCode == "" || len(body.DeviceCode) > maxDeviceCodeLen {
		authErr(w, http.StatusBadRequest, "bad_request")
		return
	}
	// Unknown code, another device or another machine: all look like an expired code (no oracle).
	expired := func() { devicePollState(w, "expired", nil) }
	fph, err := fingerprintHash(body.Fingerprint)
	if err != nil {
		expired()
		return
	}
	hash := sha256.Sum256([]byte(body.DeviceCode))
	ctx := r.Context()
	dc, err := ds.DeviceCodeByHash(ctx, hash[:])
	if err != nil {
		if errors.Is(err, db.ErrDeviceCodeNotFound) {
			expired()
		} else if !writeBusy(w, err) {
			authErr(w, http.StatusInternalServerError, "internal_error")
		}
		return
	}
	did := strings.TrimSpace(body.DeviceID)
	if subtle.ConstantTimeCompare([]byte(did), []byte(dc.DeviceID)) != 1 ||
		subtle.ConstantTimeCompare([]byte(fph), []byte(dc.FingerprintHash)) != 1 {
		expired()
		return
	}
	if ok, _ := st.pollCode.take("c:"+dc.ID, devicePollPerCode); !ok {
		devicePollState(w, "slow_down", map[string]any{"interval": deviceSlowInterval})
		return
	}
	now := a.nowWeb().UTC()
	switch dc.Status {
	case db.DeviceCodePending:
		if !now.Before(dc.ExpiresAt) {
			expired()
			return
		}
		devicePollState(w, "pending", map[string]any{"interval": devicePollInterval, "expires_in": int(dc.ExpiresAt.Sub(now).Seconds())})
		return
	case db.DeviceCodeDenied:
		devicePollState(w, "denied", nil)
		return
	case db.DeviceCodeApproved:
	default: // consumed: delivered once already
		expired()
		return
	}
	// Approved: consume first (exactly one poll gets the credentials), then mint; a failed mint puts it back.
	got, err := ds.ConsumeDeviceCode(ctx, dc.ID, now)
	if err != nil {
		if !writeBusy(w, err) {
			authErr(w, http.StatusInternalServerError, "internal_error")
		}
		return
	}
	if !got {
		expired()
		return
	}
	undo := func() {
		if err := ds.UnconsumeDeviceCode(ctx, dc.ID); err != nil {
			log.Printf("[device] unconsume failed: %v", err)
		}
	}
	if a.License.CheckShop(dc.ShopID) != nil {
		undo()
		authErr(w, http.StatusForbidden, "shop_unavailable")
		return
	}
	tok, err := a.mintToken(ctx, dc.ShopID, deviceInfo{ID: dc.DeviceID, Name: dc.DeviceName, Kind: "pos"}, "device_code", maskIP(a.clientIP(r)))
	if err != nil {
		undo()
		writeMintError(w, err)
		return
	}
	name := ""
	if ss, ok := a.Store.(db.SignupStore); ok {
		if n, err := ss.ShopStoreName(ctx, dc.ShopID); err == nil {
			name = n
		}
	}
	info := a.License.ShopInfo(dc.ShopID)
	lic := webLicenseJSON{State: info.State, Plan: info.Plan, DaysLeft: info.DaysLeft}
	if info.EndsAt != nil {
		e := info.EndsAt.Format(time.RFC3339)
		lic.ExpiresAt = &e
	}
	writeJSON(w, http.StatusOK, map[string]any{
		"status": "approved", "shop_id": dc.ShopID, "store_name": name, "sync_url": a.PublicBaseURL, "sync_token": tok,
		"business_type": dc.BusinessType, "plan": dc.PlanCode, "license": lic,
	})
}

// liveCodeFor resolves a user code typed / scanned on the website. Failed lookups count toward the per-account
// and per-IP limits (reserved before the lookup, refunded on success). It answers every error itself.
func (a *API) liveCodeFor(w http.ResponseWriter, r *http.Request, s *webSess, ds db.DeviceCodeStore, raw string) (db.DeviceCode, bool) {
	lim := a.devices().lookup
	kAcc, kIP := "a:"+s.AccountID, "i:"+a.clientKey(r)
	if ok, wait := lim.reserve(kAcc, deviceLookupFails); !ok {
		tooMany(w, wait)
		return db.DeviceCode{}, false
	}
	if ok, wait := lim.reserve(kIP, deviceLookupFailsIP); !ok {
		lim.refund(kAcc)
		tooMany(w, wait)
		return db.DeviceCode{}, false
	}
	code := normalizeUserCode(raw)
	if code == "" {
		authErr(w, http.StatusNotFound, "invalid_or_expired")
		return db.DeviceCode{}, false
	}
	dc, err := ds.LiveDeviceCode(r.Context(), code, a.nowWeb().UTC())
	if err != nil {
		if errors.Is(err, db.ErrDeviceCodeNotFound) {
			authErr(w, http.StatusNotFound, "invalid_or_expired")
		} else if !writeBusy(w, err) {
			authErr(w, http.StatusInternalServerError, "internal_error")
		}
		return db.DeviceCode{}, false
	}
	lim.refund(kAcc)
	lim.refund(kIP)
	return dc, true
}

type codeNameJSON struct {
	Code string `json:"code"`
	Name string `json:"name"`
}

func (a *API) handleWebDeviceCodeInfo(w http.ResponseWriter, r *http.Request, s *webSess) {
	ds, ok := a.deviceCodeStore(w)
	if !ok {
		return
	}
	dc, ok := a.liveCodeFor(w, r, s, ds, r.URL.Query().Get("code"))
	if !ok {
		return
	}
	list, err := s.acc.ListAccountShops(r.Context(), s.AccountID)
	if err != nil {
		authErr(w, http.StatusInternalServerError, "internal_error")
		return
	}
	tail := dc.DeviceID
	if len(tail) > 4 {
		tail = tail[len(tail)-4:]
	}
	now := a.nowWeb().UTC()
	types := make([]codeNameJSON, 0, len(deviceBusinessTypes))
	for _, b := range deviceBusinessTypes {
		types = append(types, codeNameJSON(b))
	}
	plans := make([]codeNameJSON, 0, len(devicePlans))
	for _, p := range devicePlans {
		plans = append(plans, codeNameJSON(p))
	}
	writeJSON(w, http.StatusOK, map[string]any{
		"user_code": dc.UserCode, "device_name": dc.DeviceName, "device_kind": dc.Kind, "device_id_tail": tail,
		"ip": dc.IPMasked, "requested_seconds_ago": int(now.Sub(dc.CreatedAt).Seconds()),
		"expires_in": int(dc.ExpiresAt.Sub(now).Seconds()), "shops": webShops(list),
		"business_types": types, "plans": plans,
	})
}

func (a *API) handleWebDeviceCodeApprove(w http.ResponseWriter, r *http.Request, s *webSess) {
	ds, ok := a.deviceCodeStore(w)
	if !ok {
		return
	}
	var body struct {
		Code         string `json:"code"`
		ShopID       string `json:"shop_id"`
		StoreName    string `json:"store_name"`
		BusinessType string `json:"business_type"`
		Plan         string `json:"plan"`
	}
	if !readWebBody(w, r, &body) {
		return
	}
	if !knownBusinessType(body.BusinessType) {
		authErr(w, http.StatusBadRequest, "invalid_business_type")
		return
	}
	if !knownPlan(body.Plan) {
		authErr(w, http.StatusBadRequest, "invalid_plan")
		return
	}
	shopID := strings.TrimSpace(body.ShopID)
	storeName := ""
	if shopID == "" { // a new shop: validate the name before the code is looked up (no shop on a bad request)
		n, ok := validStoreName(w, body.StoreName)
		if !ok {
			return
		}
		storeName = n
	}
	dc, ok := a.liveCodeFor(w, r, s, ds, body.Code)
	if !ok {
		return
	}
	ctx := r.Context()
	if shopID != "" {
		// Tenant isolation: only one of the account's own shops (404, never 403, for anything else).
		list, err := s.acc.ListAccountShops(ctx, s.AccountID)
		if err != nil {
			authErr(w, http.StatusInternalServerError, "internal_error")
			return
		}
		found := false
		for _, x := range list {
			if x.ShopID == shopID {
				found, storeName = true, x.StoreName
			}
		}
		if !found {
			authErr(w, http.StatusNotFound, "not_found")
			return
		}
		if n, err := s.store.ShopDeviceCount(ctx, shopID); err != nil {
			authErr(w, http.StatusInternalServerError, "internal_error")
			return
		} else if n >= db.MaxDevicesPerShop {
			authErr(w, http.StatusConflict, "too_many_devices")
			return
		}
	} else {
		id, ok := a.createAccountShop(w, r, s, storeName)
		if !ok {
			return
		}
		shopID = id
	}
	if a.License.CheckShop(shopID) != nil {
		authErr(w, http.StatusForbidden, "shop_unavailable")
		return
	}
	ip := maskIP(a.clientIP(r))
	done, err := ds.ApproveDeviceCode(ctx, dc.ID, db.DeviceCodeDecision{
		AccountID: s.AccountID, ShopID: shopID, StoreName: storeName, BusinessType: body.BusinessType,
		PlanCode: body.Plan, Actor: "account:" + s.AccountID, IPMasked: ip,
	}, a.nowWeb().UTC())
	if err != nil {
		if !writeBusy(w, err) {
			log.Printf("[device] approve failed: %v", err)
			authErr(w, http.StatusInternalServerError, "internal_error")
		}
		return
	}
	if !done { // decided or expired in the meantime (single use)
		authErr(w, http.StatusNotFound, "invalid_or_expired")
		return
	}
	log.Printf("[device] onboarding code approved shop=%s ip=%s", shopID, ip)
	writeJSON(w, http.StatusOK, map[string]any{"ok": true, "shop_id": shopID, "store_name": storeName,
		"business_type": body.BusinessType, "plan": body.Plan})
}

func (a *API) handleWebDeviceCodeDeny(w http.ResponseWriter, r *http.Request, s *webSess) {
	ds, ok := a.deviceCodeStore(w)
	if !ok {
		return
	}
	var body struct {
		Code string `json:"code"`
	}
	if !readWebBody(w, r, &body) {
		return
	}
	dc, ok := a.liveCodeFor(w, r, s, ds, body.Code)
	if !ok {
		return
	}
	done, err := ds.DenyDeviceCode(r.Context(), dc.ID, s.AccountID, "account:"+s.AccountID, maskIP(a.clientIP(r)), a.nowWeb().UTC())
	if err != nil {
		if !writeBusy(w, err) {
			authErr(w, http.StatusInternalServerError, "internal_error")
		}
		return
	}
	if !done {
		authErr(w, http.StatusNotFound, "invalid_or_expired")
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true})
}
