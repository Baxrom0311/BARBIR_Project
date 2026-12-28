package handlers

import (
	"bytes"
	"context"
	"crypto/subtle"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
)

// memDeviceCodes is an in-memory db.DeviceCodeStore with the same state rules as the PostgreSQL one
// (see TestPostgresDeviceOnboarding for the real store).
type memDeviceCodes struct {
	mu      sync.Mutex
	n       int
	rows    []*memDeviceCode
	tenants map[string]db.DeviceCodeDecision
	audit   []string
}

type memDeviceCode struct {
	db.DeviceCode
	hash []byte
}

func (m *memDeviceCodes) CreateDeviceCode(_ context.Context, dc db.DeviceCode, hash []byte) (db.DeviceCode, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, r := range m.rows {
		if r.UserCode == dc.UserCode && (r.Status == db.DeviceCodePending || r.Status == db.DeviceCodeApproved) {
			return db.DeviceCode{}, db.ErrUserCodeTaken
		}
	}
	m.n++
	dc.ID = "00000000-0000-4000-8000-" + strings.Repeat("0", 12-len(itoa(m.n))) + itoa(m.n)
	dc.Status = db.DeviceCodePending
	m.rows = append(m.rows, &memDeviceCode{DeviceCode: dc, hash: append([]byte(nil), hash...)})
	return dc, nil
}

func (m *memDeviceCodes) DeviceCodeByHash(_ context.Context, hash []byte) (db.DeviceCode, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, r := range m.rows {
		if subtle.ConstantTimeCompare(r.hash, hash) == 1 {
			return r.DeviceCode, nil
		}
	}
	return db.DeviceCode{}, db.ErrDeviceCodeNotFound
}

func (m *memDeviceCodes) find(id string) *memDeviceCode {
	for _, r := range m.rows {
		if r.ID == id {
			return r
		}
	}
	return nil
}

func (m *memDeviceCodes) LiveDeviceCode(_ context.Context, code string, now time.Time) (db.DeviceCode, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, r := range m.rows {
		if r.UserCode == code && r.Status == db.DeviceCodePending && r.ExpiresAt.After(now) {
			return r.DeviceCode, nil
		}
	}
	return db.DeviceCode{}, db.ErrDeviceCodeNotFound
}

func (m *memDeviceCodes) ApproveDeviceCode(_ context.Context, id string, d db.DeviceCodeDecision, now time.Time) (bool, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	r := m.find(id)
	if r == nil || r.Status != db.DeviceCodePending || !r.ExpiresAt.After(now) {
		return false, nil
	}
	r.Status, r.AccountID, r.ShopID, r.BusinessType, r.PlanCode = db.DeviceCodeApproved, d.AccountID, d.ShopID, d.BusinessType, d.PlanCode
	if m.tenants == nil {
		m.tenants = map[string]db.DeviceCodeDecision{}
	}
	m.tenants[d.ShopID] = d
	m.audit = append(m.audit, "device_code.approve "+d.Actor+" "+d.ShopID)
	return true, nil
}

func (m *memDeviceCodes) DenyDeviceCode(_ context.Context, id, account, actor, _ string, now time.Time) (bool, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	r := m.find(id)
	if r == nil || r.Status != db.DeviceCodePending || !r.ExpiresAt.After(now) {
		return false, nil
	}
	r.Status, r.AccountID = db.DeviceCodeDenied, account
	m.audit = append(m.audit, "device_code.deny "+actor)
	return true, nil
}

func (m *memDeviceCodes) ConsumeDeviceCode(_ context.Context, id string, _ time.Time) (bool, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	r := m.find(id)
	if r == nil || r.Status != db.DeviceCodeApproved {
		return false, nil
	}
	r.Status = db.DeviceCodeConsumed
	return true, nil
}

func (m *memDeviceCodes) UnconsumeDeviceCode(_ context.Context, id string) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	if r := m.find(id); r != nil && r.Status == db.DeviceCodeConsumed {
		r.Status = db.DeviceCodeApproved
	}
	return nil
}

func (m *memDeviceCodes) PurgeDeviceCodes(_ context.Context, cutoff time.Time) (int, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	kept, n := m.rows[:0], 0
	for _, r := range m.rows {
		if r.ExpiresAt.Before(cutoff) {
			n++
			continue
		}
		kept = append(kept, r)
	}
	m.rows = kept
	return n, nil
}

type devRepo struct {
	*webRepo
	*memDeviceCodes
}

