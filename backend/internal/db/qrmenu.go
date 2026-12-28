package db

import (
	"context"
	"encoding/json"
	"errors"
	"strings"

	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5"
)

// QRMenuStore is the read side of the public QR menu (GET /menu/{token}). Unlike every other read it is NOT scoped
// by the request context: the token itself selects the shop.
type QRMenuStore interface {
	// QRMenuByToken returns the menu source of the shop whose live qr_menu entity holds token. found = false when no
	// shop has it (unknown, rotated or deleted token).
	QRMenuByToken(ctx context.Context, token string) (src models.QRMenuSource, found bool, err error)
}

var (
	_ QRMenuStore = (*Store)(nil)
	_ QRMenuStore = (*LocalStore)(nil)
)

// qrMenuMaxProducts bounds the product rows one menu page reads (a cafe has a few hundred).
const qrMenuMaxProducts = 3000

// qrMenuTokenTaken reports whether cfg is a live qr_menu entity whose token another shop already holds (a guessed or
// copied token must never move another shop's printed QR codes to this shop's menu).
func qrMenuTokenTaken(ctx context.Context, tx pgx.Tx, shop string, cfg models.CafeConfig) (bool, error) {
	if cfg.Kind != models.CafeConfigQRMenu || cfg.Deleted() {
		return false, nil
	}
	s, err := models.ParseQRMenuSettings(cfg.Data)
	if err != nil {
		return false, nil // ParseCafeConfig already validated it; nothing to compare
	}
	var other string
	err = tx.QueryRow(ctx, `
		SELECT shop_id FROM cafe_config
		WHERE kind = 'qr_menu' AND data IS NOT NULL AND data->>'token' = $1 AND shop_id <> $2
		LIMIT 1
	`, s.Token, shop).Scan(&other)
	if errors.Is(err, pgx.ErrNoRows) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	return true, nil
}

// QRMenuByToken (PostgreSQL): token -> shop through the unique index of migration 023, then only the columns the
// guest page needs (never cost price or suppliers; stock only to mark a dish "Hozir yo'q").
func (s *Store) QRMenuByToken(ctx context.Context, token string) (models.QRMenuSource, bool, error) {
	ctx = WithRLSBypass(ctx) // RLS: public QR menu: the shop comes from the unguessable menu token
	var src models.QRMenuSource
	if !models.ValidQRMenuToken(token) {
		return src, false, nil
	}
	var raw string
	err := s.pool.QueryRow(ctx, `
		SELECT shop_id, data::text FROM cafe_config
		WHERE kind = 'qr_menu' AND data IS NOT NULL AND data->>'token' = $1
		LIMIT 1
	`, token).Scan(&src.ShopID, &raw)
	if errors.Is(err, pgx.ErrNoRows) {
		return src, false, nil
	}
	if err != nil {
		return src, false, err
	}
	settings, err := models.ParseQRMenuSettings(json.RawMessage(raw))
	if err != nil || settings.Token != token {
		return src, false, nil
	}
	src.Settings = settings

	var features string
	err = s.pool.QueryRow(ctx, `SELECT features::text FROM shop_features WHERE shop_id = $1`, src.ShopID).Scan(&features)
	if err != nil && !errors.Is(err, pgx.ErrNoRows) {
		return src, false, err
	}
	src.Features = json.RawMessage(features)
	if !models.QRMenuEnabled(src.Features) {
		// Switched off: the handler answers 404 anyway, skip the product read.
		return src, true, nil
	}
	if src.Settings.Title == "" {
		if name, err := s.ShopStoreName(ctx, src.ShopID); err == nil {
			src.StoreName = name
		}
	}

	rows, err := s.pool.Query(ctx, `
		SELECT id, name, COALESCE(category, ''), sale_price, COALESCE(unit, 'dona'), track_stock, stock_qty FROM products
		WHERE shop_id = $1 AND is_active AND sale_price > 0
		ORDER BY name, id
		LIMIT $2
	`, src.ShopID, qrMenuMaxProducts)
	if err != nil {
		return src, false, err
	}
	for rows.Next() {
		var p models.QRMenuProduct
		if err := rows.Scan(&p.ID, &p.Name, &p.Category, &p.SalePrice, &p.Unit, &p.TrackStock, &p.StockQty); err != nil {
			rows.Close()
			return src, false, err
		}
		src.Products = append(src.Products, p)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return src, false, err
	}

	src.MenuItems, src.Stops, src.Combos = map[string]json.RawMessage{}, map[string]json.RawMessage{}, map[string]json.RawMessage{}
	crow, err := s.pool.Query(ctx, `
		SELECT kind, key, data::text FROM cafe_config
		WHERE shop_id = $1 AND kind IN ('menu_item', 'stop', 'combo', 'table') AND data IS NOT NULL
	`, src.ShopID)
	if err != nil {
		return src, false, err
	}
	defer crow.Close()
	for crow.Next() {
		var kind, key, data string
		if err := crow.Scan(&kind, &key, &data); err != nil {
			return src, false, err
		}
		qrMenuPut(&src, kind, key, json.RawMessage(data))
	}
	return src, true, crow.Err()
}

func qrMenuPut(src *models.QRMenuSource, kind, key string, data json.RawMessage) {
	switch kind {
	case models.CafeConfigMenuItem:
		src.MenuItems[key] = data
	case models.CafeConfigStop:
		src.Stops[key] = data
	case models.CafeConfigCombo:
		src.Combos[key] = data
	case models.CafeConfigTable:
		if t, ok := models.ParseQRTable(key, data); ok {
			src.Tables = append(src.Tables, t)
		}
	}
}

// QRMenuByToken (JSON store, single shop).
func (l *LocalStore) QRMenuByToken(_ context.Context, token string) (models.QRMenuSource, bool, error) {
	var src models.QRMenuSource
	if !models.ValidQRMenuToken(token) {
		return src, false, nil
	}
	l.mu.RLock()
	defer l.mu.RUnlock()
	c, ok := l.data.CafeConfig[cafeConfigKey(models.CafeConfigQRMenu, models.QRMenuKey)]
	if !ok || c.Deleted() {
		return src, false, nil
	}
	settings, err := models.ParseQRMenuSettings(c.Data)
	if err != nil || settings.Token != token {
		return src, false, nil
	}
	src.ShopID = DefaultShop
	src.Settings = settings
	if l.data.ShopFeatures != nil {
		src.Features = append(json.RawMessage(nil), l.data.ShopFeatures.Features...)
	}
	src.MenuItems, src.Stops, src.Combos = map[string]json.RawMessage{}, map[string]json.RawMessage{}, map[string]json.RawMessage{}
	for _, p := range l.data.Products {
		if !p.IsActive || p.SalePrice <= 0 {
			continue
		}
		src.Products = append(src.Products, models.QRMenuProduct{
			ID: p.ID, Name: p.Name, Category: p.Category, SalePrice: p.SalePrice,
			Unit:       models.NormalizeUnit(p.Unit, p.IsWeighed),
			TrackStock: p.TracksStock(), StockQty: p.StockQty,
		})
		if len(src.Products) >= qrMenuMaxProducts {
			break
		}
	}
	for _, cfg := range l.data.CafeConfig {
		if cfg.Deleted() {
			continue
		}
		qrMenuPut(&src, strings.TrimSpace(cfg.Kind), cfg.Key, append(json.RawMessage(nil), cfg.Data...))
	}
	return src, true, nil
}
