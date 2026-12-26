-- 016: SKU uniqueness + typed timestamp columns / composite indexes. Idempotent (safe to run on every start).

-- ---------------------------------------------------------------------------------------------------------
-- 1. SKU: one ACTIVE product per (shop, SKU), case-insensitive. The server resolves a collision in
--    ProcessSyncBatch (suffix -2, -3 ...; docs/SYNC_PROTOCOL.md). Existing duplicates are repaired first:
--    the oldest product keeps the SKU, every other active duplicate gets "<sku>-<id>" (nothing is deleted).
--    If the index still cannot be built (it should not happen), the server starts anyway and the
--    application-level rule keeps new data clean.
-- ---------------------------------------------------------------------------------------------------------
UPDATE products p
SET sku = p.sku || '-' || p.id
FROM (
    SELECT shop_id, id,
           ROW_NUMBER() OVER (PARTITION BY shop_id, lower(sku) ORDER BY created_at, id) AS rn
    FROM products
    WHERE is_active AND sku <> ''
) d
WHERE p.shop_id = d.shop_id AND p.id = d.id AND d.rn > 1;

DO $$
BEGIN
    CREATE UNIQUE INDEX IF NOT EXISTS uq_pg_s_products_sku_active
        ON products (shop_id, lower(sku)) WHERE sku <> '' AND is_active;
EXCEPTION WHEN unique_violation THEN
    RAISE NOTICE 'uq_pg_s_products_sku_active not created: duplicate SKUs remain';
END $$;

-- ---------------------------------------------------------------------------------------------------------
-- 2. Typed timestamps. created_at / opened_at stay TEXT (clients send them), a trigger mirrors them into a
--    real timestamptz column, so hot queries can use (shop_id, <ts>) indexes instead of evaluating the
--    plpgsql baribiz_safe_ts() for every row. Unparseable text gives NULL (same as baribiz_safe_ts).
-- ---------------------------------------------------------------------------------------------------------
ALTER TABLE sales             ADD COLUMN IF NOT EXISTS created_ts TIMESTAMPTZ;
ALTER TABLE stock_intakes     ADD COLUMN IF NOT EXISTS created_ts TIMESTAMPTZ;
ALTER TABLE stock_writeoffs   ADD COLUMN IF NOT EXISTS created_ts TIMESTAMPTZ;
ALTER TABLE inventory_audits  ADD COLUMN IF NOT EXISTS created_ts TIMESTAMPTZ;
ALTER TABLE stock_adjustments ADD COLUMN IF NOT EXISTS created_ts TIMESTAMPTZ;
ALTER TABLE shifts            ADD COLUMN IF NOT EXISTS opened_ts  TIMESTAMPTZ;

CREATE OR REPLACE FUNCTION baribiz_fill_created_ts() RETURNS trigger AS $$
BEGIN
    NEW.created_ts := baribiz_safe_ts(NEW.created_at);
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION baribiz_fill_opened_ts() RETURNS trigger AS $$
BEGIN
    NEW.opened_ts := baribiz_safe_ts(NEW.opened_at);
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DO $$
DECLARE
    t TEXT;
BEGIN
    FOREACH t IN ARRAY ARRAY['sales', 'stock_intakes', 'stock_writeoffs', 'inventory_audits', 'stock_adjustments'] LOOP
        EXECUTE format('DROP TRIGGER IF EXISTS trg_fill_created_ts ON %I', t);
        EXECUTE format('CREATE TRIGGER trg_fill_created_ts BEFORE INSERT OR UPDATE OF created_at ON %I FOR EACH ROW EXECUTE PROCEDURE baribiz_fill_created_ts()', t);
        EXECUTE format('UPDATE %I SET created_ts = baribiz_safe_ts(created_at) WHERE created_ts IS NULL', t);
    END LOOP;
END $$;

DROP TRIGGER IF EXISTS trg_fill_opened_ts ON shifts;
CREATE TRIGGER trg_fill_opened_ts BEFORE INSERT OR UPDATE OF opened_at ON shifts
    FOR EACH ROW EXECUTE PROCEDURE baribiz_fill_opened_ts();
UPDATE shifts SET opened_ts = baribiz_safe_ts(opened_at) WHERE opened_ts IS NULL;

CREATE INDEX IF NOT EXISTS idx_pg_s_sales_shop_ts      ON sales             (shop_id, created_ts DESC NULLS LAST);
CREATE INDEX IF NOT EXISTS idx_pg_s_intakes_shop_ts    ON stock_intakes     (shop_id, created_ts DESC NULLS LAST);
CREATE INDEX IF NOT EXISTS idx_pg_s_writeoffs_shop_ts  ON stock_writeoffs   (shop_id, created_ts DESC NULLS LAST);
CREATE INDEX IF NOT EXISTS idx_pg_s_audits_shop_ts     ON inventory_audits  (shop_id, created_ts DESC NULLS LAST);
CREATE INDEX IF NOT EXISTS idx_pg_s_adjust_shop_ts     ON stock_adjustments (shop_id, created_ts DESC NULLS LAST);
CREATE INDEX IF NOT EXISTS idx_pg_s_shifts_shop_opened ON shifts (shop_id, opened_ts DESC NULLS LAST, id DESC);
