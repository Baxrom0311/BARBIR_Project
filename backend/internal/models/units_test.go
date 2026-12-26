package models

import (
	"encoding/json"
	"strings"
	"testing"
)

func TestNormalizeUnit(t *testing.T) {
	cases := []struct {
		unit     string
		weighed  bool
		want     string
		measured bool
	}{
		{"", false, "dona", false},
		{"", true, "kg", true},
		{"dona", false, "dona", false},
		{"dona", true, "kg", true}, // is_weighed never stays dona
		{"kg", false, "kg", true},
		{"litr", true, "litr", true},
		{" Metr ", false, "metr", true},
		{"xyz", false, "dona", false},
		{"xyz", true, "kg", true},
	}
	for _, c := range cases {
		got := NormalizeUnit(c.unit, c.weighed)
		if got != c.want || IsMeasuredUnit(got) != c.measured {
			t.Errorf("NormalizeUnit(%q,%v)=%q want %q", c.unit, c.weighed, got, c.want)
		}
	}
}

func TestOptionalFieldsDecodeAndStayOptional(t *testing.T) {
	var in StockIntakeRecord
	if err := json.Unmarshal([]byte(`{"id":"i1","total_base_qty":1250,"expiry_date":"2027-01-25"}`), &in); err != nil {
		t.Fatal(err)
	}
	if in.ExpiryDate != "2027-01-25" || in.TotalBaseQty != 1250 {
		t.Fatalf("intake: %+v", in)
	}
	var sh Shift
	if err := json.Unmarshal([]byte(`{"id":"s1","status":"closed","cash_diff_reason":"qaytim xato"}`), &sh); err != nil {
		t.Fatal(err)
	}
	if sh.CashDiffReason != "qaytim xato" || !sh.Counted {
		t.Fatalf("shift: %+v", sh)
	}
	var st StaffRecord
	if err := json.Unmarshal([]byte(`{"id":"u1","phone":"+998901112233","max_discount_pct":15}`), &st); err != nil {
		t.Fatal(err)
	}
	if st.Phone != "+998901112233" || st.MaxDiscountPct != 15 {
		t.Fatalf("staff: %+v", st)
	}
	// old senders: the optional fields are simply empty and not emitted
	b, _ := json.Marshal(StockIntakeRecord{ID: "i2"})
	if strings.Contains(string(b), "expiry_date") {
		t.Fatalf("empty expiry_date must be omitted: %s", b)
	}
	// ShiftView always carries the reason (empty string when none)
	v, _ := json.Marshal(ShiftView{ID: "s1"})
	if !strings.Contains(string(v), `"cash_diff_reason":""`) || !strings.Contains(string(v), `"kassa_no":0`) {
		t.Fatalf("shift view: %s", v)
	}
}
