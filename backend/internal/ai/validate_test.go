package ai

import (
	"strings"
	"testing"
	"time"
)

func f(v float64) *float64 { return &v }

var testNow = time.Date(2026, 12, 19, 10, 0, 0, 0, time.UTC)

func TestNormalizeUnit(t *testing.T) {
	cases := map[string]string{
		"dona": "dona", "ШТ": "dona", "шт.": "dona", " Штука ": "dona", "kg": "kg", "кг": "kg", "Килограмм": "kg",
		"л": "litr", "Литр": "litr", "L": "litr", "блок": "blok", "Коробка": "blok", "ящик": "blok", "boshqa": "boshqa",
		"": "boshqa", "xyz": "boshqa",
	}
	for in, want := range cases {
		got, known := NormalizeUnit(in)
		if got != want {
			t.Errorf("NormalizeUnit(%q)=%q want %q", in, got, want)
		}
		if known != (want != "boshqa") {
			t.Errorf("NormalizeUnit(%q) known=%v", in, known)
		}
	}
}

func TestValidateLines(t *testing.T) {
	tests := []struct {
		name      string
		item      RawItem
		wantFlags []string
		wantTotal int64
		wantPrice int64
		wantQty   float64
	}{
		{"clean", RawItem{Name: "Cola", Qty: f(3), Unit: "dona", UnitPrice: f(5000), Total: f(15000)}, nil, 15000, 5000, 3},
		{"kg rounding within 1 som", RawItem{Name: "Olma", Qty: f(2.35), Unit: "kg", UnitPrice: f(12345), Total: f(29011)}, nil, 29011, 12345, 2.35},
		{"within 1 percent", RawItem{Name: "X", Qty: f(10), Unit: "dona", UnitPrice: f(1000), Total: f(10050)}, nil, 10050, 1000, 10},
		{"line math", RawItem{Name: "X", Qty: f(3), Unit: "dona", UnitPrice: f(5000), Total: f(16000)}, []string{FlagLineMath}, 16000, 5000, 3},
		{"qty missing derived", RawItem{Name: "X", Unit: "dona", UnitPrice: f(5000), Total: f(15000)}, []string{FlagQtyMissing}, 15000, 5000, 3},
		{"price missing derived", RawItem{Name: "X", Qty: f(3), Unit: "dona", Total: f(15000)}, []string{FlagPriceMissing}, 15000, 5000, 3},
		{"total derived", RawItem{Name: "X", Qty: f(3), Unit: "dona", UnitPrice: f(5000)}, nil, 15000, 5000, 3},
		{"both missing", RawItem{Name: "X", Unit: "dona", Total: f(15000)}, []string{FlagQtyMissing, FlagPriceMissing}, 15000, 0, 0},
		{"negative qty", RawItem{Name: "X", Qty: f(-2), Unit: "dona", UnitPrice: f(100), Total: f(200)}, []string{FlagNegative, FlagQtyMissing}, 200, 100, 2},
		{"zero qty", RawItem{Name: "X", Qty: f(0), Unit: "dona", UnitPrice: f(100), Total: f(200)}, []string{FlagQtyMissing}, 200, 100, 2},
		{"absurd qty", RawItem{Name: "X", Qty: f(1e9), Unit: "dona", UnitPrice: f(100), Total: f(200)}, []string{FlagAbsurd, FlagQtyMissing}, 200, 100, 2},
		{"absurd price", RawItem{Name: "X", Qty: f(1), Unit: "dona", UnitPrice: f(1e15), Total: f(200)}, []string{FlagAbsurd, FlagPriceMissing}, 200, 200, 1},
		{"unit unknown", RawItem{Name: "X", Qty: f(1), Unit: "?", UnitPrice: f(100), Total: f(100)}, []string{FlagUnitUnknown}, 100, 100, 1},
		{"low confidence", RawItem{Name: "X", Qty: f(1), Unit: "dona", UnitPrice: f(100), Total: f(100), UnitConfidence: f(0.2)}, []string{FlagLowConfidence}, 100, 100, 1},
		{"name trimmed", RawItem{Name: "  Cola   1.5L \n", Qty: f(1), Unit: "дона", UnitPrice: f(100), Total: f(100)}, nil, 100, 100, 1},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			r := Validate(RawReceipt{Date: "2026-12-18", Items: []RawItem{tc.item}, Total: f(float64(tc.wantTotal))}, testNow)
			if len(r.Items) != 1 {
				t.Fatalf("items=%d", len(r.Items))
			}
			it := r.Items[0]
			if len(it.Flags) != len(tc.wantFlags) {
				t.Fatalf("flags=%v want %v", it.Flags, tc.wantFlags)
			}
			for _, w := range tc.wantFlags {
				if !hasFlag(it.Flags, w) {
					t.Fatalf("flags=%v want %v", it.Flags, tc.wantFlags)
				}
			}
			if it.Total != tc.wantTotal || it.UnitPrice != tc.wantPrice || it.Qty != tc.wantQty {
				t.Errorf("got qty=%v price=%d total=%d", it.Qty, it.UnitPrice, it.Total)
			}
		})
	}
	r := Validate(RawReceipt{Items: []RawItem{{Name: "  Cola   1.5L \n", Qty: f(1), Unit: "дона"}}}, testNow)
	if r.Items[0].Name != "Cola 1.5L" || r.Items[0].Unit != "dona" {
		t.Errorf("name/unit: %+v", r.Items[0])
	}
}

