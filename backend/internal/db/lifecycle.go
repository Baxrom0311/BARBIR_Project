package db

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
)

// Data lifecycle (migration 040): owner export jobs, the tenant deletion window and sync_log retention.

// Export job states.
const (
	ExportPending = "pending"
	ExportRunning = "running"
	ExportDone    = "done"
	ExportFailed  = "failed"
)

// ExportKeep is how long a finished export (row and ZIP file) is kept.
const ExportKeep = 7 * 24 * time.Hour

var (
	// ErrExportNotFound: no such export job in the caller's shop.
	ErrExportNotFound = errors.New("export_not_found")
	// ErrExportBusy: the shop already has an export job that is not finished.
	ErrExportBusy = errors.New("export_in_progress")
)

// ShopExport is one owner export job.
type ShopExport struct {
	ID          string
	ShopID      string
	Status      string
	RequestedBy string
	FileName    string
	Bytes       int64
	Rows        int64
	Error       string
	CreatedAt   time.Time
	FinishedAt  *time.Time
	ExpiresAt   time.Time
}

// ExportStore is implemented by the PostgreSQL store (owner self-service export).
type ExportStore interface {
	CreateShopExport(ctx context.Context, requestedBy string, now time.Time) (ShopExport, error)
	GetShopExport(ctx context.Context, id string) (ShopExport, error)
	SetShopExportRunning(ctx context.Context, id string) error
	FinishShopExport(ctx context.Context, id string, ok bool, fileName string, bytes, rows int64, errMsg string, now time.Time) error
	ExpiredShopExports(ctx context.Context, now time.Time) ([]ShopExport, error)
	DeleteShopExport(ctx context.Context, shopID, id string) error
	FailStaleShopExports(ctx context.Context, before time.Time) (int, error)
}

const shopExportCols = `id::text, shop_id, status, requested_by, file_name, bytes, rows_total, error, created_at, finished_at, expires_at`

func scanShopExport(row pgx.Row) (ShopExport, error) {
	var e ShopExport
	err := row.Scan(&e.ID, &e.ShopID, &e.Status, &e.RequestedBy, &e.FileName, &e.Bytes, &e.Rows, &e.Error, &e.CreatedAt, &e.FinishedAt, &e.ExpiresAt)
	return e, err
}

// staleExportAfter: a pending / running job older than this is treated as dead (server restarted mid-job).
const staleExportAfter = time.Hour

// CreateShopExport starts a new export job for the caller's shop. A shop has at most one unfinished job.
func (s *Store) CreateShopExport(ctx context.Context, requestedBy string, now time.Time) (ShopExport, error) {
	if err := requireShop(ctx); err != nil {
		return ShopExport{}, err
	}
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return ShopExport{}, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	if _, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock(hashtext('shop_exports:' || $1))`, ShopFrom(ctx)); err != nil {
		return ShopExport{}, err
	}
	var busy bool
	if err := tx.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM shop_exports WHERE shop_id = $1 AND status IN ('pending', 'running') AND created_at > $2)`,
		ShopFrom(ctx), now.Add(-staleExportAfter).UTC()).Scan(&busy); err != nil {
		return ShopExport{}, err
	}
	if busy {
		return ShopExport{}, ErrExportBusy
	}
	e, err := scanShopExport(tx.QueryRow(ctx, `
		INSERT INTO shop_exports (id, shop_id, status, requested_by, created_at, expires_at)
		VALUES (gen_random_uuid(), $1, 'pending', $2, $3, $4)
		RETURNING `+shopExportCols, ShopFrom(ctx), requestedBy, now.UTC(), now.Add(ExportKeep).UTC()))
	if err != nil {
		return ShopExport{}, err
	}
	return e, tx.Commit(ctx)
}

// GetShopExport returns one export job of the caller's shop.
func (s *Store) GetShopExport(ctx context.Context, id string) (ShopExport, error) {
	if err := requireShop(ctx); err != nil {
		return ShopExport{}, err
	}
	if !isUUID(id) {
		return ShopExport{}, ErrExportNotFound
	}
	e, err := scanShopExport(s.pool.QueryRow(ctx, `SELECT `+shopExportCols+` FROM shop_exports WHERE shop_id = $1 AND id = $2::uuid`, ShopFrom(ctx), id))
	if errors.Is(err, pgx.ErrNoRows) {
		return ShopExport{}, ErrExportNotFound
	}
	return e, err
}

