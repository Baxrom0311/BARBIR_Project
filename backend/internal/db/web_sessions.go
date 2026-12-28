package db

import (
	"context"
	"errors"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"
)

// ErrWebSessionNotFound is returned by LookupWebSession for an unknown token hash.
var ErrWebSessionNotFound = errors.New("web session not found")

// MaxWebSessionsPerAccount caps the active website logins of one account (the oldest are revoked).
const MaxWebSessionsPerAccount = 20

// WebSession is one cookie login of the website. The token hash is never part of this struct.
type WebSession struct {
	ID        string
	AccountID string
	Phone     string
	CreatedAt time.Time
	LastSeen  time.Time
	ExpiresAt time.Time
	IPMasked  string
	UAShort   string
	Revoked   bool
}

// WebStore is implemented by the PostgreSQL Store only. All times are passed in by the caller (injectable clock).
type WebStore interface {
	// CreateWebSession stores a session for the account and revokes its oldest ones beyond MaxWebSessionsPerAccount.
	CreateWebSession(ctx context.Context, s WebSession, tokenHash []byte) (WebSession, error)
	// LookupWebSession finds a session by the SHA-256 of its token (revoked and expired ones included).
	LookupWebSession(ctx context.Context, tokenHash []byte) (WebSession, []byte, error)
	// ExtendWebSession moves last_seen / expires_at of a live session.
	ExtendWebSession(ctx context.Context, id string, lastSeen, expiresAt time.Time) error
	// ListWebSessions returns the account's sessions that are neither revoked nor expired at now, newest first.
	ListWebSessions(ctx context.Context, accountID string, now time.Time) ([]WebSession, error)
	// RevokeWebSession revokes one session of the account; false when the account has no such session.
	RevokeWebSession(ctx context.Context, accountID, id string, now time.Time) (bool, error)
	// PurgeWebSessions deletes sessions expired or revoked before cutoff and returns how many.
	PurgeWebSessions(ctx context.Context, cutoff time.Time) (int, error)
	// ShopDeviceCount counts the devices holding a slot of the shop (same rule as the 20-device cap).
	ShopDeviceCount(ctx context.Context, shopID string) (int, error)
	// CountAccountShopsSince counts shops linked to the account after since, not counting its first shop
	// (the one created at registration).
	CountAccountShopsSince(ctx context.Context, accountID string, since time.Time) (int, error)
}

func (s *Store) CreateWebSession(ctx context.Context, ws WebSession, tokenHash []byte) (WebSession, error) {
	ctx = WithRLSBypass(ctx) // RLS: website sessions belong to an account, not a shop
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return WebSession{}, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	err = tx.QueryRow(ctx, `
		INSERT INTO web_sessions (account_id, token_hash, created_at, last_seen, expires_at, ip_masked, ua_short)
		VALUES ($1::uuid, $2, $3, $3, $4, $5, $6) RETURNING id::text`,
		ws.AccountID, tokenHash, ws.CreatedAt, ws.ExpiresAt, ws.IPMasked, ws.UAShort).Scan(&ws.ID)
	if err != nil {
		return WebSession{}, err
	}
	ws.LastSeen = ws.CreatedAt
	if _, err = tx.Exec(ctx, `
		UPDATE web_sessions SET revoked_at = $2 WHERE account_id = $1::uuid AND revoked_at IS NULL AND id NOT IN (
			SELECT id FROM web_sessions WHERE account_id = $1::uuid AND revoked_at IS NULL
			ORDER BY created_at DESC, id LIMIT $3)`, ws.AccountID, ws.CreatedAt, MaxWebSessionsPerAccount); err != nil {
		return WebSession{}, err
	}
	if err = tx.Commit(ctx); err != nil {
		return WebSession{}, err
	}
	return ws, nil
}

