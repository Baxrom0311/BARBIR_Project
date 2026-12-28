package db

import (
	"context"
	"crypto/md5"
	"encoding/hex"
	"fmt"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"

	"github.com/Vafoyev/baribr-backend/internal/analytics"
)

// AnalyticsStore feeds the analytics engine. Only PostgreSQL implements it (the JSON store answers 501).
// Every method is scoped to the shop carried by ctx.
type AnalyticsStore interface {
	// AnalyticsSeries aggregates, in SQL, every active product's sales (per day), intakes, write-offs, adjustments
	// and audit corrections for the window ending now, plus the cached shelf-life class.
	AnalyticsSeries(ctx context.Context, window int, now time.Time) ([]analytics.Series, error)
	// UnclassifiedProducts lists active products without a (current-name) class, stocked and recently active first.
	UnclassifiedProducts(ctx context.Context, limit int) ([]UnclassifiedProduct, error)
	// SaveProductClasses upserts classifications (class must be a valid shelf-life class).
	SaveProductClasses(ctx context.Context, rows []ProductClass) error
	// AITextCallsUsed / AIRecordTextCall are the separate monthly counter of AI text calls (ai_text_calls).
	AITextCallsUsed(ctx context.Context, m time.Time) (int, error)
	AIRecordTextCall(ctx context.Context, m time.Time, promptTokens, completionTokens int64) (int, error)
}

// UnclassifiedProduct is a product whose NAME still has to be classified.
type UnclassifiedProduct struct {
	ID   string
	Name string
}

// ProductClass is one cache row of product_class.
type ProductClass struct {
	ProductID string
	Name      string // the name that was classified (hashed for the cache key)
	Class     string
	Category  string
	Source    string // ai | keyword | manual
}

// NameHash is the cache key part that detects renames: md5(lower(trim(name))), identical to the SQL expression.
func NameHash(name string) string {
	h := md5.Sum([]byte(strings.ToLower(strings.TrimSpace(name))))
	return hex.EncodeToString(h[:])
}

const (
	intakeLookbackDays   = 400 // FIFO age of the remaining stock (long shelf-life classes)
	lastSaleLookbackDays = 800
)

// dayExpr turns a TEXT created_at into the shop-time day index (days since 1970-01-01). Malformed values become
// NULL (baribiz_safe_ts) and are skipped, so one bad client row never breaks a shop's analytics.
func dayExpr(col string) string {
	return `((baribiz_safe_ts(` + col + `) AT TIME ZONE 'Asia/Tashkent')::date - DATE '1970-01-01')`
}

func isoLowerBound(day int) string {
	return analytics.DayTime(day).UTC().Format(time.RFC3339)
}

