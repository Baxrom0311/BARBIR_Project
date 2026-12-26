-- Product analytics ("Tahlil", migration 011). Idempotent (safe on every start, after 010).
--
-- product_class caches the AI (or later manual) classification of a product NAME into a shelf-life class and a
-- category. name_hash = md5(lower(btrim(name))): a renamed product is treated as unclassified again.
-- Only names are classified; nothing else about the product or the shop leaves the server.
CREATE TABLE IF NOT EXISTS product_class (
    shop_id     TEXT        NOT NULL,
    product_id  TEXT        NOT NULL,
    name_hash   TEXT        NOT NULL,
    class       TEXT        NOT NULL,
    category    TEXT        NOT NULL DEFAULT '',
    source      TEXT        NOT NULL DEFAULT 'ai',
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (shop_id, product_id)
);

-- Separate monthly counter for AI text calls (classifier + narrative), independent of the receipt-scan quota.
ALTER TABLE ai_usage ADD COLUMN IF NOT EXISTS ai_text_calls INT NOT NULL DEFAULT 0;

-- Aggregation scans: sales by day window (idx_pg_s_sales_created_at exists), their items by sale, and the movement
-- tables by created_at (all indexed per shop since 002/004). The covering index lets the daily aggregation read
-- sale_items without touching the heap for large shops.
CREATE INDEX IF NOT EXISTS idx_pg_s_sale_items_sale_cover
    ON sale_items (shop_id, sale_id) INCLUDE (product_id, base_qty, line_total, line_profit);
