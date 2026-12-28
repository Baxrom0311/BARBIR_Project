package db

import (
	"context"
	"errors"
	"fmt"
	"log"
	"net/url"
	"strings"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"
)

// Row-Level Security (migration 040, docs/ops/RLS-ROLLOUT.md).
//
// Every table with a shop_id column carries the policy "shop_isolation":
//
//	USING / WITH CHECK (current_setting('app.rls_bypass', true) = 'on'
//	                    OR shop_id = NULLIF(current_setting('app.shop_id', true), ''))
//
// The Store's pool wrapper (timedPool) sets app.shop_id with set_config(..., true) - local to one transaction,
// so a pooled connection never carries one shop's setting into the next request - for every call whose
// context carries a shop (WithShop), and app.rls_bypass for calls marked WithRLSBypass (auth lookups by token,
// janitors, admin and vendor views). A call with neither sees no shop rows at all once RLS is enforced.
//
// Enforcement: the policies are ENABLEd everywhere, but the table owner (the server's own role today) skips
// them unless the table is also FORCEd. DB_RLS_FORCE=true makes the server FORCE every shop table at start-up
// (and NO FORCE otherwise), so production behaves exactly as before until the flag is flipped. A role that is
// not the owner (the CI RLS job, a future baribiz_app role) is always subject to the policies.

// RLSPolicyName is the policy every shop table carries.
const RLSPolicyName = "shop_isolation"

// rlsPolicyExpr is the USING / WITH CHECK expression. The settings are wrapped in scalar sub-selects so they
// are evaluated once per statement (initplan), not once per row. NULLIF: a transaction-local setting reverts
// to ” (not NULL) on a connection that used it before, and ” must never match the shop_id ” rows.
const rlsPolicyExpr = `((SELECT current_setting('app.rls_bypass', true)) = 'on' OR shop_id = (SELECT NULLIF(current_setting('app.shop_id', true), '')))`

type rlsBypassKey struct{}

// WithRLSBypass marks ctx as a deliberate cross-shop (platform) call: auth lookups that find the shop from a
// token, janitors over every shop, vendor admin views, tenant backup / restore / purge, the public QR menu by
// token. Store calls made with it set app.rls_bypass = 'on' for their transaction only.
func WithRLSBypass(ctx context.Context) context.Context {
	return context.WithValue(ctx, rlsBypassKey{}, true)
}

// RLSBypass reports whether ctx was marked with WithRLSBypass.
func RLSBypass(ctx context.Context) bool {
	v, _ := ctx.Value(rlsBypassKey{}).(bool)
	return v
}

// rlsSetting returns the set_config name / value one call needs, or ok=false for an unscoped call.
func rlsSetting(ctx context.Context) (name, value string, ok bool) {
	if RLSBypass(ctx) {
		return "app.rls_bypass", "on", true
	}
	if shop := ShopFrom(ctx); shop != "" {
		return "app.shop_id", shop, true
	}
	return "", "", false
}

const setLocalSQL = `SELECT set_config($1, $2, true)`

// rlsTablesSQL lists the shop tables of the current schema the current role may alter (owner or member of
// the owner role; a superuser passes pg_has_role for every role).
const rlsTablesSQL = `
	SELECT c.relname, c.relrowsecurity, c.relforcerowsecurity,
		EXISTS (SELECT 1 FROM pg_policies p WHERE p.schemaname = n.nspname AND p.tablename = c.relname AND p.policyname = $1)
	FROM pg_class c
	JOIN pg_namespace n ON n.oid = c.relnamespace
	WHERE n.nspname = current_schema()
	  AND c.relkind IN ('r', 'p')
	  AND EXISTS (SELECT 1 FROM pg_attribute a WHERE a.attrelid = c.oid AND a.attname = 'shop_id' AND NOT a.attisdropped)
	  AND pg_has_role(c.relowner, 'USAGE')
	ORDER BY c.relname`

