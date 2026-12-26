-- Cafe loyalty / cashback (event loyalty_entry, docs/SYNC_PROTOCOL.md "Loyalty"). Append-only ledger per shop and
-- phone ("+998 90 123 45 67"); the balance is SUM(delta). Idempotent by (shop_id, id); a sale has at most one entry
-- per (kind, phone), so the same line relayed under another id is not counted twice. Runs on every start: idempotent.
CREATE TABLE IF NOT EXISTS loyalty_entries (
    shop_id TEXT NOT NULL,
    id TEXT NOT NULL,
    device_id TEXT NOT NULL DEFAULT '',
    phone TEXT NOT NULL,
    delta BIGINT NOT NULL,
    sale_id TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (shop_id, id)
);
CREATE UNIQUE INDEX IF NOT EXISTS ux_loyalty_sale_kind_phone ON loyalty_entries (shop_id, sale_id, kind, phone)
    WHERE sale_id <> '';
CREATE INDEX IF NOT EXISTS idx_loyalty_phone ON loyalty_entries (shop_id, phone, created_at);
