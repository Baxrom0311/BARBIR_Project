-- Cashier shifts: staff (personal PIN, synced from the kassas), cash operations, and the open/close/handover
-- state on shifts. Runs on every start: every statement is idempotent. Existing shifts keep the defaults
-- (close_kind 'normal', counted true, handover_status 'none').
CREATE TABLE IF NOT EXISTS staff (
    shop_id TEXT NOT NULL,
    id TEXT NOT NULL,
    full_name TEXT NOT NULL DEFAULT '',
    role TEXT NOT NULL DEFAULT 'kassir',
    pin_hash TEXT NOT NULL DEFAULT '',
    active BOOLEAN NOT NULL DEFAULT TRUE,
    updated_at TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (shop_id, id)
);

CREATE TABLE IF NOT EXISTS cash_ops (
    shop_id TEXT NOT NULL,
    id TEXT NOT NULL,
    shift_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    amount_uzs BIGINT NOT NULL DEFAULT 0,
    reason TEXT NOT NULL DEFAULT '',
    note TEXT NOT NULL DEFAULT '',
    counterpart_shift_id TEXT,
    created_by TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (shop_id, id)
);
CREATE INDEX IF NOT EXISTS idx_pg_cash_ops_shift ON cash_ops (shop_id, shift_id);

ALTER TABLE shifts ADD COLUMN IF NOT EXISTS staff_id TEXT NOT NULL DEFAULT '';
ALTER TABLE shifts ADD COLUMN IF NOT EXISTS closed_by TEXT NOT NULL DEFAULT '';
ALTER TABLE shifts ADD COLUMN IF NOT EXISTS close_kind TEXT NOT NULL DEFAULT 'normal';
ALTER TABLE shifts ADD COLUMN IF NOT EXISTS counted BOOLEAN NOT NULL DEFAULT TRUE;
ALTER TABLE shifts ADD COLUMN IF NOT EXISTS handover_status TEXT NOT NULL DEFAULT 'none';
ALTER TABLE shifts ADD COLUMN IF NOT EXISTS handover_cash BIGINT;
ALTER TABLE shifts ADD COLUMN IF NOT EXISTS handover_at TEXT;
ALTER TABLE shifts ADD COLUMN IF NOT EXISTS handover_by TEXT NOT NULL DEFAULT '';

CREATE INDEX IF NOT EXISTS idx_pg_s_shifts_shop_number ON shifts (shop_id, shift_number DESC, id);
CREATE INDEX IF NOT EXISTS idx_pg_s_shifts_open ON shifts (shop_id, status, handover_status);
