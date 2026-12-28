package db

import (
	"context"
	"errors"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"
)

// rlsTestRole is the non-owner LOGIN role the RLS tests run as (created / updated by PrepareAppRole).
const (
	rlsTestRole     = "baribiz_rls_test"
	rlsTestPassword = "rls-test-only-pass"
)

// rlsStores migrates a private schema as the owner with FORCE ROW LEVEL SECURITY (DB_RLS_FORCE=true), then
// connects a second store as a role that owns nothing and cannot bypass RLS. Skips when the test database
// role may not create roles.
func rlsStores(t *testing.T, schema string, appOpts PoolOptions) (admin *pgxpool.Pool, owner, app *Store) {
	t.Helper()
	url := os.Getenv("BARIBR_TEST_DATABASE_URL")
	if url == "" {
		t.Skip("BARIBR_TEST_DATABASE_URL not set")
	}
	ctx := context.Background()
	admin, err := pgxpool.New(ctx, url)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(admin.Close)
	var canRole bool
	if err := admin.QueryRow(ctx, `SELECT rolsuper OR rolcreaterole FROM pg_roles WHERE rolname = current_user`).Scan(&canRole); err != nil || !canRole {
		t.Skip("test database role cannot create roles")
	}
	_, _ = admin.Exec(ctx, `DROP SCHEMA IF EXISTS `+schema+` CASCADE`)
	if _, err := admin.Exec(ctx, `CREATE SCHEMA `+schema); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _, _ = admin.Exec(context.Background(), `DROP SCHEMA `+schema+` CASCADE`) })
	sep := "?"
	if strings.Contains(url, "?") {
		sep = "&"
	}
	scoped := url + sep + "search_path=" + schema
	owner, err = ConnectOpts(ctx, scoped, PoolOptions{SetRLSForce: true, RLSForce: true})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(owner.Close)
	if err := PrepareAppRole(ctx, admin, rlsTestRole, rlsTestPassword, schema); err != nil {
		t.Fatal(err)
	}
	app, err = ConnectAsRole(ctx, scoped, rlsTestRole, rlsTestPassword, appOpts)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(app.Close)
	if !app.pool.rls {
		t.Fatal("app store must set app.shop_id per call (policies apply to a non-owner role)")
	}
	return admin, owner, app
}

func isRLSViolation(err error) bool {
	var pe *pgconn.PgError
	return errors.As(err, &pe) && pe.Code == "42501"
}

