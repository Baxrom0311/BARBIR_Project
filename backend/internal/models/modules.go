package models

import (
	"encoding/json"
	"errors"
	"fmt"
	"sort"
	"strings"
)

// Business types and modules (docs/design/business-types.md). One registry shared by the server, the kassa
// (desktop/src/modules/mod.rs) and the phone (mobile/lib/models/business_modules.dart): keep the three in step.
//
// Storage: the shop's profile {business_type, modules (owner overrides), updated_at} travels as the
// "business_modules" sync event (last writer wins by updated_at) and is kept in shop_modules (migration 034).
// Turning a module off only hides screens and buttons: no data is ever deleted.
//
// Cafe mode keeps its own switches in the cafe_features profile (shop_features). The cafe modules of this
// registry (tables, kitchen, modifiers, recipes, waiter) and, IN CAFE MODE, delivery are ALIASES of those switches:
// their state is read from cafe_features, never from the overrides, so older cafe kassas keep working unchanged.
// Outside cafe mode delivery is an ordinary (opt-in) general module, e.g. for building materials shops.

// Business types (the new list). "shop" of the cafe profile is the grocery type.
const (
	BizGrocery  = "grocery"
	BizCafe     = "cafe"
	BizFastfood = "fastfood"
	BizClothing = "clothing"
	BizBuilding = "building"
)

// BusinessTypes lists every business type in display order.
var BusinessTypes = []string{BizGrocery, BizCafe, BizFastfood, BizClothing, BizBuilding}

// Module codes.
const (
	ModPackUnits         = "pack_units"
	ModWeighed           = "weighed"
	ModMarking           = "marking"
	ModNasiya            = "nasiya"
	ModSuppliersDebt     = "suppliers_debt"
	ModReorder           = "reorder"
	ModPriceTags         = "price_tags"
	ModExpiry            = "expiry"
	ModVariants          = "variants"
	ModExchange          = "exchange"
	ModSeasonalDiscounts = "seasonal_discounts"
	ModWholesale         = "wholesale"
	ModDelivery          = "delivery"
	ModTables            = "tables"
	ModKitchen           = "kitchen"
	ModModifiers         = "modifiers"
	ModRecipes           = "recipes"
	ModWaiter            = "waiter"
	ModSerials           = "serials"
)

// Module kinds.
const (
	// ModuleGeneral is built and switched by the owner's overrides.
	ModuleGeneral = "general"
	// ModuleCafe is built for cafe / fast-food only and mirrors a cafe_features switch (alias).
	ModuleCafe = "cafe"
	// ModuleSoon is not built yet ("Tez orada"): never effective, cannot be enabled.
	ModuleSoon = "soon"
)

// ModuleDef is one registry entry.
type ModuleDef struct {
	Code string `json:"code"`
	Kind string `json:"kind"`
	// CafeAlias names the cafe_features switches this module mirrors (any of them on = module on). A general module
	// with an alias (delivery) follows the alias in cafe mode and the overrides / defaults otherwise.
	CafeAlias []string `json:"cafe_alias,omitempty"`
	// OptIn: built after the module profile existed, so a shop that never saved a profile does NOT get it (only
	// an explicit override or the business type's default switches it on). Grocery shops stay unchanged.
	OptIn bool `json:"opt_in,omitempty"`
}

// Modules is the registry in display order.
var Modules = []ModuleDef{
	{Code: ModPackUnits, Kind: ModuleGeneral},
	{Code: ModWeighed, Kind: ModuleGeneral},
	{Code: ModMarking, Kind: ModuleGeneral},
	{Code: ModNasiya, Kind: ModuleGeneral},
	{Code: ModSuppliersDebt, Kind: ModuleGeneral},
	{Code: ModReorder, Kind: ModuleGeneral},
	{Code: ModPriceTags, Kind: ModuleGeneral},
	{Code: ModExpiry, Kind: ModuleGeneral},
	{Code: ModVariants, Kind: ModuleGeneral},
	{Code: ModExchange, Kind: ModuleGeneral},
	{Code: ModSeasonalDiscounts, Kind: ModuleGeneral},
	{Code: ModWholesale, Kind: ModuleGeneral, OptIn: true},
	{Code: ModDelivery, Kind: ModuleGeneral, OptIn: true, CafeAlias: []string{"delivery"}},
	{Code: ModTables, Kind: ModuleCafe, CafeAlias: []string{"tables"}},
	{Code: ModKitchen, Kind: ModuleCafe, CafeAlias: []string{"kitchen_printer", "kds", "kitchen_stations"}},
	{Code: ModModifiers, Kind: ModuleCafe, CafeAlias: []string{"modifiers"}},
	{Code: ModRecipes, Kind: ModuleCafe, CafeAlias: []string{"recipes"}},
	{Code: ModWaiter, Kind: ModuleCafe, CafeAlias: []string{"waiter_app"}},
	{Code: ModSerials, Kind: ModuleSoon},
}

