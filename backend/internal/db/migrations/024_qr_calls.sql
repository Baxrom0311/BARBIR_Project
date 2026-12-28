-- Guest calls from a table QR card (cafe module qr_call, docs/superpowers/specs/2026-12-27-cafe-qr-call.md):
-- "Ofitsiantni chaqirish" (kind 'waiter') / "Hisobni so'rash" (kind 'bill'). Written by the public POST
-- /menu/{token}/call, read and acknowledged by the shop's kassas (GET /api/v1/cafe/calls, POST .../calls/ack).
-- A call is live while acked_at IS NULL and it is younger than 15 minutes; rows older than 48 hours are deleted on the
-- next call of the shop. table_ref is the opaque per-table ref (never the table id). created_ip is kept only for abuse
-- investigation and is never returned. Runs on every start: idempotent.
CREATE TABLE IF NOT EXISTS qr_calls (
    id TEXT PRIMARY KEY,
    shop_id TEXT NOT NULL,
    table_ref TEXT NOT NULL,
    table_label TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL CHECK (kind IN ('waiter', 'bill')),
    created_at TIMESTAMPTZ NOT NULL,
    acked_at TIMESTAMPTZ NULL,
    created_ip TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS qr_calls_shop_created ON qr_calls (shop_id, created_at);
