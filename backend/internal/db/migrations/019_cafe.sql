-- Cafe / fast-food mode (docs/superpowers/specs/2026-12-26-cafe-fastfood-v2-design.md "Backend (Go)").
-- Runs on every start: every statement is idempotent. Existing products keep track_stock = true, so a plain
-- shop behaves exactly as before; dishes (track_stock = false) are sold without touching stock_qty.
ALTER TABLE products ADD COLUMN IF NOT EXISTS track_stock BOOLEAN NOT NULL DEFAULT TRUE;

-- One row per cafe sale (the optional "cafe" object of a sale event). Shop-scoped like sales.
CREATE TABLE IF NOT EXISTS cafe_orders (
    shop_id TEXT NOT NULL,
    id TEXT NOT NULL,
    sale_id TEXT NOT NULL,
    order_no BIGINT NOT NULL,
    order_day TEXT NOT NULL,
    order_type TEXT NOT NULL DEFAULT 'dine_in',
    table_label TEXT NOT NULL DEFAULT '',
    note TEXT NOT NULL DEFAULT '',
    service_charge_uzs BIGINT NOT NULL DEFAULT 0,
    kitchen_status TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (shop_id, id),
    UNIQUE (shop_id, sale_id)
);
CREATE INDEX IF NOT EXISTS idx_pg_cafe_orders_day ON cafe_orders (shop_id, order_day);

CREATE TABLE IF NOT EXISTS cafe_order_lines (
    shop_id TEXT NOT NULL,
    order_id TEXT NOT NULL,
    line_no INTEGER NOT NULL,
    product_id TEXT NOT NULL DEFAULT '',
    name TEXT NOT NULL DEFAULT '',
    qty BIGINT NOT NULL DEFAULT 0,
    note TEXT NOT NULL DEFAULT '',
    to_kitchen BOOLEAN NOT NULL DEFAULT TRUE,
    PRIMARY KEY (shop_id, order_id, line_no)
);

-- Per-shop feature profile (desktop CafeFeatures JSON: business_type shop|fastfood|cafe + module switches).
CREATE TABLE IF NOT EXISTS shop_features (
    shop_id TEXT PRIMARY KEY,
    features JSONB NOT NULL DEFAULT '{}'::jsonb,
    updated_at TEXT NOT NULL DEFAULT ''
);