func (s *Store) AnalyticsSeries(ctx context.Context, window int, now time.Time) ([]analytics.Series, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	shop := ShopFrom(ctx)
	today := analytics.DayOf(now)
	start := today - window
	// created_at is TEXT: a text lower bound (2 days of slack for non-UTC offsets) keeps the shop/time indexes
	// usable; the exact day filter is applied on the parsed value.
	lower := isoLowerBound(start - 2)

	// 1. products (+ cached class)
	rows, err := s.pool.Query(ctx, `
		SELECT p.id, p.name, COALESCE(NULLIF(pc.category, ''), p.category), p.is_weighed, p.pack_qty, p.cost_price,
		       p.sale_price, p.stock_qty, COALESCE(`+dayExpr("p.created_at")+`, 0), COALESCE(pc.class, ''), COALESCE(pc.source, '')
		FROM products p
		LEFT JOIN product_class pc ON pc.shop_id = p.shop_id AND pc.product_id = p.id
		     AND pc.name_hash = md5(lower(btrim(p.name)))
		WHERE p.shop_id = $1 AND p.is_active = TRUE
		ORDER BY p.id`, shop)
	if err != nil {
		return nil, fmt.Errorf("analytics products: %w", err)
	}
	var out []analytics.Series
	byID := map[string]int{}
	for rows.Next() {
		var x analytics.Series
		var created int
		if err := rows.Scan(&x.ProductID, &x.Name, &x.Category, &x.IsWeighed, &x.PackQty, &x.CostPrice, &x.SalePrice, &x.Stock, &created, &x.ShelfClass, &x.ClassSource); err != nil {
			rows.Close()
			return nil, err
		}
		x.CreatedDay = created
		byID[x.ProductID] = len(out)
		out = append(out, x)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return nil, err
	}
	if len(out) == 0 {
		return out, nil
	}
	ser := func(id string) *analytics.Series {
		if i, ok := byID[id]; ok {
			return &out[i]
		}
		return nil
	}

	// 2. daily net sales: refunds subtract (a refund line with a positive quantity flips sign; one already stored
	// negative is kept), cost = line_total - line_profit (the unit_cost snapshot taken at the moment of sale).
	rows, err = s.pool.Query(ctx, `
		SELECT si.product_id, x.day,
		       SUM(x.sg * si.base_qty)::bigint, SUM(x.sg * si.line_total)::bigint, SUM(x.sg * (si.line_total - si.line_profit))::bigint
		FROM sales s
		JOIN sale_items si ON si.shop_id = s.shop_id AND si.sale_id = s.id
		CROSS JOIN LATERAL (SELECT CASE WHEN s.is_refund AND si.base_qty > 0 THEN -1 ELSE 1 END AS sg,
		                           `+dayExpr("s.created_at")+` AS day) x
		WHERE s.shop_id = $1 AND s.created_at >= $2 AND x.day >= $3
		GROUP BY si.product_id, x.day`, shop, lower, start)
	if err != nil {
		return nil, fmt.Errorf("analytics sales: %w", err)
	}
	for rows.Next() {
		var id string
		var d analytics.SaleDay
		if err := rows.Scan(&id, &d.Day, &d.Qty, &d.Revenue, &d.Cost); err != nil {
			rows.Close()
			return nil, err
		}
		if p := ser(id); p != nil {
			p.Sales = append(p.Sales, d)
		}
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return nil, err
	}

	// 3. last sale ever (non-refund), bounded lookback
	rows, err = s.pool.Query(ctx, `
		SELECT si.product_id, MAX(baribiz_safe_ts(s.created_at))
		FROM sales s JOIN sale_items si ON si.shop_id = s.shop_id AND si.sale_id = s.id
		WHERE s.shop_id = $1 AND s.created_at >= $2 AND NOT s.is_refund AND si.base_qty > 0
		GROUP BY si.product_id`, shop, isoLowerBound(today-lastSaleLookbackDays))
	if err != nil {
		return nil, fmt.Errorf("analytics last sale: %w", err)
	}
	for rows.Next() {
		var id string
		var t *time.Time
		if err := rows.Scan(&id, &t); err != nil {
			rows.Close()
			return nil, err
		}
		if p := ser(id); p != nil && t != nil {
			p.HasLastSale, p.LastSaleDay = true, analytics.DayOf(*t)
		}
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return nil, err
	}

	// 4. intakes (long lookback for FIFO age)
	rows, err = s.pool.Query(ctx, `
		SELECT product_id, day, qty, cost_sum FROM (
			SELECT product_id, `+dayExpr("created_at")+` AS day, SUM(total_base_qty)::bigint AS qty, SUM(unit_cost * total_base_qty)::bigint AS cost_sum
			FROM stock_intakes WHERE shop_id = $1 AND created_at >= $2
			GROUP BY product_id, `+dayExpr("created_at")+`) t
		WHERE day IS NOT NULL`, shop, isoLowerBound(today-intakeLookbackDays))
	if err != nil {
		return nil, fmt.Errorf("analytics intakes: %w", err)
	}
	for rows.Next() {
		var id string
		var day int
		var qty, costSum int64
		if err := rows.Scan(&id, &day, &qty, &costSum); err != nil {
			rows.Close()
			return nil, err
		}
		if p := ser(id); p != nil {
			uc := int64(0)
			if qty > 0 {
				uc = costSum / qty
			}
			p.Intakes = append(p.Intakes, analytics.Intake{Day: day, Qty: qty, UnitCost: uc})
		}
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return nil, err
	}

	// 5-7. write-offs, adjustments, audit corrections inside the window (stock timeline reconstruction)
	dayQty := func(query string, sink func(p *analytics.Series, d analytics.DayQty)) error {
		r, err := s.pool.Query(ctx, query, shop, lower, start)
		if err != nil {
			return err
		}
		defer r.Close()
		for r.Next() {
			var id string
			var d analytics.DayQty
			if err := r.Scan(&id, &d.Day, &d.Qty); err != nil {
				return err
			}
			if p := ser(id); p != nil {
				sink(p, d)
			}
		}
		return r.Err()
	}
	if err := dayQty(`
		SELECT product_id, day, qty FROM (SELECT product_id, `+dayExpr("created_at")+` AS day, SUM(qty_base)::bigint AS qty
		FROM stock_writeoffs WHERE shop_id = $1 AND created_at >= $2 GROUP BY product_id, `+dayExpr("created_at")+`) t WHERE day >= $3`,
		func(p *analytics.Series, d analytics.DayQty) { p.Writeoffs = append(p.Writeoffs, d) }); err != nil {
		return nil, fmt.Errorf("analytics writeoffs: %w", err)
	}
	if err := dayQty(`
		SELECT product_id, day, qty FROM (SELECT product_id, `+dayExpr("created_at")+` AS day, SUM(delta_base)::bigint AS qty
		FROM stock_adjustments WHERE shop_id = $1 AND created_at >= $2 GROUP BY product_id, `+dayExpr("created_at")+`) t WHERE day >= $3`,
		func(p *analytics.Series, d analytics.DayQty) { p.Adjust = append(p.Adjust, d) }); err != nil {
		return nil, fmt.Errorf("analytics adjustments: %w", err)
	}
	if err := dayQty(`
		SELECT product_id, day, qty FROM (SELECT i.product_id, `+dayExpr("a.created_at")+` AS day, SUM(i.counted_qty - i.expected_qty)::bigint AS qty
		FROM inventory_audits a JOIN inventory_audit_items i ON i.shop_id = a.shop_id AND i.audit_id = a.id
		WHERE a.shop_id = $1 AND a.created_at >= $2 GROUP BY i.product_id, `+dayExpr("a.created_at")+`) t WHERE day >= $3`,
		func(p *analytics.Series, d analytics.DayQty) { p.Adjust = append(p.Adjust, d) }); err != nil {
		return nil, fmt.Errorf("analytics audits: %w", err)
	}
	return out, nil
}

