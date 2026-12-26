-- Bari Biz! Cloud PostgreSQL Schema (Idempotent Sync + High-Performance Indexes)

CREATE TABLE IF NOT EXISTS sync_events (
    id TEXT PRIMARY KEY,
    device_id TEXT NOT NULL,
    event_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    received_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_pg_sync_events_device ON sync_events(device_id, received_at DESC);

CREATE TABLE IF NOT EXISTS products (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    barcode TEXT NOT NULL,
    pack_barcode TEXT,
    category TEXT NOT NULL DEFAULT 'Ichimliklar',
    pack_qty BIGINT NOT NULL DEFAULT 1,
    stock_qty BIGINT NOT NULL DEFAULT 0,
    min_stock_qty BIGINT NOT NULL DEFAULT 10,
    cost_price BIGINT NOT NULL DEFAULT 0,
    sale_price BIGINT NOT NULL DEFAULT 0,
    pack_sale_price BIGINT,
    is_marked BOOLEAN NOT NULL DEFAULT FALSE,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_pg_products_barcode ON products(barcode);
CREATE INDEX IF NOT EXISTS idx_pg_products_name ON products(name);
CREATE INDEX IF NOT EXISTS idx_pg_products_low_stock ON products(stock_qty) WHERE is_active = TRUE;

CREATE TABLE IF NOT EXISTS shifts (
    id TEXT PRIMARY KEY,
    device_id TEXT NOT NULL,
    shift_number BIGINT NOT NULL,
    cashier_name TEXT NOT NULL,
    opened_at TEXT NOT NULL,
    closed_at TEXT,
    opening_cash BIGINT NOT NULL DEFAULT 0,
    expected_cash BIGINT NOT NULL DEFAULT 0,
    actual_cash BIGINT,
    cash_diff BIGINT,
    total_cash_sales BIGINT NOT NULL DEFAULT 0,
    total_card_sales BIGINT NOT NULL DEFAULT 0,
    total_debt_sales BIGINT NOT NULL DEFAULT 0,
    total_refunds BIGINT NOT NULL DEFAULT 0,
    total_sales_count BIGINT NOT NULL DEFAULT 0,
    net_profit BIGINT NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'closed'
);

CREATE INDEX IF NOT EXISTS idx_pg_shifts_device ON shifts(device_id, shift_number DESC);

CREATE TABLE IF NOT EXISTS sales (
    id TEXT PRIMARY KEY,
    device_id TEXT NOT NULL,
    receipt_number BIGINT NOT NULL,
    shift_id TEXT NOT NULL,
    cashier_name TEXT NOT NULL,
    payment_method TEXT NOT NULL,
    customer_name TEXT NOT NULL DEFAULT '',
    subtotal_uzs BIGINT NOT NULL,
    discount_uzs BIGINT NOT NULL DEFAULT 0,
    total_uzs BIGINT NOT NULL,
    paid_uzs BIGINT NOT NULL,
    change_uzs BIGINT NOT NULL DEFAULT 0,
    total_cost_uzs BIGINT NOT NULL DEFAULT 0,
    net_profit_uzs BIGINT NOT NULL DEFAULT 0,
    is_refund BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_pg_sales_created_at ON sales(created_at DESC);
CREATE INDEX IF NOT EXISTS idx_pg_sales_debt ON sales(payment_method) WHERE payment_method = 'debt' AND is_refund = FALSE;

CREATE TABLE IF NOT EXISTS sale_items (
    id TEXT PRIMARY KEY,
    sale_id TEXT NOT NULL REFERENCES sales(id) ON DELETE CASCADE,
    product_id TEXT NOT NULL,
    product_name TEXT NOT NULL,
    barcode TEXT NOT NULL,
    sold_as_pack BOOLEAN NOT NULL DEFAULT FALSE,
    pack_qty BIGINT NOT NULL DEFAULT 1,
    input_qty BIGINT NOT NULL,
    base_qty BIGINT NOT NULL,
    unit_price BIGINT NOT NULL,
    unit_cost BIGINT NOT NULL,
    line_total BIGINT NOT NULL,
    line_profit BIGINT NOT NULL,
    marking_code TEXT
);

CREATE INDEX IF NOT EXISTS idx_pg_sale_items_sale_id ON sale_items(sale_id);
CREATE INDEX IF NOT EXISTS idx_pg_sale_items_product_id ON sale_items(product_id);

CREATE TABLE IF NOT EXISTS stock_intakes (
    id TEXT PRIMARY KEY,
    device_id TEXT NOT NULL,
    supplier_id TEXT,
    supplier_name TEXT NOT NULL,
    product_id TEXT NOT NULL,
    product_name TEXT NOT NULL,
    packs_qty BIGINT NOT NULL DEFAULT 0,
    units_qty BIGINT NOT NULL DEFAULT 0,
    pack_qty BIGINT NOT NULL DEFAULT 1,
    total_base_qty BIGINT NOT NULL,
    unit_cost BIGINT NOT NULL,
    pack_cost BIGINT NOT NULL,
    total_cost BIGINT NOT NULL,
    paid_uzs BIGINT NOT NULL DEFAULT 0,
    debt_uzs BIGINT NOT NULL DEFAULT 0,
    notes TEXT NOT NULL DEFAULT '',
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_pg_intakes_created ON stock_intakes(created_at DESC);

CREATE TABLE IF NOT EXISTS stock_writeoffs (
    id TEXT PRIMARY KEY,
    device_id TEXT NOT NULL,
    product_id TEXT NOT NULL,
    product_name TEXT NOT NULL,
    qty_base BIGINT NOT NULL,
    unit_cost BIGINT NOT NULL,
    total_loss BIGINT NOT NULL,
    reason TEXT NOT NULL,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS inventory_audits (
    id TEXT PRIMARY KEY,
    device_id TEXT NOT NULL,
    title TEXT NOT NULL,
    auditor_name TEXT NOT NULL,
    total_products BIGINT NOT NULL DEFAULT 0,
    counted_products BIGINT NOT NULL DEFAULT 0,
    discrepancy_count BIGINT NOT NULL DEFAULT 0,
    total_diff_value_uzs BIGINT NOT NULL DEFAULT 0,
    notes TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_pg_inventory_audits_created ON inventory_audits(created_at DESC);

CREATE TABLE IF NOT EXISTS inventory_audit_items (
    id TEXT PRIMARY KEY,
    audit_id TEXT NOT NULL REFERENCES inventory_audits(id) ON DELETE CASCADE,
    product_id TEXT NOT NULL,
    product_name TEXT NOT NULL,
    barcode TEXT NOT NULL,
    pack_qty BIGINT NOT NULL DEFAULT 1,
    expected_qty BIGINT NOT NULL,
    counted_qty BIGINT NOT NULL,
    diff_qty BIGINT NOT NULL,
    unit_cost BIGINT NOT NULL DEFAULT 0,
    diff_value_uzs BIGINT NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_pg_inventory_audit_items_audit ON inventory_audit_items(audit_id);

CREATE TABLE IF NOT EXISTS crash_reports (
    id TEXT PRIMARY KEY,
    device_id TEXT NOT NULL,
    store_name TEXT NOT NULL DEFAULT '',
    app_version TEXT NOT NULL DEFAULT '',
    os_info TEXT NOT NULL DEFAULT '',
    level TEXT NOT NULL DEFAULT 'error',
    title TEXT NOT NULL,
    message TEXT NOT NULL,
    stack_trace TEXT NOT NULL DEFAULT '',
    context TEXT NOT NULL DEFAULT '',
    occurred_at TEXT NOT NULL,
    received_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_pg_crash_reports_occurred ON crash_reports(occurred_at DESC);
CREATE INDEX IF NOT EXISTS idx_pg_crash_reports_device ON crash_reports(device_id, occurred_at DESC);

-- Client-supplied created_at values are TEXT; one malformed row must never break date-range queries.
CREATE OR REPLACE FUNCTION baribiz_safe_ts(t TEXT) RETURNS TIMESTAMPTZ AS $$
BEGIN
    RETURN t::timestamptz;
EXCEPTION WHEN others THEN
    RETURN NULL;
END;
$$ LANGUAGE plpgsql STABLE;
