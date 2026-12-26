-- Product units (dona|kg|litr|metr), delivery expiry dates, shift cash-difference reason, staff phone and
-- discount limit. Runs on every start: every statement is idempotent. The unit backfill happens only the
-- first time (when the column is created): weighed products become 'kg', everything else 'dona'.
DO $$
BEGIN
	IF NOT EXISTS (
		SELECT 1 FROM information_schema.columns
		WHERE table_schema = current_schema() AND table_name = 'products' AND column_name = 'unit'
	) THEN
		ALTER TABLE products ADD COLUMN unit TEXT NOT NULL DEFAULT 'dona';
		UPDATE products SET unit = 'kg' WHERE is_weighed;
	END IF;
END $$;

ALTER TABLE stock_intakes ADD COLUMN IF NOT EXISTS expiry_date TEXT;
ALTER TABLE shifts ADD COLUMN IF NOT EXISTS cash_diff_reason TEXT NOT NULL DEFAULT '';
ALTER TABLE staff ADD COLUMN IF NOT EXISTS phone TEXT NOT NULL DEFAULT '';
ALTER TABLE staff ADD COLUMN IF NOT EXISTS max_discount_pct INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_pg_intakes_expiry ON stock_intakes (shop_id, product_id, created_at DESC)
	WHERE expiry_date IS NOT NULL AND expiry_date <> '';
