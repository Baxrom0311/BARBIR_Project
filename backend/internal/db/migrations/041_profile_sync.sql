-- 041: profile sync (docs/SYNC_PROTOCOL.md "Profile sync"). Idempotent (safe on every start), purely additive.
-- Written only by the sync events customer_upsert, supplier_upsert, shop_settings, quick_products and the tax
-- fields of product_upsert. Newest updated_at wins; an absent field keeps the stored value.

-- Customer / supplier profile: notes, payment deadline and the stamp of the last profile edit. updated_at keeps
-- its old meaning (bumped by ledger lines too), so the profile has its own last-writer-wins stamp.
ALTER TABLE customers ADD COLUMN IF NOT EXISTS notes TEXT NOT NULL DEFAULT '';
ALTER TABLE customers ADD COLUMN IF NOT EXISTS profile_updated_at TEXT NOT NULL DEFAULT '';
ALTER TABLE suppliers ADD COLUMN IF NOT EXISTS notes TEXT NOT NULL DEFAULT '';
ALTER TABLE suppliers ADD COLUMN IF NOT EXISTS deadline_at TEXT NOT NULL DEFAULT '';
ALTER TABLE suppliers ADD COLUMN IF NOT EXISTS profile_updated_at TEXT NOT NULL DEFAULT '';

-- Product tax codes (kassa table product_tax). NULL = never sent.
ALTER TABLE products ADD COLUMN IF NOT EXISTS mxik TEXT;
ALTER TABLE products ADD COLUMN IF NOT EXISTS package_code TEXT;
ALTER TABLE products ADD COLUMN IF NOT EXISTS vat_percent INTEGER;

-- Shop-wide receipt / shop settings (allow-listed keys only, models.ShopSettingKeys). stamps holds the
-- updated_at that set each key: last writer wins PER KEY, so two edits of different keys never undo each other.
CREATE TABLE IF NOT EXISTS shop_settings (
    shop_id    TEXT  NOT NULL PRIMARY KEY,
    settings   JSONB NOT NULL DEFAULT '{}'::jsonb,
    stamps     JSONB NOT NULL DEFAULT '{}'::jsonb,
    updated_at TEXT  NOT NULL DEFAULT '',
    updated_by TEXT  NOT NULL DEFAULT ''
);

-- Quick product buttons of the sales screen: one layout document per shop, last writer wins.
CREATE TABLE IF NOT EXISTS quick_products (
    shop_id    TEXT  NOT NULL PRIMARY KEY,
    groups     JSONB NOT NULL DEFAULT '[]'::jsonb,
    updated_at TEXT  NOT NULL DEFAULT '',
    updated_by TEXT  NOT NULL DEFAULT ''
);
