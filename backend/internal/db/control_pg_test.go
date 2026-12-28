package db

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/license"
	"github.com/jackc/pgx/v5/pgconn"
)

// Control-plane tests (migration 029). Runs only when BARIBR_TEST_DATABASE_URL points at a disposable
// PostgreSQL database (see pgTestStore). admin_audit_log is append-only, so these tests use unique actors
// instead of cleaning it up.

// dropControlRows removes the tenants / licenses of the given ids (devices cascade).
func dropControlRows(t *testing.T, st *Store, ctx context.Context, tenantIDs []string) {
	t.Helper()
	if _, err := st.pool.Exec(ctx, `DELETE FROM licenses WHERE tenant_id = ANY($1::text[])`, tenantIDs); err != nil {
		t.Fatal(err)
	}
	if _, err := st.pool.Exec(ctx, `DELETE FROM tenants WHERE id = ANY($1::text[])`, tenantIDs); err != nil {
		t.Fatal(err)
	}
}

func controlFixture() license.Snapshot {
	at := time.Date(2026, 12, 1, 10, 0, 0, 0, time.UTC)
	return license.Snapshot{
		Licenses: []license.SnapshotLicense{
			{ShopID: "lic-cptest-a", License: license.License{
				Key: "BARI-CPTS-AAAA-BBBB-CPT1", Customer: "Cola Market", DurationDays: 30, MaxDevices: 2,
				Status: "active", CreatedAt: at, ValidUntil: at.Add(30 * 24 * time.Hour),
				Activations: []license.Activation{{
					DeviceID: "dev-1", Fingerprint: license.Fingerprint{"bios": "b1", "disk": "d1"},
					ActivatedAt: at.Add(time.Hour), LastSeen: at.Add(2 * time.Hour),
				}},
			}},
			{ShopID: "lic-cptest-b", License: license.License{
				Key: "BARI-CPTS-AAAA-BBBB-CPT2", Customer: "Old Shop", DurationDays: 30, MaxDevices: 1,
				Status: "revoked", CreatedAt: at,
			}},
			{ShopID: "", License: license.License{Key: "BARI-CPTS-NOSH-OPID-CPT3"}}, // no shop id: skipped
		},
		Trials: []license.SnapshotTrial{
			{ShopID: "trial-cptest-t1", Trial: license.Trial{
				ID: "cptest-t1", Fingerprint: license.Fingerprint{"bios": "tb", "disk": "td"},
				StartedAt: at, EndsAt: at.Add(15 * 24 * time.Hour), DeviceIDs: []string{"td-1", "td-2"}, LastSeen: at,
			}},
			{ShopID: "trial-cptest-t2", Trial: license.Trial{
				ID: "cptest-t2", StartedAt: at, EndsAt: at.Add(15 * 24 * time.Hour), Blocked: true,
			}},
		},
	}
}

var controlFixtureTenants = []string{"lic-cptest-a", "lic-cptest-b", "trial-cptest-t1", "trial-cptest-t2"}

