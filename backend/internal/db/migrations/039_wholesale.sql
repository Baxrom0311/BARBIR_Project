-- 039: wholesale price lists (module "wholesale", docs/design/business-types.md). Idempotent (safe on every start),
-- purely additive. Written only by the sync events price_list_upsert, product_price_upsert and customer_price_list
-- (last writer wins per row by updated_at, models.FeaturesNewer). "Chakana" (retail) is no row: it is the product's
-- sale_price; the reserved list id "chakana" may only carry quantity tiers in product_prices.
CREATE TABLE IF NOT EXISTS price_lists (
    shop_id    TEXT NOT NULL,
    id         TEXT NOT NULL,
    name       TEXT NOT NULL DEFAULT '',
    sort_order INTEGER NOT NULL DEFAULT 0,
    deleted    BOOLEAN NOT NULL DEFAULT FALSE,
    updated_at TEXT NOT NULL DEFAULT '',
    updated_by TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (shop_id, id)
);

-- One product's price in one list. price NULL = the product's sale_price; tiers = [{"min_qty": base units,
-- "price": per base unit}] ascending. A row with neither is a removal (kept so an older event cannot revive it).
CREATE TABLE IF NOT EXISTS product_prices (
    shop_id       TEXT NOT NULL,
    product_id    TEXT NOT NULL,
    price_list_id TEXT NOT NULL,
    price         BIGINT NULL,
    tiers         JSONB NOT NULL DEFAULT '[]'::jsonb,
    updated_at    TEXT NOT NULL DEFAULT '',
    updated_by    TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (shop_id, product_id, price_list_id)
);
CREATE INDEX IF NOT EXISTS idx_product_prices_list ON product_prices (shop_id, price_list_id);

-- The price list a customer buys at (kassa customers are local; name / phone travel with the assignment).
-- price_list_id '' = Chakana.
CREATE TABLE IF NOT EXISTS customer_price_lists (
    shop_id       TEXT NOT NULL,
    customer_id   TEXT NOT NULL,
    customer_name TEXT NOT NULL DEFAULT '',
    phone         TEXT NOT NULL DEFAULT '',
    price_list_id TEXT NOT NULL DEFAULT '',
    updated_at    TEXT NOT NULL DEFAULT '',
    updated_by    TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (shop_id, customer_id)
);

-- The price list a sale was rung up at (snapshot; '' = Chakana, every older sale).
ALTER TABLE sales ADD COLUMN IF NOT EXISTS price_list_id TEXT NOT NULL DEFAULT '';
ALTER TABLE sales ADD COLUMN IF NOT EXISTS price_list_name TEXT NOT NULL DEFAULT '';
