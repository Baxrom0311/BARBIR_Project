package db

import (
	"context"
	_ "embed"
	"errors"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5"
)

//go:embed migrations/028_cafe_alerts.sql
var cafeAlertsSQL string

// CafeAlertStore backs the owner's Telegram "nazorat" alerts (docs/superpowers/specs/2026-12-28-cafe-alerts.md).
// PostgreSQL only: the JSON-file store does not implement it, so /nazorat answers that it needs the server database.
// Every method is scoped by the shop of the context.
type CafeAlertStore interface {
	// GetCafeAlertSettings returns the stored settings, or models.DefaultCafeAlertSettings (off) without a row.
	GetCafeAlertSettings(ctx context.Context) (models.CafeAlertSettings, error)
	// SetCafeAlertSettings stores enabled + thresholds. enabled_at is set to now when switching from off to on and
	// kept while it stays on.
	SetCafeAlertSettings(ctx context.Context, s models.CafeAlertSettings, now time.Time) (models.CafeAlertSettings, error)
	// CafeAlertFacts lists the candidate rows of one check.
	CafeAlertFacts(ctx context.Context, q models.CafeAlertQuery) (models.CafeAlertFacts, error)
	// CafeAlertsSent returns the subset of keys already claimed.
	CafeAlertsSent(ctx context.Context, keys []string) (map[string]bool, error)
	// ClaimCafeAlerts records keys as sent and returns the ones that were not claimed before (each key alerts once).
	ClaimCafeAlerts(ctx context.Context, keys []string, now time.Time) ([]string, error)
	// PruneCafeAlerts deletes dedupe keys sent before cutoff (all shops).
	PruneCafeAlerts(ctx context.Context, cutoff time.Time) error
}

var _ CafeAlertStore = (*Store)(nil)

// cafeAlertRowLimit bounds every candidate list of one check.
const cafeAlertRowLimit = 200

// GetCafeAlertSettings implements CafeAlertStore.
func (s *Store) GetCafeAlertSettings(ctx context.Context) (models.CafeAlertSettings, error) {
	if err := requireShop(ctx); err != nil {
		return models.CafeAlertSettings{}, err
	}
	var enabled bool
	var enabledAt *time.Time
	var raw string
	err := s.pool.QueryRow(ctx, `SELECT enabled, enabled_at, config::text FROM cafe_alert_settings WHERE shop_id = $1`,
		ShopFrom(ctx)).Scan(&enabled, &enabledAt, &raw)
	if errors.Is(err, pgx.ErrNoRows) {
		return models.DefaultCafeAlertSettings(), nil
	}
	if err != nil {
		return models.DefaultCafeAlertSettings(), err
	}
	out := models.ParseCafeAlertConfig([]byte(raw))
	out.Enabled = enabled
	if enabledAt != nil {
		out.EnabledAt = enabledAt.UTC()
	}
	return out, nil
}

// SetCafeAlertSettings implements CafeAlertStore.
func (s *Store) SetCafeAlertSettings(ctx context.Context, in models.CafeAlertSettings, now time.Time) (models.CafeAlertSettings, error) {
	if err := requireShop(ctx); err != nil {
		return models.CafeAlertSettings{}, err
	}
	in = in.Clamped()
	var enabledAt *time.Time
	if in.Enabled {
		t := now.UTC()
		enabledAt = &t
	}
	if _, err := s.pool.Exec(ctx, `
		INSERT INTO cafe_alert_settings (shop_id, enabled, enabled_at, config, updated_at)
		VALUES ($1, $2, $3, $4::jsonb, $5)
		ON CONFLICT (shop_id) DO UPDATE SET
			enabled = EXCLUDED.enabled,
			enabled_at = CASE
				WHEN NOT EXCLUDED.enabled THEN NULL
				WHEN cafe_alert_settings.enabled AND cafe_alert_settings.enabled_at IS NOT NULL THEN cafe_alert_settings.enabled_at
				ELSE EXCLUDED.enabled_at END,
			config = EXCLUDED.config,
			updated_at = EXCLUDED.updated_at`,
		ShopFrom(ctx), in.Enabled, enabledAt, string(in.ConfigJSON()), now.UTC()); err != nil {
		return in, err
	}
	return s.GetCafeAlertSettings(ctx)
}

