package models

import (
	"encoding/json"
	"reflect"
	"sort"
	"strings"
	"testing"
)

func TestModuleRegistryIsComplete(t *testing.T) {
	want := []string{"pack_units", "weighed", "marking", "nasiya", "suppliers_debt", "reorder", "price_tags", "expiry",
		"variants", "exchange", "seasonal_discounts", "wholesale", "delivery", "tables", "kitchen", "modifiers",
		"recipes", "waiter", "serials"}
	var got []string
	seen := map[string]bool{}
	for _, m := range Modules {
		if seen[m.Code] {
			t.Errorf("duplicate module %s", m.Code)
		}
		seen[m.Code] = true
		got = append(got, m.Code)
		switch m.Kind {
		case ModuleGeneral, ModuleSoon:
			if len(m.CafeAlias) != 0 {
				t.Errorf("%s: only cafe modules alias cafe switches", m.Code)
			}
		case ModuleCafe:
			if len(m.CafeAlias) == 0 {
				t.Errorf("%s: cafe module without alias", m.Code)
			}
		default:
			t.Errorf("%s: kind %q", m.Code, m.Kind)
		}
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("registry = %v\nwant %v", got, want)
	}
	for _, code := range []string{"wholesale", "serials"} {
		if m, _ := ModuleByCode(code); m.Kind != ModuleSoon {
			t.Errorf("%s must be 'soon' (not built yet)", code)
		}
	}
	for _, code := range []string{"variants", "exchange", "seasonal_discounts"} {
		if m, _ := ModuleByCode(code); m.Kind != ModuleGeneral {
			t.Errorf("%s must be 'general' (clothing modules are built)", code)
		}
	}
}

func TestDefaultModuleSetsMatchDesignDoc(t *testing.T) {
	want := map[string]string{
		"grocery":  "expiry marking nasiya pack_units price_tags reorder suppliers_debt weighed",
		"cafe":     "kitchen modifiers recipes tables waiter",
		"fastfood": "kitchen modifiers recipes tables waiter",
		"clothing": "exchange nasiya price_tags seasonal_discounts variants",
		"building": "delivery nasiya reorder suppliers_debt weighed wholesale",
	}
	if len(DefaultModules) != len(want) || len(BusinessTypes) != len(want) {
		t.Fatalf("types: %v / %v", BusinessTypes, DefaultModules)
	}
	for bt, codes := range want {
		got := append([]string(nil), DefaultModules[bt]...)
		sort.Strings(got)
		if strings.Join(got, " ") != codes {
			t.Errorf("%s defaults = %v, want %s", bt, got, codes)
		}
		for _, c := range got {
			if _, ok := ModuleByCode(c); !ok {
				t.Errorf("%s default %s not in registry", bt, c)
			}
		}
	}
}

