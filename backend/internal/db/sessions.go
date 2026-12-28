package db

import (
	"context"
	"crypto/subtle"
	"errors"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"
)

// ErrSessionNotFound is returned by LookupSession for an unknown session id.
var ErrSessionNotFound = errors.New("session not found")

// SessionTouchEvery throttles last_seen / last_ip writes of an authenticated session.
const SessionTouchEvery = time.Minute

// Session is one revocable per-device login of a shop. The token hash is never part of this struct.
type Session struct {
	ID         string
	ShopID     string
	DeviceID   string
	DeviceName string
	Kind       string // pos | phone | unknown
	CreatedVia string // login | signup | claim | qr | legacy
	LastIP     string // masked
	CreatedAt  time.Time
	LastSeen   time.Time
	Revoked    bool
}

// SessionStore is implemented by the PostgreSQL Store only. Handlers fall back to stateless shop tokens when the
// store does not implement it (single-shop JSON mode has no per-shop credentials at all).
type SessionStore interface {
	// CreateSession stores a new session (shop from ctx is ignored: s.ShopID wins) with the SHA-256 of its secret
	// and returns it with the generated id. Earlier active sessions of the same (shop, device) are revoked.
	// ErrTooManyDevices when a NEW device would exceed MaxDevicesPerShop (stale slots are reclaimed first).
	CreateSession(ctx context.Context, s Session, tokenHash []byte) (Session, error)
	// LookupSession returns the session and its stored token hash (ErrSessionNotFound for an unknown or malformed id).
	LookupSession(ctx context.Context, id string) (Session, []byte, error)
	// TouchSession records last_seen / last_ip, at most once per SessionTouchEvery.
	TouchSession(ctx context.Context, id, maskedIP string) error
	// ListSessions returns the ACTIVE sessions of the shop in ctx, newest first.
	ListSessions(ctx context.Context) ([]Session, error)
	// RevokeSession revokes one session of the shop in ctx; false when the shop has no such session.
	RevokeSession(ctx context.Context, id string) (bool, error)
	// RevokeOtherSessions revokes every active session of the shop in ctx except keepID ("" keeps none).
	RevokeOtherSessions(ctx context.Context, keepID string) (int, error)
}

// slotHeld is the SQL predicate (alias of a devices row) telling that the device still holds a slot: it does not
// once every one of its sessions was revoked (the owner removed it). Devices without sessions (legacy tokens) do.
func slotHeld(alias string) string {
	return `NOT (EXISTS (SELECT 1 FROM device_sessions s WHERE s.shop_id = ` + alias + `.shop_id AND s.device_id = ` + alias + `.device_id AND s.revoked_at IS NOT NULL)
		AND NOT EXISTS (SELECT 1 FROM device_sessions s WHERE s.shop_id = ` + alias + `.shop_id AND s.device_id = ` + alias + `.device_id AND s.revoked_at IS NULL))`
}

