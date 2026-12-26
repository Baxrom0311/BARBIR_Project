package accounts

import "testing"

func TestNormalizePhone(t *testing.T) {
	good := map[string]string{
		"+998901234567":       "+998901234567",
		"998901234567":        "+998901234567",
		"+998 90 123-45-67":   "+998901234567",
		" (998) 90 123 45 67": "+998901234567",
	}
	for in, want := range good {
		if got, err := NormalizePhone(in); err != nil || got != want {
			t.Errorf("%q -> %q, %v", in, got, err)
		}
	}
	for _, in := range []string{"", "901234567", "+99890123456", "+9989012345678", "+997901234567", "+998abc234567", "+998+901234567", "++998901234567"} {
		if _, err := NormalizePhone(in); err == nil {
			t.Errorf("%q accepted", in)
		}
	}
}

func TestPasswordHash(t *testing.T) {
	h, err := HashPassword("correct horse")
	if err != nil {
		t.Fatal(err)
	}
	if !VerifyPassword("correct horse", h) || VerifyPassword("wrong", h) || VerifyPassword("x", "garbage") {
		t.Fatal("verify mismatch")
	}
	h2, _ := HashPassword("correct horse")
	if h == h2 {
		t.Fatal("salt not random")
	}
}