func TestPostgresLicenseImportIsIdempotent(t *testing.T) {
	st, ctx := pgTestStore(t)
	dropControlRows(t, st, ctx, controlFixtureTenants)
	t.Cleanup(func() { dropControlRows(t, st, context.Background(), controlFixtureTenants) })
	actor := fmt.Sprintf("test:cptest-import-%d", time.Now().UnixNano())
	snap := controlFixture()

	first, err := st.ImportLicenseRegistry(ctx, snap, actor)
	if err != nil {
		t.Fatal(err)
	}
	if first.Tenants != 4 || first.Licenses != 4 || first.Devices != 3 || first.Skipped != 1 {
		t.Fatalf("first import stats %+v", first)
	}

	var updatedAt time.Time
	if err := st.pool.QueryRow(ctx, `SELECT updated_at FROM tenants WHERE id = 'lic-cptest-a'`).Scan(&updatedAt); err != nil {
		t.Fatal(err)
	}

	// the same registry again: nothing changes, no new audit entry
	for i := 0; i < 2; i++ {
		again, err := st.ImportLicenseRegistry(ctx, snap, actor)
		if err != nil {
			t.Fatal(err)
		}
		if again.Changed() || again.Devices != 0 || again.Skipped != 1 {
			t.Fatalf("re-import %d must be a no-op: %+v", i, again)
		}
	}
	var updatedAgain time.Time
	if err := st.pool.QueryRow(ctx, `SELECT updated_at FROM tenants WHERE id = 'lic-cptest-a'`).Scan(&updatedAgain); err != nil {
		t.Fatal(err)
	}
	if !updatedAgain.Equal(updatedAt) {
		t.Fatalf("unchanged tenant was rewritten: %v -> %v", updatedAt, updatedAgain)
	}
	if n := count(t, st, ctx, `SELECT COUNT(*) FROM admin_audit_log WHERE actor = $1`, actor); n != 1 {
		t.Fatalf("audit entries %d, want 1 (only the import that changed rows)", n)
	}
	if n := count(t, st, ctx, `SELECT COUNT(*) FROM tenants WHERE id = ANY($1::text[])`, controlFixtureTenants); n != 4 {
		t.Fatalf("tenants %d", n)
	}
	if n := count(t, st, ctx, `SELECT COUNT(*) FROM licenses WHERE tenant_id = ANY($1::text[])`, controlFixtureTenants); n != 4 {
		t.Fatalf("licenses %d", n)
	}

	// mapped values
	wantTenant := map[string][2]string{
		"lic-cptest-a":    {"Cola Market", "active"},
		"lic-cptest-b":    {"Old Shop", "suspended"},
		"trial-cptest-t1": {"", "trial"},
		"trial-cptest-t2": {"", "suspended"},
	}
	for id, w := range wantTenant {
		var name, status, cell string
		if err := st.pool.QueryRow(ctx, `SELECT name, status, cell FROM tenants WHERE id = $1`, id).Scan(&name, &status, &cell); err != nil {
			t.Fatalf("tenant %s: %v", id, err)
		}
		if name != w[0] || status != w[1] || cell != "main" {
			t.Fatalf("tenant %s = (%q, %q, %q), want (%q, %q, main)", id, name, status, cell, w[0], w[1])
		}
	}
	sum := sha256.Sum256([]byte("BARI-CPTS-AAAA-BBBB-CPT1"))
	keyHash := hex.EncodeToString(sum[:])
	var licID, status, last4 string
	var deviceLimit, graceDays int
	var startsAt, expiresAt *time.Time
	if err := st.pool.QueryRow(ctx, `SELECT id, status, key_last4, device_limit, grace_days, starts_at, expires_at FROM licenses WHERE key_hash = $1`, keyHash).
		Scan(&licID, &status, &last4, &deviceLimit, &graceDays, &startsAt, &expiresAt); err != nil {
		t.Fatal(err)
	}
	if licID != "lk_"+keyHash[:32] || status != "active" || last4 != "CPT1" || deviceLimit != 2 || graceDays != 14 {
		t.Fatalf("license row %s %s %s %d %d", licID, status, last4, deviceLimit, graceDays)
	}
	if startsAt == nil || !startsAt.Equal(time.Date(2026, 12, 1, 11, 0, 0, 0, time.UTC)) || expiresAt == nil {
		t.Fatalf("license dates %v %v", startsAt, expiresAt)
	}
	if n := count(t, st, ctx, `SELECT COUNT(*) FROM licenses WHERE tenant_id = ANY($1::text[]) AND to_jsonb(licenses)::text LIKE '%BARI-CPTS%'`, controlFixtureTenants); n != 0 {
		t.Fatal("the raw license key must never be stored")
	}
	if n := count(t, st, ctx, `SELECT COUNT(*) FROM license_devices WHERE license_id = 'tr_cptest-t1'`); n != 2 {
		t.Fatalf("trial devices %d", n)
	}

	// a real change (revoked, devices released) is applied, and audited once more
	snap.Licenses[0].License.Status = "revoked"
	snap.Licenses[0].License.Activations = nil
	changed, err := st.ImportLicenseRegistry(ctx, snap, actor)
	if err != nil {
		t.Fatal(err)
	}
	if changed.Tenants != 1 || changed.Licenses != 1 || changed.Devices != 1 {
		t.Fatalf("change stats %+v", changed)
	}
	if n := count(t, st, ctx, `SELECT COUNT(*) FROM license_devices WHERE license_id = $1`, licID); n != 0 {
		t.Fatalf("released devices still listed: %d", n)
	}
	if n := count(t, st, ctx, `SELECT COUNT(*) FROM licenses WHERE id = $1 AND status = 'revoked' AND starts_at IS NOT NULL`, licID); n != 1 {
		t.Fatal("revocation not mirrored (or start date lost)")
	}
	if n := count(t, st, ctx, `SELECT COUNT(*) FROM admin_audit_log WHERE actor = $1`, actor); n != 2 {
		t.Fatalf("audit entries %d, want 2", n)
	}
}

