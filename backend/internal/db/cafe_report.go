package db

import (
	"context"
	"encoding/json"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// CafeReportStore is the read side of the owner's Telegram cafe reports (/kafe, /taom, the cafe part of the daily
// digest). Implemented by both stores. Windows are order days (YYYY-MM-DD, Asia/Tashkent, inclusive) and every
// number nets refunds like GET /api/v1/cafe/stats (see cafe_stats.go).
type CafeReportStore interface {
	// CafeReport is the /kafe report of the order days from..to.
	CafeReport(ctx context.Context, from, to string) (models.CafeReport, error)
	// CafeDishReport finds up to models.CafeDishMatches active products whose name contains query (exact match
	// first, models.RankDishMatches) and returns each one's sales per order day from..to and its stop status on
	// the day today.
	CafeDishReport(ctx context.Context, query, from, to, today string) ([]models.CafeDishReport, error)
}

var (
	_ CafeReportStore = (*Store)(nil)
	_ CafeReportStore = (*LocalStore)(nil)
)

// cafeDayRange lists every YYYY-MM-DD day from..to (inclusive, at most 92); nil when the bounds do not parse.
func cafeDayRange(from, to string) []string {
	a, err1 := time.Parse("2006-01-02", from)
	b, err2 := time.Parse("2006-01-02", to)
	if err1 != nil || err2 != nil || b.Before(a) {
		return nil
	}
	var out []string
	for d := a; !d.After(b) && len(out) < models.CafeStatsMaxDays; d = d.AddDate(0, 0, 1) {
		out = append(out, d.Format("2006-01-02"))
	}
	return out
}

// likeEscape escapes the ILIKE wildcards of a user query (backslash is PostgreSQL's default escape character).
func likeEscape(q string) string {
	r := strings.NewReplacer(`\`, `\\`, `%`, `\%`, `_`, `\_`)
	return r.Replace(q)
}

// tashkentDayOf is the Tashkent YYYY-MM-DD of an RFC 3339 timestamp ("" when it does not parse).
func tashkentDayOf(ts string) string {
	ts = strings.TrimSpace(ts)
	for _, layout := range []string{time.RFC3339Nano, time.RFC3339} {
		if t, err := time.Parse(layout, ts); err == nil {
			return t.In(tashkentZone).Format("2006-01-02")
		}
	}
	return ""
}

// ------------------------------------------------------------------ PostgreSQL

// CafeReport implements CafeReportStore.
func (s *Store) CafeReport(ctx context.Context, from, to string) (models.CafeReport, error) {
	if err := requireShop(ctx); err != nil {
		return models.CafeReport{}, err
	}
	shop := ShopFrom(ctx)
	st, dishes, err := s.cafeStatsRange(ctx, from, to)
	rep := models.CafeReport{CafePeriodStats: st}
	if err != nil {
		return rep, err
	}

	combos := map[string]bool{}
	rows, err := s.pool.Query(ctx, `SELECT key FROM cafe_config WHERE shop_id = $1 AND kind = 'combo' AND data IS NOT NULL`, shop)
	if err != nil {
		return rep, err
	}
	for rows.Next() {
		var k string
		if err := rows.Scan(&k); err != nil {
			rows.Close()
			return rep, err
		}
		combos[k] = true
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return rep, err
	}
	rep.FinishCafeReport(dishes, combos)

	// Refunds linked to the window's orders; an order whose refunds cover its total is a cancellation.
	if err := s.pool.QueryRow(ctx, `
		WITH orders AS (
			SELECT o.sale_id, s.total_uzs
			FROM cafe_orders o
			JOIN sales s ON s.shop_id = o.shop_id AND s.id = o.sale_id AND NOT s.is_refund
			WHERE o.shop_id = $1 AND o.order_day >= $2 AND o.order_day <= $3
		),
		refunds AS (
			SELECT x.refund_of_sale_id AS sid, COUNT(*) AS n, SUM(x.total_uzs) AS total
			FROM sales x
			WHERE x.shop_id = $1 AND x.is_refund AND x.refund_of_sale_id <> ''
				AND x.refund_of_sale_id IN (SELECT sale_id FROM orders)
			GROUP BY x.refund_of_sale_id
		)
		SELECT COALESCE(SUM(r.n), 0)::bigint, COALESCE(-SUM(r.total), 0)::bigint,
			COUNT(*) FILTER (WHERE o.total_uzs + r.total <= 0)
		FROM refunds r JOIN orders o ON o.sale_id = r.sid`,
		shop, from, to,
	).Scan(&rep.Refunds, &rep.RefundsUZS, &rep.CancelledOrders); err != nil {
		return rep, err
	}

	if err := s.pool.QueryRow(ctx, `
		SELECT COALESCE(SUM(delta) FILTER (WHERE kind = 'earn'), 0)::bigint,
			COALESCE(-SUM(delta) FILTER (WHERE kind = 'spend'), 0)::bigint
		FROM loyalty_entries
		WHERE shop_id = $1
			AND (baribiz_safe_ts(created_at) AT TIME ZONE 'Asia/Tashkent')::date BETWEEN $2::date AND $3::date`,
		shop, from, to,
	).Scan(&rep.BonusEarned, &rep.BonusSpent); err != nil {
		return rep, err
	}

	if err := s.pool.QueryRow(ctx, `
		SELECT COUNT(*) FILTER (WHERE kind = 'waiter'), COUNT(*) FILTER (WHERE kind = 'bill')
		FROM qr_calls
		WHERE shop_id = $1 AND (created_at AT TIME ZONE 'Asia/Tashkent')::date BETWEEN $2::date AND $3::date`,
		shop, from, to,
	).Scan(&rep.WaiterCalls, &rep.BillCalls); err != nil {
		return rep, err
	}

	if rep.Prep, err = s.cafePrepStats(ctx, from, to); err != nil {
		return rep, err
	}
	return rep, nil
}

// CafeDishReport implements CafeReportStore.
func (s *Store) CafeDishReport(ctx context.Context, query, from, to, today string) ([]models.CafeDishReport, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	query = strings.TrimSpace(query)
	if query == "" {
		return nil, nil
	}
	shop := ShopFrom(ctx)
	type prod struct {
		name, unit string
		price      int64
	}
	prods := map[string]prod{}
	names := map[string]string{}
	// The exact name first, then names starting with the query, so the cap of 50 never drops the dish the owner
	// typed in full when many other names merely contain it (models.RankDishMatches orders the final list).
	rows, err := s.pool.Query(ctx, `
		SELECT id, name, sale_price, unit FROM products
		WHERE shop_id = $1 AND is_active = TRUE AND name ILIKE $2
		ORDER BY (lower(name) = lower($3)) DESC, (name ILIKE $4) DESC, name, id LIMIT 50`,
		shop, "%"+likeEscape(query)+"%", query, likeEscape(query)+"%")
	if err != nil {
		return nil, err
	}
	for rows.Next() {
		var id string
		var p prod
		if err := rows.Scan(&id, &p.name, &p.price, &p.unit); err != nil {
			rows.Close()
			return nil, err
		}
		prods[id] = p
		names[id] = p.name
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return nil, err
	}
	ids := models.RankDishMatches(query, names)
	if len(ids) == 0 {
		return nil, nil
	}

	f, err := s.GetShopFeatures(ctx)
	if err != nil {
		return nil, err
	}
	stops := map[string]json.RawMessage{}
	rows, err = s.pool.Query(ctx, `
		SELECT key, data::text FROM cafe_config
		WHERE shop_id = $1 AND kind = 'stop' AND key = ANY($2) AND data IS NOT NULL`, shop, ids)
	if err != nil {
		return nil, err
	}
	for rows.Next() {
		var k, d string
		if err := rows.Scan(&k, &d); err != nil {
			rows.Close()
			return nil, err
		}
		stops[k] = json.RawMessage(d)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return nil, err
	}

	// Per order day: the kept orders' lines plus their linked refunds' lines (refund quantity negated).
	sums := map[string]map[string]models.CafeDishDay{}
	rows, err = s.pool.Query(ctx, cafeKeptOrders+`
		SELECT k.order_day, si.product_id,
			COALESCE(SUM(CASE WHEN x.is_refund AND si.base_qty > 0 THEN -si.base_qty ELSE si.base_qty END), 0)::bigint,
			COALESCE(SUM(si.line_total), 0)::bigint
		FROM kept k
		JOIN sales x ON x.shop_id = $1 AND (
			(NOT x.is_refund AND x.id = k.sale_id) OR (x.is_refund AND x.refund_of_sale_id = k.sale_id))
		JOIN sale_items si ON si.shop_id = x.shop_id AND si.sale_id = x.id
		WHERE si.product_id = ANY($4)
		GROUP BY k.order_day, si.product_id`, shop, from, to, ids)
	if err != nil {
		return nil, err
	}
	for rows.Next() {
		var day, pid string
		var d models.CafeDishDay
		if err := rows.Scan(&day, &pid, &d.Qty, &d.RevenueUZS); err != nil {
			rows.Close()
			return nil, err
		}
		if sums[pid] == nil {
			sums[pid] = map[string]models.CafeDishDay{}
		}
		sums[pid][day] = d
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return nil, err
	}

	out := make([]models.CafeDishReport, 0, len(ids))
	for _, id := range ids {
		p := prods[id]
		out = append(out, buildDishReport(id, p.name, p.unit, p.price,
			models.DishStopActive(f.Features, stops[id], today), from, to, sums[id]))
	}
	return out, nil
}

// buildDishReport lays the per-day sums of one product over every day from..to (missing days are zeros).
func buildDishReport(id, name, unit string, price int64, stopped bool, from, to string, byDay map[string]models.CafeDishDay) models.CafeDishReport {
	r := models.CafeDishReport{ProductID: id, Name: name, SalePrice: price, Unit: unit, Stopped: stopped, Days: []models.CafeDishDay{}}
	for _, day := range cafeDayRange(from, to) {
		d := byDay[day]
		d.Day = day
		r.Days = append(r.Days, d)
	}
	return r
}

// ------------------------------------------------------------------ JSON store

// CafeReport implements CafeReportStore (same rules as the PostgreSQL version).
func (l *LocalStore) CafeReport(_ context.Context, from, to string) (models.CafeReport, error) {
	l.mu.RLock()
	st, dishes := l.cafeStatsRangeLocked(from, to)
	rep := models.CafeReport{CafePeriodStats: st}
	combos := map[string]bool{}
	for _, c := range l.data.CafeConfig {
		if c.Kind == models.CafeConfigCombo && !c.Deleted() {
			combos[c.Key] = true
		}
	}
	rep.FinishCafeReport(dishes, combos)

	inWindow := map[string]int64{} // sale id -> total of the window's cafe orders
	for _, sale := range l.data.Sales {
		if sale.Cafe != nil && !sale.IsRefund && sale.Cafe.OrderDay >= from && sale.Cafe.OrderDay <= to {
			inWindow[sale.ID] = sale.TotalUZS
		}
	}
	refunded := map[string]int64{}
	for _, sale := range l.data.Sales {
		if !sale.IsRefund || sale.RefundOfSaleID == "" {
			continue
		}
		if _, ok := inWindow[sale.RefundOfSaleID]; !ok {
			continue
		}
		rep.Refunds++
		rep.RefundsUZS -= sale.TotalUZS
		refunded[sale.RefundOfSaleID] += sale.TotalUZS
	}
	for sid, r := range refunded {
		if inWindow[sid]+r <= 0 {
			rep.CancelledOrders++
		}
	}
	for _, e := range l.data.Loyalty {
		day := tashkentDayOf(e.CreatedAt)
		if day == "" || day < from || day > to {
			continue
		}
		switch e.Kind {
		case models.LoyaltyKindEarn:
			rep.BonusEarned += e.Delta
		case models.LoyaltyKindSpend:
			rep.BonusSpent -= e.Delta
		}
	}
	rep.Prep = l.cafePrepStatsLocked(from, to)
	l.mu.RUnlock()

	l.callMu.Lock()
	for _, c := range l.qrCalls {
		day := c.Created.In(tashkentZone).Format("2006-01-02")
		if c.ShopID != DefaultShop || day < from || day > to {
			continue
		}
		switch c.Call.Kind {
		case "waiter":
			rep.WaiterCalls++
		case "bill":
			rep.BillCalls++
		}
	}
	l.callMu.Unlock()
	return rep, nil
}

// CafeDishReport implements CafeReportStore (same rules as the PostgreSQL version).
func (l *LocalStore) CafeDishReport(_ context.Context, query, from, to, today string) ([]models.CafeDishReport, error) {
	query = strings.TrimSpace(query)
	if query == "" {
		return nil, nil
	}
	l.mu.RLock()
	defer l.mu.RUnlock()
	names := map[string]string{}
	for _, p := range l.data.Products {
		if p.IsActive {
			names[p.ID] = p.Name
		}
	}
	ids := models.RankDishMatches(query, names)
	if len(ids) == 0 {
		return nil, nil
	}
	want := map[string]bool{}
	for _, id := range ids {
		want[id] = true
	}
	sums := map[string]map[string]models.CafeDishDay{}
	add := func(day string, sale models.SaleRecord) {
		for _, it := range sale.Items {
			if !want[it.ProductID] {
				continue
			}
			qty := it.BaseQty
			if sale.IsRefund && qty > 0 {
				qty = -qty
			}
			if sums[it.ProductID] == nil {
				sums[it.ProductID] = map[string]models.CafeDishDay{}
			}
			d := sums[it.ProductID][day]
			d.Qty += qty
			d.RevenueUZS += it.LineTotal
			sums[it.ProductID][day] = d
		}
	}
	l.forKeptCafeOrdersLocked(func(sale models.SaleRecord) bool {
		return sale.Cafe.OrderDay >= from && sale.Cafe.OrderDay <= to
	}, func(sale models.SaleRecord, _, _ int64, refunds []models.SaleRecord) {
		add(sale.Cafe.OrderDay, sale)
		for _, rs := range refunds {
			add(sale.Cafe.OrderDay, rs)
		}
	})
	var features json.RawMessage
	if l.data.ShopFeatures != nil {
		features = l.data.ShopFeatures.Features
	}
	out := make([]models.CafeDishReport, 0, len(ids))
	for _, id := range ids {
		p := l.data.Products[id]
		var stop json.RawMessage
		if c, ok := l.data.CafeConfig[cafeConfigKey(models.CafeConfigStop, id)]; ok && !c.Deleted() {
			stop = c.Data
		}
		out = append(out, buildDishReport(id, p.Name, models.NormalizeUnit(p.Unit, p.IsWeighed), p.SalePrice,
			models.DishStopActive(features, stop, today), from, to, sums[id]))
	}
	return out, nil
}

// CafeCourierStore is the read side of the Telegram courier report (/kuryer, the /kafe courier line). Implemented by
// both stores; the window is order days from..to (Asia/Tashkent, inclusive), fully refunded orders are left out.
type CafeCourierStore interface {
	CafeCourierReport(ctx context.Context, from, to string) (models.CourierReport, error)
}

var (
	_ CafeCourierStore = (*Store)(nil)
	_ CafeCourierStore = (*LocalStore)(nil)
)

// CafeCourierReport implements CafeCourierStore.
func (s *Store) CafeCourierReport(ctx context.Context, from, to string) (models.CourierReport, error) {
	if err := requireShop(ctx); err != nil {
		return models.CourierReport{}, err
	}
	rows, err := s.pool.Query(ctx, cafeKeptOrders+`
		SELECT o.delivery_courier, o.delivery_status, COALESCE(o.delivery->>'payment', 'paid'), k.delivery_fee_uzs, k.net_total
		FROM kept k
		JOIN cafe_orders o ON o.shop_id = $1 AND o.sale_id = k.sale_id
		WHERE o.delivery IS NOT NULL`,
		ShopFrom(ctx), from, to)
	if err != nil {
		return models.CourierReport{}, err
	}
	defer rows.Close()
	var orders []models.CourierOrder
	for rows.Next() {
		var o models.CourierOrder
		if err := rows.Scan(&o.Courier, &o.Status, &o.Payment, &o.FeeUZS, &o.TotalUZS); err != nil {
			return models.CourierReport{}, err
		}
		orders = append(orders, o)
	}
	if err := rows.Err(); err != nil {
		return models.CourierReport{}, err
	}
	return models.SummarizeCouriers(orders), nil
}

// CafeCourierReport implements CafeCourierStore (same rules as the PostgreSQL query).
func (l *LocalStore) CafeCourierReport(_ context.Context, from, to string) (models.CourierReport, error) {
	l.mu.RLock()
	defer l.mu.RUnlock()
	var orders []models.CourierOrder
	l.forKeptCafeOrdersLocked(func(sale models.SaleRecord) bool {
		return sale.Cafe.Delivery != nil && sale.Cafe.OrderDay >= from && sale.Cafe.OrderDay <= to
	}, func(sale models.SaleRecord, total, _ int64, _ []models.SaleRecord) {
		c := sale.Cafe
		orders = append(orders, models.CourierOrder{
			Courier: c.DeliveryCourier, Status: c.DeliveryStatus, Payment: c.Delivery.Payment,
			FeeUZS: c.Delivery.FeeUZS, TotalUZS: total,
		})
	})
	return models.SummarizeCouriers(orders), nil
}
