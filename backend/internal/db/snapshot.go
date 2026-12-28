package db

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

// Snapshot sections served by GET /api/v1/restore/snapshot.
const (
	SectionProducts  = "products"
	SectionCustomers = "customers"
	SectionSuppliers = "suppliers"
	SectionSales     = "sales"
	SectionShifts    = "shifts"
	SectionCashOps   = "cash_ops"
	// SectionCafeConfig: the shop's cafe configuration (menu tiles, modifier groups, dish links, recipes, tables),
	// items shaped exactly like the cafe_config event payload, deletions included (data null).
	SectionCafeConfig = "cafe_config"
	// SectionLoyalty: the shop's loyalty ledger (cafe bonus / cashback), items shaped exactly like the loyalty_entry
	// event payload. Empty for shops that never used loyalty; a kassa INSERT-OR-IGNOREs them (balances = SUM(delta)).
	SectionLoyalty = "loyalty"

	// The sections below exist so a new kassa can bootstrap from the snapshot instead of replaying sync_log from
	// seq 0 (which SYNC_LOG_RETENTION_DAYS would make incomplete). Their items are the event payloads the kassa
	// already applies from pull, plus "record" where one section carries several shapes.

	// SectionStock: the current stock of every product ({record: product, id, stock_qty}) then of every clothing
	// variant ({record: variant, id, product_id, stock_qty}). Pages may be large (MaxStockSnapshotLimit) so a whole
	// shop normally fits one page: stock is only exact together with the page's log_seq (see SnapshotPage).
	SectionStock = "stock"
	// SectionVariants: product_variant_upsert payloads (clothing sizes / colours; stock_qty is ignored by kassas).
	SectionVariants = "variants"
	// SectionDiscountRules: discount_rule_upsert payloads (seasonal discounts).
	SectionDiscountRules = "discount_rules"
	// SectionPriceLists: price_list_upsert payloads (record: price_list), then product_price_upsert (record:
	// product_price), then customer_price_list (record: customer_price_list).
	SectionPriceLists = "price_lists"
	// SectionModules: the business_modules payload (record: business_modules) and the cafe_features payload
	// (record: cafe_features) of the shop, each at most once.
	SectionModules = "modules"
	// SectionStaff: staff_upsert payloads INCLUDING pin_hash, so a kassa served only to kassa devices (the
	// handler refuses phones). This is exactly what the kassa already receives from sync pull.
	SectionStaff = "staff"
)

const (
	DefaultSnapshotLimit = 200
	MaxSnapshotLimit     = 500
	// MaxStockSnapshotLimit: the stock section rows are tiny, so one page holds a whole shop (see SectionStock).
	MaxStockSnapshotLimit = 20000
)

var (
	ErrInvalidCursor  = errors.New("invalid_cursor")
	ErrInvalidSection = errors.New("invalid_section")
)

// SnapshotPage is one page of a shop's exported state. Items are JSON objects shaped like the sync event
// payloads (see api/openapi.yaml "RestoreItem*").
type SnapshotPage struct {
	Section    string            `json:"section"`
	Items      []json.RawMessage `json:"items"`
	NextCursor string            `json:"next_cursor"`
	More       bool              `json:"more"`
	ServerTime string            `json:"server_time"`
	// LogSeq is the shop's highest sync_log seq as seen by the SAME snapshot as Items (one REPEATABLE READ
	// transaction; every sync_log writer holds the per-shop lock, so seqs commit in order). The page therefore
	// reflects exactly the events with seq <= LogSeq: a kassa that bootstraps from it continues pulling with
	// cursor = LogSeq without applying any event twice.
	LogSeq int64 `json:"log_seq"`
}

// Restorer is implemented by the PostgreSQL store only (the single-shop JSON store keeps no structured
// tenant state); the HTTP layer answers 501 for other stores.
type Restorer interface {
	// Snapshot pages through one section of the caller's shop. kassaNo filters sales and shifts (0 = rows whose
	// kassa is unknown); other sections ignore it.
	Snapshot(ctx context.Context, section string, kassaNo int, cursor string, limit int) (*SnapshotPage, error)
}

// Pool exposes the cross-shop platform pool (app.rls_bypass = 'on' on every session) to the backup / restore
// tooling, the vendor alert engine, metrics and janitors. Code that serves one shop goes through the Store
// methods instead (their calls set app.shop_id).
func (s *Store) Pool() *pgxpool.Pool {
	if s.platform != nil {
		return s.platform
	}
	return s.pool.Pool
}

// AppPool exposes the request pool itself (pool statistics for /metrics). Never query through it directly.
func (s *Store) AppPool() *pgxpool.Pool { return s.pool.Pool }

