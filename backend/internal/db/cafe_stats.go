package db

import (
	"context"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Cafe analytics for GET /api/v1/cafe/stats (phase 3 spec "Kafe analitikasi"). The window is a range of
// cafe_orders.order_day values (YYYY-MM-DD, Asia/Tashkent, inclusive). Same rules as the kassa
// (desktop/src/cafe/analytics.rs):
//   - a refund sale is never an order itself;
//   - refunds are linked to their sale by sales.refund_of_sale_id (the optional refund_of_sale_id of the refund
//     payload, migration 019). An order whose refunds cover its total is left out entirely; a partly refunded
//     order counts with the refunded money, profit and dish quantities subtracted. Refund rows carry positive
//     base_qty and negative line_total / line_profit (as the kassa sends them), so only the quantity sign flips.
//   - refunds from kassas older than the link (refund_of_sale_id '') cannot be matched: their order still counts.

// cafeKeptOrdersWhere is a WITH clause whose "kept" CTE lists the cafe orders matching cond (over cafe_orders o
// and the order's sale s; $1 is the shop) net of their linked refunds: sale_id, order_type, service_charge_uzs,
// kitchen_status, created_at, order_day, delivery_fee_uzs, net_total, net_profit. Shared by the analytics (order-day window) and the Telegram
// summaries (today / one shift), so every cafe number nets refunds the same way.
func cafeKeptOrdersWhere(cond string) string {
	return `
	WITH orders AS (
		SELECT o.sale_id, o.order_type, o.service_charge_uzs, o.kitchen_status, o.created_at, o.order_day,
			s.total_uzs, s.net_profit_uzs, o.delivery_fee_uzs
		FROM cafe_orders o
		JOIN sales s ON s.shop_id = o.shop_id AND s.id = o.sale_id AND NOT s.is_refund
		WHERE o.shop_id = $1 AND ` + cond + `
	),
	refunds AS (
		SELECT x.refund_of_sale_id AS sid, SUM(x.total_uzs) AS total, SUM(x.net_profit_uzs) AS profit
		FROM sales x
		WHERE x.shop_id = $1 AND x.is_refund AND x.refund_of_sale_id <> ''
			AND x.refund_of_sale_id IN (SELECT sale_id FROM orders)
		GROUP BY x.refund_of_sale_id
	),
	kept AS (
		SELECT o.sale_id, o.order_type, o.service_charge_uzs, o.kitchen_status, o.created_at, o.order_day, o.delivery_fee_uzs,
			o.total_uzs + COALESCE(r.total, 0) AS net_total,
			o.net_profit_uzs + COALESCE(r.profit, 0) AS net_profit
		FROM orders o
		LEFT JOIN refunds r ON r.sid = o.sale_id
		WHERE NOT (r.sid IS NOT NULL AND o.total_uzs + r.total <= 0)
	)`
}

// cafeKeptOrders is cafeKeptOrdersWhere over an order-day window: $1 shop, $2 from, $3 to.
var cafeKeptOrders = cafeKeptOrdersWhere(`o.order_day >= $2 AND o.order_day <= $3`)

// CafeStatsRange implements CafeStore.
func (s *Store) CafeStatsRange(ctx context.Context, from, to string) (models.CafePeriodStats, error) {
	st, dishes, err := s.cafeStatsRange(ctx, from, to)
	if err != nil {
		return st, err
	}
	st.Finish(dishes)
	return st, nil
}

// cafeStatsRange is CafeStatsRange before Finish: the totals and hourly chart, plus the per-product sums of every
// product on the window's orders (refunds netted). The caller calls Finish (the Telegram /kafe report also ranks
// the full list by revenue and picks the combos).
func (s *Store) cafeStatsRange(ctx context.Context, from, to string) (models.CafePeriodStats, []models.CafeTopDish, error) {
	if err := requireShop(ctx); err != nil {
		return models.CafePeriodStats{}, nil, err
	}
	shop := ShopFrom(ctx)
	st := models.NewCafePeriodStats(from, to)

	var dineIn, takeaway, delivery int64
	if err := s.pool.QueryRow(ctx, cafeKeptOrders+`
		SELECT COUNT(*),
			COUNT(*) FILTER (WHERE order_type = 'dine_in'),
			COUNT(*) FILTER (WHERE order_type = 'takeaway'),
			COUNT(*) FILTER (WHERE order_type = 'delivery'),
			COALESCE(SUM(service_charge_uzs), 0)::bigint,
			COALESCE(SUM(net_total), 0)::bigint,
			COALESCE(SUM(net_profit), 0)::bigint,
			COUNT(*) FILTER (WHERE kitchen_status = 'failed')
		FROM kept`,
		shop, from, to,
	).Scan(&st.Orders, &dineIn, &takeaway, &delivery, &st.ServiceChargeUZS, &st.RevenueUZS, &st.ProfitUZS, &st.KitchenFailed); err != nil {
		return st, nil, err
	}
	st.DineIn, st.Takeaway, st.Delivery = dineIn, takeaway, delivery
	if st.Orders == 0 {
		return st, nil, nil
	}

	rows, err := s.pool.Query(ctx, cafeKeptOrders+`
		SELECT EXTRACT(HOUR FROM (baribiz_safe_ts(created_at) AT TIME ZONE 'Asia/Tashkent'))::int AS h, COUNT(*)
		FROM kept GROUP BY 1`, shop, from, to)
	if err != nil {
		return st, nil, err
	}
	for rows.Next() {
		var h *int
		var n int64
		if err := rows.Scan(&h, &n); err != nil {
			rows.Close()
			return st, nil, err
		}
		if h != nil && *h >= 0 && *h < 24 {
			st.Hourly[*h] += n
		}
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return st, nil, err
	}

	// Dishes: the kept orders' lines plus the lines of their refunds (quantity negated, money already negative).
	rows, err = s.pool.Query(ctx, cafeKeptOrders+`
		SELECT si.product_id, MAX(si.product_name),
			COALESCE(SUM(CASE WHEN x.is_refund AND si.base_qty > 0 THEN -si.base_qty ELSE si.base_qty END), 0)::bigint,
			COALESCE(SUM(si.line_total), 0)::bigint, COALESCE(SUM(si.line_profit), 0)::bigint
		FROM sale_items si
		JOIN sales x ON x.shop_id = si.shop_id AND x.id = si.sale_id
		WHERE si.shop_id = $1 AND (
			(NOT x.is_refund AND x.id IN (SELECT sale_id FROM kept))
			OR (x.is_refund AND x.refund_of_sale_id IN (SELECT sale_id FROM kept)))
		GROUP BY si.product_id`, shop, from, to)
	if err != nil {
		return st, nil, err
	}
	var dishes []models.CafeTopDish
	for rows.Next() {
		var d models.CafeTopDish
		if err := rows.Scan(&d.ProductID, &d.Name, &d.Qty, &d.RevenueUZS, &d.ProfitUZS); err != nil {
			rows.Close()
			return st, nil, err
		}
		dishes = append(dishes, d)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return st, nil, err
	}
	return st, dishes, nil
}

// cafeLocalHour is the Tashkent hour of an RFC 3339 timestamp, -1 when it cannot be parsed.
func cafeLocalHour(ts string) int {
	ts = strings.TrimSpace(ts)
	for _, layout := range []string{time.RFC3339Nano, time.RFC3339} {
		if t, err := time.Parse(layout, ts); err == nil {
			return t.In(tashkentZone).Hour()
		}
	}
	return -1
}

// CafeStatsRange implements CafeStore (same rules as the PostgreSQL query above).
func (l *LocalStore) CafeStatsRange(_ context.Context, from, to string) (models.CafePeriodStats, error) {
	l.mu.RLock()
	defer l.mu.RUnlock()
	st, dishes := l.cafeStatsRangeLocked(from, to)
	st.Finish(dishes)
	return st, nil
}

// cafeStatsRangeLocked is the JSON-store twin of Store.cafeStatsRange (caller holds l.mu).
func (l *LocalStore) cafeStatsRangeLocked(from, to string) (models.CafePeriodStats, []models.CafeTopDish) {
	st := models.NewCafePeriodStats(from, to)

	byProduct := map[string]int{}
	var dishes []models.CafeTopDish
	addItems := func(sale models.SaleRecord) {
		for _, it := range sale.Items {
			i, ok := byProduct[it.ProductID]
			if !ok {
				i = len(dishes)
				byProduct[it.ProductID] = i
				dishes = append(dishes, models.CafeTopDish{ProductID: it.ProductID, Name: it.ProductName})
			}
			if dishes[i].Name < it.ProductName {
				dishes[i].Name = it.ProductName // same pick as MAX(product_name) in PostgreSQL
			}
			qty := it.BaseQty
			if sale.IsRefund && qty > 0 {
				qty = -qty
			}
			dishes[i].Qty += qty
			dishes[i].RevenueUZS += it.LineTotal
			dishes[i].ProfitUZS += it.LineProfit
		}
	}
	l.forKeptCafeOrdersLocked(func(sale models.SaleRecord) bool {
		return sale.Cafe.OrderDay >= from && sale.Cafe.OrderDay <= to
	}, func(sale models.SaleRecord, total, profit int64, refunds []models.SaleRecord) {
		c := sale.Cafe
		created := c.CreatedAt
		if strings.TrimSpace(created) == "" {
			created = sale.CreatedAt
		}
		st.AddOrder(c.OrderType, c.ServiceChargeUZS, total, profit, c.KitchenStatus, cafeLocalHour(created))
		addItems(sale)
		for _, rs := range refunds {
			addItems(rs)
		}
	})
	return st, dishes
}

// forKeptCafeOrdersLocked is the JSON-store twin of cafeKeptOrdersWhere (caller holds l.mu): it calls fn for every
// non-refund cafe order matching match (sale.Cafe is non-nil there), with its total and profit net of its linked
// refunds and those refund sales; fully refunded orders are skipped.
func (l *LocalStore) forKeptCafeOrdersLocked(match func(models.SaleRecord) bool,
	fn func(sale models.SaleRecord, total, profit int64, refunds []models.SaleRecord)) {
	type refundSum struct {
		total, profit int64
		sales         []models.SaleRecord
	}
	refunds := map[string]*refundSum{}
	for _, sale := range l.data.Sales {
		if !sale.IsRefund || sale.RefundOfSaleID == "" {
			continue
		}
		r := refunds[sale.RefundOfSaleID]
		if r == nil {
			r = &refundSum{}
			refunds[sale.RefundOfSaleID] = r
		}
		r.total += sale.TotalUZS
		r.profit += sale.NetProfitUZS
		r.sales = append(r.sales, sale)
	}
	for _, sale := range l.data.Sales {
		if sale.Cafe == nil || sale.IsRefund || !match(sale) {
			continue
		}
		total, profit := sale.TotalUZS, sale.NetProfitUZS
		var linked []models.SaleRecord
		if r := refunds[sale.ID]; r != nil {
			total += r.total
			profit += r.profit
			if total <= 0 {
				continue // fully refunded: not an order any more
			}
			linked = r.sales
		}
		fn(sale, total, profit, linked)
	}
}
