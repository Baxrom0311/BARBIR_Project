package handlers

import (
	"bytes"
	"context"
	"crypto/subtle"
	"encoding/json"
	"log"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

const webOrigin = "https://baribiz.uz"

type memWebSess struct {
	db.WebSession
	hash    []byte
	revoked *time.Time
}

// memWeb is an in-memory db.WebStore (the real one is PostgreSQL; see TestPostgresWeb*).
type memWeb struct {
	mu   sync.Mutex
	n    int
	list []*memWebSess
	acct *memAccounts
}

func (m *memWeb) CreateWebSession(_ context.Context, s db.WebSession, hash []byte) (db.WebSession, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.n++
	s.ID = "00000000-0000-4000-9000-" + strings.Repeat("0", 12-len(itoa(m.n))) + itoa(m.n)
	s.LastSeen = s.CreatedAt
	m.list = append(m.list, &memWebSess{WebSession: s, hash: append([]byte(nil), hash...)})
	return s, nil
}

func itoa(n int) string { b, _ := json.Marshal(n); return string(b) }

func (m *memWeb) LookupWebSession(_ context.Context, hash []byte) (db.WebSession, []byte, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, x := range m.list {
		if subtle.ConstantTimeCompare(x.hash, hash) == 1 {
			out := x.WebSession
			out.Revoked = x.revoked != nil
			for _, a := range m.acct.byTel {
				if a.ID == out.AccountID {
					out.Phone = a.Phone
				}
			}
			return out, x.hash, nil
		}
	}
	return db.WebSession{}, nil, db.ErrWebSessionNotFound
}

func (m *memWeb) ExtendWebSession(_ context.Context, id string, seen, exp time.Time) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, x := range m.list {
		if x.ID == id {
			x.LastSeen, x.ExpiresAt = seen, exp
		}
	}
	return nil
}

func (m *memWeb) ListWebSessions(_ context.Context, acc string, now time.Time) ([]db.WebSession, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	out := []db.WebSession{}
	for _, x := range m.list {
		if x.AccountID == acc && x.revoked == nil && x.ExpiresAt.After(now) {
			out = append(out, x.WebSession)
		}
	}
	return out, nil
}

func (m *memWeb) RevokeWebSession(_ context.Context, acc, id string, now time.Time) (bool, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, x := range m.list {
		if x.ID == id && x.AccountID == acc {
			if x.revoked == nil {
				x.revoked = &now
			}
			return true, nil
		}
	}
	return false, nil
}

func (m *memWeb) PurgeWebSessions(_ context.Context, cutoff time.Time) (int, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	kept, n := m.list[:0], 0
	for _, x := range m.list {
		if x.ExpiresAt.Before(cutoff) || (x.revoked != nil && x.revoked.Before(cutoff)) {
			n++
			continue
		}
		kept = append(kept, x)
	}
	m.list = kept
	return n, nil
}

func (m *memWeb) ShopDeviceCount(context.Context, string) (int, error) { return 0, nil }

func (m *memWeb) CountAccountShopsSince(_ context.Context, acc string, _ time.Time) (int, error) {
	m.acct.mu.Lock()
	defer m.acct.mu.Unlock()
	if n := len(m.acct.shops[acc]); n > 0 {
		return n - 1, nil // every shop of a test account was linked "now"; the first one is not counted
	}
	return 0, nil
}

type webRepo struct {
	*sessRepo
	*memWeb
}

type webEnv struct {
	a   *API
	h   http.Handler
	now time.Time
	mu  sync.Mutex
	web *memWeb
}

func newWebEnv(t *testing.T) *webEnv {
	t.Helper()
	a, _ := sessAPI(t)
	repo := a.Store.(*sessRepo)
	e := &webEnv{now: time.Date(2026, 12, 20, 10, 0, 0, 0, time.UTC), web: &memWeb{acct: repo.memAccounts}}
	a.Store = &webRepo{repo, e.web}
	a.webNow = func() time.Time { e.mu.Lock(); defer e.mu.Unlock(); return e.now }
	e.a, e.h = a, a.Routes()
	return e
}

func (e *webEnv) advance(d time.Duration) { e.mu.Lock(); e.now = e.now.Add(d); e.mu.Unlock() }

type wopt struct {
	cookie, origin, ctype string
	noOrigin, noCtype     bool
	remote                string
}

