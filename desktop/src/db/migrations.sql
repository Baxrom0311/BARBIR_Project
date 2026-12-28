-- BARIBR (SAVDO PRO) SQLite Schema
-- Requires: PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS suppliers (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    phone TEXT NOT NULL DEFAULT '',
    notes TEXT NOT NULL DEFAULT '',
    debt_uzs INTEGER NOT NULL DEFAULT 0,
    deadline_at TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS supplier_transactions (
    id TEXT PRIMARY KEY,
    supplier_id TEXT NOT NULL REFERENCES suppliers(id) ON DELETE CASCADE,
    tx_type TEXT NOT NULL CHECK (tx_type IN ('payment', 'debt', 'advance', 'intake')),
    amount_uzs INTEGER NOT NULL CHECK (amount_uzs > 0),
    balance_after_uzs INTEGER NOT NULL,
    note TEXT NOT NULL DEFAULT '',
    created_by TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_supplier_tx_sup ON supplier_transactions(supplier_id, created_at DESC);

CREATE TABLE IF NOT EXISTS products (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    barcode TEXT NOT NULL UNIQUE,
    pack_barcode TEXT UNIQUE,
    category TEXT NOT NULL DEFAULT 'Ichimliklar',
    pack_qty INTEGER NOT NULL DEFAULT 1 CHECK (pack_qty >= 1),
    stock_qty INTEGER NOT NULL DEFAULT 0,
    min_stock_qty INTEGER NOT NULL DEFAULT 10,
    cost_price INTEGER NOT NULL DEFAULT 0 CHECK (cost_price >= 0),
    sale_price INTEGER NOT NULL DEFAULT 0 CHECK (sale_price >= 0),
    pack_sale_price INTEGER CHECK (pack_sale_price IS NULL OR pack_sale_price >= 0),
    is_marked INTEGER NOT NULL DEFAULT 0,
    is_active INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    sku TEXT NOT NULL DEFAULT '',
    is_weighed INTEGER NOT NULL DEFAULT 0,
    unit TEXT NOT NULL DEFAULT 'dona'
);

CREATE INDEX IF NOT EXISTS idx_products_barcode ON products(barcode);
CREATE INDEX IF NOT EXISTS idx_products_pack_barcode ON products(pack_barcode);
CREATE INDEX IF NOT EXISTS idx_products_category ON products(category);
CREATE INDEX IF NOT EXISTS idx_products_stock ON products(stock_qty);

CREATE TABLE IF NOT EXISTS shifts (
    id TEXT PRIMARY KEY,
    shift_number INTEGER NOT NULL,
    cashier_name TEXT NOT NULL,
    opened_at TEXT NOT NULL,
    closed_at TEXT,
    opening_cash INTEGER NOT NULL DEFAULT 0,
    expected_cash INTEGER NOT NULL DEFAULT 0,
    actual_cash INTEGER,
    cash_diff INTEGER,
    total_cash_sales INTEGER NOT NULL DEFAULT 0,
    total_card_sales INTEGER NOT NULL DEFAULT 0,
    total_debt_sales INTEGER NOT NULL DEFAULT 0,
    total_refunds INTEGER NOT NULL DEFAULT 0,
    total_sales_count INTEGER NOT NULL DEFAULT 0,
    net_profit INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'closed'))
);

CREATE INDEX IF NOT EXISTS idx_shifts_status ON shifts(status);

-- Staff: every cashier signs in with a personal PIN (unique across staff) and works in their own shift.
CREATE TABLE IF NOT EXISTS staff (
    id TEXT PRIMARY KEY,
    full_name TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('kassir', 'omborchi', 'egasi')),
    pin_hash TEXT NOT NULL,
    active INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- Cash that moves in or out of a shift's drawer without being a sale (inkassatsiya, mayda pul, transfers).
