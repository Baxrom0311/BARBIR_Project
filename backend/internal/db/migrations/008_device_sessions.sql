-- Per-device sessions (migration 008): every credential minted by login / signup / device link / QR login is a
-- revocable session. Only SHA-256(secret) of the bd1.<id>.<secret> token is stored. Idempotent (safe to run
-- on every start, after 007_tenant_state.sql). Legacy stateless shop tokens (bz1.*) keep working without a row.

CREATE TABLE IF NOT EXISTS device_sessions (
    id          UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    shop_id     TEXT        NOT NULL,
    device_id   TEXT        NOT NULL,
    device_name TEXT        NOT NULL DEFAULT 'Qurilma',
    kind        TEXT        NOT NULL DEFAULT 'unknown' CHECK (kind IN ('pos', 'phone', 'unknown')),
    token_hash  BYTEA       NOT NULL UNIQUE,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_seen   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_ip     TEXT        NOT NULL DEFAULT '',
    revoked_at  TIMESTAMPTZ,
    created_via TEXT        NOT NULL DEFAULT 'login' CHECK (created_via IN ('login', 'signup', 'claim', 'qr', 'legacy'))
);
CREATE INDEX IF NOT EXISTS idx_device_sessions_shop ON device_sessions (shop_id);
CREATE INDEX IF NOT EXISTS idx_device_sessions_token ON device_sessions (token_hash);
CREATE INDEX IF NOT EXISTS idx_device_sessions_shop_device ON device_sessions (shop_id, device_id) WHERE revoked_at IS NULL;