// CafeAlertsSent implements CafeAlertStore.
func (s *Store) CafeAlertsSent(ctx context.Context, keys []string) (map[string]bool, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	out := map[string]bool{}
	if len(keys) == 0 {
		return out, nil
	}
	rows, err := s.pool.Query(ctx, `SELECT key FROM cafe_alerts_sent WHERE shop_id = $1 AND key = ANY($2)`, ShopFrom(ctx), keys)
	if err != nil {
		return out, err
	}
	defer rows.Close()
	for rows.Next() {
		var k string
		if err := rows.Scan(&k); err != nil {
			return out, err
		}
		out[k] = true
	}
	return out, rows.Err()
}

// ClaimCafeAlerts implements CafeAlertStore.
func (s *Store) ClaimCafeAlerts(ctx context.Context, keys []string, now time.Time) ([]string, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	if len(keys) == 0 {
		return nil, nil
	}
	rows, err := s.pool.Query(ctx, `
		INSERT INTO cafe_alerts_sent (shop_id, key, sent_at)
		SELECT $1, k, $3 FROM unnest($2::text[]) AS k
		ON CONFLICT DO NOTHING
		RETURNING key`, ShopFrom(ctx), keys, now.UTC())
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []string
	for rows.Next() {
		var k string
		if err := rows.Scan(&k); err != nil {
			return out, err
		}
		out = append(out, k)
	}
	return out, rows.Err()
}

// PruneCafeAlerts implements CafeAlertStore.
func (s *Store) PruneCafeAlerts(ctx context.Context, cutoff time.Time) error {
	ctx = WithRLSBypass(ctx) // RLS: janitor over every shop
	_, err := s.pool.Exec(ctx, `DELETE FROM cafe_alerts_sent WHERE sent_at < $1`, cutoff.UTC())
	return err
}

// CafeAlertFacts implements CafeAlertStore.
func (s *Store) CafeAlertFacts(ctx context.Context, q models.CafeAlertQuery) (models.CafeAlertFacts, error) {
	if err := requireShop(ctx); err != nil {
		return models.CafeAlertFacts{}, err
	}
	var f models.CafeAlertFacts
	shop := ShopFrom(ctx)
	var err error
	if q.Refunds {
		if f.Refunds, err = s.alertRefunds(ctx, shop, q.Since); err != nil {
			return f, err
		}
	}
	if q.Shifts {
		if f.Shifts, err = s.alertShiftRefunds(ctx, shop, q.Since); err != nil {
			return f, err
		}
	}
	if q.LateFactor > 0 {
		if f.Late, err = s.alertLateTickets(ctx, shop, q.Since, q.LateFactor); err != nil {
			return f, err
		}
	}
	if q.Calls {
		if f.Calls, err = s.alertCalls(ctx, shop, q.CallsSince, q.CallsBefore); err != nil {
			return f, err
		}
	}
	if q.COD {
		if f.COD, err = s.alertCOD(ctx, shop, q.CODSince, q.CODBefore); err != nil {
			return f, err
		}
	}
	if q.DiscountMinUZS > 0 {
		if f.Discounts, err = s.alertDiscounts(ctx, shop, q.Since, q.DiscountMinUZS); err != nil {
			return f, err
		}
	}
	return f, nil
}

