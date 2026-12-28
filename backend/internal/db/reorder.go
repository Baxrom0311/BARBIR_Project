package db

import (
	"context"
	"sort"
	"time"
)

// ReorderItem is one product at or below its reorder point (min_qty > 0).
type ReorderItem struct {
	ProductID    string `json:"product_id"`
	Name         string `json:"name"`
	Barcode      string `json:"barcode"`
	PackQty      int64  `json:"pack_qty"`
	StockQty     int64  `json:"stock_qty"`
	MinQty       int64  `json:"min_qty"`
	MaxQty       int64  `json:"max_qty"`
	SuggestedQty int64  `json:"suggested_qty"` // base units to order (rounded up to whole packs when pack_qty > 1)
}

// ForecastItem is one product's sales velocity over the window. DaysLeft is nil when nothing was sold.
type ForecastItem struct {
	ProductID string   `json:"product_id"`
	Name      string   `json:"name"`
	Barcode   string   `json:"barcode"`
	StockQty  int64    `json:"stock_qty"`
	SoldQty   int64    `json:"sold_qty"`
	AvgDaily  float64  `json:"avg_daily"`
	DaysLeft  *float64 `json:"days_left"`
}

// ReorderStore serves GET /api/v1/reports/reorder and /forecast and the Telegram digest. PostgreSQL only.
type ReorderStore interface {
	ReorderCandidates(ctx context.Context) ([]ReorderItem, error)
	SalesVelocity(ctx context.Context, days int, now time.Time) ([]ForecastItem, error)
	DeadStockCount(ctx context.Context, days int, now time.Time) (int, error)
}

// SuggestOrderQty is how many base units to order for a product at stock with the given thresholds. The target
// level is max when it is above min, else twice min; the result is rounded UP to whole packs when packQty > 1.
// 0 = nothing to order (min unset or stock already above the target).
func SuggestOrderQty(stock, minQty, maxQty, packQty int64) int64 {
	if minQty <= 0 {
		return 0
	}
	target := maxQty
	if target <= minQty {
		target = minQty * 2
	}
	need := target - stock
	if need <= 0 {
		return 0
	}
	if packQty > 1 {
		need = (need + packQty - 1) / packQty * packQty
	}
	return need
}

// ForecastDaysLeft is stock divided by the average daily sales (sold over days), one decimal. nil when nothing
// was sold or days is not positive; 0 when stock is already empty or negative.
func ForecastDaysLeft(stock, sold int64, days int) *float64 {
	if sold <= 0 || days <= 0 {
		return nil
	}
	v := 0.0
	if stock > 0 {
		avg := float64(sold) / float64(days)
		v = float64(int64(float64(stock)/avg*10+0.5)) / 10
	}
	return &v
}

// SortForecast puts the products that run out first on top: known days_left ascending, then those without
// sales by name.
func SortForecast(items []ForecastItem) {
	sort.SliceStable(items, func(i, j int) bool {
		a, b := items[i].DaysLeft, items[j].DaysLeft
		switch {
		case a != nil && b != nil:
			if *a != *b {
				return *a < *b
			}
			return items[i].Name < items[j].Name
		case a != nil:
			return true
		case b != nil:
			return false
		}
		return items[i].Name < items[j].Name
	})
}

// ReorderCandidates lists active products with min_qty > 0 and stock_qty <= min_qty, emptiest first.
func (s *Store) ReorderCandidates(ctx context.Context) ([]ReorderItem, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	rows, err := s.pool.Query(ctx, `
		SELECT id, name, barcode, pack_qty, stock_qty, min_qty, max_qty
		FROM products
		WHERE shop_id = $1 AND is_active = TRUE AND min_qty > 0 AND stock_qty <= min_qty
		ORDER BY stock_qty - min_qty ASC, name ASC
		LIMIT 2000`, ShopFrom(ctx))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := make([]ReorderItem, 0, 32)
	for rows.Next() {
		var it ReorderItem
		if err := rows.Scan(&it.ProductID, &it.Name, &it.Barcode, &it.PackQty, &it.StockQty, &it.MinQty, &it.MaxQty); err != nil {
			return nil, err
		}
		it.SuggestedQty = SuggestOrderQty(it.StockQty, it.MinQty, it.MaxQty, it.PackQty)
		out = append(out, it)
	}
	return out, rows.Err()
}

// SalesVelocity returns every active product with its net quantity sold over the last days (refunds subtract).
func (s *Store) SalesVelocity(ctx context.Context, days int, now time.Time) ([]ForecastItem, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	since := now.Add(-time.Duration(days) * 24 * time.Hour)
	rows, err := s.pool.Query(ctx, `
		SELECT p.id, p.name, p.barcode, p.stock_qty, COALESCE(x.sold, 0)
		FROM products p
		LEFT JOIN (
			SELECT si.product_id,
			       SUM(CASE WHEN s.is_refund AND si.base_qty > 0 THEN -si.base_qty ELSE si.base_qty END)::bigint AS sold
			FROM sales s
			JOIN sale_items si ON si.shop_id = s.shop_id AND si.sale_id = s.id
			WHERE s.shop_id = $1 AND s.created_ts >= $2
			GROUP BY si.product_id
		) x ON x.product_id = p.id
		WHERE p.shop_id = $1 AND p.is_active = TRUE
		ORDER BY p.name ASC
		LIMIT 5000`, ShopFrom(ctx), since)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := make([]ForecastItem, 0, 64)
	for rows.Next() {
		var it ForecastItem
		if err := rows.Scan(&it.ProductID, &it.Name, &it.Barcode, &it.StockQty, &it.SoldQty); err != nil {
			return nil, err
		}
		if it.SoldQty > 0 {
			it.AvgDaily = float64(it.SoldQty) / float64(days)
		}
		it.DaysLeft = ForecastDaysLeft(it.StockQty, it.SoldQty, days)
		out = append(out, it)
	}
	return out, rows.Err()
}

// DeadStockCount counts active products with stock but no sale in the last days.
func (s *Store) DeadStockCount(ctx context.Context, days int, now time.Time) (int, error) {
	if err := requireShop(ctx); err != nil {
		return 0, err
	}
	since := now.Add(-time.Duration(days) * 24 * time.Hour)
	var n int
	err := s.pool.QueryRow(ctx, `
		SELECT COUNT(*) FROM products p
		WHERE p.shop_id = $1 AND p.is_active = TRUE AND p.stock_qty > 0
		  AND NOT EXISTS (
			SELECT 1 FROM sales s JOIN sale_items si ON si.shop_id = s.shop_id AND si.sale_id = s.id
			WHERE s.shop_id = p.shop_id AND si.product_id = p.id AND s.created_ts >= $2
			  AND NOT s.is_refund AND si.base_qty > 0)`, ShopFrom(ctx), since).Scan(&n)
	return n, err
}
