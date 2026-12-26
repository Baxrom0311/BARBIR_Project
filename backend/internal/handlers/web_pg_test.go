package handlers

import (
	"context"
	"encoding/json"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/jackc/pgx/v5/pgxpool"
)

// Website API end to end on the real PostgreSQL store. Runs only when BARIBR_TEST_DATABASE_URL is set.
func TestPostgresWebEndToEnd(t *testing.T) {
	url := os.Getenv("BARIBR_TEST_DATABASE_URL")
	if url == "" {
		t.Skip("BARIBR_TEST_DATABASE_URL not set")
	}
	ctx := context.Background()
	admin, err := pgxpool.New(ctx, url)
	if err != nil {
		t.Fatal(err)
	}
	defer admin.Close()
	const schema = "h_web_e2e"
	_, _ = admin.Exec(ctx, `DROP SCHEMA IF EXISTS `+schema+` CASCADE`)
	if _, err := admin.Exec(ctx, `CREATE SCHEMA `+schema); err != nil {
		t.Fatal(err)
	}
	defer func() { _, _ = admin.Exec(ctx, `DROP SCHEMA `+schema+` CASCADE`) }()
	sep := "?"
	if strings.Contains(url, "?") {
		sep = "&"
	}
	st, err := db.Connect(ctx, url+sep+"search_path="+schema)
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	a, _ := licAPI(t, "")
	a.Store = st
	a.PublicBaseURL = "https://sync.example"
	a.shopCheckTTL = -1
	e := &webEnv{a: a, h: a.Routes(), now: time.Now().UTC()}
	a.webNow = func() time.Time { e.mu.Lock(); defer e.mu.Unlock(); return e.now }

	ca := e.register(t, "+998901110001", "A do'kon", "7.0.0.1:1")
	cb := e.register(t, "+998902220002", "B do'kon", "7.0.0.2:1")
	ma, mb := e.me(t, ca), e.me(t, cb)
	shopA, shopB := ma.Shops[0].ShopID, mb.Shops[0].ShopID
	if ma.Shops[0].License.State != "trial" || ma.Shops[0].Devices.Active != 0 || ma.Shops[0].Devices.Limit != 20 {
		t.Fatalf("me: %+v", ma)
	}
	// a POS logs in through the device API: that device shows up in the shop's sessions and counts as active
	devTok := loginSessionAs(t, e, "+998901110001", "pg-dev-1")
	if got := e.me(t, ca).Shops[0].Devices.Active; got != 1 {
		t.Fatalf("active devices: %d", got)
	}
	rec := e.do("GET", "/api/v1/web/shops/"+shopA+"/sessions", nil, wopt{cookie: ca, noOrigin: true})
	var l struct {
		Sessions []struct {
			ID         string `json:"id"`
			DeviceName string `json:"device_name"`
		} `json:"sessions"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &l)
	if rec.Code != 200 || len(l.Sessions) != 1 || l.Sessions[0].DeviceName != "PG Kassa" {
		t.Fatalf("shop sessions: %d %s", rec.Code, rec.Body)
	}
	noLeak(t, rec)
	if rec = e.do("GET", "/api/v1/web/shops/"+shopA+"/sessions", nil, wopt{cookie: cb, noOrigin: true}); rec.Code != 404 {
		t.Fatalf("B reads A's shop: %d", rec.Code)
	}
	if rec = e.do("DELETE", "/api/v1/web/shops/"+shopA+"/sessions/"+l.Sessions[0].ID, nil, wopt{cookie: cb}); rec.Code != 404 {
		t.Fatalf("B revokes A's device: %d", rec.Code)
	}
	if rec = authedReq(e.h, "GET", "/api/v1/products", devTok, nil); rec.Code != 200 {
		t.Fatalf("device token must survive: %d", rec.Code)
	}
	if rec = e.do("DELETE", "/api/v1/web/shops/"+shopA+"/sessions/"+l.Sessions[0].ID, nil, wopt{cookie: ca}); rec.Code != 200 {
		t.Fatalf("own revoke: %d %s", rec.Code, rec.Body)
	}
	if rec = authedReq(e.h, "GET", "/api/v1/products", devTok, nil); rec.Code != 401 || errCode(rec) != "session_revoked" {
		t.Fatalf("revoked device: %d %s", rec.Code, rec.Body)
	}
	_ = shopB

	// shops: three allowed per day, the fourth is refused (the registration shop is not counted)
	for i := 0; i < webMaxShopsDay; i++ {
		if rec = e.do("POST", "/api/v1/web/shops", map[string]any{"store_name": "Filial"}, wopt{cookie: ca}); rec.Code != 200 {
			t.Fatalf("add shop %d: %d %s", i, rec.Code, rec.Body)
		}
	}
	if rec = e.do("POST", "/api/v1/web/shops", map[string]any{"store_name": "Filial"}, wopt{cookie: ca}); rec.Code != 429 {
		t.Fatalf("daily cap: %d %s", rec.Code, rec.Body)
	}
	if n := len(e.me(t, ca).Shops); n != 4 {
		t.Fatalf("shops: %d", n)
	}
	// a day later the window has moved
	e.advance(25 * time.Hour)
	if rec = e.do("POST", "/api/v1/web/shops", map[string]any{"store_name": "Filial"}, wopt{cookie: ca}); rec.Code != 200 {
		t.Fatalf("after a day: %d %s", rec.Code, rec.Body)
	}
	// logout revokes in the database
	if rec = e.do("POST", "/api/v1/web/auth/logout", nil, wopt{cookie: cb}); rec.Code != 200 {
		t.Fatalf("logout: %d", rec.Code)
	}
	if rec = e.do("GET", "/api/v1/web/me", nil, wopt{cookie: cb, noOrigin: true}); rec.Code != 401 {
		t.Fatalf("after logout: %d", rec.Code)
	}
}

func loginSessionAs(t *testing.T, e *webEnv, phone, device string) string {
	t.Helper()
	return loginSession(t, e.h, phone, map[string]any{"device_id": device, "device_name": "PG Kassa", "kind": "pos"})
}