func (e *webEnv) do(method, path string, body any, o wopt) *httptest.ResponseRecorder {
	var raw []byte
	if body != nil {
		raw, _ = json.Marshal(body)
	}
	req := httptest.NewRequest(method, path, bytes.NewReader(raw))
	req.RemoteAddr = "6.6.6.6:4000"
	if o.remote != "" {
		req.RemoteAddr = o.remote
	}
	if !o.noOrigin {
		req.Header.Set("Origin", webOrigin)
		if o.origin != "" {
			req.Header.Set("Origin", o.origin)
		}
	}
	if !o.noCtype {
		req.Header.Set("Content-Type", "application/json")
		if o.ctype != "" {
			req.Header.Set("Content-Type", o.ctype)
		}
	}
	if o.cookie != "" {
		req.AddCookie(&http.Cookie{Name: "bz_web", Value: o.cookie})
	}
	rec := httptest.NewRecorder()
	e.h.ServeHTTP(rec, req)
	return rec
}

func cookieOf(rec *httptest.ResponseRecorder) *http.Cookie {
	for _, c := range rec.Result().Cookies() {
		if c.Name == "bz_web" {
			return c
		}
	}
	return nil
}

func noLeak(t *testing.T, rec *httptest.ResponseRecorder) {
	t.Helper()
	body := rec.Body.String()
	for _, bad := range []string{"sync_token", "sync_url", "bd1.", "bz1.", "token_hash", "password"} {
		if strings.Contains(body, bad) {
			t.Fatalf("web response leaks %q: %s", bad, body)
		}
	}
}

func (e *webEnv) register(t *testing.T, phone, store, remote string) string {
	t.Helper()
	rec := e.do("POST", "/api/v1/web/auth/register", map[string]any{"phone": phone, "password": "secret-pass", "store_name": store}, wopt{remote: remote})
	if rec.Code != 200 {
		t.Fatalf("register: %d %s", rec.Code, rec.Body)
	}
	noLeak(t, rec)
	c := cookieOf(rec)
	if c == nil || c.Value == "" {
		t.Fatalf("no cookie: %v", rec.Header())
	}
	return c.Value
}

func (e *webEnv) login(t *testing.T, phone string) string {
	t.Helper()
	rec := e.do("POST", "/api/v1/web/auth/login", map[string]any{"phone": phone, "password": "secret-pass"}, wopt{})
	if rec.Code != 200 {
		t.Fatalf("login: %d %s", rec.Code, rec.Body)
	}
	noLeak(t, rec)
	return cookieOf(rec).Value
}

type meResp struct {
	AccountID string `json:"account_id"`
	Phone     string `json:"phone"`
	Shops     []struct {
		ShopID    string `json:"shop_id"`
		StoreName string `json:"store_name"`
		License   struct {
			State     string  `json:"state"`
			Plan      string  `json:"plan"`
			ExpiresAt *string `json:"expires_at"`
			DaysLeft  *int    `json:"days_left"`
		} `json:"license"`
		Devices struct {
			Active int `json:"active"`
			Limit  int `json:"limit"`
		} `json:"devices"`
	} `json:"shops"`
}

func (e *webEnv) me(t *testing.T, cookie string) meResp {
	t.Helper()
	rec := e.do("GET", "/api/v1/web/me", nil, wopt{cookie: cookie, noOrigin: true, noCtype: true})
	if rec.Code != 200 {
		t.Fatalf("me: %d %s", rec.Code, rec.Body)
	}
	noLeak(t, rec)
	var m meResp
	_ = json.Unmarshal(rec.Body.Bytes(), &m)
	return m
}

