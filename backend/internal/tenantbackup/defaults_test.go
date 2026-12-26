package tenantbackup

import (
	"encoding/json"
	"testing"
)

func TestWithImportDefaults(t *testing.T) {
	get := func(raw json.RawMessage) map[string]any {
		var m map[string]any
		if err := json.Unmarshal(raw, &m); err != nil {
			t.Fatal(err)
		}
		return m
	}
	// an old export (before migration 014): the new NOT NULL columns get their defaults
	p := get(withImportDefaults("products", json.RawMessage(`{"id":"a","is_weighed":true}`)))
	if p["unit"] != "kg" {
		t.Fatalf("weighed product: %v", p)
	}
	p = get(withImportDefaults("products", json.RawMessage(`{"id":"a","is_weighed":false}`)))
	if p["unit"] != "dona" {
		t.Fatalf("dona product: %v", p)
	}
	// a new export keeps what it has
	p = get(withImportDefaults("products", json.RawMessage(`{"id":"a","is_weighed":true,"unit":"litr"}`)))
	if p["unit"] != "litr" {
		t.Fatalf("unit overwritten: %v", p)
	}
	s := get(withImportDefaults("shifts", json.RawMessage(`{"id":"s"}`)))
	if s["cash_diff_reason"] != "" {
		t.Fatalf("shift: %v", s)
	}
	st := get(withImportDefaults("staff", json.RawMessage(`{"id":"u","phone":"+998"}`)))
	if st["phone"] != "+998" || st["max_discount_pct"] != float64(0) {
		t.Fatalf("staff: %v", st)
	}
	// other tables and garbage pass through untouched
	if got := string(withImportDefaults("sales", json.RawMessage(`{"id":"x"}`))); got != `{"id":"x"}` {
		t.Fatalf("sales changed: %s", got)
	}
	if got := string(withImportDefaults("products", json.RawMessage(`not json`))); got != `not json` {
		t.Fatalf("garbage changed: %s", got)
	}
}