func isUUID(s string) bool {
	if len(s) != 36 {
		return false
	}
	for i, c := range s {
		switch {
		case i == 8 || i == 13 || i == 18 || i == 23:
			if c != '-' {
				return false
			}
		case (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F'):
		default:
			return false
		}
	}
	return true
}

func (s *Store) CreateSession(ctx context.Context, sess Session, tokenHash []byte) (Session, error) {
	out, err := s.createSession(ctx, sess, tokenHash)
	return out, mapBusy(err)
}

func (s *Store) createSession(ctx context.Context, sess Session, tokenHash []byte) (Session, error) {
	ctx = WithShop(ctx, sess.ShopID) // RLS: the new session belongs to the shop it names
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return Session{}, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	if err := setLockTimeout(ctx, tx); err != nil {
		return Session{}, err
	}
	// Same lock as TouchDevice: slot accounting for a shop is serialized.
	if _, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock(hashtext('devices:' || $1))`, sess.ShopID); err != nil {
		return Session{}, err
	}
	if _, err := tx.Exec(ctx, `UPDATE device_sessions SET revoked_at = NOW() WHERE shop_id = $1 AND device_id = $2 AND revoked_at IS NULL`,
		sess.ShopID, sess.DeviceID); err != nil {
		return Session{}, err
	}
	const countSQL = `
		SELECT COUNT(*) FROM (
			SELECT device_id FROM device_sessions WHERE shop_id = $1 AND revoked_at IS NULL
			UNION
			SELECT d.device_id FROM devices d WHERE d.shop_id = $1 AND @SLOT@
		) x WHERE device_id <> $2`
	count := func() (int, error) {
		var n int
		err := tx.QueryRow(ctx, strings.Replace(countSQL, "@SLOT@", slotHeld("d"), 1), sess.ShopID, sess.DeviceID).Scan(&n)
		return n, err
	}
	n, err := count()
	if err != nil {
		return Session{}, err
	}
	if n >= MaxDevicesPerShop {
		// Reclaim slots of devices that vanished (replaced PCs, lost phones), exactly like TouchDevice does.
		if _, err := tx.Exec(ctx, `UPDATE device_sessions SET revoked_at = NOW() WHERE shop_id = $1 AND revoked_at IS NULL AND last_seen < NOW() - make_interval(secs => $2)`,
			sess.ShopID, DeviceStaleAfter.Seconds()); err != nil {
			return Session{}, err
		}
		if _, err := tx.Exec(ctx, `DELETE FROM devices d WHERE d.shop_id = $1 AND COALESCE(d.last_seen, d.first_seen) < NOW() - make_interval(secs => $2)
			AND NOT EXISTS (SELECT 1 FROM device_sessions s WHERE s.shop_id = d.shop_id AND s.device_id = d.device_id AND s.revoked_at IS NULL)`,
			sess.ShopID, DeviceStaleAfter.Seconds()); err != nil {
			return Session{}, err
		}
		if n, err = count(); err != nil {
			return Session{}, err
		}
		if n >= MaxDevicesPerShop {
			return Session{}, ErrTooManyDevices
		}
	}
	err = tx.QueryRow(ctx, `
		INSERT INTO device_sessions (shop_id, device_id, device_name, kind, token_hash, last_ip, created_via)
		VALUES ($1, $2, $3, $4, $5, $6, $7)
		RETURNING id::text, created_at, last_seen`,
		sess.ShopID, sess.DeviceID, sess.DeviceName, sess.Kind, tokenHash, sess.LastIP, sess.CreatedVia).
		Scan(&sess.ID, &sess.CreatedAt, &sess.LastSeen)
	if err != nil {
		return Session{}, err
	}
	if err := tx.Commit(ctx); err != nil {
		return Session{}, err
	}
	return sess, nil
}

func (s *Store) LookupSession(ctx context.Context, id string) (Session, []byte, error) {
	ctx = WithRLSBypass(ctx) // RLS: token resolution: the session names its shop
	if !isUUID(id) {
		return Session{}, nil, ErrSessionNotFound
	}
	var sess Session
	var hash []byte
	var revoked bool
	err := s.pool.QueryRow(ctx, `
		SELECT id::text, shop_id, device_id, device_name, kind, created_via, last_ip, created_at, last_seen, revoked_at IS NOT NULL, token_hash
		FROM device_sessions WHERE id = $1::uuid`, id).
		Scan(&sess.ID, &sess.ShopID, &sess.DeviceID, &sess.DeviceName, &sess.Kind, &sess.CreatedVia, &sess.LastIP, &sess.CreatedAt, &sess.LastSeen, &revoked, &hash)
	if errors.Is(err, pgx.ErrNoRows) {
		return Session{}, nil, ErrSessionNotFound
	}
	if err != nil {
		return Session{}, nil, err
	}
	sess.Revoked = revoked
	return sess, hash, nil
}

func (s *Store) TouchSession(ctx context.Context, id, maskedIP string) error {
	ctx = WithRLSBypass(ctx) // RLS: token resolution (by session id)
	if !isUUID(id) {
		return nil
	}
	_, err := s.pool.Exec(ctx, `
		UPDATE device_sessions SET last_seen = NOW(), last_ip = $2
		WHERE id = $1::uuid AND revoked_at IS NULL AND last_seen < NOW() - make_interval(secs => $3)`,
		id, maskedIP, SessionTouchEvery.Seconds())
	return err
}

func (s *Store) ListSessions(ctx context.Context) ([]Session, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	rows, err := s.pool.Query(ctx, `
		SELECT id::text, shop_id, device_id, device_name, kind, created_via, last_ip, created_at, last_seen
		FROM device_sessions WHERE shop_id = $1 AND revoked_at IS NULL ORDER BY created_at DESC, id`, ShopFrom(ctx))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []Session{}
	for rows.Next() {
		var x Session
		if err := rows.Scan(&x.ID, &x.ShopID, &x.DeviceID, &x.DeviceName, &x.Kind, &x.CreatedVia, &x.LastIP, &x.CreatedAt, &x.LastSeen); err != nil {
			return nil, err
		}
		out = append(out, x)
	}
	return out, rows.Err()
}

func (s *Store) RevokeSession(ctx context.Context, id string) (bool, error) {
	if err := requireShop(ctx); err != nil {
		return false, err
	}
	if !isUUID(id) {
		return false, nil
	}
	tag, err := s.pool.Exec(ctx, `UPDATE device_sessions SET revoked_at = COALESCE(revoked_at, NOW()) WHERE id = $1::uuid AND shop_id = $2`, id, ShopFrom(ctx))
	if err != nil {
		return false, err
	}
	return tag.RowsAffected() > 0, nil
}

func (s *Store) RevokeOtherSessions(ctx context.Context, keepID string) (int, error) {
	if err := requireShop(ctx); err != nil {
		return 0, err
	}
	keep := keepID
	if !isUUID(keep) {
		keep = "00000000-0000-0000-0000-000000000000"
	}
	tag, err := s.pool.Exec(ctx, `UPDATE device_sessions SET revoked_at = NOW() WHERE shop_id = $1 AND revoked_at IS NULL AND id <> $2::uuid`, ShopFrom(ctx), keep)
	if err != nil {
		return 0, err
	}
	return int(tag.RowsAffected()), nil
}

// ConstantTimeHashEqual compares two token hashes without leaking where they differ.
func ConstantTimeHashEqual(a, b []byte) bool { return subtle.ConstantTimeCompare(a, b) == 1 }
