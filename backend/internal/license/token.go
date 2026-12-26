package license

import (
	"crypto/ed25519"
	"encoding/base64"
	"encoding/json"
	"errors"
	"strings"
)

var b64 = base64.RawURLEncoding

// Signer signs license tokens with an Ed25519 private key.
type Signer struct {
	priv ed25519.PrivateKey
}

// NewSigner builds a signer from a base64 (std or url) encoded 32-byte seed.
func NewSigner(seedB64 string) (*Signer, error) {
	seedB64 = strings.TrimSpace(seedB64)
	if seedB64 == "" {
		return nil, ErrNotConfigured
	}
	seed, err := decodeAnyBase64(seedB64)
	if err != nil || len(seed) != ed25519.SeedSize {
		return nil, errors.New("LICENSE_SIGNING_KEY must be a base64 32-byte Ed25519 seed (run `go run ./cmd/licensetool genkey`)")
	}
	return &Signer{priv: ed25519.NewKeyFromSeed(seed)}, nil
}

func (s *Signer) PublicKey() ed25519.PublicKey {
	return s.priv.Public().(ed25519.PublicKey)
}

func (s *Signer) Sign(c Claims) (string, error) {
	payload, err := json.Marshal(c)
	if err != nil {
		return "", err
	}
	sig := ed25519.Sign(s.priv, payload)
	return b64.EncodeToString(payload) + "." + b64.EncodeToString(sig), nil
}

// Verify checks a token signature with a public key and returns the claims.
func Verify(pub ed25519.PublicKey, token string) (Claims, error) {
	var c Claims
	p, sig, ok := strings.Cut(token, ".")
	if !ok {
		return c, errors.New("malformed token")
	}
	payload, err := b64.DecodeString(p)
	if err != nil {
		return c, errors.New("malformed token")
	}
	sigBytes, err := b64.DecodeString(sig)
	if err != nil || !ed25519.Verify(pub, payload, sigBytes) {
		return c, errors.New("bad signature")
	}
	if err := json.Unmarshal(payload, &c); err != nil {
		return c, errors.New("malformed token")
	}
	return c, nil
}

func decodeAnyBase64(s string) ([]byte, error) {
	for _, enc := range []*base64.Encoding{base64.StdEncoding, base64.RawStdEncoding, base64.URLEncoding, base64.RawURLEncoding} {
		if b, err := enc.DecodeString(s); err == nil {
			return b, nil
		}
	}
	return nil, errors.New("invalid base64")
}
