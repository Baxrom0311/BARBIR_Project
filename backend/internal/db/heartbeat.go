package db

import (
	"context"
	"encoding/json"
	"errors"
	"time"

	"github.com/jackc/pgx/v5"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// HeartbeatStore serves POST /api/v1/heartbeat and POST /api/v1/devices/kassa-no. Only PostgreSQL implements
// it (the handlers answer 501 otherwise). Every method is scoped to the shop carried by ctx.
type HeartbeatStore interface {
	// SaveHeartbeat upserts the device's last heartbeat (last_seen = server time).
	SaveHeartbeat(ctx context.Context, deviceID string, hb models.DeviceHeartbeat) error
	// ListHeartbeats returns every stored heartbeat of the shop (LastSeen as RFC3339 UTC; the device id is
	// not part of the model, so it is returned as the map key).
	ListHeartbeats(ctx context.Context) (map[string]models.DeviceHeartbeat, error)
	// AssignKassaNo gives the device a kassa number (see Store.AssignKassaNo).
	AssignKassaNo(ctx context.Context, deviceID string, preferred int) (models.KassaAssign, error)
}

// maxKassaNo is the largest kassa number (same bound as the X-Kassa-No header).
const maxKassaNo = 999

// SaveHeartbeat upserts the device's latest heartbeat (typed hot columns plus the v2 telemetry as JSONB) and
// appends it to the device_telemetry history (kept 30 days), in one transaction.
func (s *Store) SaveHeartbeat(ctx context.Context, deviceID string, hb models.DeviceHeartbeat) error {
	if err := requireShop(ctx); err != nil {
		return err
	}
	tel, err := json.Marshal(hb.DeviceTelemetry)
	if err != nil {
		return err
	}
	shop := ShopFrom(ctx)
	t := hb.DeviceTelemetry
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	if _, err := tx.Exec(ctx, `
		INSERT INTO device_heartbeats (shop_id, device_id, last_seen, version, pending, failed, last_backup_at, quick_check_ok, kassa_no,
			telemetry, app_version, os_version, client_time, clock_skew_sec, printer_status, last_error,
			free_disk_bytes, db_size_bytes, integrity_check, license_state, crash_count_24h, oldest_pending_age_sec)
		VALUES ($1, $2, NOW(), $3, $4, $5, $6, $7, $8,
			$9::jsonb, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20, $21)
		ON CONFLICT (shop_id, device_id) DO UPDATE SET
			last_seen = NOW(), version = EXCLUDED.version, pending = EXCLUDED.pending, failed = EXCLUDED.failed,
			last_backup_at = EXCLUDED.last_backup_at, quick_check_ok = EXCLUDED.quick_check_ok, kassa_no = EXCLUDED.kassa_no,
			telemetry = EXCLUDED.telemetry, app_version = EXCLUDED.app_version, os_version = EXCLUDED.os_version,
			client_time = EXCLUDED.client_time, clock_skew_sec = EXCLUDED.clock_skew_sec,
			printer_status = EXCLUDED.printer_status, last_error = EXCLUDED.last_error,
			free_disk_bytes = EXCLUDED.free_disk_bytes, db_size_bytes = EXCLUDED.db_size_bytes,
			integrity_check = EXCLUDED.integrity_check, license_state = EXCLUDED.license_state,
			crash_count_24h = EXCLUDED.crash_count_24h, oldest_pending_age_sec = EXCLUDED.oldest_pending_age_sec
	`, shop, deviceID, hb.Version, hb.Pending, hb.Failed, hb.LastBackupAt, hb.QuickCheckOK, hb.KassaNo,
		string(tel), t.AppVersion, t.OSVersion, parseClientTime(t.ClientTime), t.ClockSkewSec, t.PrinterStatus, t.LastError,
		t.FreeDiskBytes, t.DBSizeBytes, t.IntegrityCheck, t.LicenseState, t.CrashCount24h, t.OldestPendingAgeSec); err != nil {
		return err
	}
	if _, err := tx.Exec(ctx, `
		INSERT INTO device_telemetry (shop_id, device_id, clock_skew_sec, pending, failed, telemetry)
		VALUES ($1, $2, $3, $4, $5, $6::jsonb)
	`, shop, deviceID, t.ClockSkewSec, hb.Pending, hb.Failed, string(tel)); err != nil {
		return err
	}
	return tx.Commit(ctx)
}

// parseClientTime turns the kassa's RFC 3339 clock into a timestamp (nil when absent or unparsable).
func parseClientTime(s string) *time.Time {
	if s == "" {
		return nil
	}
	t, err := time.Parse(time.RFC3339, s)
	if err != nil {
		return nil
	}
	return &t
}

// decodeTelemetry fills the v2 part from the stored JSONB (left empty when it does not decode).
func decodeTelemetry(raw []byte, hb *models.DeviceHeartbeat) {
	if len(raw) == 0 {
		return
	}
	var t models.DeviceTelemetry
	if err := json.Unmarshal(raw, &t); err == nil {
		hb.DeviceTelemetry = t
	}
}

// ListHeartbeats returns the shop's heartbeats keyed by device id.
func (s *Store) ListHeartbeats(ctx context.Context) (map[string]models.DeviceHeartbeat, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	rows, err := s.pool.Query(ctx, `
		SELECT device_id, last_seen, version, pending, failed, last_backup_at, quick_check_ok, kassa_no, telemetry
		FROM device_heartbeats WHERE shop_id = $1
	`, ShopFrom(ctx))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := make(map[string]models.DeviceHeartbeat, 8)
	for rows.Next() {
		var id string
		var seen time.Time
		var raw []byte
		var hb models.DeviceHeartbeat
		if err := rows.Scan(&id, &seen, &hb.Version, &hb.Pending, &hb.Failed, &hb.LastBackupAt, &hb.QuickCheckOK, &hb.KassaNo, &raw); err != nil {
			return nil, err
		}
		decodeTelemetry(raw, &hb)
		hb.LastSeen = seen.UTC().Format(time.RFC3339)
		out[id] = hb
	}
	return out, rows.Err()
}

// AssignKassaNo records a kassa number for the device and returns it. Rules (nothing is ever rejected):
//   - preferred in 1..999: the device's own number wins and is recorded. If another device of the shop already
//     uses it the answer has Conflict=true and Suggested = the lowest free number (the caller decides).
//   - otherwise: the number the device already has, or else the lowest free positive number of the shop.
//
// Idempotent: asking again returns the same number. A per-shop advisory lock makes concurrent first calls of
// two devices get different numbers.
func (s *Store) AssignKassaNo(ctx context.Context, deviceID string, preferred int) (models.KassaAssign, error) {
	out, err := s.assignKassaNo(ctx, deviceID, preferred)
	return out, mapBusy(err)
}

func (s *Store) assignKassaNo(ctx context.Context, deviceID string, preferred int) (models.KassaAssign, error) {
	if err := requireShop(ctx); err != nil {
		return models.KassaAssign{}, err
	}
	var out models.KassaAssign
	if preferred < 1 || preferred > maxKassaNo {
		preferred = 0
	}
	shop := ShopFrom(ctx)
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return out, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	if err := setLockTimeout(ctx, tx); err != nil {
		return out, err
	}
	if _, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock(hashtext('kassa_no:' || $1))`, shop); err != nil {
		return out, err
	}
	// The handler registered the device already; this keeps direct callers safe too (the device cap is
	// enforced by TouchDevice, not here).
	if _, err := tx.Exec(ctx, `
		INSERT INTO devices (shop_id, device_id, kassa_no, first_seen, last_seen)
		VALUES ($1, $2, 0, NOW(), NOW()) ON CONFLICT (shop_id, device_id) DO NOTHING
	`, shop, deviceID); err != nil {
		return out, err
	}
	var cur int
	if err := tx.QueryRow(ctx, `SELECT kassa_no FROM devices WHERE shop_id = $1 AND device_id = $2`, shop, deviceID).Scan(&cur); err != nil {
		return out, err
	}
	free := func() (int, error) {
		var n int
		err := tx.QueryRow(ctx, `
			SELECT g FROM generate_series(1, $3::int) g
			WHERE NOT EXISTS (SELECT 1 FROM devices WHERE shop_id = $1 AND device_id <> $2 AND kassa_no = g)
			ORDER BY g LIMIT 1
		`, shop, deviceID, maxKassaNo).Scan(&n)
		if errors.Is(err, pgx.ErrNoRows) {
			return 0, nil
		}
		return n, err
	}

	target := preferred
	if target == 0 {
		target = cur
	}
	if target == 0 {
		n, err := free()
		if err != nil {
			return out, err
		}
		target = n
	} else if preferred > 0 {
		var taken bool
		if err := tx.QueryRow(ctx, `
			SELECT EXISTS (SELECT 1 FROM devices WHERE shop_id = $1 AND device_id <> $2 AND kassa_no = $3)
		`, shop, deviceID, target).Scan(&taken); err != nil {
			return out, err
		}
		if taken {
			n, err := free()
			if err != nil {
				return out, err
			}
			out.Conflict = true
			out.Suggested = n
		}
	}
	if target != cur {
		if _, err := tx.Exec(ctx, `UPDATE devices SET kassa_no = $3 WHERE shop_id = $1 AND device_id = $2`, shop, deviceID, target); err != nil {
			return out, err
		}
	}
	if err := tx.Commit(ctx); err != nil {
		return out, err
	}
	out.KassaNo = target
	return out, nil
}
