-- Stock adjustments (event type stock_adjust): a signed base-unit correction of one product, recorded as a
-- movement. Idempotent (safe to run on every start, after 003_sync_log.sql).

CREATE TABLE IF NOT EXISTS stock_adjustments (
    shop_id      TEXT        NOT NULL,
    id           TEXT        NOT NULL,
    device_id    TEXT        NOT NULL DEFAULT '',
    product_id   TEXT        NOT NULL DEFAULT '',
    product_name TEXT        NOT NULL DEFAULT '',
    barcode      TEXT        NOT NULL DEFAULT '',
    delta_base   BIGINT      NOT NULL,
    reason       TEXT        NOT NULL DEFAULT '',
    created_by   TEXT        NOT NULL DEFAULT '',
    created_at   TEXT        NOT NULL DEFAULT '',
    received_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (shop_id, id)
);
CREATE INDEX IF NOT EXISTS idx_pg_s_stock_adjust_created ON stock_adjustments (shop_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_pg_devices_last_seen ON devices (shop_id, last_seen);