// SetShopExportRunning marks a pending job of the caller's shop as running.
func (s *Store) SetShopExportRunning(ctx context.Context, id string) error {
	if err := requireShop(ctx); err != nil {
		return err
	}
	_, err := s.pool.Exec(ctx, `UPDATE shop_exports SET status = 'running' WHERE shop_id = $1 AND id = $2::uuid AND status = 'pending'`, ShopFrom(ctx), id)
	return err
}

// FinishShopExport records the outcome of a job of the caller's shop.
func (s *Store) FinishShopExport(ctx context.Context, id string, ok bool, fileName string, bytes, rows int64, errMsg string, now time.Time) error {
	if err := requireShop(ctx); err != nil {
		return err
	}
	status := ExportFailed
	if ok {
		status = ExportDone
	}
	if len(errMsg) > 500 {
		errMsg = errMsg[:500]
	}
	_, err := s.pool.Exec(ctx, `
		UPDATE shop_exports SET status = $3, file_name = $4, bytes = $5, rows_total = $6, error = $7, finished_at = $8
		WHERE shop_id = $1 AND id = $2::uuid`, ShopFrom(ctx), id, status, fileName, bytes, rows, errMsg, now.UTC())
	return err
}

// ExpiredShopExports lists the jobs of every shop whose retention ended (janitor).
func (s *Store) ExpiredShopExports(ctx context.Context, now time.Time) ([]ShopExport, error) {
	ctx = WithRLSBypass(ctx) // RLS: janitor over every shop
	rows, err := s.pool.Query(ctx, `SELECT `+shopExportCols+` FROM shop_exports WHERE expires_at < $1 ORDER BY expires_at LIMIT 500`, now.UTC())
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []ShopExport
	for rows.Next() {
		e, err := scanShopExport(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, e)
	}
	return out, rows.Err()
}

// DeleteShopExport removes one job row (janitor, after its file was removed).
func (s *Store) DeleteShopExport(ctx context.Context, shopID, id string) error {
	ctx = WithShop(ctx, shopID) // RLS: scoped to the shop named explicitly
	_, err := s.pool.Exec(ctx, `DELETE FROM shop_exports WHERE shop_id = $1 AND id = $2::uuid`, shopID, id)
	return err
}

// FailStaleShopExports marks jobs left pending / running by a restart as failed (janitor, every shop).
func (s *Store) FailStaleShopExports(ctx context.Context, before time.Time) (int, error) {
	ctx = WithRLSBypass(ctx) // RLS: janitor over every shop
	tag, err := s.pool.Exec(ctx, `UPDATE shop_exports SET status = 'failed', error = 'interrupted', finished_at = NOW()
		WHERE status IN ('pending', 'running') AND created_at < $1`, before.UTC())
	if err != nil {
		return 0, err
	}
	return int(tag.RowsAffected()), nil
}

// ---- Tenant deletion (30-day soft-delete window) ----

// TenantPurgeWindow is the minimum time between the deletion request and the purge.
const TenantPurgeWindow = 30 * 24 * time.Hour

// ErrTenantNotFound is declared in admin.go (same value, shared with the admin panel).
var (
	ErrTenantPurged       = errors.New("tenant_already_purged")
	ErrDeletionNotAsked   = errors.New("deletion_not_requested")
	ErrPurgeWindowNotOver = errors.New("purge_window_not_over")
)

// TenantDeletion is the deletion state of one tenant.
type TenantDeletion struct {
	TenantID            string     `json:"tenant_id"`
	Status              string     `json:"status"`
	DeletionRequestedAt *time.Time `json:"deletion_requested_at,omitempty"`
	PurgeAfter          *time.Time `json:"purge_after,omitempty"`
	PurgedAt            *time.Time `json:"purged_at,omitempty"`
}

// TenantLifecycleStore is implemented by the PostgreSQL store (vendor admin).
type TenantLifecycleStore interface {
	RequestTenantDeletion(ctx context.Context, tenantID, actor string, details map[string]any, now time.Time) (TenantDeletion, error)
	CancelTenantDeletion(ctx context.Context, tenantID, actor string, details map[string]any) (TenantDeletion, error)
	PurgeTenant(ctx context.Context, tenantID, actor string, details map[string]any, now time.Time) (TenantDeletion, map[string]int64, error)
}

