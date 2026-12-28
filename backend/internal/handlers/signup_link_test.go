package handlers

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/entitlements"
)

// SignupStore for the in-memory account store (the real one is PostgreSQL; see TestPostgresSignup).
func (m *memAccounts) CreateAccountWithShop(_ context.Context, p, h, shop, name string) (db.Account, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if _, ok := m.byTel[p]; ok {
		return db.Account{}, db.ErrPhoneTaken
	}
	a := db.Account{ID: "acc-" + p, Phone: p, PasswordHash: h}
	m.byTel[p] = a
	m.shops[a.ID] = append(m.shops[a.ID], db.AccountShop{ShopID: shop, StoreName: name})
	return a, nil
}

func (m *memAccounts) ShopStoreName(_ context.Context, shop string) (string, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	for _, l := range m.shops {
		for _, s := range l {
			if s.ShopID == shop {
				return s.StoreName, nil
			}
		}
	}
	return "", nil
}

func signupBody(phone string) map[string]any {
	return map[string]any{"phone": phone, "password": "secret-pass", "store_name": "Magazin Yangi"}
}

func offer(h http.Handler, token, device string) *httptest.ResponseRecorder {
	req := httptest.NewRequest(http.MethodPost, "/api/v1/auth/link/offer", nil)
	req.RemoteAddr = "5.5.5.5:1"
	if token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}
	if device != "" {
		req.Header.Set("X-Device-ID", device)
	}
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	return rec
}

