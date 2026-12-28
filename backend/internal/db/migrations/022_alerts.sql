-- 022: vendor alert engine (internal/alerts). Idempotent (safe to run on every start). Purely additive: nothing
-- else reads these tables, and the engine only runs with ALERTS_ENGINE=true.

-- One row per alert occurrence. An alert is open while resolved_at IS NULL; the engine refreshes last_seen and
-- details on every evaluation and resolves it when the condition is gone. fingerprint = rule|shop|device[|key]:
-- at most one OPEN alert per fingerprint (a resolved one may reopen later as a new row).
CREATE TABLE IF NOT EXISTS alerts (
    id          BIGSERIAL   PRIMARY KEY,
    rule        TEXT        NOT NULL,
    severity    TEXT        NOT NULL CHECK (severity IN ('info', 'warn', 'critical')),
    shop_id     TEXT        NOT NULL DEFAULT '',
    device_id   TEXT,
    fingerprint TEXT        NOT NULL,
    first_seen  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_seen   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    resolved_at TIMESTAMPTZ,
    details     JSONB       NOT NULL DEFAULT '{}'::jsonb,
    acked_by    TEXT,
    acked_at    TIMESTAMPTZ
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_alerts_open_fingerprint ON alerts (fingerprint) WHERE resolved_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_alerts_shop ON alerts (shop_id, first_seen DESC);
CREATE INDEX IF NOT EXISTS idx_alerts_last_seen ON alerts (last_seen DESC);

-- Every vendor message actually delivered for an alert (the re-notify policy reads the newest one).
CREATE TABLE IF NOT EXISTS alert_notifications (
    id       BIGSERIAL   PRIMARY KEY,
    alert_id BIGINT      NOT NULL REFERENCES alerts (id) ON DELETE CASCADE,
    channel  TEXT        NOT NULL,
    kind     TEXT        NOT NULL DEFAULT 'open' CHECK (kind IN ('open', 'renotify', 'resolved')),
    sent_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_alert_notifications_alert ON alert_notifications (alert_id, sent_at DESC);

-- Counters of permanently rejected sync events (poison events), one row per push that had any. Only counts:
-- no payload, no event ids. The engine reads the last hour and deletes rows older than 2 days.
CREATE TABLE IF NOT EXISTS sync_rejections (
    id         BIGSERIAL   PRIMARY KEY,
    shop_id    TEXT        NOT NULL,
    device_id  TEXT        NOT NULL DEFAULT '',
    rejected   INT         NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_sync_rejections_created ON sync_rejections (created_at);
