package db

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/license"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
)

// Control-plane store (migration 029): tenants, plans, licenses, license_devices, admin_audit_log.
//
// licenses.json is still the source of truth for every license check. ImportLicenseRegistry copies it into
// Postgres: once at start-up / from the command line (importer) and after every registry change (mirror). It
// only inserts and updates, never deletes a tenant or license, and leaves rows that did not change untouched,
// so running it again with the same registry changes nothing.

// controlLockKey serializes concurrent imports (the start-up import and the mirror can overlap).
const controlLockKey int64 = 7461590284

// LicenseImportStats counts the rows an import inserted, changed or (devices only) removed. Re-running an
// import with the same registry yields 0 everywhere.
type LicenseImportStats struct {
	Tenants  int64 // tenants inserted or updated
	Licenses int64 // licenses + trials inserted or updated
	Devices  int64 // license_devices inserted, updated or removed
	Skipped  int   // registry entries without a shop id
}

// Changed reports whether the import touched any tenant or license row.
func (s LicenseImportStats) Changed() bool { return s.Tenants > 0 || s.Licenses > 0 }

// A tenant with a billing subscription (migration 037) owns its status: billing writes it, the license import
// must not flip a paid trial shop back to 'trial' (or an unpaid one back to 'active').
const upsertTenantSQL = `
INSERT INTO tenants (id, name, status, created_at, updated_at)
VALUES ($1, $2, $3, COALESCE($4::timestamptz, NOW()), NOW())
ON CONFLICT (id) DO UPDATE SET
    name       = CASE WHEN EXCLUDED.name <> '' THEN EXCLUDED.name ELSE tenants.name END,
    status     = CASE WHEN EXISTS (SELECT 1 FROM subscriptions s WHERE s.tenant_id = tenants.id)
                      THEN tenants.status ELSE EXCLUDED.status END,
    created_at = LEAST(tenants.created_at, EXCLUDED.created_at),
    updated_at = NOW()
WHERE (tenants.status IS DISTINCT FROM EXCLUDED.status
       AND NOT EXISTS (SELECT 1 FROM subscriptions s WHERE s.tenant_id = tenants.id))
   OR (EXCLUDED.name <> '' AND tenants.name IS DISTINCT FROM EXCLUDED.name)
   OR EXCLUDED.created_at < tenants.created_at`

const upsertLicenseSQL = `
INSERT INTO licenses (id, tenant_id, kind, starts_at, expires_at, status, device_limit, duration_days,
                      key_hash, key_last4, notes, created_at, updated_at)
VALUES ($1, $2, $3, $4::timestamptz, $5::timestamptz, $6, $7, $8, $9, $10, $11, COALESCE($12::timestamptz, NOW()), NOW())
ON CONFLICT (id) DO UPDATE SET
    tenant_id     = EXCLUDED.tenant_id,
    starts_at     = COALESCE(licenses.starts_at, EXCLUDED.starts_at),
    expires_at    = EXCLUDED.expires_at,
    status        = EXCLUDED.status,
    device_limit  = EXCLUDED.device_limit,
    duration_days = EXCLUDED.duration_days,
    updated_at    = NOW()
WHERE (licenses.tenant_id, licenses.expires_at, licenses.status, licenses.device_limit, licenses.duration_days)
      IS DISTINCT FROM (EXCLUDED.tenant_id, EXCLUDED.expires_at, EXCLUDED.status, EXCLUDED.device_limit, EXCLUDED.duration_days)
   OR (licenses.starts_at IS NULL AND EXCLUDED.starts_at IS NOT NULL)`

const upsertLicenseDeviceSQL = `
INSERT INTO license_devices (license_id, device_id, fingerprint, first_seen, last_seen)
VALUES ($1, $2, $3::jsonb, $4::timestamptz, $5::timestamptz)
ON CONFLICT (license_id, device_id) DO UPDATE SET
    fingerprint = EXCLUDED.fingerprint,
    first_seen  = LEAST(license_devices.first_seen, EXCLUDED.first_seen),
    last_seen   = EXCLUDED.last_seen
WHERE (license_devices.fingerprint, license_devices.first_seen, license_devices.last_seen)
      IS DISTINCT FROM (EXCLUDED.fingerprint, LEAST(license_devices.first_seen, EXCLUDED.first_seen), EXCLUDED.last_seen)`

// The device list of a license is replaced as a whole (ReleaseDevices empties it in the JSON registry).
const pruneLicenseDevicesSQL = `DELETE FROM license_devices WHERE license_id = $1 AND device_id <> ALL($2::text[])`

