package db

import (
	"context"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Cafe analytics for GET /api/v1/cafe/stats (phase 3 spec "Kafe analitikasi"). The window is a range of
// cafe_orders.order_day values (YYYY-MM-DD, Asia/Tashkent, inclusive). Refund sales are left out; the server
// has no link from a refund to the sale it reverses, so a refunded order itself still counts here.

const cafeRangeWhere = `
	FROM cafe_orders o JOIN sales s ON s.shop_id = o.shop_id AND s.id = o.sale_id
	WHERE o.shop_id = $1 AND NOT s.is_refund AND o.order_day >= $2 AND o.order_day <= $3`

// CafeStatsRange implements CafeStore.
func (s *Store) CafeStatsRange(ctx context.Context, from, to string) (models.CafePeriodStats, error) {
	shop := ShopFrom(ctx)
	st := models.NewCafePeriodStats(from, to)

	var dineIn, takeaway, delivery int64
	if err := s.pool.QueryRow(ctx, `
		SELECT COUNT(*),
			COUNT(*) FILTER (WHERE o.order_type = 'dine_in'),
			COUNT(*) FILTER (WHERE o.order_type = 'takeaway'),
			COUNT(*) FILTER (WHERE o.order_type = 'delivery'),
			COALESCE(SUM(o.service_charge_uzs), 0)::bigint,
			COALESCE(SUM(s.total_uzs), 0)::bigint,
			COALESCE(SUM(s.net_profit_uzs), 0)::bigint,
			COUNT(*) FILTER (WHERE o.kitchen_status = 'failed')`+cafeRangeWhere,
		shop, from, to,
	).Scan(&st.Orders, &dineIn, &takeaway, &delivery, &st.ServiceChargeUZS, &st.RevenueUZS, &st.ProfitUZS, &st.KitchenFailed); err != nil {
		return st, err
	}
	st.DineIn, st.Takeaway, st.Delivery = dineIn, takeaway, delivery
	if st.Orders == 0 {
		st.Finish(nil)
		return st, nil
	}

	rows, err := s.pool.Query(ctx, `
		SELECT EXTRACT(HOUR FROM (baribiz_safe_ts(o.created_at) AT TIME ZONE 'Asia/Tashkent'))::int AS h, COUNT(*)`+
		cafeRangeWhere+` GROUP BY 1`, shop, from, to)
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

	rows, err = s.pool.Query(ctx, `
		SELECT si.product_id, MAX(si.product_name),
			COALESCE(SUM(si.base_qty), 0)::bigint, COALESCE(SUM(si.line_total), 0)::bigint, COALESCE(SUM(si.line_profit), 0)::bigint
		FROM cafe_orders o
		JOIN sales s ON s.shop_id = o.shop_id AND s.id = o.sale_id
		JOIN sale_items si ON si.shop_id = s.shop_id AND si.sale_id = s.id
		WHERE o.shop_id = $1 AND NOT s.is_refund AND o.order_day >= $2 AND o.order_day <= $3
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

// CafeStatsRange implements CafeStore.
func (l *LocalStore) CafeStatsRange(_ context.Context, from, to string) (models.CafePeriodStats, error) {
	l.mu.RLock()
	defer l.mu.RUnlock()
	st := models.NewCafePeriodStats(from, to)
	byProduct := map[string]int{}
	var dishes []models.CafeTopDish
	for _, sale := range l.data.Sales {
		c := sale.Cafe
		if c == nil || sale.IsRefund || c.OrderDay < from || c.OrderDay > to {
			continue
		}
		created := c.CreatedAt
		if strings.TrimSpace(created) == "" {
			created = sale.CreatedAt
		}
		st.AddOrder(c.OrderType, c.ServiceChargeUZS, sale.TotalUZS, sale.NetProfitUZS, c.KitchenStatus, cafeLocalHour(created))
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
			dishes[i].Qty += it.BaseQty
			dishes[i].RevenueUZS += it.LineTotal
			dishes[i].ProfitUZS += it.LineProfit
		}
	}
	st.Finish(dishes)
	return st, nil
}
