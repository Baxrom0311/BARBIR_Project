package models

import (
	"encoding/json"
	"strings"
	"testing"
)

func TestProfileStampWins(t *testing.T) {
	cases := []struct {
		in, stored string
		want       bool
	}{
		{"2026-12-02T00:00:00Z", "2026-12-01T00:00:00Z", true},
		{"2026-12-01T00:00:00Z", "2026-12-02T00:00:00Z", false},
		{"2026-12-01T00:00:00Z", "2026-12-01T00:00:00Z", true}, // a replay of the same edit
		{"2026-12-01T05:00:00+05:00", "2026-12-01T00:00:00.5Z", false},
		{"2026-12-01T00:00:00Z", "", true},
		{"", "", false}, // an unstamped seed never wins
		{"", "2026-12-01T00:00:00Z", false},
	}
	for _, c := range cases {
		if got := ProfileStampWins(c.in, c.stored); got != c.want {
			t.Errorf("ProfileStampWins(%q, %q) = %v, want %v", c.in, c.stored, got, c.want)
		}
	}
}

func TestParsePartyUpsertKeepsAbsentFields(t *testing.T) {
	p, err := ParsePartyUpsert(json.RawMessage(`{"id":"c1","full_name":"  Ali \t Valiyev ","updated_at":"2026-12-01T00:00:00Z"}`), false)
	if err != nil || p.Name == nil || *p.Name != "Ali Valiyev" || p.Phone != nil || p.Notes != nil || p.DeadlineAt != nil || p.LearnOnly() {
		t.Fatalf("customer = %+v %v", p, err)
	}
	// an empty name means keep (never blanked); notes "" is a real clear
	p, err = ParsePartyUpsert(json.RawMessage(`{"id":"c1","name":"","notes":"","updated_at":"2026-12-01T00:00:00Z"}`), false)
	if err != nil || p.Name != nil || p.Notes == nil || *p.Notes != "" {
		t.Fatalf("blank name = %+v %v", p, err)
	}
	s, err := ParsePartyUpsert(json.RawMessage(`{"id":"s1","name":"Coca","deadline_at":"2027-01-15"}`), true)
	if err != nil || *s.Name != "Coca" || s.DeadlineAt == nil || *s.DeadlineAt != "2027-01-15" || !s.LearnOnly() {
		t.Fatalf("supplier = %+v %v", s, err)
	}
	// a customer never carries a deadline
	c, _ := ParsePartyUpsert(json.RawMessage(`{"id":"c1","deadline_at":"2027-01-15","updated_at":"2026-12-01T00:00:00Z"}`), false)
	if c.DeadlineAt != nil {
		t.Fatalf("customer deadline kept: %+v", c)
	}
	for _, bad := range []string{
		`{"name":"x"}`,
		`{"id":"a b","name":"x"}`,
		`{"id":"s1","deadline_at":"15.01.2027"}`,
		`{"id":"s1","updated_at":"yesterday"}`,
		`{"id":"s1","name":"` + strings.Repeat("x", MaxPartyName+1) + `"}`,
		`[1]`,
	} {
		if _, err := ParsePartyUpsert(json.RawMessage(bad), true); err == nil {
			t.Errorf("accepted %s", bad)
		}
	}
}

func TestParseShopSettingsAllowListOnly(t *testing.T) {
	s, err := ParseShopSettings(json.RawMessage(`{"settings":{"store_name":"Baraka","receipt_footer":"Rahmat!","printer_name":"XP","sync_token":"secret","ombor_pin":"1"},"updated_at":"2026-12-01T00:00:00Z"}`))
	if err != nil || len(s.Settings) != 2 || s.Settings["store_name"] != "Baraka" || s.Settings["receipt_footer"] != "Rahmat!" {
		t.Fatalf("settings = %+v %v", s, err)
	}
	if _, ok := s.Settings["printer_name"]; ok {
		t.Fatal("a device-local key was accepted")
	}
	// the shop never loses its name; footer may be cleared
	s, err = ParseShopSettings(json.RawMessage(`{"settings":{"store_name":"","receipt_footer":""}}`))
	if err != nil || len(s.Settings) != 1 || s.Settings["receipt_footer"] != "" {
		t.Fatalf("blank = %+v %v", s, err)
	}
	for _, bad := range []string{
		`{"settings":{"printer_name":"XP"}}`,
		`{"settings":{"receipt_tagline":"` + strings.Repeat("y", 41) + `"}}`,
		`{"settings":{"store_name":5}}`,
		`{"settings":{"store_name":"A"},"updated_at":"x"}`,
	} {
		if _, err := ParseShopSettings(json.RawMessage(bad)); err == nil {
			t.Errorf("accepted %s", bad)
		}
	}
}

