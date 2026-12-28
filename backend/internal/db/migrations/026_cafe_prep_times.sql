-- Cafe kitchen preparation times (event cafe_prep_time, docs/superpowers/specs/2026-12-28-cafe-kitchen-times.md).
-- One row per kitchen-screen ticket that reached "ready": the newest ready_at wins (a ticket undone and made ready
-- again sends a newer event). Read by the Telegram /kafe report. Runs on every start: idempotent.
CREATE TABLE IF NOT EXISTS cafe_prep_times (
    shop_id TEXT NOT NULL,
    id TEXT NOT NULL,
    device_id TEXT NOT NULL DEFAULT '',
    order_ref TEXT NOT NULL DEFAULT '',
    sale_id TEXT NOT NULL DEFAULT '',
    order_no BIGINT NOT NULL DEFAULT 0,
    order_type TEXT NOT NULL DEFAULT '',
    station TEXT NOT NULL DEFAULT '',
    items BIGINT NOT NULL DEFAULT 0,
    sent_at TIMESTAMPTZ NULL,
    ready_at TIMESTAMPTZ NOT NULL,
    prep_sec BIGINT NOT NULL,
    late_after_sec BIGINT NOT NULL,
    PRIMARY KEY (shop_id, id)
);
CREATE INDEX IF NOT EXISTS idx_cafe_prep_times_ready ON cafe_prep_times (shop_id, ready_at);