// TestPostgresRLSIsolation: with FORCE ROW LEVEL SECURITY and a non-owner role, a query that forgets its
// WHERE shop_id still returns (and changes) only the caller's shop; an unscoped call sees nothing; a write into
// another shop is refused; the setting never survives on a pooled connection; platform calls see every shop.
func TestPostgresRLSIsolation(t *testing.T) {
	admin, owner, app := rlsStores(t, "db_rls_isolation", PoolOptions{MaxConns: 1})
	ctx := context.Background()
	const schema = "db_rls_isolation"

	var forced, enabled int
	if err := admin.QueryRow(ctx, `
		SELECT COUNT(*) FILTER (WHERE c.relforcerowsecurity), COUNT(*) FILTER (WHERE c.relrowsecurity)
		FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
		WHERE n.nspname = $1 AND c.relkind = 'r'
		  AND EXISTS (SELECT 1 FROM pg_attribute a WHERE a.attrelid = c.oid AND a.attname = 'shop_id' AND NOT a.attisdropped)`, schema).
		Scan(&forced, &enabled); err != nil {
		t.Fatal(err)
	}
	if forced == 0 || forced != enabled {
		t.Fatalf("shop tables: %d forced, %d enabled (want all forced)", forced, enabled)
	}
	var missing []string
	rows, err := admin.Query(ctx, `
		SELECT c.relname FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
		WHERE n.nspname = $1 AND c.relkind = 'r'
		  AND EXISTS (SELECT 1 FROM pg_attribute a WHERE a.attrelid = c.oid AND a.attname = 'shop_id' AND NOT a.attisdropped)
		  AND NOT EXISTS (SELECT 1 FROM pg_policies p WHERE p.schemaname = n.nspname AND p.tablename = c.relname AND p.policyname = 'shop_isolation')`, schema)
	if err != nil {
		t.Fatal(err)
	}
	for rows.Next() {
		var n string
		_ = rows.Scan(&n)
		missing = append(missing, n)
	}
	rows.Close()
	if len(missing) > 0 {
		t.Fatalf("shop tables without the shop_isolation policy: %v", missing)
	}

	// Seed two shops through the owner's platform pool (bypass).
	for _, q := range []string{
		`INSERT INTO devices (shop_id, device_id, kassa_no) VALUES ('rls-a', 'k1', 1), ('rls-a', 'k2', 2), ('rls-b', 'k1', 1)`,
		`INSERT INTO sync_log (shop_id, device_id, event_id, event_type, entity_id, payload)
		 VALUES ('rls-a', 'k1', 'e1', 'product_upsert', 'p1', '{"name":"Alfa"}'), ('rls-b', 'k1', 'e1', 'product_upsert', 'p1', '{"name":"Beta"}')`,
	} {
		if _, err := owner.Pool().Exec(ctx, q); err != nil {
			t.Fatal(err)
		}
	}
	shopA, shopB := WithShop(ctx, "rls-a"), WithShop(ctx, "rls-b")

	// 1. A query without any WHERE shop_id only sees the caller's shop.
	count := func(c context.Context, q string) int {
		t.Helper()
		var n int
		if err := app.pool.QueryRow(c, q).Scan(&n); err != nil {
			t.Fatalf("%s: %v", q, err)
		}
		return n
	}
	if n := count(shopA, `SELECT COUNT(*) FROM devices`); n != 2 {
		t.Errorf("shop A sees %d devices, want 2", n)
	}
	if n := count(shopB, `SELECT COUNT(*) FROM devices`); n != 1 {
		t.Errorf("shop B sees %d devices, want 1", n)
	}
	if n := count(shopA, `SELECT COUNT(*) FROM devices WHERE shop_id = 'rls-b'`); n != 0 {
		t.Errorf("shop A reads %d of shop B's devices", n)
	}
	r, err := app.pool.Query(shopB, `SELECT shop_id, payload->>'name' FROM sync_log`)
	if err != nil {
		t.Fatal(err)
	}
	for r.Next() {
		var sh, name string
		if err := r.Scan(&sh, &name); err != nil {
			t.Fatal(err)
		}
		if sh != "rls-b" || name != "Beta" {
			t.Errorf("shop B read %s/%s", sh, name)
		}
	}
	r.Close()
	if err := r.Err(); err != nil {
		t.Fatal(err)
	}

	// 2. No shop on the context: no shop row at all (fail closed).
	if n := count(ctx, `SELECT COUNT(*) FROM devices`); n != 0 {
		t.Errorf("unscoped call sees %d devices, want 0", n)
	}

	// 3. Writes without a shop filter touch only the caller's rows; a row for another shop is refused.
	tag, err := app.pool.Exec(shopA, `UPDATE devices SET kassa_no = kassa_no + 10`)
	if err != nil || tag.RowsAffected() != 2 {
		t.Errorf("shop A update: %v rows=%d (want 2)", err, tag.RowsAffected())
	}
	if n := count(shopB, `SELECT COUNT(*) FROM devices WHERE kassa_no = 1`); n != 1 {
		t.Errorf("shop A's unfiltered UPDATE reached shop B")
	}
	if tag, err := app.pool.Exec(shopA, `DELETE FROM sync_log`); err != nil || tag.RowsAffected() != 1 {
		t.Errorf("shop A delete: %v rows=%d (want 1)", err, tag.RowsAffected())
	}
	if n := count(shopB, `SELECT COUNT(*) FROM sync_log`); n != 1 {
		t.Errorf("shop A's unfiltered DELETE reached shop B")
	}
	if _, err := app.pool.Exec(shopA, `INSERT INTO devices (shop_id, device_id) VALUES ('rls-b', 'planted')`); !isRLSViolation(err) {
		t.Errorf("shop A writes a row of shop B: %v (want 42501)", err)
	}
	if _, err := app.pool.Exec(shopA, `UPDATE devices SET shop_id = 'rls-b' WHERE device_id = 'k1'`); !isRLSViolation(err) {
		t.Errorf("shop A moves its row into shop B: %v (want 42501)", err)
	}
	tx, err := app.pool.Begin(shopB)
	if err != nil {
		t.Fatal(err)
	}
	var inTx int
	if err := tx.QueryRow(ctx, `SELECT COUNT(*) FROM devices`).Scan(&inTx); err != nil || inTx != 1 {
		t.Errorf("transaction of shop B sees %d devices (%v), want 1", inTx, err)
	}
	_ = tx.Rollback(ctx)

	// 4. The setting is transaction-local: the single pooled connection carries nothing afterwards.
	var leftover string
	if err := app.pool.Pool.QueryRow(ctx, `SELECT COALESCE(current_setting('app.shop_id', true), '') || '|' || COALESCE(current_setting('app.rls_bypass', true), '')`).Scan(&leftover); err != nil {
		t.Fatal(err)
	}
	if leftover != "|" {
		t.Errorf("pooled connection kept %q after scoped calls", leftover)
	}

	// 5. Platform paths: the explicit bypass and the platform pool see every shop.
	if n := count(WithRLSBypass(ctx), `SELECT COUNT(DISTINCT shop_id) FROM devices`); n != 2 {
		t.Errorf("bypass sees %d shops, want 2", n)
	}
	var shops int
	if err := app.Pool().QueryRow(ctx, `SELECT COUNT(DISTINCT shop_id) FROM devices`).Scan(&shops); err != nil || shops != 2 {
		t.Errorf("platform pool sees %d shops (%v), want 2", shops, err)
	}

	// 6. Store methods keep working under RLS (the pull also records the kassa cursor).
	pr, err := app.PullEvents(shopB, "phone", 0, 100)
	if err != nil || len(pr.Events) != 1 || pr.Events[0].EntityID != "p1" {
		t.Errorf("pull of shop B under RLS: %+v %v", pr, err)
	}
	if _, err := app.PullEvents(ctx, "phone", 0, 100); !errors.Is(err, ErrShopContextMissing) {
		t.Errorf("pull without a shop: %v", err)
	}

	// 7. Re-connecting as the owner without managing the flags (a maintenance tool) keeps FORCE.
	url := os.Getenv("BARIBR_TEST_DATABASE_URL")
	sep := "?"
	if strings.Contains(url, "?") {
		sep = "&"
	}
	tool, err := Connect(ctx, url+sep+"search_path="+schema)
	if err != nil {
		t.Fatal(err)
	}
	tool.Close()
	var still int
	if err := admin.QueryRow(ctx, `SELECT COUNT(*) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
		WHERE n.nspname = $1 AND c.relname = 'devices' AND c.relforcerowsecurity`, schema).Scan(&still); err != nil || still != 1 {
		t.Errorf("a tool connection undid FORCE on devices (%v)", err)
	}
}

