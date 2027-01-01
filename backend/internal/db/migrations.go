package db

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"log"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"
)

// migration is one embedded SQL file. Every file is idempotent (IF NOT EXISTS, guarded DO blocks), so applying
// one again is always safe: schema_migrations only exists so a healthy database does not replay the whole
// schema on every start, and so concurrent instances never run DDL at the same time.
type migration struct {
	version string
	name    string
	sql     string
}

// schemaMigrations is the ordered list. Add new files at the END with the next number.
var schemaMigrations = []migration{
	{"001", "init", initSchemaSQL},
	{"002", "shop_scope", shopScopeSQL},
	{"003", "sync_log", syncLogSQL},
	{"004", "stock_adjust", stockAdjustSQL},
	{"005", "accounts", accountsSQL},
	{"006", "reserved", reservedSQL},
	{"007", "tenant_state", tenantStateSQL},
	{"008", "device_sessions", deviceSessionsSQL},
	{"009", "ai_usage", aiUsageSQL},
	{"010", "web_sessions", webSessionsSQL},
	{"011", "analytics", analyticsSQL},
	{"012", "split_payment", splitPaymentSQL},
	{"013", "cashier_shifts", cashierShiftsSQL},
	{"014", "units_expiry", unitsExpirySQL},
	{"015", "pending_sync", pendingSyncSQL},
	{"016", "sku_unique_typed_ts", skuTypedTsSQL},
	{"017", "heartbeat_kassa", heartbeatKassaSQL},
	{"018", "min_max_qty", minMaxQtySQL},
	{"019", "cafe", cafeSQL},
	{"020", "cafe_config", cafeConfigSQL},
	{"021", "cafe_stats_links", cafeStatsLinksSQL},
	{"022", "loyalty", loyaltySQL},
	{"023", "qr_menu", qrMenuSQL},
	{"024", "qr_calls", qrCallsSQL},
	{"025", "cafe_delivery", cafeDeliverySQL},
	{"026", "cafe_prep_times", cafePrepTimesSQL},
	{"027", "cafe_delivery_status", cafeDeliveryStatusSQL},
	{"028", "cafe_alerts", cafeAlertsSQL},
	{"029", "tenants_licenses", tenantsLicensesSQL},
	{"030", "server_epoch", serverEpochSQL},
	{"031", "cart_removals", cartRemovalsSQL},
	{"032", "device_telemetry", deviceTelemetrySQL},
	{"033", "alerts", alertsSQL},
	{"034", "business_modules", businessModulesSQL},
	{"035", "device_codes", deviceCodesSQL},
	{"036", "admin_users", adminUsersSQL},
	{"037", "billing", billingSQL},
	{"038", "clothing_modules", clothingModulesSQL},
	{"039", "wholesale", wholesaleSQL},
	{"040", "rls_lifecycle", rlsLifecycleSQL},
	{"041", "profile_sync", profileSyncSQL},
	{"042", "signup_tenants", signupTenantsSQL},
}

// migrationLockKey is the session advisory lock that serializes migrations across server instances.
const migrationLockKey int64 = 7461590283 // arbitrary constant, unique to this application

func migrationChecksum(sql string) string {
	sum := sha256.Sum256([]byte(sql))
	return hex.EncodeToString(sum[:])
}

// applyMigrations runs the pending migrations once. A migration that is recorded with the same checksum is
// skipped; a new one or one whose file changed is (re)applied - safe because every file is idempotent - and
// recorded afterwards. A dedicated connection holds pg_advisory_lock for the whole run: a second instance
// starting at the same time waits, then finds everything recorded. Closing the connection frees the lock
// whatever happens.
func applyMigrations(ctx context.Context, pool *pgxpool.Pool) error {
	pc, err := pool.Acquire(ctx)
	if err != nil {
		return fmt.Errorf("acquire migration connection: %w", err)
	}
	conn := pc.Hijack() // leaves the pool for good; Close below ends the session and so the lock
	defer func() {
		cctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()
		_ = conn.Close(cctx)
	}()

	// Migrations may rewrite big tables: lift the pool's statement / idle-in-transaction timeouts for this
	// dedicated session only (it is closed afterwards, so the setting never reaches the pool).
	// app.rls_bypass: migrations backfill and rewrite rows of every shop, also once FORCE ROW LEVEL SECURITY
	// makes the owning role subject to the shop_isolation policies (migration 040).
	if _, err := conn.Exec(ctx, `SET statement_timeout = 0; SET idle_in_transaction_session_timeout = 0; SET app.rls_bypass = 'on'`); err != nil {
		return fmt.Errorf("migration session timeouts: %w", err)
	}
	if _, err := conn.Exec(ctx, `SELECT pg_advisory_lock($1)`, migrationLockKey); err != nil {
		return fmt.Errorf("migration lock: %w", err)
	}
	if _, err := conn.Exec(ctx, `
		CREATE TABLE IF NOT EXISTS schema_migrations (
			version    TEXT        PRIMARY KEY,
			name       TEXT        NOT NULL DEFAULT '',
			checksum   TEXT        NOT NULL DEFAULT '',
			applied_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
		)`); err != nil {
		return fmt.Errorf("schema_migrations: %w", err)
	}
	for _, m := range schemaMigrations {
		sum := migrationChecksum(m.sql)
		var have string
		err := conn.QueryRow(ctx, `SELECT checksum FROM schema_migrations WHERE version = $1`, m.version).Scan(&have)
		if err == nil && have == sum {
			continue
		}
		// pgx.ErrNoRows (first run) and a changed checksum both mean: apply.
		if _, err := conn.Exec(ctx, m.sql); err != nil {
			return fmt.Errorf("apply migration %s_%s: %w", m.version, m.name, err)
		}
		if _, err := conn.Exec(ctx, `
			INSERT INTO schema_migrations (version, name, checksum) VALUES ($1, $2, $3)
			ON CONFLICT (version) DO UPDATE SET name = EXCLUDED.name, checksum = EXCLUDED.checksum, applied_at = NOW()
		`, m.version, m.name, sum); err != nil {
			return fmt.Errorf("record migration %s_%s: %w", m.version, m.name, err)
		}
		log.Printf("[db] migration %s_%s applied", m.version, m.name)
	}
	return nil
}
