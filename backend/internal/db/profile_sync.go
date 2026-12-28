package db

import (
	"context"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"strings"

	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5"
)

//go:embed migrations/041_profile_sync.sql
var profileSyncSQL string

// Profile sync (models/profile_sync.go, migration 041): customer_upsert, supplier_upsert, shop_settings,
// quick_products and the tax fields of product_upsert. Every write comes through ProcessSyncBatch (a kassa push
// or a web edit); this file only projects the events and reads the result back for the web panel.

// ProfileStore is the read side of the profile sync tables (PostgreSQL only).
type ProfileStore interface {
	// WebGetShopSettings returns the shop-wide receipt / shop settings (allow-listed keys only).
	WebGetShopSettings(ctx context.Context) (ShopSettingsView, error)
	// WebGetQuickProducts returns the quick product layout with the product names resolved.
	WebGetQuickProducts(ctx context.Context) (QuickProductsView, error)
}

var _ ProfileStore = (*Store)(nil)

// ShopSettingsView is the stored shop_settings document. Settings has every allow-listed key ("" when never set).
type ShopSettingsView struct {
	Settings  map[string]string `json:"settings"`
	Stamps    map[string]string `json:"stamps"`
	UpdatedAt string            `json:"updated_at"`
	UpdatedBy string            `json:"updated_by"`
}

// QuickItemView is one product button (Name "" and Missing = the product is not in the catalog (yet)).
type QuickItemView struct {
	ProductID string `json:"product_id"`
	Name      string `json:"name"`
	Barcode   string `json:"barcode"`
	SalePrice int64  `json:"sale_price"`
	Active    bool   `json:"active"`
	Missing   bool   `json:"missing"`
}

// QuickGroupView is one section with its buttons.
type QuickGroupView struct {
	ID       string          `json:"id"`
	Name     string          `json:"name"`
	Position int             `json:"position"`
	Items    []QuickItemView `json:"items"`
}

// QuickProductsView is the shop's quick product layout.
type QuickProductsView struct {
	Groups    []QuickGroupView `json:"groups"`
	UpdatedAt string           `json:"updated_at"`
	UpdatedBy string           `json:"updated_by"`
}

// --- projection ------------------------------------------------------------------------------------------------

