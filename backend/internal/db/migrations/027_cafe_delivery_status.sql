-- Cafe delivery status sync (event cafe_delivery_status, docs/superpowers/specs/2026-12-27-cafe-delivery.md).
-- Runs on every start: idempotent. Set only by cafe_delivery_status events (merge rule models.DeliveryStatusWins);
-- '' / NULL = no status event yet (the order is still cooking, or it came from an older kassa).
ALTER TABLE cafe_orders ADD COLUMN IF NOT EXISTS delivery_status TEXT NOT NULL DEFAULT '';
ALTER TABLE cafe_orders ADD COLUMN IF NOT EXISTS delivery_courier TEXT NOT NULL DEFAULT '';
ALTER TABLE cafe_orders ADD COLUMN IF NOT EXISTS delivery_status_at TIMESTAMPTZ NULL;
ALTER TABLE cafe_orders ADD COLUMN IF NOT EXISTS delivered_at TIMESTAMPTZ NULL;