func newDevEnv(t *testing.T) (*webEnv, *memDeviceCodes) {
	t.Helper()
	e := newWebEnv(t)
	mem := &memDeviceCodes{}
	e.a.Store = &devRepo{e.a.Store.(*webRepo), mem}
	return e, mem
}

func devFP(n string) map[string]string {
	return map[string]string{"machine_guid": hx("g" + n), "bios": hx("b" + n), "disk": hx("d" + n)}
}

type devCodeResp struct {
	DeviceCode              string `json:"device_code"`
	UserCode                string `json:"user_code"`
	VerificationURL         string `json:"verification_url"`
	VerificationURLComplete string `json:"verification_url_complete"`
	ExpiresIn               int    `json:"expires_in"`
	Interval                int    `json:"interval"`
}

func devPost(h http.Handler, path, remote string, body any) *httptest.ResponseRecorder {
	raw, _ := json.Marshal(body)
	req := httptest.NewRequest(http.MethodPost, path, bytes.NewReader(raw))
	req.RemoteAddr = remote
	req.Header.Set("Content-Type", "application/json")
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	return rec
}

// newDeviceCode starts onboarding for device id `dev` with fingerprint devFP(n) from the given address.
func newDeviceCode(t *testing.T, h http.Handler, remote, dev, n string) devCodeResp {
	t.Helper()
	rec := devPost(h, "/api/v1/device/codes", remote, map[string]any{"device_id": dev, "device_name": "Kassa " + n, "fingerprint": devFP(n)})
	if rec.Code != http.StatusOK {
		t.Fatalf("device code: %d %s", rec.Code, rec.Body)
	}
	var c devCodeResp
	if err := json.Unmarshal(rec.Body.Bytes(), &c); err != nil || c.DeviceCode == "" || len(c.UserCode) != userCodeLen {
		t.Fatalf("device code body: %s", rec.Body)
	}
	return c
}

type devPollResp struct {
	Status       string `json:"status"`
	Interval     int    `json:"interval"`
	ShopID       string `json:"shop_id"`
	StoreName    string `json:"store_name"`
	SyncURL      string `json:"sync_url"`
	SyncToken    string `json:"sync_token"`
	BusinessType string `json:"business_type"`
	Plan         string `json:"plan"`
	License      struct {
		State string `json:"state"`
	} `json:"license"`
}

func pollDevice(t *testing.T, h http.Handler, c devCodeResp, dev, n string) devPollResp {
	t.Helper()
	rec := devPost(h, "/api/v1/device/token", "8.8.4.4:1", map[string]any{"device_code": c.DeviceCode, "device_id": dev, "fingerprint": devFP(n)})
	if rec.Code != http.StatusOK {
		t.Fatalf("poll: %d %s", rec.Code, rec.Body)
	}
	var p devPollResp
	_ = json.Unmarshal(rec.Body.Bytes(), &p)
	return p
}

func TestUserCodeFormat(t *testing.T) {
	seen := map[string]bool{}
	for i := 0; i < 200; i++ {
		c, err := newUserCode()
		if err != nil || len(c) != userCodeLen {
			t.Fatalf("code %q %v", c, err)
		}
		for _, r := range c {
			if !strings.ContainsRune(linkAlphabet, r) || strings.ContainsRune("01OI", r) {
				t.Fatalf("ambiguous / foreign symbol in %q", c)
			}
		}
		seen[c] = true
	}
	if len(seen) < 190 {
		t.Fatalf("codes repeat too often: %d distinct of 200", len(seen))
	}
	for in, want := range map[string]string{"k7m-q2p": "K7MQ2P", " K7M Q2P ": "K7MQ2P", "K7MQ2": "", "K7MQ2PX": "", "K0MQ2P": "", "K7MQ2!": ""} {
		if got := normalizeUserCode(in); got != want {
			t.Errorf("normalize(%q) = %q, want %q", in, got, want)
		}
	}
}

func TestFingerprintHashCanonical(t *testing.T) {
	a, err := fingerprintHash(devFP("1"))
	if err != nil || len(a) != 64 {
		t.Fatalf("hash %q %v", a, err)
	}
	upper := devFP("1")
	upper["bios"] = strings.ToUpper(upper["bios"])
	if b, _ := fingerprintHash(upper); b != a {
		t.Fatal("hash must not depend on case")
	}
	if c, _ := fingerprintHash(devFP("2")); c == a {
		t.Fatal("different machines must differ")
	}
	if _, err := fingerprintHash(map[string]string{"bios": hx("x")}); err == nil {
		t.Fatal("one component is not a fingerprint")
	}
}

