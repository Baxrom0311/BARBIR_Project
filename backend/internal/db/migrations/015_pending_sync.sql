-- Reconciliation queues for out-of-order sync (migration 015). Idempotent (safe to run on every start).
--
-- pending_stock_moves: a sale / intake / writeoff / audit referenced a product the server did not know yet.
-- The stock effect is parked here and applied (then deleted) when the matching product_upsert arrives.
CREATE TABLE IF NOT EXISTS pending_stock_moves (
    shop_id    TEXT        NOT NULL,
    id         BIGSERIAL,
    product_id TEXT        NOT NULL DEFAULT '',
    barcode    TEXT        NOT NULL DEFAULT '',
    delta_base BIGINT      NOT NULL,
    source     TEXT        NOT NULL DEFAULT '',
    event_ref  TEXT        NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (shop_id, id)
);
CREATE INDEX IF NOT EXISTS idx_pg_pending_moves_product ON pending_stock_moves (shop_id, product_id) WHERE product_id <> '';
CREATE INDEX IF NOT EXISTS idx_pg_pending_moves_barcode ON pending_stock_moves (shop_id, barcode) WHERE barcode <> '';

-- pending_handover_accepts: a handover_accept reached the server before the shift_close of that shift.
-- It is applied (then deleted) when the closing event arrives.
CREATE TABLE IF NOT EXISTS pending_handover_accepts (
    shop_id       TEXT        NOT NULL,
    shift_id      TEXT        NOT NULL,
    received_cash BIGINT      NOT NULL DEFAULT 0,
    accepted_by   TEXT        NOT NULL DEFAULT '',
    accepted_at   TEXT        NOT NULL DEFAULT '',
    created_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (shop_id, shift_id)
);