// TestPostgresSyncLogRetention: rows older than the cutoff are archived first and deleted second, never above
// the lowest kassa pull cursor; a failing archive keeps everything.
func TestPostgresSyncLogRetention(t *testing.T) {
	_, owner, app := rlsStores(t, "db_rls_retention", PoolOptions{})
	ctx := context.Background()
	old := time.Now().Add(-100 * 24 * time.Hour)
	if _, err := owner.Pool().Exec(ctx, `INSERT INTO devices (shop_id, device_id, kassa_no) VALUES ('ret-a', 'k1', 1), ('ret-a', 'k2', 2)`); err != nil {
		t.Fatal(err)
	}
	for i := 1; i <= 6; i++ {
		if _, err := owner.Pool().Exec(ctx, `INSERT INTO sync_log (shop_id, device_id, event_id, event_type, entity_id, payload, received_at)
			VALUES ('ret-a', 'k1', $1, 'product_upsert', 'p', '{}', $2), ('ret-b', 'k1', $1, 'product_upsert', 'p', '{}', $2)`,
			"e"+string(rune('0'+i)), old); err != nil {
			t.Fatal(err)
		}
	}
	var seqs []int64
	rows, err := owner.Pool().Query(ctx, `SELECT seq FROM sync_log WHERE shop_id = 'ret-a' ORDER BY seq`)
	if err != nil {
		t.Fatal(err)
	}
	for rows.Next() {
		var s int64
		_ = rows.Scan(&s)
		seqs = append(seqs, s)
	}
	rows.Close()
	// k1 has applied up to the 4th row, k2 only up to the 2nd: rows 3.. must stay.
	if _, err := owner.Pool().Exec(ctx, `UPDATE devices SET pull_cursor = CASE device_id WHEN 'k1' THEN $1::bigint ELSE $2::bigint END WHERE shop_id = 'ret-a'`, seqs[3], seqs[1]); err != nil {
		t.Fatal(err)
	}
	shops, err := app.SyncLogShops(ctx)
	if err != nil || len(shops) != 2 {
		t.Fatalf("shops: %v %v", shops, err)
	}
	cutoff := time.Now().Add(-30 * 24 * time.Hour)
	if _, err := app.PruneSyncLog(ctx, "ret-a", cutoff, 1, func(string, int64, int64, [][]byte) error { return errors.New("disk full") }); err == nil {
		t.Error("prune with a failing archive must fail")
	}
	var archived []string
	n, err := app.PruneSyncLog(ctx, "ret-a", cutoff, 1, func(shop string, first, last int64, lines [][]byte) error {
		for _, l := range lines {
			if !strings.Contains(string(l), `"shop_id": "ret-a"`) {
				t.Errorf("archive line of another shop: %s", l)
			}
			archived = append(archived, string(l))
		}
		return nil
	})
	if err != nil || n != 2 || len(archived) != 2 {
		t.Fatalf("prune: removed %d archived %d err %v (want 2)", n, len(archived), err)
	}
	var left, other int
	_ = owner.Pool().QueryRow(ctx, `SELECT COUNT(*) FROM sync_log WHERE shop_id = 'ret-a'`).Scan(&left)
	_ = owner.Pool().QueryRow(ctx, `SELECT COUNT(*) FROM sync_log WHERE shop_id = 'ret-b'`).Scan(&other)
	if left != 4 || other != 6 {
		t.Errorf("after prune: shop a %d rows (want 4), shop b %d (want 6)", left, other)
	}
	// A shop without kassas is pruned by age only.
	if n, err := app.PruneSyncLog(ctx, "ret-b", cutoff, 0, func(string, int64, int64, [][]byte) error { return nil }); err != nil || n != 6 {
		t.Errorf("prune shop b: %d %v (want 6)", n, err)
	}
}

