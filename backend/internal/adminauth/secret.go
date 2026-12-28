package adminauth

import (
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"strings"
)

// TOTP secrets at rest. With ADMIN_TOTP_KEY set, a secret is stored as "v1:" + base64(nonce || AES-256-GCM
// ciphertext); the key is the 32 bytes of a 64-hex-character value, otherwise SHA-256 of the given string.
// Without a key the secret is stored as "plain:<base32>" (documented in docs/ops/README.md; the server logs a
// warning). A stored "v1:" secret can never be read without the key.

const (
	prefixV1    = "v1:"
	prefixPlain = "plain:"
	secretAAD   = "baribiz-admin-totp"
)

// ErrNoKey: the stored secret is encrypted but no ADMIN_TOTP_KEY is configured.
var ErrNoKey = errors.New("adminauth: ADMIN_TOTP_KEY is required to read this totp secret")

// ErrSealed: the stored value cannot be decrypted (wrong key or damaged).
var ErrSealed = errors.New("adminauth: totp secret cannot be decrypted")

// SecretBox seals and opens TOTP secrets. A box without a key stores them in plain text.
type SecretBox struct {
	aead cipher.AEAD
}

// NewSecretBox derives the box from the ADMIN_TOTP_KEY value ("" = no encryption).
func NewSecretBox(key string) (*SecretBox, error) {
	key = strings.TrimSpace(key)
	if key == "" {
		return &SecretBox{}, nil
	}
	var k []byte
	if raw, err := hex.DecodeString(key); err == nil && len(raw) == 32 {
		k = raw
	} else {
		sum := sha256.Sum256([]byte(key))
		k = sum[:]
	}
	block, err := aes.NewCipher(k)
	if err != nil {
		return nil, err
	}
	aead, err := cipher.NewGCM(block)
	if err != nil {
		return nil, err
	}
	return &SecretBox{aead: aead}, nil
}

// Encrypted reports whether new secrets are sealed.
func (b *SecretBox) Encrypted() bool { return b != nil && b.aead != nil }

// Seal returns the stored form of a base32 secret.
func (b *SecretBox) Seal(secret string) (string, error) {
	if !b.Encrypted() {
		return prefixPlain + secret, nil
	}
	nonce := make([]byte, b.aead.NonceSize())
	if _, err := rand.Read(nonce); err != nil {
		return "", err
	}
	ct := b.aead.Seal(nil, nonce, []byte(secret), []byte(secretAAD))
	return prefixV1 + base64.StdEncoding.EncodeToString(append(nonce, ct...)), nil
}

// Open returns the base32 secret of a stored value.
func (b *SecretBox) Open(stored string) (string, error) {
	switch {
	case strings.HasPrefix(stored, prefixPlain):
		return strings.TrimPrefix(stored, prefixPlain), nil
	case strings.HasPrefix(stored, prefixV1):
		if !b.Encrypted() {
			return "", ErrNoKey
		}
		raw, err := base64.StdEncoding.DecodeString(strings.TrimPrefix(stored, prefixV1))
		ns := b.aead.NonceSize()
		if err != nil || len(raw) <= ns {
			return "", ErrSealed
		}
		pt, err := b.aead.Open(nil, raw[:ns], raw[ns:], []byte(secretAAD))
		if err != nil {
			return "", ErrSealed
		}
		return string(pt), nil
	default:
		return "", ErrSealed
	}
}
