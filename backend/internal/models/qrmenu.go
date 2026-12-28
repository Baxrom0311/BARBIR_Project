package models

import (
	"encoding/json"
	"errors"
	"sort"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"
)

// QR menu (cafe module qr_menu, docs/superpowers/specs/2026-12-27-cafe-qr-menu.md): a public, read-only menu page
// guests open by scanning a QR code on the table. The kassa generates a random token and syncs it as the cafe_config
// entity kind "qr_menu", key "menu", data {"token": "...", "title": "..."}. The page is only shown while the shop's
// feature profile is a fast-food / cafe with the qr_menu switch on.

// CafeConfigQRMenu is the kind of the QR menu settings entity (one per shop, key QRMenuKey).
const CafeConfigQRMenu = "qr_menu"

// QRMenuKey is the only key of the qr_menu kind.
const QRMenuKey = "menu"

// Token limits: the kassa makes 32 random characters; anything 22..64 of [A-Za-z0-9_-] is accepted.
const (
	QRMenuTokenMin   = 22
	QRMenuTokenMax   = 64
	maxQRMenuTitle   = 100
	maxQRMenuItems   = 2000
	qrMenuOtherGroup = "Boshqa"
)

// ValidQRMenuToken reports whether s has the shape of a QR menu token (22..64 characters of A-Z a-z 0-9 _ -).
func ValidQRMenuToken(s string) bool {
	if len(s) < QRMenuTokenMin || len(s) > QRMenuTokenMax {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if !(c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '_' || c == '-') {
			return false
		}
	}
	return true
}

// QRMenuSettings is the data of the qr_menu entity.
type QRMenuSettings struct {
	Token string `json:"token"`
	Title string `json:"title"`
	// RotatedAt (RFC 3339) is when Token was made ("Yangi havola" / module switched on). The token with the newest
	// RotatedAt wins regardless of updated_at (see MergeQRMenu); "" = an older kassa (oldest).
	RotatedAt string `json:"rotated_at,omitempty"`
}

// ParseQRMenuSettings validates the data object of a qr_menu entity: a well-formed token and a title of at most
// 100 characters.
func ParseQRMenuSettings(data json.RawMessage) (QRMenuSettings, error) {
	var s QRMenuSettings
	if err := json.Unmarshal(data, &s); err != nil {
		return QRMenuSettings{}, errors.New("qr_menu data: token and title must be strings")
	}
	s.Token = strings.TrimSpace(s.Token)
	s.Title = strings.TrimSpace(s.Title)
	s.RotatedAt = strings.TrimSpace(s.RotatedAt)
	if len(s.RotatedAt) > 40 {
		return QRMenuSettings{}, errors.New("qr_menu rotated_at too long")
	}
	if !ValidQRMenuToken(s.Token) {
		return QRMenuSettings{}, errors.New("qr_menu token must be 22..64 characters of A-Z a-z 0-9 _ -")
	}
	if utf8.RuneCountInString(s.Title) > maxQRMenuTitle {
		return QRMenuSettings{}, errors.New("qr_menu title too long")
	}
	return s, nil
}

// QRRotationNewer reports whether token a (made at aAt) beats token b (made at bAt): the newer rotated_at wins, an
// unreadable / missing one is the oldest, and equal times are broken by the larger token so every kassa and the
// server pick the same one. The kassa (desktop cafe/qr_menu.rs rotation_newer) implements the same rule.
func QRRotationNewer(aAt, aTok, bAt, bTok string) bool {
	pa, ea := time.Parse(time.RFC3339Nano, strings.TrimSpace(aAt))
	pb, eb := time.Parse(time.RFC3339Nano, strings.TrimSpace(bAt))
	switch {
	case ea == nil && eb == nil && !pa.Equal(pb):
		return pa.After(pb)
	case ea == nil && eb != nil:
		return true
	case ea != nil && eb == nil:
		return false
	}
	return aTok > bTok
}

// MergeQRMenu merges an incoming qr_menu entity into the stored one: the token (with its rotated_at) is the one
// rotated last (QRRotationNewer), the title is last writer wins by updated_at (an equal stamp applies, like every
// cafe_config entity), and the result is stamped with the newer updated_at. So a kassa that pushes a title change
// with a stale token can never undo another kassa's "Yangi havola", and a late rotation still wins over a newer
// title-only edit. changed = false when the stored entity stays as it is.
func MergeQRMenu(stored QRMenuSettings, storedAt time.Time, in QRMenuSettings, inAt time.Time) (QRMenuSettings, time.Time, bool) {
	out, at := stored, storedAt
	if QRRotationNewer(in.RotatedAt, in.Token, stored.RotatedAt, stored.Token) {
		out.Token, out.RotatedAt = in.Token, in.RotatedAt
	}
	if !inAt.Before(storedAt) {
		out.Title = in.Title
		at = inAt
	}
	return out, at, out != stored || !at.Equal(storedAt)
}

