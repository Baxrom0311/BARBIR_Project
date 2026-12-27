-- Cafe delivery by own couriers (docs/superpowers/specs/2026-12-27-cafe-delivery.md). Runs on every start: idempotent.
-- The optional "delivery" object of a delivery order's cafe payload: kept as JSONB (phone, address, landmark, note,
-- fee_uzs, payment), the fee also as a column for the Telegram summaries. NULL / 0 for every other order and for
-- orders from older kassas.
ALTER TABLE cafe_orders ADD COLUMN IF NOT EXISTS delivery_fee_uzs BIGINT NOT NULL DEFAULT 0;
ALTER TABLE cafe_orders ADD COLUMN IF NOT EXISTS delivery JSONB NULL;
