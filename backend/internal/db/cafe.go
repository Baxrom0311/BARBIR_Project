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
	// CafeStatsToday counts today's (Asia/Tashkent order_day) cafe orders of the caller's shop, net of their linked
	// refunds (fully refunded orders left out, partly refunded ones at their net total; see cafe_stats.go).
	CafeStatsToday(ctx context.Context) (models.CafeStats, error)
	// CafeStatsForShift counts the cafe orders whose sale belongs to the shift, netted like CafeStatsToday.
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
	// Delivery details (delivery orders only): JSONB + the fee as a column; NULL / 0 otherwise.
	var delivery *string
	if o.Delivery != nil {
		raw, err := json.Marshal(o.Delivery)
		if err != nil {
			return err
		}
		s := string(raw)
		delivery = &s
	}
	tag, err := tx.Exec(ctx, `
		INSERT INTO cafe_orders (shop_id, id, sale_id, order_no, order_day, order_type, table_label, note,
			service_charge_uzs, kitchen_status, created_at, delivery_fee_uzs, delivery)
		VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13::jsonb)
		ON CONFLICT DO NOTHING
	`, shop, o.ID, o.SaleID, o.OrderNo, o.OrderDay, o.OrderType, o.TableLabel, o.Note,
		o.ServiceChargeUZS, o.KitchenStatus, o.CreatedAt, o.DeliveryFee(), delivery)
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

// rowQuerier is satisfied by pgx.Tx, *pgxpool.Pool and the Store's timedPool.
type rowQuerier interface {
	QueryRow(ctx context.Context, sql string, args ...any) pgx.Row
}

// stocklessEnabled reports whether the shop's stored feature profile turns on selling track_stock = false products
// without stock (models.StocklessEnabled: business_type fastfood|cafe AND sell_without_stock). No profile = shop =
// false: then every sale and refund moves stock, whatever the product's track_stock (same rule as the kassas).
// Read once per event / query, so a cafe_features event earlier in the same push is already visible.
func stocklessEnabled(ctx context.Context, q rowQuerier, shop string) (bool, error) {
	var raw string
	err := q.QueryRow(ctx, `SELECT features::text FROM shop_features WHERE shop_id = $1`, shop).Scan(&raw)
	if errors.Is(err, pgx.ErrNoRows) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	return models.StocklessEnabled(json.RawMessage(raw)), nil
}

// putShopFeatures stores a validated feature profile, last writer wins by the profile's own updated_at
// (models.FeaturesNewer: an unstamped profile from an older client always applies; equal or older ones do not).
// It reports false when the stored profile is newer (nothing changed). eventAt is the column value when the
// profile carries no updated_at.
func putShopFeatures(ctx context.Context, tx pgx.Tx, shop string, features json.RawMessage, eventAt string) (bool, error) {
	incoming := models.FeaturesUpdatedAt(features)
	var stored *string
	err := tx.QueryRow(ctx, `SELECT features->>'updated_at' FROM shop_features WHERE shop_id = $1 FOR UPDATE`, shop).Scan(&stored)
	if err != nil && !errors.Is(err, pgx.ErrNoRows) {
		return false, err
	}
	if err == nil {
		prev := ""
		if stored != nil {
			prev = *stored
		}
		if !models.FeaturesNewer(incoming, prev) {
			return false, nil
		}
	}
	updatedAt := incoming
	if updatedAt == "" {
		updatedAt = eventAt
	}
	if updatedAt == "" {
		updatedAt = utcNowISO()
	}
	_, err = tx.Exec(ctx, `
		INSERT INTO shop_features (shop_id, features, updated_at) VALUES ($1, $2::jsonb, $3)
		ON CONFLICT (shop_id) DO UPDATE SET features = EXCLUDED.features, updated_at = EXCLUDED.updated_at
	`, shop, string(features), updatedAt)
	if err != nil {
		return false, err
	}
	return true, nil
}

