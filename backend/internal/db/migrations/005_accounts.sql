-- Phone+password accounts; one account can own many shops. Idempotent (safe to run on every start, after
-- 004_stock_adjust.sql). PostgreSQL only; the single-shop JSON store has no accounts.

CREATE TABLE IF NOT EXISTS accounts (
    id            UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    phone         TEXT        NOT NULL UNIQUE,
    password_hash TEXT        NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS account_shops (
    account_id UUID        NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    shop_id    TEXT        NOT NULL,
    store_name TEXT        NOT NULL DEFAULT '',
    linked_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (account_id, shop_id)
);
CREATE INDEX IF NOT EXISTS idx_account_shops_shop ON account_shops (shop_id);
