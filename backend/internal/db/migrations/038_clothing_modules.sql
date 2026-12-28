-- 038: clothing modules (docs/design/business-types.md: variants, exchange, seasonal_discounts). Idempotent (safe
-- on every start), purely additive: existing rows get neutral defaults and every old sender keeps working.

-- Size / colour variants of a product (event product_variant_upsert). stock_qty is the variant's share of the
-- product's stock and only moves through sale / stock_intake events (same rule as products.stock_qty); the
-- product row keeps the aggregate. A variant barcode is unique within the shop (empty = none).
CREATE TABLE IF NOT EXISTS product_variants (
    shop_id    TEXT    NOT NULL,
    id         TEXT    NOT NULL,
    product_id TEXT    NOT NULL,
    size       TEXT    NOT NULL DEFAULT '',
    color      TEXT    NOT NULL DEFAULT '',
    sku        TEXT    NOT NULL DEFAULT '',
    barcode    TEXT    NOT NULL DEFAULT '',
    sale_price BIGINT  NULL,
    stock_qty  BIGINT  NOT NULL DEFAULT 0,
    is_active  BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TEXT    NOT NULL DEFAULT '',
    updated_at TEXT    NOT NULL DEFAULT '',
    PRIMARY KEY (shop_id, id)
);
CREATE INDEX IF NOT EXISTS idx_pg_s_product_variants_product ON product_variants (shop_id, product_id);
CREATE UNIQUE INDEX IF NOT EXISTS uq_pg_s_product_variants_barcode ON product_variants (shop_id, barcode) WHERE barcode <> '';

-- Receipt lines: the variant sold (id + printable label) and the seasonal discount already taken off line_total.
ALTER TABLE sale_items ADD COLUMN IF NOT EXISTS variant_id    TEXT   NOT NULL DEFAULT '';
ALTER TABLE sale_items ADD COLUMN IF NOT EXISTS variant_label TEXT   NOT NULL DEFAULT '';
ALTER TABLE sale_items ADD COLUMN IF NOT EXISTS discount_uzs  BIGINT NOT NULL DEFAULT 0;
ALTER TABLE sale_items ADD COLUMN IF NOT EXISTS discount_name TEXT   NOT NULL DEFAULT '';

-- Exchange: the refund record and the new sale of one exchange carry the same exchange_id ('' = none).
ALTER TABLE sales ADD COLUMN IF NOT EXISTS exchange_id TEXT NOT NULL DEFAULT '';

-- A delivery of one variant ('' = the product as a whole).
ALTER TABLE stock_intakes ADD COLUMN IF NOT EXISTS variant_id TEXT NOT NULL DEFAULT '';

-- Seasonal / collection discount rules (event discount_rule_upsert, last writer wins by updated_at). Deleting a
-- rule is is_active = false; the kassa applies the rules, the server only keeps and relays them.
CREATE TABLE IF NOT EXISTS discount_rules (
    shop_id     TEXT    NOT NULL,
    id          TEXT    NOT NULL,
    name        TEXT    NOT NULL DEFAULT '',
    percent     INT     NOT NULL DEFAULT 0,
    starts_on   TEXT    NOT NULL DEFAULT '',
    ends_on     TEXT    NOT NULL DEFAULT '',
    scope       TEXT    NOT NULL DEFAULT 'all',
    categories  JSONB   NOT NULL DEFAULT '[]'::jsonb,
    product_ids JSONB   NOT NULL DEFAULT '[]'::jsonb,
    is_active   BOOLEAN NOT NULL DEFAULT TRUE,
    created_at  TEXT    NOT NULL DEFAULT '',
    updated_at  TEXT    NOT NULL DEFAULT '',
    PRIMARY KEY (shop_id, id)
);