func offerCode(t *testing.T, h http.Handler, token string) string {
	t.Helper()
	rec := offer(h, token, "dev-1")
	var r struct {
		Code      string `json:"code"`
		QR        string `json:"qr"`
		ExpiresIn int    `json:"expires_in"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &r)
	if rec.Code != 200 || len(r.Code) != 8 || r.ExpiresIn != 45 || r.QR != "baribiz://link?c="+r.Code+"&u=https%3A%2F%2Fsync.example" {
		t.Fatalf("offer: %d %s", rec.Code, rec.Body)
	}
	return r.Code
}

func claim(h http.Handler, code string) *httptest.ResponseRecorder {
	return post(h, "/api/v1/auth/link/claim", "", map[string]any{"code": code})
}

func TestSignupSuccessAndPhoneTaken(t *testing.T) {
	_, h := authAPI(t)
	rec := post(h, "/api/v1/auth/signup", "", signupBody("+998 90 111-22-33"))
	r := decode(t, rec)
	if rec.Code != 200 || r.Phone != "+998901112233" || len(r.Shops) != 1 {
		t.Fatalf("signup: %d %s", rec.Code, rec.Body)
	}
	s := r.Shops[0]
	if !strings.HasPrefix(s.ShopID, "trial-") || s.StoreName != "Magazin Yangi" || s.SyncURL != "https://sync.example" || s.SyncToken == "" {
		t.Fatalf("shop: %+v", s)
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", s.SyncToken, nil); rec.Code != 200 {
		t.Fatalf("signup token rejected: %d", rec.Code)
	}
	// login returns the same shop
	rec = post(h, "/api/v1/auth/login", "", map[string]any{"phone": "+998901112233", "password": "secret-pass"})
	if l := decode(t, rec); rec.Code != 200 || len(l.Shops) != 1 || l.Shops[0].ShopID != s.ShopID {
		t.Fatalf("login after signup: %d %s", rec.Code, rec.Body)
	}
	// second signup with the same phone (any password) -> 409, no hint about the password
	for _, pw := range []string{"secret-pass", "other-pass1"} {
		b := signupBody("+998901112233")
		b["password"] = pw
		rec = post(h, "/api/v1/auth/signup", "", b)
		if rec.Code != 409 || errCode(rec) != "phone_taken" {
			t.Fatalf("dup: %d %s", rec.Code, rec.Body)
		}
	}
}

func TestSignupValidation(t *testing.T) {
	_, h := authAPI(t)
	for name, body := range map[string]map[string]any{
		"bad phone":  {"phone": "1", "password": "secret-pass", "store_name": "Do'kon"},
		"short pw":   {"phone": "+998901112233", "password": "x", "store_name": "Do'kon"},
		"no store":   {"phone": "+998901112233", "password": "secret-pass"},
		"short name": {"phone": "+998901112233", "password": "secret-pass", "store_name": "a"},
		"long name":  {"phone": "+998901112233", "password": "secret-pass", "store_name": strings.Repeat("a", 81)},
	} {
		if rec := post(h, "/api/v1/auth/signup", "", body); rec.Code != 400 {
			t.Errorf("%s: %d %s", name, rec.Code, rec.Body)
		}
	}
}

func TestSignupRateLimits(t *testing.T) {
	// per IP: 5 per hour
	_, h := authAPI(t)
	for i := 0; i < 5; i++ {
		phone := "+99890111220" + string(rune('0'+i))
		if rec := post(h, "/api/v1/auth/signup", "", signupBody(phone)); rec.Code != 200 {
			t.Fatalf("signup %d: %d %s", i, rec.Code, rec.Body)
		}
	}
	rec := post(h, "/api/v1/auth/signup", "", signupBody("+998901112299"))
	if rec.Code != 429 || errCode(rec) != "too_many_attempts" || rec.Header().Get("Retry-After") == "" {
		t.Fatalf("ip limit: %d %s", rec.Code, rec.Body)
	}
	// per phone: 3 per hour (taken-phone attempts count too)
	_, h = authAPI(t)
	for i := 0; i < 3; i++ {
		post(h, "/api/v1/auth/signup", "", signupBody("+998901112233"))
	}
	rec = post(h, "/api/v1/auth/signup", "", signupBody("+998901112233"))
	if rec.Code != 429 || rec.Header().Get("Retry-After") == "" {
		t.Fatalf("phone limit: %d %s", rec.Code, rec.Body)
	}
}

func TestLinkOfferClaimFlow(t *testing.T) {
	a, h := authAPI(t)
	tok, shop := newTrialToken(t, h, "1")
	post(h, "/api/v1/auth/register", tok, map[string]any{"phone": "+998901234567", "password": "secret-pass", "store_name": "Magazin 1"})

	code := offerCode(t, h, tok)
	// case / dash / space normalization
	messy := strings.ToLower(code[:4]) + " - " + code[4:]
	rec := claim(h, messy)
	var c struct {
		ShopID    string `json:"shop_id"`
		StoreName string `json:"store_name"`
		SyncURL   string `json:"sync_url"`
		SyncToken string `json:"sync_token"`
		ExpiresIn int    `json:"expires_in"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &c)
	if rec.Code != 200 || c.ShopID != shop || c.StoreName != "Magazin 1" || c.SyncURL != "https://sync.example" || c.SyncToken != tok || c.ExpiresIn != 0 {
		t.Fatalf("claim: %d %s", rec.Code, rec.Body)
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", c.SyncToken, nil); rec.Code != 200 {
		t.Fatalf("claimed token rejected: %d", rec.Code)
	}
	// second claim of the same code
	rec = claim(h, code)
	if rec.Code != 404 || errCode(rec) != "invalid_or_expired" {
		t.Fatalf("reuse: %d %s", rec.Code, rec.Body)
	}
	unknown := claim(h, "ZZZZ2222")
	if unknown.Code != 404 || unknown.Body.String() != rec.Body.String() {
		t.Fatalf("unknown differs: %d %s", unknown.Code, unknown.Body)
	}
	_ = a
}

// Linking a new phone is a cloud feature: a suspended subscription gets 402, a paying one an offer.
func TestLinkOfferIsACloudFeature(t *testing.T) {
	_, h := authAPI(t)
	tok, shop := newTrialToken(t, h, "1")
	entitlements.SetCloudResolver(func(s string) bool { return s != shop })
	t.Cleanup(func() { entitlements.SetCloudResolver(nil) })
	if rec := offer(h, tok, "dev-1"); rec.Code != http.StatusPaymentRequired || !strings.Contains(rec.Body.String(), "subscription_required") {
		t.Fatalf("suspended shop link offer: %d %s", rec.Code, rec.Body)
	}
	entitlements.SetCloudResolver(nil)
	if rec := offer(h, tok, "dev-1"); rec.Code != http.StatusOK {
		t.Fatalf("paying shop link offer: %d %s", rec.Code, rec.Body)
	}
}

