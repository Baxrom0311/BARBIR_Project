package models

import "testing"

func TestNormalizeUzPhone(t *testing.T) {
	for in, want := range map[string]string{
		"901234567":         "+998 90 123 45 67",
		"+998901234567":     "+998 90 123 45 67",
		"+998 90 123-45-67": "+998 90 123 45 67",
		"998 (90) 1234567":  "+998 90 123 45 67",
		" 90 123 45 67 ":    "+998 90 123 45 67",
	} {
		got, err := NormalizeUzPhone(in)
		if err != nil || got != want {
			t.Errorf("%q -> %q, %v (want %q)", in, got, err, want)
		}
	}
	for _, bad := range []string{"", "12345", "+901234567", "90123456a", "9012345678", "900000000"} {
		if got, err := NormalizeUzPhone(bad); err == nil {
			t.Errorf("%q accepted as %q", bad, got)
		}
	}
}

func TestParseLoyaltyEntry(t *testing.T) {
	e, err := ParseLoyaltyEntry([]byte(`{"id":" l1 ","phone":"901234567","delta":500,"sale_id":"s1","kind":"earn","created_at":"2026-12-26T10:00:00Z"}`))
	if err != nil || e.ID != "l1" || e.Phone != "+998 90 123 45 67" || e.Delta != 500 || e.SaleID != "s1" {
		t.Fatalf("%+v %v", e, err)
	}
	for _, bad := range []string{
		`{"id":"","phone":"901234567","delta":1,"kind":"earn"}`,
		`{"id":"x","phone":"123","delta":1,"kind":"earn"}`,
		`{"id":"x","phone":"901234567","delta":-1,"kind":"earn"}`,
		`{"id":"x","phone":"901234567","delta":1,"kind":"spend"}`,
		`{"id":"x","phone":"901234567","delta":0,"kind":"refund_reversal"}`,
		`{"id":"x","phone":"901234567","delta":1,"kind":"gift"}`,
		`[1,2]`,
	} {
		if _, err := ParseLoyaltyEntry([]byte(bad)); err == nil {
			t.Errorf("accepted %s", bad)
		}
	}
	if _, err := ParseLoyaltyEntry([]byte(`{"id":"x","phone":"901234567","delta":-3,"kind":"refund_reversal"}`)); err != nil {
		t.Errorf("a negative reversal (refunded earn) is valid: %v", err)
	}
}