// putCafeConfig stores one cafe configuration entity, last writer wins by updated_at (equal timestamps: the later
// arrival applies). It reports false when a newer version is already stored (nothing changed).
func putCafeConfig(ctx context.Context, tx pgx.Tx, shop string, c models.CafeConfig) (bool, error) {
	var data *string
	if !c.Deleted() {
		s := string(c.Data)
		data = &s
	}
	tag, err := tx.Exec(ctx, `
		INSERT INTO cafe_config (shop_id, kind, key, data, updated_at) VALUES ($1, $2, $3, $4::jsonb, $5)
		ON CONFLICT (shop_id, kind, key) DO UPDATE SET data = EXCLUDED.data, updated_at = EXCLUDED.updated_at
		WHERE EXCLUDED.updated_at >= cafe_config.updated_at
	`, shop, c.Kind, c.Key, data, c.UpdatedAt)
	if err != nil {
		return false, err
	}
	return tag.RowsAffected() == 1, nil
}

// setCafeKitchenStatus applies a cafe_kitchen_status event: last writer wins per order by updated_at (an equal
// timestamp applies again, harmless). It reports false when the order is unknown or a newer status is stored.
func setCafeKitchenStatus(ctx context.Context, tx pgx.Tx, shop string, ks models.CafeKitchenStatus) (bool, error) {
	tag, err := tx.Exec(ctx, `
		UPDATE cafe_orders SET kitchen_status = $3, kitchen_status_at = $4
		WHERE shop_id = $1 AND id = $2 AND (kitchen_status_at IS NULL OR kitchen_status_at <= $4)
	`, shop, ks.OrderID, ks.KitchenStatus, ks.UpdatedAt)
	if err != nil {
		return false, err
	}
	return tag.RowsAffected() == 1, nil
}

// setCafeKitchenStatusLocked is the JSON-store twin of setCafeKitchenStatus (caller holds l.mu).
func (l *LocalStore) setCafeKitchenStatusLocked(ks models.CafeKitchenStatus) bool {
	apply := func(id string, sale models.SaleRecord) bool {
		c := sale.Cafe
		if c == nil || c.ID != ks.OrderID {
			return false
		}
		if c.KitchenStatusAt != "" {
			if prev, err := time.Parse(time.RFC3339Nano, c.KitchenStatusAt); err == nil && prev.After(ks.UpdatedAt) {
				return false
			}
		}
		cp := *c
		cp.KitchenStatus = ks.KitchenStatus
		cp.KitchenStatusAt = ks.UpdatedAt.Format(time.RFC3339Nano)
		sale.Cafe = &cp
		l.data.Sales[id] = sale
		return true
	}
	if ks.SaleID != "" {
		if sale, ok := l.data.Sales[ks.SaleID]; ok && sale.Cafe != nil && sale.Cafe.ID == ks.OrderID {
			return apply(ks.SaleID, sale)
		}
	}
	for id, sale := range l.data.Sales {
		if sale.Cafe != nil && sale.Cafe.ID == ks.OrderID {
			return apply(id, sale)
		}
	}
	return false
}

// setCafeDeliveryStatus applies a cafe_delivery_status event to the delivery order of ds.SaleID (models.
// DeliveryStatusWins). delivered_at is set when the order becomes delivered (a later cancel keeps it). It reports
// false when the order is unknown / not a delivery or the stored status wins.
func setCafeDeliveryStatus(ctx context.Context, tx pgx.Tx, shop string, ds models.CafeDeliveryStatus) (bool, error) {
	var cur, curCourier string
	var curAt *time.Time
	err := tx.QueryRow(ctx, `
		SELECT delivery_status, delivery_courier, delivery_status_at FROM cafe_orders
		WHERE shop_id = $1 AND sale_id = $2 AND delivery IS NOT NULL FOR UPDATE
	`, shop, ds.SaleID).Scan(&cur, &curCourier, &curAt)
	if errors.Is(err, pgx.ErrNoRows) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	if !models.DeliveryStatusWins(cur, curCourier, curAt, ds.Status, ds.Courier, ds.UpdatedAt) {
		return false, nil
	}
	_, err = tx.Exec(ctx, `
		UPDATE cafe_orders SET delivery_status = $3,
			delivery_courier = CASE WHEN $4 = '' THEN delivery_courier ELSE $4 END,
			delivery_status_at = $5,
			delivered_at = CASE WHEN $3 = 'delivered' THEN $5 ELSE delivered_at END
		WHERE shop_id = $1 AND sale_id = $2
	`, shop, ds.SaleID, ds.Status, ds.Courier, ds.UpdatedAt)
	if err != nil {
		return false, err
	}
	return true, nil
}

