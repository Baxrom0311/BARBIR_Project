package handlers

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"log"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/accounts"
	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/license"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

// memSessions is an in-memory db.SessionStore (the real one is PostgreSQL; see db TestPostgresSessions).
type memSessions struct {
	mu   sync.Mutex
	n    int
	list []*memSess
}

type memSess struct {
	db.Session
	hash []byte
}

func (m *memSessions) CreateSession(_ context.Context, s db.Session, hash []byte) (db.Session, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	devs := map[string]bool{}
	for _, x := range m.list {
		if x.ShopID == s.ShopID && !x.Revoked {
			if x.DeviceID == s.DeviceID {
				x.Revoked = true
			} else {
				devs[x.DeviceID] = true
			}
		}
	}
	if len(devs) >= db.MaxDevicesPerShop {
		return db.Session{}, db.ErrTooManyDevices
	}
	m.n++
	s.ID = fmt.Sprintf("00000000-0000-4000-8000-%012d", m.n)
	s.CreatedAt, s.LastSeen = time.Now(), time.Now()
	m.list = append(m.list, &memSess{Session: s, hash: append([]byte(nil), hash...)})
	return s, nil
}

func (m *memSessions) LookupSession(_ context.Context, id string) (db.Session, []byte, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, x := range m.list {
		if x.ID == id {
			return x.Session, x.hash, nil
		}
	}
	return db.Session{}, nil, db.ErrSessionNotFound
}

func (m *memSessions) TouchSession(_ context.Context, id, ip string) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, x := range m.list {
		if x.ID == id {
			x.LastIP, x.LastSeen = ip, time.Now()
		}
	}
	return nil
}

func (m *memSessions) ListSessions(ctx context.Context) ([]db.Session, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	out := []db.Session{}
	for _, x := range m.list {
		if x.ShopID == db.ShopFrom(ctx) && !x.Revoked {
			out = append(out, x.Session)
		}
	}
	return out, nil
}

func (m *memSessions) RevokeSession(ctx context.Context, id string) (bool, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, x := range m.list {
		if x.ID == id && x.ShopID == db.ShopFrom(ctx) {
			x.Revoked = true
			return true, nil
		}
	}
	return false, nil
}

func (m *memSessions) RevokeOtherSessions(ctx context.Context, keep string) (int, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	n := 0
	for _, x := range m.list {
		if x.ShopID == db.ShopFrom(ctx) && !x.Revoked && x.ID != keep {
			x.Revoked = true
			n++
		}
	}
	return n, nil
}

type sessRepo struct {
	*acctRepo
	*memSessions
}

// sessAPI is authAPI whose store also supports sessions (as PostgreSQL does).
func sessAPI(t *testing.T) (*API, http.Handler) {
	a, _ := authAPI(t)
	a.Store = &sessRepo{a.Store.(*acctRepo), &memSessions{}}
	a.shopCheckTTL = -1
	return a, a.Routes()
}

func reqFrom(h http.Handler, method, path, token, remote string, body any) *httptest.ResponseRecorder {
	var raw []byte
	if body != nil {
		raw, _ = json.Marshal(body)
	}
	req := httptest.NewRequest(method, path, bytes.NewReader(raw))
	req.RemoteAddr = remote
	if token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	return rec
}

type sessList struct {
	Sessions []struct {
		ID         string `json:"id"`
		DeviceName string `json:"device_name"`
		Kind       string `json:"kind"`
		IPMasked   string `json:"ip_masked"`
		Via        string `json:"via"`
		Current    bool   `json:"current"`
	} `json:"sessions"`
}

func listSessions(t *testing.T, h http.Handler, tok string) sessList {
	t.Helper()
	rec := authedReq(h, http.MethodGet, "/api/v1/sessions", tok, nil)
	if rec.Code != 200 {
		t.Fatalf("list sessions: %d %s", rec.Code, rec.Body)
	}
	if strings.Contains(strings.ToLower(rec.Body.String()), "hash") || strings.Contains(rec.Body.String(), "secret") {
		t.Fatalf("session list leaks token material: %s", rec.Body)
	}
	var l sessList
	_ = json.Unmarshal(rec.Body.Bytes(), &l)
	return l
}

// registered returns a shop's legacy token, its shop id and a phone account linked to it.
func registered(t *testing.T, h http.Handler, n, phone string) (tok, shop string) {
	t.Helper()
	tok, shop = newTrialToken(t, h, n)
	if rec := post(h, "/api/v1/auth/register", tok, map[string]any{"phone": phone, "password": "secret-pass", "store_name": "Magazin " + n}); rec.Code != 200 {
		t.Fatalf("register: %d %s", rec.Code, rec.Body)
	}
	return tok, shop
}

func loginSession(t *testing.T, h http.Handler, phone string, extra map[string]any) string {
	t.Helper()
	body := map[string]any{"phone": phone, "password": "secret-pass"}
	for k, v := range extra {
		body[k] = v
	}
	rec := post(h, "/api/v1/auth/login", "", body)
	r := decode(t, rec)
	if rec.Code != 200 || len(r.Shops) != 1 {
		t.Fatalf("login: %d %s", rec.Code, rec.Body)
	}
	return r.Shops[0].SyncToken
}

