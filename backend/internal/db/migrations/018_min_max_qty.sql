-- 018: per-product reorder thresholds (base units, 0 = unset). Idempotent (safe to run on every start).
ALTER TABLE products ADD COLUMN IF NOT EXISTS min_qty BIGINT NOT NULL DEFAULT 0;
ALTER TABLE products ADD COLUMN IF NOT EXISTS max_qty BIGINT NOT NULL DEFAULT 0;
