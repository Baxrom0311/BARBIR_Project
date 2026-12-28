// Package adminauth holds the vendor admin panel's credential helpers: RFC 6238 TOTP codes (HMAC-SHA1,
// 30-second steps, 6 digits, a window of one step either way) and the at-rest encryption of TOTP secrets.
// Only the Go standard library is used.
package adminauth

import (
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha1"
	"crypto/subtle"
	"encoding/base32"
	"encoding/binary"
	"errors"
	"fmt"
	"net/url"
	"strings"
	"time"
)

const (
	// Period is the TOTP time step (RFC 6238 default X = 30 s).
	Period = 30
	// Digits is the code length shown by authenticator apps.
	Digits = 6
	// Window is how many steps before / after the current one are accepted (clock drift).
	Window = 1
	// SecretBytes is the length of a generated secret (160 bits, the RFC 4226 recommendation for SHA-1).
	SecretBytes = 20
)

var b32 = base32.StdEncoding.WithPadding(base32.NoPadding)

// ErrBadSecret: the base32 secret cannot be decoded.
var ErrBadSecret = errors.New("adminauth: invalid totp secret")

// NewSecret returns a random secret, base32 encoded without padding (what authenticator apps expect).
func NewSecret() (string, error) {
	b := make([]byte, SecretBytes)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	return b32.EncodeToString(b), nil
}

// DecodeSecret parses a base32 secret (case, spaces and padding are tolerated).
func DecodeSecret(s string) ([]byte, error) {
	s = strings.ToUpper(strings.ReplaceAll(strings.TrimSpace(s), " ", ""))
	s = strings.TrimRight(s, "=")
	if s == "" {
		return nil, ErrBadSecret
	}
	k, err := b32.DecodeString(s)
	if err != nil || len(k) == 0 {
		return nil, ErrBadSecret
	}
	return k, nil
}

// Step is the RFC 6238 time counter T = floor(unix / Period).
func Step(t time.Time) int64 { return t.Unix() / Period }

// HOTP is RFC 4226 with HMAC-SHA1: dynamic truncation of HMAC(key, counter) to the given number of digits.
func HOTP(key []byte, counter int64, digits int) string {
	var msg [8]byte
	binary.BigEndian.PutUint64(msg[:], uint64(counter))
	m := hmac.New(sha1.New, key)
	m.Write(msg[:])
	sum := m.Sum(nil)
	off := sum[len(sum)-1] & 0x0f
	bin := (uint32(sum[off])&0x7f)<<24 | uint32(sum[off+1])<<16 | uint32(sum[off+2])<<8 | uint32(sum[off+3])
	mod := uint32(1)
	for i := 0; i < digits && i < 9; i++ {
		mod *= 10
	}
	return fmt.Sprintf("%0*d", digits, bin%mod)
}

// Code returns the TOTP code for time t (Digits digits).
func Code(key []byte, t time.Time) string { return HOTP(key, Step(t), Digits) }

// Verify checks a 6-digit code against the steps around t (±Window). It returns the matched step so the caller
// can refuse a replay (a step that is not newer than the last accepted one). Every candidate is compared in
// constant time.
func Verify(key []byte, code string, t time.Time) (step int64, ok bool) {
	code = strings.ReplaceAll(strings.TrimSpace(code), " ", "")
	if len(code) != Digits {
		return 0, false
	}
	for _, c := range code {
		if c < '0' || c > '9' {
			return 0, false
		}
	}
	now := Step(t)
	for d := int64(-Window); d <= Window; d++ {
		if subtle.ConstantTimeCompare([]byte(HOTP(key, now+d, Digits)), []byte(code)) == 1 && !ok {
			step, ok = now+d, true
		}
	}
	return step, ok
}

// OTPAuthURL is the otpauth:// URI that authenticator apps import (usually from a QR code).
func OTPAuthURL(issuer, account, secret string) string {
	label := url.PathEscape(issuer + ":" + account)
	q := url.Values{}
	q.Set("secret", secret)
	q.Set("issuer", issuer)
	q.Set("algorithm", "SHA1")
	q.Set("digits", fmt.Sprint(Digits))
	q.Set("period", fmt.Sprint(Period))
	return "otpauth://totp/" + label + "?" + q.Encode()
}