CREATE TABLE IF NOT EXISTS cash_ops (
    id TEXT PRIMARY KEY,
    shift_id TEXT NOT NULL REFERENCES shifts(id),
    kind TEXT NOT NULL CHECK (kind IN ('out', 'in', 'transfer_out', 'transfer_in')),
    amount_uzs INTEGER NOT NULL CHECK (amount_uzs > 0),
    reason TEXT NOT NULL DEFAULT '',
    note TEXT NOT NULL DEFAULT '',
    counterpart_shift_id TEXT,
    created_by TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_cash_ops_shift ON cash_ops(shift_id);

-- Quick products for the sales screen: sections (sut, non, kokatlar ...) with the products inside them.
CREATE TABLE IF NOT EXISTS quick_groups (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    position INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS quick_items (
    group_id TEXT NOT NULL REFERENCES quick_groups(id) ON DELETE CASCADE,
    product_id TEXT NOT NULL,
    position INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (group_id, product_id)
);

-- The price each product's shelf tag was last printed with (to find tags that need replacing).
CREATE TABLE IF NOT EXISTS tag_prints (
    product_id TEXT PRIMARY KEY,
    price_uzs INTEGER NOT NULL,
    pack_price_uzs INTEGER NOT NULL DEFAULT -1,
    printed_at TEXT NOT NULL
);

-- Receipts a cashier has put on hold (several customers at once). They survive a restart or a power cut and
-- block closing the shift until they are paid or cancelled.
CREATE TABLE IF NOT EXISTS held_carts (
    shift_id TEXT NOT NULL,
    slot INTEGER NOT NULL,
    lines TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (shift_id, slot)
);

CREATE TABLE IF NOT EXISTS sales (
    id TEXT PRIMARY KEY,
    receipt_number INTEGER NOT NULL,
    shift_id TEXT NOT NULL REFERENCES shifts(id),
    cashier_name TEXT NOT NULL,
    payment_method TEXT NOT NULL CHECK (payment_method IN ('cash', 'card', 'debt')),
    customer_name TEXT NOT NULL DEFAULT '',
    subtotal_uzs INTEGER NOT NULL,
    discount_uzs INTEGER NOT NULL DEFAULT 0,
    total_uzs INTEGER NOT NULL,
    paid_uzs INTEGER NOT NULL,
    change_uzs INTEGER NOT NULL DEFAULT 0,
    total_cost_uzs INTEGER NOT NULL DEFAULT 0,
    net_profit_uzs INTEGER NOT NULL DEFAULT 0,
    is_refund INTEGER NOT NULL DEFAULT 0,
    refund_of_sale_id TEXT,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_sales_shift_id ON sales(shift_id);
CREATE INDEX IF NOT EXISTS idx_sales_created_at ON sales(created_at);

CREATE TABLE IF NOT EXISTS sale_items (
    id TEXT PRIMARY KEY,
    sale_id TEXT NOT NULL REFERENCES sales(id) ON DELETE CASCADE,
    product_id TEXT NOT NULL REFERENCES products(id),
    product_name TEXT NOT NULL,
    barcode TEXT NOT NULL,
    sold_as_pack INTEGER NOT NULL DEFAULT 0,
    pack_qty INTEGER NOT NULL DEFAULT 1,
    input_qty INTEGER NOT NULL,
    base_qty INTEGER NOT NULL,
    unit_price INTEGER NOT NULL,
    unit_cost INTEGER NOT NULL,
    line_total INTEGER NOT NULL,
    line_profit INTEGER NOT NULL,
    marking_code TEXT,
    is_weighed INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_sale_items_sale_id ON sale_items(sale_id);
CREATE INDEX IF NOT EXISTS idx_sale_items_product_id ON sale_items(product_id);
-- Covering index for the per-product "last sold" lookups (days_since_last_sale): no table read per row.
CREATE INDEX IF NOT EXISTS idx_sale_items_product_sale ON sale_items(product_id, sale_id);

-- Prevents selling the same Asl Belgisi (GS1 DataMatrix) marking code twice offline
CREATE TABLE IF NOT EXISTS sold_markings (
    marking_code TEXT PRIMARY KEY,
    product_id TEXT NOT NULL REFERENCES products(id),
    sale_id TEXT NOT NULL REFERENCES sales(id),
    sold_at TEXT NOT NULL
);

-- DataMatrix codes sold on ANOTHER kassa (learned from synced sale events). No foreign keys: the sale and
-- sometimes the product only exist on the kassa that made them.
CREATE TABLE IF NOT EXISTS remote_markings (
    marking_code TEXT PRIMARY KEY,
    sale_id TEXT NOT NULL DEFAULT '',
    sold_at TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS stock_intakes (
    id TEXT PRIMARY KEY,
    supplier_id TEXT REFERENCES suppliers(id),
    supplier_name TEXT NOT NULL,
    product_id TEXT NOT NULL REFERENCES products(id),
    product_name TEXT NOT NULL,
    packs_qty INTEGER NOT NULL DEFAULT 0,
    units_qty INTEGER NOT NULL DEFAULT 0,
    pack_qty INTEGER NOT NULL DEFAULT 1,
    total_base_qty INTEGER NOT NULL,
    unit_cost INTEGER NOT NULL,
    pack_cost INTEGER NOT NULL,
    total_cost INTEGER NOT NULL,
    paid_uzs INTEGER NOT NULL DEFAULT 0,
    debt_uzs INTEGER NOT NULL DEFAULT 0,
    notes TEXT NOT NULL DEFAULT '',
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_stock_intakes_created_at ON stock_intakes(created_at);

CREATE TABLE IF NOT EXISTS stock_writeoffs (
    id TEXT PRIMARY KEY,
    product_id TEXT NOT NULL REFERENCES products(id),
    product_name TEXT NOT NULL,
    qty_base INTEGER NOT NULL,
    unit_cost INTEGER NOT NULL,
    total_loss INTEGER NOT NULL,
    reason TEXT NOT NULL,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL
);

-- Transactional Outbox for Offline-First Sync with Go Backend
CREATE TABLE IF NOT EXISTS sync_outbox (
    id TEXT PRIMARY KEY,
    event_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    payload TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'synced', 'failed')),
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    created_at TEXT NOT NULL,
    synced_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_sync_outbox_status ON sync_outbox(status, created_at);

-- Offline Crash & Diagnostic Log Queue (shipped automatically to Go Server when online)
CREATE TABLE IF NOT EXISTS crash_logs (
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
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'synced')),
    attempts INTEGER NOT NULL DEFAULT 0,
    synced_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_crash_logs_status ON crash_logs(status, occurred_at);

-- Tracks idempotent mobile -> local POS sync events processed directly into SQLite
CREATE TABLE IF NOT EXISTS processed_mobile_events (
    event_id TEXT PRIMARY KEY,
    processed_at TEXT NOT NULL
);

-- Customer Nasiya (Credit / Debt Ledger)
CREATE TABLE IF NOT EXISTS customers (
    id TEXT PRIMARY KEY,
    full_name TEXT NOT NULL,
    phone TEXT NOT NULL DEFAULT '',
    debt_uzs INTEGER NOT NULL DEFAULT 0,
    notes TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_customers_debt ON customers(debt_uzs DESC, full_name ASC);
CREATE INDEX IF NOT EXISTS idx_customers_phone ON customers(phone);

CREATE TABLE IF NOT EXISTS customer_debt_txs (
    id TEXT PRIMARY KEY,
    customer_id TEXT NOT NULL REFERENCES customers(id) ON DELETE CASCADE,
    sale_id TEXT,
    receipt_number INTEGER,
    tx_type TEXT NOT NULL CHECK (tx_type IN ('debt', 'payment')),
    payment_method TEXT NOT NULL DEFAULT 'cash',
    amount_uzs INTEGER NOT NULL CHECK (amount_uzs > 0),
    balance_after_uzs INTEGER NOT NULL,
    note TEXT NOT NULL DEFAULT '',
    created_by TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_customer_debt_txs_cust ON customer_debt_txs(customer_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_customer_debt_txs_sale ON customer_debt_txs(sale_id);
CREATE INDEX IF NOT EXISTS idx_customer_debt_txs_type_date ON customer_debt_txs(tx_type, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_customers_name_nocase ON customers(full_name COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS idx_suppliers_name_nocase ON suppliers(name COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS idx_products_active_name ON products(is_active, name COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS idx_sales_is_refund_created ON sales(is_refund, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_sales_refund_of ON sales(refund_of_sale_id);
CREATE INDEX IF NOT EXISTS idx_shifts_status_num ON shifts(status, shift_number DESC);
CREATE INDEX IF NOT EXISTS idx_stock_intakes_product ON stock_intakes(product_id, created_at DESC);

CREATE TABLE IF NOT EXISTS fiscal_receipts (
    sale_id TEXT PRIMARY KEY,
    provider TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'done', 'failed')),
    fiscal_sign TEXT NOT NULL DEFAULT '',
    qr_url TEXT NOT NULL DEFAULT '',
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    registered_at TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_fiscal_receipts_status ON fiscal_receipts(status, created_at);

-- Optional tax identifiers per product (only used when the shop's fiscal provider is on).
CREATE TABLE IF NOT EXISTS product_tax (
    product_id TEXT PRIMARY KEY,
    mxik TEXT NOT NULL DEFAULT '',
    package_code TEXT NOT NULL DEFAULT '',
    vat_percent INTEGER NOT NULL DEFAULT 12 CHECK (vat_percent BETWEEN 0 AND 100)
);

-- Sync protocol v2: ids of remote events already applied here (pull loop AND the LAN phone path share it).
CREATE TABLE IF NOT EXISTS applied_remote_events (
    event_id TEXT PRIMARY KEY,
    applied_at TEXT NOT NULL
);

-- Remote/LAN stock events for a product this kassa does not know yet: kept and retried, never dropped.
CREATE TABLE IF NOT EXISTS deferred_remote_events (
    event_id TEXT PRIMARY KEY,
    source TEXT NOT NULL DEFAULT 'pull',
    event_type TEXT NOT NULL,
    device_id TEXT NOT NULL DEFAULT '',
    payload TEXT NOT NULL,
    received_at TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0
);

-- Journal of what the AI assistant proposed and what the owner did with it (confirmed, refused, failed). Local only.
CREATE TABLE IF NOT EXISTS assistant_log (
    id TEXT PRIMARY KEY,
    created_at TEXT NOT NULL,
    actor TEXT NOT NULL DEFAULT '',
    tool TEXT NOT NULL DEFAULT '',
    summary TEXT NOT NULL DEFAULT '',
    outcome TEXT NOT NULL CHECK (outcome IN ('done', 'dismissed', 'failed')),
    detail TEXT NOT NULL DEFAULT ''
);

-- Receipt lines taken off before payment (line removed, quantity lowered, basket cleared, receipt cancelled):
-- local anti-theft audit shown to the owner in Smenalar. LOCAL ONLY: not written to sync_outbox (not synced yet).
CREATE TABLE IF NOT EXISTS cart_removals (
    id TEXT PRIMARY KEY,
    shift_id TEXT NOT NULL DEFAULT '',
    staff_id TEXT NOT NULL DEFAULT '',
    cashier_name TEXT NOT NULL DEFAULT '',
    product_id TEXT NOT NULL DEFAULT '',
    product_name TEXT NOT NULL DEFAULT '',
    qty_base INTEGER NOT NULL CHECK (qty_base > 0),
    unit TEXT NOT NULL DEFAULT 'dona',
    amount INTEGER NOT NULL DEFAULT 0,
    action TEXT NOT NULL DEFAULT 'remove',
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_cart_removals_shift ON cart_removals(shift_id, created_at);