// Same enrichment as the end of migration 029, limited to the tenants of the imported registry.
const enrichTenantOwnersSQL = `
UPDATE tenants t
SET owner_account_id = a.account_id,
    name             = CASE WHEN t.name = '' THEN a.store_name ELSE t.name END,
    updated_at       = NOW()
FROM (
    SELECT DISTINCT ON (shop_id) shop_id, account_id, store_name
    FROM account_shops
    ORDER BY shop_id, linked_at, account_id
) a
WHERE a.shop_id = t.id AND t.owner_account_id IS NULL AND t.id = ANY($1::text[])`

type deviceRow struct {
	id          string
	fingerprint string
	firstSeen   any
	lastSeen    any
}

// batchCounter remembers which queued statements count towards which stat.
type batchCounter struct {
	b     pgx.Batch
	kinds []*int64
}

func (c *batchCounter) queue(stat *int64, sql string, args ...any) {
	c.b.Queue(sql, args...)
	c.kinds = append(c.kinds, stat)
}

// ImportLicenseRegistry upserts a license registry snapshot into tenants / licenses / license_devices in one
// transaction. When auditActor is not empty and a tenant or license row changed, one admin_audit_log entry
// records the counts (never keys or fingerprints).
func (s *Store) ImportLicenseRegistry(ctx context.Context, snap license.Snapshot, auditActor string) (LicenseImportStats, error) {
	ctx = WithRLSBypass(ctx) // RLS: vendor control plane
	var st LicenseImportStats
	var c batchCounter
	shopIDs := make([]string, 0, len(snap.Licenses)+len(snap.Trials))
	// tenants first (licenses reference them), then licenses, then their devices
	for _, sl := range snap.Licenses {
		if sl.ShopID == "" || sl.License.Key == "" {
			st.Skipped++
			continue
		}
		l := sl.License
		status, tenantStatus := "active", "active"
		if l.Status != "active" { // the service treats every other status as revoked
			status, tenantStatus = "revoked", "suspended"
		}
		shopIDs = append(shopIDs, sl.ShopID)
		c.queue(&st.Tenants, upsertTenantSQL, sl.ShopID, strings.TrimSpace(l.Customer), tenantStatus, tsOrNil(l.CreatedAt))
		var starts time.Time
		for _, a := range l.Activations {
			if !a.ActivatedAt.IsZero() && (starts.IsZero() || a.ActivatedAt.Before(starts)) {
				starts = a.ActivatedAt
			}
		}
		keyHash := licenseKeyHash(l.Key)
		id := "lk_" + keyHash[:32]
		c.queue(&st.Licenses, upsertLicenseSQL, id, sl.ShopID, "license", tsOrNil(starts), tsOrNil(l.ValidUntil), status,
			l.MaxDevices, l.DurationDays, keyHash, keyLast4(l.Key), "licenses.json import", tsOrNil(l.CreatedAt))
		devs := make([]deviceRow, 0, len(l.Activations))
		for _, a := range l.Activations {
			devs = append(devs, deviceRow{
				id: a.DeviceID, fingerprint: fingerprintJSON(a.Fingerprint),
				firstSeen: tsOrNil(a.ActivatedAt), lastSeen: tsOrNil(a.LastSeen),
			})
		}
		queueDevices(&c, &st.Devices, id, devs)
	}
	for _, sr := range snap.Trials {
		if sr.ShopID == "" || sr.Trial.ID == "" {
			st.Skipped++
			continue
		}
		t := sr.Trial
		status, tenantStatus := "trial", "trial"
		if t.Blocked {
			status, tenantStatus = "blocked", "suspended"
		}
		note := "licenses.json import: device trial"
		if len(t.Fingerprint) == 0 {
			note = "licenses.json import: signup trial"
		}
		shopIDs = append(shopIDs, sr.ShopID)
		c.queue(&st.Tenants, upsertTenantSQL, sr.ShopID, "", tenantStatus, tsOrNil(t.StartedAt))
		id := "tr_" + t.ID
		c.queue(&st.Licenses, upsertLicenseSQL, id, sr.ShopID, "trial", tsOrNil(t.StartedAt), tsOrNil(t.EndsAt), status,
			1, license.TrialDays, nil, "", note, tsOrNil(t.StartedAt))
		devs := make([]deviceRow, 0, len(t.DeviceIDs))
		fp := fingerprintJSON(t.Fingerprint)
		for _, d := range t.DeviceIDs {
			devs = append(devs, deviceRow{id: d, fingerprint: fp, firstSeen: tsOrNil(t.StartedAt), lastSeen: tsOrNil(t.LastSeen)})
		}
		queueDevices(&c, &st.Devices, id, devs)
	}
	var enriched int64
	c.queue(&enriched, enrichTenantOwnersSQL, shopIDs)

	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return LicenseImportStats{}, fmt.Errorf("license import: begin: %w", err)
	}
	defer func() { _ = tx.Rollback(ctx) }()
	if _, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock($1)`, controlLockKey); err != nil {
		return LicenseImportStats{}, fmt.Errorf("license import: lock: %w", err)
	}
	br := tx.SendBatch(ctx, &c.b)
	for i, stat := range c.kinds {
		tag, err := br.Exec()
		if err != nil {
			_ = br.Close()
			return LicenseImportStats{}, fmt.Errorf("license import: statement %d: %w", i, err)
		}
		*stat += tag.RowsAffected()
	}
	if err := br.Close(); err != nil {
		return LicenseImportStats{}, fmt.Errorf("license import: batch: %w", err)
	}
	st.Tenants += enriched
	if auditActor != "" && st.Changed() {
		details := map[string]any{
			"licenses": len(snap.Licenses), "trials": len(snap.Trials), "skipped": st.Skipped,
			"tenants_changed": st.Tenants, "licenses_changed": st.Licenses, "devices_changed": st.Devices,
		}
		if err := appendAdminAudit(ctx, tx, auditActor, "license_registry_import", "", details); err != nil {
			return LicenseImportStats{}, err
		}
	}
	if err := tx.Commit(ctx); err != nil {
		return LicenseImportStats{}, fmt.Errorf("license import: commit: %w", err)
	}
	return st, nil
}

// queueDevices upserts the devices of one license and removes the ones no longer listed. A device id that
// appears twice keeps its last entry.
func queueDevices(c *batchCounter, stat *int64, licenseID string, devs []deviceRow) {
	ids := make([]string, 0, len(devs))
	last := make(map[string]int, len(devs))
	for i, d := range devs {
		if _, ok := last[d.id]; !ok {
			ids = append(ids, d.id)
		}
		last[d.id] = i
	}
	c.queue(stat, pruneLicenseDevicesSQL, licenseID, ids) // ids is never nil: an empty list removes all
	for _, id := range ids {
		d := devs[last[id]]
		c.queue(stat, upsertLicenseDeviceSQL, licenseID, d.id, d.fingerprint, d.firstSeen, d.lastSeen)
	}
}

// AppendAdminAudit adds one entry to the append-only admin audit log. tenantID may be empty (global action).
func (s *Store) AppendAdminAudit(ctx context.Context, actor, action, tenantID string, details any) error {
	ctx = WithRLSBypass(ctx) // RLS: vendor audit trail
	return appendAdminAudit(ctx, s.pool, actor, action, tenantID, details)
}

type execer interface {
	Exec(ctx context.Context, sql string, args ...any) (pgconn.CommandTag, error)
}

func appendAdminAudit(ctx context.Context, q execer, actor, action, tenantID string, details any) error {
	if strings.TrimSpace(actor) == "" || strings.TrimSpace(action) == "" {
		return fmt.Errorf("admin audit: actor and action are required")
	}
	raw := []byte("{}")
	if details != nil {
		b, err := json.Marshal(details)
		if err != nil {
			return fmt.Errorf("admin audit: details: %w", err)
		}
		raw = b
	}
	var tenant any
	if tenantID != "" {
		tenant = tenantID
	}
	if _, err := q.Exec(ctx, `INSERT INTO admin_audit_log (actor, action, tenant_id, details) VALUES ($1, $2, $3, $4::jsonb)`,
		actor, action, tenant, string(raw)); err != nil {
		return fmt.Errorf("admin audit: insert: %w", err)
	}
	return nil
}

// licenseKeyHash is the hex SHA-256 of a license key (the raw key never reaches Postgres).
func licenseKeyHash(key string) string {
	sum := sha256.Sum256([]byte(key))
	return hex.EncodeToString(sum[:])
}

// keyLast4 returns the last four key characters (dashes ignored), for support lookups.
func keyLast4(key string) string {
	k := strings.ReplaceAll(key, "-", "")
	if len(k) <= 4 {
		return ""
	}
	return k[len(k)-4:]
}

func fingerprintJSON(fp license.Fingerprint) string {
	if len(fp) == 0 {
		return "{}"
	}
	raw, err := json.Marshal(fp)
	if err != nil {
		return "{}"
	}
	return string(raw)
}

// tsOrNil maps the zero time to SQL NULL.
func tsOrNil(t time.Time) any {
	if t.IsZero() {
		return nil
	}
	return t.UTC()
}