func TestLinkOfferRequiresAuth(t *testing.T) {
	_, h := authAPI(t)
	if rec := offer(h, "", "dev-1"); rec.Code != 401 {
		t.Fatalf("no token: %d", rec.Code)
	}
	if rec := offer(h, "bogus", "dev-1"); rec.Code != 401 {
		t.Fatalf("bad token: %d", rec.Code)
	}
	tok, _ := newTrialToken(t, h, "1")
	if rec := offer(h, tok, ""); rec.Code != 400 {
		t.Fatalf("no device id: %d", rec.Code)
	}
	if rec := offer(h, "x-sync-token-0123456789", "dev-1"); rec.Code != 400 {
		t.Fatalf("legacy shop: %d", rec.Code)
	}
}

func TestLinkCodeExpires(t *testing.T) {
	a, h := authAPI(t)
	tok, _ := newTrialToken(t, h, "1")
	now := time.Now()
	var off atomic.Int64
	a.signup().codes.now = func() time.Time { return now.Add(time.Duration(off.Load())) }
	code := offerCode(t, h, tok)
	off.Store(int64(46 * time.Second))
	if rec := claim(h, code); rec.Code != 404 {
		t.Fatalf("expired claim: %d %s", rec.Code, rec.Body)
	}
	// 44 s is still fine
	off.Store(0)
	code = offerCode(t, h, tok)
	off.Store(int64(44 * time.Second))
	if rec := claim(h, code); rec.Code != 200 {
		t.Fatalf("44s claim: %d %s", rec.Code, rec.Body)
	}
}

func TestLinkMaxFiveLiveCodes(t *testing.T) {
	_, h := authAPI(t)
	tok, _ := newTrialToken(t, h, "1")
	var codes []string
	for i := 0; i < 6; i++ {
		codes = append(codes, offerCode(t, h, tok))
	}
	if rec := claim(h, codes[0]); rec.Code != 404 {
		t.Fatalf("oldest should be dropped: %d", rec.Code)
	}
	if rec := claim(h, codes[5]); rec.Code != 200 {
		t.Fatalf("newest: %d", rec.Code)
	}
}

func TestLinkConcurrentDoubleClaim(t *testing.T) {
	_, h := authAPI(t)
	tok, _ := newTrialToken(t, h, "1")
	code := offerCode(t, h, tok)
	var wins atomic.Int32
	var wg sync.WaitGroup
	for i := 0; i < 8; i++ { // 8 <= the 10/minute per-IP claim limit
		wg.Add(1)
		go func() {
			defer wg.Done()
			if claim(h, code).Code == 200 {
				wins.Add(1)
			}
		}()
	}
	wg.Wait()
	if wins.Load() != 1 {
		t.Fatalf("%d winners, want exactly 1", wins.Load())
	}
}

func TestLinkClaimRateLimit(t *testing.T) {
	_, h := authAPI(t)
	for i := 0; i < 10; i++ {
		if rec := claim(h, "AAAA2222"); rec.Code != 404 {
			t.Fatalf("attempt %d: %d", i, rec.Code)
		}
	}
	rec := claim(h, "AAAA2222")
	if rec.Code != 429 || errCode(rec) != "too_many_attempts" || rec.Header().Get("Retry-After") == "" {
		t.Fatalf("minute limit: %d %s", rec.Code, rec.Body)
	}
}

func TestLinkClaimHourlyLimit(t *testing.T) {
	a, h := authAPI(t)
	st := a.signup()
	for i := 0; i < 60; i++ {
		st.claimHour.take("i:5.5.5.5", 60)
	}
	if rec := claim(h, "AAAA2222"); rec.Code != 429 {
		t.Fatalf("hour limit: %d", rec.Code)
	}
}

func TestLinkClaimRevokedShopRefused(t *testing.T) {
	a, h := authAPI(t)
	key, err := a.License.CreateLicense("Acme", 30, 1)
	if err != nil {
		t.Fatal(err)
	}
	fp := map[string]string{"machine_guid": hx("g"), "bios": hx("b")}
	res, err := a.License.Activate(key.Key, "1.1.1.1", "dev-1", fp, true)
	if err != nil || res.SyncToken == "" {
		t.Fatalf("activate: %v %+v", err, res)
	}
	code := offerCode(t, h, res.SyncToken)
	if err := a.License.Revoke(key.Key); err != nil {
		t.Fatal(err)
	}
	if rec := claim(h, code); rec.Code != 404 || errCode(rec) != "invalid_or_expired" {
		t.Fatalf("revoked: %d %s", rec.Code, rec.Body)
	}
}