func TestWebRegisterLoginLogoutFlow(t *testing.T) {
	e := newWebEnv(t)
	cookie := e.register(t, "+998901234567", "Magazin Bir", "")
	rec := e.do("POST", "/api/v1/web/auth/register", map[string]any{"phone": "+998901234567", "password": "secret-pass", "store_name": "Magazin Ikki"}, wopt{remote: "7.7.7.7:1"})
	if rec.Code != 409 || errCode(rec) != "phone_taken" || cookieOf(rec) != nil {
		t.Fatalf("dup register: %d %s", rec.Code, rec.Body)
	}
	// cookie attributes
	rec = e.do("POST", "/api/v1/web/auth/login", map[string]any{"phone": "+998901234567", "password": "secret-pass"}, wopt{})
	c := cookieOf(rec)
	if c == nil || !c.HttpOnly || !c.Secure || c.SameSite != http.SameSiteLaxMode || c.Path != "/" || c.MaxAge != 7*24*3600 {
		t.Fatalf("cookie attrs: %+v", c)
	}
	var lr struct {
		Phone string `json:"phone"`
		Shops []struct {
			ShopID    string `json:"shop_id"`
			StoreName string `json:"store_name"`
		} `json:"shops"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &lr)
	if lr.Phone != "+998901234567" || len(lr.Shops) != 1 || lr.Shops[0].StoreName != "Magazin Bir" || !strings.HasPrefix(lr.Shops[0].ShopID, "trial-") {
		t.Fatalf("login body: %s", rec.Body)
	}
	if rec.Header().Get("Cache-Control") != "no-store" || rec.Header().Get("Access-Control-Allow-Origin") != "" {
		t.Fatalf("headers: %v", rec.Header())
	}
	// /me
	m := e.me(t, cookie)
	if m.Phone != "+998901234567" || m.AccountID == "" || len(m.Shops) != 1 {
		t.Fatalf("me: %+v", m)
	}
	s := m.Shops[0]
	if s.License.State != "trial" || s.License.Plan != "trial" || s.License.DaysLeft == nil || *s.License.DaysLeft != 15 || s.License.ExpiresAt == nil || s.Devices.Limit != 20 {
		t.Fatalf("me shop: %+v", s)
	}
	// wrong password / unknown phone
	for _, ph := range []string{"+998901234567", "+998909999999"} {
		rec = e.do("POST", "/api/v1/web/auth/login", map[string]any{"phone": ph, "password": "wrong-pass-1"}, wopt{})
		if rec.Code != 401 || errCode(rec) != "invalid_credentials" || cookieOf(rec) != nil {
			t.Fatalf("bad login %s: %d %s", ph, rec.Code, rec.Body)
		}
	}
	// logout revokes and clears
	rec = e.do("POST", "/api/v1/web/auth/logout", nil, wopt{cookie: cookie})
	if rec.Code != 200 {
		t.Fatalf("logout: %d", rec.Code)
	}
	if c := cookieOf(rec); c == nil || c.MaxAge >= 0 || c.Value != "" {
		t.Fatalf("logout cookie not cleared: %+v", c)
	}
	rec = e.do("GET", "/api/v1/web/me", nil, wopt{cookie: cookie, noOrigin: true, noCtype: true})
	if rec.Code != 401 || errCode(rec) != "not_logged_in" {
		t.Fatalf("revoked session: %d %s", rec.Code, rec.Body)
	}
	if c := cookieOf(rec); c == nil || c.MaxAge >= 0 {
		t.Fatalf("401 must clear the cookie: %+v", c)
	}
	// logout without a session is still 200
	if rec = e.do("POST", "/api/v1/web/auth/logout", nil, wopt{}); rec.Code != 200 {
		t.Fatalf("anonymous logout: %d", rec.Code)
	}
	// garbage cookies
	for _, bad := range []string{"x", strings.Repeat("A", 43), strings.Repeat("A", 500), "***"} {
		if rec = e.do("GET", "/api/v1/web/me", nil, wopt{cookie: bad, noOrigin: true}); rec.Code != 401 || errCode(rec) != "not_logged_in" {
			t.Fatalf("garbage cookie %q: %d", bad, rec.Code)
		}
	}
	if rec = e.do("GET", "/api/v1/web/me", nil, wopt{noOrigin: true}); rec.Code != 401 {
		t.Fatalf("no cookie: %d", rec.Code)
	}
}

func TestWebSlidingExpiryAndAbsoluteCap(t *testing.T) {
	e := newWebEnv(t)
	cookie := e.register(t, "+998901234567", "Magazin", "")
	get := func() *httptest.ResponseRecorder {
		return e.do("GET", "/api/v1/web/me", nil, wopt{cookie: cookie, noOrigin: true})
	}
	e.advance(30 * time.Minute)
	if rec := get(); rec.Code != 200 || cookieOf(rec) != nil {
		t.Fatalf("within the hour must not renew: %d %v", rec.Code, rec.Header())
	}
	e.advance(31 * time.Minute) // 61 minutes after creation
	rec := get()
	c := cookieOf(rec)
	if rec.Code != 200 || c == nil || c.MaxAge != 7*24*3600 {
		t.Fatalf("renewal: %d %+v", rec.Code, c)
	}
	// keep it alive by visiting every 6 days: still valid after 24 days
	for i := 0; i < 4; i++ {
		e.advance(6 * 24 * time.Hour)
		if rec := get(); rec.Code != 200 {
			t.Fatalf("day %d: %d", 6*(i+1), rec.Code)
		}
	}
	// 24 days + ~1h in: next renewal is capped to the 30 day limit (about 5d23h left, not 7d)
	e.advance(5*24*time.Hour + 20*time.Hour) // ~29d21h
	rec = get()
	c = cookieOf(rec)
	if rec.Code != 200 || c == nil || c.MaxAge >= 7*24*3600 || c.MaxAge <= 0 {
		t.Fatalf("capped renewal: %d %+v", rec.Code, c)
	}
	e.advance(4 * time.Hour) // past created+30d
	if rec := get(); rec.Code != 401 || errCode(rec) != "not_logged_in" {
		t.Fatalf("absolute cap: %d %s", rec.Code, rec.Body)
	}
	// plain idle expiry
	cookie = e.login(t, "+998901234567")
	e.advance(7*24*time.Hour + time.Minute)
	if rec := get(); rec.Code != 401 {
		t.Fatalf("idle expiry: %d", rec.Code)
	}
}

func TestWebOriginAndContentType(t *testing.T) {
	e := newWebEnv(t)
	cookie := e.register(t, "+998901234567", "Magazin", "")
	body := map[string]any{"store_name": "Yangi do'kon"}
	cases := map[string]wopt{
		"missing origin":  {cookie: cookie, noOrigin: true},
		"foreign origin":  {cookie: cookie, origin: "https://evil.example"},
		"suffix origin":   {cookie: cookie, origin: "https://baribiz.uz.evil.example"},
		"http origin":     {cookie: cookie, origin: "http://baribiz.uz"},
		"null origin":     {cookie: cookie, origin: "null"},
		"dev not allowed": {cookie: cookie, origin: "http://localhost:5173"},
	}
	for name, o := range cases {
		for _, req := range [][3]string{{"POST", "/api/v1/web/shops"}, {"DELETE", "/api/v1/web/sessions/x"}, {"POST", "/api/v1/web/auth/login"}, {"POST", "/api/v1/web/auth/logout"}} {
			rec := e.do(req[0], req[1], body, o)
			if rec.Code != 403 || errCode(rec) != "bad_origin" {
				t.Fatalf("%s %s %s: %d %s", name, req[0], req[1], rec.Code, rec.Body)
			}
		}
	}
	for _, ct := range []string{"text/plain", "application/x-www-form-urlencoded", "multipart/form-data", ""} {
		rec := e.do("POST", "/api/v1/web/shops", body, wopt{cookie: cookie, ctype: ct, noCtype: ct == ""})
		if rec.Code != 415 {
			t.Fatalf("content type %q: %d %s", ct, rec.Code, rec.Body)
		}
	}
	if rec := e.do("POST", "/api/v1/web/shops", body, wopt{cookie: cookie, ctype: "application/json; charset=utf-8"}); rec.Code != 200 {
		t.Fatalf("json with charset: %d %s", rec.Code, rec.Body)
	}
	// GET never needs Origin / content type and never changes state
	if rec := e.do("GET", "/api/v1/web/me", nil, wopt{cookie: cookie, noOrigin: true, noCtype: true}); rec.Code != 200 {
		t.Fatalf("GET: %d", rec.Code)
	}
	// dev origin only with WEB_DEV
	e.a.WebDev = true
	if rec := e.do("POST", "/api/v1/web/shops", map[string]any{"store_name": "Dev do'kon"}, wopt{cookie: cookie, origin: "http://localhost:5173"}); rec.Code != 200 {
		t.Fatalf("dev origin: %d %s", rec.Code, rec.Body)
	}
	// configurable origins
	e.a.WebDev = false
	e.a.WebAllowedOrigins = []string{"https://a.example", "https://b.example"}
	if rec := e.do("POST", "/api/v1/web/auth/logout", nil, wopt{origin: "https://b.example"}); rec.Code != 200 {
		t.Fatalf("custom origin: %d", rec.Code)
	}
	if rec := e.do("POST", "/api/v1/web/auth/logout", nil, wopt{origin: webOrigin}); rec.Code != 403 {
		t.Fatalf("default origin must be replaced: %d", rec.Code)
	}
}

func TestWebNoCORSAndNoStore(t *testing.T) {
	e := newWebEnv(t)
	for _, method := range []string{"GET", "OPTIONS"} {
		req := httptest.NewRequest(method, "/api/v1/web/me", nil)
		req.Header.Set("Origin", "https://evil.example")
		rec := httptest.NewRecorder()
		e.h.ServeHTTP(rec, req)
		for h := range rec.Header() {
			if strings.HasPrefix(h, "Access-Control-") {
				t.Fatalf("%s: CORS header %s on web route", method, h)
			}
		}
		if rec.Header().Get("Cache-Control") != "no-store" {
			t.Fatalf("%s: cache-control %q", method, rec.Header().Get("Cache-Control"))
		}
	}
	// the rest of the API keeps its CORS behaviour
	req := httptest.NewRequest("GET", "/health", nil)
	rec := httptest.NewRecorder()
	e.h.ServeHTTP(rec, req)
	if rec.Header().Get("Access-Control-Allow-Origin") != "*" {
		t.Fatal("global CORS changed")
	}
}

func TestWebTenantIsolation(t *testing.T) {
	e := newWebEnv(t)
	ca := e.register(t, "+998901111111", "A do'kon", "7.0.0.1:1")
	cb := e.register(t, "+998902222222", "B do'kon", "7.0.0.2:1")
	shopA := e.me(t, ca).Shops[0].ShopID
	shopB := e.me(t, cb).Shops[0].ShopID
	if shopA == shopB {
		t.Fatal("same shop")
	}
	// one device session per shop (as a login on a POS would create)
	mint := func(shop, dev string) string {
		tok, err := e.a.mintToken(context.Background(), shop, deviceInfo{ID: dev, Name: "Kassa " + dev, Kind: "pos"}, "login", "1.2.x.x")
		if err != nil {
			t.Fatal(err)
		}
		return strings.Split(tok, ".")[1]
	}
	sa, sb := mint(shopA, "dev-a"), mint(shopB, "dev-b")

	rec := e.do("GET", "/api/v1/web/shops/"+shopA+"/sessions", nil, wopt{cookie: ca, noOrigin: true})
	if rec.Code != 200 || !strings.Contains(rec.Body.String(), sa) || strings.Contains(rec.Body.String(), sb) {
		t.Fatalf("own shop: %d %s", rec.Code, rec.Body)
	}
	noLeak(t, rec)
	// A cannot see or touch B's shop: 404, not 403
	for _, req := range [][2]string{
		{"GET", "/api/v1/web/shops/" + shopB + "/sessions"},
		{"DELETE", "/api/v1/web/shops/" + shopB + "/sessions/" + sb},
	} {
		rec = e.do(req[0], req[1], nil, wopt{cookie: ca})
		if rec.Code != 404 {
			t.Fatalf("%s %s: %d %s", req[0], req[1], rec.Code, rec.Body)
		}
	}
	// a B session id addressed through A's own shop is also 404 and stays active
	if rec = e.do("DELETE", "/api/v1/web/shops/"+shopA+"/sessions/"+sb, nil, wopt{cookie: ca}); rec.Code != 404 {
		t.Fatalf("cross id: %d", rec.Code)
	}
	if rec = e.do("GET", "/api/v1/web/shops/"+shopB+"/sessions", nil, wopt{cookie: cb, noOrigin: true}); !strings.Contains(rec.Body.String(), sb) {
		t.Fatalf("B session lost: %s", rec.Body)
	}
	// unknown shop is indistinguishable
	if rec = e.do("GET", "/api/v1/web/shops/nope/sessions", nil, wopt{cookie: ca, noOrigin: true}); rec.Code != 404 {
		t.Fatalf("unknown shop: %d", rec.Code)
	}
	// A revokes its own device session; the device token stops working
	if rec = e.do("DELETE", "/api/v1/web/shops/"+shopA+"/sessions/"+sa, nil, wopt{cookie: ca}); rec.Code != 200 {
		t.Fatalf("own revoke: %d %s", rec.Code, rec.Body)
	}
	if rec = e.do("DELETE", "/api/v1/web/shops/"+shopA+"/sessions/"+sa, nil, wopt{cookie: ca}); rec.Code != 404 && rec.Code != 200 {
		t.Fatalf("repeat revoke: %d", rec.Code)
	}
	// web sessions are per account too
	var la struct {
		Sessions []struct {
			ID      string `json:"id"`
			Current bool   `json:"current"`
		} `json:"sessions"`
	}
	rec = e.do("GET", "/api/v1/web/sessions", nil, wopt{cookie: cb, noOrigin: true})
	_ = json.Unmarshal(rec.Body.Bytes(), &la)
	if len(la.Sessions) != 1 || !la.Sessions[0].Current {
		t.Fatalf("B web sessions: %s", rec.Body)
	}
	if rec = e.do("DELETE", "/api/v1/web/sessions/"+la.Sessions[0].ID, nil, wopt{cookie: ca}); rec.Code != 404 {
		t.Fatalf("A revoked B's web session: %d", rec.Code)
	}
	if e.me(t, cb).Phone != "+998902222222" {
		t.Fatal("B lost its session")
	}
}

func TestWebLegacyDevicesListed(t *testing.T) {
	e := newWebEnv(t)
	c := e.register(t, "+998901234567", "Magazin", "")
	shop := e.me(t, c).Shops[0].ShopID
	// kassa pushed with an old shop token: it exists in the devices registry (no device session)
	rec := e.do("GET", "/api/v1/web/shops/"+shop+"/sessions", nil, wopt{cookie: c, noOrigin: true})
	var r struct {
		Sessions      []any           `json:"sessions"`
		LegacyDevices []models.Device `json:"legacy_devices"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &r)
	if rec.Code != 200 || r.Sessions == nil || r.LegacyDevices == nil {
		t.Fatalf("shape: %d %s", rec.Code, rec.Body)
	}
}

