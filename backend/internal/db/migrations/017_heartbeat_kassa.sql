-- 017: kassa heartbeats + kassa number assignment. Idempotent (safe to run on every start).

-- One row per (shop, device): the last POST /api/v1/heartbeat. Purely additive; old kassas never send one.
CREATE TABLE IF NOT EXISTS device_heartbeats (
    shop_id        TEXT        NOT NULL,
    device_id      TEXT        NOT NULL,
    last_seen      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    version        TEXT        NOT NULL DEFAULT '',
    pending        BIGINT      NOT NULL DEFAULT 0,
    failed         BIGINT      NOT NULL DEFAULT 0,
    last_backup_at TEXT        NOT NULL DEFAULT '',
    quick_check_ok BOOLEAN,
    kassa_no       INT         NOT NULL DEFAULT 0,
    PRIMARY KEY (shop_id, device_id)
);

-- POST /api/v1/devices/kassa-no looks up "which numbers are taken" in devices.kassa_no (column exists since 003).
CREATE INDEX IF NOT EXISTS idx_pg_s_devices_kassa ON devices (shop_id, kassa_no) WHERE kassa_no > 0;