type snapCursor struct {
	O  int    `json:"o"`
	ID string `json:"id"`
}

func encodeCursor(c snapCursor) string {
	b, _ := json.Marshal(c)
	return base64.RawURLEncoding.EncodeToString(b)
}

func decodeCursor(s string) (snapCursor, error) {
	if s == "" {
		return snapCursor{O: -1}, nil
	}
	raw, err := base64.RawURLEncoding.DecodeString(s)
	if err != nil {
		return snapCursor{}, ErrInvalidCursor
	}
	var c snapCursor
	if err := json.Unmarshal(raw, &c); err != nil || c.O < 0 || c.O > 2 {
		return snapCursor{}, ErrInvalidCursor
	}
	return c, nil
}

// Each query yields (ord, id, json) rows after the keyset (ord, id), ordered by (ord, id). $1 shop, $2 kassa,
// $3 ord, $4 id, $5 limit.
var snapshotSQL = map[string]string{
	SectionProducts: `
		SELECT 0 AS ord, id, jsonb_build_object(
			'id', id, 'name', name, 'barcode', barcode, 'pack_barcode', pack_barcode, 'category', category,
			'pack_qty', pack_qty, 'stock_qty', stock_qty, 'min_stock_qty', min_stock_qty, 'min_qty', min_qty, 'max_qty', max_qty, 'cost_price', cost_price,
			'sale_price', sale_price, 'pack_sale_price', pack_sale_price, 'is_marked', is_marked, 'is_active', is_active,
			'sku', sku, 'is_weighed', is_weighed, 'unit', unit, 'track_stock', track_stock,
			'created_at', created_at, 'updated_at', updated_at)::text
		FROM products WHERE shop_id = $1 AND $2::int >= 0 AND (0, id) > ($3::int, $4::text)
		ORDER BY id LIMIT $5`,

	SectionSales: `
		SELECT 0 AS ord, s.id, (jsonb_build_object(
			'id', s.id, 'receipt_number', s.receipt_number, 'shift_id', s.shift_id, 'cashier_name', s.cashier_name,
			'payment_method', s.payment_method, 'customer_name', s.customer_name, 'subtotal_uzs', s.subtotal_uzs,
			'discount_uzs', s.discount_uzs, 'total_uzs', s.total_uzs, 'paid_uzs', s.paid_uzs, 'change_uzs', s.change_uzs,
			'total_cost_uzs', s.total_cost_uzs, 'net_profit_uzs', s.net_profit_uzs, 'is_refund', s.is_refund,
			'created_at', s.created_at, 'kassa_no', s.kassa_no,
			'cash_uzs', s.cash_uzs, 'card_uzs', s.card_uzs, 'debt_uzs', s.debt_uzs,
			'items', COALESCE((SELECT jsonb_agg((jsonb_build_object(
				'id', i.id, 'sale_id', i.sale_id, 'product_id', i.product_id, 'product_name', i.product_name,
				'barcode', i.barcode, 'sold_as_pack', i.sold_as_pack, 'pack_qty', i.pack_qty, 'input_qty', i.input_qty,
				'base_qty', i.base_qty, 'unit_price', i.unit_price, 'unit_cost', i.unit_cost, 'line_total', i.line_total,
				'line_profit', i.line_profit, 'marking_code', i.marking_code)
				-- clothing lines only (omitempty, as in the payload): other lines keep the old shape
				|| CASE WHEN i.variant_id <> '' OR i.variant_label <> '' OR i.discount_uzs <> 0 OR i.discount_name <> ''
					THEN jsonb_build_object('variant_id', i.variant_id, 'variant_label', i.variant_label,
						'discount_uzs', i.discount_uzs, 'discount_name', i.discount_name)
					ELSE '{}'::jsonb END) ORDER BY i.id)
				FROM sale_items i WHERE i.shop_id = s.shop_id AND i.sale_id = s.id), '[]'::jsonb))
			-- cafe sales only: plain shop sales keep exactly the old shape (no "cafe" key)
			|| COALESCE((SELECT jsonb_build_object('cafe', jsonb_build_object(
				'id', o.id, 'sale_id', o.sale_id, 'order_no', o.order_no, 'order_day', o.order_day,
				'order_type', o.order_type, 'table_label', o.table_label, 'note', o.note,
				'service_charge_uzs', o.service_charge_uzs, 'kitchen_status', o.kitchen_status, 'created_at', o.created_at,
				'lines', COALESCE((SELECT jsonb_agg(jsonb_build_object(
					'product_id', l.product_id, 'name', l.name, 'qty', l.qty, 'note', l.note, 'to_kitchen', l.to_kitchen)
					ORDER BY l.line_no)
					FROM cafe_order_lines l WHERE l.shop_id = o.shop_id AND l.order_id = o.id), '[]'::jsonb))
				-- delivery orders only (omitempty, as in the payload)
				|| CASE WHEN o.delivery IS NOT NULL THEN jsonb_build_object('delivery', o.delivery) ELSE '{}'::jsonb END)
				FROM cafe_orders o WHERE o.shop_id = s.shop_id AND o.sale_id = s.id), '{}'::jsonb)
			-- linked refunds only (omitempty, as in the sale payload): every other sale keeps the old shape
			|| CASE WHEN s.refund_of_sale_id <> '' THEN jsonb_build_object('refund_of_sale_id', s.refund_of_sale_id)
				ELSE '{}'::jsonb END
			-- exchange sales only (omitempty)
			|| CASE WHEN s.exchange_id <> '' THEN jsonb_build_object('exchange_id', s.exchange_id)
				ELSE '{}'::jsonb END)::text
		FROM sales s WHERE s.shop_id = $1 AND s.kassa_no = $2::int AND (0, s.id) > ($3::int, $4::text)
		ORDER BY s.id LIMIT $5`,

	SectionShifts: `
		SELECT 0 AS ord, id, jsonb_build_object(
			'id', id, 'shift_number', shift_number, 'cashier_name', cashier_name, 'opened_at', opened_at,
			'closed_at', closed_at, 'opening_cash', opening_cash, 'expected_cash', expected_cash, 'actual_cash', actual_cash,
			'cash_diff', cash_diff, 'total_cash_sales', total_cash_sales, 'total_card_sales', total_card_sales,
			'total_debt_sales', total_debt_sales, 'total_refunds', total_refunds, 'total_sales_count', total_sales_count,
			'net_profit', net_profit, 'status', status, 'kassa_no', kassa_no, 'cash_diff_reason', cash_diff_reason,
			'staff_id', staff_id, 'closed_by', closed_by, 'close_kind', close_kind, 'counted', counted,
			'handover_status', handover_status, 'handover_cash', handover_cash, 'handover_at', handover_at,
			'handover_by', handover_by)::text
		FROM shifts WHERE shop_id = $1 AND kassa_no = $2::int AND (0, id) > ($3::int, $4::text)
		ORDER BY id LIMIT $5`,

	// Cash operations of the kassa's shifts (the kassa of the shift decides). Staff (PIN hashes) is its own
	// kassa-only section (SectionStaff).
	SectionCashOps: `
		SELECT 0 AS ord, o.id, jsonb_build_object(
			'id', o.id, 'shift_id', o.shift_id, 'kind', o.kind, 'amount_uzs', o.amount_uzs, 'reason', o.reason,
			'note', o.note, 'counterpart_shift_id', o.counterpart_shift_id, 'created_by', o.created_by,
			'created_at', o.created_at)::text
		FROM cash_ops o JOIN shifts h ON h.shop_id = o.shop_id AND h.id = o.shift_id
		WHERE o.shop_id = $1 AND h.kassa_no = $2::int AND (0, o.id) > ($3::int, $4::text)
		ORDER BY o.id LIMIT $5`,

	// Customers: every customer row first (ord 0), then their ledger lines (ord 1), so a client can apply the
	// stream in order. Items carry "record" to tell the two shapes apart.
	SectionCustomers: `
		SELECT ord, id, j FROM (
			SELECT 0 AS ord, id, jsonb_build_object(
				'record', 'customer', 'id', id, 'full_name', name, 'phone', phone, 'debt_uzs', balance_uzs,
				'notes', '', 'created_at', created_at, 'updated_at', updated_at)::text AS j
			FROM customers WHERE shop_id = $1 AND $2::int >= 0
			UNION ALL
			SELECT 1, id, jsonb_build_object(
				'record', 'customer_debt_tx', 'id', id, 'customer_id', customer_id, 'customer_name', customer_name,
				'customer_phone', customer_phone, 'sale_id', NULLIF(sale_id, ''), 'receipt_number', NULLIF(receipt_number, 0),
				'tx_type', tx_type, 'payment_method', payment_method, 'amount_uzs', amount_uzs, 'delta_uzs', delta_uzs,
				'balance_after_uzs', balance_after_uzs, 'note', note, 'created_by', created_by, 'created_at', created_at,
				'kassa_no', kassa_no)::text
			FROM customer_debt_txs WHERE shop_id = $1
		) u WHERE (ord, id) > ($3::int, $4::text) ORDER BY ord, id LIMIT $5`,

	// Cafe configuration in dependency order (tables, menu tiles, groups, dish links, recipes; then kind, key), so a
	// client applying the stream in order never meets a link before its group. Items = cafe_config event payloads.
	SectionCafeConfig: `
		SELECT 0 AS ord, sk, j FROM (
			SELECT ((CASE kind WHEN 'table' THEN '0' WHEN 'menu_item' THEN '1' WHEN 'modifier_group' THEN '2'
				WHEN 'dish_modifiers' THEN '3' ELSE '4' END) || ':' || kind || ':' || key) COLLATE "C" AS sk,
				jsonb_build_object('kind', kind, 'key', key, 'data', data,
					'updated_at', to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"'))::text AS j
			FROM cafe_config WHERE shop_id = $1 AND $2::int >= 0
		) u WHERE (0, sk) > ($3::int, $4::text COLLATE "C") ORDER BY sk LIMIT $5`,

	// Loyalty ledger lines (append-only, every kassa of the shop), ordered by id. Items = loyalty_entry payloads.
	SectionLoyalty: `
		SELECT 0 AS ord, id, jsonb_build_object(
			'id', id, 'phone', phone, 'delta', delta, 'sale_id', sale_id, 'kind', kind, 'created_at', created_at)::text
		FROM loyalty_entries WHERE shop_id = $1 AND $2::int >= 0 AND (0, id) > ($3::int, $4::text)
		ORDER BY id LIMIT $5`,

	SectionStock: `
		SELECT ord, id, j FROM (
			SELECT 0 AS ord, id, jsonb_build_object('record', 'product', 'id', id, 'stock_qty', stock_qty)::text AS j
			FROM products WHERE shop_id = $1 AND $2::int >= 0
			UNION ALL
			SELECT 1, id, jsonb_build_object('record', 'variant', 'id', id, 'product_id', product_id,
				'stock_qty', stock_qty)::text
			FROM product_variants WHERE shop_id = $1
		) u WHERE (ord, id) > ($3::int, $4::text) ORDER BY ord, id LIMIT $5`,

	SectionVariants: `
		SELECT 0 AS ord, id, jsonb_build_object(
			'id', id, 'product_id', product_id, 'size', size, 'color', color, 'sku', sku, 'barcode', barcode,
			'sale_price', sale_price, 'stock_qty', stock_qty, 'is_active', is_active, 'created_at', created_at,
			'updated_at', updated_at)::text
		FROM product_variants WHERE shop_id = $1 AND $2::int >= 0 AND (0, id) > ($3::int, $4::text)
		ORDER BY id LIMIT $5`,

	SectionDiscountRules: `
		SELECT 0 AS ord, id, jsonb_build_object(
			'id', id, 'name', name, 'percent', percent, 'starts_on', starts_on, 'ends_on', ends_on, 'scope', scope,
			'categories', categories, 'product_ids', product_ids, 'is_active', is_active, 'created_at', created_at,
			'updated_at', updated_at)::text
		FROM discount_rules WHERE shop_id = $1 AND $2::int >= 0 AND (0, id) > ($3::int, $4::text)
		ORDER BY id LIMIT $5`,

	SectionPriceLists: `
		SELECT ord, id, j FROM (
			SELECT 0 AS ord, id, jsonb_build_object('record', 'price_list', 'id', id, 'name', name,
				'sort_order', sort_order, 'deleted', deleted, 'updated_at', updated_at)::text AS j
			FROM price_lists WHERE shop_id = $1 AND $2::int >= 0
			UNION ALL
			SELECT 1, product_id || ':' || price_list_id, jsonb_build_object('record', 'product_price',
				'product_id', product_id, 'price_list_id', price_list_id, 'price', price, 'tiers', tiers,
				'updated_at', updated_at)::text
			FROM product_prices WHERE shop_id = $1
			UNION ALL
			SELECT 2, customer_id, jsonb_build_object('record', 'customer_price_list', 'customer_id', customer_id,
				'customer_name', customer_name, 'phone', phone, 'price_list_id', price_list_id,
				'updated_at', updated_at)::text
			FROM customer_price_lists WHERE shop_id = $1
		) u WHERE (ord, id) > ($3::int, $4::text) ORDER BY ord, id LIMIT $5`,

	SectionModules: `
		SELECT ord, id, j FROM (
			SELECT 0 AS ord, 'business_modules' AS id, jsonb_build_object('record', 'business_modules',
				'business_type', business_type, 'modules', modules, 'updated_at', updated_at)::text AS j
			FROM shop_modules WHERE shop_id = $1 AND $2::int >= 0
			UNION ALL
			SELECT 1, 'cafe_features', (features || jsonb_build_object('record', 'cafe_features'))::text
			FROM shop_features WHERE shop_id = $1 AND jsonb_typeof(features) = 'object'
		) u WHERE (ord, id) > ($3::int, $4::text) ORDER BY ord, id LIMIT $5`,

	SectionStaff: `
		SELECT 0 AS ord, id, jsonb_build_object(
			'id', id, 'full_name', full_name, 'role', role, 'pin_hash', pin_hash, 'active', active,
			'updated_at', updated_at, 'phone', phone, 'max_discount_pct', max_discount_pct)::text
		FROM staff WHERE shop_id = $1 AND $2::int >= 0 AND (0, id) > ($3::int, $4::text)
		ORDER BY id LIMIT $5`,

	SectionSuppliers: `
		SELECT ord, id, j FROM (
			SELECT 0 AS ord, id, jsonb_build_object(
				'record', 'supplier', 'id', id, 'name', name, 'phone', phone, 'debt_uzs', balance_uzs,
				'created_at', created_at, 'updated_at', updated_at)::text AS j
			FROM suppliers WHERE shop_id = $1 AND $2::int >= 0
			UNION ALL
			SELECT 1, id, jsonb_build_object(
				'record', 'supplier_tx', 'id', id, 'supplier_id', supplier_id, 'supplier_name', supplier_name,
				'supplier_phone', supplier_phone, 'tx_type', tx_type, 'amount_uzs', amount_uzs, 'delta_uzs', delta_uzs,
				'balance_after_uzs', balance_after_uzs, 'note', note, 'created_by', created_by, 'created_at', created_at,
				'kassa_no', kassa_no)::text
			FROM supplier_txs WHERE shop_id = $1
		) u WHERE (ord, id) > ($3::int, $4::text) ORDER BY ord, id LIMIT $5`,
}

