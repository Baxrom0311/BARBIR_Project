package db

import (
	"context"
	"encoding/json"
	"errors"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
)

// Device onboarding codes (migration 035). See handlers/device_codes.go for the protocol.

// ErrDeviceCodeNotFound: no row for the device_code hash / no live row for the user code.
var ErrDeviceCodeNotFound = errors.New("device code not found")

// ErrUserCodeTaken: the random user code clashed with a live one (the caller retries with a new code).
var ErrUserCodeTaken = errors.New("user code taken")

// Device code states. Expiry is expires_at, never a stored state.
const (
	DeviceCodePending  = "pending"
	DeviceCodeApproved = "approved"
	DeviceCodeDenied   = "denied"
	DeviceCodeConsumed = "consumed"
)

// DeviceCode is one onboarding request. The device_code secret itself is never stored or returned.
type DeviceCode struct {
	ID              string
	UserCode        string
	DeviceID        string
	DeviceName      string
	Kind            string
	FingerprintHash string
	IPMasked        string
	Status          string
	AccountID       string
	ShopID          string
	BusinessType    string
	PlanCode        string
	CreatedAt       time.Time
	ExpiresAt       time.Time
}

// DeviceCodeDecision is what the approving owner chose.
type DeviceCodeDecision struct {
	AccountID    string
	ShopID       string
	StoreName    string // tenant name when the tenant row has none yet
	BusinessType string
	PlanCode     string
	Actor        string // audit actor ("account:<id>")
	IPMasked     string // approver's masked IP (audit only)
}

// DeviceCodeStore is implemented by the PostgreSQL Store only.
type DeviceCodeStore interface {
	// CreateDeviceCode stores a new pending code; ErrUserCodeTaken when its user code clashes with a live one.
	CreateDeviceCode(ctx context.Context, dc DeviceCode, deviceCodeHash []byte) (DeviceCode, error)
	// DeviceCodeByHash finds a code by the SHA-256 of its device_code (any state, expired included).
	DeviceCodeByHash(ctx context.Context, deviceCodeHash []byte) (DeviceCode, error)
	// LiveDeviceCode finds the pending, unexpired code with this user code.
	LiveDeviceCode(ctx context.Context, userCode string, now time.Time) (DeviceCode, error)
	// ApproveDeviceCode moves a pending, unexpired code to approved, records the tenant's business type and plan
	// and writes an admin_audit_log row, in one transaction. false: the code is no longer pending / expired.
	ApproveDeviceCode(ctx context.Context, id string, d DeviceCodeDecision, now time.Time) (bool, error)
	// DenyDeviceCode moves a pending, unexpired code to denied (audited). false: not pending / expired.
	DenyDeviceCode(ctx context.Context, id, accountID, actor, ipMasked string, now time.Time) (bool, error)
	// ConsumeDeviceCode moves an approved code to consumed (delivered once). false: not approved.
	ConsumeDeviceCode(ctx context.Context, id string, now time.Time) (bool, error)
	// UnconsumeDeviceCode returns a consumed code to approved (credential minting failed; the kassa may retry).
	UnconsumeDeviceCode(ctx context.Context, id string) error
	// PurgeDeviceCodes deletes codes that expired before cutoff and returns how many.
	PurgeDeviceCodes(ctx context.Context, cutoff time.Time) (int, error)
}

const deviceCodeCols = `id::text, user_code, device_id, device_name, kind, fingerprint_hash, ip_masked, status,
	COALESCE(account_id::text, ''), COALESCE(shop_id, ''), COALESCE(business_type, ''), COALESCE(plan_code, ''),
	created_at, expires_at`

func scanDeviceCode(row pgx.Row) (DeviceCode, error) {
	var d DeviceCode
	err := row.Scan(&d.ID, &d.UserCode, &d.DeviceID, &d.DeviceName, &d.Kind, &d.FingerprintHash, &d.IPMasked, &d.Status,
		&d.AccountID, &d.ShopID, &d.BusinessType, &d.PlanCode, &d.CreatedAt, &d.ExpiresAt)
	if errors.Is(err, pgx.ErrNoRows) {
		return DeviceCode{}, ErrDeviceCodeNotFound
	}
	return d, err
}

func (s *Store) CreateDeviceCode(ctx context.Context, dc DeviceCode, deviceCodeHash []byte) (DeviceCode, error) {
	ctx = WithRLSBypass(ctx) // RLS: device onboarding: the code is found before any shop is known
	row := s.pool.QueryRow(ctx, `
INSERT INTO device_codes (device_code_hash, user_code, device_id, device_name, kind, fingerprint_hash, ip_masked, created_at, expires_at)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
RETURNING `+deviceCodeCols,
		deviceCodeHash, dc.UserCode, dc.DeviceID, dc.DeviceName, dc.Kind, dc.FingerprintHash, dc.IPMasked, dc.CreatedAt, dc.ExpiresAt)
	out, err := scanDeviceCode(row)
	var pgErr *pgconn.PgError
	if errors.As(err, &pgErr) && pgErr.Code == "23505" && pgErr.ConstraintName == "idx_device_codes_live_user_code" {
		return DeviceCode{}, ErrUserCodeTaken
	}
	return out, err
}

