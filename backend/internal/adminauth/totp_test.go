package adminauth

import (
	"errors"
	"strings"
	"testing"
	"time"
)

// RFC 6238 Appendix B test vectors for HMAC-SHA1 (seed "12345678901234567890", 8 digits, X = 30, T0 = 0).
var rfc6238SHA1 = []struct {
	unix int64
	code string
}{
	{59, "94287082"},
	{1111111109, "07081804"},
	{1111111111, "14050471"},
	{1234567890, "89005924"},
	{2000000000, "69279037"},
	{20000000000, "65353130"},
}

var rfcKey = []byte("12345678901234567890")

func TestHOTPMatchesRFC6238Vectors(t *testing.T) {
	for _, v := range rfc6238SHA1 {
		if got := HOTP(rfcKey, Step(time.Unix(v.unix, 0)), 8); got != v.code {
			t.Errorf("T=%d: got %s want %s", v.unix, got, v.code)
		}
		// The 6-digit code is the same truncated value modulo 10^6 (the last six digits).
		if got := Code(rfcKey, time.Unix(v.unix, 0)); got != v.code[2:] {
			t.Errorf("T=%d 6 digits: got %s want %s", v.unix, got, v.code[2:])
		}
	}
}

func TestHOTPMatchesRFC4226Vectors(t *testing.T) {
	want := []string{"755224", "287082", "359152", "969429", "338314", "254676", "287922", "162583", "399871", "520489"}
	for i, w := range want {
		if got := HOTP(rfcKey, int64(i), 6); got != w {
			t.Errorf("counter %d: got %s want %s", i, got, w)
		}
	}
}

func TestVerifyWindowAndStep(t *testing.T) {
	now := time.Unix(1111111111, 0)
	code := Code(rfcKey, now)
	if step, ok := Verify(rfcKey, code, now); !ok || step != Step(now) {
		t.Fatalf("current code: ok=%v step=%d", ok, step)
	}
	// One step of drift either way is accepted and reports the step that matched.
	prev := Code(rfcKey, now.Add(-Period*time.Second))
	if step, ok := Verify(rfcKey, prev, now); !ok || step != Step(now)-1 {
		t.Fatalf("previous step: ok=%v step=%d", ok, step)
	}
	next := Code(rfcKey, now.Add(Period*time.Second))
	if step, ok := Verify(rfcKey, next, now); !ok || step != Step(now)+1 {
		t.Fatalf("next step: ok=%v step=%d", ok, step)
	}
	// Two steps away is refused.
	if _, ok := Verify(rfcKey, Code(rfcKey, now.Add(-2*Period*time.Second)), now); ok {
		t.Fatal("two steps old accepted")
	}
	for _, bad := range []string{"", "12345", "1234567", "abcdef", "12 345", "-12345"} {
		if _, ok := Verify(rfcKey, bad, now); ok {
			t.Fatalf("malformed code %q accepted", bad)
		}
	}
	// Spaces inside a code typed as "123 456" are tolerated.
	if _, ok := Verify(rfcKey, code[:3]+" "+code[3:], now); !ok {
		t.Fatal("spaced code refused")
	}
}

func TestSecretRoundTrip(t *testing.T) {
	s, err := NewSecret()
	if err != nil {
		t.Fatal(err)
	}
	if len(s) != 32 || strings.ContainsAny(s, "=") {
		t.Fatalf("secret %q", s)
	}
	k, err := DecodeSecret(strings.ToLower(s))
	if err != nil || len(k) != SecretBytes {
		t.Fatalf("decode: %v %d", err, len(k))
	}
	if _, err := DecodeSecret("not base32 !!"); err == nil {
		t.Fatal("bad secret decoded")
	}
	u := OTPAuthURL("Bari Biz Admin", "ops@example.uz", s)
	if !strings.HasPrefix(u, "otpauth://totp/") || !strings.Contains(u, "secret="+s) || !strings.Contains(u, "period=30") {
		t.Fatalf("otpauth url %q", u)
	}
}

func TestSecretBox(t *testing.T) {
	plain, err := NewSecretBox("")
	if err != nil {
		t.Fatal(err)
	}
	st, _ := plain.Seal("ABCDEF")
	if st != "plain:ABCDEF" {
		t.Fatalf("plain stored %q", st)
	}
	if got, err := plain.Open(st); err != nil || got != "ABCDEF" {
		t.Fatalf("plain open %q %v", got, err)
	}

	box, err := NewSecretBox(strings.Repeat("ab", 32)) // 64 hex characters = raw 32-byte key
	if err != nil {
		t.Fatal(err)
	}
	sealed, err := box.Seal("JBSWY3DPEHPK3PXP")
	if err != nil || !strings.HasPrefix(sealed, "v1:") || strings.Contains(sealed, "JBSWY3DP") {
		t.Fatalf("sealed %q %v", sealed, err)
	}
	if got, err := box.Open(sealed); err != nil || got != "JBSWY3DPEHPK3PXP" {
		t.Fatalf("open %q %v", got, err)
	}
	if _, err := plain.Open(sealed); !errors.Is(err, ErrNoKey) {
		t.Fatalf("open without key: %v", err)
	}
	other, _ := NewSecretBox("another passphrase")
	if _, err := other.Open(sealed); !errors.Is(err, ErrSealed) {
		t.Fatalf("open with wrong key: %v", err)
	}
	if _, err := box.Open("garbage"); !errors.Is(err, ErrSealed) {
		t.Fatalf("garbage: %v", err)
	}
	// The box still reads secrets that were stored before a key was configured.
	if got, err := box.Open("plain:XYZ"); err != nil || got != "XYZ" {
		t.Fatalf("plain via box: %q %v", got, err)
	}
}
