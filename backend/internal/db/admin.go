package db

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
)

// Vendor admin panel store (migration 036 + the control-plane tables of 029). These are vendor-level, cross-shop
// queries: every method takes the shop it acts on as an explicit argument (never from the request context) and
// is only reachable through the admin gate (LICENSE_ADMIN_TOKEN or an admin session).

// Admin roles, weakest first.
const (
	AdminRoleReadonly = "readonly"
	AdminRoleSupport  = "support"
	AdminRoleOwner    = "owner"
)

// AdminRoleRank orders the roles (0 = unknown).
func AdminRoleRank(role string) int {
	switch role {
	case AdminRoleReadonly:
		return 1
	case AdminRoleSupport:
		return 2
	case AdminRoleOwner:
		return 3
	}
	return 0
}

var (
	ErrAdminNotFound        = errors.New("admin_not_found")
	ErrAdminEmailTaken      = errors.New("admin_email_taken")
	ErrAdminSessionNotFound = errors.New("admin_session_not_found")
	ErrLastOwner            = errors.New("last_owner")
	ErrTenantNotFound       = errors.New("tenant_not_found")
	ErrUnknownPlan          = errors.New("unknown_plan")
)

// AdminUser is one vendor admin. Secrets never leave the store layer in JSON.
type AdminUser struct {
	ID           string     `json:"id"`
	Email        string     `json:"email"`
	Name         string     `json:"name"`
	Role         string     `json:"role"`
	TOTPEnabled  bool       `json:"totp_enabled"`
	Disabled     bool       `json:"disabled"`
	CreatedAt    time.Time  `json:"created_at"`
	LastLoginAt  *time.Time `json:"last_login_at"`
	PasswordHash string     `json:"-"`
	TOTPSecret   string     `json:"-"`
	TOTPLastStep int64      `json:"-"`
}

// AdminSession is one admin cookie session (only the token's SHA-256 is stored).
type AdminSession struct {
	ID        string
	AdminID   string
	CreatedAt time.Time
	LastSeen  time.Time
	ExpiresAt time.Time
	Revoked   bool
	IP        string
	UA        string
}

// AdminUserUpdate: nil fields are left alone.
type AdminUserUpdate struct {
	Name         *string
	Role         *string
	Disabled     *bool
	PasswordHash *string
	ResetTOTP    bool
}

// AdminStore is implemented by the PostgreSQL Store.
type AdminStore interface {
	CreateAdminUser(ctx context.Context, u AdminUser) (AdminUser, error)
	AdminUserByEmail(ctx context.Context, email string) (AdminUser, error)
	AdminUserByID(ctx context.Context, id string) (AdminUser, error)
	ListAdminUsers(ctx context.Context) ([]AdminUser, error)
	UpdateAdminUser(ctx context.Context, id string, upd AdminUserUpdate, actor string, details map[string]any) (AdminUser, error)
	SetAdminTOTPSecret(ctx context.Context, id, sealed string) error
	EnableAdminTOTP(ctx context.Context, id string, step int64) error
	UseAdminTOTPStep(ctx context.Context, id string, step int64) (bool, error)
	TouchAdminLogin(ctx context.Context, id string, at time.Time) error
	CreateAdminSession(ctx context.Context, s AdminSession, tokenHash []byte) (string, error)
	LookupAdminSession(ctx context.Context, tokenHash []byte) (AdminSession, AdminUser, error)
	TouchAdminSession(ctx context.Context, id string, at time.Time) error
	RevokeAdminSession(ctx context.Context, id string, at time.Time) error
	CleanupAdminSessions(ctx context.Context, before time.Time) (int64, error)

	ListTenants(ctx context.Context, f TenantFilter) ([]TenantRow, error)
	GetTenant(ctx context.Context, shopID string) (TenantRow, error)
	UpdateTenant(ctx context.Context, shopID string, upd TenantUpdate, actor string, details map[string]any) (TenantRow, TenantRow, error)
	TenantLicenses(ctx context.Context, shopID string) ([]TenantLicense, error)
	TenantSyncRejections(ctx context.Context, shopID string, limit int) ([]SyncRejection, error)
	ListPlans(ctx context.Context) ([]Plan, error)
	ListAdminAudit(ctx context.Context, f AuditFilter) ([]AuditEntry, error)
	AppendAdminAudit(ctx context.Context, actor, action, tenantID string, details any) error
}