// QRMenuEnabled reports whether a stored feature profile shows the QR menu: business_type fastfood|cafe AND the
// qr_menu switch on. Absent / unreadable profiles = false.
func QRMenuEnabled(features json.RawMessage) bool {
	var probe struct {
		BusinessType string `json:"business_type"`
		QRMenu       bool   `json:"qr_menu"`
	}
	if len(features) == 0 || json.Unmarshal(features, &probe) != nil {
		return false
	}
	return (probe.BusinessType == BusinessFastfood || probe.BusinessType == BusinessCafe) && probe.QRMenu
}

// QRMenuProduct is the only product data the menu page ever reads (no cost price or supplier). Stock is read only
// to decide "available"; the number itself never reaches the guest.
type QRMenuProduct struct {
	ID         string
	Name       string
	Category   string
	SalePrice  int64
	Unit       string
	TrackStock bool
	StockQty   int64
}

// QRMenuSource is everything the store hands to BuildQRMenu for one shop. MenuItems / Stops / Combos hold the data
// objects of the live (non deleted) cafe_config entities of those kinds, by key (= product id).
type QRMenuSource struct {
	ShopID    string
	Settings  QRMenuSettings
	StoreName string // fallback title (account shop name), may be ""
	Features  json.RawMessage
	Products  []QRMenuProduct // active products only
	MenuItems map[string]json.RawMessage
	Stops     map[string]json.RawMessage
	Combos    map[string]json.RawMessage
	// Tables are the shop's cafe tables (cafe_config kind "table"), for the per-table QR (see qrcall.go).
	Tables []QRTable
}

// QRMenu is the public menu (the JSON form of GET /menu/{token}.json, also rendered as HTML).
type QRMenu struct {
	Title      string           `json:"title"`
	Categories []QRMenuCategory `json:"categories"`
	// Table is the label of the table whose card was scanned (/menu/{token}?t={ref}); "" without / with an unknown ref.
	Table string `json:"table,omitempty"`
	// Calls is true when the page offers "Ofitsiantni chaqirish" / "Hisobni so'rash" (a known table + qr_call on).
	Calls bool `json:"calls,omitempty"`
}

// QRMenuCategory is one menu section, in display order.
type QRMenuCategory struct {
	Name  string       `json:"name"`
	Items []QRMenuItem `json:"items"`
}

// QRMenuItem is one dish as guests see it.
type QRMenuItem struct {
	Name     string `json:"name"`
	PriceUZS int64  `json:"price_uzs"`
	// Unit is "" for pieces, else kg|litr|metr (price per whole unit).
	Unit string `json:"unit,omitempty"`
	// Available is false while the dish is on the stop-list or out of stock ("Hozir yo'q").
	Available bool `json:"available"`
	// Description lists a combo's default components ("Burger + Kartoshka fri + Kola"), "" otherwise.
	Description string `json:"description,omitempty"`
}

type qrMenuRow struct {
	item     QRMenuItem
	category string
	sort     int64
}

