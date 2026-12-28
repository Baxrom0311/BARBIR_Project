package db

import (
	"context"
	"encoding/json"
	"errors"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5"
)

// putQRMenuConfig stores a qr_menu entity with models.MergeQRMenu instead of plain last-writer-wins: the token rotated
// last survives a newer title-only push carrying a stale token (two kassas, one of them not yet pulled). A deletion
// or a first entity is stored as usual. Reports whether anything changed (false = not relayed).
func putQRMenuConfig(ctx context.Context, tx pgx.Tx, shop string, c models.CafeConfig) (bool, error) {
	if c.Deleted() {
		return putCafeConfig(ctx, tx, shop, c)
	}
	in, err := models.ParseQRMenuSettings(c.Data)
	if err != nil {
		return putCafeConfig(ctx, tx, shop, c)
	}
	var raw *string
	var storedAt time.Time
	err = tx.QueryRow(ctx, `
		SELECT data::text, updated_at FROM cafe_config
		WHERE shop_id = $1 AND kind = 'qr_menu' AND key = $2
		FOR UPDATE
	`, shop, c.Key).Scan(&raw, &storedAt)
	if errors.Is(err, pgx.ErrNoRows) {
		return putCafeConfig(ctx, tx, shop, c)
	}
	if err != nil {
		return false, err
	}
	if raw == nil {
		return putCafeConfig(ctx, tx, shop, c)
	}
	stored, err := models.ParseQRMenuSettings(json.RawMessage(*raw))
	if err != nil {
		return putCafeConfig(ctx, tx, shop, c)
	}
	merged, at, changed := models.MergeQRMenu(stored, storedAt, in, c.UpdatedAt)
	if !changed {
		return false, nil
	}
	data, err := json.Marshal(merged)
	if err != nil {
		return false, err
	}
	_, err = tx.Exec(ctx, `
		UPDATE cafe_config SET data = $3::jsonb, updated_at = $4 WHERE shop_id = $1 AND kind = 'qr_menu' AND key = $2
	`, shop, c.Key, string(data), at)
	return err == nil, err
}

// mergeQRMenuLocked is the JSON-store twin: the entity to store for c given the stored old one (caller holds l.mu).
// ok = false: keep old as it is.
func mergeQRMenuLocked(old, c models.CafeConfig) (models.CafeConfig, bool) {
	if c.Deleted() || old.Deleted() {
		return c, !old.UpdatedAt.After(c.UpdatedAt)
	}
	in, err1 := models.ParseQRMenuSettings(c.Data)
	stored, err2 := models.ParseQRMenuSettings(old.Data)
	if err1 != nil || err2 != nil {
		return c, !old.UpdatedAt.After(c.UpdatedAt)
	}
	merged, at, changed := models.MergeQRMenu(stored, old.UpdatedAt, in, c.UpdatedAt)
	if !changed {
		return old, false
	}
	data, err := json.Marshal(merged)
	if err != nil {
		return old, false
	}
	return models.CafeConfig{Kind: c.Kind, Key: c.Key, Data: data, UpdatedAt: at}, true
}