func TestSessionMintedByLoginAndOldTokenStillWorks(t *testing.T) {
	_, h := sessAPI(t)
	legacy, _ := registered(t, h, "1", "+998901234567")
	tok := loginSession(t, h, "+998901234567", map[string]any{"device_id": "pos-device-1", "device_name": "Kassa 1", "kind": "pos"})
	if !strings.HasPrefix(tok, "bd1.") || strings.Count(tok, ".") != 2 {
		t.Fatalf("new token format: %q", tok)
	}
	for name, tk := range map[string]string{"session": tok, "legacy": legacy} {
		if rec := authedReq(h, http.MethodGet, "/api/v1/products", tk, nil); rec.Code != 200 {
			t.Fatalf("%s token rejected: %d", name, rec.Code)
		}
	}
	l := listSessions(t, h, tok)
	if len(l.Sessions) != 1 || l.Sessions[0].DeviceName != "Kassa 1" || l.Sessions[0].Kind != "pos" || l.Sessions[0].Via != "login" ||
		!l.Sessions[0].Current || l.Sessions[0].IPMasked != "5.5.x.x" {
		t.Fatalf("sessions: %+v", l)
	}
	// the legacy token sees the same sessions but none is "current"
	if l := listSessions(t, h, legacy); len(l.Sessions) != 1 || l.Sessions[0].Current {
		t.Fatalf("legacy view: %+v", l)
	}
	// no device fields: random device id, name "Qurilma", kind unknown
	tok2 := loginSession(t, h, "+998901234567", nil)
	if l := listSessions(t, h, tok2); len(l.Sessions) != 2 {
		t.Fatalf("two devices: %+v", l)
	}
	for _, s := range listSessions(t, h, tok2).Sessions {
		if s.Current && (s.DeviceName != "Qurilma" || s.Kind != "unknown") {
			t.Fatalf("defaults: %+v", s)
		}
	}
	// a forged secret for a real session id is refused
	forged := tok[:strings.LastIndex(tok, ".")] + ".AAAA"
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", forged, nil); rec.Code != 401 || errCode(rec) != "unauthorized" {
		t.Fatalf("forged secret: %d %s", rec.Code, rec.Body)
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", "bd1.00000000-0000-4000-8000-999999999999.AAAA", nil); rec.Code != 401 {
		t.Fatalf("unknown session: %d", rec.Code)
	}
	// invalid explicit device id
	if rec := post(h, "/api/v1/auth/login", "", map[string]any{"phone": "+998901234567", "password": "secret-pass", "device_id": "bad\x01id"}); rec.Code != 400 {
		t.Fatalf("bad device id: %d", rec.Code)
	}
}

