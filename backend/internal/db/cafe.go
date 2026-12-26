package db

import (
	"context"
	"encoding/json"
	"errors"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5"
)

// CafeStore is the cafe / fast-food read side, implemented by both stores (PostgreSQL and the JSON file).
// Writes go through sync events: the "cafe" object of a sale, and the cafe_features event.
type CafeStore interface {
	// CafeStatsToday counts today's (Asia/Tashkent order_day) non-refund cafe orders of the caller's shop.
	CafeStatsToday(ctx context.Context) (models.CafeStats, error)
	// CafeStatsForShift counts the non-refund cafe orders whose sale belongs to the shift.
	CafeStatsForShift(ctx context.Context, shiftID string) (models.CafeStats, error)
	// CafeStatsRange is the cafe analytics of the order days from..to (YYYY-MM-DD, inclusive; see cafe_stats.go).
	CafeStatsRange(ctx context.Context, from, to string) (models.CafePeriodStats, error)
	// GetShopFeatures returns the stored feature profile; never set = features {} and updated_at "".
	GetShopFeatures(ctx context.Context) (models.ShopFeatures, error)
}

var (
	_ CafeStore = (*Store)(nil)
	_ CafeStore = (*LocalStore)(nil)
)

func todayTashkent() string {
	return time.Now().In(tashkentZone).Format("2006-01-02")
}

// insertCafeOrder stores the (already normalized) order of a just inserted sale, inside the sale's transaction.
// Idempotent: an order id (or sale id) already present is left alone and its lines are not written again.
func insertCafeOrder(ctx context.Context, tx pgx.Tx, shop string, o *models.CafeOrder) error {
	tag, err := tx.Exec(ctx, `
		INSERT INTO cafe_orders (shop_id, id, sale_id, order_no, order_day, order_type, table_label, note,
			service_charge_uzs, kitchen_status, created_at)
		VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)
		ON CONFLICT DO NOTHING
	`, shop, o.ID, o.SaleID, o.OrderNo, o.OrderDay, o.OrderType, o.TableLabel, o.Note,
		o.ServiceChargeUZS, o.KitchenStatus, o.CreatedAt)
	if err != nil {
		return err
	}
	if tag.RowsAffected() != 1 {
		return nil
	}
	for i, ln := range o.Lines {
		if _, err := tx.Exec(ctx, `
			INSERT INTO cafe_order_lines (shop_id, order_id, line_no, product_id, name, qty, note, to_kitchen)
			VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
			ON CONFLICT DO NOTHING
		`, shop, o.ID, i+1, ln.ProductID, ln.Name, ln.Qty, ln.Note, ln.ToKitchen); err != nil {
			return err
		}
	}
	return nil
}

// putShopFeatures stores a validated feature profile (last write wins).
func putShopFeatures(ctx context.Context, tx pgx.Tx, shop string, features json.RawMessage, updatedAt string) error {
	if updatedAt == "" {
		updatedAt = utcNowISO()
	}
	_, err := tx.Exec(ctx, `
		INSERT INTO shop_features (shop_id, features, updated_at) VALUES ($1, $2::jsonb, $3)
		ON CONFLICT (shop_id) DO UPDATE SET features = EXCLUDED.features, updated_at = EXCLUDED.updated_at
	`, shop, string(features), updatedAt)
	return err
}

const cafeStatsSelect = `
	SELECT COUNT(*),
		COUNT(*) FILTER (WHERE o.order_type = 'dine_in'),
		COUNT(*) FILTER (WHERE o.order_type = 'takeaway'),
		COUNT(*) FILTER (WHERE o.order_type = 'delivery'),
		COALESCE(SUM(o.service_charge_uzs), 0),
		COALESCE(SUM(s.total_uzs), 0)
	FROM cafe_orders o JOIN sales s ON s.shop_id = o.shop_id AND s.id = o.sale_id
	WHERE o.shop_id = $1 AND NOT s.is_refund AND `

func (s *Store) cafeStats(ctx context.Context, cond string, arg string) (models.CafeStats, error) {
	var st models.CafeStats
	err := s.pool.QueryRow(ctx, cafeStatsSelect+cond, ShopFrom(ctx), arg).Scan(
		&st.Orders, &st.DineIn, &st.Takeaway, &st.Delivery, &st.ServiceChargeUZS, &st.RevenueUZS)
	return st, err
}

// CafeStatsToday implements CafeStore.
func (s *Store) CafeStatsToday(ctx context.Context) (models.CafeStats, error) {
	return s.cafeStats(ctx, `o.order_day = $2`, todayTashkent())
}

// CafeStatsForShift implements CafeStore.
func (s *Store) CafeStatsForShift(ctx context.Context, shiftID string) (models.CafeStats, error) {
	return s.cafeStats(ctx, `s.shift_id = $2`, shiftID)
}

// GetShopFeatures implements CafeStore.
func (s *Store) GetShopFeatures(ctx context.Context) (models.ShopFeatures, error) {
	var raw, updated string
	err := s.pool.QueryRow(ctx, `SELECT features::text, updated_at FROM shop_features WHERE shop_id = $1`, ShopFrom(ctx)).Scan(&raw, &updated)
	if errors.Is(err, pgx.ErrNoRows) {
		return models.ShopFeatures{Features: json.RawMessage(`{}`)}, nil
	}
	if err != nil {
		return models.ShopFeatures{}, err
	}
	return models.ShopFeatures{Features: json.RawMessage(raw), UpdatedAt: updated}, nil
}

func (l *LocalStore) cafeStats(match func(models.SaleRecord) bool) models.CafeStats {
	l.mu.RLock()
	defer l.mu.RUnlock()
	var st models.CafeStats
	for _, sale := range l.data.Sales {
		if sale.Cafe == nil || sale.IsRefund || !match(sale) {
			continue
		}
		st.Add(sale.Cafe.OrderType, sale.Cafe.ServiceChargeUZS, sale.TotalUZS)
	}
	return st
}

// CafeStatsToday implements CafeStore.
func (l *LocalStore) CafeStatsToday(_ context.Context) (models.CafeStats, error) {
	day := todayTashkent()
	return l.cafeStats(func(s models.SaleRecord) bool { return s.Cafe.OrderDay == day }), nil
}

// CafeStatsForShift implements CafeStore.
func (l *LocalStore) CafeStatsForShift(_ context.Context, shiftID string) (models.CafeStats, error) {
	return l.cafeStats(func(s models.SaleRecord) bool { return s.ShiftID == shiftID }), nil
}

// GetShopFeatures implements CafeStore.
func (l *LocalStore) GetShopFeatures(_ context.Context) (models.ShopFeatures, error) {
	l.mu.RLock()
	defer l.mu.RUnlock()
	if l.data.ShopFeatures == nil || len(l.data.ShopFeatures.Features) == 0 {
		return models.ShopFeatures{Features: json.RawMessage(`{}`)}, nil
	}
	return *l.data.ShopFeatures, nil
}