// DefaultModules is the module set switched on when the owner picks a business type (the design doc table).
// Cafe "weighed (ixtiyoriy)" is optional: off by default, the owner may switch it on.
var DefaultModules = map[string][]string{
	BizGrocery:  {ModPackUnits, ModWeighed, ModMarking, ModNasiya, ModSuppliersDebt, ModReorder, ModPriceTags, ModExpiry},
	BizCafe:     {ModTables, ModKitchen, ModModifiers, ModRecipes, ModWaiter},
	BizFastfood: {ModTables, ModKitchen, ModModifiers, ModRecipes, ModWaiter},
	BizClothing: {ModVariants, ModExchange, ModSeasonalDiscounts, ModPriceTags, ModNasiya},
	BizBuilding: {ModWeighed, ModWholesale, ModNasiya, ModSuppliersDebt, ModDelivery, ModReorder},
}

// ModuleByCode returns the registry entry of code.
func ModuleByCode(code string) (ModuleDef, bool) {
	for _, m := range Modules {
		if m.Code == code {
			return m, true
		}
	}
	return ModuleDef{}, false
}

// KnownBusinessType reports whether t is one of BusinessTypes.
func KnownBusinessType(t string) bool {
	for _, b := range BusinessTypes {
		if b == t {
			return true
		}
	}
	return false
}

// NormalizeBusinessType maps the legacy cafe-profile value "shop" (and "") to grocery; other values unchanged.
func NormalizeBusinessType(t string) string {
	t = strings.TrimSpace(strings.ToLower(t))
	if t == "" || t == BusinessShop {
		return BizGrocery
	}
	return t
}

// DefaultOn reports whether code is in the default set of business type t.
func DefaultOn(t, code string) bool {
	for _, c := range DefaultModules[NormalizeBusinessType(t)] {
		if c == code {
			return true
		}
	}
	return false
}

// BusinessModules is the stored module profile of a shop.
type BusinessModules struct {
	BusinessType string          `json:"business_type"`
	Modules      map[string]bool `json:"modules"`
	UpdatedAt    string          `json:"updated_at,omitempty"`
}

// Limits of a module profile.
const (
	MaxBusinessModulesBytes = 4 << 10
	maxModuleOverrides      = 64
	maxModuleCodeLen        = 40
)

// ParseBusinessModules validates a business_modules payload. strict (owner / admin PUT) refuses module codes the
// registry does not know; a sync event (strict = false) keeps them, so a newer kassa's profile round-trips.
// business_type "shop" is accepted and stored as grocery.
func ParseBusinessModules(raw []byte, strict bool) (BusinessModules, error) {
	if len(raw) > MaxBusinessModulesBytes {
		return BusinessModules{}, errors.New("modules profile too large")
	}
	var obj map[string]json.RawMessage
	if err := json.Unmarshal(raw, &obj); err != nil || obj == nil {
		return BusinessModules{}, errors.New("modules profile must be a JSON object")
	}
	var p BusinessModules
	if err := json.Unmarshal(raw, &p); err != nil {
		return BusinessModules{}, fmt.Errorf("modules profile: %v", err)
	}
	p.BusinessType = NormalizeBusinessType(p.BusinessType)
	if !KnownBusinessType(p.BusinessType) {
		return BusinessModules{}, fmt.Errorf("business_type %q is not one of %s", p.BusinessType, strings.Join(BusinessTypes, "|"))
	}
	if len(p.Modules) > maxModuleOverrides {
		return BusinessModules{}, errors.New("too many modules")
	}
	clean := make(map[string]bool, len(p.Modules))
	for code, on := range p.Modules {
		code = strings.TrimSpace(code)
		if code == "" || len(code) > maxModuleCodeLen {
			return BusinessModules{}, fmt.Errorf("bad module code %q", code)
		}
		if _, ok := ModuleByCode(code); !ok && strict {
			return BusinessModules{}, fmt.Errorf("unknown module %q", code)
		}
		clean[code] = on
	}
	p.Modules = clean
	p.UpdatedAt = strings.TrimSpace(p.UpdatedAt)
	return p, nil
}

