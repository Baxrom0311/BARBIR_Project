package db

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5"
)

// Owner web back-office (handlers/web_backoffice.go, /api/v1/web/shops/{shop_id}/...): read views over the
// projected tables. Every method is scoped to the shop carried by ctx and fails closed without one. Writes never
// go through this file: the web emits the same sync events as the kassas (ProcessSyncBatch).

// ErrWebNotFound is returned when a single record (sale, product, party, staff) does not exist in the shop.
var ErrWebNotFound = errors.New("not_found")

// BackofficeStore serves the owner web panel. Only PostgreSQL implements it (the handlers answer 501 otherwise).
type BackofficeStore interface {
	WebDashboard(ctx context.Context, from, to time.Time) (WebDashboard, error)
	WebListSales(ctx context.Context, f WebSalesFilter) ([]WebSale, bool, error)
	WebGetSale(ctx context.Context, id string) (*WebSale, error)
	WebListProducts(ctx context.Context, q, filter string, limit, offset int) ([]models.Product, bool, error)
	WebGetProduct(ctx context.Context, id string) (*models.Product, error)
	WebBarcodeOwner(ctx context.Context, code, exceptID string) (string, error)
	WebProductHasHistory(ctx context.Context, id string) (bool, error)
	WebListIntakes(ctx context.Context, from, to *time.Time, limit int) ([]WebIntake, error)
	WebListWriteoffs(ctx context.Context, from, to *time.Time, limit int) ([]WebWriteoff, error)
	WebListParties(ctx context.Context, supplier bool) ([]WebParty, error)
	WebGetParty(ctx context.Context, supplier bool, id string) (*WebParty, []WebLedgerLine, error)
	WebShiftCartRemovals(ctx context.Context, shiftID string) ([]WebCartRemoval, error)
	WebListStaff(ctx context.Context) ([]WebStaff, error)
	WebStaffRecord(ctx context.Context, id string) (*models.StaffRecord, error)
	WebActivePinHashes(ctx context.Context) (map[string]string, error)
}

var _ BackofficeStore = (*Store)(nil)

// WebDashboard is the owner's period summary. Revenue is the gross sales total, Refunds the positive refunded
// total; Profit / Cash / Card / Nasiya are net of refunds (same rules as TodayReport).
type WebDashboard struct {
	From            string          `json:"from"`
	To              string          `json:"to"`
	Timezone        string          `json:"timezone"`
	Revenue         int64           `json:"revenue"`
	Refunds         int64           `json:"refunds"`
	NetRevenue      int64           `json:"net_revenue"`
	Receipts        int64           `json:"receipts"`
	RefundCount     int64           `json:"refund_count"`
	AvgCheck        int64           `json:"avg_check"`
	GrossProfit     int64           `json:"gross_profit"`
	Discounts       int64           `json:"discounts"`
	Cash            int64           `json:"cash"`
	Card            int64           `json:"card"`
	Nasiya          int64           `json:"nasiya"`
	Days            []WebDay        `json:"days"`
	TopProducts     []WebTopProduct `json:"top_products"`
	LowStockCount   int64           `json:"low_stock_count"`
	CustomerDebtUZS int64           `json:"customer_debt_uzs"`
	SupplierDebtUZS int64           `json:"supplier_debt_uzs"`
}

// WebDay is one Tashkent calendar day of the dashboard chart (net of refunds).
type WebDay struct {
	Date     string `json:"date"`
	Revenue  int64  `json:"revenue"`
	Receipts int64  `json:"receipts"`
	Profit   int64  `json:"profit"`
}

// WebTopProduct is one row of the best sellers (net of refunds, Qty in base units: dona or grams).
type WebTopProduct struct {
	ProductID string `json:"product_id"`
	Name      string `json:"name"`
	Qty       int64  `json:"qty"`
	Revenue   int64  `json:"revenue"`
	Profit    int64  `json:"profit"`
	IsWeighed bool   `json:"is_weighed"`
}

// WebSalesFilter selects receipts. Zero values mean "any".
type WebSalesFilter struct {
	From, To *time.Time
	KassaNo  int
	Cashier  string
	Payment  string
	Refund   string // "" any, "only", "none"
	Receipt  int64
	Limit    int
	Offset   int
}

