-- 020: server data epoch. One row with a random id that names "this copy of the data". The restore runbook
-- rotates it (docs/ops/README.md) after the database is restored from a backup; kassas see the new value in
-- /health and the push reply and re-send their recent synced events (push is idempotent). Idempotent: the row
-- is seeded once and never changed by a later run of this file.
CREATE TABLE IF NOT EXISTS server_epoch (
    id         INT         PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    epoch      TEXT        NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
INSERT INTO server_epoch (id, epoch) VALUES (1, gen_random_uuid()::text) ON CONFLICT (id) DO NOTHING;
