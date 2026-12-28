package alerts

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

// ErrNotFound: no alert with that id.
var ErrNotFound = errors.New("alert_not_found")

// Store is the PostgreSQL side of the engine and of the admin API (tables from migration 033).
type Store struct {
	pool *pgxpool.Pool
}

// NewStore wraps a pool (cheap; handlers create one per request).
func NewStore(pool *pgxpool.Pool) *Store { return &Store{pool: pool} }

// ---- snapshot ----

// devicesSQL: every device with its heartbeat. revoked = it had sessions and all are revoked.
const devicesSQL = `
	SELECT d.shop_id, d.device_id, d.kassa_no, COALESCE(NULLIF(h.version, ''), d.app_version, ''),
	       d.first_seen, GREATEST(d.last_seen, h.last_seen),
	       h.device_id IS NOT NULL, h.last_seen, COALESCE(h.pending, 0), COALESCE(h.failed, 0),
	       COALESCE(h.last_backup_at, ''), h.quick_check_ok,
	       (EXISTS (SELECT 1 FROM device_sessions s WHERE s.shop_id = d.shop_id AND s.device_id = d.device_id)
	        AND NOT EXISTS (SELECT 1 FROM device_sessions s WHERE s.shop_id = d.shop_id AND s.device_id = d.device_id AND s.revoked_at IS NULL))
	FROM devices d
	LEFT JOIN device_heartbeats h ON h.shop_id = d.shop_id AND h.device_id = d.device_id`