// WebSale is one receipt; Items and Refunds are filled by WebGetSale only.
type WebSale struct {
	ID             string                  `json:"id"`
	ReceiptNumber  int64                   `json:"receipt_number"`
	KassaNo        int                     `json:"kassa_no"`
	ShiftID        string                  `json:"shift_id"`
	CashierName    string                  `json:"cashier_name"`
	PaymentMethod  string                  `json:"payment_method"`
	CustomerName   string                  `json:"customer_name"`
	SubtotalUZS    int64                   `json:"subtotal_uzs"`
	DiscountUZS    int64                   `json:"discount_uzs"`
	TotalUZS       int64                   `json:"total_uzs"`
	PaidUZS        int64                   `json:"paid_uzs"`
	ChangeUZS      int64                   `json:"change_uzs"`
	CashUZS        int64                   `json:"cash_uzs"`
	CardUZS        int64                   `json:"card_uzs"`
	DebtUZS        int64                   `json:"debt_uzs"`
	TotalCostUZS   int64                   `json:"total_cost_uzs"`
	NetProfitUZS   int64                   `json:"net_profit_uzs"`
	IsRefund       bool                    `json:"is_refund"`
	RefundOfSaleID string                  `json:"refund_of_sale_id"`
	CreatedAt      string                  `json:"created_at"`
	ItemsCount     int64                   `json:"items_count"`
	Items          []models.SaleItemRecord `json:"items,omitempty"`
	Refunds        []WebSale               `json:"refunds,omitempty"`
}

// WebIntake is a stock intake row with the product's unit (is_weighed: quantities are grams).
type WebIntake struct {
	models.StockIntakeRecord
	IsWeighed bool `json:"is_weighed"`
}

// WebWriteoff is a write-off row with the product's unit.
type WebWriteoff struct {
	models.WriteoffRecord
	IsWeighed bool `json:"is_weighed"`
}

// WebParty is a supplier or a nasiya customer with its running balance (positive = owed).
type WebParty struct {
	ID         string `json:"id"`
	Name       string `json:"name"`
	Phone      string `json:"phone"`
	BalanceUZS int64  `json:"balance_uzs"`
	CreatedAt  string `json:"created_at"`
	UpdatedAt  string `json:"updated_at"`
	LastTxAt   string `json:"last_tx_at"`
	// Notes, DeadlineAt (suppliers only, YYYY-MM-DD or "") and ProfileUpdatedAt (the stamp of the last
	// customer_upsert / supplier_upsert, the optimistic lock of the web edit form; migration 041).
	Notes            string `json:"notes"`
	DeadlineAt       string `json:"deadline_at"`
	ProfileUpdatedAt string `json:"profile_updated_at"`
}

// partyProfileCols are the profile columns of a party table (customers have no deadline).
func partyProfileCols(supplier bool) string {
	if supplier {
		return "p.notes, p.deadline_at, p.profile_updated_at"
	}
	return "p.notes, '', p.profile_updated_at"
}

// WebLedgerLine is one line of a party ledger. DeltaUZS is the signed balance change.
type WebLedgerLine struct {
	ID            string `json:"id"`
	TxType        string `json:"tx_type"`
	AmountUZS     int64  `json:"amount_uzs"`
	DeltaUZS      int64  `json:"delta_uzs"`
	PaymentMethod string `json:"payment_method"`
	Note          string `json:"note"`
	CreatedBy     string `json:"created_by"`
	CreatedAt     string `json:"created_at"`
	KassaNo       int    `json:"kassa_no"`
}

// WebCartRemoval is one product a cashier took off an unpaid receipt during a shift.
type WebCartRemoval struct {
	ID          string `json:"id"`
	StaffID     string `json:"staff_id"`
	CashierName string `json:"cashier_name"`
	ProductID   string `json:"product_id"`
	ProductName string `json:"product_name"`
	QtyBase     int64  `json:"qty_base"`
	Unit        string `json:"unit"`
	Amount      int64  `json:"amount"`
	Action      string `json:"action"`
	CreatedAt   string `json:"created_at"`
}

// WebStaff is a staff member as the web shows it: never the PIN hash, only whether a PIN is set.
type WebStaff struct {
	ID             string `json:"id"`
	FullName       string `json:"full_name"`
	Role           string `json:"role"`
	Active         bool   `json:"active"`
	Phone          string `json:"phone"`
	MaxDiscountPct int    `json:"max_discount_pct"`
	UpdatedAt      string `json:"updated_at"`
	HasPin         bool   `json:"has_pin"`
}

