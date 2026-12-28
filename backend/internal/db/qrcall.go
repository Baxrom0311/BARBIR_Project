package db

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5"
)

// QRCallStore: guest calls from a table QR card (cafe module qr_call, docs/superpowers/specs/2026-12-27-cafe-qr-call.md).
// QRCallTarget and CreateQRCall are public (the token + table ref select the shop); PendingQRCalls and AckQRCalls are
// scoped by the request context like every authenticated read.
type QRCallStore interface {
	// QRCallTarget resolves a menu token and a table ref. found = false for an unknown token or a ref that matches no
	// active table of that shop. The caller checks Features (models.QRCallEnabled).
	QRCallTarget(ctx context.Context, token, ref string) (t models.QRCallTarget, found bool, err error)
	// CreateQRCall stores a call unless the table already has a live call of that kind / called within the cooldown /
	// the shop is at its live-call cap (created = false: the guest is told the call is already on its way).
	CreateQRCall(ctx context.Context, t models.QRCallTarget, kind, ip string, now time.Time) (created bool, err error)
	// PendingQRCalls lists the shop's live calls (not acknowledged, younger than models.QRCallTTL), oldest first.
	PendingQRCalls(ctx context.Context, now time.Time) ([]models.QRCall, error)
	// AckQRCalls marks the shop's calls handled; ids of other shops are ignored. Returns how many changed.
	AckQRCalls(ctx context.Context, ids []string, now time.Time) (int, error)
}

var (
	_ QRCallStore = (*Store)(nil)
	_ QRCallStore = (*LocalStore)(nil)
)

// qrCallRetention: handled / expired calls are deleted after this long (opportunistically, on the next call).
const qrCallRetention = 48 * time.Hour

func newQRCallID() (string, error) {
	var b [16]byte
	if _, err := rand.Read(b[:]); err != nil {
		return "", err
	}
	return hex.EncodeToString(b[:]), nil
}

// QRCallTarget (PostgreSQL).
func (s *Store) QRCallTarget(ctx context.Context, token, ref string) (models.QRCallTarget, bool, error) {
	ctx = WithRLSBypass(ctx) // RLS: public QR page: the shop comes from the unguessable menu token
	var t models.QRCallTarget
	if !models.ValidQRMenuToken(token) || !models.ValidQRTableRef(ref) {
		return t, false, nil
	}
	var raw string
	err := s.pool.QueryRow(ctx, `
		SELECT shop_id, data::text FROM cafe_config
		WHERE kind = 'qr_menu' AND data IS NOT NULL AND data->>'token' = $1
		LIMIT 1
	`, token).Scan(&t.ShopID, &raw)
	if errors.Is(err, pgx.ErrNoRows) {
		return t, false, nil
	}
	if err != nil {
		return t, false, err
	}
	settings, err := models.ParseQRMenuSettings(json.RawMessage(raw))
	if err != nil || settings.Token != token {
		return t, false, nil
	}
	t.Token = token
	var features string
	err = s.pool.QueryRow(ctx, `SELECT features::text FROM shop_features WHERE shop_id = $1`, t.ShopID).Scan(&features)
	if err != nil && !errors.Is(err, pgx.ErrNoRows) {
		return t, false, err
	}
	t.Features = json.RawMessage(features)
	rows, err := s.pool.Query(ctx, `
		SELECT key, data::text FROM cafe_config WHERE shop_id = $1 AND kind = 'table' AND data IS NOT NULL
	`, t.ShopID)
	if err != nil {
		return t, false, err
	}
	defer rows.Close()
	var tables []models.QRTable
	for rows.Next() {
		var key, data string
		if err := rows.Scan(&key, &data); err != nil {
			return t, false, err
		}
		if tb, ok := models.ParseQRTable(key, json.RawMessage(data)); ok {
			tables = append(tables, tb)
		}
	}
	if err := rows.Err(); err != nil {
		return t, false, err
	}
	tb, ok := models.FindQRTable(token, tables, ref)
	if !ok {
		return t, false, nil
	}
	t.Table = tb
	return t, true, nil
}

