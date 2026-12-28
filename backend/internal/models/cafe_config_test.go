package models

import (
	"strings"
	"testing"
)

func TestParseCafeConfig(t *testing.T) {
	c, err := ParseCafeConfig([]byte(`{"kind":"menu_item","key":" p1 ","updated_at":"2026-12-26T15:00:00.123456789+05:00",
		"data":{"product_id":"p1","tile_color":"#FF0000","sort_order":10}}`))
	if err != nil {
		t.Fatal(err)
	}
	if c.Kind != CafeConfigMenuItem || c.Key != "p1" || c.UpdatedAt.Format("2006-01-02T15:04:05.000Z07:00") != "2026-12-26T10:00:00.123Z" {
		t.Fatalf("parsed = %+v", c)
	}
	if !strings.Contains(string(c.Data), `"tile_color":"#FF0000"`) {
		t.Fatalf("data = %s", c.Data)
	}
	del, err := ParseCafeConfig([]byte(`{"kind":"table","key":"t1","updated_at":"2026-12-26T10:00:00Z","data":null}`))
	if err != nil || del.Data != nil || !del.Deleted() || c.Deleted() {
		t.Fatalf("delete = %+v %v", del, err)
	}
	for _, kind := range []string{"menu_item", "modifier_group", "dish_modifiers", "recipe", "table", "stop", "combo"} {
		if _, err := ParseCafeConfig([]byte(`{"kind":"` + kind + `","key":"k","updated_at":"2026-12-26T10:00:00Z","data":{}}`)); err != nil {
			t.Errorf("%s: %v", kind, err)
		}
	}
	bad := []string{
		``, `null`, `[]`, `"x"`,
		`{"kind":"wifi","key":"k","updated_at":"2026-12-26T10:00:00Z","data":null}`,
		`{"kind":"table","key":"","updated_at":"2026-12-26T10:00:00Z","data":null}`,
		`{"kind":"table","key":"   ","updated_at":"2026-12-26T10:00:00Z","data":null}`,
		`{"kind":"table","key":"` + strings.Repeat("k", MaxCafeConfigKeyChars+1) + `","updated_at":"2026-12-26T10:00:00Z","data":null}`,
		`{"kind":"table","key":"k","updated_at":"kecha","data":null}`,
		`{"kind":"table","key":"k","data":null}`,
		`{"kind":"table","key":"k","updated_at":"2026-12-26T10:00:00Z"}`,
		`{"kind":"table","key":"k","updated_at":"2026-12-26T10:00:00Z","data":[1]}`,
		`{"kind":"table","key":"k","updated_at":"2026-12-26T10:00:00Z","data":"x"}`,
		`{"kind":"table","key":"k","updated_at":"2026-12-26T10:00:00Z","data":{"label":"` + strings.Repeat("x", MaxCafeConfigDataBytes) + `"}}`,
	}
	for _, raw := range bad {
		if _, err := ParseCafeConfig([]byte(raw)); err == nil {
			t.Errorf("%.80q accepted", raw)
		}
	}
	// a key of exactly 100 multi-byte characters is fine
	if _, err := ParseCafeConfig([]byte(`{"kind":"table","key":"` + strings.Repeat("ö", MaxCafeConfigKeyChars) + `","updated_at":"2026-12-26T10:00:00Z","data":null}`)); err != nil {
		t.Fatal(err)
	}
}

func TestParseCafeConfigCourier(t *testing.T) {
	c, err := ParseCafeConfig([]byte(`{"kind":"courier","key":"ali","updated_at":"2026-12-28T10:00:00Z","data":{"name":"Ali","sort_order":0}}`))
	if err != nil || c.Kind != CafeConfigCourier || c.Key != "ali" {
		t.Fatalf("courier = %+v %v", c, err)
	}
	if del, err := ParseCafeConfig([]byte(`{"kind":"courier","key":"ali","updated_at":"2026-12-28T10:00:00Z","data":null}`)); err != nil || !del.Deleted() {
		t.Fatalf("removed courier = %+v %v", del, err)
	}
	for _, raw := range []string{
		`{"kind":"courier","key":"ali","updated_at":"2026-12-28T10:00:00Z","data":{}}`,
		`{"kind":"courier","key":"ali","updated_at":"2026-12-28T10:00:00Z","data":{"name":"   "}}`,
		`{"kind":"courier","key":"ali","updated_at":"2026-12-28T10:00:00Z","data":{"name":7}}`,
	} {
		if _, err := ParseCafeConfig([]byte(raw)); err == nil {
			t.Errorf("%s accepted", raw)
		}
	}
}