// Snapshot implements Restorer.
func (s *Store) Snapshot(ctx context.Context, section string, kassaNo int, cursor string, limit int) (*SnapshotPage, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	q, ok := snapshotSQL[section]
	if !ok {
		return nil, ErrInvalidSection
	}
	cur, err := decodeCursor(cursor)
	if err != nil {
		return nil, err
	}
	if limit < 1 {
		limit = DefaultSnapshotLimit
	}
	maxLimit := MaxSnapshotLimit
	if section == SectionStock {
		maxLimit = MaxStockSnapshotLimit
	}
	if limit > maxLimit {
		limit = maxLimit
	}
	// One REPEATABLE READ snapshot for the rows AND log_seq (see SnapshotPage.LogSeq).
	tx, err := s.pool.BeginTx(ctx, pgx.TxOptions{IsoLevel: pgx.RepeatableRead, AccessMode: pgx.ReadOnly})
	if err != nil {
		return nil, fmt.Errorf("snapshot %s: %w", section, err)
	}
	defer func() { _ = tx.Rollback(context.WithoutCancel(ctx)) }()
	page, err := snapshotPage(ctx, tx, q, section, kassaNo, cur, limit)
	if err != nil {
		return nil, err
	}
	if err := tx.QueryRow(ctx, `SELECT COALESCE(MAX(seq), 0) FROM sync_log WHERE shop_id = $1`, ShopFrom(ctx)).Scan(&page.LogSeq); err != nil {
		return nil, fmt.Errorf("snapshot %s log_seq: %w", section, err)
	}
	return page, nil
}

func snapshotPage(ctx context.Context, tx pgx.Tx, q, section string, kassaNo int, cur snapCursor, limit int) (*SnapshotPage, error) {
	rows, err := tx.Query(ctx, q, ShopFrom(ctx), kassaNo, cur.O, cur.ID, limit+1)
	if err != nil {
		return nil, fmt.Errorf("snapshot %s: %w", section, err)
	}
	defer rows.Close()
	page := &SnapshotPage{Section: section, Items: make([]json.RawMessage, 0, min(limit, MaxSnapshotLimit)), ServerTime: utcNowISO()}
	var lastOrd int
	var lastID string
	for rows.Next() {
		var ord int
		var id, j string
		if err := rows.Scan(&ord, &id, &j); err != nil {
			return nil, err
		}
		if len(page.Items) == limit {
			page.More = true
			break
		}
		page.Items = append(page.Items, json.RawMessage(j))
		lastOrd, lastID = ord, id
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	if page.More {
		page.NextCursor = encodeCursor(snapCursor{O: lastOrd, ID: lastID})
	}
	return page, nil
}