// alertRefunds: refund sales created since, with the cafe order they reverse. "Sent to the kitchen" = the kitchen
// ticket was printed, or a kitchen screen ticket of that sale reached ready (cafe_prep_times).
func (s *Store) alertRefunds(ctx context.Context, shop string, since time.Time) ([]models.AlertRefund, error) {
	rows, err := s.pool.Query(ctx, `
		SELECT r.id, r.shift_id, r.cashier_name, r.receipt_number, ABS(r.total_uzs), r.created_ts,
			o.id IS NOT NULL, COALESCE(o.order_no, 0), COALESCE(o.table_label, ''),
			COALESCE(o.kitchen_status = 'printed', FALSE) OR (o.id IS NOT NULL AND EXISTS (
				SELECT 1 FROM cafe_prep_times p WHERE p.shop_id = r.shop_id AND p.sale_id = o.sale_id)),
			COALESCE(s.total_uzs, 0),
			COALESCE((SELECT ABS(SUM(x.total_uzs)) FROM sales x
				WHERE x.shop_id = r.shop_id AND x.is_refund AND x.refund_of_sale_id = s.id), 0)::bigint
		FROM sales r
		LEFT JOIN sales s ON s.shop_id = r.shop_id AND s.id = r.refund_of_sale_id AND NOT s.is_refund
		LEFT JOIN cafe_orders o ON o.shop_id = r.shop_id AND o.sale_id = s.id
		WHERE r.shop_id = $1 AND r.is_refund AND r.created_ts >= $2
		ORDER BY r.created_ts, r.id
		LIMIT $3`, shop, since.UTC(), cafeAlertRowLimit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []models.AlertRefund
	for rows.Next() {
		var r models.AlertRefund
		var created *time.Time
		if err := rows.Scan(&r.SaleID, &r.ShiftID, &r.Cashier, &r.ReceiptNo, &r.AmountUZS, &created,
			&r.HasOrder, &r.OrderNo, &r.TableLabel, &r.KitchenSent, &r.OrderUZS, &r.RefundedUZS); err != nil {
			return out, err
		}
		if created != nil {
			r.CreatedAt = created.UTC()
		}
		out = append(out, r)
	}
	return out, rows.Err()
}

// alertShiftRefunds: per (shift, cashier) refunds and sales of every shift that had a refund since.
func (s *Store) alertShiftRefunds(ctx context.Context, shop string, since time.Time) ([]models.AlertShiftRefunds, error) {
	rows, err := s.pool.Query(ctx, `
		SELECT shift_id, cashier_name,
			COUNT(*) FILTER (WHERE is_refund), COUNT(*) FILTER (WHERE NOT is_refund),
			COALESCE(ABS(SUM(total_uzs) FILTER (WHERE is_refund)), 0)::bigint
		FROM sales
		WHERE shop_id = $1 AND shift_id <> '' AND shift_id IN (
			SELECT DISTINCT shift_id FROM sales WHERE shop_id = $1 AND is_refund AND created_ts >= $2 AND shift_id <> '')
		GROUP BY shift_id, cashier_name
		HAVING COUNT(*) FILTER (WHERE is_refund) > 0
		ORDER BY shift_id, cashier_name
		LIMIT $3`, shop, since.UTC(), cafeAlertRowLimit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []models.AlertShiftRefunds
	for rows.Next() {
		var r models.AlertShiftRefunds
		if err := rows.Scan(&r.ShiftID, &r.Cashier, &r.Refunds, &r.Sales, &r.RefundsUZS); err != nil {
			return out, err
		}
		out = append(out, r)
	}
	return out, rows.Err()
}

// alertLateTickets: kitchen screen tickets ready since, with prep_sec > factor × late_after_sec.
func (s *Store) alertLateTickets(ctx context.Context, shop string, since time.Time, factor int64) ([]models.AlertLateTicket, error) {
	rows, err := s.pool.Query(ctx, `
		SELECT id, order_no, station, prep_sec, late_after_sec, ready_at
		FROM cafe_prep_times
		WHERE shop_id = $1 AND ready_at >= $2 AND late_after_sec > 0 AND prep_sec > $3 * late_after_sec
		ORDER BY ready_at, id
		LIMIT $4`, shop, since.UTC(), factor, cafeAlertRowLimit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []models.AlertLateTicket
	for rows.Next() {
		var r models.AlertLateTicket
		if err := rows.Scan(&r.ID, &r.OrderNo, &r.Station, &r.PrepSec, &r.LateAfterSec, &r.ReadyAt); err != nil {
			return out, err
		}
		r.ReadyAt = r.ReadyAt.UTC()
		out = append(out, r)
	}
	return out, rows.Err()
}

// alertCalls: guest calls created in [since, before] and still not acknowledged.
func (s *Store) alertCalls(ctx context.Context, shop string, since, before time.Time) ([]models.AlertCall, error) {
	rows, err := s.pool.Query(ctx, `
		SELECT id, table_label, kind, created_at
		FROM qr_calls
		WHERE shop_id = $1 AND acked_at IS NULL AND created_at >= $2 AND created_at <= $3
		ORDER BY created_at, id
		LIMIT $4`, shop, since.UTC(), before.UTC(), cafeAlertRowLimit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []models.AlertCall
	for rows.Next() {
		var r models.AlertCall
		if err := rows.Scan(&r.ID, &r.TableLabel, &r.Kind, &r.CreatedAt); err != nil {
			return out, err
		}
		r.CreatedAt = r.CreatedAt.UTC()
		out = append(out, r)
	}
	return out, rows.Err()
}

// alertCOD: cash-on-delivery orders whose courier left (last delivery status on_way) in [since, before]; the total is
// net of linked refunds (a fully refunded order is left out).
func (s *Store) alertCOD(ctx context.Context, shop string, since, before time.Time) ([]models.AlertCOD, error) {
	rows, err := s.pool.Query(ctx, `
		WITH c AS (
			SELECT o.id, o.order_no, o.delivery_courier,
				s.total_uzs + COALESCE((SELECT SUM(x.total_uzs) FROM sales x
					WHERE x.shop_id = o.shop_id AND x.is_refund AND x.refund_of_sale_id = s.id), 0) AS net,
				COALESCE(o.delivery_status_at, baribiz_safe_ts(o.created_at)) AS since_ts
			FROM cafe_orders o
			JOIN sales s ON s.shop_id = o.shop_id AND s.id = o.sale_id AND NOT s.is_refund
			WHERE o.shop_id = $1 AND o.delivery IS NOT NULL AND o.delivery->>'payment' = 'cod'
				AND o.delivery_status = 'on_way'
		)
		SELECT id, order_no, delivery_courier, net::bigint, since_ts
		FROM c
		WHERE since_ts IS NOT NULL AND since_ts >= $2 AND since_ts <= $3 AND net > 0
		ORDER BY since_ts, id
		LIMIT $4`, shop, since.UTC(), before.UTC(), cafeAlertRowLimit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []models.AlertCOD
	for rows.Next() {
		var r models.AlertCOD
		if err := rows.Scan(&r.OrderID, &r.OrderNo, &r.Courier, &r.TotalUZS, &r.Since); err != nil {
			return out, err
		}
		r.Since = r.Since.UTC()
		out = append(out, r)
	}
	return out, rows.Err()
}

// alertDiscounts: sales created since with discount_uzs >= min; BonusUZS is the loyalty spend of that sale (part of
// discount_uzs).
func (s *Store) alertDiscounts(ctx context.Context, shop string, since time.Time, min int64) ([]models.AlertDiscount, error) {
	rows, err := s.pool.Query(ctx, `
		SELECT s.id, s.cashier_name, s.receipt_number, COALESCE(o.order_no, 0), s.subtotal_uzs, s.discount_uzs,
			COALESCE((SELECT -SUM(l.delta) FROM loyalty_entries l
				WHERE l.shop_id = s.shop_id AND l.sale_id = s.id AND l.kind = 'spend'), 0)::bigint,
			s.created_ts
		FROM sales s
		LEFT JOIN cafe_orders o ON o.shop_id = s.shop_id AND o.sale_id = s.id
		WHERE s.shop_id = $1 AND NOT s.is_refund AND s.created_ts >= $2 AND s.discount_uzs >= $3
		ORDER BY s.created_ts, s.id
		LIMIT $4`, shop, since.UTC(), min, cafeAlertRowLimit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []models.AlertDiscount
	for rows.Next() {
		var r models.AlertDiscount
		var created *time.Time
		if err := rows.Scan(&r.SaleID, &r.Cashier, &r.ReceiptNo, &r.OrderNo, &r.SubtotalUZS, &r.DiscountUZS, &r.BonusUZS, &created); err != nil {
			return out, err
		}
		if created != nil {
			r.CreatedAt = created.UTC()
		}
		out = append(out, r)
	}
	return out, rows.Err()
}