func TestWebSessionsListAndRevoke(t *testing.T) {
	e := newWebEnv(t)
	c1 := e.register(t, "+998901234567", "Magazin", "")
	e.advance(time.Minute)
	c2 := e.login(t, "+998901234567")
	var l struct {
		Sessions []struct {
			ID       string `json:"id"`
			IPMasked string `json:"ip_masked"`
			Current  bool   `json:"current"`
		} `json:"sessions"`
	}
	rec := e.do("GET", "/api/v1/web/sessions", nil, wopt{cookie: c1, noOrigin: true})
	_ = json.Unmarshal(rec.Body.Bytes(), &l)
	if len(l.Sessions) != 2 {
		t.Fatalf("list: %s", rec.Body)
	}
	var other string
	for _, s := range l.Sessions {
		if s.IPMasked != "6.6.x.x" {
			t.Fatalf("ip not masked: %+v", s)
		}
		if !s.Current {
			other = s.ID
		}
	}
	if rec = e.do("DELETE", "/api/v1/web/sessions/"+other, nil, wopt{cookie: c1}); rec.Code != 200 {
		t.Fatalf("revoke: %d %s", rec.Code, rec.Body)
	}
	if rec = e.do("GET", "/api/v1/web/me", nil, wopt{cookie: c2, noOrigin: true}); rec.Code != 401 {
		t.Fatalf("revoked cookie still works: %d", rec.Code)
	}
	if rec = e.do("DELETE", "/api/v1/web/sessions/00000000-0000-4000-9000-999999999999", nil, wopt{cookie: c1}); rec.Code != 404 {
		t.Fatalf("unknown id: %d", rec.Code)
	}
	if e.me(t, c1).Phone == "" {
		t.Fatal("current session gone")
	}
}