func TestValidateSumAndDiscount(t *testing.T) {
	items := []RawItem{
		{Name: "A", Qty: f(2), Unit: "dona", UnitPrice: f(10000), Total: f(20000)},
		{Name: "B", Qty: f(1), Unit: "dona", UnitPrice: f(30000), Total: f(30000)},
	}
	tests := []struct {
		name     string
		discount *float64
		total    *float64
		sumOK    bool
		wantTot  int64
	}{
		{"plain", nil, f(50000), true, 50000},
		{"with discount", f(5000), f(45000), true, 45000},
		{"negative discount treated as positive", f(-5000), f(45000), true, 45000},
		{"mismatch", nil, f(60000), false, 60000},
		{"discount ignored by model", nil, f(45000), false, 45000},
		{"within 1 percent", nil, f(50300), true, 50300},
		{"total missing", nil, nil, false, 50000},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			r := Validate(RawReceipt{Date: "2026-12-18", Items: items, Discount: tc.discount, Total: tc.total}, testNow)
			if r.Checks.SumOK != tc.sumOK {
				t.Errorf("sum_ok=%v want %v warnings=%v", r.Checks.SumOK, tc.sumOK, r.Warnings)
			}
			if tc.name == "total missing" && tc.wantTot != r.Total {
				t.Errorf("total=%d", r.Total)
			}
			if tc.total != nil && r.Total != tc.wantTot {
				t.Errorf("total=%d want %d", r.Total, tc.wantTot)
			}
			if !r.Checks.LineMathOK {
				t.Error("line_math_ok should be true")
			}
			if !tc.sumOK && len(r.Warnings) == 0 {
				t.Error("expected an Uzbek warning")
			}
		})
	}
}

func TestValidateDate(t *testing.T) {
	cases := []struct {
		in     string
		want   string
		wantOK bool
	}{
		{"2026-12-18", "2026-12-18", true},
		{"18.12.2026", "2026-12-18", true},
		{"2026-12-20", "2026-12-20", true}, // within one day of slack
		{"2026-12-25", "2026-12-25", false},
		{"2024-01-01", "2024-01-01", false},
		{"2025-01-02", "2025-01-02", true},
		{"", "", false},
		{"garbage", "", false},
	}
	for _, c := range cases {
		r := Validate(RawReceipt{Date: c.in}, testNow)
		if r.Date != c.want || r.Checks.DateOK != c.wantOK {
			t.Errorf("%q: date=%q ok=%v", c.in, r.Date, r.Checks.DateOK)
		}
	}
}

func TestValidateMisc(t *testing.T) {
	r := Validate(RawReceipt{DocType: "Накладная", Currency: "USD", Confidence: f(0.2), Unclear: []string{"a"}}, testNow)
	if r.DocType != "nakladnoy" || r.Currency != "USD" || len(r.Items) != 0 {
		t.Errorf("%+v", r)
	}
	joined := strings.Join(r.Warnings, "|")
	for _, want := range []string{"Valyuta", "tovar qatori", "sifati past", "o'qilmadi"} {
		if !strings.Contains(joined, want) {
			t.Errorf("missing warning %q in %v", want, r.Warnings)
		}
	}
	if Validate(RawReceipt{DocType: "чек"}, testNow).DocType != "chek" {
		t.Error("chek")
	}
	if got := Validate(RawReceipt{Items: []RawItem{{Name: strings.Repeat("я", 500)}}}, testNow).Items[0].Name; len([]rune(got)) != maxNameRunes {
		t.Errorf("name len %d", len([]rune(got)))
	}
}
