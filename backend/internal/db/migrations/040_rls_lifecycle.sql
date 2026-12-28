-- 040: Row-Level Security on every shop table + data lifecycle (owner export jobs, tenant deletion window,
-- sync_log retention cursor). Idempotent (safe to run on every start).
--
-- RLS rollout (docs/ops/RLS-ROLLOUT.md): this file creates the shop_isolation policy on every table with a
-- shop_id column and ENABLEs row level security, but does NOT force it. The table owner (the server's role
-- today) keeps bypassing the policies until the server starts with DB_RLS_FORCE=true, which applies
-- FORCE ROW LEVEL SECURITY (db.ApplyRLSMode, also run on every start so tables added later get the policy).
-- Tables owned by another role are skipped here (ALTER would fail) and reported by the start-up check.

-- Owner export jobs (POST /api/v1/web/shops/{shop_id}/export). The ZIP itself lives in EXPORT_DIR; the row
-- only tracks the job. shop_id makes it a shop table, so it is covered by the policy below.
CREATE TABLE IF NOT EXISTS shop_exports (
    id           UUID        NOT NULL,
    shop_id      TEXT        NOT NULL,
    status       TEXT        NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'running', 'done', 'failed')),
    requested_by TEXT        NOT NULL DEFAULT '',
    file_name    TEXT        NOT NULL DEFAULT '',
    bytes        BIGINT      NOT NULL DEFAULT 0,
    rows_total   BIGINT      NOT NULL DEFAULT 0,
    error        TEXT        NOT NULL DEFAULT '',
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    finished_at  TIMESTAMPTZ,
    expires_at   TIMESTAMPTZ NOT NULL DEFAULT NOW() + INTERVAL '7 days',
    PRIMARY KEY (shop_id, id)
);
CREATE INDEX IF NOT EXISTS idx_shop_exports_expires ON shop_exports (expires_at);

-- Tenant deletion: an admin marks the tenant churned with deletion_requested_at; the purge is refused until
-- 30 days later. purged_at is the tombstone (the tenants row and the admin audit trail stay).
ALTER TABLE tenants ADD COLUMN IF NOT EXISTS deletion_requested_at TIMESTAMPTZ;
ALTER TABLE tenants ADD COLUMN IF NOT EXISTS purged_at TIMESTAMPTZ;
CREATE INDEX IF NOT EXISTS idx_tenants_deletion ON tenants (deletion_requested_at) WHERE deletion_requested_at IS NOT NULL;

-- sync_log retention: the last cursor each device pulled from (the seq it has applied). The janitor never
-- removes a row above the lowest cursor of the shop's kassas.
ALTER TABLE devices ADD COLUMN IF NOT EXISTS pull_cursor BIGINT;
ALTER TABLE devices ADD COLUMN IF NOT EXISTS pull_cursor_at TIMESTAMPTZ;

-- The policy: a transaction sees (and may write) only the rows of the shop named by app.shop_id, unless it
-- set app.rls_bypass = 'on' (platform paths). Both settings are set with set_config(..., true) by the server
-- (transaction-local). Without either, no shop row is visible (fail closed).
DO $$
DECLARE
    t    RECORD;
    expr CONSTANT TEXT := '((SELECT current_setting(''app.rls_bypass'', true)) = ''on'' OR shop_id = (SELECT NULLIF(current_setting(''app.shop_id'', true), '''')))';
BEGIN
    FOR t IN
        SELECT c.relname, c.relrowsecurity
        FROM pg_class c
        JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE n.nspname = current_schema()
          AND c.relkind IN ('r', 'p')
          AND EXISTS (SELECT 1 FROM pg_attribute a WHERE a.attrelid = c.oid AND a.attname = 'shop_id' AND NOT a.attisdropped)
          AND pg_has_role(c.relowner, 'USAGE')
        ORDER BY c.relname
    LOOP
        IF NOT EXISTS (SELECT 1 FROM pg_policies p
                       WHERE p.schemaname = current_schema() AND p.tablename = t.relname AND p.policyname = 'shop_isolation') THEN
            EXECUTE format('CREATE POLICY shop_isolation ON %I USING %s WITH CHECK %s', t.relname, expr, expr);
        END IF;
        IF NOT t.relrowsecurity THEN
            EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t.relname);
        END IF;
    END LOOP;
END
$$;