func TestWebSharesThrottlingWithAuthLogin(t *testing.T) {
	e := newWebEnv(t)
	e.register(t, "+998901234567", "Magazin", "5.5.5.5:1")
	bad := map[string]any{"phone": "+998901234567", "password": "wrong-pass-1"}
	// 5 wrong attempts from the same client: half on the website, half on /auth/login
	for i := 0; i < 5; i++ {
		var rec *httptest.ResponseRecorder
		if i%2 == 0 {
			rec = e.do("POST", "/api/v1/web/auth/login", bad, wopt{remote: "5.5.5.5:1"})
		} else {
			rec = post(e.h, "/api/v1/auth/login", "", bad)
		}
		if rec.Code != 401 {
			t.Fatalf("attempt %d: %d %s", i, rec.Code, rec.Body)
		}
	}
	rec := e.do("POST", "/api/v1/web/auth/login", map[string]any{"phone": "+998901234567", "password": "secret-pass"}, wopt{remote: "5.5.5.5:1"})
	if rec.Code != 429 || errCode(rec) != "too_many_attempts" || rec.Header().Get("Retry-After") == "" || cookieOf(rec) != nil {
		t.Fatalf("web must be throttled: %d %s", rec.Code, rec.Body)
	}
	if rec = post(e.h, "/api/v1/auth/login", "", map[string]any{"phone": "+998901234567", "password": "secret-pass"}); rec.Code != 429 {
		t.Fatalf("/auth/login must share the bucket: %d", rec.Code)
	}
	// another client is unaffected; success resets its own bucket
	rec = e.do("POST", "/api/v1/web/auth/login", map[string]any{"phone": "+998901234567", "password": "secret-pass"}, wopt{remote: "8.8.8.8:1"})
	if rec.Code != 200 {
		t.Fatalf("other client: %d %s", rec.Code, rec.Body)
	}
}