// Devices lists devices; since > 0 keeps only those seen within that window.
func (s *Store) Devices(ctx context.Context, since time.Duration) ([]Device, error) {
	q := devicesSQL
	var args []any
	if since > 0 {
		q += ` WHERE GREATEST(d.last_seen, h.last_seen) > NOW() - make_interval(secs => $1)`
		args = append(args, since.Seconds())
	}
	q += ` ORDER BY d.shop_id, d.kassa_no, d.device_id`
	rows, err := s.pool.Query(ctx, q, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []Device
	for rows.Next() {
		var d Device
		var first, last, hbAt *time.Time
		if err := rows.Scan(&d.ShopID, &d.DeviceID, &d.KassaNo, &d.Version, &first, &last, &d.HasHeartbeat, &hbAt,
			&d.Pending, &d.Failed, &d.LastBackupAt, &d.QuickCheckOK, &d.Revoked); err != nil {
			return nil, err
		}
		if first != nil {
			d.FirstSeen = *first
		}
		if last != nil {
			d.LastSeen = *last
		}
		if hbAt != nil {
			d.HeartbeatAt = *hbAt
		}
		out = append(out, d)
	}
	return out, rows.Err()
}

// ShopNames maps shop id -> store name (from account_shops; the business name, no personal data).
func (s *Store) ShopNames(ctx context.Context) (map[string]string, error) {
	rows, err := s.pool.Query(ctx, `SELECT shop_id, MAX(store_name) FROM account_shops WHERE store_name <> '' GROUP BY shop_id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[string]string{}
	for rows.Next() {
		var id, name string
		if err := rows.Scan(&id, &name); err != nil {
			return nil, err
		}
		out[id] = name
	}
	return out, rows.Err()
}

func (s *Store) tableExists(ctx context.Context, name string) (bool, error) {
	var ok bool
	err := s.pool.QueryRow(ctx, `SELECT to_regclass($1) IS NOT NULL`, name).Scan(&ok)
	return ok, err
}

func (s *Store) columns(ctx context.Context, table string) (map[string]string, error) {
	rows, err := s.pool.Query(ctx, `
		SELECT column_name, data_type FROM information_schema.columns
		WHERE table_schema = current_schema() AND table_name = $1`, table)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[string]string{}
	for rows.Next() {
		var c, t string
		if err := rows.Scan(&c, &t); err != nil {
			return nil, err
		}
		out[c] = t
	}
	return out, rows.Err()
}

// Rejections counts rejected sync events per shop in the last hour (nil map when the table is missing).
func (s *Store) Rejections(ctx context.Context) (map[string]int64, error) {
	if ok, err := s.tableExists(ctx, "sync_rejections"); err != nil || !ok {
		return nil, err
	}
	rows, err := s.pool.Query(ctx, `
		SELECT shop_id, SUM(rejected)::bigint FROM sync_rejections
		WHERE created_at > NOW() - INTERVAL '1 hour' GROUP BY shop_id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[string]int64{}
	for rows.Next() {
		var id string
		var n int64
		if err := rows.Scan(&id, &n); err != nil {
			return nil, err
		}
		out[id] = n
	}
	return out, rows.Err()
}

// Crashes counts crash reports received per device in the last hour.
func (s *Store) Crashes(ctx context.Context) (map[DeviceKey]int64, error) {
	rows, err := s.pool.Query(ctx, `
		SELECT shop_id, device_id, COUNT(*) FROM crash_reports
		WHERE received_at > NOW() - INTERVAL '1 hour' AND lower(level) IN ('crash', 'error', 'panic', 'fatal')
		GROUP BY shop_id, device_id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[DeviceKey]int64{}
	for rows.Next() {
		var k DeviceKey
		var n int64
		if err := rows.Scan(&k.ShopID, &k.DeviceID, &n); err != nil {
			return nil, err
		}
		out[k] = n
	}
	return out, rows.Err()
}

// SalesByDay counts receipts (refunds excluded) per shop and Tashkent calendar day since the given time. It
// reads created_ts (migration 016: the trigger-maintained timestamptz copy of the TEXT created_at; malformed
// values are NULL and so skipped).
func (s *Store) SalesByDay(ctx context.Context, since time.Time) (map[string]map[string]int64, error) {
	rows, err := s.pool.Query(ctx, `
		SELECT shop_id, to_char(created_ts AT TIME ZONE 'UTC' + INTERVAL '5 hours', 'YYYY-MM-DD'), COUNT(*)
		FROM sales
		WHERE created_ts >= $1 AND is_refund = FALSE
		GROUP BY 1, 2`, since)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[string]map[string]int64{}
	for rows.Next() {
		var shop string
		var day *string
		var n int64
		if err := rows.Scan(&shop, &day, &n); err != nil {
			return nil, err
		}
		if day == nil {
			continue
		}
		if out[shop] == nil {
			out[shop] = map[string]int64{}
		}
		out[shop][*day] = n
	}
	return out, rows.Err()
}

// TenantShops returns the shop ids of the tenants table, or ok=false when that table does not exist yet.
// Migration 029 keys tenants by id (= shop_id); a shop_id column is used instead if one is ever added.
func (s *Store) TenantShops(ctx context.Context) (map[string]bool, bool, error) {
	cols, err := s.columns(ctx, "tenants")
	if err != nil {
		return nil, false, err
	}
	col := "id"
	switch {
	case cols["shop_id"] != "":
		col = "shop_id"
	case cols["id"] == "":
		return nil, false, nil
	}
	rows, err := s.pool.Query(ctx, `SELECT `+col+`::text FROM tenants`)
	if err != nil {
		return nil, false, err
	}
	defer rows.Close()
	out := map[string]bool{}
	for rows.Next() {
		var id string
		if err := rows.Scan(&id); err != nil {
			return nil, false, err
		}
		out[id] = true
	}
	return out, true, rows.Err()
}

// Telemetry returns the newest device_telemetry row per device, or ok=false when the table (migration 032) is
// not there or has no shop_id / device_id. Column names are resolved at run time (see telemetry.go).
func (s *Store) Telemetry(ctx context.Context) ([]Telemetry, bool, error) {
	cols, err := s.columns(ctx, "device_telemetry")
	if err != nil || cols["shop_id"] == "" || cols["device_id"] == "" {
		return nil, false, err
	}
	tcol := ""
	for _, c := range TelemetryTimeColumns {
		if t := cols[c]; t == "timestamp with time zone" || t == "timestamp without time zone" {
			tcol = c
			break
		}
	}
	// tcol comes from a fixed allowlist, never from data, so concatenating it is safe.
	q := `SELECT to_jsonb(t) FROM device_telemetry t LIMIT 20000`
	if tcol != "" {
		q = `SELECT DISTINCT ON (shop_id, device_id) to_jsonb(t) FROM device_telemetry t
			WHERE ` + tcol + ` > NOW() - INTERVAL '2 days'
			ORDER BY shop_id, device_id, ` + tcol + ` DESC`
	}
	rows, err := s.pool.Query(ctx, q)
	if err != nil {
		return nil, false, err
	}
	defer rows.Close()
	latest := map[DeviceKey]Telemetry{}
	var order []DeviceKey
	for rows.Next() {
		var raw []byte
		if err := rows.Scan(&raw); err != nil {
			return nil, false, err
		}
		t, ok := DecodeTelemetry(raw)
		if !ok {
			continue
		}
		k := DeviceKey{t.ShopID, t.DeviceID}
		prev, seen := latest[k]
		if !seen {
			order = append(order, k)
		}
		if !seen || t.At.After(prev.At) {
			latest[k] = t
		}
	}
	if err := rows.Err(); err != nil {
		return nil, false, err
	}
	out := make([]Telemetry, 0, len(order))
	for _, k := range order {
		out = append(out, latest[k])
	}
	return out, true, nil
}

// NewShops lists shops whose first device or account link is newer than since.
func (s *Store) NewShops(ctx context.Context, since time.Time) ([]NewShop, error) {
	rows, err := s.pool.Query(ctx, `
		SELECT x.shop_id, MIN(x.at) FROM (
			SELECT shop_id, first_seen AS at FROM devices WHERE first_seen IS NOT NULL
			UNION ALL
			SELECT shop_id, linked_at AS at FROM account_shops
		) x GROUP BY x.shop_id HAVING MIN(x.at) > $1 ORDER BY 2`, since)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []NewShop
	for rows.Next() {
		var n NewShop
		if err := rows.Scan(&n.ShopID, &n.At); err != nil {
			return nil, err
		}
		out = append(out, n)
	}
	return out, rows.Err()
}

// ---- alert lifecycle ----

const alertCols = `a.id, a.rule, a.severity, a.shop_id, COALESCE(a.device_id, ''), a.fingerprint, a.first_seen, a.last_seen,
	a.resolved_at, a.details, COALESCE(a.acked_by, ''), a.acked_at, n.last_sent, COALESCE(n.cnt, 0)`

const alertFrom = ` FROM alerts a
	LEFT JOIN LATERAL (SELECT MAX(sent_at) AS last_sent, COUNT(*) AS cnt FROM alert_notifications WHERE alert_id = a.id) n ON TRUE`

func scanAlerts(rows pgx.Rows) ([]Alert, error) {
	defer rows.Close()
	var out []Alert
	for rows.Next() {
		var a Alert
		var raw []byte
		var cnt int64
		if err := rows.Scan(&a.ID, &a.Rule, &a.Severity, &a.ShopID, &a.DeviceID, &a.Fingerprint, &a.FirstSeen, &a.LastSeen,
			&a.ResolvedAt, &raw, &a.AckedBy, &a.AckedAt, &a.LastNotified, &cnt); err != nil {
			return nil, err
		}
		a.Notified = int(cnt)
		if len(raw) > 0 {
			if err := json.Unmarshal(raw, &a.Details); err != nil {
				a.Details = nil
			}
		}
		if a.Details == nil {
			a.Details = map[string]any{}
		}
		out = append(out, a)
	}
	return out, rows.Err()
}

// OpenAlerts returns every open alert keyed by fingerprint.
func (s *Store) OpenAlerts(ctx context.Context) (map[string]Alert, error) {
	rows, err := s.pool.Query(ctx, `SELECT `+alertCols+alertFrom+` WHERE a.resolved_at IS NULL`)
	if err != nil {
		return nil, err
	}
	list, err := scanAlerts(rows)
	if err != nil {
		return nil, err
	}
	out := make(map[string]Alert, len(list))
	for _, a := range list {
		out[a.Fingerprint] = a
	}
	return out, nil
}

// Upsert opens the alert of a finding or refreshes the open one (last_seen, severity, details). It returns the
// row's id, first_seen and acknowledgement.
func (s *Store) Upsert(ctx context.Context, f Finding, now time.Time) (Alert, error) {
	det, err := json.Marshal(f.Details)
	if err != nil {
		return Alert{}, fmt.Errorf("details: %w", err)
	}
	a := Alert{Rule: f.Rule, Severity: f.Severity, ShopID: f.ShopID, DeviceID: f.DeviceID, Fingerprint: f.Fingerprint(),
		LastSeen: now, Details: f.Details}
	err = s.pool.QueryRow(ctx, `
		INSERT INTO alerts (rule, severity, shop_id, device_id, fingerprint, first_seen, last_seen, details)
		VALUES ($1, $2, $3, NULLIF($4, ''), $5, $6, $6, $7::jsonb)
		ON CONFLICT (fingerprint) WHERE resolved_at IS NULL
		DO UPDATE SET last_seen = EXCLUDED.last_seen, severity = EXCLUDED.severity, details = EXCLUDED.details
		RETURNING id, first_seen, acked_at, COALESCE(acked_by, '')`,
		f.Rule, f.Severity, f.ShopID, f.DeviceID, a.Fingerprint, now, string(det)).Scan(&a.ID, &a.FirstSeen, &a.AckedAt, &a.AckedBy)
	return a, err
}

// Resolve closes open alerts.
func (s *Store) Resolve(ctx context.Context, ids []int64, now time.Time) error {
	if len(ids) == 0 {
		return nil
	}
	_, err := s.pool.Exec(ctx, `UPDATE alerts SET resolved_at = $2 WHERE id = ANY($1) AND resolved_at IS NULL`, ids, now)
	return err
}

// RecordNotifications stores delivered messages (one row per alert).
func (s *Store) RecordNotifications(ctx context.Context, ids []int64, channel, kind string, now time.Time) error {
	if len(ids) == 0 {
		return nil
	}
	_, err := s.pool.Exec(ctx, `
		INSERT INTO alert_notifications (alert_id, channel, kind, sent_at)
		SELECT x, $2::text, $3::text, $4::timestamptz FROM unnest($1::bigint[]) AS x`, ids, channel, kind, now)
	return err
}

// Cleanup drops old rejection counters and resolved alerts older than 180 days.
func (s *Store) Cleanup(ctx context.Context) {
	if _, err := s.pool.Exec(ctx, `DELETE FROM sync_rejections WHERE created_at < NOW() - INTERVAL '2 days'`); err != nil {
		log.Printf("[alerts] cleanup sync_rejections: %v", err)
	}
	if _, err := s.pool.Exec(ctx, `DELETE FROM alerts WHERE resolved_at < NOW() - INTERVAL '180 days'`); err != nil {
		log.Printf("[alerts] cleanup alerts: %v", err)
	}
}

// List returns alerts for the admin API. status: open | resolved | all; shopID optional.
func (s *Store) List(ctx context.Context, status, shopID string, limit int) ([]Alert, error) {
	where := ` WHERE ($1 = 'all' OR ($1 = 'open' AND a.resolved_at IS NULL) OR ($1 = 'resolved' AND a.resolved_at IS NOT NULL))
		AND ($2 = '' OR a.shop_id = $2)`
	order := ` ORDER BY (a.resolved_at IS NULL) DESC,
		CASE a.severity WHEN 'critical' THEN 0 WHEN 'warn' THEN 1 ELSE 2 END, a.last_seen DESC, a.id DESC LIMIT $3`
	rows, err := s.pool.Query(ctx, `SELECT `+alertCols+alertFrom+where+order, status, shopID, limit)
	if err != nil {
		return nil, err
	}
	return scanAlerts(rows)
}

// Ack acknowledges an alert (idempotent: the first acknowledgement is kept).
func (s *Store) Ack(ctx context.Context, id int64, by string) (Alert, error) {
	tag, err := s.pool.Exec(ctx, `
		UPDATE alerts SET acked_at = COALESCE(acked_at, NOW()), acked_by = COALESCE(acked_by, $2) WHERE id = $1`, id, by)
	if err != nil {
		return Alert{}, err
	}
	if tag.RowsAffected() == 0 {
		return Alert{}, ErrNotFound
	}
	rows, err := s.pool.Query(ctx, `SELECT `+alertCols+alertFrom+` WHERE a.id = $1`, id)
	if err != nil {
		return Alert{}, err
	}
	list, err := scanAlerts(rows)
	if err != nil {
		return Alert{}, err
	}
	if len(list) == 0 {
		return Alert{}, ErrNotFound
	}
	return list[0], nil
}

// OpenCounts returns shop -> severity -> number of open alerts.
func (s *Store) OpenCounts(ctx context.Context) (map[string]map[string]int, error) {
	rows, err := s.pool.Query(ctx, `SELECT shop_id, severity, COUNT(*) FROM alerts WHERE resolved_at IS NULL GROUP BY 1, 2`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[string]map[string]int{}
	for rows.Next() {
		var shop, sev string
		var n int64
		if err := rows.Scan(&shop, &sev, &n); err != nil {
			return nil, err
		}
		if out[shop] == nil {
			out[shop] = map[string]int{}
		}
		out[shop][sev] = int(n)
	}
	return out, rows.Err()
}

// RecordRejections counts the permanently rejected events of one push (best effort, called by the sync handler).
func RecordRejections(ctx context.Context, pool *pgxpool.Pool, shopID, deviceID string, n int) error {
	if pool == nil || n <= 0 {
		return nil
	}
	_, err := pool.Exec(ctx, `INSERT INTO sync_rejections (shop_id, device_id, rejected) VALUES ($1, $2, $3)`, shopID, clip(deviceID, 128), n)
	return err
}