func newControlLicenseService(t *testing.T, path string) *license.Service {
	t.Helper()
	seed := make([]byte, 32)
	seed[0] = 19
	signer, err := license.NewSigner(base64.StdEncoding.EncodeToString(seed))
	if err != nil {
		t.Fatal(err)
	}
	svc, err := license.NewService(path, signer, nil)
	if err != nil {
		t.Fatal(err)
	}
	return svc
}

func hexOf(s string) string {
	sum := sha256.Sum256([]byte(s))
	return hex.EncodeToString(sum[:])
}

func TestPostgresLicenseImportFromJSONFileAndMirror(t *testing.T) {
	st, ctx := pgTestStore(t)
	path := filepath.Join(t.TempDir(), "licenses.json")
	svc := newControlLicenseService(t, path)
	lic, err := svc.CreateLicense("CP Test Shop", 30, 1)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := svc.StartTrial("10.0.0.1", "cp-dev", license.Fingerprint{"machine_guid": hexOf("g"), "bios": hexOf("b")}); err != nil {
		t.Fatal(err)
	}
	snap, err := svc.Snapshot()
	if err != nil {
		t.Fatal(err)
	}
	var tenants []string
	for _, l := range snap.Licenses {
		tenants = append(tenants, l.ShopID)
	}
	for _, tr := range snap.Trials {
		tenants = append(tenants, tr.ShopID)
	}
	t.Cleanup(func() { dropControlRows(t, st, context.Background(), tenants) })

	before, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := st.ImportLicenseRegistry(ctx, snap, ""); err != nil {
		t.Fatal(err)
	}
	after, err := os.ReadFile(path)
	if err != nil || !bytes.Equal(before, after) {
		t.Fatalf("the import must leave licenses.json untouched (%v)", err)
	}
	if n := count(t, st, ctx, `SELECT COUNT(*) FROM tenants WHERE id = ANY($1::text[])`, tenants); n != 2 {
		t.Fatalf("tenants from JSON: %d", n)
	}
	if !strings.HasPrefix(tenants[0], "lic-") || !strings.HasPrefix(tenants[1], "trial-") {
		t.Fatalf("shop ids %v", tenants)
	}

	// dual-write: a registry change reaches Postgres without another explicit import
	mctx, cancel := context.WithCancel(ctx)
	defer cancel()
	svc.StartMirror(mctx, func(c context.Context, s license.Snapshot) error {
		_, err := st.ImportLicenseRegistry(c, s, "")
		return err
	})
	if err := svc.Revoke(lic.Key); err != nil {
		t.Fatal(err)
	}
	deadline := time.Now().Add(20 * time.Second)
	for count(t, st, ctx, `SELECT COUNT(*) FROM licenses WHERE tenant_id = $1 AND status = 'revoked'`, tenants[0]) != 1 {
		if time.Now().After(deadline) {
			t.Fatal("mirror did not write the revocation")
		}
		time.Sleep(100 * time.Millisecond)
	}
	var tenantStatus string
	if err := st.pool.QueryRow(ctx, `SELECT status FROM tenants WHERE id = $1`, tenants[0]).Scan(&tenantStatus); err != nil || tenantStatus != "suspended" {
		t.Fatalf("tenant status %q (%v)", tenantStatus, err)
	}
}

