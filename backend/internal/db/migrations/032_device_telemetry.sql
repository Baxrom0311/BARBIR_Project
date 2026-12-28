-- 032: kassa telemetry (heartbeat v2), a 30-day telemetry history and remote device commands (send_diagnostics).
-- Idempotent (safe to run on every start). Purely additive: old kassas keep sending the v1 heartbeat.

-- Latest telemetry per device: the whole v2 part as JSONB plus typed "hot" columns for listing and alerting.
ALTER TABLE device_heartbeats ADD COLUMN IF NOT EXISTS telemetry              JSONB       NOT NULL DEFAULT '{}'::jsonb;
ALTER TABLE device_heartbeats ADD COLUMN IF NOT EXISTS app_version            TEXT        NOT NULL DEFAULT '';
ALTER TABLE device_heartbeats ADD COLUMN IF NOT EXISTS os_version             TEXT        NOT NULL DEFAULT '';
ALTER TABLE device_heartbeats ADD COLUMN IF NOT EXISTS client_time            TIMESTAMPTZ;
-- Kassa clock minus server clock at receipt, in seconds (positive = the kassa is ahead). Computed by the server.
ALTER TABLE device_heartbeats ADD COLUMN IF NOT EXISTS clock_skew_sec         BIGINT;
ALTER TABLE device_heartbeats ADD COLUMN IF NOT EXISTS printer_status         TEXT        NOT NULL DEFAULT '';
ALTER TABLE device_heartbeats ADD COLUMN IF NOT EXISTS last_error             TEXT        NOT NULL DEFAULT '';
ALTER TABLE device_heartbeats ADD COLUMN IF NOT EXISTS free_disk_bytes        BIGINT;
ALTER TABLE device_heartbeats ADD COLUMN IF NOT EXISTS db_size_bytes          BIGINT;
ALTER TABLE device_heartbeats ADD COLUMN IF NOT EXISTS integrity_check        TEXT        NOT NULL DEFAULT '';
ALTER TABLE device_heartbeats ADD COLUMN IF NOT EXISTS license_state          TEXT        NOT NULL DEFAULT '';
ALTER TABLE device_heartbeats ADD COLUMN IF NOT EXISTS crash_count_24h        BIGINT;
ALTER TABLE device_heartbeats ADD COLUMN IF NOT EXISTS oldest_pending_age_sec BIGINT;

-- History: one row per received heartbeat, kept 30 days (cleanup_device_telemetry, called hourly by the server).
CREATE TABLE IF NOT EXISTS device_telemetry (
    id             BIGSERIAL   PRIMARY KEY,
    shop_id        TEXT        NOT NULL,
    device_id      TEXT        NOT NULL,
    received_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    clock_skew_sec BIGINT,
    pending        BIGINT      NOT NULL DEFAULT 0,
    failed         BIGINT      NOT NULL DEFAULT 0,
    telemetry      JSONB       NOT NULL DEFAULT '{}'::jsonb
);
CREATE INDEX IF NOT EXISTS idx_device_telemetry_device ON device_telemetry (shop_id, device_id, received_at DESC);
CREATE INDEX IF NOT EXISTS idx_device_telemetry_received ON device_telemetry (received_at);

-- Remote commands for one device. The kassa receives undone commands in the heartbeat reply (delivered_at is set;
-- an undone command is offered again after 15 minutes, for at most 24 hours) and answers send_diagnostics with
-- POST /api/v1/devices/diagnostics (done_at + result).
CREATE TABLE IF NOT EXISTS device_commands (
    id           TEXT        PRIMARY KEY DEFAULT gen_random_uuid()::text,
    shop_id      TEXT        NOT NULL,
    device_id    TEXT        NOT NULL,
    kind         TEXT        NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    delivered_at TIMESTAMPTZ,
    done_at      TIMESTAMPTZ,
    result       JSONB
);
CREATE INDEX IF NOT EXISTS idx_device_commands_open ON device_commands (shop_id, device_id, created_at) WHERE done_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_device_commands_device ON device_commands (shop_id, device_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_device_commands_created ON device_commands (created_at);

-- Drops telemetry history and device commands older than `keep` (default 30 days). Returns the deleted history rows.
CREATE OR REPLACE FUNCTION cleanup_device_telemetry(keep INTERVAL DEFAULT INTERVAL '30 days') RETURNS BIGINT AS $$
DECLARE
    n BIGINT;
BEGIN
    DELETE FROM device_telemetry WHERE received_at < NOW() - keep;
    GET DIAGNOSTICS n = ROW_COUNT;
    DELETE FROM device_commands WHERE created_at < NOW() - keep;
    RETURN n;
END;
$$ LANGUAGE plpgsql;
