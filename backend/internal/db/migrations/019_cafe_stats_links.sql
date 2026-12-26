-- Cafe analytics accuracy (GET /api/v1/cafe/stats). Runs on every start: idempotent.
-- 1. sales.refund_of_sale_id: the sale a refund reverses (optional refund_of_sale_id of a refund sale payload;
--    '' = unknown / not a refund). Refunded cafe orders are netted out of the stats with it.
ALTER TABLE sales ADD COLUMN IF NOT EXISTS refund_of_sale_id TEXT NOT NULL DEFAULT '';
CREATE INDEX IF NOT EXISTS idx_pg_sales_refund_of ON sales (shop_id, refund_of_sale_id) WHERE refund_of_sale_id <> '';
-- 2. cafe_orders.kitchen_status_at: when the cafe_kitchen_status event last set kitchen_status (last writer wins;
--    NULL = still the status that came with the sale).
ALTER TABLE cafe_orders ADD COLUMN IF NOT EXISTS kitchen_status_at TIMESTAMPTZ NULL;