func (s *Store) DeviceCodeByHash(ctx context.Context, deviceCodeHash []byte) (DeviceCode, error) {
	ctx = WithRLSBypass(ctx) // RLS: device onboarding: the code is found before any shop is known
	return scanDeviceCode(s.pool.QueryRow(ctx, `SELECT `+deviceCodeCols+` FROM device_codes WHERE device_code_hash = $1`, deviceCodeHash))
}

func (s *Store) LiveDeviceCode(ctx context.Context, userCode string, now time.Time) (DeviceCode, error) {
	ctx = WithRLSBypass(ctx) // RLS: device onboarding: the code is found before any shop is known
	return scanDeviceCode(s.pool.QueryRow(ctx, `SELECT `+deviceCodeCols+` FROM device_codes
		WHERE user_code = $1 AND status = 'pending' AND expires_at > $2`, userCode, now))
}

func auditDeviceCode(ctx context.Context, tx pgx.Tx, actor, action, tenant string, details map[string]any) error {
	raw, err := json.Marshal(details)
	if err != nil {
		return err
	}
	var t any
	if tenant != "" {
		t = tenant
	}
	_, err = tx.Exec(ctx, `INSERT INTO admin_audit_log (actor, action, tenant_id, details) VALUES ($1, $2, $3, $4::jsonb)`,
		actor, action, t, string(raw))
	return err
}

func (s *Store) ApproveDeviceCode(ctx context.Context, id string, d DeviceCodeDecision, now time.Time) (bool, error) {
	ctx = WithRLSBypass(ctx) // RLS: device onboarding: the code is found before any shop is known
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return false, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	var deviceID, deviceName string
	err = tx.QueryRow(ctx, `
UPDATE device_codes
SET status = 'approved', account_id = $2::uuid, shop_id = $3, business_type = $4, plan_code = $5, decided_at = $6
WHERE id = $1::uuid AND status = 'pending' AND expires_at > $6
RETURNING device_id, device_name`, id, d.AccountID, d.ShopID, d.BusinessType, d.PlanCode, now).Scan(&deviceID, &deviceName)
	if errors.Is(err, pgx.ErrNoRows) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	// The tenant row: a new shop starts as 'trial'; an existing one keeps its status and owner and gets the
	// chosen business type and plan (the plan is only a recorded choice until billing exists).
	if _, err := tx.Exec(ctx, `
INSERT INTO tenants (id, name, owner_account_id, status, plan_code, business_type)
VALUES ($1, $2, $3::uuid, 'trial', $4, $5)
ON CONFLICT (id) DO UPDATE SET
    name             = CASE WHEN tenants.name = '' THEN EXCLUDED.name ELSE tenants.name END,
    owner_account_id = COALESCE(tenants.owner_account_id, EXCLUDED.owner_account_id),
    plan_code        = EXCLUDED.plan_code,
    business_type    = EXCLUDED.business_type,
    updated_at       = NOW()`, d.ShopID, d.StoreName, d.AccountID, d.PlanCode, d.BusinessType); err != nil {
		return false, err
	}
	if err := auditDeviceCode(ctx, tx, d.Actor, "device_code.approve", d.ShopID, map[string]any{
		"device_code_id": id, "device_id": deviceID, "device_name": deviceName, "business_type": d.BusinessType,
		"plan": d.PlanCode, "ip": d.IPMasked,
	}); err != nil {
		return false, err
	}
	return true, tx.Commit(ctx)
}

func (s *Store) DenyDeviceCode(ctx context.Context, id, accountID, actor, ipMasked string, now time.Time) (bool, error) {
	ctx = WithRLSBypass(ctx) // RLS: device onboarding: the code is found before any shop is known
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return false, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	var deviceID string
	err = tx.QueryRow(ctx, `
UPDATE device_codes SET status = 'denied', account_id = $2::uuid, decided_at = $3
WHERE id = $1::uuid AND status = 'pending' AND expires_at > $3
RETURNING device_id`, id, accountID, now).Scan(&deviceID)
	if errors.Is(err, pgx.ErrNoRows) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	if err := auditDeviceCode(ctx, tx, actor, "device_code.deny", "", map[string]any{
		"device_code_id": id, "device_id": deviceID, "ip": ipMasked,
	}); err != nil {
		return false, err
	}
	return true, tx.Commit(ctx)
}

func (s *Store) ConsumeDeviceCode(ctx context.Context, id string, now time.Time) (bool, error) {
	ctx = WithRLSBypass(ctx) // RLS: device onboarding: the code is found before any shop is known
	tag, err := s.pool.Exec(ctx, `UPDATE device_codes SET status = 'consumed', consumed_at = $2
		WHERE id = $1::uuid AND status = 'approved'`, id, now)
	if err != nil {
		return false, err
	}
	return tag.RowsAffected() == 1, nil
}

func (s *Store) UnconsumeDeviceCode(ctx context.Context, id string) error {
	ctx = WithRLSBypass(ctx) // RLS: device onboarding: the code is found before any shop is known
	_, err := s.pool.Exec(ctx, `UPDATE device_codes SET status = 'approved', consumed_at = NULL
		WHERE id = $1::uuid AND status = 'consumed'`, id)
	return err
}

func (s *Store) PurgeDeviceCodes(ctx context.Context, cutoff time.Time) (int, error) {
	ctx = WithRLSBypass(ctx) // RLS: janitor over every shop
	tag, err := s.pool.Exec(ctx, `DELETE FROM device_codes WHERE expires_at < $1`, cutoff)
	if err != nil {
		return 0, err
	}
	return int(tag.RowsAffected()), nil
}