// TestPostgresTenantPurge: the purge is refused before the deletion request and inside the 30-day window,
// then removes every row of the shop (other shops untouched) and leaves the tenants tombstone.
func TestPostgresTenantPurge(t *testing.T) {
	_, owner, app := rlsStores(t, "db_rls_purge", PoolOptions{})
	ctx := context.Background()
	for _, q := range []string{
		`INSERT INTO tenants (id, status) VALUES ('pg-a', 'active'), ('pg-b', 'active') ON CONFLICT (id) DO NOTHING`,
		`INSERT INTO devices (shop_id, device_id, kassa_no) VALUES ('pg-a', 'k1', 1), ('pg-b', 'k1', 1)`,
		`INSERT INTO sync_log (shop_id, device_id, event_id, event_type, entity_id, payload) VALUES ('pg-a', 'k1', 'e1', 't', 'x', '{}'), ('pg-b', 'k1', 'e1', 't', 'x', '{}')`,
	} {
		if _, err := owner.Pool().Exec(ctx, q); err != nil {
			t.Fatal(err)
		}
	}
	now := time.Now()
	if _, _, err := app.PurgeTenant(ctx, "pg-a", "test", nil, now); !errors.Is(err, ErrDeletionNotAsked) {
		t.Fatalf("purge before request: %v", err)
	}
	d, err := app.RequestTenantDeletion(ctx, "pg-a", "test", map[string]any{"reason": "test"}, now)
	if err != nil || d.Status != "churned" || d.PurgeAfter == nil {
		t.Fatalf("request: %+v %v", d, err)
	}
	if _, _, err := app.PurgeTenant(ctx, "pg-a", "test", nil, now.Add(29*24*time.Hour)); !errors.Is(err, ErrPurgeWindowNotOver) {
		t.Fatalf("purge inside the window: %v", err)
	}
	if _, err := app.CancelTenantDeletion(ctx, "pg-a", "test", nil); err != nil {
		t.Fatal(err)
	}
	if _, err := app.RequestTenantDeletion(ctx, "pg-a", "test", nil, now); err != nil {
		t.Fatal(err)
	}
	d, counts, err := app.PurgeTenant(ctx, "pg-a", "test", nil, now.Add(31*24*time.Hour))
	if err != nil || d.PurgedAt == nil || counts["devices"] != 1 || counts["sync_log"] != 1 {
		t.Fatalf("purge: %+v %v %v", d, counts, err)
	}
	var a, b, audits int
	_ = owner.Pool().QueryRow(ctx, `SELECT (SELECT COUNT(*) FROM devices WHERE shop_id = 'pg-a') + (SELECT COUNT(*) FROM sync_log WHERE shop_id = 'pg-a')`).Scan(&a)
	_ = owner.Pool().QueryRow(ctx, `SELECT (SELECT COUNT(*) FROM devices WHERE shop_id = 'pg-b') + (SELECT COUNT(*) FROM sync_log WHERE shop_id = 'pg-b')`).Scan(&b)
	_ = owner.Pool().QueryRow(ctx, `SELECT COUNT(*) FROM admin_audit_log WHERE tenant_id = 'pg-a'`).Scan(&audits)
	if a != 0 || b != 2 || audits != 4 {
		t.Errorf("after purge: shop a %d rows (want 0), shop b %d (want 2), audit entries %d (want 4)", a, b, audits)
	}
	if _, _, err := app.PurgeTenant(ctx, "pg-a", "test", nil, now.Add(40*24*time.Hour)); !errors.Is(err, ErrTenantPurged) {
		t.Errorf("second purge: %v", err)
	}
}