const netSaleAggregates = `
	COUNT(*) FILTER (WHERE NOT is_refund),
	COALESCE(SUM(total_uzs) FILTER (WHERE NOT is_refund), 0),
	COUNT(*) FILTER (WHERE is_refund),
	COALESCE(SUM(ABS(total_uzs)) FILTER (WHERE is_refund), 0),
	COALESCE(SUM(CASE WHEN is_refund THEN -ABS(net_profit_uzs) ELSE net_profit_uzs END), 0),
	COALESCE(SUM(CASE WHEN is_refund THEN -ABS(cash_uzs) ELSE cash_uzs END), 0),
	COALESCE(SUM(CASE WHEN is_refund THEN -ABS(card_uzs) ELSE card_uzs END), 0),
	COALESCE(SUM(CASE WHEN is_refund THEN -ABS(debt_uzs) ELSE debt_uzs END), 0),
	COALESCE(SUM(discount_uzs) FILTER (WHERE NOT is_refund), 0)`

// WebDashboard summarizes [from, to). The day series covers every Tashkent day of the range (zero days included).
func (s *Store) WebDashboard(ctx context.Context, from, to time.Time) (WebDashboard, error) {
	if err := requireShop(ctx); err != nil {
		return WebDashboard{}, err
	}
	shop := ShopFrom(ctx)
	out := WebDashboard{
		From: from.In(tashkentZone).Format("2006-01-02"), To: to.Add(-time.Nanosecond).In(tashkentZone).Format("2006-01-02"),
		Timezone: "Asia/Tashkent", Days: []WebDay{}, TopProducts: []WebTopProduct{},
	}
	if err := s.pool.QueryRow(ctx, `SELECT `+netSaleAggregates+`
		FROM sales WHERE shop_id = $1 AND created_ts >= $2 AND created_ts < $3`, shop, from, to).Scan(
		&out.Receipts, &out.Revenue, &out.RefundCount, &out.Refunds, &out.GrossProfit,
		&out.Cash, &out.Card, &out.Nasiya, &out.Discounts); err != nil {
		return out, err
	}
	out.NetRevenue = out.Revenue - out.Refunds
	if out.Receipts > 0 {
		out.AvgCheck = (out.Revenue + out.Receipts/2) / out.Receipts
	}

	rows, err := s.pool.Query(ctx, `
		SELECT to_char((created_ts AT TIME ZONE 'Asia/Tashkent')::date, 'YYYY-MM-DD'),
		       COUNT(*) FILTER (WHERE NOT is_refund),
		       COALESCE(SUM(CASE WHEN is_refund THEN -ABS(total_uzs) ELSE total_uzs END), 0),
		       COALESCE(SUM(CASE WHEN is_refund THEN -ABS(net_profit_uzs) ELSE net_profit_uzs END), 0)
		FROM sales WHERE shop_id = $1 AND created_ts >= $2 AND created_ts < $3
		GROUP BY 1 ORDER BY 1`, shop, from, to)
	if err != nil {
		return out, err
	}
	byDay := map[string]WebDay{}
	for rows.Next() {
		var d WebDay
		if err := rows.Scan(&d.Date, &d.Receipts, &d.Revenue, &d.Profit); err != nil {
			rows.Close()
			return out, err
		}
		byDay[d.Date] = d
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return out, err
	}
	for d := from.In(tashkentZone); d.Before(to) && len(out.Days) < 400; d = d.AddDate(0, 0, 1) {
		key := d.Format("2006-01-02")
		day, ok := byDay[key]
		if !ok {
			day = WebDay{Date: key}
		}
		out.Days = append(out.Days, day)
	}

	rows, err = s.pool.Query(ctx, `
		SELECT i.product_id, MAX(i.product_name),
		       COALESCE(SUM(CASE WHEN s.is_refund THEN -ABS(i.base_qty) ELSE i.base_qty END), 0),
		       COALESCE(SUM(CASE WHEN s.is_refund THEN -ABS(i.line_total) ELSE i.line_total END), 0),
		       COALESCE(SUM(CASE WHEN s.is_refund THEN -ABS(i.line_profit) ELSE i.line_profit END), 0),
		       COALESCE(BOOL_OR(p.is_weighed), FALSE)
		FROM sale_items i
		JOIN sales s ON s.shop_id = i.shop_id AND s.id = i.sale_id
		LEFT JOIN products p ON p.shop_id = i.shop_id AND p.id = i.product_id
		WHERE i.shop_id = $1 AND s.created_ts >= $2 AND s.created_ts < $3
		GROUP BY i.product_id
		ORDER BY 4 DESC, 2
		LIMIT 10`, shop, from, to)
	if err != nil {
		return out, err
	}
	for rows.Next() {
		var t WebTopProduct
		if err := rows.Scan(&t.ProductID, &t.Name, &t.Qty, &t.Revenue, &t.Profit, &t.IsWeighed); err != nil {
			rows.Close()
			return out, err
		}
		out.TopProducts = append(out.TopProducts, t)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return out, err
	}

	err = s.pool.QueryRow(ctx, `
		SELECT
			(SELECT COUNT(*) FROM products WHERE shop_id = $1 AND is_active AND track_stock AND stock_qty <= min_stock_qty),
			(SELECT COALESCE(SUM(balance_uzs), 0)::bigint FROM customers WHERE shop_id = $1 AND balance_uzs > 0),
			(SELECT COALESCE(SUM(balance_uzs), 0)::bigint FROM suppliers WHERE shop_id = $1 AND balance_uzs > 0)`,
		shop).Scan(&out.LowStockCount, &out.CustomerDebtUZS, &out.SupplierDebtUZS)
	return out, err
}