func TestEffectiveModules(t *testing.T) {
	cafeFeatures := json.RawMessage(`{"business_type":"cafe","tables":true,"kitchen_printer":false,"kds":true,"delivery":true,"order_types":false,"waiter_app":false}`)
	shopFeatures := json.RawMessage(`{"business_type":"shop","tables":true}`)
	cases := []struct {
		name     string
		p        *BusinessModules
		features json.RawMessage
		want     string
		bt       string
	}{
		// never configured: the grocery set stays on (existing shops lose nothing, clothing modules stay off)
		{"legacy shop", nil, nil, "expiry marking nasiya pack_units price_tags reorder suppliers_debt weighed", "grocery"},
		{"legacy shop profile", nil, shopFeatures, "expiry marking nasiya pack_units price_tags reorder suppliers_debt weighed", "grocery"},
		// legacy cafe: general on + cafe aliases from cafe_features (delivery needs order_types)
		{"legacy cafe", nil, cafeFeatures, "expiry kitchen marking nasiya pack_units price_tags reorder suppliers_debt tables weighed", "cafe"},
		{"grocery defaults", &BusinessModules{BusinessType: "grocery"}, nil, "expiry marking nasiya pack_units price_tags reorder suppliers_debt weighed", "grocery"},
		{"grocery override", &BusinessModules{BusinessType: "grocery", Modules: map[string]bool{"nasiya": false, "expiry": false}}, nil,
			"marking pack_units price_tags reorder suppliers_debt weighed", "grocery"},
		// clothing: the type's defaults (variants, exchange, seasonal_discounts are built)
		{"clothing", &BusinessModules{BusinessType: "clothing"}, nil, "exchange nasiya price_tags seasonal_discounts variants", "clothing"},
		{"clothing override", &BusinessModules{BusinessType: "clothing", Modules: map[string]bool{"exchange": false}}, nil,
			"nasiya price_tags seasonal_discounts variants", "clothing"},
		// a grocery shop may switch a clothing module on explicitly
		{"grocery plus variants", &BusinessModules{BusinessType: "grocery", Modules: map[string]bool{"variants": true}}, nil,
			"expiry marking nasiya pack_units price_tags reorder suppliers_debt variants weighed", "grocery"},
		// building: wholesale soon, delivery is cafe-only today
		{"building", &BusinessModules{BusinessType: "building"}, shopFeatures, "nasiya reorder suppliers_debt weighed", "building"},
		// cafe profile: no general defaults besides overrides; cafe modules from cafe_features
		{"cafe", &BusinessModules{BusinessType: "cafe", Modules: map[string]bool{"weighed": true}}, cafeFeatures, "kitchen tables weighed", "cafe"},
		// module profile says cafe but the kassas run shop mode: grocery defaults, no cafe modules
		{"stale cafe profile", &BusinessModules{BusinessType: "cafe"}, shopFeatures, "expiry marking nasiya pack_units price_tags reorder suppliers_debt weighed", "grocery"},
		// cafe_features in cafe mode wins over a non-cafe profile type
		{"cafe wins", &BusinessModules{BusinessType: "clothing"}, cafeFeatures, "kitchen tables", "cafe"},
	}
	for _, c := range cases {
		got := strings.Join(EffectiveModules(c.p, c.features), " ")
		if got != c.want {
			t.Errorf("%s: effective = %q, want %q", c.name, got, c.want)
		}
		if bt := ResolveBusinessType(c.p, c.features); bt != c.bt {
			t.Errorf("%s: type = %q, want %q", c.name, bt, c.bt)
		}
	}
}

func TestParseBusinessModules(t *testing.T) {
	p, err := ParseBusinessModules([]byte(`{"business_type":"shop","modules":{"nasiya":false},"updated_at":" 2026-12-28T10:00:00Z "}`), true)
	if err != nil || p.BusinessType != "grocery" || p.Modules["nasiya"] || p.UpdatedAt != "2026-12-28T10:00:00Z" {
		t.Fatalf("shop -> grocery: %+v %v", p, err)
	}
	for _, bad := range []string{`[]`, `null`, `{"business_type":"bar"}`, `{"business_type":"grocery","modules":{"nasiya":"yes"}}`,
		`{"business_type":"grocery","modules":{"":true}}`} {
		if _, err := ParseBusinessModules([]byte(bad), false); err == nil {
			t.Errorf("accepted %s", bad)
		}
	}
	if _, err := ParseBusinessModules([]byte(`{"business_type":"grocery","modules":{"teleport":true}}`), true); err == nil {
		t.Error("strict parse accepted an unknown module")
	}
	if p, err := ParseBusinessModules([]byte(`{"business_type":"grocery","modules":{"teleport":true}}`), false); err != nil || !p.Modules["teleport"] {
		t.Errorf("sync parse must keep a newer kassa's module: %+v %v", p, err)
	}
	if _, err := ParseBusinessModules([]byte(`{"business_type":"grocery","pad":"`+strings.Repeat("x", MaxBusinessModulesBytes)+`"}`), false); err == nil {
		t.Error("oversized profile accepted")
	}
	v := BuildShopModulesView(nil, nil)
	if v.Configured || v.BusinessType != "grocery" || len(v.Effective) != 8 || len(v.Registry) != len(Modules) {
		t.Errorf("view of a never configured shop: %+v", v)
	}
}
