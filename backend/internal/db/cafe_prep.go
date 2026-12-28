package db

import (
	"context"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5"
)

// Kitchen preparation times (event cafe_prep_time). One row per kitchen-screen ticket; the newest ready_at wins.

// prepKeepDays: the JSON store drops preparation times older than this (the /kafe report reads at most a week).
const prepKeepDays = 92

// putCafePrepTime stores pt (insert, or replace an older ready_at of the same ticket).
func putCafePrepTime(ctx context.Context, tx pgx.Tx, shop, deviceID string, pt models.CafePrepTime) error {
	_, err := tx.Exec(ctx, `
		INSERT INTO cafe_prep_times (shop_id, id, device_id, order_ref, sale_id, order_no, order_type, station, items,
			sent_at, ready_at, prep_sec, late_after_sec)
		VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)
		ON CONFLICT (shop_id, id) DO UPDATE SET
			device_id = EXCLUDED.device_id, order_ref = EXCLUDED.order_ref, sale_id = EXCLUDED.sale_id,
			order_no = EXCLUDED.order_no, order_type = EXCLUDED.order_type, station = EXCLUDED.station,
			items = EXCLUDED.items, sent_at = EXCLUDED.sent_at, ready_at = EXCLUDED.ready_at,
			prep_sec = EXCLUDED.prep_sec, late_after_sec = EXCLUDED.late_after_sec
		WHERE cafe_prep_times.ready_at < EXCLUDED.ready_at
	`, shop, pt.TicketID, deviceID, pt.OrderRef, pt.SaleID, pt.OrderNo, pt.OrderType, pt.Station, pt.Items,
		pt.SentAt, pt.ReadyAt, pt.PrepSec, pt.LateAfterSec)
	return err
}

// cafePrepStats summarizes the preparation times whose ready_at falls on the Tashkent days from..to.
func (s *Store) cafePrepStats(ctx context.Context, from, to string) (models.CafePrepStats, error) {
	if err := requireShop(ctx); err != nil {
		return models.CafePrepStats{}, err
	}
	rows, err := s.pool.Query(ctx, `
		SELECT station, prep_sec, late_after_sec
		FROM cafe_prep_times
		WHERE shop_id = $1 AND (ready_at AT TIME ZONE 'Asia/Tashkent')::date BETWEEN $2::date AND $3::date`,
		ShopFrom(ctx), from, to)
	if err != nil {
		return models.CafePrepStats{}, err
	}
	defer rows.Close()
	var samples []models.CafePrepSample
	for rows.Next() {
		var sm models.CafePrepSample
		if err := rows.Scan(&sm.Station, &sm.PrepSec, &sm.LateAfterSec); err != nil {
			return models.CafePrepStats{}, err
		}
		samples = append(samples, sm)
	}
	if err := rows.Err(); err != nil {
		return models.CafePrepStats{}, err
	}
	return models.SummarizePrep(samples), nil
}

// putCafePrepTimeLocked is the JSON-store twin of putCafePrepTime (caller holds l.mu). Returns false when a newer
// ready_at of the same ticket is already stored. Entries older than prepKeepDays are dropped on the way.
func (l *LocalStore) putCafePrepTimeLocked(pt models.CafePrepTime, now time.Time) bool {
	if l.data.PrepTimes == nil {
		l.data.PrepTimes = make(map[string]localPrepTime)
	}
	cutoff := now.AddDate(0, 0, -prepKeepDays)
	for id, old := range l.data.PrepTimes {
		if old.ReadyAt.Before(cutoff) {
			delete(l.data.PrepTimes, id)
		}
	}
	if old, ok := l.data.PrepTimes[pt.TicketID]; ok && !old.ReadyAt.Before(pt.ReadyAt) {
		return false
	}
	l.data.PrepTimes[pt.TicketID] = localPrepTime{
		ReadyAt: pt.ReadyAt, Station: pt.Station, PrepSec: pt.PrepSec, LateAfterSec: pt.LateAfterSec,
		OrderRef: pt.OrderRef, Items: pt.Items,
	}
	return true
}

// localPrepTime is what the JSON store keeps of a preparation time.
type localPrepTime struct {
	ReadyAt      time.Time `json:"ready_at"`
	Station      string    `json:"station,omitempty"`
	PrepSec      int64     `json:"prep_sec"`
	LateAfterSec int64     `json:"late_after_sec"`
	OrderRef     string    `json:"order_ref,omitempty"`
	Items        int64     `json:"items,omitempty"`
}

// cafePrepStatsLocked is the JSON-store twin of cafePrepStats (caller holds l.mu for reading).
func (l *LocalStore) cafePrepStatsLocked(from, to string) models.CafePrepStats {
	var samples []models.CafePrepSample
	for _, p := range l.data.PrepTimes {
		day := p.ReadyAt.In(tashkentZone).Format("2006-01-02")
		if day < from || day > to {
			continue
		}
		samples = append(samples, models.CafePrepSample{Station: p.Station, PrepSec: p.PrepSec, LateAfterSec: p.LateAfterSec})
	}
	return models.SummarizePrep(samples)
}
