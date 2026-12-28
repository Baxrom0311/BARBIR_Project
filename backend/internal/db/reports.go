package db

import (
	"context"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// ReportStore serves GET /api/v1/reports/today. Only PostgreSQL implements it (the handler answers 501
// otherwise). Scoped to the shop carried by ctx.
type ReportStore interface {
	TodayReport(ctx context.Context, now time.Time) (models.TodayReport, error)
}

// TodayReport returns the exact figures of the Tashkent calendar day that contains now. It reads the typed
// sales.created_ts column (index idx_pg_s_sales_shop_ts) and the cost snapshots stored with every receipt.
// Refund receipts are subtracted: Refunds is the positive refunded total, Profit / Cash / Card / Nasiya are
// net of refunds (a refund counts negative whatever sign the kassa stored).
func (s *Store) TodayReport(ctx context.Context, now time.Time) (models.TodayReport, error) {
	if err := requireShop(ctx); err != nil {
		return models.TodayReport{}, err
	}
	local := now.In(tashkentZone)
	start := time.Date(local.Year(), local.Month(), local.Day(), 0, 0, 0, 0, tashkentZone)
	end := start.Add(24 * time.Hour)
	out := models.TodayReport{Date: start.Format("2006-01-02"), Timezone: "Asia/Tashkent", ByKassa: []models.KassaDayReport{}}
	shop := ShopFrom(ctx)

	rows, err := s.pool.Query(ctx, `
		SELECT kassa_no,
		       COUNT(*) FILTER (WHERE NOT is_refund),
		       COALESCE(SUM(total_uzs) FILTER (WHERE NOT is_refund), 0),
		       COUNT(*) FILTER (WHERE is_refund),
		       COALESCE(SUM(ABS(total_uzs)) FILTER (WHERE is_refund), 0),
		       COALESCE(SUM(CASE WHEN is_refund THEN -ABS(net_profit_uzs) ELSE net_profit_uzs END), 0),
		       COALESCE(SUM(CASE WHEN is_refund THEN -ABS(cash_uzs) ELSE cash_uzs END), 0),
		       COALESCE(SUM(CASE WHEN is_refund THEN -ABS(card_uzs) ELSE card_uzs END), 0),
		       COALESCE(SUM(CASE WHEN is_refund THEN -ABS(debt_uzs) ELSE debt_uzs END), 0)
		FROM sales
		WHERE shop_id = $1 AND created_ts >= $2 AND created_ts < $3
		GROUP BY kassa_no
		ORDER BY kassa_no
	`, shop, start, end)
	if err != nil {
		return out, err
	}
	defer rows.Close()
	for rows.Next() {
		var k models.KassaDayReport
		var refundCount int64
		if err := rows.Scan(&k.KassaNo, &k.Receipts, &k.SalesTotal, &refundCount, &k.Refunds, &k.Profit,
			&k.CashTotal, &k.CardTotal, &k.NasiyaTotal); err != nil {
			return out, err
		}
		out.Receipts += k.Receipts
		out.SalesTotal += k.SalesTotal
		out.RefundCount += refundCount
		out.Refunds += k.Refunds
		out.Profit += k.Profit
		out.CashTotal += k.CashTotal
		out.CardTotal += k.CardTotal
		out.NasiyaTotal += k.NasiyaTotal
		out.ByKassa = append(out.ByKassa, k)
	}
	if err := rows.Err(); err != nil {
		return out, err
	}
	rows.Close()
	out.NetTotal = out.SalesTotal - out.Refunds

	// Lines sold with a zero cost snapshot: their profit is overstated, the owner must fix the cost price.
	if err := s.pool.QueryRow(ctx, `
		SELECT COUNT(*)
		FROM sale_items i
		JOIN sales s ON s.shop_id = i.shop_id AND s.id = i.sale_id
		WHERE s.shop_id = $1 AND s.created_ts >= $2 AND s.created_ts < $3
		  AND NOT s.is_refund AND i.unit_cost = 0 AND i.base_qty > 0
	`, shop, start, end).Scan(&out.CostMissingLines); err != nil {
		return out, err
	}
	return out, nil
}
