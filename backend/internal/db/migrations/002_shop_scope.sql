-- Multi-tenant scoping: every row belongs to a shop. Idempotent (safe to run on every start, after 001_init.sql).
-- Existing rows (if any) land in the legacy shop 'default'. Primary keys become (shop_id, id) so two shops can
-- hold the same ids/barcodes and a client can never overwrite another shop's row by sending its ids.

DO $$
DECLARE
    t TEXT;
BEGIN
    FOREACH t IN ARRAY ARRAY[
        'sync_events', 'products', 'shifts', 'sales', 'sale_items', 'stock_intakes',
        'stock_writeoffs', 'inventory_audits', 'inventory_audit_items', 'crash_reports'
    ] LOOP
        EXECUTE format('ALTER TABLE %I ADD COLUMN IF NOT EXISTS shop_id TEXT NOT NULL DEFAULT ''default''', t);
    END LOOP;

    -- Old single-column foreign keys must go before their parent primary keys can be replaced.
    ALTER TABLE sale_items DROP CONSTRAINT IF EXISTS sale_items_sale_id_fkey;
    ALTER TABLE inventory_audit_items DROP CONSTRAINT IF EXISTS inventory_audit_items_audit_id_fkey;

    FOREACH t IN ARRAY ARRAY[
        'sync_events', 'products', 'shifts', 'sales', 'sale_items', 'stock_intakes',
        'stock_writeoffs', 'inventory_audits', 'inventory_audit_items', 'crash_reports'
    ] LOOP
        IF NOT EXISTS (
            SELECT 1 FROM pg_constraint
            WHERE conname = t || '_shop_pkey' AND conrelid = t::regclass
        ) THEN
            EXECUTE format('ALTER TABLE %I DROP CONSTRAINT IF EXISTS %I', t, t || '_pkey');
            EXECUTE format('ALTER TABLE %I ADD CONSTRAINT %I PRIMARY KEY (shop_id, id)', t, t || '_shop_pkey');
        END IF;
    END LOOP;

    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'sale_items_shop_sale_fk' AND conrelid = 'sale_items'::regclass) THEN
        ALTER TABLE sale_items ADD CONSTRAINT sale_items_shop_sale_fk
            FOREIGN KEY (shop_id, sale_id) REFERENCES sales (shop_id, id) ON DELETE CASCADE;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'inventory_audit_items_shop_audit_fk' AND conrelid = 'inventory_audit_items'::regclass) THEN
        ALTER TABLE inventory_audit_items ADD CONSTRAINT inventory_audit_items_shop_audit_fk
            FOREIGN KEY (shop_id, audit_id) REFERENCES inventory_audits (shop_id, id) ON DELETE CASCADE;
    END IF;
END
$$;

CREATE INDEX IF NOT EXISTS idx_pg_s_sync_events_device ON sync_events (shop_id, device_id, received_at DESC);
CREATE INDEX IF NOT EXISTS idx_pg_s_products_barcode ON products (shop_id, barcode);
CREATE INDEX IF NOT EXISTS idx_pg_s_products_pack_barcode ON products (shop_id, pack_barcode) WHERE pack_barcode IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_pg_s_products_name ON products (shop_id, name);
CREATE INDEX IF NOT EXISTS idx_pg_s_products_low_stock ON products (shop_id, stock_qty) WHERE is_active = TRUE;
CREATE INDEX IF NOT EXISTS idx_pg_s_shifts_device ON shifts (shop_id, device_id, shift_number DESC);
CREATE INDEX IF NOT EXISTS idx_pg_s_sales_created_at ON sales (shop_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_pg_s_sales_debt ON sales (shop_id) WHERE payment_method = 'debt' AND is_refund = FALSE;
CREATE INDEX IF NOT EXISTS idx_pg_s_sale_items_sale ON sale_items (shop_id, sale_id);
CREATE INDEX IF NOT EXISTS idx_pg_s_sale_items_product ON sale_items (shop_id, product_id);
CREATE INDEX IF NOT EXISTS idx_pg_s_intakes_created ON stock_intakes (shop_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_pg_s_writeoffs_created ON stock_writeoffs (shop_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_pg_s_audits_created ON inventory_audits (shop_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_pg_s_audit_items_audit ON inventory_audit_items (shop_id, audit_id);
CREATE INDEX IF NOT EXISTS idx_pg_s_crash_reports_occurred ON crash_reports (shop_id, occurred_at DESC);
