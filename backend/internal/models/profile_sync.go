package models

import (
	"encoding/json"
	"errors"
	"fmt"
	"sort"
	"strings"
	"time"
	"unicode"
	"unicode/utf8"
)

// Profile sync events (docs/SYNC_PROTOCOL.md "Profile sync"): the data that used to stay on one kassa.
//
//   - customer_upsert {id, full_name, phone, notes, created_at, updated_at}: a nasiya customer's name / phone /
//     notes. Never carries or touches the balance (that moves only through customer_debt_tx).
//   - supplier_upsert {id, name, phone, notes, deadline_at, created_at, updated_at}: same for a supplier, plus the
//     payment deadline (YYYY-MM-DD, "" = none).
//   - shop_settings {settings: {key: value}, updated_at}: the shop-wide receipt / shop keys of ShopSettingKeys.
//     Printer, paper, copies, kassa number and every secret stay on the kassa and are never accepted here.
//   - quick_products {groups: [{id, name, position, items: [product id]}], updated_at}: the quick product
//     buttons of the sales screen, one document per shop.
//
// Conflict rule for all of them: the newest updated_at wins (ProfileStampWins). A field that is ABSENT from the
// payload keeps the stored value (never wiped). An event without updated_at (a kassa's one-time seed of data it
// had before this version) never overwrites anything: it only creates a missing row and fills empty fields.

// Limits shared with the kassa (desktop/src/db/profile_sync.rs).
const (
	MaxPartyName     = 80
	MaxPartyNotes    = 300
	MaxSettingValue  = 80
	MaxQuickGroups   = 12
	MaxQuickItems    = 60
	MaxQuickGroupLen = 40
	maxProfileIDLen  = 64
)

// ShopSettingKeys are the only settings keys that sync (desktop setting key -> max length). Everything else in
// the kassa's settings table (printer, paper width, copies, encoding, kassa number, tokens, PINs, owner phone used
// for PIN recovery, theme ...) stays local.
var ShopSettingKeys = map[string]int{
	"store_name":      MaxSettingValue,
	"store_phone":     32,
	"receipt_address": 60,
	"receipt_tagline": 40,
	"receipt_footer":  60,
}

// ProfileStampWins reports whether an event stamped incoming beats the stored stamp: newest wins, a tie applies
// (a replay of the same edit is harmless). An unstamped event never wins against anything (see LearnOnly).
func ProfileStampWins(incoming, stored string) bool {
	incoming, stored = strings.TrimSpace(incoming), strings.TrimSpace(stored)
	if incoming == "" {
		return false
	}
	if stored == "" {
		return true
	}
	in, errIn := time.Parse(time.RFC3339Nano, incoming)
	st, errSt := time.Parse(time.RFC3339Nano, stored)
	if errIn == nil && errSt == nil {
		return !in.Before(st)
	}
	return incoming >= stored
}

// cleanProfileText trims, drops control characters and collapses inner whitespace.
func cleanProfileText(s string) string {
	var b strings.Builder
	for _, r := range s {
		if r == '\n' || r == '\t' {
			r = ' '
		}
		if unicode.IsControl(r) || !unicode.IsPrint(r) {
			continue
		}
		b.WriteRune(r)
	}
	return strings.Join(strings.Fields(b.String()), " ")
}

func validProfileID(id string) bool {
	return id != "" && len(id) <= maxProfileIDLen && utf8.ValidString(id) && !strings.ContainsAny(id, " \t\r\n")
}

// PartyUpsert is a parsed customer_upsert / supplier_upsert. A nil field was absent (keep the stored value).
type PartyUpsert struct {
	ID         string
	Name       *string
	Phone      *string
	Notes      *string
	DeadlineAt *string // suppliers only
	CreatedAt  string
	UpdatedAt  string
}

// LearnOnly reports whether the event is a seed without a stamp (fill gaps only).
func (p PartyUpsert) LearnOnly() bool { return strings.TrimSpace(p.UpdatedAt) == "" }

func optText(raw *string, max int, what string) (*string, error) {
	if raw == nil {
		return nil, nil
	}
	v := cleanProfileText(*raw)
	if utf8.RuneCountInString(v) > max {
		return nil, fmt.Errorf("%s longer than %d characters", what, max)
	}
	return &v, nil
}