func TestDeviceOnboardingFlow(t *testing.T) {
	e, mem := newDevEnv(t)
	cookie := e.register(t, "+998901112233", "Baraka Market", "7.7.0.1:1")
	c := newDeviceCode(t, e.h, "9.9.9.1:1", "kassa-dev-0001", "1")
	if c.Interval != devicePollInterval || c.ExpiresIn != 900 || c.VerificationURL != "https://baribiz.uz/ulash" ||
		c.VerificationURLComplete != "https://baribiz.uz/ulash?code="+c.UserCode {
		t.Fatalf("code: %+v", c)
	}
	// nothing secret at rest: the store keeps only the hash of device_code
	for _, r := range mem.rows {
		if bytes.Contains(r.hash, []byte(c.DeviceCode)) || r.FingerprintHash == "" || strings.Contains(r.FingerprintHash, hx("g1")) {
			t.Fatal("secret material stored")
		}
	}
	if p := pollDevice(t, e.h, c, "kassa-dev-0001", "1"); p.Status != "pending" || p.Interval != devicePollInterval || p.SyncToken != "" {
		t.Fatalf("pending: %+v", p)
	}
	// another device id or machine is never told anything
	if p := pollDevice(t, e.h, c, "kassa-dev-0002", "1"); p.Status != "expired" {
		t.Fatalf("other device: %+v", p)
	}
	if p := pollDevice(t, e.h, c, "kassa-dev-0001", "2"); p.Status != "expired" {
		t.Fatalf("other machine: %+v", p)
	}

	// the website shows the kassa and the account's shops
	rec := e.do("GET", "/api/v1/web/device-codes?code="+strings.ToLower(c.UserCode[:3])+"-"+c.UserCode[3:], nil, wopt{cookie: cookie, noOrigin: true, noCtype: true})
	if rec.Code != 200 {
		t.Fatalf("info: %d %s", rec.Code, rec.Body)
	}
	noLeak(t, rec)
	var info struct {
		UserCode   string         `json:"user_code"`
		DeviceName string         `json:"device_name"`
		Tail       string         `json:"device_id_tail"`
		IP         string         `json:"ip"`
		Shops      []webShopJSON  `json:"shops"`
		Types      []codeNameJSON `json:"business_types"`
		Plans      []codeNameJSON `json:"plans"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &info)
	if info.UserCode != c.UserCode || info.DeviceName != "Kassa 1" || info.Tail != "0001" || info.IP != "9.9.x.x" ||
		len(info.Shops) != 1 || info.Shops[0].StoreName != "Baraka Market" || len(info.Types) != 5 || len(info.Plans) != 4 {
		t.Fatalf("info body: %s", rec.Body)
	}

	// CSRF guard and validation
	if rec = e.do("POST", "/api/v1/web/device-codes/approve", map[string]any{"code": c.UserCode, "store_name": "Filial", "business_type": "grocery", "plan": "bepul"}, wopt{cookie: cookie, origin: "https://evil.example"}); rec.Code != 403 {
		t.Fatalf("bad origin: %d", rec.Code)
	}
	for _, b := range []map[string]any{
		{"code": c.UserCode, "store_name": "Filial", "business_type": "bank", "plan": "bepul"},
		{"code": c.UserCode, "store_name": "Filial", "business_type": "grocery", "plan": "gold"},
		{"code": c.UserCode, "store_name": " ", "business_type": "grocery", "plan": "bepul"},
	} {
		if rec = e.do("POST", "/api/v1/web/device-codes/approve", b, wopt{cookie: cookie}); rec.Code != 400 {
			t.Fatalf("invalid approve %v: %d %s", b, rec.Code, rec.Body)
		}
	}

	// approve into a NEW shop
	rec = e.do("POST", "/api/v1/web/device-codes/approve", map[string]any{"code": c.UserCode, "store_name": "Baraka Kafe", "business_type": "cafe", "plan": "biznes"}, wopt{cookie: cookie})
	if rec.Code != 200 {
		t.Fatalf("approve: %d %s", rec.Code, rec.Body)
	}
	noLeak(t, rec)
	var ap struct {
		ShopID string `json:"shop_id"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &ap)
	if !strings.HasPrefix(ap.ShopID, "trial-") || len(e.me(t, cookie).Shops) != 2 {
		t.Fatalf("approve body: %s", rec.Body)
	}
	if d := mem.tenants[ap.ShopID]; d.BusinessType != "cafe" || d.PlanCode != "biznes" || d.StoreName != "Baraka Kafe" || len(mem.audit) != 1 {
		t.Fatalf("tenant / audit: %+v %v", d, mem.audit)
	}
	// single use: the code cannot be decided again
	if rec = e.do("POST", "/api/v1/web/device-codes/approve", map[string]any{"code": c.UserCode, "store_name": "Boshqa", "business_type": "grocery", "plan": "bepul"}, wopt{cookie: cookie}); rec.Code != 404 {
		t.Fatalf("second approve: %d %s", rec.Code, rec.Body)
	}

	// the kassa picks up its credentials exactly once
	p := pollDevice(t, e.h, c, "kassa-dev-0001", "1")
	if p.Status != "approved" || p.ShopID != ap.ShopID || p.StoreName != "Baraka Kafe" || p.SyncURL != "https://sync.example" ||
		!strings.HasPrefix(p.SyncToken, "bd1.") || p.BusinessType != "cafe" || p.Plan != "biznes" || p.License.State != "trial" {
		t.Fatalf("approved: %+v", p)
	}
	if rec = authedReq(e.h, "GET", "/api/v1/products", p.SyncToken, nil); rec.Code != 200 {
		t.Fatalf("minted token: %d %s", rec.Code, rec.Body)
	}
	if p2 := pollDevice(t, e.h, c, "kassa-dev-0001", "1"); p2.Status != "expired" || p2.SyncToken != "" {
		t.Fatalf("second delivery: %+v", p2)
	}
}