const webSaleCols = `id, receipt_number, kassa_no, shift_id, cashier_name, payment_method, customer_name, subtotal_uzs,
	discount_uzs, total_uzs, paid_uzs, change_uzs, cash_uzs, card_uzs, debt_uzs, total_cost_uzs, net_profit_uzs,
	is_refund, refund_of_sale_id, created_at,
	(SELECT COUNT(*) FROM sale_items i WHERE i.shop_id = sales.shop_id AND i.sale_id = sales.id)`

func scanWebSale(row pgx.Row) (WebSale, error) {
	var v WebSale
	err := row.Scan(&v.ID, &v.ReceiptNumber, &v.KassaNo, &v.ShiftID, &v.CashierName, &v.PaymentMethod, &v.CustomerName,
		&v.SubtotalUZS, &v.DiscountUZS, &v.TotalUZS, &v.PaidUZS, &v.ChangeUZS, &v.CashUZS, &v.CardUZS, &v.DebtUZS,
		&v.TotalCostUZS, &v.NetProfitUZS, &v.IsRefund, &v.RefundOfSaleID, &v.CreatedAt, &v.ItemsCount)
	return v, err
}

func querySales(ctx context.Context, s *Store, sql string, args ...any) ([]WebSale, error) {
	rows, err := s.pool.Query(ctx, sql, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []WebSale{}
	for rows.Next() {
		v, err := scanWebSale(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, v)
	}
	return out, rows.Err()
}

// WebListSales lists receipts newest first; more reports whether another page follows.
func (s *Store) WebListSales(ctx context.Context, f WebSalesFilter) ([]WebSale, bool, error) {
	if err := requireShop(ctx); err != nil {
		return nil, false, err
	}
	if f.Limit <= 0 {
		f.Limit = 50
	}
	if f.Limit > 50000 {
		f.Limit = 50000
	}
	where := []string{"shop_id = $1"}
	args := []any{ShopFrom(ctx)}
	add := func(cond string, v any) {
		args = append(args, v)
		where = append(where, fmt.Sprintf(cond, len(args)))
	}
	if f.From != nil {
		add("created_ts >= $%d", *f.From)
	}
	if f.To != nil {
		add("created_ts < $%d", *f.To)
	}
	if f.KassaNo > 0 {
		add("kassa_no = $%d", f.KassaNo)
	}
	if f.Cashier != "" {
		add("cashier_name = $%d", f.Cashier)
	}
	if f.Payment != "" {
		add("payment_method = $%d", f.Payment)
	}
	switch f.Refund {
	case "only":
		where = append(where, "is_refund")
	case "none":
		where = append(where, "NOT is_refund")
	}
	if f.Receipt > 0 {
		add("receipt_number = $%d", f.Receipt)
	}
	args = append(args, f.Limit+1, f.Offset)
	sql := fmt.Sprintf(`SELECT %s FROM sales WHERE %s ORDER BY created_ts DESC NULLS LAST, id DESC LIMIT $%d OFFSET $%d`,
		webSaleCols, strings.Join(where, " AND "), len(args)-1, len(args))
	list, err := querySales(ctx, s, sql, args...)
	if err != nil {
		return nil, false, err
	}
	more := len(list) > f.Limit
	if more {
		list = list[:f.Limit]
	}
	return list, more, nil
}

// WebGetSale returns one receipt with its lines and the refunds that reverse it.
func (s *Store) WebGetSale(ctx context.Context, id string) (*WebSale, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	shop := ShopFrom(ctx)
	v, err := scanWebSale(s.pool.QueryRow(ctx, `SELECT `+webSaleCols+` FROM sales WHERE shop_id = $1 AND id = $2`, shop, id))
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, ErrWebNotFound
	}
	if err != nil {
		return nil, err
	}
	rows, err := s.pool.Query(ctx, `
		SELECT id, sale_id, product_id, product_name, barcode, sold_as_pack, pack_qty, input_qty, base_qty,
		       unit_price, unit_cost, line_total, line_profit, marking_code
		FROM sale_items WHERE shop_id = $1 AND sale_id = $2 ORDER BY id`, shop, id)
	if err != nil {
		return nil, err
	}
	v.Items = []models.SaleItemRecord{}
	for rows.Next() {
		var it models.SaleItemRecord
		if err := rows.Scan(&it.ID, &it.SaleID, &it.ProductID, &it.ProductName, &it.Barcode, &it.SoldAsPack, &it.PackQty,
			&it.InputQty, &it.BaseQty, &it.UnitPrice, &it.UnitCost, &it.LineTotal, &it.LineProfit, &it.MarkingCode); err != nil {
			rows.Close()
			return nil, err
		}
		v.Items = append(v.Items, it)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return nil, err
	}
	refunds, err := querySales(ctx, s, `SELECT `+webSaleCols+` FROM sales
		WHERE shop_id = $1 AND refund_of_sale_id = $2 AND is_refund ORDER BY created_ts NULLS LAST, id LIMIT 100`, shop, id)
	if err != nil {
		return nil, err
	}
	v.Refunds = refunds
	return &v, nil
}