// ParsePartyUpsert validates a customer_upsert (supplier = false) or supplier_upsert payload. A customer's name
// travels as full_name (the kassa's column); name is accepted too.
func ParsePartyUpsert(raw json.RawMessage, supplier bool) (PartyUpsert, error) {
	var in struct {
		ID         string  `json:"id"`
		Name       *string `json:"name"`
		FullName   *string `json:"full_name"`
		Phone      *string `json:"phone"`
		Notes      *string `json:"notes"`
		DeadlineAt *string `json:"deadline_at"`
		CreatedAt  string  `json:"created_at"`
		UpdatedAt  string  `json:"updated_at"`
	}
	if err := json.Unmarshal(raw, &in); err != nil {
		return PartyUpsert{}, err
	}
	out := PartyUpsert{ID: strings.TrimSpace(in.ID), CreatedAt: strings.TrimSpace(in.CreatedAt), UpdatedAt: strings.TrimSpace(in.UpdatedAt)}
	if !validProfileID(out.ID) {
		return out, errors.New("missing or invalid id")
	}
	name := in.Name
	if !supplier && in.FullName != nil {
		name = in.FullName
	}
	var err error
	if out.Name, err = optText(name, MaxPartyName, "name"); err != nil {
		return out, err
	}
	if out.Name != nil && *out.Name == "" {
		out.Name = nil // a name is never blanked: "" means keep
	}
	if out.Phone, err = optText(in.Phone, 32, "phone"); err != nil {
		return out, err
	}
	if out.Notes, err = optText(in.Notes, MaxPartyNotes, "notes"); err != nil {
		return out, err
	}
	if supplier && in.DeadlineAt != nil {
		d := strings.TrimSpace(*in.DeadlineAt)
		if d != "" {
			if _, perr := time.Parse("2006-01-02", d); perr != nil {
				return out, errors.New("deadline_at must be YYYY-MM-DD or empty")
			}
		}
		out.DeadlineAt = &d
	}
	if out.UpdatedAt != "" {
		if _, perr := time.Parse(time.RFC3339Nano, out.UpdatedAt); perr != nil {
			return out, errors.New("updated_at must be RFC3339")
		}
	}
	return out, nil
}

// ShopSettingsEvent is a parsed shop_settings event: only allow-listed keys, values cleaned.
type ShopSettingsEvent struct {
	Settings  map[string]string `json:"settings"`
	UpdatedAt string            `json:"updated_at"`
}

// ParseShopSettings validates a shop_settings payload. Unknown keys are dropped (a newer kassa may send more,
// device-local keys are never accepted); a known key with a bad value rejects the event.
func ParseShopSettings(raw json.RawMessage) (ShopSettingsEvent, error) {
	var in struct {
		Settings  map[string]json.RawMessage `json:"settings"`
		UpdatedAt string                     `json:"updated_at"`
	}
	if err := json.Unmarshal(raw, &in); err != nil {
		return ShopSettingsEvent{}, err
	}
	out := ShopSettingsEvent{Settings: map[string]string{}, UpdatedAt: strings.TrimSpace(in.UpdatedAt)}
	if out.UpdatedAt != "" {
		if _, err := time.Parse(time.RFC3339Nano, out.UpdatedAt); err != nil {
			return out, errors.New("updated_at must be RFC3339")
		}
	}
	for k, v := range in.Settings {
		max, ok := ShopSettingKeys[k]
		if !ok {
			continue
		}
		var s string
		if err := json.Unmarshal(v, &s); err != nil {
			return out, fmt.Errorf("setting %s must be a string", k)
		}
		s = cleanProfileText(s)
		if utf8.RuneCountInString(s) > max {
			return out, fmt.Errorf("setting %s longer than %d characters", k, max)
		}
		if k == "store_name" && s == "" {
			continue // the shop always keeps a name
		}
		out.Settings[k] = s
	}
	if len(out.Settings) == 0 {
		return out, errors.New("no shop setting in the payload")
	}
	return out, nil
}

// QuickGroup is one section of the quick product buttons.
type QuickGroup struct {
	ID       string   `json:"id"`
	Name     string   `json:"name"`
	Position int      `json:"position"`
	Items    []string `json:"items"`
}

// QuickProducts is the whole layout of a shop. Groups == nil means the payload had no groups (keep).
type QuickProducts struct {
	Groups    []QuickGroup `json:"groups"`
	UpdatedAt string       `json:"updated_at"`
}