func TestWebSignupSharesLimitsWithSignup(t *testing.T) {
	e := newWebEnv(t)
	for i := 0; i < signupMaxPerIP; i++ {
		phone := "+99890123450" + string(rune('0'+i))
		if i%2 == 0 {
			e.register(t, phone, "Magazin", "5.5.5.5:1")
		} else if rec := post(e.h, "/api/v1/auth/signup", "", signupBody(phone)); rec.Code != 200 {
			t.Fatalf("signup %d: %d %s", i, rec.Code, rec.Body)
		}
	}
	rec := e.do("POST", "/api/v1/web/auth/register", map[string]any{"phone": "+998901234599", "password": "secret-pass", "store_name": "Magazin"}, wopt{remote: "5.5.5.5:1"})
	if rec.Code != 429 {
		t.Fatalf("per-IP signup limit: %d %s", rec.Code, rec.Body)
	}
	// validation parity with /auth/signup
	for _, b := range []map[string]any{
		{"phone": "+998901234598", "password": "short", "store_name": "Magazin"},
		{"phone": "+998901234598", "password": "secret-pass", "store_name": "X"},
		{"phone": "12", "password": "secret-pass", "store_name": "Magazin"},
	} {
		if rec = e.do("POST", "/api/v1/web/auth/register", b, wopt{remote: "9.9.9.9:1"}); rec.Code != 400 {
			t.Fatalf("validation %v: %d", b, rec.Code)
		}
	}
}

