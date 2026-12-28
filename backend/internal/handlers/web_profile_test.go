package handlers

import "testing"

func TestPartyPhoneUsesTheKassaFormat(t *testing.T) {
	cases := map[string]struct {
		want string
		ok   bool
	}{
		"":                  {"", true},
		"90 123 45 67":      {"+998 90 123 45 67", true},
		"+998901234567":     {"+998 90 123 45 67", true},
		"998 (71) 200-0000": {"+998 71 200 00 00", true},
		"12345":             {"", false},
		"+7 999 123 45 67":  {"", false},
	}
	for in, c := range cases {
		got, ok := partyPhone(in)
		if ok != c.ok || (ok && got != c.want) {
			t.Errorf("partyPhone(%q) = %q %v, want %q %v", in, got, ok, c.want, c.ok)
		}
	}
	if phoneDigits("+998 90 123-45-67") != "998901234567" {
		t.Fatal("phoneDigits")
	}
}