// applyPartyUpsert projects a customer_upsert / supplier_upsert. The balance is never touched. Returns false when
// nothing changed (a stale edit, or a seed that found nothing to fill): the event is then not relayed.
func applyPartyUpsert(ctx context.Context, tx pgx.Tx, shop string, k ledgerKind, p models.PartyUpsert, eventAt string) (bool, error) {
	t := tablesFor(k)
	supplier := k == kindSupplier
	deadlineCol := "''"
	if supplier {
		deadlineCol = "deadline_at"
	}
	var name, phone, notes, deadline, stamp string
	err := tx.QueryRow(ctx, fmt.Sprintf(`SELECT name, phone, notes, %s, profile_updated_at FROM %s
		WHERE shop_id = $1 AND id = $2 FOR UPDATE`, deadlineCol, t.party), shop, p.ID).Scan(&name, &phone, &notes, &deadline, &stamp)
	if errors.Is(err, pgx.ErrNoRows) {
		created := p.CreatedAt
		if created == "" {
			created = stampOr(p.UpdatedAt, eventAt)
		}
		n := ""
		if p.Name != nil {
			n = *p.Name
		}
		if n == "" {
			n = map[ledgerKind]string{kindCustomer: "Mijoz", kindSupplier: "Ta'minotchi"}[k]
		}
		str := func(v *string) string {
			if v == nil {
				return ""
			}
			return *v
		}
		if supplier {
			_, err = tx.Exec(ctx, `INSERT INTO suppliers (shop_id, id, name, phone, notes, deadline_at, balance_uzs, created_at, updated_at, profile_updated_at)
				VALUES ($1, $2, $3, $4, $5, $6, 0, $7, $7, $8)`, shop, p.ID, n, str(p.Phone), str(p.Notes), str(p.DeadlineAt), created, p.UpdatedAt)
		} else {
			_, err = tx.Exec(ctx, `INSERT INTO customers (shop_id, id, name, phone, notes, balance_uzs, created_at, updated_at, profile_updated_at)
				VALUES ($1, $2, $3, $4, $5, 0, $6, $6, $7)`, shop, p.ID, n, str(p.Phone), str(p.Notes), created, p.UpdatedAt)
		}
		return err == nil, err
	}
	if err != nil {
		return false, err
	}
	if p.LearnOnly() {
		// A seed never overwrites: it only fills what the server does not know yet.
		fill := func(cur string, v *string) *string {
			if cur == "" && v != nil && *v != "" {
				return v
			}
			return nil
		}
		nPhone, nNotes, nDeadline := fill(phone, p.Phone), fill(notes, p.Notes), fill(deadline, p.DeadlineAt)
		if nPhone == nil && nNotes == nil && nDeadline == nil {
			return false, nil
		}
		p = models.PartyUpsert{ID: p.ID, Phone: nPhone, Notes: nNotes, DeadlineAt: nDeadline}
	} else if !models.ProfileStampWins(p.UpdatedAt, stamp) {
		return false, nil
	} else {
		stamp = p.UpdatedAt
	}
	if supplier {
		_, err = tx.Exec(ctx, `UPDATE suppliers SET name = COALESCE($3, name), phone = COALESCE($4, phone), notes = COALESCE($5, notes),
			deadline_at = COALESCE($6, deadline_at), profile_updated_at = $7 WHERE shop_id = $1 AND id = $2`,
			shop, p.ID, p.Name, p.Phone, p.Notes, p.DeadlineAt, stamp)
	} else {
		_, err = tx.Exec(ctx, `UPDATE customers SET name = COALESCE($3, name), phone = COALESCE($4, phone), notes = COALESCE($5, notes),
			profile_updated_at = $6 WHERE shop_id = $1 AND id = $2`, shop, p.ID, p.Name, p.Phone, p.Notes, stamp)
	}
	return err == nil, err
}

// applyShopSettings merges a shop_settings event key by key (last writer wins per key, unstamped = fill only).
// Returns the keys that won (nil = nothing changed, the event is not relayed).
func applyShopSettings(ctx context.Context, tx pgx.Tx, shop, deviceID string, ev models.ShopSettingsEvent) (map[string]string, error) {
	settings, stamps := map[string]string{}, map[string]string{}
	var rawSettings, rawStamps []byte
	err := tx.QueryRow(ctx, `SELECT settings, stamps FROM shop_settings WHERE shop_id = $1 FOR UPDATE`, shop).Scan(&rawSettings, &rawStamps)
	if err != nil && !errors.Is(err, pgx.ErrNoRows) {
		return nil, err
	}
	if err == nil {
		_ = json.Unmarshal(rawSettings, &settings)
		_ = json.Unmarshal(rawStamps, &stamps)
	}
	won := map[string]string{}
	for k, v := range ev.Settings {
		cur, has := settings[k]
		if ev.UpdatedAt == "" {
			if has && cur != "" {
				continue
			}
		} else if !models.ProfileStampWins(ev.UpdatedAt, stamps[k]) {
			continue
		}
		won[k] = v
		settings[k] = v
		if ev.UpdatedAt != "" {
			stamps[k] = ev.UpdatedAt
		}
	}
	if len(won) == 0 {
		return nil, nil
	}
	latest := ""
	for _, s := range stamps {
		if models.ProfileStampWins(s, latest) {
			latest = s
		}
	}
	outSettings, err := json.Marshal(settings)
	if err != nil {
		return nil, err
	}
	outStamps, err := json.Marshal(stamps)
	if err != nil {
		return nil, err
	}
	_, err = tx.Exec(ctx, `
		INSERT INTO shop_settings (shop_id, settings, stamps, updated_at, updated_by) VALUES ($1, $2::jsonb, $3::jsonb, $4, $5)
		ON CONFLICT (shop_id) DO UPDATE SET settings = EXCLUDED.settings, stamps = EXCLUDED.stamps,
			updated_at = EXCLUDED.updated_at, updated_by = EXCLUDED.updated_by`,
		shop, string(outSettings), string(outStamps), latest, deviceID)
	if err != nil {
		return nil, err
	}
	return won, nil
}

