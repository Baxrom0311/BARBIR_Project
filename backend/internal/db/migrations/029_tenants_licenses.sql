-- 029: control plane - tenants, plans, licenses (Postgres mirror of licenses.json), license devices and an
-- append-only admin audit log. Idempotent (safe to run on every start, after 028_cafe_alerts.sql).
--
-- licenses.json stays the source of truth for every license check until the mirror is switched over: the
-- licenses / license_devices rows are written by the importer (LICENSE_DB_IMPORT / -import-licenses) and the
-- dual-write mirror (LICENSE_DB_MIRROR), never read by the request path yet. tenants.id is the shop id used
-- everywhere else ("lic-<hex>", "trial-<id>", or the legacy "default").

-- DRAFT prices (MASTER-PLAN section 5, not yet decided by the owner). price_uzs is per period; tarmoq is per
-- shop. Seeded with ON CONFLICT DO NOTHING, so an admin edit is never overwritten by a re-run.
CREATE TABLE IF NOT EXISTS plans (
    code        TEXT        PRIMARY KEY,
    name        TEXT        NOT NULL,
    price_uzs   BIGINT      NOT NULL DEFAULT 0 CHECK (price_uzs >= 0),
    period_days INT         NOT NULL DEFAULT 30 CHECK (period_days > 0),
    limits      JSONB       NOT NULL DEFAULT '{}'::jsonb,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

INSERT INTO plans (code, name, price_uzs, period_days, limits) VALUES
    ('bepul',  'Bepul',  0,      30, '{"max_kassas": 1, "max_shops": 1, "cloud": false}'::jsonb),
    ('dokon',  'Do''kon', 149000, 30, '{"max_kassas": 2, "max_shops": 1, "cloud": true}'::jsonb),
    ('biznes', 'Biznes', 249000, 30, '{"max_kassas": 5, "max_shops": 1, "cloud": true}'::jsonb),
    ('tarmoq', 'Tarmoq', 199000, 30, '{"max_kassas": 5, "min_shops": 2, "max_shops": 10, "cloud": true, "price_per_shop": true}'::jsonb)
ON CONFLICT (code) DO NOTHING;

CREATE TABLE IF NOT EXISTS tenants (
    id               TEXT        PRIMARY KEY CHECK (id <> '' AND length(id) <= 200),
    name             TEXT        NOT NULL DEFAULT '',
    legal_form       TEXT        NOT NULL DEFAULT 'unknown'
                                 CHECK (legal_form IN ('yatt', 'mchj', 'self_employed', 'unknown')),
    inn              TEXT,
    owner_account_id UUID        REFERENCES accounts (id) ON DELETE SET NULL,
    status           TEXT        NOT NULL DEFAULT 'lead'
                                 CHECK (status IN ('lead', 'trial', 'active', 'past_due', 'suspended', 'churned')),
    plan_code        TEXT        REFERENCES plans (code),
    cell             TEXT        NOT NULL DEFAULT 'main',
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_tenants_status ON tenants (status);
CREATE INDEX IF NOT EXISTS idx_tenants_owner ON tenants (owner_account_id) WHERE owner_account_id IS NOT NULL;

-- One row per paid license (id "lk_" + key hash prefix) or trial (id "tr_" + trial id). The raw license key is
-- never stored here: key_hash is its SHA-256 (hex) and key_last4 its last four characters, for support.
-- status mirrors the JSON registry: license 'active' | 'revoked', trial 'trial' | 'blocked'. Expiry is
-- expires_at (NULL = paid license not activated yet), never a stored status.
CREATE TABLE IF NOT EXISTS licenses (
    id            TEXT        PRIMARY KEY,
    tenant_id     TEXT        NOT NULL REFERENCES tenants (id),
    kind          TEXT        NOT NULL DEFAULT 'license' CHECK (kind IN ('license', 'trial')),
    plan_code     TEXT        REFERENCES plans (code),
    starts_at     TIMESTAMPTZ,
    expires_at    TIMESTAMPTZ,
    grace_days    INT         NOT NULL DEFAULT 14 CHECK (grace_days >= 0),
    status        TEXT        NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'revoked', 'trial', 'blocked')),
    device_limit  INT         NOT NULL DEFAULT 1 CHECK (device_limit >= 0),
    duration_days INT         NOT NULL DEFAULT 0,
    key_hash      TEXT        UNIQUE,
    key_last4     TEXT        NOT NULL DEFAULT '',
    notes         TEXT        NOT NULL DEFAULT '',
    created_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_licenses_tenant ON licenses (tenant_id);
CREATE INDEX IF NOT EXISTS idx_licenses_expires ON licenses (expires_at) WHERE expires_at IS NOT NULL;

CREATE TABLE IF NOT EXISTS license_devices (
    license_id  TEXT        NOT NULL REFERENCES licenses (id) ON DELETE CASCADE,
    device_id   TEXT        NOT NULL,
    fingerprint JSONB       NOT NULL DEFAULT '{}'::jsonb,
    first_seen  TIMESTAMPTZ,
    last_seen   TIMESTAMPTZ,
    PRIMARY KEY (license_id, device_id)
);
CREATE INDEX IF NOT EXISTS idx_license_devices_device ON license_devices (device_id);

-- Append-only: UPDATE, DELETE and TRUNCATE are refused by triggers (a superuser can still drop the triggers;
-- the hash chain from vendor-admin-billing.md comes later). tenant_id has no foreign key on purpose: the trail
-- must outlive a deleted tenant.
CREATE TABLE IF NOT EXISTS admin_audit_log (
    id        BIGSERIAL   PRIMARY KEY,
    at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    actor     TEXT        NOT NULL,
    action    TEXT        NOT NULL,
    tenant_id TEXT,
    details   JSONB       NOT NULL DEFAULT '{}'::jsonb
);
CREATE INDEX IF NOT EXISTS idx_admin_audit_log_at ON admin_audit_log (at DESC);
CREATE INDEX IF NOT EXISTS idx_admin_audit_log_tenant ON admin_audit_log (tenant_id, at DESC) WHERE tenant_id IS NOT NULL;

CREATE OR REPLACE FUNCTION admin_audit_log_append_only() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'admin_audit_log is append-only: % refused', TG_OP
        USING ERRCODE = 'insufficient_privilege';
END
$$;

DROP TRIGGER IF EXISTS admin_audit_log_no_update_delete ON admin_audit_log;
CREATE TRIGGER admin_audit_log_no_update_delete
    BEFORE UPDATE OR DELETE ON admin_audit_log
    FOR EACH ROW EXECUTE FUNCTION admin_audit_log_append_only();

DROP TRIGGER IF EXISTS admin_audit_log_no_truncate ON admin_audit_log;
CREATE TRIGGER admin_audit_log_no_truncate
    BEFORE TRUNCATE ON admin_audit_log
    FOR EACH STATEMENT EXECUTE FUNCTION admin_audit_log_append_only();

-- Backfill: one tenants row for every shop id already present in any table with a shop_id column. Trial shops
-- start as 'trial', everything else as 'active'; the license importer refines status and name from
-- licenses.json. Existing rows are never touched (ON CONFLICT DO NOTHING), so a re-run is a no-op.
DO $$
DECLARE
    t TEXT;
BEGIN
    FOR t IN
        SELECT c.table_name
        FROM information_schema.columns c
        JOIN information_schema.tables tb ON tb.table_schema = c.table_schema AND tb.table_name = c.table_name
        WHERE c.table_schema = current_schema() AND c.column_name = 'shop_id' AND tb.table_type = 'BASE TABLE'
        ORDER BY c.table_name
    LOOP
        EXECUTE format(
            'INSERT INTO tenants (id, status) ' ||
            'SELECT DISTINCT shop_id, CASE WHEN shop_id LIKE ''trial-%%'' THEN ''trial'' ELSE ''active'' END ' ||
            'FROM %I WHERE shop_id IS NOT NULL AND shop_id <> '''' AND length(shop_id) <= 200 ' ||
            'ON CONFLICT (id) DO NOTHING', t);
    END LOOP;
END
$$;

-- Owner and display name from the account that linked the shop first (only where no owner is set yet).
UPDATE tenants t
SET owner_account_id = a.account_id,
    name             = CASE WHEN t.name = '' THEN a.store_name ELSE t.name END,
    updated_at       = NOW()
FROM (
    SELECT DISTINCT ON (shop_id) shop_id, account_id, store_name
    FROM account_shops
    ORDER BY shop_id, linked_at, account_id
) a
WHERE a.shop_id = t.id AND t.owner_account_id IS NULL;