// ParseQuickProducts validates a quick_products payload: unique group ids and names, at most MaxQuickGroups
// groups of MaxQuickItems products, groups sorted by position (renumbered 0..n), duplicate items dropped.
func ParseQuickProducts(raw json.RawMessage) (QuickProducts, bool, error) {
	var in struct {
		Groups    *[]QuickGroup `json:"groups"`
		UpdatedAt string        `json:"updated_at"`
	}
	if err := json.Unmarshal(raw, &in); err != nil {
		return QuickProducts{}, false, err
	}
	out := QuickProducts{UpdatedAt: strings.TrimSpace(in.UpdatedAt)}
	if out.UpdatedAt != "" {
		if _, err := time.Parse(time.RFC3339Nano, out.UpdatedAt); err != nil {
			return out, false, errors.New("updated_at must be RFC3339")
		}
	}
	if in.Groups == nil {
		return out, false, nil // nothing to apply: an absent layout keeps the stored one
	}
	groups, err := NormalizeQuickGroups(*in.Groups)
	if err != nil {
		return out, false, err
	}
	out.Groups = groups
	return out, true, nil
}

// NormalizeQuickGroups checks and canonicalizes a layout (also used by the web form).
func NormalizeQuickGroups(in []QuickGroup) ([]QuickGroup, error) {
	if len(in) > MaxQuickGroups {
		return nil, fmt.Errorf("at most %d groups", MaxQuickGroups)
	}
	groups := make([]QuickGroup, 0, len(in))
	ids, names := map[string]bool{}, map[string]bool{}
	for _, g := range in {
		g.ID = strings.TrimSpace(g.ID)
		g.Name = cleanProfileText(g.Name)
		if !validProfileID(g.ID) || ids[g.ID] {
			return nil, errors.New("group id missing, invalid or repeated")
		}
		n := utf8.RuneCountInString(g.Name)
		if n < 2 || n > MaxQuickGroupLen || names[strings.ToLower(g.Name)] {
			return nil, fmt.Errorf("group name %q invalid or repeated", g.Name)
		}
		ids[g.ID], names[strings.ToLower(g.Name)] = true, true
		seen := map[string]bool{}
		items := make([]string, 0, len(g.Items))
		for _, it := range g.Items {
			it = strings.TrimSpace(it)
			if !validProfileID(it) {
				return nil, errors.New("invalid product id in a group")
			}
			if !seen[it] {
				seen[it] = true
				items = append(items, it)
			}
		}
		if len(items) > MaxQuickItems {
			return nil, fmt.Errorf("at most %d products in a group", MaxQuickItems)
		}
		g.Items = items
		groups = append(groups, g)
	}
	sort.SliceStable(groups, func(i, j int) bool { return groups[i].Position < groups[j].Position })
	for i := range groups {
		groups[i].Position = i
	}
	return groups, nil
}

// ProductTax are the optional tax fields of a product_upsert (fiscal receipts). nil = absent, keep.
type ProductTax struct {
	MXIK        *string `json:"mxik"`
	PackageCode *string `json:"package_code"`
	VatPercent  *int64  `json:"vat_percent"`
}

// Any reports whether at least one tax field is present.
func (t ProductTax) Any() bool { return t.MXIK != nil || t.PackageCode != nil || t.VatPercent != nil }

func allDigits(s string) bool {
	for _, c := range s {
		if c < '0' || c > '9' {
			return false
		}
	}
	return true
}

// ValidMXIK: "" (none) or the 17-digit classifier code (desktop ProductTax::parse).
func ValidMXIK(s string) bool { return s == "" || (len(s) == 17 && allDigits(s)) }

// ValidPackageCode: "" or up to 10 digits.
func ValidPackageCode(s string) bool { return s == "" || (len(s) <= 10 && allDigits(s)) }

// ValidVatPercent: 0..100.
func ValidVatPercent(v int64) bool { return v >= 0 && v <= 100 }

// SanitizeProductTax trims the fields and drops (sets nil) any invalid one, so a bad code never costs the rest of
// a product edit. dropped names the fields that were dropped.
func SanitizeProductTax(t ProductTax) (out ProductTax, dropped []string) {
	if t.MXIK != nil {
		v := strings.TrimSpace(*t.MXIK)
		if ValidMXIK(v) {
			out.MXIK = &v
		} else {
			dropped = append(dropped, "mxik")
		}
	}
	if t.PackageCode != nil {
		v := strings.TrimSpace(*t.PackageCode)
		if ValidPackageCode(v) {
			out.PackageCode = &v
		} else {
			dropped = append(dropped, "package_code")
		}
	}
	if t.VatPercent != nil {
		if ValidVatPercent(*t.VatPercent) {
			v := *t.VatPercent
			out.VatPercent = &v
		} else {
			dropped = append(dropped, "vat_percent")
		}
	}
	return out, dropped
}