// cafeSwitches reads the cafe_features profile: whether it is in cafe mode and its boolean switches.
func cafeSwitches(features json.RawMessage) (bool, map[string]bool) {
	if len(features) == 0 {
		return false, nil
	}
	var obj map[string]json.RawMessage
	if json.Unmarshal(features, &obj) != nil {
		return false, nil
	}
	sw := map[string]bool{}
	for k, v := range obj {
		var b bool
		if json.Unmarshal(v, &b) == nil {
			sw[k] = b
		}
	}
	bt := BusinessType(features)
	return bt == BusinessCafe || bt == BusinessFastfood, sw
}

// ResolveBusinessType is the shop's business type: the cafe profile decides cafe vs. not (it is what the kassas
// actually run), the module profile picks among the non-cafe types. cafe_features business_type cafe|fastfood
// wins; otherwise a stored cafe|fastfood module profile falls back to grocery; no profile = grocery.
func ResolveBusinessType(p *BusinessModules, features json.RawMessage) string {
	if cafe, _ := cafeSwitches(features); cafe {
		return BusinessType(features)
	}
	if p == nil {
		return BizGrocery
	}
	t := NormalizeBusinessType(p.BusinessType)
	if t == BizCafe || t == BizFastfood || !KnownBusinessType(t) {
		return BizGrocery
	}
	return t
}

// EffectiveModules is the sorted list of modules that are ON for a shop.
//   - soon modules: never on;
//   - cafe modules (and delivery in cafe mode): on when the cafe profile is in cafe mode and any aliased switch is
//     on (delivery also needs order_types, like the kassa);
//   - general modules: p == nil (never configured, every shop before this feature) = ON only when the module is
//     in the grocery default set (exactly the 8 modules built before the profile existed), so nothing disappears
//     for existing shops and later modules (variants, exchange, seasonal_discounts and the opt-in wholesale,
//     delivery) never appear uninvited; otherwise the owner's override, else the business type's default.
func EffectiveModules(p *BusinessModules, features json.RawMessage) []string {
	cafe, sw := cafeSwitches(features)
	t := ResolveBusinessType(p, features)
	out := []string{}
	for _, m := range Modules {
		on := false
		aliased := m.Kind == ModuleCafe || (m.Kind == ModuleGeneral && cafe && len(m.CafeAlias) > 0)
		switch {
		case aliased:
			if cafe {
				for _, a := range m.CafeAlias {
					on = on || sw[a]
				}
				if m.Code == ModDelivery {
					on = on && sw["order_types"]
				}
			}
		case m.Kind == ModuleGeneral:
			if p == nil {
				on = DefaultOn(BizGrocery, m.Code)
			} else if v, ok := p.Modules[m.Code]; ok {
				on = v
			} else {
				on = DefaultOn(t, m.Code)
			}
		}
		if on {
			out = append(out, m.Code)
		}
	}
	sort.Strings(out)
	return out
}

// ShopModulesView is the GET /api/v1/shop/modules answer.
type ShopModulesView struct {
	// BusinessType is the resolved type (see ResolveBusinessType).
	BusinessType string `json:"business_type"`
	// ChosenType is the type the owner (or a kassa) saved, cafe / fast-food included ("" = never saved). The resolved
	// BusinessType falls back to grocery for cafe / fast-food until a kassa runs cafe mode; the web onboarding and
	// the kassa linking page use ChosenType to keep the owner's choice.
	ChosenType string `json:"chosen_type"`
	// Configured is false until the owner (or a kassa) saved a module profile: until then the grocery set is on.
	Configured bool            `json:"configured"`
	Modules    map[string]bool `json:"modules"`
	Effective  []string        `json:"effective"`
	UpdatedAt  string          `json:"updated_at"`
	// Registry and Defaults let the web / phone draw the settings screen without hard-coding the lists.
	Registry []ModuleDef         `json:"registry"`
	Defaults map[string][]string `json:"defaults"`
}

// BuildShopModulesView assembles the GET answer from the stored profile (nil = never saved) and cafe profile.
func BuildShopModulesView(p *BusinessModules, features json.RawMessage) ShopModulesView {
	v := ShopModulesView{
		BusinessType: ResolveBusinessType(p, features),
		Configured:   p != nil,
		Modules:      map[string]bool{},
		Effective:    EffectiveModules(p, features),
		Registry:     Modules,
		Defaults:     DefaultModules,
	}
	if p != nil {
		for k, on := range p.Modules {
			v.Modules[k] = on
		}
		v.UpdatedAt = p.UpdatedAt
		v.ChosenType = NormalizeBusinessType(p.BusinessType)
	}
	return v
}
