-- 034: business type + module overrides per shop (docs/design/business-types.md). Idempotent (safe on every start),
-- purely additive. One row per shop: the latest business_modules profile (last writer wins by updated_at, same rule
-- as shop_features). No row = never configured: every built module stays on (existing shops lose nothing).
-- Cafe switches stay in shop_features; the cafe modules of the registry are read from there.
CREATE TABLE IF NOT EXISTS shop_modules (
    shop_id       TEXT PRIMARY KEY,
    business_type TEXT NOT NULL DEFAULT 'grocery',
    modules       JSONB NOT NULL DEFAULT '{}'::jsonb,
    updated_at    TEXT NOT NULL DEFAULT '',
    updated_by    TEXT NOT NULL DEFAULT ''
);