func TestSessionMintedBySignupClaimAndQR(t *testing.T) {
	_, h := sessAPI(t)
	// signup
	b := signupBody("+998901112233")
	b["device_id"], b["device_name"], b["kind"] = "phone-dev-1", "Telefon", "phone"
	rec := post(h, "/api/v1/auth/signup", "", b)
	r := decode(t, rec)
	if rec.Code != 200 || len(r.Shops) != 1 || !strings.HasPrefix(r.Shops[0].SyncToken, "bd1.") {
		t.Fatalf("signup: %d %s", rec.Code, rec.Body)
	}
	tok := r.Shops[0].SyncToken
	if l := listSessions(t, h, tok); len(l.Sessions) != 1 || l.Sessions[0].Via != "signup" || l.Sessions[0].Kind != "phone" || l.Sessions[0].DeviceName != "Telefon" {
		t.Fatalf("signup session: %+v", l)
	}
	// link claim
	code := offerCode(t, h, tok)
	rec = post(h, "/api/v1/auth/link/claim", "", map[string]any{"code": code, "device_id": "pos-dev-77", "device_name": "Kassa 2", "kind": "pos"})
	var c struct {
		SyncToken string `json:"sync_token"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &c)
	if rec.Code != 200 || !strings.HasPrefix(c.SyncToken, "bd1.") {
		t.Fatalf("claim: %d %s", rec.Code, rec.Body)
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", c.SyncToken, nil); rec.Code != 200 {
		t.Fatalf("claimed token: %d", rec.Code)
	}
	// claim without any device fields
	rec = post(h, "/api/v1/auth/link/claim", "", map[string]any{"code": offerCode(t, h, tok)})
	if rec.Code != 200 {
		t.Fatalf("bare claim: %d %s", rec.Code, rec.Body)
	}
	// QR: session belongs to the REQUESTING device
	rec = post(h, "/api/v1/auth/qr/start", "", map[string]any{"device_name": "Windows POS", "device_id": "dev-abcdef12", "kind": "pos"})
	var s qrStarted
	_ = json.Unmarshal(rec.Body.Bytes(), &s)
	if rec := qrApprove(h, tok, s, true); rec.Code != 200 || !strings.Contains(rec.Body.String(), `"store_name":"Magazin Yangi"`) {
		t.Fatalf("approve: %d %s", rec.Code, rec.Body)
	}
	var got map[string]any
	_ = json.Unmarshal(qrStatus(h, s).Body.Bytes(), &got)
	qrTok, _ := got["sync_token"].(string)
	if !strings.HasPrefix(qrTok, "bd1.") {
		t.Fatalf("qr token: %v", got)
	}
	found := false
	for _, x := range listSessions(t, h, qrTok).Sessions {
		if x.Via == "qr" && x.DeviceName == "Windows POS" && x.Kind == "pos" && x.Current {
			found = true
		}
	}
	if !found {
		t.Fatalf("qr session missing: %+v", listSessions(t, h, qrTok))
	}
	if n := len(listSessions(t, h, tok).Sessions); n != 4 {
		t.Fatalf("expected 4 sessions (signup, 2 claims, qr), got %d", n)
	}
}

func TestSessionRevokeLogoutAndRevokeOthers(t *testing.T) {
	_, h := sessAPI(t)
	registered(t, h, "1", "+998901234567")
	a := loginSession(t, h, "+998901234567", map[string]any{"device_id": "dev-aaaaaaaa", "device_name": "A"})
	b := loginSession(t, h, "+998901234567", map[string]any{"device_id": "dev-bbbbbbbb", "device_name": "B"})
	c := loginSession(t, h, "+998901234567", map[string]any{"device_id": "dev-cccccccc", "device_name": "C"})
	var bID string
	for _, s := range listSessions(t, h, a).Sessions {
		if s.DeviceName == "B" {
			bID = s.ID
		}
	}
	if rec := authedReq(h, http.MethodDelete, "/api/v1/sessions/"+bID, a, nil); rec.Code != 200 {
		t.Fatalf("revoke: %d %s", rec.Code, rec.Body)
	}
	for _, path := range []string{"/api/v1/products", "/api/v1/devices", "/api/v1/sessions"} {
		if rec := authedReq(h, http.MethodGet, path, b, nil); rec.Code != 401 || errCode(rec) != "session_revoked" {
			t.Fatalf("revoked on %s: %d %s", path, rec.Code, rec.Body)
		}
	}
	// pull with a revoked token
	req := httptest.NewRequest(http.MethodGet, "/api/v1/sync/pull", nil)
	req.Header.Set("Authorization", "Bearer "+b)
	req.Header.Set("X-Device-ID", "dev-bbbbbbbb")
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	if rec.Code != 401 || errCode(rec) != "session_revoked" {
		t.Fatalf("pull with revoked token: %d %s", rec.Code, rec.Body)
	}
	// revoking again, unknown / malformed ids
	if rec := authedReq(h, http.MethodDelete, "/api/v1/sessions/00000000-0000-4000-8000-000000009999", a, nil); rec.Code != 404 {
		t.Fatalf("unknown id: %d", rec.Code)
	}
	if rec := authedReq(h, http.MethodDelete, "/api/v1/sessions/not-a-uuid", a, nil); rec.Code != 404 {
		t.Fatalf("garbage id: %d", rec.Code)
	}
	// revoke-others keeps the caller
	d := loginSession(t, h, "+998901234567", map[string]any{"device_id": "dev-dddddddd", "device_name": "D"})
	rec = authedReq(h, http.MethodPost, "/api/v1/sessions/revoke-others", a, nil)
	if rec.Code != 200 || !strings.Contains(rec.Body.String(), `"revoked":2`) {
		t.Fatalf("revoke-others: %d %s", rec.Code, rec.Body)
	}
	for name, tk := range map[string]string{"c": c, "d": d} {
		if rec := authedReq(h, http.MethodGet, "/api/v1/products", tk, nil); rec.Code != 401 || errCode(rec) != "session_revoked" {
			t.Fatalf("%s after revoke-others: %d", name, rec.Code)
		}
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", a, nil); rec.Code != 200 {
		t.Fatalf("caller must survive: %d", rec.Code)
	}
	// logout revokes the caller's own session
	if rec := authedReq(h, http.MethodPost, "/api/v1/auth/logout", a, nil); rec.Code != 200 {
		t.Fatalf("logout: %d", rec.Code)
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", a, nil); rec.Code != 401 || errCode(rec) != "session_revoked" {
		t.Fatalf("after logout: %d %s", rec.Code, rec.Body)
	}
	// revoking yourself through DELETE is allowed too
	e := loginSession(t, h, "+998901234567", map[string]any{"device_id": "dev-eeeeeeee"})
	self := listSessions(t, h, e).Sessions[0].ID
	if rec := authedReq(h, http.MethodDelete, "/api/v1/sessions/"+self, e, nil); rec.Code != 200 {
		t.Fatalf("self revoke: %d", rec.Code)
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", e, nil); rec.Code != 401 {
		t.Fatalf("self revoked still works: %d", rec.Code)
	}
}

func TestLogoutWithLegacyTokenIsNoOp(t *testing.T) {
	_, h := sessAPI(t)
	legacy, _ := newTrialToken(t, h, "1")
	if rec := authedReq(h, http.MethodPost, "/api/v1/auth/logout", legacy, nil); rec.Code != 200 {
		t.Fatalf("legacy logout: %d", rec.Code)
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", legacy, nil); rec.Code != 200 {
		t.Fatalf("legacy token must keep working: %d", rec.Code)
	}
	if rec := authedReq(h, http.MethodPost, "/api/v1/auth/logout", "", nil); rec.Code != 401 {
		t.Fatalf("logout without token: %d", rec.Code)
	}
}

func TestSessionTenantIsolation(t *testing.T) {
	_, h := sessAPI(t)
	registered(t, h, "1", "+998901234567")
	registered(t, h, "2", "+998907654321")
	a := loginSession(t, h, "+998901234567", map[string]any{"device_id": "dev-aaaaaaaa"})
	bTok := loginSession(t, h, "+998907654321", map[string]any{"device_id": "dev-bbbbbbbb"})
	aID := listSessions(t, h, a).Sessions[0].ID
	if l := listSessions(t, h, bTok); len(l.Sessions) != 1 || l.Sessions[0].ID == aID {
		t.Fatalf("shop B sees: %+v", l)
	}
	if rec := authedReq(h, http.MethodDelete, "/api/v1/sessions/"+aID, bTok, nil); rec.Code != 404 {
		t.Fatalf("cross-shop revoke: %d", rec.Code)
	}
	if rec := authedReq(h, http.MethodPost, "/api/v1/sessions/revoke-others", bTok, nil); rec.Code != 200 {
		t.Fatalf("revoke-others: %d", rec.Code)
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", a, nil); rec.Code != 200 {
		t.Fatalf("shop A session must be untouched: %d", rec.Code)
	}
}

func TestSessionDeviceCap(t *testing.T) {
	_, h := sessAPI(t)
	registered(t, h, "1", "+998901234567")
	var first string
	for i := 0; i < db.MaxDevicesPerShop; i++ {
		tk := loginSession(t, h, "+998901234567", map[string]any{"device_id": fmt.Sprintf("dev-%08d", i)})
		if i == 0 {
			first = tk
		}
		// each login must stay under the per-(phone,ip) limit
		_ = tk
	}
	rec := post(h, "/api/v1/auth/login", "", map[string]any{"phone": "+998901234567", "password": "secret-pass", "device_id": "dev-overflow"})
	if rec.Code != 409 || errCode(rec) != "too_many_devices" {
		t.Fatalf("cap: %d %s", rec.Code, rec.Body)
	}
	// revoking one frees a slot
	id := listSessions(t, h, first).Sessions
	var firstID string
	for _, s := range id {
		if s.Current {
			firstID = s.ID
		}
	}
	authedReq(h, http.MethodDelete, "/api/v1/sessions/"+firstID, first, nil)
	if rec := post(h, "/api/v1/auth/login", "", map[string]any{"phone": "+998901234567", "password": "secret-pass", "device_id": "dev-overflow"}); rec.Code != 200 {
		t.Fatalf("after revoke: %d %s", rec.Code, rec.Body)
	}
}

func TestRevokedShopRefusedEverywhereButFineShopWithoutLicenseTokenIsNot(t *testing.T) {
	a, h := sessAPI(t)
	a.shopCheckTTL = 0 // exercise the default cache
	const admin = "admin-token-0123456789-abcdefghij"
	a.LicenseAdminToken = admin
	rec := post(h, "/api/v1/admin/licenses", admin, map[string]any{"customer": "T", "days": 30, "max_devices": 2})
	var lic license.License
	_ = json.Unmarshal(rec.Body.Bytes(), &lic)
	fpr := map[string]string{"machine_guid": hx("g"), "bios": hx("b"), "disk": hx("d")}
	rec = post(h, "/api/v1/license/activate", "", map[string]any{"key": lic.Key, "device_id": "dev1", "fingerprint": fpr})
	var act license.Result
	_ = json.Unmarshal(rec.Body.Bytes(), &act)
	legacy := act.SyncToken
	if rec := post(h, "/api/v1/auth/register", legacy, map[string]any{"phone": "+998901234567", "password": "secret-pass", "store_name": "Lic"}); rec.Code != 200 {
		t.Fatalf("register: %d %s", rec.Code, rec.Body)
	}
	sess := loginSession(t, h, "+998901234567", map[string]any{"device_id": "dev-aaaaaaaa"})
	otherLegacy, _ := newTrialToken(t, h, "2")
	paths := []string{"/api/v1/products", "/api/v1/devices", "/api/v1/dashboard/today", "/api/v1/sessions"}
	// healthy shops, no X-License-Token, enforcement off: nothing is refused (in particular no 402)
	for _, tk := range []string{legacy, sess, otherLegacy} {
		for _, p := range paths {
			if rec := authedReq(h, http.MethodGet, p, tk, nil); rec.Code != 200 {
				t.Fatalf("healthy shop %s: %d %s", p, rec.Code, rec.Body)
			}
		}
	}
	if err := a.License.Revoke(lic.Key); err != nil {
		t.Fatal(err)
	}
	// the verdict is cached for up to 30 s ...
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", legacy, nil); rec.Code != 200 {
		t.Fatalf("cache should hide the revocation briefly: %d", rec.Code)
	}
	a.shopCheckTTL = -1 // ... after which the registry is consulted
	for _, tk := range []string{legacy, sess} {
		for _, p := range paths {
			if rec := authedReq(h, http.MethodGet, p, tk, nil); rec.Code != 403 || errCode(rec) != "shop_revoked" {
				t.Fatalf("revoked shop %s: %d %s", p, rec.Code, rec.Body)
			}
		}
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", otherLegacy, nil); rec.Code != 200 {
		t.Fatalf("other shop affected: %d", rec.Code)
	}
}

func TestLegacyShopTokensCanBeSwitchedOff(t *testing.T) {
	a, h := sessAPI(t)
	legacy, _ := registered(t, h, "1", "+998901234567")
	sess := loginSession(t, h, "+998901234567", nil)
	a.DisableLegacyShopTokens = true
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", legacy, nil); rec.Code != 401 {
		t.Fatalf("legacy must be refused: %d", rec.Code)
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", sess, nil); rec.Code != 200 {
		t.Fatalf("session must work: %d", rec.Code)
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", "x-sync-token-0123456789", nil); rec.Code != 200 {
		t.Fatalf("global SYNC_TOKEN is separate: %d", rec.Code)
	}
}

// ---- QR match ----

func TestQRMatchNumber(t *testing.T) {
	_, h := sessAPI(t)
	tok, _ := registered(t, h, "1", "+998901234567")
	s := qrStart(t, h)
	var m int
	fmt.Sscanf(s.Match, "%d", &m)
	if m < 10 || m > 99 || len(s.Match) != 2 {
		t.Fatalf("match %q", s.Match)
	}
	// never exposed through the info endpoint
	rec := qrInfo(h, tok, s.Code)
	if rec.Code != 200 || strings.Contains(rec.Body.String(), s.Match) || strings.Contains(rec.Body.String(), "match") ||
		!strings.Contains(rec.Body.String(), `"device_kind"`) {
		t.Fatalf("info: %d %s", rec.Code, rec.Body)
	}
	wrong := fmt.Sprint((m-10+1)%90 + 10)
	if rec := qrApproveMatch(h, tok, s.Code, wrong, true); rec.Code != 400 || errCode(rec) != "match_failed" {
		t.Fatalf("wrong match: %d %s", rec.Code, rec.Body)
	}
	if rec := authedReq(h, http.MethodPost, "/api/v1/auth/qr/approve", tok, []byte(`{"code":"`+s.Code+`","approve":true}`)); rec.Code != 400 || errCode(rec) != "match_failed" {
		t.Fatalf("missing match: %d %s", rec.Code, rec.Body)
	}
	if rec := qrApproveMatch(h, tok, s.Code, "7", true); rec.Code != 400 || errCode(rec) != "match_failed" {
		t.Fatalf("third wrong match: %d %s", rec.Code, rec.Body)
	}
	// the third wrong attempt destroyed the request: even the right number gets 404 now
	if rec := qrApprove(h, tok, s, true); rec.Code != 404 || errCode(rec) != "invalid_or_expired" {
		t.Fatalf("after 3 strikes: %d %s", rec.Code, rec.Body)
	}
	if rec := qrStatus(h, s); rec.Code != 404 {
		t.Fatalf("status after destroy: %d", rec.Code)
	}
	// success path (also as JSON number) and deny without a match
	s = qrStart(t, h)
	var n int
	fmt.Sscanf(s.Match, "%d", &n)
	raw := []byte(fmt.Sprintf(`{"code":"%s","approve":true,"match":%d}`, s.Code, n))
	if rec := authedReq(h, http.MethodPost, "/api/v1/auth/qr/approve", tok, raw); rec.Code != 200 {
		t.Fatalf("numeric match: %d %s", rec.Code, rec.Body)
	}
	s = qrStart(t, h)
	raw = []byte(fmt.Sprintf(`{"code":"%s","approve":false}`, s.Code))
	if rec := authedReq(h, http.MethodPost, "/api/v1/auth/qr/approve", tok, raw); rec.Code != 200 {
		t.Fatalf("deny without match: %d %s", rec.Code, rec.Body)
	}
	// a wrong match does not decide the request: the right one still works afterwards
	s = qrStart(t, h)
	fmt.Sscanf(s.Match, "%d", &n)
	qrApproveMatch(h, tok, s.Code, fmt.Sprint((n-10+1)%90+10), true)
	if rec := qrApprove(h, tok, s, true); rec.Code != 200 {
		t.Fatalf("right after one wrong: %d %s", rec.Code, rec.Body)
	}
}

// ---- throttling ----

func countingAPI(t *testing.T) (*API, http.Handler, *atomic.Int32) {
	a, h := sessAPI(t)
	var n atomic.Int32
	a.verifyHook = func(pw, hash string) bool { n.Add(1); return accounts.VerifyPassword(pw, hash) }
	return a, h, &n
}

func TestThrottleReservesBeforeVerifying(t *testing.T) {
	_, h, verifies := countingAPI(t)
	registered(t, h, "1", "+998901234567")
	verifies.Store(0)
	var wg sync.WaitGroup
	var tooMany atomic.Int32
	for i := 0; i < 50; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			rec := post(h, "/api/v1/auth/login", "", map[string]any{"phone": "+998901234567", "password": "wrong-pass-1"})
			if rec.Code == 429 {
				tooMany.Add(1)
			}
		}()
	}
	wg.Wait()
	if v := verifies.Load(); v > 5 {
		t.Fatalf("%d verifications reached the hash stage, want <= 5", v)
	}
	if tooMany.Load() < 45 {
		t.Fatalf("only %d requests throttled", tooMany.Load())
	}
}

func TestThrottleSuccessGivesSlotsBackAndStrangerCannotLockOut(t *testing.T) {
	_, h := sessAPI(t)
	registered(t, h, "1", "+998901234567")
	// the owner logs in over and over from one address: successes never consume the budget
	for i := 0; i < 12; i++ {
		if rec := post(h, "/api/v1/auth/login", "", map[string]any{"phone": "+998901234567", "password": "secret-pass", "device_id": "dev-owner001"}); rec.Code != 200 {
			t.Fatalf("login %d: %d %s", i, rec.Code, rec.Body)
		}
	}
	// a stranger from ONE address burns only the (phone, ip) budget ...
	for i := 0; i < 5; i++ {
		reqFrom(h, "POST", "/api/v1/auth/login", "", "9.9.9.9:1", map[string]any{"phone": "+998901234567", "password": "nope-nope"})
	}
	if rec := reqFrom(h, "POST", "/api/v1/auth/login", "", "9.9.9.9:1", map[string]any{"phone": "+998901234567", "password": "nope-nope"}); rec.Code != 429 {
		t.Fatalf("stranger not throttled: %d", rec.Code)
	}
	// ... the owner from a different address still gets in
	if rec := reqFrom(h, "POST", "/api/v1/auth/login", "", "5.5.5.5:1", map[string]any{"phone": "+998901234567", "password": "secret-pass"}); rec.Code != 200 {
		t.Fatalf("owner locked out by a stranger: %d %s", rec.Code, rec.Body)
	}
}

func TestThrottleDistributedGuessingBoundedByPhoneCap(t *testing.T) {
	_, h := sessAPI(t)
	registered(t, h, "1", "+998901234567")
	blocked := false
	for i := 0; i < 8 && !blocked; i++ { // 8 addresses x 5 guesses = 40 > 30
		ip := fmt.Sprintf("7.7.7.%d:1", i+1)
		for j := 0; j < 5; j++ {
			rec := reqFrom(h, "POST", "/api/v1/auth/login", "", ip, map[string]any{"phone": "+998901234567", "password": "nope-nope"})
			if rec.Code == 429 {
				blocked = true
				if i < 6 {
					t.Fatalf("phone-wide cap hit too early (address %d, guess %d)", i, j)
				}
				break
			}
		}
	}
	if !blocked {
		t.Fatal("distributed guessing was never bounded")
	}
}

func TestIPv6ClientsKeyedByPrefix64(t *testing.T) {
	if limiterIP("2001:db8:1:2::1") != limiterIP("2001:db8:1:2:ffff:eeee:dddd:cccc") {
		t.Fatal("same /64 must share a key")
	}
	if limiterIP("2001:db8:1:2::1") == limiterIP("2001:db8:1:3::1") {
		t.Fatal("different /64 must differ")
	}
	if limiterIP("5.6.7.8") != "5.6.7.8" || limiterIP("::ffff:5.6.7.8") != "5.6.7.8" || limiterIP("junk") != "junk" {
		t.Fatal("ipv4 / garbage keys")
	}
	_, h := sessAPI(t)
	registered(t, h, "1", "+998901234567")
	for i := 0; i < 5; i++ { // five different addresses of ONE /64
		reqFrom(h, "POST", "/api/v1/auth/login", "", fmt.Sprintf("[2001:db8:1:2::%x]:1", i+1), map[string]any{"phone": "+998901234567", "password": "nope-nope"})
	}
	if rec := reqFrom(h, "POST", "/api/v1/auth/login", "", "[2001:db8:1:2:aaaa::1]:1", map[string]any{"phone": "+998901234567", "password": "nope-nope"}); rec.Code != 429 {
		t.Fatalf("same /64 not throttled together: %d", rec.Code)
	}
	if rec := reqFrom(h, "POST", "/api/v1/auth/login", "", "[2001:db8:1:9::1]:1", map[string]any{"phone": "+998901234567", "password": "secret-pass"}); rec.Code != 200 {
		t.Fatalf("other /64: %d", rec.Code)
	}
	// signup limiter uses the /64 too
	_, h = sessAPI(t)
	for i := 0; i < 5; i++ {
		rec := reqFrom(h, "POST", "/api/v1/auth/signup", "", fmt.Sprintf("[2001:db8:5:5::%x]:1", i+1), signupBody(fmt.Sprintf("+99890111220%d", i)))
		if rec.Code != 200 {
			t.Fatalf("signup %d: %d %s", i, rec.Code, rec.Body)
		}
	}
	if rec := reqFrom(h, "POST", "/api/v1/auth/signup", "", "[2001:db8:5:5:1::1]:1", signupBody("+998901112299")); rec.Code != 429 {
		t.Fatalf("signup /64: %d", rec.Code)
	}
}

func TestHashSemaphoreSaturationReturns503(t *testing.T) {
	a, h := sessAPI(t)
	registered(t, h, "1", "+998901234567")
	a.hashWait = 30 * time.Millisecond
	sem := a.hashSlots()
	for i := 0; i < hashConcurrency; i++ {
		sem <- struct{}{}
	}
	rec := post(h, "/api/v1/auth/login", "", map[string]any{"phone": "+998901234567", "password": "secret-pass"})
	if rec.Code != 503 || errCode(rec) != "busy" || rec.Header().Get("Retry-After") != "2" {
		t.Fatalf("saturated login: %d %s retry=%q", rec.Code, rec.Body, rec.Header().Get("Retry-After"))
	}
	rec = post(h, "/api/v1/auth/signup", "", signupBody("+998901112233"))
	if rec.Code != 503 || errCode(rec) != "busy" {
		t.Fatalf("saturated signup: %d %s", rec.Code, rec.Body)
	}
	// busy answers say nothing about the credentials: they must not consume the attempt budget
	for i := 0; i < 8; i++ {
		post(h, "/api/v1/auth/login", "", map[string]any{"phone": "+998901234567", "password": "secret-pass"})
	}
	for i := 0; i < hashConcurrency; i++ {
		<-sem
	}
	if rec := post(h, "/api/v1/auth/login", "", map[string]any{"phone": "+998901234567", "password": "secret-pass"}); rec.Code != 200 {
		t.Fatalf("after the burst: %d %s", rec.Code, rec.Body)
	}
}

// ---- quotas, headers, log hygiene ----

type limitRepo struct {
	db.Repository
	got int
}

func (l *limitRepo) ListProducts(ctx context.Context, q string, limit int) ([]models.Product, error) {
	l.got = limit
	return nil, nil
}

func TestProductsLimitCapped(t *testing.T) {
	a, h := authAPI(t)
	lr := &limitRepo{Repository: a.Store}
	a.Store = lr
	for q, want := range map[string]int{"": 200, "?limit=5000": 2000, "?limit=2000": 2000, "?limit=200": 200, "?limit=30": 30, "?limit=0": 200, "?limit=-4": 200} {
		if rec := authedReq(h, http.MethodGet, "/api/v1/products"+q, "x-sync-token-0123456789", nil); rec.Code != 200 || lr.got != want {
			t.Fatalf("%q: code %d limit %d, want %d", q, rec.Code, lr.got, want)
		}
	}
}

func TestSyncPushTokenBucketPerShop(t *testing.T) {
	_, h := authAPI(t)
	tokA, _ := newTrialToken(t, h, "1")
	tokB, _ := newTrialToken(t, h, "2")
	body := []byte(`{"events":[]}`)
	for i := 0; i < pushPerMinute; i++ {
		if rec := authedReq(h, http.MethodPost, "/api/v1/sync/push", tokA, body); rec.Code != 200 {
			t.Fatalf("push %d: %d %s", i, rec.Code, rec.Body)
		}
	}
	rec := authedReq(h, http.MethodPost, "/api/v1/sync/push", tokA, body)
	if rec.Code != 429 || rec.Header().Get("Retry-After") == "" {
		t.Fatalf("over the bucket: %d retry=%q", rec.Code, rec.Header().Get("Retry-After"))
	}
	if rec := authedReq(h, http.MethodPost, "/api/v1/sync/push", tokB, body); rec.Code != 200 {
		t.Fatalf("other shop must have its own bucket: %d", rec.Code)
	}
}

func TestCrashTelemetryPerDeviceQuota(t *testing.T) {
	_, h := authAPI(t)
	send := func(dev string) int {
		req := httptest.NewRequest(http.MethodPost, "/api/v1/telemetry/crash", strings.NewReader(`{"message":"boom"}`))
		req.RemoteAddr = "5.5.5.5:1"
		req.Header.Set("Authorization", "Bearer x-sync-token-0123456789")
		req.Header.Set("X-Device-ID", dev)
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, req)
		return rec.Code
	}
	for i := 0; i < crashPerHour; i++ {
		if c := send("pos-1"); c != 200 {
			t.Fatalf("crash %d: %d", i, c)
		}
	}
	if c := send("pos-1"); c != 429 {
		t.Fatalf("31st crash: %d", c)
	}
	if c := send("pos-2"); c != 200 {
		t.Fatalf("other device: %d", c)
	}
}

func TestSignupGlobalCap(t *testing.T) {
	a, h := authAPI(t)
	for i := 0; i < signupGlobalMax; i++ {
		a.signup().signupAll.take("all", signupGlobalMax)
	}
	rec := post(h, "/api/v1/auth/signup", "", signupBody("+998901112233"))
	if rec.Code != 429 || rec.Header().Get("Retry-After") == "" {
		t.Fatalf("global cap: %d %s", rec.Code, rec.Body)
	}
}

func TestSecurityHeaders(t *testing.T) {
	_, h := authAPI(t)
	rec := authedReq(h, http.MethodGet, "/api/v1/products", "x-sync-token-0123456789", nil)
	for k, v := range map[string]string{"X-Content-Type-Options": "nosniff", "Referrer-Policy": "no-referrer", "Cache-Control": "no-store"} {
		if rec.Header().Get(k) != v {
			t.Errorf("%s = %q, want %q", k, rec.Header().Get(k), v)
		}
	}
	// 401s carry them too
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", "bad", nil); rec.Header().Get("Cache-Control") != "no-store" {
		t.Error("error response without no-store")
	}
	docs := authedReq(h, http.MethodGet, "/api/docs", "", nil)
	if docs.Header().Get("Cache-Control") == "no-store" || docs.Header().Get("X-Content-Type-Options") != "nosniff" {
		t.Errorf("docs headers: %v", docs.Header())
	}
}

func TestAdminLogPathRedactsLicenseKey(t *testing.T) {
	if got := logPath("/api/v1/admin/licenses/ABCD-EFGH-1234/revoke"); got != "/api/v1/admin/licenses/{key}/revoke" {
		t.Fatalf("logPath: %s", got)
	}
	if logPath("/api/v1/admin/licenses") != "/api/v1/admin/licenses" || logPath("/api/v1/products") != "/api/v1/products" {
		t.Fatal("unrelated paths must be untouched")
	}
	var buf bytes.Buffer
	log.SetOutput(&buf)
	defer log.SetOutput(os.Stderr)
	_, h := licAPI(t, strings.Repeat("A", 32))
	rec := post(h, "/api/v1/admin/licenses", strings.Repeat("A", 32), map[string]any{"customer": "c", "days": 30, "max_devices": 1})
	var lic license.License
	_ = json.Unmarshal(rec.Body.Bytes(), &lic)
	post(h, "/api/v1/admin/licenses/"+lic.Key+"/extend", strings.Repeat("A", 32), map[string]any{"days": 5})
	if lic.Key == "" || strings.Contains(buf.String(), lic.Key) || !strings.Contains(buf.String(), "/api/v1/admin/licenses/{key}/extend") {
		t.Fatalf("license key leaked or path not redacted:\n%s", buf.String())
	}
}

func TestAdminTokenMinLengthAndFailLimiter(t *testing.T) {
	_, h := licAPI(t, strings.Repeat("B", 31))
	if rec := post(h, "/api/v1/admin/licenses", strings.Repeat("B", 31), map[string]any{"days": 1}); rec.Code != 503 {
		t.Fatalf("31-char admin token must keep the API disabled: %d", rec.Code)
	}
	good := strings.Repeat("C", 32)
	_, h = licAPI(t, good)
	if rec := post(h, "/api/v1/admin/licenses", good, map[string]any{"customer": "c", "days": 1, "max_devices": 1}); rec.Code != 201 {
		t.Fatalf("32-char token: %d %s", rec.Code, rec.Body)
	}
	for i := 0; i < 10; i++ {
		if rec := post(h, "/api/v1/admin/licenses", "wrong", map[string]any{}); rec.Code != 401 {
			t.Fatalf("wrong %d: %d", i, rec.Code)
		}
	}
	// the 11th attempt is throttled even with the right token (and a legit admin from elsewhere is fine)
	if rec := post(h, "/api/v1/admin/licenses", good, map[string]any{"customer": "c", "days": 1, "max_devices": 1}); rec.Code != 429 {
		t.Fatalf("after 10 failures: %d", rec.Code)
	}
	if rec := reqFrom(h, "POST", "/api/v1/admin/licenses", good, "8.8.8.8:1", map[string]any{"customer": "c", "days": 1, "max_devices": 1}); rec.Code != 201 {
		t.Fatalf("other client: %d", rec.Code)
	}
}

func TestSignupQRAndLinkNeverAlertTelegram(t *testing.T) {
	a, _ := sessAPI(t)
	var alerts atomic.Int32
	seed := make([]byte, 32)
	seed[1] = 9
	signer, _ := license.NewSigner(base64.StdEncoding.EncodeToString(seed))
	svc, err := license.NewService("", signer, func(string) { alerts.Add(1) })
	if err != nil {
		t.Fatal(err)
	}
	a.License = svc
	h := a.Routes()
	rec := post(h, "/api/v1/auth/signup", "", signupBody("+998901112233"))
	tok := decode(t, rec).Shops[0].SyncToken
	claim(h, offerCode(t, h, tok))
	s := qrStart(t, h)
	qrApprove(h, tok, s, true)
	time.Sleep(150 * time.Millisecond)
	if n := alerts.Load(); n != 0 {
		t.Fatalf("%d Telegram alerts from signup/link/QR, want 0", n)
	}
}