const adminUserCols = `id::text, email, name, role, totp_enabled, disabled, created_at, last_login_at, password_hash, totp_secret, totp_last_step`

func scanAdminUser(row pgx.Row) (AdminUser, error) {
	var u AdminUser
	err := row.Scan(&u.ID, &u.Email, &u.Name, &u.Role, &u.TOTPEnabled, &u.Disabled, &u.CreatedAt, &u.LastLoginAt,
		&u.PasswordHash, &u.TOTPSecret, &u.TOTPLastStep)
	if errors.Is(err, pgx.ErrNoRows) {
		return AdminUser{}, ErrAdminNotFound
	}
	return u, err
}

// NormalizeAdminEmail lower-cases and trims an email; "" when it does not look like one.
func NormalizeAdminEmail(raw string) string {
	e := strings.ToLower(strings.TrimSpace(raw))
	at := strings.LastIndexByte(e, '@')
	if len(e) > 254 || at < 1 || at == len(e)-1 || strings.ContainsAny(e, " \t\r\n<>\"',;") || !strings.Contains(e[at:], ".") {
		return ""
	}
	return e
}

func (s *Store) CreateAdminUser(ctx context.Context, u AdminUser) (AdminUser, error) {
	ctx = WithRLSBypass(ctx) // RLS: admin accounts / sessions / audit are platform data, not shop data
	email := NormalizeAdminEmail(u.Email)
	if email == "" || AdminRoleRank(u.Role) == 0 || u.PasswordHash == "" {
		return AdminUser{}, fmt.Errorf("create admin: invalid email, role or password hash")
	}
	out, err := scanAdminUser(s.pool.QueryRow(ctx, `
		INSERT INTO admin_users (email, name, password_hash, role) VALUES ($1, $2, $3, $4)
		RETURNING `+adminUserCols, email, strings.TrimSpace(u.Name), u.PasswordHash, u.Role))
	var pgErr *pgconn.PgError
	if errors.As(err, &pgErr) && pgErr.Code == "23505" {
		return AdminUser{}, ErrAdminEmailTaken
	}
	return out, err
}

func (s *Store) AdminUserByEmail(ctx context.Context, email string) (AdminUser, error) {
	ctx = WithRLSBypass(ctx) // RLS: admin accounts / sessions / audit are platform data, not shop data
	e := NormalizeAdminEmail(email)
	if e == "" {
		return AdminUser{}, ErrAdminNotFound
	}
	return scanAdminUser(s.pool.QueryRow(ctx, `SELECT `+adminUserCols+` FROM admin_users WHERE email = $1`, e))
}

func (s *Store) AdminUserByID(ctx context.Context, id string) (AdminUser, error) {
	ctx = WithRLSBypass(ctx) // RLS: admin accounts / sessions / audit are platform data, not shop data
	if !isUUID(id) {
		return AdminUser{}, ErrAdminNotFound
	}
	return scanAdminUser(s.pool.QueryRow(ctx, `SELECT `+adminUserCols+` FROM admin_users WHERE id = $1::uuid`, id))
}