// CreateQRCall (PostgreSQL): one transaction under a per-shop advisory lock, so two taps at the same moment never
// make two calls.
func (s *Store) CreateQRCall(ctx context.Context, t models.QRCallTarget, kind, ip string, now time.Time) (bool, error) {
	if !models.ValidQRCallKind(kind) || !models.ValidQRTableRef(models.QRTableRef(t.Token, t.Table.ID)) {
		return false, errors.New("qr call: bad kind or table")
	}
	ctx = WithShop(ctx, t.ShopID) // RLS: written into the shop the menu token resolved to
	id, err := newQRCallID()
	if err != nil {
		return false, err
	}
	ref := models.QRTableRef(t.Token, t.Table.ID)
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return false, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	if _, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock(hashtext('qr_call:' || $1))`, t.ShopID); err != nil {
		return false, err
	}
	if _, err := tx.Exec(ctx, `DELETE FROM qr_calls WHERE shop_id = $1 AND created_at < $2`,
		t.ShopID, now.Add(-qrCallRetention)); err != nil {
		return false, err
	}
	var blocked bool
	var live int
	err = tx.QueryRow(ctx, `
		SELECT
			EXISTS (SELECT 1 FROM qr_calls WHERE shop_id = $1 AND table_ref = $2 AND kind = $3
				AND (created_at > $4 OR (acked_at IS NULL AND created_at > $5))),
			(SELECT COUNT(*) FROM qr_calls WHERE shop_id = $1 AND acked_at IS NULL AND created_at > $5)
	`, t.ShopID, ref, kind, now.Add(-models.QRCallCooldown), now.Add(-models.QRCallTTL)).Scan(&blocked, &live)
	if err != nil {
		return false, err
	}
	if blocked || live >= models.QRCallMaxPending {
		return false, tx.Commit(ctx)
	}
	if _, err := tx.Exec(ctx, `
		INSERT INTO qr_calls (id, shop_id, table_ref, table_label, kind, created_at, created_ip)
		VALUES ($1, $2, $3, $4, $5, $6, $7)
	`, id, t.ShopID, ref, t.Table.Label, kind, now.UTC(), clipIP(ip)); err != nil {
		return false, err
	}
	return true, tx.Commit(ctx)
}

func clipIP(ip string) string {
	if len(ip) > 64 {
		return ip[:64]
	}
	return ip
}

// PendingQRCalls (PostgreSQL).
func (s *Store) PendingQRCalls(ctx context.Context, now time.Time) ([]models.QRCall, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	rows, err := s.pool.Query(ctx, `
		SELECT id, table_ref, table_label, kind, created_at FROM qr_calls
		WHERE shop_id = $1 AND acked_at IS NULL AND created_at > $2
		ORDER BY created_at, id
		LIMIT $3
	`, ShopFrom(ctx), now.Add(-models.QRCallTTL), models.QRCallMaxPending)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []models.QRCall{}
	for rows.Next() {
		var c models.QRCall
		var created time.Time
		if err := rows.Scan(&c.ID, &c.TableRef, &c.TableLabel, &c.Kind, &created); err != nil {
			return nil, err
		}
		c.CreatedAt = created.UTC().Format(time.RFC3339)
		out = append(out, c)
	}
	return out, rows.Err()
}

// AckQRCalls (PostgreSQL).
func (s *Store) AckQRCalls(ctx context.Context, ids []string, now time.Time) (int, error) {
	if err := requireShop(ctx); err != nil {
		return 0, err
	}
	ids = models.CleanQRCallIDs(ids)
	if len(ids) == 0 {
		return 0, nil
	}
	tag, err := s.pool.Exec(ctx, `
		UPDATE qr_calls SET acked_at = $3 WHERE shop_id = $1 AND id = ANY($2) AND acked_at IS NULL
	`, ShopFrom(ctx), ids, now.UTC())
	if err != nil {
		return 0, err
	}
	return int(tag.RowsAffected()), nil
}

// ------------------------------------------------------------------ JSON store (single shop, calls in memory only)

// QRCallTarget (JSON store).
func (l *LocalStore) QRCallTarget(_ context.Context, token, ref string) (models.QRCallTarget, bool, error) {
	var t models.QRCallTarget
	if !models.ValidQRMenuToken(token) || !models.ValidQRTableRef(ref) {
		return t, false, nil
	}
	l.mu.RLock()
	defer l.mu.RUnlock()
	c, ok := l.data.CafeConfig[cafeConfigKey(models.CafeConfigQRMenu, models.QRMenuKey)]
	if !ok || c.Deleted() {
		return t, false, nil
	}
	settings, err := models.ParseQRMenuSettings(c.Data)
	if err != nil || settings.Token != token {
		return t, false, nil
	}
	t.ShopID, t.Token = DefaultShop, token
	if l.data.ShopFeatures != nil {
		t.Features = append(json.RawMessage(nil), l.data.ShopFeatures.Features...)
	}
	var tables []models.QRTable
	for _, cfg := range l.data.CafeConfig {
		if cfg.Deleted() || cfg.Kind != models.CafeConfigTable {
			continue
		}
		if tb, ok := models.ParseQRTable(cfg.Key, cfg.Data); ok {
			tables = append(tables, tb)
		}
	}
	tb, ok := models.FindQRTable(token, tables, ref)
	if !ok {
		return t, false, nil
	}
	t.Table = tb
	return t, true, nil
}

// CreateQRCall (JSON store). Calls are ephemeral (15 minutes): they live in memory and are never written to disk.
func (l *LocalStore) CreateQRCall(_ context.Context, t models.QRCallTarget, kind, ip string, now time.Time) (bool, error) {
	if !models.ValidQRCallKind(kind) {
		return false, errors.New("qr call: bad kind")
	}
	id, err := newQRCallID()
	if err != nil {
		return false, err
	}
	ref := models.QRTableRef(t.Token, t.Table.ID)
	l.callMu.Lock()
	defer l.callMu.Unlock()
	kept := l.qrCalls[:0]
	for _, r := range l.qrCalls {
		if now.Sub(r.Created) < qrCallRetention {
			kept = append(kept, r)
		}
	}
	l.qrCalls = kept
	if models.QRCallBlocked(l.qrCalls, t.ShopID, ref, kind, now) {
		return false, nil
	}
	l.qrCalls = append(l.qrCalls, models.QRCallRow{
		ShopID: t.ShopID,
		Call: models.QRCall{
			ID: id, TableRef: ref, TableLabel: t.Table.Label, Kind: kind,
			CreatedAt: now.UTC().Format(time.RFC3339),
		},
		Created:   now,
		CreatedBy: clipIP(ip),
	})
	return true, nil
}

// PendingQRCalls (JSON store).
func (l *LocalStore) PendingQRCalls(_ context.Context, now time.Time) ([]models.QRCall, error) {
	l.callMu.Lock()
	defer l.callMu.Unlock()
	return models.LiveQRCalls(l.qrCalls, DefaultShop, now), nil
}

// AckQRCalls (JSON store).
func (l *LocalStore) AckQRCalls(_ context.Context, ids []string, _ time.Time) (int, error) {
	ids = models.CleanQRCallIDs(ids)
	want := make(map[string]bool, len(ids))
	for _, id := range ids {
		want[id] = true
	}
	l.callMu.Lock()
	defer l.callMu.Unlock()
	n := 0
	for i := range l.qrCalls {
		if want[l.qrCalls[i].Call.ID] && !l.qrCalls[i].Acked {
			l.qrCalls[i].Acked = true
			n++
		}
	}
	return n, nil
}