func TestParseQuickProducts(t *testing.T) {
	q, has, err := ParseQuickProducts(json.RawMessage(`{"groups":[{"id":"g2","name":"Non","position":5,"items":["p1","p1","p2"]},{"id":"g1","name":"Sut","position":1,"items":[]}],"updated_at":"2026-12-01T00:00:00Z"}`))
	if err != nil || !has || len(q.Groups) != 2 || q.Groups[0].ID != "g1" || q.Groups[0].Position != 0 || q.Groups[1].Position != 1 ||
		len(q.Groups[1].Items) != 2 {
		t.Fatalf("quick = %+v %v %v", q, has, err)
	}
	// no groups key: nothing to apply (absent = keep); an empty list is a real "remove all"
	if _, has, err := ParseQuickProducts(json.RawMessage(`{"updated_at":"2026-12-01T00:00:00Z"}`)); err != nil || has {
		t.Fatalf("absent groups: %v %v", has, err)
	}
	if q, has, err := ParseQuickProducts(json.RawMessage(`{"groups":[]}`)); err != nil || !has || len(q.Groups) != 0 {
		t.Fatalf("empty groups: %+v %v %v", q, has, err)
	}
	many := `{"groups":[`
	for i := 0; i < MaxQuickGroups+1; i++ {
		if i > 0 {
			many += ","
		}
		many += `{"id":"g` + string(rune('a'+i)) + `","name":"Bolim ` + string(rune('a'+i)) + `","items":[]}`
	}
	many += `]}`
	for _, bad := range []string{
		`{"groups":[{"id":"g1","name":"Non","items":[]},{"id":"g1","name":"Sut","items":[]}]}`,
		`{"groups":[{"id":"g1","name":"Non","items":[]},{"id":"g2","name":"non","items":[]}]}`,
		`{"groups":[{"id":"g1","name":"N","items":[]}]}`,
		`{"groups":[{"id":"","name":"Non","items":[]}]}`,
		many,
	} {
		if _, _, err := ParseQuickProducts(json.RawMessage(bad)); err == nil {
			t.Errorf("accepted %s", bad)
		}
	}
}

func TestSanitizeProductTax(t *testing.T) {
	s := func(v string) *string { return &v }
	i := func(v int64) *int64 { return &v }
	out, dropped := SanitizeProductTax(ProductTax{MXIK: s(" 02202001001000000 "), PackageCode: s("12ab"), VatPercent: i(12)})
	if out.MXIK == nil || *out.MXIK != "02202001001000000" || out.PackageCode != nil || out.VatPercent == nil || *out.VatPercent != 12 ||
		len(dropped) != 1 || dropped[0] != "package_code" {
		t.Fatalf("out = %+v dropped = %v", out, dropped)
	}
	out, dropped = SanitizeProductTax(ProductTax{MXIK: s("123"), VatPercent: i(101)})
	if out.Any() || len(dropped) != 2 {
		t.Fatalf("invalid kept: %+v %v", out, dropped)
	}
	if out, _ := SanitizeProductTax(ProductTax{MXIK: s(""), PackageCode: s("")}); out.MXIK == nil || *out.MXIK != "" || out.PackageCode == nil {
		t.Fatalf("clearing a code must stay possible: %+v", out)
	}
	if (ProductTax{}).Any() {
		t.Fatal("empty tax reported as present")
	}
	var p Product
	if err := json.Unmarshal([]byte(`{"id":"p","mxik":"02202001001000000","vat_percent":0}`), &p); err != nil || p.Tax().MXIK == nil || p.Tax().VatPercent == nil || *p.VatPercent != 0 || p.PackageCode != nil {
		t.Fatalf("product tax = %+v %v", p, err)
	}
	raw, _ := json.Marshal(Product{ID: "p"})
	if strings.Contains(string(raw), "mxik") || strings.Contains(string(raw), "vat_percent") {
		t.Fatalf("unset tax fields must be omitted: %s", raw)
	}
}
