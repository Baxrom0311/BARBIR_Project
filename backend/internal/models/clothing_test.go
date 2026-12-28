package models

import (
	"encoding/json"
	"strings"
	"testing"
)

func TestParseProductVariant(t *testing.T) {
	v, err := ParseProductVariant([]byte(`{"id":" v1 ","product_id":"p1","size":" M ","color":"Qora","sku":"","barcode":"2000000012345","sale_price":120000,"stock_qty":5,"is_active":true,"created_at":"2026-12-28T10:00:00Z","updated_at":"2026-12-28T10:00:00Z"}`))
	if err != nil {
		t.Fatal(err)
	}
	if v.ID != "v1" || v.ProductID != "p1" || v.Size != "M" || v.Color != "Qora" || v.Barcode != "2000000012345" ||
		v.SalePrice == nil || *v.SalePrice != 120000 || !v.IsActive || v.StockQty != 0 {
		t.Fatalf("parsed = %+v", v)
	}
	// null price = product price; absent is_active = true
	v, err = ParseProductVariant([]byte(`{"id":"v2","product_id":"p1","size":"L","sale_price":null}`))
	if err != nil || v.SalePrice != nil || !v.IsActive {
		t.Fatalf("defaults = %+v %v", v, err)
	}
	if v, err := ParseProductVariant([]byte(`{"id":"v3","product_id":"p1","is_active":false}`)); err != nil || v.IsActive {
		t.Fatalf("inactive = %+v %v", v, err)
	}
	for _, bad := range []string{
		`[]`, `{"product_id":"p1"}`, `{"id":"v1"}`, `{"id":" ","product_id":"p1"}`,
		`{"id":"v1","product_id":"p1","sale_price":-1}`,
		`{"id":"v1","product_id":"p1","size":"` + strings.Repeat("x", 41) + `"}`,
		`{"id":"v1","product_id":"p1","barcode":"` + strings.Repeat("1", 65) + `"}`,
		`{"id":"v1","product_id":"p1","stock_qty":1.5}`,
	} {
		if _, err := ParseProductVariant([]byte(bad)); err == nil {
			t.Errorf("accepted %s", bad)
		}
	}
}

func TestParseDiscountRule(t *testing.T) {
	r, err := ParseDiscountRule([]byte(`{"id":"r1","name":" Yozgi chegirma ","percent":20,"starts_on":"2026-06-01","ends_on":"2026-08-31","scope":"category","categories":["Ko'ylaklar"," "],"product_ids":[],"is_active":true,"created_at":"2026-05-01T00:00:00Z","updated_at":"2026-05-01T00:00:00Z"}`))
	if err != nil {
		t.Fatal(err)
	}
	if r.Name != "Yozgi chegirma" || r.Percent != 20 || r.Scope != "category" || len(r.Categories) != 1 || r.Categories[0] != "Ko'ylaklar" ||
		r.ProductIDs == nil || len(r.ProductIDs) != 0 || !r.IsActive {
		t.Fatalf("parsed = %+v", r)
	}
	// one-day rule, absent lists and is_active
	r, err = ParseDiscountRule([]byte(`{"id":"r2","name":"Bir kun","percent":90,"starts_on":"2026-06-01","ends_on":"2026-06-01","scope":"all"}`))
	if err != nil || !r.IsActive || r.Categories == nil || r.ProductIDs == nil {
		t.Fatalf("defaults = %+v %v", r, err)
	}
	if out, _ := json.Marshal(r); !strings.Contains(string(out), `"categories":[]`) {
		t.Errorf("lists must marshal as []: %s", out)
	}
	ids := make([]string, 501)
	for i := range ids {
		ids[i] = "p"
	}
	tooManyIDs, _ := json.Marshal(ids)
	cats := make([]string, 51)
	for i := range cats {
		cats[i] = "c"
	}
	tooManyCats, _ := json.Marshal(cats)
	base := `"id":"r1","name":"X","starts_on":"2026-06-01","ends_on":"2026-08-31","scope":"all"`
	for _, bad := range []string{
		`[]`,
		`{` + base + `,"percent":0}`,
		`{` + base + `,"percent":91}`,
		`{` + base + `,"percent":20.5}`,
		`{"name":"X","percent":20,"starts_on":"2026-06-01","ends_on":"2026-08-31","scope":"all"}`,
		`{"id":"r1","name":" ","percent":20,"starts_on":"2026-06-01","ends_on":"2026-08-31","scope":"all"}`,
		`{"id":"r1","name":"` + strings.Repeat("ы", 81) + `","percent":20,"starts_on":"2026-06-01","ends_on":"2026-08-31","scope":"all"}`,
		`{"id":"r1","name":"X","percent":20,"starts_on":"2026-08-31","ends_on":"2026-06-01","scope":"all"}`,
		`{"id":"r1","name":"X","percent":20,"starts_on":"01.06.2026","ends_on":"2026-08-31","scope":"all"}`,
		`{"id":"r1","name":"X","percent":20,"starts_on":"2026-06-01","ends_on":"2026-02-30","scope":"all"}`,
		`{"id":"r1","name":"X","percent":20,"starts_on":"2026-06-01","ends_on":"2026-08-31","scope":"brand"}`,
		`{` + base + `,"percent":20,"product_ids":` + string(tooManyIDs) + `}`,
		`{` + base + `,"percent":20,"categories":` + string(tooManyCats) + `}`,
	} {
		if _, err := ParseDiscountRule([]byte(bad)); err == nil {
			t.Errorf("accepted %s", bad)
		}
	}
	// 80 multi-byte characters is fine
	if _, err := ParseDiscountRule([]byte(`{"id":"r1","name":"` + strings.Repeat("ы", 80) + `","percent":20,"starts_on":"2026-06-01","ends_on":"2026-08-31","scope":"products","product_ids":["p1"]}`)); err != nil {
		t.Errorf("80 runes refused: %v", err)
	}
}