func (s *Store) ListAdminUsers(ctx context.Context) ([]AdminUser, error) {
	ctx = WithRLSBypass(ctx) // RLS: admin accounts / sessions / audit are platform data, not shop data
	rows, err := s.pool.Query(ctx, `SELECT `+adminUserCols+` FROM admin_users ORDER BY disabled, created_at, email`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []AdminUser{}
	for rows.Next() {
		u, err := scanAdminUser(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, u)
	}
	return out, rows.Err()
}

// UpdateAdminUser applies upd in one transaction with its audit entry. Disabling an admin (or resetting the
// password) revokes all of their sessions. The last enabled owner can be neither demoted nor disabled.
func (s *Store) UpdateAdminUser(ctx context.Context, id string, upd AdminUserUpdate, actor string, details map[string]any) (AdminUser, error) {
	ctx = WithRLSBypass(ctx) // RLS: admin accounts / sessions / audit are platform data, not shop data
	if !isUUID(id) {
		return AdminUser{}, ErrAdminNotFound
	}
	if upd.Role != nil && AdminRoleRank(*upd.Role) == 0 {
		return AdminUser{}, fmt.Errorf("update admin: invalid role")
	}
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return AdminUser{}, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	// Serialize owner changes so two concurrent demotions cannot both pass the last-owner check.
	if _, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock($1)`, adminLockKey); err != nil {
		return AdminUser{}, err
	}
	before, err := scanAdminUser(tx.QueryRow(ctx, `SELECT `+adminUserCols+` FROM admin_users WHERE id = $1::uuid FOR UPDATE`, id))
	if err != nil {
		return AdminUser{}, err
	}
	losesOwner := before.Role == AdminRoleOwner && !before.Disabled &&
		((upd.Role != nil && *upd.Role != AdminRoleOwner) || (upd.Disabled != nil && *upd.Disabled))
	if losesOwner {
		var owners int
		if err := tx.QueryRow(ctx, `SELECT COUNT(*) FROM admin_users WHERE role = 'owner' AND NOT disabled AND id <> $1::uuid`, id).Scan(&owners); err != nil {
			return AdminUser{}, err
		}
		if owners == 0 {
			return AdminUser{}, ErrLastOwner
		}
	}
	after, err := scanAdminUser(tx.QueryRow(ctx, `
		UPDATE admin_users SET
		    name           = COALESCE($2, name),
		    role           = COALESCE($3, role),
		    disabled       = COALESCE($4, disabled),
		    password_hash  = COALESCE($5, password_hash),
		    totp_secret    = CASE WHEN $6 THEN '' ELSE totp_secret END,
		    totp_enabled   = CASE WHEN $6 THEN FALSE ELSE totp_enabled END,
		    totp_last_step = CASE WHEN $6 THEN 0 ELSE totp_last_step END
		WHERE id = $1::uuid
		RETURNING `+adminUserCols, id, upd.Name, upd.Role, upd.Disabled, upd.PasswordHash, upd.ResetTOTP))
	if err != nil {
		return AdminUser{}, err
	}
	if (upd.Disabled != nil && *upd.Disabled) || upd.PasswordHash != nil || upd.ResetTOTP {
		if _, err := tx.Exec(ctx, `UPDATE admin_sessions SET revoked_at = NOW() WHERE admin_id = $1::uuid AND revoked_at IS NULL`, id); err != nil {
			return AdminUser{}, err
		}
	}
	if details == nil {
		details = map[string]any{}
	}
	details["admin_id"] = id
	details["email"] = after.Email
	details["before"] = map[string]any{"name": before.Name, "role": before.Role, "disabled": before.Disabled, "totp_enabled": before.TOTPEnabled}
	details["after"] = map[string]any{"name": after.Name, "role": after.Role, "disabled": after.Disabled, "totp_enabled": after.TOTPEnabled}
	if upd.PasswordHash != nil {
		details["password_reset"] = true
	}
	if err := appendAdminAudit(ctx, tx, actor, "admin_user.update", "", details); err != nil {
		return AdminUser{}, err
	}
	if err := tx.Commit(ctx); err != nil {
		return AdminUser{}, err
	}
	return after, nil
}

// adminLockKey serializes admin role changes.
const adminLockKey int64 = 7461590291

// SetAdminTOTPSecret stores a new (sealed) pending secret; TOTP stays off until EnableAdminTOTP.
func (s *Store) SetAdminTOTPSecret(ctx context.Context, id, sealed string) error {
	ctx = WithRLSBypass(ctx) // RLS: admin accounts / sessions / audit are platform data, not shop data
	if !isUUID(id) {
		return ErrAdminNotFound
	}
	tag, err := s.pool.Exec(ctx, `UPDATE admin_users SET totp_secret = $2, totp_enabled = FALSE, totp_last_step = 0 WHERE id = $1::uuid`, id, sealed)
	if err == nil && tag.RowsAffected() == 0 {
		return ErrAdminNotFound
	}
	return err
}

// EnableAdminTOTP switches TOTP on after the first verified code (that step becomes the last used one).
func (s *Store) EnableAdminTOTP(ctx context.Context, id string, step int64) error {
	ctx = WithRLSBypass(ctx) // RLS: admin accounts / sessions / audit are platform data, not shop data
	if !isUUID(id) {
		return ErrAdminNotFound
	}
	tag, err := s.pool.Exec(ctx, `UPDATE admin_users SET totp_enabled = TRUE, totp_last_step = $2 WHERE id = $1::uuid AND totp_secret <> ''`, id, step)
	if err == nil && tag.RowsAffected() == 0 {
		return ErrAdminNotFound
	}
	return err
}

// UseAdminTOTPStep consumes a TOTP step: false when that step (or a newer one) was already used (replay).
func (s *Store) UseAdminTOTPStep(ctx context.Context, id string, step int64) (bool, error) {
	ctx = WithRLSBypass(ctx) // RLS: admin accounts / sessions / audit are platform data, not shop data
	if !isUUID(id) {
		return false, ErrAdminNotFound
	}
	tag, err := s.pool.Exec(ctx, `UPDATE admin_users SET totp_last_step = $2 WHERE id = $1::uuid AND totp_last_step < $2`, id, step)
	if err != nil {
		return false, err
	}
	return tag.RowsAffected() == 1, nil
}

func (s *Store) TouchAdminLogin(ctx context.Context, id string, at time.Time) error {
	ctx = WithRLSBypass(ctx) // RLS: admin accounts / sessions / audit are platform data, not shop data
	if !isUUID(id) {
		return nil
	}
	_, err := s.pool.Exec(ctx, `UPDATE admin_users SET last_login_at = $2 WHERE id = $1::uuid`, id, at)
	return err
}

func (s *Store) CreateAdminSession(ctx context.Context, sess AdminSession, tokenHash []byte) (string, error) {
	ctx = WithRLSBypass(ctx) // RLS: admin accounts / sessions / audit are platform data, not shop data
	if !isUUID(sess.AdminID) || len(tokenHash) != 32 {
		return "", fmt.Errorf("create admin session: invalid admin id or token hash")
	}
	var id string
	err := s.pool.QueryRow(ctx, `
		INSERT INTO admin_sessions (token_hash, admin_id, created_at, last_seen, expires_at, ip, ua)
		VALUES ($1, $2::uuid, $3, $3, $4, $5, $6) RETURNING id::text`,
		tokenHash, sess.AdminID, sess.CreatedAt, sess.ExpiresAt, sess.IP, sess.UA).Scan(&id)
	return id, err
}

// LookupAdminSession returns the session of a token hash with its admin (revoked / expired sessions are returned
// too; the caller decides).
func (s *Store) LookupAdminSession(ctx context.Context, tokenHash []byte) (AdminSession, AdminUser, error) {
	ctx = WithRLSBypass(ctx) // RLS: admin accounts / sessions / audit are platform data, not shop data
	var sess AdminSession
	var u AdminUser
	err := s.pool.QueryRow(ctx, `
		SELECT s.id::text, s.admin_id::text, s.created_at, s.last_seen, s.expires_at, s.revoked_at IS NOT NULL, s.ip, s.ua,
		       u.id::text, u.email, u.name, u.role, u.totp_enabled, u.disabled, u.created_at, u.last_login_at,
		       u.password_hash, u.totp_secret, u.totp_last_step
		FROM admin_sessions s JOIN admin_users u ON u.id = s.admin_id
		WHERE s.token_hash = $1`, tokenHash).
		Scan(&sess.ID, &sess.AdminID, &sess.CreatedAt, &sess.LastSeen, &sess.ExpiresAt, &sess.Revoked, &sess.IP, &sess.UA,
			&u.ID, &u.Email, &u.Name, &u.Role, &u.TOTPEnabled, &u.Disabled, &u.CreatedAt, &u.LastLoginAt,
			&u.PasswordHash, &u.TOTPSecret, &u.TOTPLastStep)
	if errors.Is(err, pgx.ErrNoRows) {
		return AdminSession{}, AdminUser{}, ErrAdminSessionNotFound
	}
	return sess, u, err
}

func (s *Store) TouchAdminSession(ctx context.Context, id string, at time.Time) error {
	ctx = WithRLSBypass(ctx) // RLS: admin accounts / sessions / audit are platform data, not shop data
	if !isUUID(id) {
		return nil
	}
	_, err := s.pool.Exec(ctx, `UPDATE admin_sessions SET last_seen = $2 WHERE id = $1::uuid AND revoked_at IS NULL`, id, at)
	return err
}

func (s *Store) RevokeAdminSession(ctx context.Context, id string, at time.Time) error {
	ctx = WithRLSBypass(ctx) // RLS: admin accounts / sessions / audit are platform data, not shop data
	if !isUUID(id) {
		return nil
	}
	_, err := s.pool.Exec(ctx, `UPDATE admin_sessions SET revoked_at = COALESCE(revoked_at, $2) WHERE id = $1::uuid`, id, at)
	return err
}

// CleanupAdminSessions deletes sessions that expired (or were revoked) before the given time.
func (s *Store) CleanupAdminSessions(ctx context.Context, before time.Time) (int64, error) {
	ctx = WithRLSBypass(ctx) // RLS: admin accounts / sessions / audit are platform data, not shop data
	tag, err := s.pool.Exec(ctx, `DELETE FROM admin_sessions WHERE expires_at < $1 OR revoked_at < $1`, before)
	if err != nil {
		return 0, err
	}
	return tag.RowsAffected(), nil
}

// ---- tenants ----

// TenantRow is one customer (shop) as the admin panel lists it. Registered is false for a shop that has data
// (an account link or a device) but no tenants row yet: it is listed anyway, so no customer is ever invisible.
type TenantRow struct {
	ShopID        string     `json:"shop_id"`
	Registered    bool       `json:"registered"`
	Name          string     `json:"name"`
	Status        string     `json:"status"`
	PlanCode      string     `json:"plan_code"`
	BusinessType  string     `json:"business_type"`
	Notes         string     `json:"notes"`
	OwnerPhone    string     `json:"owner_phone"`
	CreatedAt     *time.Time `json:"created_at"`
	Devices       int64      `json:"devices"`
	LastSeen      *time.Time `json:"last_seen"`
	OpenAlerts    int64      `json:"open_alerts"`
	OpenCritical  int64      `json:"open_critical"`
	Sales7d       int64      `json:"sales_7d"`
	Revenue7dUZS  int64      `json:"revenue_7d_uzs"`
	TenantUpdated *time.Time `json:"updated_at"`
}

// TenantFilter narrows ListTenants. Q matches the shop id, name or owner phone (case-insensitive substring).
type TenantFilter struct {
	ShopID string
	Status string
	Plan   string
	Q      string
	Limit  int
}

// TenantUpdate: nil fields are left alone; PlanCode "" clears the plan.
type TenantUpdate struct {
	Status   *string
	PlanCode *string
	Notes    *string
}

// TenantStatuses are the values allowed by migration 029.
var TenantStatuses = []string{"lead", "trial", "active", "past_due", "suspended", "churned"}

// ValidTenantStatus reports whether s is a tenants.status value.
func ValidTenantStatus(s string) bool {
	for _, v := range TenantStatuses {
		if v == s {
			return true
		}
	}
	return false
}

const tenantsSQL = `
WITH ids AS (
    SELECT id AS shop_id FROM tenants
    UNION SELECT shop_id FROM account_shops WHERE shop_id <> ''
    UNION SELECT shop_id FROM devices WHERE shop_id <> ''
),
acct AS (
    SELECT DISTINCT ON (shop_id) shop_id, account_id, store_name, linked_at
    FROM account_shops ORDER BY shop_id, linked_at, account_id
),
dev AS (
    SELECT d.shop_id, COUNT(*) AS n, MAX(GREATEST(d.last_seen, h.last_seen)) AS last_seen, MIN(d.first_seen) AS first_seen
    FROM devices d LEFT JOIN device_heartbeats h ON h.shop_id = d.shop_id AND h.device_id = d.device_id
    GROUP BY d.shop_id
),
al AS (
    SELECT shop_id, COUNT(*) AS n, COUNT(*) FILTER (WHERE severity = 'critical') AS crit
    FROM alerts WHERE resolved_at IS NULL GROUP BY shop_id
),
sl AS (
    SELECT shop_id, COUNT(*) AS n, COALESCE(SUM(total_uzs), 0)::bigint AS total
    FROM sales WHERE created_ts >= NOW() - INTERVAL '7 days' AND is_refund = FALSE GROUP BY shop_id
),
x AS (
    SELECT ids.shop_id, t.id IS NOT NULL AS registered,
           COALESCE(NULLIF(t.name, ''), acct.store_name, '') AS name,
           COALESCE(t.status, CASE WHEN ids.shop_id LIKE 'trial-%' THEN 'trial' ELSE 'active' END) AS status,
           COALESCE(t.plan_code, '') AS plan_code, COALESCE(t.business_type, '') AS business_type,
           COALESCE(t.notes, '') AS notes, COALESCE(ow.phone, ac.phone, '') AS phone,
           COALESCE(t.created_at, acct.linked_at, dev.first_seen) AS created_at,
           COALESCE(dev.n, 0) AS devices, dev.last_seen, COALESCE(al.n, 0) AS open_alerts, COALESCE(al.crit, 0) AS open_critical,
           COALESCE(sl.n, 0) AS sales_7d, COALESCE(sl.total, 0) AS revenue_7d, t.updated_at
    FROM ids
    LEFT JOIN tenants t ON t.id = ids.shop_id
    LEFT JOIN acct ON acct.shop_id = ids.shop_id
    LEFT JOIN accounts ow ON ow.id = t.owner_account_id
    LEFT JOIN accounts ac ON ac.id = acct.account_id
    LEFT JOIN dev ON dev.shop_id = ids.shop_id
    LEFT JOIN al ON al.shop_id = ids.shop_id
    LEFT JOIN sl ON sl.shop_id = ids.shop_id
)
SELECT shop_id, registered, name, status, plan_code, business_type, notes, phone, created_at, devices, last_seen,
       open_alerts, open_critical, sales_7d, revenue_7d, updated_at
FROM x
WHERE ($1 = '' OR shop_id = $1)
  AND ($2 = '' OR status = $2)
  AND ($3 = '' OR plan_code = $3)
  AND ($4 = '' OR shop_id ILIKE $4 ESCAPE '\' OR name ILIKE $4 ESCAPE '\' OR phone ILIKE $4 ESCAPE '\')
ORDER BY last_seen DESC NULLS LAST, created_at DESC NULLS LAST, shop_id
LIMIT $5`

// likePattern wraps q for a substring ILIKE with its wildcards escaped ("" stays "").
func likePattern(q string) string {
	q = strings.TrimSpace(q)
	if q == "" {
		return ""
	}
	r := strings.NewReplacer(`\`, `\\`, `%`, `\%`, `_`, `\_`)
	return "%" + r.Replace(q) + "%"
}

func (s *Store) ListTenants(ctx context.Context, f TenantFilter) ([]TenantRow, error) {
	ctx = WithRLSBypass(ctx) // RLS: vendor admin panel, reads / changes any shop by design
	limit := f.Limit
	if limit <= 0 || limit > 5000 {
		limit = 5000
	}
	rows, err := s.pool.Query(ctx, tenantsSQL, f.ShopID, f.Status, f.Plan, likePattern(f.Q), limit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []TenantRow{}
	for rows.Next() {
		var t TenantRow
		if err := rows.Scan(&t.ShopID, &t.Registered, &t.Name, &t.Status, &t.PlanCode, &t.BusinessType, &t.Notes, &t.OwnerPhone,
			&t.CreatedAt, &t.Devices, &t.LastSeen, &t.OpenAlerts, &t.OpenCritical, &t.Sales7d, &t.Revenue7dUZS, &t.TenantUpdated); err != nil {
			return nil, err
		}
		out = append(out, t)
	}
	return out, rows.Err()
}

func (s *Store) GetTenant(ctx context.Context, shopID string) (TenantRow, error) {
	ctx = WithRLSBypass(ctx) // RLS: vendor admin panel, reads / changes any shop by design
	if strings.TrimSpace(shopID) == "" {
		return TenantRow{}, ErrTenantNotFound
	}
	list, err := s.ListTenants(ctx, TenantFilter{ShopID: shopID, Limit: 1})
	if err != nil {
		return TenantRow{}, err
	}
	if len(list) == 0 {
		return TenantRow{}, ErrTenantNotFound
	}
	return list[0], nil
}

// UpdateTenant changes status / plan / notes of a known shop in one transaction with its audit entry. A shop
// that has data but no tenants row yet gets one first. Returns the row before and after.
func (s *Store) UpdateTenant(ctx context.Context, shopID string, upd TenantUpdate, actor string, details map[string]any) (TenantRow, TenantRow, error) {
	ctx = WithRLSBypass(ctx) // RLS: vendor admin panel, reads / changes any shop by design
	before, err := s.GetTenant(ctx, shopID)
	if err != nil {
		return TenantRow{}, TenantRow{}, err
	}
	if upd.Status != nil && !ValidTenantStatus(*upd.Status) {
		return TenantRow{}, TenantRow{}, fmt.Errorf("update tenant: invalid status")
	}
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return TenantRow{}, TenantRow{}, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	if _, err := tx.Exec(ctx, `INSERT INTO tenants (id, name, status) VALUES ($1, $2, $3) ON CONFLICT (id) DO NOTHING`,
		shopID, before.Name, before.Status); err != nil {
		return TenantRow{}, TenantRow{}, err
	}
	var plan any // nil: keep; "": clear
	if upd.PlanCode != nil {
		plan = strings.TrimSpace(*upd.PlanCode)
	}
	if _, err := tx.Exec(ctx, `
		UPDATE tenants SET
		    status     = COALESCE($2, status),
		    plan_code  = CASE WHEN $3::text IS NULL THEN plan_code WHEN $3::text = '' THEN NULL ELSE $3::text END,
		    notes      = COALESCE($4, notes),
		    updated_at = NOW()
		WHERE id = $1`, shopID, upd.Status, plan, upd.Notes); err != nil {
		var pgErr *pgconn.PgError
		if errors.As(err, &pgErr) && pgErr.Code == "23503" {
			return TenantRow{}, TenantRow{}, ErrUnknownPlan
		}
		return TenantRow{}, TenantRow{}, err
	}
	if details == nil {
		details = map[string]any{}
	}
	changes := map[string]any{}
	if upd.Status != nil && *upd.Status != before.Status {
		changes["status"] = map[string]string{"from": before.Status, "to": *upd.Status}
	}
	if upd.PlanCode != nil && strings.TrimSpace(*upd.PlanCode) != before.PlanCode {
		changes["plan_code"] = map[string]string{"from": before.PlanCode, "to": strings.TrimSpace(*upd.PlanCode)}
	}
	if upd.Notes != nil && *upd.Notes != before.Notes {
		changes["notes"] = map[string]int{"from_len": len(before.Notes), "to_len": len(*upd.Notes)}
	}
	details["changes"] = changes
	if err := appendAdminAudit(ctx, tx, actor, "tenant.update", shopID, details); err != nil {
		return TenantRow{}, TenantRow{}, err
	}
	if err := tx.Commit(ctx); err != nil {
		return TenantRow{}, TenantRow{}, err
	}
	after, err := s.GetTenant(ctx, shopID)
	return before, after, err
}

// TenantLicense is one row of the Postgres license mirror (never the raw key: only its last four characters).
type TenantLicense struct {
	ID          string     `json:"id"`
	Kind        string     `json:"kind"`
	PlanCode    string     `json:"plan_code"`
	Status      string     `json:"status"`
	StartsAt    *time.Time `json:"starts_at"`
	ExpiresAt   *time.Time `json:"expires_at"`
	DeviceLimit int        `json:"device_limit"`
	Devices     int64      `json:"devices"`
	KeyLast4    string     `json:"key_last4"`
	Notes       string     `json:"notes"`
	CreatedAt   time.Time  `json:"created_at"`
}

func (s *Store) TenantLicenses(ctx context.Context, shopID string) ([]TenantLicense, error) {
	ctx = WithRLSBypass(ctx) // RLS: vendor admin panel, reads / changes any shop by design
	rows, err := s.pool.Query(ctx, `
		SELECT l.id, l.kind, COALESCE(l.plan_code, ''), l.status, l.starts_at, l.expires_at, l.device_limit,
		       (SELECT COUNT(*) FROM license_devices ld WHERE ld.license_id = l.id), l.key_last4, l.notes, l.created_at
		FROM licenses l WHERE l.tenant_id = $1 ORDER BY l.created_at DESC, l.id`, shopID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []TenantLicense{}
	for rows.Next() {
		var l TenantLicense
		if err := rows.Scan(&l.ID, &l.Kind, &l.PlanCode, &l.Status, &l.StartsAt, &l.ExpiresAt, &l.DeviceLimit, &l.Devices,
			&l.KeyLast4, &l.Notes, &l.CreatedAt); err != nil {
			return nil, err
		}
		out = append(out, l)
	}
	return out, rows.Err()
}

// SyncRejection is one push that had permanently rejected events (counts only, migration 033).
type SyncRejection struct {
	DeviceID  string    `json:"device_id"`
	Rejected  int       `json:"rejected"`
	CreatedAt time.Time `json:"created_at"`
}

func (s *Store) TenantSyncRejections(ctx context.Context, shopID string, limit int) ([]SyncRejection, error) {
	ctx = WithRLSBypass(ctx) // RLS: vendor admin panel, reads / changes any shop by design
	if limit <= 0 || limit > 200 {
		limit = 50
	}
	rows, err := s.pool.Query(ctx, `
		SELECT device_id, rejected, created_at FROM sync_rejections
		WHERE shop_id = $1 ORDER BY created_at DESC, id DESC LIMIT $2`, shopID, limit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []SyncRejection{}
	for rows.Next() {
		var r SyncRejection
		if err := rows.Scan(&r.DeviceID, &r.Rejected, &r.CreatedAt); err != nil {
			return nil, err
		}
		out = append(out, r)
	}
	return out, rows.Err()
}

// Plan is one tariff of the plans table (migration 029).
type Plan struct {
	Code       string `json:"code"`
	Name       string `json:"name"`
	PriceUZS   int64  `json:"price_uzs"`
	PeriodDays int    `json:"period_days"`
}

func (s *Store) ListPlans(ctx context.Context) ([]Plan, error) {
	ctx = WithRLSBypass(ctx) // RLS: vendor admin panel, reads / changes any shop by design
	rows, err := s.pool.Query(ctx, `SELECT code, name, price_uzs, period_days FROM plans ORDER BY price_uzs, code`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []Plan{}
	for rows.Next() {
		var p Plan
		if err := rows.Scan(&p.Code, &p.Name, &p.PriceUZS, &p.PeriodDays); err != nil {
			return nil, err
		}
		out = append(out, p)
	}
	return out, rows.Err()
}

// ---- audit ----

// AuditEntry is one admin_audit_log row.
type AuditEntry struct {
	ID       int64           `json:"id"`
	At       time.Time       `json:"at"`
	Actor    string          `json:"actor"`
	Action   string          `json:"action"`
	TenantID string          `json:"tenant_id"`
	Details  json.RawMessage `json:"details"`
}

// AuditFilter narrows ListAdminAudit; BeforeID pages backwards (newest first).
type AuditFilter struct {
	TenantID string
	Actor    string
	Action   string
	BeforeID int64
	Limit    int
}

func (s *Store) ListAdminAudit(ctx context.Context, f AuditFilter) ([]AuditEntry, error) {
	ctx = WithRLSBypass(ctx) // RLS: vendor admin panel, reads / changes any shop by design
	limit := f.Limit
	if limit <= 0 || limit > 500 {
		limit = 100
	}
	rows, err := s.pool.Query(ctx, `
		SELECT id, at, actor, action, COALESCE(tenant_id, ''), details FROM admin_audit_log
		WHERE ($1 = '' OR tenant_id = $1) AND ($2 = '' OR actor = $2) AND ($3 = '' OR action = $3) AND ($4 = 0 OR id < $4)
		ORDER BY id DESC LIMIT $5`, f.TenantID, f.Actor, f.Action, f.BeforeID, limit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []AuditEntry{}
	for rows.Next() {
		var e AuditEntry
		var raw []byte
		if err := rows.Scan(&e.ID, &e.At, &e.Actor, &e.Action, &e.TenantID, &raw); err != nil {
			return nil, err
		}
		e.Details = json.RawMessage(raw)
		out = append(out, e)
	}
	return out, rows.Err()
}
