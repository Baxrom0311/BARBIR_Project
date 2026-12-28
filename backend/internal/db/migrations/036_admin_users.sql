-- 036: vendor admin panel accounts (Bari Biz! team), their cookie sessions and tenant notes. Idempotent (safe to
-- run on every start). Purely additive: LICENSE_ADMIN_TOKEN keeps working for every admin route.
--
-- Secrets at rest: password_hash is an argon2id PHC string (same parameters as accounts), totp_secret is
-- "v1:<base64 AES-256-GCM>" when ADMIN_TOTP_KEY is set or "plain:<base32>" without it (see
-- docs/ops/README.md), and a session is kept only as the SHA-256 of its cookie token.

CREATE TABLE IF NOT EXISTS admin_users (
    id             UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    email          TEXT        NOT NULL CHECK (email <> '' AND email = lower(email) AND length(email) <= 254),
    name           TEXT        NOT NULL DEFAULT '',
    password_hash  TEXT        NOT NULL,
    role           TEXT        NOT NULL DEFAULT 'readonly' CHECK (role IN ('owner', 'support', 'readonly')),
    totp_secret    TEXT        NOT NULL DEFAULT '',
    totp_enabled   BOOLEAN     NOT NULL DEFAULT FALSE,
    -- Newest TOTP time step accepted for this admin: a code is single use (replay of a step <= this is refused).
    totp_last_step BIGINT      NOT NULL DEFAULT 0,
    disabled       BOOLEAN     NOT NULL DEFAULT FALSE,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_login_at  TIMESTAMPTZ
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_admin_users_email ON admin_users (email);

CREATE TABLE IF NOT EXISTS admin_sessions (
    id         UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    token_hash BYTEA       NOT NULL UNIQUE,
    admin_id   UUID        NOT NULL REFERENCES admin_users (id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_seen  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at TIMESTAMPTZ NOT NULL,
    revoked_at TIMESTAMPTZ,
    ip         TEXT        NOT NULL DEFAULT '',
    ua         TEXT        NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_admin_sessions_admin ON admin_sessions (admin_id);
CREATE INDEX IF NOT EXISTS idx_admin_sessions_expires ON admin_sessions (expires_at);

-- Free-text support notes about a customer (vendor only, never shown to the shop).
ALTER TABLE tenants ADD COLUMN IF NOT EXISTS notes TEXT NOT NULL DEFAULT '';