func lockTenant(ctx context.Context, tx pgx.Tx, tenantID string) (TenantDeletion, error) {
	var d TenantDeletion
	err := tx.QueryRow(ctx, `SELECT id, status, deletion_requested_at, purged_at FROM tenants WHERE id = $1 FOR UPDATE`, tenantID).
		Scan(&d.TenantID, &d.Status, &d.DeletionRequestedAt, &d.PurgedAt)
	if errors.Is(err, pgx.ErrNoRows) {
		return d, ErrTenantNotFound
	}
	d.fill()
	return d, err
}

func (d *TenantDeletion) fill() {
	d.PurgeAfter = nil
	if d.DeletionRequestedAt != nil {
		t := d.DeletionRequestedAt.Add(TenantPurgeWindow).UTC()
		d.PurgeAfter = &t
	}
}

func withDetails(details map[string]any, kv ...any) map[string]any {
	out := map[string]any{}
	for k, v := range details {
		out[k] = v
	}
	for i := 0; i+1 < len(kv); i += 2 {
		if k, ok := kv[i].(string); ok {
			out[k] = kv[i+1]
		}
	}
	return out
}

// RequestTenantDeletion marks the tenant churned and starts the 30-day window (kept when already started).
func (s *Store) RequestTenantDeletion(ctx context.Context, tenantID, actor string, details map[string]any, now time.Time) (TenantDeletion, error) {
	ctx = WithRLSBypass(ctx) // RLS: vendor admin, tenant control plane
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return TenantDeletion{}, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	d, err := lockTenant(ctx, tx, tenantID)
	if err != nil {
		return d, err
	}
	if d.PurgedAt != nil {
		return d, ErrTenantPurged
	}
	prev := d.Status
	if err := tx.QueryRow(ctx, `
		UPDATE tenants SET status = 'churned', deletion_requested_at = COALESCE(deletion_requested_at, $2), updated_at = NOW()
		WHERE id = $1 RETURNING status, deletion_requested_at`, tenantID, now.UTC()).Scan(&d.Status, &d.DeletionRequestedAt); err != nil {
		return d, err
	}
	d.fill()
	if err := appendAdminAudit(ctx, tx, actor, "tenant_deletion_requested", tenantID,
		withDetails(details, "previous_status", prev, "purge_after", d.PurgeAfter)); err != nil {
		return d, err
	}
	return d, tx.Commit(ctx)
}

// CancelTenantDeletion ends the window before the purge (status back to active).
func (s *Store) CancelTenantDeletion(ctx context.Context, tenantID, actor string, details map[string]any) (TenantDeletion, error) {
	ctx = WithRLSBypass(ctx) // RLS: vendor admin, tenant control plane
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return TenantDeletion{}, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	d, err := lockTenant(ctx, tx, tenantID)
	if err != nil {
		return d, err
	}
	if d.PurgedAt != nil {
		return d, ErrTenantPurged
	}
	if d.DeletionRequestedAt == nil {
		return d, ErrDeletionNotAsked
	}
	if _, err := tx.Exec(ctx, `UPDATE tenants SET status = 'active', deletion_requested_at = NULL, updated_at = NOW() WHERE id = $1`, tenantID); err != nil {
		return d, err
	}
	requested := d.DeletionRequestedAt
	d.Status, d.DeletionRequestedAt = "active", nil
	d.fill()
	if err := appendAdminAudit(ctx, tx, actor, "tenant_deletion_cancelled", tenantID, withDetails(details, "requested_at", requested)); err != nil {
		return d, err
	}
	return d, tx.Commit(ctx)
}

// shopTablesSQL lists every table of the current schema with a shop_id column.
const shopTablesSQL = `
	SELECT c.relname
	FROM pg_class c
	JOIN pg_namespace n ON n.oid = c.relnamespace
	WHERE n.nspname = current_schema() AND c.relkind IN ('r', 'p')
	  AND EXISTS (SELECT 1 FROM pg_attribute a WHERE a.attrelid = c.oid AND a.attname = 'shop_id' AND NOT a.attisdropped)
	ORDER BY c.relname`