// RLSReport summarizes ApplyRLSMode.
type RLSReport struct {
	Tables   int  // shop tables found (owned by this role)
	Policies int  // policies created now
	Enabled  int  // tables switched to ENABLE ROW LEVEL SECURITY now
	Changed  int  // tables whose FORCE flag changed now
	Forced   int  // tables left with FORCE ROW LEVEL SECURITY
	SetForce bool // the FORCE flags were managed (the server); false: left as found (tools, tests)
	Force    bool // the requested mode (when SetForce)
	Super    bool // the current role is a superuser (RLS never applies to it)
	Bypass   bool // the current role has BYPASSRLS
}

// ApplyRLSMode makes sure every shop table of the current schema carries the shop_isolation policy with RLS
// enabled (tables added after migration 040 included). With setForce it then sets FORCE ROW LEVEL SECURITY on
// all of them when force is true, NO FORCE otherwise (the server does this from DB_RLS_FORCE on every start);
// without setForce the FORCE flags stay as found, so a maintenance tool never undoes the server's mode.
// Idempotent: a table already in the wanted state is not touched (no ACCESS EXCLUSIVE lock on a normal start).
// Tables owned by another role are skipped.
func ApplyRLSMode(ctx context.Context, pool *pgxpool.Pool, setForce, force bool) (RLSReport, error) {
	rep := RLSReport{Force: force, SetForce: setForce}
	if err := pool.QueryRow(ctx, `SELECT rolsuper, rolbypassrls FROM pg_roles WHERE rolname = current_user`).Scan(&rep.Super, &rep.Bypass); err != nil {
		return rep, fmt.Errorf("rls: role flags: %w", err)
	}
	type tbl struct {
		name                       string
		enabled, forced, hasPolicy bool
	}
	rows, err := pool.Query(ctx, rlsTablesSQL, RLSPolicyName)
	if err != nil {
		return rep, fmt.Errorf("rls: list tables: %w", err)
	}
	var list []tbl
	for rows.Next() {
		var t tbl
		if err := rows.Scan(&t.name, &t.enabled, &t.forced, &t.hasPolicy); err != nil {
			rows.Close()
			return rep, err
		}
		list = append(list, t)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return rep, err
	}
	rep.Tables = len(list)
	for _, t := range list {
		ident := pgx.Identifier{t.name}.Sanitize()
		if !t.hasPolicy {
			_, err := pool.Exec(ctx, fmt.Sprintf(`CREATE POLICY %s ON %s USING %s WITH CHECK %s`, RLSPolicyName, ident, rlsPolicyExpr, rlsPolicyExpr))
			var pe *pgconn.PgError
			switch {
			case err == nil:
				rep.Policies++
			case errors.As(err, &pe) && pe.Code == "42710": // duplicate_object: another instance created it just now
			default:
				return rep, fmt.Errorf("rls: policy on %s: %w", t.name, err)
			}
		}
		if !t.enabled {
			if _, err := pool.Exec(ctx, `ALTER TABLE `+ident+` ENABLE ROW LEVEL SECURITY`); err != nil {
				return rep, fmt.Errorf("rls: enable on %s: %w", t.name, err)
			}
			rep.Enabled++
		}
		if !setForce {
			if t.forced {
				rep.Forced++
			}
			continue
		}
		if force {
			rep.Forced++
		}
		if t.forced != force {
			mode := "NO FORCE"
			if force {
				mode = "FORCE"
			}
			if _, err := pool.Exec(ctx, `ALTER TABLE `+ident+` `+mode+` ROW LEVEL SECURITY`); err != nil {
				return rep, fmt.Errorf("rls: %s on %s: %w", strings.ToLower(mode), t.name, err)
			}
			rep.Changed++
		}
	}
	return rep, nil
}

// rlsAppliesSQL: does any shop table of the current schema enforce its policies on the current role (RLS
// enabled, and either forced or owned by somebody else)? Then every shop-scoped call must set app.shop_id.
const rlsAppliesSQL = `
	SELECT EXISTS (
		SELECT 1 FROM pg_class c
		JOIN pg_namespace n ON n.oid = c.relnamespace
		WHERE n.nspname = current_schema() AND c.relkind IN ('r', 'p') AND c.relrowsecurity
		  AND (c.relforcerowsecurity OR NOT pg_has_role(c.relowner, 'USAGE'))
		  AND EXISTS (SELECT 1 FROM pg_attribute a WHERE a.attrelid = c.oid AND a.attname = 'shop_id' AND NOT a.attisdropped))`

