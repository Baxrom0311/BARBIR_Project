-- Cafe configuration backup / replication (event cafe_config, docs/SYNC_PROTOCOL.md "Cafe configuration").
-- One row per (shop, kind, key): the full current state of a menu tile, modifier group, dish <-> group links, recipe or
-- table as the kassas send it. data NULL = deleted (kept as a tombstone so a stale create can never resurrect it).
-- Last writer wins by updated_at. Runs on every start: idempotent.
CREATE TABLE IF NOT EXISTS cafe_config (
    shop_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    key TEXT NOT NULL,
    data JSONB NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (shop_id, kind, key)
);