// BuildQRMenu builds the guest menu from what the kassas synced. Rules (same as the kassa's menu screen,
// desktop cafe_menu): active products, hidden when their menu_item says is_visible = false, ordered by category
// (case-insensitive), then sort_order, then name. Products without a price (sale_price <= 0: ingredients, free
// modifier options) are left out. With the stop_list module on, a stopped dish is shown as not available; a stop
// counts only on its own Tashkent day (today, YYYY-MM-DD) unless the profile keeps stops overnight. A product whose
// stock is counted and is <= 0 is shown as not available too; stock is NOT counted only for a track_stock = false
// dish while the stockless rule is on (StocklessEnabled: fast-food / cafe + sell_without_stock), the kassa's rule.
func BuildQRMenu(src QRMenuSource, today string) QRMenu {
	var probe struct {
		StopList          bool `json:"stop_list"`
		StopKeepOvernight bool `json:"stop_keep_overnight"`
		Combos            bool `json:"combos"`
	}
	if len(src.Features) > 0 {
		_ = json.Unmarshal(src.Features, &probe)
	}
	stockless := StocklessEnabled(src.Features)
	names := make(map[string]string, len(src.Products))
	for _, p := range src.Products {
		names[p.ID] = strings.TrimSpace(p.Name)
	}

	rows := make([]qrMenuRow, 0, len(src.Products))
	for _, p := range src.Products {
		if p.SalePrice <= 0 || strings.TrimSpace(p.Name) == "" {
			continue
		}
		var mi struct {
			SortOrder int64 `json:"sort_order"`
			IsVisible *bool `json:"is_visible"`
		}
		if raw, ok := src.MenuItems[p.ID]; ok {
			_ = json.Unmarshal(raw, &mi)
		}
		if mi.IsVisible != nil && !*mi.IsVisible {
			continue
		}
		item := QRMenuItem{Name: strings.TrimSpace(p.Name), PriceUZS: p.SalePrice, Available: true}
		if IsMeasuredUnit(p.Unit) {
			item.Unit = p.Unit
		}
		if p.StockQty <= 0 && !(stockless && !p.TrackStock) {
			item.Available = false
		}
		if probe.StopList {
			if raw, ok := src.Stops[p.ID]; ok && stopActive(raw, today, probe.StopKeepOvernight) {
				item.Available = false
			}
		}
		if probe.Combos {
			if raw, ok := src.Combos[p.ID]; ok {
				item.Description = comboDescription(raw, names)
			}
		}
		cat := strings.TrimSpace(p.Category)
		if cat == "" {
			cat = qrMenuOtherGroup
		}
		rows = append(rows, qrMenuRow{item: item, category: cat, sort: mi.SortOrder})
		if len(rows) >= maxQRMenuItems {
			break
		}
	}
	sort.SliceStable(rows, func(i, j int) bool {
		ci, cj := strings.ToLower(rows[i].category), strings.ToLower(rows[j].category)
		if ci != cj {
			return ci < cj
		}
		if rows[i].sort != rows[j].sort {
			return rows[i].sort < rows[j].sort
		}
		return strings.ToLower(rows[i].item.Name) < strings.ToLower(rows[j].item.Name)
	})

	out := QRMenu{Title: strings.TrimSpace(src.Settings.Title), Categories: []QRMenuCategory{}}
	if out.Title == "" {
		out.Title = strings.TrimSpace(src.StoreName)
	}
	if out.Title == "" {
		out.Title = "Menyu"
	}
	for _, r := range rows {
		n := len(out.Categories)
		if n == 0 || !strings.EqualFold(out.Categories[n-1].Name, r.category) {
			out.Categories = append(out.Categories, QRMenuCategory{Name: r.category})
			n++
		}
		out.Categories[n-1].Items = append(out.Categories[n-1].Items, r.item)
	}
	return out
}

// stopActive reports whether a stop entity's data (desktop stop_data: {product_id, stop_day, ...}) still counts.
func stopActive(raw json.RawMessage, today string, keepOvernight bool) bool {
	var s struct {
		StopDay string `json:"stop_day"`
	}
	if json.Unmarshal(raw, &s) != nil {
		return false
	}
	return keepOvernight || strings.TrimSpace(s.StopDay) == today
}

// comboDescription joins a combo's default components by name ("2× Burger + Kola"); "" when none is known.
func comboDescription(raw json.RawMessage, names map[string]string) string {
	var c struct {
		Slots []struct {
			Name             string `json:"name"`
			Qty              int64  `json:"qty"`
			DefaultProductID string `json:"default_product_id"`
		} `json:"slots"`
	}
	if json.Unmarshal(raw, &c) != nil {
		return ""
	}
	parts := make([]string, 0, len(c.Slots))
	for _, s := range c.Slots {
		name := names[s.DefaultProductID]
		if name == "" {
			name = strings.TrimSpace(s.Name)
		}
		if name == "" {
			continue
		}
		if s.Qty > 1 {
			name = strconv.FormatInt(s.Qty, 10) + "× " + name
		}
		parts = append(parts, name)
	}
	return clipRunes(strings.Join(parts, " + "), 300)
}

// FormatUZS formats a so'm amount with thin-space thousands groups: 12500 -> "12 500".
func FormatUZS(v int64) string {
	neg := v < 0
	if neg {
		v = -v
	}
	s := strconv.FormatInt(v, 10)
	var b strings.Builder
	for i, c := range s {
		if i > 0 && (len(s)-i)%3 == 0 {
			b.WriteString(" ")
		}
		b.WriteRune(c)
	}
	if neg {
		return "-" + b.String()
	}
	return b.String()
}