func (s *Store) UnclassifiedProducts(ctx context.Context, limit int) ([]UnclassifiedProduct, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	if limit <= 0 {
		limit = 100
	}
	rows, err := s.pool.Query(ctx, `
		SELECT p.id, p.name FROM products p
		LEFT JOIN product_class pc ON pc.shop_id = p.shop_id AND pc.product_id = p.id AND pc.name_hash = md5(lower(btrim(p.name)))
		WHERE p.shop_id = $1 AND p.is_active = TRUE AND pc.product_id IS NULL AND btrim(p.name) <> ''
		ORDER BY (p.stock_qty > 0) DESC, p.updated_at DESC, p.id
		LIMIT $2`, ShopFrom(ctx), limit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []UnclassifiedProduct
	for rows.Next() {
		var u UnclassifiedProduct
		if err := rows.Scan(&u.ID, &u.Name); err != nil {
			return nil, err
		}
		out = append(out, u)
	}
	return out, rows.Err()
}

func (s *Store) SaveProductClasses(ctx context.Context, rows []ProductClass) error {
	if err := requireShop(ctx); err != nil {
		return err
	}
	if len(rows) == 0 {
		return nil
	}
	shop := ShopFrom(ctx)
	batch := &pgx.Batch{}
	for _, r := range rows {
		if !analytics.ValidShelfClass(r.Class) {
			continue
		}
		src := r.Source
		if src == "" {
			src = "ai"
		}
		batch.Queue(`
			INSERT INTO product_class (shop_id, product_id, name_hash, class, category, source, updated_at)
			SELECT $1, p.id, $3, $4, $5, $6, NOW() FROM products p WHERE p.shop_id = $1 AND p.id = $2
			ON CONFLICT (shop_id, product_id) DO UPDATE SET
				name_hash = EXCLUDED.name_hash, class = EXCLUDED.class, category = EXCLUDED.category,
				source = EXCLUDED.source, updated_at = NOW()`, shop, r.ProductID, NameHash(r.Name), r.Class, r.Category, src)
	}
	if batch.Len() == 0 {
		return nil
	}
	br := s.pool.SendBatch(ctx, batch)
	defer br.Close()
	for i := 0; i < batch.Len(); i++ {
		if _, err := br.Exec(); err != nil {
			return err
		}
	}
	return nil
}

func (s *Store) AITextCallsUsed(ctx context.Context, m time.Time) (int, error) {
	if err := requireShop(ctx); err != nil {
		return 0, err
	}
	var n int
	err := s.pool.QueryRow(ctx, `SELECT ai_text_calls FROM ai_usage WHERE shop_id = $1 AND month = $2::date`,
		ShopFrom(ctx), AIMonth(m).Format("2006-01-02")).Scan(&n)
	if err == pgx.ErrNoRows {
		return 0, nil
	}
	return n, err
}

func (s *Store) AIRecordTextCall(ctx context.Context, m time.Time, promptTokens, completionTokens int64) (int, error) {
	if err := requireShop(ctx); err != nil {
		return 0, err
	}
	var n int
	err := s.pool.QueryRow(ctx, `
		INSERT INTO ai_usage (shop_id, month, scans, ai_text_calls, prompt_tokens, completion_tokens)
		VALUES ($1, $2::date, 0, 1, $3, $4)
		ON CONFLICT (shop_id, month) DO UPDATE SET
			ai_text_calls = ai_usage.ai_text_calls + 1,
			prompt_tokens = ai_usage.prompt_tokens + EXCLUDED.prompt_tokens,
			completion_tokens = ai_usage.completion_tokens + EXCLUDED.completion_tokens
		RETURNING ai_text_calls`, ShopFrom(ctx), AIMonth(m).Format("2006-01-02"), promptTokens, completionTokens).Scan(&n)
	return n, err
}