func TestSaleClothingFields(t *testing.T) {
	var s SaleRecord
	raw := `{"id":"s1","is_refund":false,"exchange_id":" x1 ","items":[{"id":"i1","product_id":"p1","base_qty":1,"variant_id":"v1","variant_label":"Ko'ylak · M · Qora","discount_uzs":24000,"discount_name":"Yozgi"},{"id":"i2","product_id":"p2","base_qty":1,"variant_id":"` + strings.Repeat("v", 101) + `","variant_label":"` + strings.Repeat("л", 250) + `"}]}`
	if err := json.Unmarshal([]byte(raw), &s); err != nil {
		t.Fatal(err)
	}
	s.NormalizeClothing()
	if s.ExchangeID != "x1" {
		t.Errorf("exchange_id = %q", s.ExchangeID)
	}
	if it := s.Items[0]; it.VariantID != "v1" || it.VariantLabel != "Ko'ylak · M · Qora" || it.DiscountUZS != 24000 || it.DiscountName != "Yozgi" {
		t.Errorf("item 0 = %+v", it)
	}
	if it := s.Items[1]; it.VariantID != "" || len([]rune(it.VariantLabel)) != 200 {
		t.Errorf("item 1 not clamped: id %q label %d runes", it.VariantID, len([]rune(it.VariantLabel)))
	}
	// an old sale without the fields keeps the old wire shape
	var old SaleRecord
	if err := json.Unmarshal([]byte(`{"id":"s2","items":[{"id":"i1","product_id":"p1","base_qty":1}]}`), &old); err != nil {
		t.Fatal(err)
	}
	old.NormalizeClothing()
	out, _ := json.Marshal(old)
	for _, k := range []string{"exchange_id", "variant_id", "variant_label", "discount_name", `"discount_uzs":0,"discount_name"`} {
		if strings.Contains(string(out), k) {
			t.Errorf("old sale gained %s: %s", k, out)
		}
	}
	var in StockIntakeRecord
	if err := json.Unmarshal([]byte(`{"id":"in1","product_id":"p1","total_base_qty":5,"variant_id":" v1 "}`), &in); err != nil {
		t.Fatal(err)
	}
	in.NormalizeVariant()
	if in.VariantID != "v1" {
		t.Errorf("intake variant = %q", in.VariantID)
	}
}
