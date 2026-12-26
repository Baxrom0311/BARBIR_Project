-- Sync protocol v2: per-shop append-only event log (pull), device registry, SKU / weighed product fields.
-- Idempotent (safe to run on every start, after 002_shop_scope.sql).

CREATE TABLE IF NOT EXISTS sync_log (
    shop_id     TEXT        NOT NULL,
    seq         BIGSERIAL,
    device_id   TEXT        NOT NULL,
    event_id    TEXT        NOT NULL,
    event_type  TEXT        NOT NULL,
    entity_id   TEXT        NOT NULL,
    payload     JSONB       NOT NULL,
    created_at  TEXT        NOT NULL DEFAULT '',
    received_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (shop_id, event_id)
);
CREATE INDEX IF NOT EXISTS idx_pg_sync_log_shop_seq ON sync_log (shop_id, seq);

CREATE TABLE IF NOT EXISTS devices (
    shop_id     TEXT        NOT NULL,
    device_id   TEXT        NOT NULL,
    kassa_no    INT         NOT NULL DEFAULT 0,
    app_version TEXT,
    last_seen   TIMESTAMPTZ,
    first_seen  TIMESTAMPTZ,
    PRIMARY KEY (shop_id, device_id)
);

ALTER TABLE products ADD COLUMN IF NOT EXISTS sku TEXT NOT NULL DEFAULT '';
ALTER TABLE products ADD COLUMN IF NOT EXISTS is_weighed BOOLEAN NOT NULL DEFAULT FALSE;
-- Plain index on purpose: SKU uniqueness is resolved by the clients, never rejected by the server.
CREATE INDEX IF NOT EXISTS idx_pg_s_products_sku ON products (shop_id, sku) WHERE sku <> '';
