package handlers

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/db"
)

// memAccounts is an in-memory db.AccountStore.
type memAccounts struct {
	mu    sync.Mutex
	byTel map[string]db.Account
	shops map[string][]db.AccountShop
}

func (m *memAccounts) FindAccountByPhone(_ context.Context, p string) (db.Account, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if a, ok := m.byTel[p]; ok {
		return a, nil
	}
	return db.Account{}, db.ErrAccountNotFound
}
func (m *memAccounts) CreateAccount(_ context.Context, p, h string) (db.Account, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if _, ok := m.byTel[p]; ok {
		return db.Account{}, db.ErrPhoneTaken
	}
	a := db.Account{ID: "acc-" + p, Phone: p, PasswordHash: h}
	m.byTel[p] = a
	return a, nil
}
func (m *memAccounts) LinkShop(_ context.Context, id, shop, name string) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	for i, s := range m.shops[id] {
		if s.ShopID == shop {
			if name != "" {
				m.shops[id][i].StoreName = name
			}
			return nil
		}
	}
	m.shops[id] = append(m.shops[id], db.AccountShop{ShopID: shop, StoreName: name})
	return nil
}
func (m *memAccounts) ListAccountShops(_ context.Context, id string) ([]db.AccountShop, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	return append([]db.AccountShop{}, m.shops[id]...), nil
}

type acctRepo struct {
	*shopRepo
	*memAccounts
}

func authAPI(t *testing.T) (*API, http.Handler) {
	a, _ := licAPI(t, "")
	a.Store = &acctRepo{newShopRepo(t), &memAccounts{byTel: map[string]db.Account{}, shops: map[string][]db.AccountShop{}}}
	a.PublicBaseURL = "https://sync.example"
	return a, a.Routes()
}

// newTrialToken starts a trial on a distinct fingerprint and returns its per-shop sync token.
func newTrialToken(t *testing.T, h http.Handler, n string) (token, shop string) {
	t.Helper()
	fp := map[string]string{"machine_guid": hx("g" + n), "bios": hx("b" + n), "disk": hx("d" + n)}
	rec := post(h, "/api/v1/license/trial", "", map[string]any{"device_id": "dev-" + n, "fingerprint": fp})
	if rec.Code != 200 {
		t.Fatalf("trial: %d %s", rec.Code, rec.Body)
	}
	var res struct {
		ShopID    string `json:"shop_id"`
		SyncToken string `json:"sync_token"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &res)
	if res.SyncToken == "" || res.ShopID == "" {
		t.Fatalf("no shop token: %s", rec.Body)
	}
	return res.SyncToken, res.ShopID
}

type shopsResp struct {
	AccountID string `json:"account_id"`
	Phone     string `json:"phone"`
	Shops     []struct {
		ShopID    string `json:"shop_id"`
		StoreName string `json:"store_name"`
		SyncURL   string `json:"sync_url"`
		SyncToken string `json:"sync_token"`
	} `json:"shops"`
}

func decode(t *testing.T, rec *httptest.ResponseRecorder) shopsResp {
	t.Helper()
	var r shopsResp
	if err := json.Unmarshal(rec.Body.Bytes(), &r); err != nil {
		t.Fatal(err)
	}
	return r
}

func errCode(rec *httptest.ResponseRecorder) string {
	var e struct {
		Error string `json:"error"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &e)
	return e.Error
}

func TestAuthRegisterLoginMultiShop(t *testing.T) {
	_, h := authAPI(t)
	tok1, shop1 := newTrialToken(t, h, "1")
	tok2, shop2 := newTrialToken(t, h, "2")
	creds := map[string]any{"phone": "+998 90 123-45-67", "password": "secret-pass", "store_name": "Magazin 1"}

	rec := post(h, "/api/v1/auth/register", tok1, creds)
	if rec.Code != 200 {
		t.Fatalf("register: %d %s", rec.Code, rec.Body)
	}
	r := decode(t, rec)
	if r.Phone != "+998901234567" || r.AccountID == "" || len(r.Shops) != 1 || r.Shops[0].ShopID != shop1 {
		t.Fatalf("register reply: %s", rec.Body)
	}
	// idempotent relink (also renames)
	creds["store_name"] = "Magazin 1b"
	rec = post(h, "/api/v1/auth/register", tok1, creds)
	r = decode(t, rec)
	if rec.Code != 200 || len(r.Shops) != 1 || r.Shops[0].StoreName != "Magazin 1b" {
		t.Fatalf("relink: %d %s", rec.Code, rec.Body)
	}
	// second shop under the same account
	creds["store_name"] = "Magazin 2"
	rec = post(h, "/api/v1/auth/register", tok2, creds)
	r = decode(t, rec)
	if rec.Code != 200 || len(r.Shops) != 2 {
		t.Fatalf("second shop: %d %s", rec.Code, rec.Body)
	}

	rec = post(h, "/api/v1/auth/login", "", map[string]any{"phone": "998901234567", "password": "secret-pass"})
	r = decode(t, rec)
	if rec.Code != 200 || r.Phone != "+998901234567" || len(r.Shops) != 2 {
		t.Fatalf("login: %d %s", rec.Code, rec.Body)
	}
	want := map[string]string{shop1: tok1, shop2: tok2}
	for _, s := range r.Shops {
		if s.SyncURL != "https://sync.example" || s.SyncToken != want[s.ShopID] {
			t.Errorf("shop %s: url=%q token ok=%v", s.ShopID, s.SyncURL, s.SyncToken == want[s.ShopID])
		}
	}
	// the minted token really authenticates
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", r.Shops[0].SyncToken, nil); rec.Code != 200 {
		t.Errorf("minted token rejected: %d", rec.Code)
	}
}