const webProductCols = `id, name, barcode, pack_barcode, category, pack_qty, stock_qty,
	min_stock_qty, cost_price, sale_price, pack_sale_price,
	is_marked, is_active, created_at, updated_at, sku, is_weighed, unit, track_stock, min_qty, max_qty,
	mxik, package_code, vat_percent,
	COALESCE((SELECT i.expiry_date FROM stock_intakes i
	          WHERE i.shop_id = products.shop_id AND i.product_id = products.id
	            AND i.expiry_date IS NOT NULL AND i.expiry_date <> ''
	          ORDER BY i.created_at DESC, i.id DESC LIMIT 1), '')`

func scanWebProduct(row pgx.Row, now time.Time) (models.Product, error) {
	var p models.Product
	var expiry string
	var track bool
	err := row.Scan(&p.ID, &p.Name, &p.Barcode, &p.PackBarcode, &p.Category, &p.PackQty, &p.StockQty, &p.MinStockQty,
		&p.CostPrice, &p.SalePrice, &p.PackSalePrice, &p.IsMarked, &p.IsActive, &p.CreatedAt, &p.UpdatedAt, &p.SKU,
		&p.IsWeighed, &p.Unit, &track, &p.MinQty, &p.MaxQty, &p.MXIK, &p.PackageCode, &p.VatPercent, &expiry)
	if err != nil {
		return p, err
	}
	p.TrackStock = &track
	p.Unit = models.NormalizeUnit(p.Unit, p.IsWeighed)
	setProductExpiry(&p, expiry, now)
	return p, nil
}

// WebListProducts lists the catalog by name. filter: "" / all (active), low (at or below min_stock_qty), out
// (nothing left), archived (inactive).
func (s *Store) WebListProducts(ctx context.Context, q, filter string, limit, offset int) ([]models.Product, bool, error) {
	if err := requireShop(ctx); err != nil {
		return nil, false, err
	}
	if limit <= 0 {
		limit = 100
	}
	if limit > 50000 {
		limit = 50000
	}
	cond := "is_active"
	switch filter {
	case "low":
		cond = "is_active AND track_stock AND stock_qty <= min_stock_qty"
	case "out":
		cond = "is_active AND track_stock AND stock_qty <= 0"
	case "archived":
		cond = "NOT is_active"
	}
	like := "%" + strings.TrimSpace(q) + "%"
	rows, err := s.pool.Query(ctx, `SELECT `+webProductCols+` FROM products
		WHERE shop_id = $1 AND `+cond+`
		  AND ($2 = '%%' OR name ILIKE $2 OR barcode ILIKE $2 OR COALESCE(pack_barcode, '') ILIKE $2 OR sku ILIKE $2 OR category ILIKE $2)
		ORDER BY lower(name), id LIMIT $3 OFFSET $4`, ShopFrom(ctx), like, limit+1, offset)
	if err != nil {
		return nil, false, err
	}
	defer rows.Close()
	now := time.Now()
	out := []models.Product{}
	for rows.Next() {
		p, err := scanWebProduct(rows, now)
		if err != nil {
			return nil, false, err
		}
		out = append(out, p)
	}
	if err := rows.Err(); err != nil {
		return nil, false, err
	}
	more := len(out) > limit
	if more {
		out = out[:limit]
	}
	return out, more, nil
}