// applyQuickProducts stores a quick_products layout, last writer wins by updated_at. An unstamped seed only lands
// when the shop has no layout yet.
func applyQuickProducts(ctx context.Context, tx pgx.Tx, shop, deviceID string, q models.QuickProducts) (bool, error) {
	var stamp string
	var groups []byte
	err := tx.QueryRow(ctx, `SELECT updated_at, groups FROM quick_products WHERE shop_id = $1 FOR UPDATE`, shop).Scan(&stamp, &groups)
	switch {
	case errors.Is(err, pgx.ErrNoRows):
	case err != nil:
		return false, err
	case q.UpdatedAt == "":
		var existing []models.QuickGroup
		if json.Unmarshal(groups, &existing) == nil && len(existing) > 0 {
			return false, nil
		}
	case !models.ProfileStampWins(q.UpdatedAt, stamp):
		return false, nil
	}
	list := q.Groups
	if list == nil {
		list = []models.QuickGroup{}
	}
	raw, err := json.Marshal(list)
	if err != nil {
		return false, err
	}
	_, err = tx.Exec(ctx, `
		INSERT INTO quick_products (shop_id, groups, updated_at, updated_by) VALUES ($1, $2::jsonb, $3, $4)
		ON CONFLICT (shop_id) DO UPDATE SET groups = EXCLUDED.groups, updated_at = EXCLUDED.updated_at, updated_by = EXCLUDED.updated_by`,
		shop, string(raw), q.UpdatedAt, deviceID)
	return err == nil, err
}

// applyProductTax stores the tax fields of a product_upsert that won (absent = keep, invalid = dropped).
func applyProductTax(ctx context.Context, tx pgx.Tx, shop, productID string, t models.ProductTax) error {
	if !t.Any() {
		return nil
	}
	clean, dropped := models.SanitizeProductTax(t)
	if len(dropped) > 0 {
		log.Printf("[sync] product %s: invalid tax field(s) %s dropped", productID, strings.Join(dropped, ", "))
	}
	if !clean.Any() {
		return nil
	}
	_, err := tx.Exec(ctx, `UPDATE products SET mxik = COALESCE($3, mxik), package_code = COALESCE($4, package_code),
		vat_percent = COALESCE($5, vat_percent) WHERE shop_id = $1 AND id = $2`, shop, productID, clean.MXIK, clean.PackageCode, clean.VatPercent)
	return err
}

// processProfileEvent handles the profile sync event types inside processEvent. handled = false for other types.
func processProfileEvent(ctx context.Context, tx pgx.Tx, shop, deviceID string, ev models.OutboxEvent, effects *SyncEffects) (bool, error) {
	switch ev.EventType {
	case "customer_upsert", "supplier_upsert":
		supplier := ev.EventType == "supplier_upsert"
		p, err := models.ParsePartyUpsert(ev.Payload, supplier)
		if err != nil {
			return true, reject("malformed payload: %v", err)
		}
		kind := kindCustomer
		if supplier {
			kind = kindSupplier
		}
		won, err := applyPartyUpsert(ctx, tx, shop, kind, p, ev.CreatedAt)
		if err != nil {
			return true, err
		}
		if !won {
			effects.skipLog = true
		}
		return true, nil
	case "shop_settings":
		s, err := models.ParseShopSettings(ev.Payload)
		if err != nil {
			return true, reject("malformed payload: %v", err)
		}
		won, err := applyShopSettings(ctx, tx, shop, deviceID, s)
		if err != nil {
			return true, err
		}
		if len(won) == 0 {
			effects.skipLog = true
			return true, nil
		}
		if len(won) != len(s.Settings) {
			// relay only what won here: the kassas apply the same per-key rule, but a partial payload is clearer
			if out, err := json.Marshal(models.ShopSettingsEvent{Settings: won, UpdatedAt: s.UpdatedAt}); err == nil {
				effects.logPayload = out
			}
		}
		return true, nil
	case "quick_products":
		q, has, err := models.ParseQuickProducts(ev.Payload)
		if err != nil {
			return true, reject("malformed payload: %v", err)
		}
		if !has {
			effects.skipLog = true // no layout in the payload: nothing to keep or relay
			return true, nil
		}
		won, err := applyQuickProducts(ctx, tx, shop, deviceID, q)
		if err != nil {
			return true, err
		}
		if !won {
			effects.skipLog = true
		}
		return true, nil
	}
	return false, nil
}

