-- 035: device onboarding ("Telefoningizda skanerlang"). Idempotent (safe to run on every start). OAuth-device-flow
-- like: a fresh kassa asks for a code pair, shows the 6-character user_code as a QR, the owner approves it on the
-- website, and the kassa's poll picks up its shop credentials.
--
-- Secrets are never stored: device_code (the kassa's poll secret) is kept as its SHA-256, the kassa fingerprint
-- as the SHA-256 of its canonical JSON, and the shop sync token is minted only when the approved kassa polls (so
-- no credential ever sits in this table). user_code is short and public by design (it is on the screen); it is
-- single use (only a 'pending', unexpired row can be decided) and unique among the live rows.

-- Business type chosen during onboarding (module registry codes: grocery, cafe, fastfood, clothing, building, ...).
-- Free-form but shaped, so a new module code never needs a migration; the handler validates the known list.
ALTER TABLE tenants ADD COLUMN IF NOT EXISTS business_type TEXT;
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'tenants_business_type_shape') THEN
        ALTER TABLE tenants ADD CONSTRAINT tenants_business_type_shape
            CHECK (business_type IS NULL OR business_type ~ '^[a-z][a-z0-9_]{1,31}$');
    END IF;
END
$$;

-- Device sessions minted by an approved onboarding code record created_via = 'device_code'.
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conrelid = 'device_sessions'::regclass AND conname = 'device_sessions_created_via_check'
          AND pg_get_constraintdef(oid) LIKE '%device_code%'
    ) THEN
        ALTER TABLE device_sessions DROP CONSTRAINT IF EXISTS device_sessions_created_via_check;
        ALTER TABLE device_sessions ADD CONSTRAINT device_sessions_created_via_check
            CHECK (created_via IN ('login', 'signup', 'claim', 'qr', 'legacy', 'device_code'));
    END IF;
END
$$;

CREATE TABLE IF NOT EXISTS device_codes (
    id               UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    device_code_hash BYTEA       NOT NULL UNIQUE CHECK (length(device_code_hash) = 32),
    user_code        TEXT        NOT NULL CHECK (user_code ~ '^[A-Z0-9]{6}$'),
    device_id        TEXT        NOT NULL CHECK (device_id <> '' AND length(device_id) <= 128),
    device_name      TEXT        NOT NULL DEFAULT '',
    kind             TEXT        NOT NULL DEFAULT 'pos',
    fingerprint_hash TEXT        NOT NULL CHECK (length(fingerprint_hash) = 64),
    ip_masked        TEXT        NOT NULL DEFAULT '',
    status           TEXT        NOT NULL DEFAULT 'pending'
                                 CHECK (status IN ('pending', 'approved', 'denied', 'consumed')),
    account_id       UUID        REFERENCES accounts (id) ON DELETE SET NULL,
    shop_id          TEXT,
    business_type    TEXT,
    plan_code        TEXT        REFERENCES plans (code),
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at       TIMESTAMPTZ NOT NULL,
    decided_at       TIMESTAMPTZ,
    consumed_at      TIMESTAMPTZ
);
-- A live user_code is unique ('consumed' / 'denied' rows keep theirs only for the audit trail). An expired row
-- that is still 'pending' keeps its code until the janitor removes it; the 32^6 space makes a clash rare and the
-- insert simply retries with a new code.
CREATE UNIQUE INDEX IF NOT EXISTS idx_device_codes_live_user_code ON device_codes (user_code)
    WHERE status IN ('pending', 'approved');
CREATE INDEX IF NOT EXISTS idx_device_codes_expires ON device_codes (expires_at);
CREATE INDEX IF NOT EXISTS idx_device_codes_account ON device_codes (account_id, created_at DESC) WHERE account_id IS NOT NULL;