// WebGetProduct returns one product (active or archived).
func (s *Store) WebGetProduct(ctx context.Context, id string) (*models.Product, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	p, err := scanWebProduct(s.pool.QueryRow(ctx, `SELECT `+webProductCols+` FROM products WHERE shop_id = $1 AND id = $2`,
		ShopFrom(ctx), id), time.Now())
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, ErrWebNotFound
	}
	if err != nil {
		return nil, err
	}
	return &p, nil
}

// WebBarcodeOwner returns the id of another product of the shop (active or archived) that uses code as its barcode
// or pack barcode, or "" when the code is free. The server merges product_upsert events by barcode, so a code that
// is taken must never be sent for a different product.
func (s *Store) WebBarcodeOwner(ctx context.Context, code, exceptID string) (string, error) {
	if err := requireShop(ctx); err != nil {
		return "", err
	}
	var id string
	err := s.pool.QueryRow(ctx, `SELECT id FROM products WHERE shop_id = $1 AND id <> $3 AND (barcode = $2 OR pack_barcode = $2)
		ORDER BY is_active DESC, id LIMIT 1`, ShopFrom(ctx), code, exceptID).Scan(&id)
	if errors.Is(err, pgx.ErrNoRows) {
		return "", nil
	}
	return id, err
}

// WebProductHasHistory reports whether any sale line, intake, write-off or stock correction refers to the product
// (the unit of such a product never changes: docs/SYNC_PROTOCOL.md).
func (s *Store) WebProductHasHistory(ctx context.Context, id string) (bool, error) {
	if err := requireShop(ctx); err != nil {
		return false, err
	}
	var has bool
	err := s.pool.QueryRow(ctx, `SELECT
		EXISTS (SELECT 1 FROM sale_items WHERE shop_id = $1 AND product_id = $2)
		OR EXISTS (SELECT 1 FROM stock_intakes WHERE shop_id = $1 AND product_id = $2)
		OR EXISTS (SELECT 1 FROM stock_writeoffs WHERE shop_id = $1 AND product_id = $2)
		OR EXISTS (SELECT 1 FROM stock_adjustments WHERE shop_id = $1 AND product_id = $2)`, ShopFrom(ctx), id).Scan(&has)
	return has, err
}

func rangeWhere(from, to *time.Time, args *[]any) string {
	cond := ""
	if from != nil {
		*args = append(*args, *from)
		cond += fmt.Sprintf(" AND x.created_ts >= $%d", len(*args))
	}
	if to != nil {
		*args = append(*args, *to)
		cond += fmt.Sprintf(" AND x.created_ts < $%d", len(*args))
	}
	return cond
}

func clampLimit(limit, def, max int) int {
	if limit <= 0 {
		return def
	}
	if limit > max {
		return max
	}
	return limit
}

