package db

import (
	"context"
	"encoding/json"
	"errors"

	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5"
)

// ModulesStore is the read side of the business type + module profile (docs/design/business-types.md),
// implemented by both stores. Writes go through the business_modules sync event (kassa push, or the owner / admin
// PUT which is applied as one), so every kassa and phone pulls the change like any other event.
type ModulesStore interface {
	// GetShopModules returns the stored module profile (nil = never configured) and the cafe feature profile
	// (the cafe modules are aliases of its switches).
	GetShopModules(ctx context.Context) (*models.BusinessModules, json.RawMessage, error)
}

var (
	_ ModulesStore = (*Store)(nil)
	_ ModulesStore = (*LocalStore)(nil)
)

// putShopModules stores a validated module profile, last writer wins by its updated_at (models.FeaturesNewer:
// unstamped always applies; equal or older does not). It reports false when the stored profile is newer.
func putShopModules(ctx context.Context, tx pgx.Tx, shop string, bm models.BusinessModules, deviceID, eventAt string) (bool, error) {
	var stored string
	err := tx.QueryRow(ctx, `SELECT updated_at FROM shop_modules WHERE shop_id = $1 FOR UPDATE`, shop).Scan(&stored)
	if err != nil && !errors.Is(err, pgx.ErrNoRows) {
		return false, err
	}
	if err == nil && !models.FeaturesNewer(bm.UpdatedAt, stored) {
		return false, nil
	}
	updatedAt := bm.UpdatedAt
	if updatedAt == "" {
		updatedAt = eventAt
	}
	if updatedAt == "" {
		updatedAt = utcNowISO()
	}
	mods := bm.Modules
	if mods == nil {
		mods = map[string]bool{}
	}
	raw, err := json.Marshal(mods)
	if err != nil {
		return false, err
	}
	_, err = tx.Exec(ctx, `
		INSERT INTO shop_modules (shop_id, business_type, modules, updated_at, updated_by) VALUES ($1, $2, $3::jsonb, $4, $5)
		ON CONFLICT (shop_id) DO UPDATE SET business_type = EXCLUDED.business_type, modules = EXCLUDED.modules,
			updated_at = EXCLUDED.updated_at, updated_by = EXCLUDED.updated_by
	`, shop, bm.BusinessType, string(raw), updatedAt, deviceID)
	if err != nil {
		return false, err
	}
	return true, nil
}

// GetShopModules implements ModulesStore.
func (s *Store) GetShopModules(ctx context.Context) (*models.BusinessModules, json.RawMessage, error) {
	if err := requireShop(ctx); err != nil {
		return nil, nil, err
	}
	shop := ShopFrom(ctx)
	var features json.RawMessage
	var rawFeatures string
	err := s.pool.QueryRow(ctx, `SELECT features::text FROM shop_features WHERE shop_id = $1`, shop).Scan(&rawFeatures)
	switch {
	case errors.Is(err, pgx.ErrNoRows):
	case err != nil:
		return nil, nil, err
	default:
		features = json.RawMessage(rawFeatures)
	}
	var bt, rawMods, updated string
	err = s.pool.QueryRow(ctx, `SELECT business_type, modules::text, updated_at FROM shop_modules WHERE shop_id = $1`, shop).
		Scan(&bt, &rawMods, &updated)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, features, nil
	}
	if err != nil {
		return nil, nil, err
	}
	bm := &models.BusinessModules{BusinessType: bt, Modules: map[string]bool{}, UpdatedAt: updated}
	if rawMods != "" {
		if err := json.Unmarshal([]byte(rawMods), &bm.Modules); err != nil {
			return nil, nil, err
		}
	}
	return bm, features, nil
}

// GetShopModules implements ModulesStore (single shop).
func (l *LocalStore) GetShopModules(_ context.Context) (*models.BusinessModules, json.RawMessage, error) {
	l.mu.RLock()
	defer l.mu.RUnlock()
	var features json.RawMessage
	if l.data.ShopFeatures != nil {
		features = append(json.RawMessage(nil), l.data.ShopFeatures.Features...)
	}
	if l.data.ShopModules == nil {
		return nil, features, nil
	}
	bm := *l.data.ShopModules
	bm.Modules = make(map[string]bool, len(l.data.ShopModules.Modules))
	for k, v := range l.data.ShopModules.Modules {
		bm.Modules[k] = v
	}
	return &bm, features, nil
}