func TestWebShopCaps(t *testing.T) {
	e := newWebEnv(t)
	c := e.register(t, "+998901234567", "Magazin", "")
	add := func() *httptest.ResponseRecorder {
		return e.do("POST", "/api/v1/web/shops", map[string]any{"store_name": "Filial"}, wopt{cookie: c})
	}
	for i := 0; i < webMaxShopsDay; i++ {
		rec := add()
		if rec.Code != 200 {
			t.Fatalf("add %d: %d %s", i, rec.Code, rec.Body)
		}
		noLeak(t, rec)
		var s struct {
			ShopID    string `json:"shop_id"`
			StoreName string `json:"store_name"`
		}
		_ = json.Unmarshal(rec.Body.Bytes(), &s)
		if !strings.HasPrefix(s.ShopID, "trial-") || s.StoreName != "Filial" {
			t.Fatalf("shop body: %s", rec.Body)
		}
	}
	if rec := add(); rec.Code != 429 || errCode(rec) != "too_many_shops_today" {
		t.Fatalf("daily cap: %d %s", rec.Code, rec.Body)
	}
	if n := len(e.me(t, c).Shops); n != 1+webMaxShopsDay {
		t.Fatalf("shops: %d", n)
	}
	// total cap (env WEB_MAX_SHOPS_PER_ACCOUNT)
	e.a.WebMaxShops = 4
	if rec := add(); rec.Code != 409 || errCode(rec) != "too_many_shops" {
		t.Fatalf("total cap: %d %s", rec.Code, rec.Body)
	}
	if rec := e.do("POST", "/api/v1/web/shops", map[string]any{"store_name": "F"}, wopt{cookie: c}); rec.Code != 400 {
		t.Fatalf("short name: %d", rec.Code)
	}
}

