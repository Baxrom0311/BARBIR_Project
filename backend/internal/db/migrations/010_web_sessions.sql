-- Website cookie sessions (migration 010): account-level, opaque token in the bz_web cookie. Only
-- SHA-256(token) is stored. Idempotent (safe to run on every start, after 009_ai_usage.sql).

CREATE TABLE IF NOT EXISTS web_sessions (
    id         UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id UUID        NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    token_hash BYTEA       NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_seen  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at TIMESTAMPTZ NOT NULL,
    ip_masked  TEXT        NOT NULL DEFAULT '',
    ua_short   TEXT        NOT NULL DEFAULT '',
    revoked_at TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS idx_web_sessions_account ON web_sessions (account_id) WHERE revoked_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_web_sessions_expires ON web_sessions (expires_at);
