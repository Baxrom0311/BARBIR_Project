-- Cafe owner "nazorat" alerts (docs/superpowers/specs/2026-12-28-cafe-alerts.md). Runs on every start: idempotent.
-- cafe_alert_settings: the per-shop opt-in of the Telegram /nazorat command (default: no row = off) and its thresholds
-- (JSON, models.CafeAlertSettings; a missing key keeps its default). enabled_at bounds the alerts to events after the
-- owner switched them on.
CREATE TABLE IF NOT EXISTS cafe_alert_settings (
    shop_id TEXT PRIMARY KEY,
    enabled BOOLEAN NOT NULL DEFAULT FALSE,
    enabled_at TIMESTAMPTZ NULL,
    config JSONB NOT NULL DEFAULT '{}'::jsonb,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- cafe_alerts_sent: dedupe keys of the alerts already sent ("refund:<sale id>", "call:<call id>", ...). A key is
-- claimed once (INSERT ... ON CONFLICT DO NOTHING); rows older than 7 days are pruned by the checker.
CREATE TABLE IF NOT EXISTS cafe_alerts_sent (
    shop_id TEXT NOT NULL,
    key TEXT NOT NULL,
    sent_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (shop_id, key)
);
CREATE INDEX IF NOT EXISTS idx_cafe_alerts_sent_at ON cafe_alerts_sent (sent_at);
