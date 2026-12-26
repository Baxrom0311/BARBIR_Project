-- Tenant state (migration 007): structured customers / suppliers with their debt ledgers, projected from the
-- customer_debt_tx / supplier_tx / stock_intake events, plus kassa_no on sales and shifts for restore.
-- Idempotent (safe to run on every start, after 005_accounts.sql). Existing events are projected once by
-- Store.backfillTenantState (guarded by tenant_state_backfill).

CREATE TABLE IF NOT EXISTS customers (
    shop_id     TEXT   NOT NULL,
    id          TEXT   NOT NULL,
    name        TEXT   NOT NULL DEFAULT '',
    phone       TEXT   NOT NULL DEFAULT '',
    balance_uzs BIGINT NOT NULL DEFAULT 0,
    created_at  TEXT   NOT NULL DEFAULT '',
    updated_at  TEXT   NOT NULL DEFAULT '',
    PRIMARY KEY (shop_id, id)
);
CREATE INDEX IF NOT EXISTS idx_pg_s_customers_phone ON customers (shop_id, phone) WHERE phone <> '';

CREATE TABLE IF NOT EXISTS customer_debt_txs (
    shop_id           TEXT        NOT NULL,
    id                TEXT        NOT NULL,
    customer_id       TEXT        NOT NULL,
    customer_name     TEXT        NOT NULL DEFAULT '',
    customer_phone    TEXT        NOT NULL DEFAULT '',
    sale_id           TEXT        NOT NULL DEFAULT '',
    receipt_number    BIGINT      NOT NULL DEFAULT 0,
    tx_type           TEXT        NOT NULL,
    payment_method    TEXT        NOT NULL DEFAULT '',
    amount_uzs        BIGINT      NOT NULL,
    delta_uzs         BIGINT      NOT NULL,
    balance_after_uzs BIGINT      NOT NULL DEFAULT 0,
    note              TEXT        NOT NULL DEFAULT '',
    created_by        TEXT        NOT NULL DEFAULT '',
    created_at        TEXT        NOT NULL DEFAULT '',
    kassa_no          INT         NOT NULL DEFAULT 0,
    device_id         TEXT        NOT NULL DEFAULT '',
    received_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (shop_id, id)
);
CREATE INDEX IF NOT EXISTS idx_pg_s_customer_txs_customer ON customer_debt_txs (shop_id, customer_id);

CREATE TABLE IF NOT EXISTS suppliers (
    shop_id     TEXT   NOT NULL,
    id          TEXT   NOT NULL,
    name        TEXT   NOT NULL DEFAULT '',
    phone       TEXT   NOT NULL DEFAULT '',
    balance_uzs BIGINT NOT NULL DEFAULT 0,
    created_at  TEXT   NOT NULL DEFAULT '',
    updated_at  TEXT   NOT NULL DEFAULT '',
    PRIMARY KEY (shop_id, id)
);
CREATE INDEX IF NOT EXISTS idx_pg_s_suppliers_phone ON suppliers (shop_id, phone) WHERE phone <> '';

CREATE TABLE IF NOT EXISTS supplier_txs (
    shop_id           TEXT        NOT NULL,
    id                TEXT        NOT NULL,
    supplier_id       TEXT        NOT NULL,
    supplier_name     TEXT        NOT NULL DEFAULT '',
    supplier_phone    TEXT        NOT NULL DEFAULT '',
    tx_type           TEXT        NOT NULL,
    amount_uzs        BIGINT      NOT NULL,
    delta_uzs         BIGINT      NOT NULL,
    balance_after_uzs BIGINT      NOT NULL DEFAULT 0,
    note              TEXT        NOT NULL DEFAULT '',
    created_by        TEXT        NOT NULL DEFAULT '',
    created_at        TEXT        NOT NULL DEFAULT '',
    kassa_no          INT         NOT NULL DEFAULT 0,
    device_id         TEXT        NOT NULL DEFAULT '',
    received_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (shop_id, id)
);
CREATE INDEX IF NOT EXISTS idx_pg_s_supplier_txs_supplier ON supplier_txs (shop_id, supplier_id);

CREATE TABLE IF NOT EXISTS tenant_state_backfill (
    id      INT         PRIMARY KEY,
    done_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- kassa_no: sales carry it in their payload; shifts get it from the sales of the shift, else from the pushing
-- device. One-shot backfill from the raw sync_log (runs only when the column is added).
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns
                   WHERE table_schema = current_schema() AND table_name = 'sales' AND column_name = 'kassa_no') THEN
        ALTER TABLE sales ADD COLUMN kassa_no INT NOT NULL DEFAULT 0;
        UPDATE sales s SET kassa_no = (l.payload ->> 'kassa_no')::int
        FROM sync_log l
        WHERE l.shop_id = s.shop_id AND l.event_type = 'sale' AND l.entity_id = s.id
          AND jsonb_typeof(l.payload) = 'object' AND l.payload ->> 'kassa_no' ~ '^[0-9]{1,4}$';
        UPDATE sales s SET kassa_no = d.kassa_no
        FROM devices d
        WHERE s.kassa_no = 0 AND d.shop_id = s.shop_id AND d.device_id = s.device_id AND d.kassa_no > 0;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM information_schema.columns
                   WHERE table_schema = current_schema() AND table_name = 'shifts' AND column_name = 'kassa_no') THEN
        ALTER TABLE shifts ADD COLUMN kassa_no INT NOT NULL DEFAULT 0;
        UPDATE shifts h SET kassa_no = x.k
        FROM (SELECT shop_id, shift_id, MIN(kassa_no) AS k FROM sales WHERE kassa_no > 0 GROUP BY shop_id, shift_id) x
        WHERE x.shop_id = h.shop_id AND x.shift_id = h.id;
        UPDATE shifts h SET kassa_no = d.kassa_no
        FROM devices d
        WHERE h.kassa_no = 0 AND d.shop_id = h.shop_id AND d.device_id = h.device_id AND d.kassa_no > 0;
    END IF;
END
$$;
CREATE INDEX IF NOT EXISTS idx_pg_s_sales_kassa ON sales (shop_id, kassa_no, id);
CREATE INDEX IF NOT EXISTS idx_pg_s_shifts_kassa ON shifts (shop_id, kassa_no, id);