// PurgeTenant deletes every row of the tenant's shop from every shop table, once the 30-day window after the
// deletion request is over. The tenants row stays as a tombstone (purged_at) and the audit entry records the
// per-table counts. One transaction: a failure leaves the shop untouched. Child rows are removed before their
// parents by retrying a table whose foreign key still blocks it after the other tables went.
func (s *Store) PurgeTenant(ctx context.Context, tenantID, actor string, details map[string]any, now time.Time) (TenantDeletion, map[string]int64, error) {
	ctx = WithRLSBypass(ctx) // RLS: vendor admin purge of one whole tenant
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return TenantDeletion{}, nil, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	d, err := lockTenant(ctx, tx, tenantID)
	if err != nil {
		return d, nil, err
	}
	switch {
	case d.PurgedAt != nil:
		return d, nil, ErrTenantPurged
	case d.DeletionRequestedAt == nil || d.Status != "churned":
		return d, nil, ErrDeletionNotAsked
	case now.Before(d.DeletionRequestedAt.Add(TenantPurgeWindow)):
		return d, nil, ErrPurgeWindowNotOver
	}
	// Serialize with sync pushes of the shop (same lock as PushEvents) so nothing is written mid-purge.
	if _, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock(hashtext('sync_log:' || $1))`, tenantID); err != nil {
		return d, nil, err
	}
	rows, err := tx.Query(ctx, shopTablesSQL)
	if err != nil {
		return d, nil, err
	}
	var pending []string
	for rows.Next() {
		var t string
		if err := rows.Scan(&t); err != nil {
			rows.Close()
			return d, nil, err
		}
		pending = append(pending, t)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return d, nil, err
	}
	counts := map[string]int64{}
	for pass := 0; len(pending) > 0; pass++ {
		if pass > len(pending)+1 {
			return d, nil, fmt.Errorf("purge %s: foreign keys block %s", tenantID, strings.Join(pending, ", "))
		}
		var blocked []string
		for _, t := range pending {
			sp, err := tx.Begin(ctx)
			if err != nil {
				return d, nil, err
			}
			tag, err := sp.Exec(ctx, `DELETE FROM `+pgx.Identifier{t}.Sanitize()+` WHERE shop_id = $1`, tenantID)
			if err != nil {
				_ = sp.Rollback(ctx)
				var pe *pgconn.PgError
				if errors.As(err, &pe) && pe.Code == "23503" { // foreign_key_violation: a child table goes first
					blocked = append(blocked, t)
					continue
				}
				return d, nil, fmt.Errorf("purge %s.%s: %w", tenantID, t, err)
			}
			if err := sp.Commit(ctx); err != nil {
				return d, nil, err
			}
			if n := tag.RowsAffected(); n > 0 {
				counts[t] += n
			}
		}
		if len(blocked) == len(pending) {
			return d, nil, fmt.Errorf("purge %s: foreign keys block %s", tenantID, strings.Join(blocked, ", "))
		}
		pending = blocked
	}
	if err := tx.QueryRow(ctx, `UPDATE tenants SET purged_at = $2, updated_at = NOW() WHERE id = $1 RETURNING purged_at`, tenantID, now.UTC()).Scan(&d.PurgedAt); err != nil {
		return d, nil, err
	}
	var total int64
	for _, n := range counts {
		total += n
	}
	if err := appendAdminAudit(ctx, tx, actor, "tenant_purged", tenantID, withDetails(details, "rows", total, "tables", counts)); err != nil {
		return d, nil, err
	}
	if err := tx.Commit(ctx); err != nil {
		return d, nil, err
	}
	return d, counts, nil
}

// ---- sync_log retention ----

// SyncLogRetentionStore is implemented by the PostgreSQL store (SYNC_LOG_RETENTION_DAYS janitor).
type SyncLogRetentionStore interface {
	SyncLogShops(ctx context.Context) ([]string, error)
	PruneSyncLog(ctx context.Context, shopID string, cutoff time.Time, batch int, archive SyncLogArchiver) (int64, error)
}

// SyncLogArchiver stores one batch of sync_log rows (to_jsonb lines, seq ascending) before they are deleted.
// An error keeps the rows.
type SyncLogArchiver func(shopID string, firstSeq, lastSeq int64, lines [][]byte) error

// SyncLogShops lists every shop that has sync_log rows (loose index scan over (shop_id, seq)).
func (s *Store) SyncLogShops(ctx context.Context) ([]string, error) {
	ctx = WithRLSBypass(ctx) // RLS: janitor over every shop
	rows, err := s.pool.Query(ctx, `
		WITH RECURSIVE t AS (
			SELECT MIN(shop_id) AS s FROM sync_log
			UNION ALL
			SELECT (SELECT MIN(shop_id) FROM sync_log WHERE shop_id > t.s) FROM t WHERE t.s IS NOT NULL
		)
		SELECT s FROM t WHERE s IS NOT NULL`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []string
	for rows.Next() {
		var sh string
		if err := rows.Scan(&sh); err != nil {
			return nil, err
		}
		out = append(out, sh)
	}
	return out, rows.Err()
}

// syncLogFloor returns the highest seq that may be removed for the shop: the lowest pull cursor of its kassas
// (a kassa that never pulled counts as 0, so nothing goes), or no limit (ok=false) when the shop has no kassa.
func syncLogFloor(ctx context.Context, q rowQuerier, shopID string) (floor int64, limited bool, err error) {
	var n int64
	var min *int64
	if err := q.QueryRow(ctx, `SELECT COUNT(*), MIN(COALESCE(pull_cursor, 0)) FROM devices WHERE shop_id = $1 AND kassa_no > 0`, shopID).Scan(&n, &min); err != nil {
		return 0, false, err
	}
	if n == 0 || min == nil {
		return 0, false, nil
	}
	return *min, true, nil
}

// PruneSyncLog archives, then deletes, the shop's sync_log rows received before cutoff, in batches, never above
// the lowest kassa pull cursor. Each batch is one transaction: archive first (the callback must make the rows
// durable), delete second; a failing archive leaves the rows in place. Returns the number of rows removed.
func (s *Store) PruneSyncLog(ctx context.Context, shopID string, cutoff time.Time, batch int, archive SyncLogArchiver) (int64, error) {
	if archive == nil {
		return 0, errors.New("sync_log retention: archive is required")
	}
	if batch <= 0 || batch > 20000 {
		batch = 5000
	}
	ctx = WithShop(ctx, shopID) // RLS: one shop at a time
	var removed int64
	for {
		n, err := s.pruneSyncLogBatch(ctx, shopID, cutoff.UTC(), batch, archive)
		removed += n
		if err != nil || n < int64(batch) {
			return removed, err
		}
		if err := ctx.Err(); err != nil {
			return removed, err
		}
	}
}

func (s *Store) pruneSyncLogBatch(ctx context.Context, shopID string, cutoff time.Time, batch int, archive SyncLogArchiver) (int64, error) {
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return 0, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	floor, limited, err := syncLogFloor(ctx, tx, shopID)
	if err != nil {
		return 0, err
	}
	if !limited {
		floor = 1<<63 - 1
	}
	rows, err := tx.Query(ctx, `
		SELECT seq, to_jsonb(l)::text FROM sync_log l
		WHERE shop_id = $1 AND seq <= $2 AND received_at < $3
		ORDER BY seq LIMIT $4`, shopID, floor, cutoff, batch)
	if err != nil {
		return 0, err
	}
	var lines [][]byte
	var first, last int64
	for rows.Next() {
		var seq int64
		var j string
		if err := rows.Scan(&seq, &j); err != nil {
			rows.Close()
			return 0, err
		}
		if len(lines) == 0 {
			first = seq
		}
		last = seq
		lines = append(lines, []byte(j))
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return 0, err
	}
	if len(lines) == 0 {
		return 0, nil
	}
	if err := archive(shopID, first, last, lines); err != nil {
		return 0, fmt.Errorf("sync_log archive %s %d-%d: %w", shopID, first, last, err)
	}
	tag, err := tx.Exec(ctx, `DELETE FROM sync_log WHERE shop_id = $1 AND seq BETWEEN $2 AND $3 AND seq <= $4 AND received_at < $5`,
		shopID, first, last, floor, cutoff)
	if err != nil {
		return 0, err
	}
	if err := tx.Commit(ctx); err != nil {
		return 0, err
	}
	return tag.RowsAffected(), nil
}