func TestWebTokensAndCookiesDoNotCross(t *testing.T) {
	e := newWebEnv(t)
	legacy, _ := registered(t, e.h, "1", "+998907654321")
	dev := loginSession(t, e.h, "+998907654321", nil)
	cookie := e.register(t, "+998901234567", "Magazin", "")
	e.a.LicenseAdminToken = "admin-token-0123456789-abcdefghij"
	for name, tok := range map[string]string{"device session": dev, "legacy shop token": legacy, "global sync token": e.a.SyncToken, "admin token": e.a.LicenseAdminToken} {
		req := httptest.NewRequest("GET", "/api/v1/web/me", nil)
		req.Header.Set("Authorization", "Bearer "+tok)
		rec := httptest.NewRecorder()
		e.h.ServeHTTP(rec, req)
		if rec.Code != 401 || errCode(rec) != "not_logged_in" {
			t.Fatalf("%s accepted on /web/me: %d", name, rec.Code)
		}
		if rec = e.do("DELETE", "/api/v1/web/sessions/x", nil, wopt{}); rec.Code != 401 {
			t.Fatalf("anonymous delete: %d", rec.Code)
		}
	}
	// the cookie is no credential for sync / device / admin endpoints
	for _, p := range [][2]string{
		{"GET", "/api/v1/sessions"}, {"GET", "/api/v1/sync/pull"}, {"GET", "/api/v1/products"},
		{"GET", "/api/v1/devices"}, {"POST", "/api/v1/sync/push"}, {"POST", "/api/v1/auth/logout"}, {"GET", "/api/v1/admin/licenses"},
	} {
		req := httptest.NewRequest(p[0], p[1], strings.NewReader("{}"))
		req.AddCookie(&http.Cookie{Name: "bz_web", Value: cookie})
		req.Header.Set("Origin", webOrigin)
		rec := httptest.NewRecorder()
		e.h.ServeHTTP(rec, req)
		if rec.Code != 401 && rec.Code != 403 {
			t.Fatalf("cookie accepted on %s %s: %d", p[0], p[1], rec.Code)
		}
	}
	// and the cookie value as a Bearer token is not accepted either
	if rec := authedReq(e.h, "GET", "/api/v1/products", cookie, nil); rec.Code != 401 {
		t.Fatalf("cookie as bearer: %d", rec.Code)
	}
}

func TestWebStoreWithoutAccountsOrWebSupport(t *testing.T) {
	a, _ := licAPI(t, "")
	h := a.Routes() // no store at all
	req := httptest.NewRequest("POST", "/api/v1/web/auth/login", strings.NewReader(`{"phone":"+998901234567","password":"secret-pass"}`))
	req.Header.Set("Origin", webOrigin)
	req.Header.Set("Content-Type", "application/json")
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	if rec.Code != 501 {
		t.Fatalf("no store: %d %s", rec.Code, rec.Body)
	}
}

func TestWebJanitorPurgesExpired(t *testing.T) {
	e := newWebEnv(t)
	e.register(t, "+998901234567", "Magazin", "")
	c2 := e.login(t, "+998901234567")
	e.advance(10 * 24 * time.Hour) // both expired 3 days ago
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() { e.a.RunWebJanitor(ctx); close(done) }()
	deadline := time.Now().Add(2 * time.Second)
	for time.Now().Before(deadline) {
		e.web.mu.Lock()
		n := len(e.web.list)
		e.web.mu.Unlock()
		if n == 0 {
			break
		}
		time.Sleep(10 * time.Millisecond)
	}
	cancel()
	<-done
	if len(e.web.list) != 0 {
		t.Fatalf("expired sessions kept: %d", len(e.web.list))
	}
	_ = c2
}

func TestWebNeverLogsSecrets(t *testing.T) {
	var buf bytes.Buffer
	log.SetOutput(&buf)
	defer log.SetOutput(os.Stderr)
	e := newWebEnv(t)
	cookie := e.register(t, "+998901234567", "Magazin", "")
	e.me(t, cookie)
	e.do("GET", "/api/v1/web/me", nil, wopt{cookie: "garbage", noOrigin: true})
	e.do("POST", "/api/v1/web/auth/login", map[string]any{"phone": "+998901234567", "password": "wrong-pass-1"}, wopt{})
	e.do("POST", "/api/v1/web/auth/logout", nil, wopt{cookie: cookie})
	out := buf.String()
	for _, secret := range []string{cookie, "secret-pass", "wrong-pass-1", "bz_web"} {
		if strings.Contains(out, secret) {
			t.Fatalf("log contains %q:\n%s", secret, out)
		}
	}
}
