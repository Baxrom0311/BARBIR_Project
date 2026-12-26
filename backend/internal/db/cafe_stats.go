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

// cafeKeptOrders lists the window's orders net of their refunds: $1 shop, $2 from, $3 to.
const cafeKeptOrders = `
	WITH refunds AS (
		SELECT x.refund_of_sale_id AS sid, SUM(x.total_uzs) AS total, SUM(x.net_profit_uzs) AS profit
		FROM sales x
		JOIN cafe_orders o2 ON o2.shop_id = x.shop_id AND o2.sale_id = x.refund_of_sale_id
		WHERE x.shop_id = $1 AND x.is_refund AND x.refund_of_sale_id <> ''
			AND o2.order_day >= $2 AND o2.order_day <= $3
		GROUP BY x.refund_of_sale_id
	),
	kept AS (
		SELECT o.sale_id, o.order_type, o.service_charge_uzs, o.kitchen_status, o.created_at,
			s.total_uzs + COALESCE(r.total, 0) AS net_total,
			s.net_profit_uzs + COALESCE(r.profit, 0) AS net_profit
		FROM cafe_orders o
		JOIN sales s ON s.shop_id = o.shop_id AND s.id = o.sale_id AND NOT s.is_refund
		LEFT JOIN refunds r ON r.sid = s.id
		WHERE o.shop_id = $1 AND o.order_day >= $2 AND o.order_day <= $3
			AND NOT (r.sid IS NOT NULL AND s.total_uzs + r.total <= 0)
	)`

// CafeStatsRange implements CafeStore.
func (s *Store) CafeStatsRange(ctx context.Context, from, to string) (models.CafePeriodStats, error) {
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
		return st, err
	}
	st.DineIn, st.Takeaway, st.Delivery = dineIn, takeaway, delivery
	if st.Orders == 0 {
		st.Finish(nil)
		return st, nil
	}

	rows, err := s.pool.Query(ctx, cafeKeptOrders+`
		SELECT EXTRACT(HOUR FROM (baribiz_safe_ts(created_at) AT TIME ZONE 'Asia/Tashkent'))::int AS h, COUNT(*)
		FROM kept GROUP BY 1`, shop, from, to)
	if err != nil {
		return st, err
	}
	for rows.Next() {
		var h *int
		var n int64
		if err := rows.Scan(&h, &n); err != nil {
			rows.Close()
			return st, err
		}
		if h != nil && *h >= 0 && *h < 24 {
			st.Hourly[*h] += n
		}
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return st, err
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
		return st, err
	}
	var dishes []models.CafeTopDish
	for rows.Next() {
		var d models.CafeTopDish
		if err := rows.Scan(&d.ProductID, &d.Name, &d.Qty, &d.RevenueUZS, &d.ProfitUZS); err != nil {
			rows.Close()
			return st, err
		}
		dishes = append(dishes, d)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return st, err
	}
	st.Finish(dishes)
	return st, nil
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
	st := models.NewCafePeriodStats(from, to)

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
	for _, sale := range l.data.Sales {
		c := sale.Cafe
		if c == nil || sale.IsRefund || c.OrderDay < from || c.OrderDay > to {
			continue
		}
		total, profit := sale.TotalUZS, sale.NetProfitUZS
		r := refunds[sale.ID]
		if r != nil {
			total += r.total
			profit += r.profit
			if total <= 0 {
				continue // fully refunded: not an order any more
			}
		}
		created := c.CreatedAt
		if strings.TrimSpace(created) == "" {
			created = sale.CreatedAt
		}
		st.AddOrder(c.OrderType, c.ServiceChargeUZS, total, profit, c.KitchenStatus, cafeLocalHour(created))
		addItems(sale)
		if r != nil {
			for _, rs := range r.sales {
				addItems(rs)
			}
		}
	}
	st.Finish(dishes)
	return st, nil
}