// setCafeDeliveryStatusLocked is the JSON-store twin of setCafeDeliveryStatus (caller holds l.mu).
func (l *LocalStore) setCafeDeliveryStatusLocked(ds models.CafeDeliveryStatus) bool {
	sale, ok := l.data.Sales[ds.SaleID]
	if !ok || sale.Cafe == nil || sale.Cafe.Delivery == nil {
		return false
	}
	c := sale.Cafe
	var curAt *time.Time
	if t, err := time.Parse(time.RFC3339Nano, c.DeliveryStatusAt); err == nil {
		curAt = &t
	}
	if !models.DeliveryStatusWins(c.DeliveryStatus, c.DeliveryCourier, curAt, ds.Status, ds.Courier, ds.UpdatedAt) {
		return false
	}
	cp := *c
	at := ds.UpdatedAt.Format(time.RFC3339Nano)
	cp.DeliveryStatus = ds.Status
	if ds.Courier != "" {
		cp.DeliveryCourier = ds.Courier
	}
	cp.DeliveryStatusAt = at
	if ds.Status == models.DeliveryDelivered {
		cp.DeliveredAt = at
	}
	sale.Cafe = &cp
	l.data.Sales[ds.SaleID] = sale
	return true
}

// cafeConfigKey is the LocalStore map key of one entity.
func cafeConfigKey(kind, key string) string { return kind + "\x00" + key }

// putCafeConfigLocked is the JSON-store twin of putCafeConfig (caller holds l.mu).
func (l *LocalStore) putCafeConfigLocked(c models.CafeConfig) bool {
	k := cafeConfigKey(c.Kind, c.Key)
	if old, ok := l.data.CafeConfig[k]; ok && c.Kind == models.CafeConfigQRMenu {
		merged, apply := mergeQRMenuLocked(old, c) // token rotated last wins, see putQRMenuConfig
		if !apply {
			return false
		}
		c = merged
	} else if ok && old.UpdatedAt.After(c.UpdatedAt) {
		return false
	}
	if l.data.CafeConfig == nil {
		l.data.CafeConfig = make(map[string]models.CafeConfig)
	}
	l.data.CafeConfig[k] = c
	return true
}

// cafeStats is the Telegram summary of the cafe orders matching cond ($2 = arg), net of their linked refunds
// (same rules as GET /api/v1/cafe/stats, see cafe_stats.go).
func (s *Store) cafeStats(ctx context.Context, cond string, arg string) (models.CafeStats, error) {
	if err := requireShop(ctx); err != nil {
		return models.CafeStats{}, err
	}
	var st models.CafeStats
	err := s.pool.QueryRow(ctx, cafeKeptOrdersWhere(cond)+`
		SELECT COUNT(*),
			COUNT(*) FILTER (WHERE order_type = 'dine_in'),
			COUNT(*) FILTER (WHERE order_type = 'takeaway'),
			COUNT(*) FILTER (WHERE order_type = 'delivery'),
			COALESCE(SUM(service_charge_uzs), 0)::bigint,
			COALESCE(SUM(net_total), 0)::bigint,
			COALESCE(SUM(delivery_fee_uzs), 0)::bigint
		FROM kept`, ShopFrom(ctx), arg).Scan(
		&st.Orders, &st.DineIn, &st.Takeaway, &st.Delivery, &st.ServiceChargeUZS, &st.RevenueUZS, &st.DeliveryFeeUZS)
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
	if err := requireShop(ctx); err != nil {
		return models.ShopFeatures{}, err
	}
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
	l.forKeptCafeOrdersLocked(match, func(sale models.SaleRecord, total, _ int64, _ []models.SaleRecord) {
		st.Add(sale.Cafe.OrderType, sale.Cafe.ServiceChargeUZS, total)
		st.DeliveryFeeUZS += sale.Cafe.DeliveryFee()
	})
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