func TestDeviceOnboardingExistingShopAndIsolation(t *testing.T) {
	e, _ := newDevEnv(t)
	ca := e.register(t, "+998901110011", "A dokon", "7.7.1.1:1")
	cb := e.register(t, "+998902220022", "B dokon", "7.7.1.2:1")
	shopA, shopB := e.me(t, ca).Shops[0].ShopID, e.me(t, cb).Shops[0].ShopID
	c := newDeviceCode(t, e.h, "9.9.9.2:1", "kassa-dev-0101", "a")
	// B cannot put the kassa into A's shop (404, never 403)
	rec := e.do("POST", "/api/v1/web/device-codes/approve", map[string]any{"code": c.UserCode, "shop_id": shopA, "business_type": "grocery", "plan": "bepul"}, wopt{cookie: cb})
	if rec.Code != 404 || errCode(rec) != "not_found" {
		t.Fatalf("foreign shop: %d %s", rec.Code, rec.Body)
	}
	// B's view of the code never lists A's shop
	rec = e.do("GET", "/api/v1/web/device-codes?code="+c.UserCode, nil, wopt{cookie: cb, noOrigin: true})
	if rec.Code != 200 || strings.Contains(rec.Body.String(), shopA) || !strings.Contains(rec.Body.String(), shopB) {
		t.Fatalf("B info: %d %s", rec.Code, rec.Body)
	}
	rec = e.do("POST", "/api/v1/web/device-codes/approve", map[string]any{"code": c.UserCode, "shop_id": shopA, "business_type": "building", "plan": "dokon"}, wopt{cookie: ca})
	if rec.Code != 200 {
		t.Fatalf("own shop: %d %s", rec.Code, rec.Body)
	}
	if p := pollDevice(t, e.h, c, "kassa-dev-0101", "a"); p.Status != "approved" || p.ShopID != shopA || p.StoreName != "A dokon" {
		t.Fatalf("poll: %+v", p)
	}
	if n := len(e.me(t, ca).Shops); n != 1 {
		t.Fatalf("an existing shop must not create a new one: %d", n)
	}
}

