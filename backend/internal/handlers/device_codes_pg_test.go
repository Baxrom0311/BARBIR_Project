package handlers

import (
	"context"
	"crypto/sha256"
	"errors"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/jackc/pgx/v5/pgxpool"
)

// Device onboarding end to end on the real PostgreSQL store (migration 035). Runs only when
// BARIBR_TEST_DATABASE_URL is set.
func TestPostgresDeviceOnboarding(t *testing.T) {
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
	const schema = "h_device_codes_e2e"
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
	pool := st.Pool()

	cookie := e.register(t, "+998905550055", "PG Market", "7.8.0.1:1")
	c := newDeviceCode(t, e.h, "9.8.0.1:1", "pg-kassa-0001", "pg1")

	// nothing secret at rest
	var stored []byte
	var fph, status string
	if err := pool.QueryRow(ctx, `SELECT device_code_hash, fingerprint_hash, status FROM device_codes WHERE user_code = $1`, c.UserCode).Scan(&stored, &fph, &status); err != nil {
		t.Fatal(err)
	}
	want := sha256.Sum256([]byte(c.DeviceCode))
	if string(stored) != string(want[:]) || status != "pending" || len(fph) != 64 || strings.Contains(fph, hx("gpg1")) {
		t.Fatalf("stored row: status=%s fph=%s", status, fph)
	}
	if p := pollDevice(t, e.h, c, "pg-kassa-0001", "pg1"); p.Status != "pending" {
		t.Fatalf("pending: %+v", p)
	}

	// a live user code is unique
	if _, err := st.CreateDeviceCode(ctx, db.DeviceCode{UserCode: c.UserCode, DeviceID: "pg-kassa-9", Kind: "pos", FingerprintHash: strings.Repeat("a", 64),
		CreatedAt: e.now, ExpiresAt: e.now.Add(time.Minute)}, make([]byte, 32)); !errors.Is(err, db.ErrUserCodeTaken) {
		t.Fatalf("duplicate live user code: %v", err)
	}

	rec := e.do("POST", "/api/v1/web/device-codes/approve", map[string]any{"code": c.UserCode, "store_name": "PG Kafe", "business_type": "fastfood", "plan": "dokon"}, wopt{cookie: cookie})
	if rec.Code != 200 {
		t.Fatalf("approve: %d %s", rec.Code, rec.Body)
	}
	noLeak(t, rec)
	p := pollDevice(t, e.h, c, "pg-kassa-0001", "pg1")
	if p.Status != "approved" || p.StoreName != "PG Kafe" || p.BusinessType != "fastfood" || !strings.HasPrefix(p.SyncToken, "bd1.") {
		t.Fatalf("approved: %+v", p)
	}
	if rec = authedReq(e.h, "GET", "/api/v1/products", p.SyncToken, nil); rec.Code != 200 {
		t.Fatalf("minted token: %d %s", rec.Code, rec.Body)
	}
	if p2 := pollDevice(t, e.h, c, "pg-kassa-0001", "pg1"); p2.Status != "expired" {
		t.Fatalf("second delivery: %+v", p2)
	}

	// tenant row, session origin and audit trail
	var bt, plan, tstatus, owner string
	if err := pool.QueryRow(ctx, `SELECT COALESCE(business_type, ''), COALESCE(plan_code, ''), status, COALESCE(owner_account_id::text, '') FROM tenants WHERE id = $1`, p.ShopID).
		Scan(&bt, &plan, &tstatus, &owner); err != nil || bt != "fastfood" || plan != "dokon" || tstatus != "trial" || owner == "" {
		t.Fatalf("tenant: %s %s %s %q %v", bt, plan, tstatus, owner, err)
	}
	var via string
	if err := pool.QueryRow(ctx, `SELECT created_via FROM device_sessions WHERE shop_id = $1 AND device_id = 'pg-kassa-0001'`, p.ShopID).Scan(&via); err != nil || via != "device_code" {
		t.Fatalf("session via: %q %v", via, err)
	}
	var audits int
	if err := pool.QueryRow(ctx, `SELECT COUNT(*) FROM admin_audit_log WHERE action = 'device_code.approve' AND tenant_id = $1 AND actor = $2`, p.ShopID, "account:"+owner).Scan(&audits); err != nil || audits != 1 {
		t.Fatalf("audit rows: %d %v", audits, err)
	}
	var consumed string
	if err := pool.QueryRow(ctx, `SELECT status FROM device_codes WHERE user_code = $1`, c.UserCode).Scan(&consumed); err != nil || consumed != "consumed" {
		t.Fatalf("code state: %q %v", consumed, err)
	}

	// deny is single use and audited; expired codes are purged
	c2 := newDeviceCode(t, e.h, "9.8.0.1:1", "pg-kassa-0002", "pg2")
	if rec = e.do("POST", "/api/v1/web/device-codes/deny", map[string]any{"code": c2.UserCode}, wopt{cookie: cookie}); rec.Code != 200 {
		t.Fatalf("deny: %d %s", rec.Code, rec.Body)
	}
	if rec = e.do("POST", "/api/v1/web/device-codes/deny", map[string]any{"code": c2.UserCode}, wopt{cookie: cookie}); rec.Code != 404 {
		t.Fatalf("second deny: %d", rec.Code)
	}
	if p := pollDevice(t, e.h, c2, "pg-kassa-0002", "pg2"); p.Status != "denied" {
		t.Fatalf("denied: %+v", p)
	}
	c3 := newDeviceCode(t, e.h, "9.8.0.1:1", "pg-kassa-0003", "pg3")
	e.advance(deviceCodeTTL + time.Second)
	if rec = e.do("GET", "/api/v1/web/device-codes?code="+c3.UserCode, nil, wopt{cookie: cookie, noOrigin: true}); rec.Code != 404 {
		t.Fatalf("expired lookup: %d", rec.Code)
	}
	if p := pollDevice(t, e.h, c3, "pg-kassa-0003", "pg3"); p.Status != "expired" {
		t.Fatalf("expired poll: %+v", p)
	}
	if n, err := st.PurgeDeviceCodes(ctx, e.now.Add(time.Hour)); err != nil || n != 3 {
		t.Fatalf("purge: %d %v", n, err)
	}
}
