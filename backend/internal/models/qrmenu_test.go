package models

import (
	"encoding/json"
	"strings"
	"testing"
)

func TestValidQRMenuToken(t *testing.T) {
	for tok, want := range map[string]bool{
		strings.Repeat("a", 22):        true,
		strings.Repeat("Z9_-", 16):     true,
		strings.Repeat("a", 21):        false,
		strings.Repeat("a", 65):        false,
		strings.Repeat("a", 30) + ".j": false,
		strings.Repeat("a", 30) + "/":  false,
		"":                             false,
	} {
		if got := ValidQRMenuToken(tok); got != want {
			t.Errorf("%q: %v", tok, got)
		}
	}
}

func TestQRMenuEnabled(t *testing.T) {
	for raw, want := range map[string]bool{
		`{"business_type":"cafe","qr_menu":true}`:     true,
		`{"business_type":"fastfood","qr_menu":true}`: true,
		`{"business_type":"shop","qr_menu":true}`:     false,
		`{"business_type":"cafe"}`:                    false,
		`{}`:                                          false,
		``:                                            false,
		`garbage`:                                     false,
	} {
		if got := QRMenuEnabled(json.RawMessage(raw)); got != want {
			t.Errorf("%s: %v", raw, got)
		}
	}
}

func TestParseCafeConfigQRMenu(t *testing.T) {
	tok := strings.Repeat("k", 32)
	ok := `{"kind":"qr_menu","key":"menu","data":{"token":"` + tok + `","title":"Kafe"},"updated_at":"2026-12-27T08:00:00Z"}`
	c, err := ParseCafeConfig([]byte(ok))
	if err != nil || c.Kind != CafeConfigQRMenu {
		t.Fatalf("ok: %v %+v", err, c)
	}
	if _, err := ParseCafeConfig([]byte(`{"kind":"qr_menu","key":"menu","data":null,"updated_at":"2026-12-27T08:00:00Z"}`)); err != nil {
		t.Fatalf("delete: %v", err)
	}
	for _, bad := range []string{
		`{"kind":"qr_menu","key":"x","data":{"token":"` + tok + `"},"updated_at":"2026-12-27T08:00:00Z"}`,
		`{"kind":"qr_menu","key":"menu","data":{"token":"short"},"updated_at":"2026-12-27T08:00:00Z"}`,
		`{"kind":"qr_menu","key":"menu","data":{"token":5},"updated_at":"2026-12-27T08:00:00Z"}`,
		`{"kind":"qr_menu","key":"menu","data":{"token":"` + tok + `","title":"` + strings.Repeat("t", 101) + `"},"updated_at":"2026-12-27T08:00:00Z"}`,
	} {
		if _, err := ParseCafeConfig([]byte(bad)); err == nil {
			t.Errorf("accepted %s", bad)
		}
	}
}

func TestBuildQRMenu(t *testing.T) {
	const today = "2026-12-27"
	src := QRMenuSource{
		Settings:  QRMenuSettings{Token: strings.Repeat("k", 32)},
		StoreName: "Do'kon nomi",
		Features:  json.RawMessage(`{"business_type":"cafe","qr_menu":true,"stop_list":true,"combos":true}`),
		Products: []QRMenuProduct{
			{ID: "b", Name: "Burger", Category: "fast-fud", SalePrice: 30000},
			{ID: "a", Name: "Achchiq lavash", Category: "Fast-fud", SalePrice: 28000},
			{ID: "k", Name: "Kola", Category: "Ichimlik", SalePrice: 8000},
			{ID: "f", Name: "Fri", Category: "Fast-fud", SalePrice: 12000},
			{ID: "c", Name: "Kombo 1", Category: "Kombo", SalePrice: 45000},
			{ID: "s", Name: "Salat", Category: "", SalePrice: 15000},
			{ID: "g", Name: "Go'sht", Category: "Fast-fud", SalePrice: 90000, Unit: UnitKg},
			{ID: "z", Name: "Bepul sous", Category: "Fast-fud", SalePrice: 0},
			{ID: "h", Name: "Yashirin", Category: "Fast-fud", SalePrice: 1000},
			{ID: "y", Name: "Kechagi stop", Category: "Ichimlik", SalePrice: 5000},
		},
		MenuItems: map[string]json.RawMessage{
			"h": json.RawMessage(`{"is_visible":false}`),
			"b": json.RawMessage(`{"sort_order":-1,"is_visible":true}`),
		},
		Stops: map[string]json.RawMessage{
			"f": json.RawMessage(`{"product_id":"f","stop_day":"2026-12-27"}`),
			"y": json.RawMessage(`{"product_id":"y","stop_day":"2026-12-26"}`),
		},
		Combos: map[string]json.RawMessage{
			"c": json.RawMessage(`{"product_id":"c","slots":[{"name":"Asosiy","qty":2,"default_product_id":"b"},{"name":"Ichimlik","qty":1,"default_product_id":"gone"}]}`),
		},
	}
	m := BuildQRMenu(src, today)
	if m.Title != "Do'kon nomi" {
		t.Fatalf("title %q", m.Title)
	}
	var got []string
	for _, c := range m.Categories {
		var names []string
		for _, it := range c.Items {
			n := it.Name
			if !it.Available {
				n += "(off)"
			}
			if it.Unit != "" {
				n += "/" + it.Unit
			}
			names = append(names, n)
		}
		got = append(got, c.Name+": "+strings.Join(names, ", "))
	}
	want := []string{
		"Boshqa: Salat",
		"fast-fud: Burger, Achchiq lavash, Fri(off), Go'sht/kg",
		"Ichimlik: Kechagi stop, Kola",
		"Kombo: Kombo 1",
	}
	if strings.Join(got, " | ") != strings.Join(want, " | ") {
		t.Fatalf("got  %q\nwant %q", got, want)
	}
	if d := m.Categories[3].Items[0].Description; d != "2× Burger + Ichimlik" {
		t.Fatalf("combo description %q", d)
	}

	// stop_list module off: nothing is stopped; kept overnight: yesterday's stop counts.
	src.Features = json.RawMessage(`{"business_type":"cafe","qr_menu":true}`)
	if m := BuildQRMenu(src, today); !m.Categories[1].Items[2].Available || m.Categories[3].Items[0].Description != "" {
		t.Fatalf("modules off: %+v", m.Categories)
	}
	src.Features = json.RawMessage(`{"business_type":"cafe","qr_menu":true,"stop_list":true,"stop_keep_overnight":true}`)
	if m := BuildQRMenu(src, today); m.Categories[2].Items[0].Available {
		t.Fatalf("overnight stop ignored: %+v", m.Categories[2])
	}
	src.StoreName, src.Settings.Title = "", "  "
	if m := BuildQRMenu(src, today); m.Title != "Menyu" {
		t.Fatalf("fallback title %q", m.Title)
	}
}

func TestFormatUZS(t *testing.T) {
	for v, want := range map[int64]string{0: "0", 999: "999", 1000: "1 000", 1234567: "1 234 567", -5000: "-5 000"} {
		if got := FormatUZS(v); got != want {
			t.Errorf("%d: %q", v, got)
		}
	}
}