func TestPostgresAdminAuditLogIsAppendOnly(t *testing.T) {
	st, ctx := pgTestStore(t)
	actor := fmt.Sprintf("test:audit-%d", time.Now().UnixNano())
	if err := st.AppendAdminAudit(ctx, actor, "plan_change", "lic-cptest-audit", map[string]any{"from": "bepul", "to": "dokon"}); err != nil {
		t.Fatal(err)
	}
	if err := st.AppendAdminAudit(ctx, actor, "global_note", "", nil); err != nil {
		t.Fatal(err)
	}
	if err := st.AppendAdminAudit(ctx, "", "x", "", nil); err == nil {
		t.Fatal("an entry without actor must be refused")
	}
	var id int64
	if err := st.pool.QueryRow(ctx, `SELECT id FROM admin_audit_log WHERE actor = $1 AND action = 'plan_change'`, actor).Scan(&id); err != nil {
		t.Fatal(err)
	}

	refused := func(what, sql string, args ...any) {
		t.Helper()
		_, err := st.pool.Exec(ctx, sql, args...)
		var pgErr *pgconn.PgError
		if err == nil || !errors.As(err, &pgErr) || pgErr.Code != "42501" || !strings.Contains(pgErr.Message, "append-only") {
			t.Fatalf("%s must be refused with insufficient_privilege, got %v", what, err)
		}
	}
	refused("UPDATE", `UPDATE admin_audit_log SET action = 'tampered' WHERE id = $1`, id)
	refused("UPDATE of details", `UPDATE admin_audit_log SET details = '{}'::jsonb WHERE actor = $1`, actor)
	refused("DELETE", `DELETE FROM admin_audit_log WHERE id = $1`, id)
	refused("TRUNCATE", `TRUNCATE admin_audit_log`)

	var action, tenant, to string
	if err := st.pool.QueryRow(ctx, `SELECT action, tenant_id, details ->> 'to' FROM admin_audit_log WHERE id = $1`, id).Scan(&action, &tenant, &to); err != nil {
		t.Fatal(err)
	}
	if action != "plan_change" || tenant != "lic-cptest-audit" || to != "dokon" {
		t.Fatalf("entry changed: %s %s %s", action, tenant, to)
	}
	if n := count(t, st, ctx, `SELECT COUNT(*) FROM admin_audit_log WHERE actor = $1 AND tenant_id IS NULL AND details = '{}'::jsonb`, actor); n != 1 {
		t.Fatalf("global entry without details: %d", n)
	}
}

