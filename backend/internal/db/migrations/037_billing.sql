-- 037: subscription billing (prepaid first, no automatic charge yet). Idempotent (safe to run on every start,
-- after 029_tenants_licenses.sql which creates plans / tenants / admin_audit_log).
--
-- Policy (docs/legal/oferta-billing-draft.md): a suspended shop's kassas KEEP SELLING offline and keep pushing
-- sales to /sync/push; only cloud features (AI, phone/web edits) answer 402 subscription_required. Nothing in
-- this schema is ever consulted by the sync path.
--
-- Money is BIGINT so'm (UZS), never floats. Payme amounts (tiyin) are converted at the provider boundary.

-- One subscription per shop (tenant). A shop without a row has never been billed and keeps every cloud feature
-- (grandfathered): rows appear only when a payment lands or an admin starts a trial / sets a plan.
-- auto_renew and payment_method_id are reserved for card-token renewal (Payme Subscribe / Click card token);
-- they stay false / NULL until that exists.
CREATE TABLE IF NOT EXISTS subscriptions (
    tenant_id            TEXT        PRIMARY KEY REFERENCES tenants (id),
    plan_code            TEXT        NOT NULL REFERENCES plans (code),
    status               TEXT        NOT NULL
                                     CHECK (status IN ('trialing', 'active', 'past_due', 'suspended', 'canceled')),
    billing_cycle        TEXT        NOT NULL DEFAULT 'monthly' CHECK (billing_cycle IN ('monthly', 'annual')),
    period_start         TIMESTAMPTZ NOT NULL,
    period_end           TIMESTAMPTZ NOT NULL,
    grace_until          TIMESTAMPTZ,
    cancel_at_period_end BOOLEAN     NOT NULL DEFAULT FALSE,
    auto_renew           BOOLEAN     NOT NULL DEFAULT FALSE,
    payment_method_id    TEXT,
    created_at           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (period_end > period_start)
);
CREATE INDEX IF NOT EXISTS idx_subscriptions_status_end ON subscriptions (status, period_end);

-- Per-year invoice counter: numbers are BB-<year>-<6 digits>, allocated inside the invoice's transaction so a
-- rolled-back invoice does not burn a number.
CREATE TABLE IF NOT EXISTS invoice_counters (
    year INT    PRIMARY KEY CHECK (year BETWEEN 2000 AND 9999),
    last BIGINT NOT NULL DEFAULT 0 CHECK (last >= 0)
);

-- period_start / period_end are a forecast while the invoice is open and the real paid period once it is paid
-- (a late payment starts from the payment time). provider / provider_txn_id name the payment that paid it.
CREATE TABLE IF NOT EXISTS invoices (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    number          TEXT        NOT NULL UNIQUE,
    tenant_id       TEXT        NOT NULL REFERENCES tenants (id),
    plan_code       TEXT        NOT NULL REFERENCES plans (code),
    billing_cycle   TEXT        NOT NULL CHECK (billing_cycle IN ('monthly', 'annual')),
    period_months   INT         NOT NULL CHECK (period_months BETWEEN 1 AND 36),
    amount_uzs      BIGINT      NOT NULL CHECK (amount_uzs > 0),
    period_start    TIMESTAMPTZ,
    period_end      TIMESTAMPTZ,
    status          TEXT        NOT NULL DEFAULT 'open' CHECK (status IN ('draft', 'open', 'paid', 'void')),
    due_at          TIMESTAMPTZ NOT NULL,
    paid_at         TIMESTAMPTZ,
    provider        TEXT,
    provider_txn_id TEXT,
    created_by      TEXT        NOT NULL DEFAULT '',
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK ((status = 'paid') = (paid_at IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS idx_invoices_tenant ON invoices (tenant_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_invoices_status ON invoices (status, created_at DESC);
-- At most one open invoice per shop: a new one voids the previous open one (unless a payment is in flight).
CREATE UNIQUE INDEX IF NOT EXISTS uq_invoices_one_open ON invoices (tenant_id) WHERE status = 'open';

-- One row per provider transaction (Payme transaction id, Click click_trans_id, or a manual cash / bank entry).
-- id doubles as Payme's "transaction" and Click's merchant_prepare_id / merchant_confirm_id (Click wants an
-- integer). provider_time is the provider's own timestamp (Payme "time", ms) used by GetStatement.
CREATE TABLE IF NOT EXISTS payments (
    id              BIGSERIAL   PRIMARY KEY,
    provider        TEXT        NOT NULL CHECK (provider IN ('payme', 'click', 'cash', 'bank')),
    provider_txn_id TEXT        NOT NULL CHECK (provider_txn_id <> '' AND length(provider_txn_id) <= 200),
    invoice_id      UUID        NOT NULL REFERENCES invoices (id),
    tenant_id       TEXT        NOT NULL,
    state           TEXT        NOT NULL DEFAULT 'created'
                                CHECK (state IN ('created', 'performed', 'canceled', 'canceled_after_perform')),
    amount_uzs      BIGINT      NOT NULL CHECK (amount_uzs > 0),
    provider_time   BIGINT      NOT NULL DEFAULT 0,
    cancel_reason   INT,
    raw             JSONB       NOT NULL DEFAULT '{}'::jsonb,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    performed_at    TIMESTAMPTZ,
    canceled_at     TIMESTAMPTZ,
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (provider, provider_txn_id)
);
CREATE INDEX IF NOT EXISTS idx_payments_invoice ON payments (invoice_id);
CREATE INDEX IF NOT EXISTS idx_payments_provider_time ON payments (provider, provider_time);
-- An invoice is paid by exactly one payment, whatever the provider.
CREATE UNIQUE INDEX IF NOT EXISTS uq_payments_one_performed ON payments (invoice_id) WHERE state = 'performed';

-- Billing audit trail (state changes, payments, reconciler actions). Append-only like admin_audit_log; no
-- foreign keys so the trail outlives anything it mentions.
CREATE TABLE IF NOT EXISTS billing_events (
    id         BIGSERIAL   PRIMARY KEY,
    at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    tenant_id  TEXT        NOT NULL,
    invoice_id UUID,
    payment_id BIGINT,
    kind       TEXT        NOT NULL,
    actor      TEXT        NOT NULL DEFAULT 'system',
    details    JSONB       NOT NULL DEFAULT '{}'::jsonb
);
CREATE INDEX IF NOT EXISTS idx_billing_events_tenant ON billing_events (tenant_id, at DESC);

CREATE OR REPLACE FUNCTION billing_events_append_only() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'billing_events is append-only: % refused', TG_OP
        USING ERRCODE = 'insufficient_privilege';
END
$$;

DROP TRIGGER IF EXISTS billing_events_no_update_delete ON billing_events;
CREATE TRIGGER billing_events_no_update_delete
    BEFORE UPDATE OR DELETE ON billing_events
    FOR EACH ROW EXECUTE FUNCTION billing_events_append_only();