// --- reads -------------------------------------------------------------------------------------------------------

// WebGetShopSettings returns the shop's settings document (every allow-listed key present).
func (s *Store) WebGetShopSettings(ctx context.Context) (ShopSettingsView, error) {
	v := ShopSettingsView{Settings: map[string]string{}, Stamps: map[string]string{}}
	if err := requireShop(ctx); err != nil {
		return v, err
	}
	var rawSettings, rawStamps []byte
	err := s.pool.QueryRow(ctx, `SELECT settings, stamps, updated_at, updated_by FROM shop_settings WHERE shop_id = $1`, ShopFrom(ctx)).
		Scan(&rawSettings, &rawStamps, &v.UpdatedAt, &v.UpdatedBy)
	if err != nil && !errors.Is(err, pgx.ErrNoRows) {
		return v, err
	}
	stored, stamps := map[string]string{}, map[string]string{}
	if err == nil {
		_ = json.Unmarshal(rawSettings, &stored)
		_ = json.Unmarshal(rawStamps, &stamps)
	}
	for k := range models.ShopSettingKeys {
		v.Settings[k] = stored[k]
		if st, ok := stamps[k]; ok {
			v.Stamps[k] = st
		}
	}
	return v, nil
}

// WebGetQuickProducts returns the layout with each button's product (Missing when the catalog lacks it).
func (s *Store) WebGetQuickProducts(ctx context.Context) (QuickProductsView, error) {
	v := QuickProductsView{Groups: []QuickGroupView{}}
	if err := requireShop(ctx); err != nil {
		return v, err
	}
	shop := ShopFrom(ctx)
	var raw []byte
	err := s.pool.QueryRow(ctx, `SELECT groups, updated_at, updated_by FROM quick_products WHERE shop_id = $1`, shop).Scan(&raw, &v.UpdatedAt, &v.UpdatedBy)
	if errors.Is(err, pgx.ErrNoRows) {
		return v, nil
	}
	if err != nil {
		return v, err
	}
	var groups []models.QuickGroup
	if err := json.Unmarshal(raw, &groups); err != nil {
		return v, err
	}
	ids := []string{}
	for _, g := range groups {
		ids = append(ids, g.Items...)
	}
	type prod struct {
		name, barcode string
		price         int64
		active        bool
	}
	found := map[string]prod{}
	if len(ids) > 0 {
		rows, err := s.pool.Query(ctx, `SELECT id, name, barcode, sale_price, is_active FROM products WHERE shop_id = $1 AND id = ANY($2)`, shop, ids)
		if err != nil {
			return v, err
		}
		for rows.Next() {
			var id string
			var p prod
			if err := rows.Scan(&id, &p.name, &p.barcode, &p.price, &p.active); err != nil {
				rows.Close()
				return v, err
			}
			found[id] = p
		}
		rows.Close()
		if err := rows.Err(); err != nil {
			return v, err
		}
	}
	for _, g := range groups {
		gv := QuickGroupView{ID: g.ID, Name: g.Name, Position: g.Position, Items: []QuickItemView{}}
		for _, id := range g.Items {
			p, ok := found[id]
			gv.Items = append(gv.Items, QuickItemView{ProductID: id, Name: p.name, Barcode: p.barcode, SalePrice: p.price, Active: p.active, Missing: !ok})
		}
		v.Groups = append(v.Groups, gv)
	}
	return v, nil
}