// rlsApplies reports whether RLS policies are enforced on the current role for some shop table.
func rlsApplies(ctx context.Context, pool *pgxpool.Pool) (bool, error) {
	var on bool
	err := pool.QueryRow(ctx, rlsAppliesSQL).Scan(&on)
	return on, err
}

// logRLSReport prints the start-up RLS state, loudly when enforcement cannot work.
func logRLSReport(rep RLSReport) {
	mode := "NO FORCE (egasi siyosatni chetlab o'tadi; DB_RLS_FORCE=false)"
	switch {
	case !rep.SetForce:
		mode = fmt.Sprintf("o'zgartirilmadi (%d ta jadval FORCE)", rep.Forced)
	case rep.Force:
		mode = "FORCE (DB_RLS_FORCE=true)"
	}
	log.Printf("[db] RLS: %d ta do'kon jadvali, rejim %s; yangi siyosat %d, yoqilgan %d, o'zgargan %d",
		rep.Tables, mode, rep.Policies, rep.Enabled, rep.Changed)
	if rep.Force && (rep.Super || rep.Bypass) {
		log.Printf("[db] OGOHLANTIRISH: DB_RLS_FORCE=true, lekin ulanish roli superuser=%v bypassrls=%v: PostgreSQL bu rol uchun RLS ni HECH QACHON qo'llamaydi (docs/ops/RLS-ROLLOUT.md)",
			rep.Super, rep.Bypass)
	}
}

// ConnectAsRole connects to databaseURL (postgres:// form) as another role, without migrations (the role
// owns nothing): the store then runs under the RLS policies. Used by the RLS tests and the rollout drill.
func ConnectAsRole(ctx context.Context, databaseURL, role, password string, opts PoolOptions) (*Store, error) {
	u, err := url.Parse(databaseURL)
	if err != nil || (u.Scheme != "postgres" && u.Scheme != "postgresql") {
		return nil, fmt.Errorf("connect as role: need a postgres:// URL")
	}
	u.User = url.UserPassword(role, password)
	opts.SkipMigrations = true
	return ConnectOpts(ctx, u.String(), opts)
}

// PrepareAppRole creates (or updates) a LOGIN role that owns nothing and cannot bypass RLS, and grants it the
// DML it needs on every table and sequence of schema. Used by the CI RLS job and by the rollout runbook to
// create a non-owner application role; run it as the owner (or a superuser).
func PrepareAppRole(ctx context.Context, owner *pgxpool.Pool, role, password, schema string) error {
	r := pgx.Identifier{role}.Sanitize()
	sc := pgx.Identifier{schema}.Sanitize()
	var lit string
	if err := owner.QueryRow(ctx, `SELECT quote_literal($1::text)`, password).Scan(&lit); err != nil {
		return err
	}
	var exists bool
	if err := owner.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = $1)`, role).Scan(&exists); err != nil {
		return err
	}
	verb := "CREATE"
	if exists {
		verb = "ALTER"
	}
	stmts := []string{
		verb + ` ROLE ` + r + ` LOGIN NOSUPERUSER NOBYPASSRLS NOCREATEDB NOCREATEROLE PASSWORD ` + lit,
		`GRANT USAGE ON SCHEMA ` + sc + ` TO ` + r,
		`GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA ` + sc + ` TO ` + r,
		`GRANT USAGE, SELECT, UPDATE ON ALL SEQUENCES IN SCHEMA ` + sc + ` TO ` + r,
	}
	for _, q := range stmts {
		if _, err := owner.Exec(ctx, q); err != nil {
			if verb == "CREATE" && strings.Contains(err.Error(), "already exists") { // created concurrently
				continue
			}
			return fmt.Errorf("prepare app role: %w", err)
		}
	}
	return nil
}