func TestPostgresTenantBackfillFromExistingShops(t *testing.T) {
	st, ctx := pgTestStore(t)
	devShop, accShop := "cptest-bf-dev", "trial-cptest-bf-acc"
	ids := []string{devShop, accShop}
	dropControlRows(t, st, ctx, ids)
	phone := fmt.Sprintf("cptest-%d", time.Now().UnixNano())
	var accountID string
	if err := st.pool.QueryRow(ctx, `INSERT INTO accounts (phone, password_hash) VALUES ($1, 'x') RETURNING id::text`, phone).Scan(&accountID); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		bg := context.Background()
		dropControlRows(t, st, bg, ids)
		_, _ = st.pool.Exec(bg, `DELETE FROM accounts WHERE id = $1::uuid`, accountID) // account_shops cascade
	})
	if _, err := st.pool.Exec(ctx, `INSERT INTO devices (shop_id, device_id, kassa_no) VALUES ($1, 'd1', 1), ($1, 'd2', 2)`, devShop); err != nil {
		t.Fatal(err)
	}
	if _, err := st.pool.Exec(ctx, `INSERT INTO account_shops (account_id, shop_id, store_name) VALUES ($1::uuid, $2, 'Backfill Store')`, accountID, accShop); err != nil {
		t.Fatal(err)
	}

	// the migration is what a fresh deploy runs; re-running it is always safe
	for i := 0; i < 2; i++ {
		if _, err := st.pool.Exec(ctx, tenantsLicensesSQL); err != nil {
			t.Fatalf("migration 029 run %d: %v", i, err)
		}
		if n := count(t, st, ctx, `SELECT COUNT(*) FROM tenants WHERE id = ANY($1::text[])`, ids); n != 2 {
			t.Fatalf("run %d: backfilled tenants %d, want 2", i, n)
		}
		if i == 0 {
			// an admin decision made after the backfill must survive the next run
			if _, err := st.pool.Exec(ctx, `UPDATE tenants SET status = 'churned' WHERE id = $1`, devShop); err != nil {
				t.Fatal(err)
			}
		}
	}

	var status, cell string
	if err := st.pool.QueryRow(ctx, `SELECT status, cell FROM tenants WHERE id = $1`, devShop).Scan(&status, &cell); err != nil {
		t.Fatal(err)
	}
	if status != "churned" || cell != "main" {
		t.Fatalf("device shop tenant (%s, %s): a re-run must not overwrite existing rows", status, cell)
	}
	var accStatus, name, owner string
	if err := st.pool.QueryRow(ctx, `SELECT status, name, COALESCE(owner_account_id::text, '') FROM tenants WHERE id = $1`, accShop).Scan(&accStatus, &name, &owner); err != nil {
		t.Fatal(err)
	}
	if accStatus != "trial" || name != "Backfill Store" || owner != accountID {
		t.Fatalf("account shop tenant (%s, %q, %s), want (trial, Backfill Store, %s)", accStatus, name, owner, accountID)
	}

	// draft plans are seeded once
	if n := count(t, st, ctx, `SELECT COUNT(*) FROM plans WHERE code IN ('bepul', 'dokon', 'biznes', 'tarmoq')`); n != 4 {
		t.Fatalf("seeded plans %d", n)
	}
	var price int64
	if err := st.pool.QueryRow(ctx, `SELECT price_uzs FROM plans WHERE code = 'dokon'`).Scan(&price); err != nil || price != 149000 {
		t.Fatalf("dokon price %d (%v)", price, err)
	}
}

// A tenant with a billing subscription (migration 037) owns its status: re-importing licenses.json must not flip
// it back, and the import stays idempotent for it.
func TestPostgresLicenseImportKeepsBilledTenantStatus(t *testing.T) {
	st, ctx := pgTestStore(t)
	cleanup := func(ctx context.Context) {
		if _, err := st.pool.Exec(ctx, `DELETE FROM subscriptions WHERE tenant_id = ANY($1::text[])`, controlFixtureTenants); err != nil {
			t.Fatal(err)
		}
		dropControlRows(t, st, ctx, controlFixtureTenants)
	}
	cleanup(ctx)
	t.Cleanup(func() { cleanup(context.Background()) })
	snap := controlFixture()
	if _, err := st.ImportLicenseRegistry(ctx, snap, ""); err != nil {
		t.Fatal(err)
	}
	// the trial shop paid: billing made it active
	if _, err := st.pool.Exec(ctx, `INSERT INTO subscriptions (tenant_id, plan_code, status, period_start, period_end)
		VALUES ('trial-cptest-t1', 'dokon', 'active', NOW(), NOW() + INTERVAL '30 days')`); err != nil {
		t.Fatal(err)
	}
	if _, err := st.pool.Exec(ctx, `UPDATE tenants SET status = 'active' WHERE id = 'trial-cptest-t1'`); err != nil {
		t.Fatal(err)
	}
	again, err := st.ImportLicenseRegistry(ctx, snap, "")
	if err != nil {
		t.Fatal(err)
	}
	if again.Tenants != 0 {
		t.Fatalf("re-import touched tenants: %+v", again)
	}
	var status string
	if err := st.pool.QueryRow(ctx, `SELECT status FROM tenants WHERE id = 'trial-cptest-t1'`).Scan(&status); err != nil {
		t.Fatal(err)
	}
	if status != "active" {
		t.Fatalf("billed tenant status overwritten by the license import: %s", status)
	}
}