func (s *Store) LookupWebSession(ctx context.Context, tokenHash []byte) (WebSession, []byte, error) {
	ctx = WithRLSBypass(ctx) // RLS: website sessions belong to an account, not a shop
	var ws WebSession
	var hash []byte
	err := s.pool.QueryRow(ctx, `
		SELECT w.id::text, w.account_id::text, a.phone, w.created_at, w.last_seen, w.expires_at, w.ip_masked, w.ua_short,
		       w.revoked_at IS NOT NULL, w.token_hash
		FROM web_sessions w JOIN accounts a ON a.id = w.account_id WHERE w.token_hash = $1`, tokenHash).
		Scan(&ws.ID, &ws.AccountID, &ws.Phone, &ws.CreatedAt, &ws.LastSeen, &ws.ExpiresAt, &ws.IPMasked, &ws.UAShort, &ws.Revoked, &hash)
	if errors.Is(err, pgx.ErrNoRows) {
		return WebSession{}, nil, ErrWebSessionNotFound
	}
	return ws, hash, err
}

func (s *Store) ExtendWebSession(ctx context.Context, id string, lastSeen, expiresAt time.Time) error {
	ctx = WithRLSBypass(ctx) // RLS: website sessions belong to an account, not a shop
	if !isUUID(id) {
		return nil
	}
	_, err := s.pool.Exec(ctx, `UPDATE web_sessions SET last_seen = $2, expires_at = $3 WHERE id = $1::uuid AND revoked_at IS NULL`,
		id, lastSeen, expiresAt)
	return err
}

func (s *Store) ListWebSessions(ctx context.Context, accountID string, now time.Time) ([]WebSession, error) {
	ctx = WithRLSBypass(ctx) // RLS: website sessions belong to an account, not a shop
	rows, err := s.pool.Query(ctx, `
		SELECT id::text, account_id::text, created_at, last_seen, expires_at, ip_masked, ua_short
		FROM web_sessions WHERE account_id = $1::uuid AND revoked_at IS NULL AND expires_at > $2
		ORDER BY created_at DESC, id`, accountID, now)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []WebSession{}
	for rows.Next() {
		var x WebSession
		if err := rows.Scan(&x.ID, &x.AccountID, &x.CreatedAt, &x.LastSeen, &x.ExpiresAt, &x.IPMasked, &x.UAShort); err != nil {
			return nil, err
		}
		out = append(out, x)
	}
	return out, rows.Err()
}

func (s *Store) RevokeWebSession(ctx context.Context, accountID, id string, now time.Time) (bool, error) {
	ctx = WithRLSBypass(ctx) // RLS: website sessions belong to an account, not a shop
	if !isUUID(id) {
		return false, nil
	}
	tag, err := s.pool.Exec(ctx, `UPDATE web_sessions SET revoked_at = COALESCE(revoked_at, $3) WHERE id = $1::uuid AND account_id = $2::uuid`,
		id, accountID, now)
	if err != nil {
		return false, err
	}
	return tag.RowsAffected() > 0, nil
}

func (s *Store) PurgeWebSessions(ctx context.Context, cutoff time.Time) (int, error) {
	ctx = WithRLSBypass(ctx) // RLS: website sessions belong to an account, not a shop
	tag, err := s.pool.Exec(ctx, `DELETE FROM web_sessions WHERE expires_at < $1 OR revoked_at < $1`, cutoff)
	if err != nil {
		return 0, err
	}
	return int(tag.RowsAffected()), nil
}

func (s *Store) ShopDeviceCount(ctx context.Context, shopID string) (int, error) {
	ctx = WithShop(ctx, shopID) // RLS: scoped to the shop named explicitly
	const sql = `
		SELECT COUNT(*) FROM (
			SELECT device_id FROM device_sessions WHERE shop_id = $1 AND revoked_at IS NULL
			UNION
			SELECT d.device_id FROM devices d WHERE d.shop_id = $1 AND @SLOT@
		) x`
	var n int
	err := s.pool.QueryRow(ctx, strings.Replace(sql, "@SLOT@", slotHeld("d"), 1), shopID).Scan(&n)
	return n, err
}

func (s *Store) CountAccountShopsSince(ctx context.Context, accountID string, since time.Time) (int, error) {
	ctx = WithRLSBypass(ctx) // RLS: website sessions belong to an account, not a shop
	var n int
	err := s.pool.QueryRow(ctx, `
		SELECT COUNT(*) FROM account_shops WHERE account_id = $1::uuid AND linked_at > $2
		AND shop_id <> COALESCE((SELECT shop_id FROM account_shops WHERE account_id = $1::uuid ORDER BY linked_at, shop_id LIMIT 1), '')`,
		accountID, since).Scan(&n)
	return n, err
}
