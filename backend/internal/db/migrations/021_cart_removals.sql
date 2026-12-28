-- 021: cart removals (event type cart_removal): receipt lines a cashier took off BEFORE payment (line removed,
-- quantity lowered, basket cleared, receipt cancelled). Anti-theft audit, one row per removed product.
-- Idempotent (safe to run on every start).
CREATE TABLE IF NOT EXISTS cart_removals (
    shop_id      TEXT        NOT NULL,
    id           TEXT        NOT NULL,
    device_id    TEXT        NOT NULL DEFAULT '',
    shift_id     TEXT        NOT NULL DEFAULT '',
    staff_id     TEXT        NOT NULL DEFAULT '',
    cashier_name TEXT        NOT NULL DEFAULT '',
    product_id   TEXT        NOT NULL DEFAULT '',
    product_name TEXT        NOT NULL DEFAULT '',
    qty_base     BIGINT      NOT NULL DEFAULT 0,
    unit         TEXT        NOT NULL DEFAULT 'dona',
    amount       BIGINT      NOT NULL DEFAULT 0,
    action       TEXT        NOT NULL DEFAULT '',
    created_at   TEXT        NOT NULL DEFAULT '',
    received_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (shop_id, id)
);
CREATE INDEX IF NOT EXISTS idx_pg_s_cart_removals_shift ON cart_removals (shop_id, shift_id, created_at);