func TestAuthWrongPasswordAndUnknownPhoneIndistinguishable(t *testing.T) {
	_, h := authAPI(t)
	tok, _ := newTrialToken(t, h, "1")
	post(h, "/api/v1/auth/register", tok, map[string]any{"phone": "+998901234567", "password": "secret-pass"})

	wrong := post(h, "/api/v1/auth/login", "", map[string]any{"phone": "+998901234567", "password": "nope-nope"})
	unknown := post(h, "/api/v1/auth/login", "", map[string]any{"phone": "+998907777777", "password": "nope-nope"})
	if wrong.Code != 401 || unknown.Code != 401 || wrong.Body.String() != unknown.Body.String() || errCode(wrong) != "invalid_credentials" {
		t.Fatalf("wrong=%d %s unknown=%d %s", wrong.Code, wrong.Body, unknown.Code, unknown.Body)
	}
	// register with an existing phone and wrong password
	tok2, _ := newTrialToken(t, h, "2")
	rec := post(h, "/api/v1/auth/register", tok2, map[string]any{"phone": "+998901234567", "password": "other-pass1"})
	if rec.Code != 401 || errCode(rec) != "invalid_credentials" {
		t.Fatalf("register wrong pw: %d %s", rec.Code, rec.Body)
	}
}

func TestAuthValidation(t *testing.T) {
	_, h := authAPI(t)
	tok, _ := newTrialToken(t, h, "1")
	for name, body := range map[string]map[string]any{
		"bad phone":       {"phone": "12345", "password": "secret-pass"},
		"short password":  {"phone": "+998901234567", "password": "short"},
		"long password":   {"phone": "+998901234567", "password": strings.Repeat("a", 129)},
		"long store name": {"phone": "+998901234567", "password": "secret-pass", "store_name": strings.Repeat("a", 81)},
	} {
		if rec := post(h, "/api/v1/auth/register", tok, body); rec.Code != 400 {
			t.Errorf("%s: %d %s", name, rec.Code, rec.Body)
		}
	}
	if rec := post(h, "/api/v1/auth/login", "", map[string]any{"phone": "abc", "password": "secret-pass"}); rec.Code != 400 || errCode(rec) != "invalid_phone" {
		t.Errorf("login bad phone: %d %s", rec.Code, rec.Body)
	}
	// legacy default shop and missing/bad bearer
	legacy := post(h, "/api/v1/auth/register", "x-sync-token-0123456789", map[string]any{"phone": "+998901234567", "password": "secret-pass"})
	if legacy.Code != 400 || errCode(legacy) != "shop_not_supported" {
		t.Errorf("legacy: %d %s", legacy.Code, legacy.Body)
	}
	if rec := post(h, "/api/v1/auth/register", "", map[string]any{"phone": "+998901234567", "password": "secret-pass"}); rec.Code != 401 {
		t.Errorf("no bearer: %d", rec.Code)
	}
}

func TestAuthRateLimit(t *testing.T) {
	_, h := authAPI(t)
	bad := map[string]any{"phone": "+998901234567", "password": "nope-nope"}
	for i := 0; i < 5; i++ {
		if rec := post(h, "/api/v1/auth/login", "", bad); rec.Code != 401 {
			t.Fatalf("attempt %d: %d", i, rec.Code)
		}
	}
	rec := post(h, "/api/v1/auth/login", "", bad)
	if rec.Code != 429 || errCode(rec) != "too_many_attempts" || rec.Header().Get("Retry-After") == "" {
		t.Fatalf("6th: %d %s retry=%q", rec.Code, rec.Body, rec.Header().Get("Retry-After"))
	}
	// another phone from the same IP is still allowed until the IP budget (20) is spent
	for i := 0; i < 15; i++ {
		post(h, "/api/v1/auth/login", "", map[string]any{"phone": "+99890000" + string(rune('0'+i/10)) + string(rune('0'+i%10)) + "00", "password": "nope-nope"})
	}
	rec = post(h, "/api/v1/auth/login", "", map[string]any{"phone": "+998905555555", "password": "nope-nope"})
	if rec.Code != 429 {
		t.Fatalf("ip limit: %d %s", rec.Code, rec.Body)
	}
}

func TestAuthRequiresPostgres(t *testing.T) {
	a, _ := licAPI(t, "")
	a.Store = newShopRepo(t) // does not implement db.AccountStore
	h := a.Routes()
	for _, p := range []string{"/api/v1/auth/register", "/api/v1/auth/login"} {
		rec := post(h, p, "", map[string]any{"phone": "+998901234567", "password": "secret-pass"})
		if rec.Code != 501 || errCode(rec) != "accounts_require_postgresql" {
			t.Errorf("%s: %d %s", p, rec.Code, rec.Body)
		}
	}
}