func TestDeviceOnboardingDenyAndExpiry(t *testing.T) {
	e, mem := newDevEnv(t)
	cookie := e.register(t, "+998903330033", "C dokon", "7.7.2.1:1")
	c := newDeviceCode(t, e.h, "9.9.9.3:1", "kassa-dev-0201", "c")
	if rec := e.do("POST", "/api/v1/web/device-codes/deny", map[string]any{"code": c.UserCode}, wopt{cookie: cookie}); rec.Code != 200 {
		t.Fatalf("deny: %d %s", rec.Code, rec.Body)
	}
	if p := pollDevice(t, e.h, c, "kassa-dev-0201", "c"); p.Status != "denied" {
		t.Fatalf("denied: %+v", p)
	}
	if rec := e.do("POST", "/api/v1/web/device-codes/approve", map[string]any{"code": c.UserCode, "store_name": "X dokon", "business_type": "grocery", "plan": "bepul"}, wopt{cookie: cookie}); rec.Code != 404 {
		t.Fatalf("approve after deny: %d", rec.Code)
	}
	if len(mem.audit) != 1 || !strings.HasPrefix(mem.audit[0], "device_code.deny account:") {
		t.Fatalf("audit: %v", mem.audit)
	}

	c2 := newDeviceCode(t, e.h, "9.9.9.3:1", "kassa-dev-0202", "d")
	e.advance(deviceCodeTTL + time.Second)
	if rec := e.do("GET", "/api/v1/web/device-codes?code="+c2.UserCode, nil, wopt{cookie: cookie, noOrigin: true}); rec.Code != 404 || errCode(rec) != "invalid_or_expired" {
		t.Fatalf("expired info: %d %s", rec.Code, rec.Body)
	}
	if p := pollDevice(t, e.h, c2, "kassa-dev-0202", "d"); p.Status != "expired" {
		t.Fatalf("expired poll: %+v", p)
	}
	if p := pollDevice(t, e.h, devCodeResp{DeviceCode: "no-such-code"}, "kassa-dev-0202", "d"); p.Status != "expired" {
		t.Fatalf("unknown code: %+v", p)
	}
	if n, _ := mem.PurgeDeviceCodes(context.Background(), e.now.Add(time.Hour)); n != 2 {
		t.Fatalf("purge: %d", n)
	}
}

func TestDeviceOnboardingLimits(t *testing.T) {
	e, _ := newDevEnv(t)
	cookie := e.register(t, "+998904440044", "D dokon", "7.7.3.1:1")
	// input validation of the kassa request
	for _, b := range []map[string]any{
		{"device_id": "short", "fingerprint": devFP("1")},
		{"device_id": "kassa-dev-0301", "fingerprint": map[string]string{"bios": hx("b")}},
		{"device_id": "kassa dev 0301", "fingerprint": devFP("1")},
	} {
		if rec := devPost(e.h, "/api/v1/device/codes", "9.9.8.1:1", b); rec.Code != 400 {
			t.Fatalf("bad start %v: %d %s", b, rec.Code, rec.Body)
		}
	}
	// code requests per IP and minute
	for i := 0; i < deviceStartPerMinute; i++ {
		newDeviceCode(t, e.h, "9.9.8.2:1", "kassa-dev-0302", "e")
	}
	if rec := devPost(e.h, "/api/v1/device/codes", "9.9.8.2:1", map[string]any{"device_id": "kassa-dev-0302", "fingerprint": devFP("e")}); rec.Code != 429 {
		t.Fatalf("start limit: %d", rec.Code)
	}
	// failed website lookups per account
	for i := 0; i < deviceLookupFails; i++ {
		if rec := e.do("GET", "/api/v1/web/device-codes?code=AAAAAA", nil, wopt{cookie: cookie, noOrigin: true}); rec.Code != 404 {
			t.Fatalf("lookup %d: %d", i, rec.Code)
		}
	}
	if rec := e.do("GET", "/api/v1/web/device-codes?code=AAAAAA", nil, wopt{cookie: cookie, noOrigin: true}); rec.Code != 429 {
		t.Fatalf("lookup limit: %d", rec.Code)
	}
	// polling faster than advertised gets slow_down
	c := newDeviceCode(t, e.h, "9.9.8.3:1", "kassa-dev-0303", "f")
	slow := false
	for i := 0; i < devicePollPerCode+1; i++ {
		if pollDevice(t, e.h, c, "kassa-dev-0303", "f").Status == "slow_down" {
			slow = true
		}
	}
	if !slow {
		t.Fatal("no slow_down")
	}
}

func TestDeviceOnboardingNeedsPostgres(t *testing.T) {
	e := newWebEnv(t) // no DeviceCodeStore
	if rec := devPost(e.h, "/api/v1/device/codes", "9.9.7.1:1", map[string]any{"device_id": "kassa-dev-0401", "fingerprint": devFP("g")}); rec.Code != 501 {
		t.Fatalf("no store: %d %s", rec.Code, rec.Body)
	}
}