// WebListIntakes lists deliveries newest first.
func (s *Store) WebListIntakes(ctx context.Context, from, to *time.Time, limit int) ([]WebIntake, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	args := []any{ShopFrom(ctx), clampLimit(limit, 100, 1000)}
	rows, err := s.pool.Query(ctx, `
		SELECT x.id, x.supplier_id, x.supplier_name, x.product_id, x.product_name, x.packs_qty, x.units_qty, x.pack_qty,
		       x.total_base_qty, x.unit_cost, x.pack_cost, x.total_cost, x.paid_uzs, x.debt_uzs, x.notes, x.created_by,
		       x.created_at, COALESCE(x.expiry_date, ''), COALESCE(p.is_weighed, FALSE)
		FROM stock_intakes x
		LEFT JOIN products p ON p.shop_id = x.shop_id AND p.id = x.product_id
		WHERE x.shop_id = $1`+rangeWhere(from, to, &args)+`
		ORDER BY x.created_ts DESC NULLS LAST, x.id DESC LIMIT $2`, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []WebIntake{}
	for rows.Next() {
		var v WebIntake
		if err := rows.Scan(&v.ID, &v.SupplierID, &v.SupplierName, &v.ProductID, &v.ProductName, &v.PacksQty, &v.UnitsQty,
			&v.PackQty, &v.TotalBaseQty, &v.UnitCost, &v.PackCost, &v.TotalCost, &v.PaidUZS, &v.DebtUZS, &v.Notes,
			&v.CreatedBy, &v.CreatedAt, &v.ExpiryDate, &v.IsWeighed); err != nil {
			return nil, err
		}
		out = append(out, v)
	}
	return out, rows.Err()
}

// WebListWriteoffs lists write-offs newest first.
func (s *Store) WebListWriteoffs(ctx context.Context, from, to *time.Time, limit int) ([]WebWriteoff, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	args := []any{ShopFrom(ctx), clampLimit(limit, 100, 1000)}
	rows, err := s.pool.Query(ctx, `
		SELECT x.id, x.product_id, x.product_name, x.qty_base, x.unit_cost, x.total_loss, x.reason, x.created_by,
		       x.created_at, COALESCE(p.is_weighed, FALSE)
		FROM stock_writeoffs x
		LEFT JOIN products p ON p.shop_id = x.shop_id AND p.id = x.product_id
		WHERE x.shop_id = $1`+rangeWhere(from, to, &args)+`
		ORDER BY x.created_ts DESC NULLS LAST, x.id DESC LIMIT $2`, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []WebWriteoff{}
	for rows.Next() {
		var v WebWriteoff
		if err := rows.Scan(&v.ID, &v.ProductID, &v.ProductName, &v.QtyBase, &v.UnitCost, &v.TotalLoss, &v.Reason,
			&v.CreatedBy, &v.CreatedAt, &v.IsWeighed); err != nil {
			return nil, err
		}
		out = append(out, v)
	}
	return out, rows.Err()
}

func partyKind(supplier bool) ledgerKind {
	if supplier {
		return kindSupplier
	}
	return kindCustomer
}

// WebListParties lists suppliers (supplier=true) or nasiya customers, biggest balance first.
func (s *Store) WebListParties(ctx context.Context, supplier bool) ([]WebParty, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	t := tablesFor(partyKind(supplier))
	rows, err := s.pool.Query(ctx, fmt.Sprintf(`
		SELECT p.id, p.name, p.phone, p.balance_uzs, p.created_at, p.updated_at,
		       COALESCE((SELECT MAX(x.created_at) FROM %s x WHERE x.shop_id = p.shop_id AND x.%s = p.id), ''), %s
		FROM %s p WHERE p.shop_id = $1
		ORDER BY p.balance_uzs DESC, lower(p.name), p.id LIMIT 2000`, t.tx, t.fk, partyProfileCols(supplier), t.party), ShopFrom(ctx))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []WebParty{}
	for rows.Next() {
		var v WebParty
		if err := rows.Scan(&v.ID, &v.Name, &v.Phone, &v.BalanceUZS, &v.CreatedAt, &v.UpdatedAt, &v.LastTxAt,
			&v.Notes, &v.DeadlineAt, &v.ProfileUpdatedAt); err != nil {
			return nil, err
		}
		out = append(out, v)
	}
	return out, rows.Err()
}

// WebGetParty returns one supplier / customer with its newest 500 ledger lines.
func (s *Store) WebGetParty(ctx context.Context, supplier bool, id string) (*WebParty, []WebLedgerLine, error) {
	if err := requireShop(ctx); err != nil {
		return nil, nil, err
	}
	shop := ShopFrom(ctx)
	t := tablesFor(partyKind(supplier))
	var v WebParty
	err := s.pool.QueryRow(ctx, fmt.Sprintf(`SELECT p.id, p.name, p.phone, p.balance_uzs, p.created_at, p.updated_at, %s FROM %s p
		WHERE p.shop_id = $1 AND p.id = $2`, partyProfileCols(supplier), t.party), shop, id).Scan(&v.ID, &v.Name, &v.Phone, &v.BalanceUZS,
		&v.CreatedAt, &v.UpdatedAt, &v.Notes, &v.DeadlineAt, &v.ProfileUpdatedAt)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, nil, ErrWebNotFound
	}
	if err != nil {
		return nil, nil, err
	}
	method := "payment_method"
	if supplier {
		method = "''"
	}
	rows, err := s.pool.Query(ctx, fmt.Sprintf(`SELECT id, tx_type, amount_uzs, delta_uzs, %s, note, created_by, created_at, kassa_no
		FROM %s WHERE shop_id = $1 AND %s = $2 ORDER BY created_at DESC, id DESC LIMIT 500`, method, t.tx, t.fk), shop, id)
	if err != nil {
		return nil, nil, err
	}
	defer rows.Close()
	lines := []WebLedgerLine{}
	for rows.Next() {
		var l WebLedgerLine
		if err := rows.Scan(&l.ID, &l.TxType, &l.AmountUZS, &l.DeltaUZS, &l.PaymentMethod, &l.Note, &l.CreatedBy, &l.CreatedAt, &l.KassaNo); err != nil {
			return nil, nil, err
		}
		lines = append(lines, l)
	}
	if err := rows.Err(); err != nil {
		return nil, nil, err
	}
	if len(lines) > 0 {
		v.LastTxAt = lines[0].CreatedAt
	}
	return &v, lines, nil
}

// WebShiftCartRemovals lists what cashiers took off unpaid receipts during one shift.
func (s *Store) WebShiftCartRemovals(ctx context.Context, shiftID string) ([]WebCartRemoval, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	rows, err := s.pool.Query(ctx, `
		SELECT id, staff_id, cashier_name, product_id, product_name, qty_base, unit, amount, action, created_at
		FROM cart_removals WHERE shop_id = $1 AND shift_id = $2 ORDER BY created_at, id LIMIT 1000`, ShopFrom(ctx), shiftID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []WebCartRemoval{}
	for rows.Next() {
		var c WebCartRemoval
		if err := rows.Scan(&c.ID, &c.StaffID, &c.CashierName, &c.ProductID, &c.ProductName, &c.QtyBase, &c.Unit, &c.Amount,
			&c.Action, &c.CreatedAt); err != nil {
			return nil, err
		}
		out = append(out, c)
	}
	return out, rows.Err()
}

// WebListStaff lists the shop's people (owner first), never with their PIN hash.
func (s *Store) WebListStaff(ctx context.Context) ([]WebStaff, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	rows, err := s.pool.Query(ctx, `
		SELECT id, full_name, role, active, phone, max_discount_pct, updated_at, pin_hash <> ''
		FROM staff WHERE shop_id = $1 ORDER BY role = 'egasi' DESC, active DESC, lower(full_name), id`, ShopFrom(ctx))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []WebStaff{}
	for rows.Next() {
		var v WebStaff
		if err := rows.Scan(&v.ID, &v.FullName, &v.Role, &v.Active, &v.Phone, &v.MaxDiscountPct, &v.UpdatedAt, &v.HasPin); err != nil {
			return nil, err
		}
		out = append(out, v)
	}
	return out, rows.Err()
}

// WebStaffRecord returns the full staff row including the PIN hash (server-internal: an edit without a new PIN
// must re-send the stored hash, since the kassas refuse a staff_upsert without one).
func (s *Store) WebStaffRecord(ctx context.Context, id string) (*models.StaffRecord, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	var v models.StaffRecord
	err := s.pool.QueryRow(ctx, `SELECT id, full_name, role, pin_hash, active, updated_at, phone, max_discount_pct
		FROM staff WHERE shop_id = $1 AND id = $2`, ShopFrom(ctx), id).Scan(
		&v.ID, &v.FullName, &v.Role, &v.PinHash, &v.Active, &v.UpdatedAt, &v.Phone, &v.MaxDiscountPct)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, ErrWebNotFound
	}
	if err != nil {
		return nil, err
	}
	return &v, nil
}

// WebActivePinHashes maps every active staff id to its PIN hash (to refuse a PIN another person already uses).
func (s *Store) WebActivePinHashes(ctx context.Context) (map[string]string, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	rows, err := s.pool.Query(ctx, `SELECT id, pin_hash FROM staff WHERE shop_id = $1 AND active AND pin_hash <> ''`, ShopFrom(ctx))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[string]string{}
	for rows.Next() {
		var id, h string
		if err := rows.Scan(&id, &h); err != nil {
			return nil, err
		}
		out[id] = h
	}
	return out, rows.Err()
}
