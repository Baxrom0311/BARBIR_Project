package license

import (
	"crypto/hmac"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"
	"strings"
	"unicode/utf8"
)

// Per-shop sync tokens are stateless: bz1.<base64url(shopID)>.<hex(HMAC-SHA256(secret, "baribiz-sync-v1|"+shopID))>.
// The secret is derived from the server signing seed (never the raw seed) with a fixed context string.
const (
	shopTokenPrefix  = "bz1"
	shopTokenMsgTag  = "baribiz-sync-v1|"
	shopTokenKDFInfo = "baribiz-shop-sync-token-key-v1"
	maxShopIDLen     = 200
	// LegacyShopID is the shop of the global SYNC_TOKEN; it can never be minted as a per-shop token.
	LegacyShopID = "default"
)

// ShopTokenKey mints and verifies per-shop sync tokens. A nil/empty key mints and accepts nothing.
type ShopTokenKey []byte

// NewShopTokenKey derives the HMAC secret from a signing seed (HMAC-SHA256(seed, context)).
func NewShopTokenKey(seed []byte) ShopTokenKey {
	if len(seed) == 0 {
		return nil
	}
	m := hmac.New(sha256.New, seed)
	m.Write([]byte(shopTokenKDFInfo))
	return m.Sum(nil)
}

func (k ShopTokenKey) mac(shopID string) string {
	m := hmac.New(sha256.New, k)
	m.Write([]byte(shopTokenMsgTag + shopID))
	return hex.EncodeToString(m.Sum(nil))
}

func validShopID(id string) bool {
	return id != "" && id != LegacyShopID && len(id) <= maxShopIDLen && utf8.ValidString(id)
}

// Mint returns the sync token of a shop, or "" when the key is unset or the shop id is not usable.
func (k ShopTokenKey) Mint(shopID string) string {
	if len(k) == 0 || !validShopID(shopID) {
		return ""
	}
	return shopTokenPrefix + "." + b64.EncodeToString([]byte(shopID)) + "." + k.mac(shopID)
}

// Verify checks a token in constant time and returns the shop id it was minted for.
func (k ShopTokenKey) Verify(token string) (string, bool) {
	if len(k) == 0 {
		return "", false
	}
	parts := strings.Split(token, ".")
	if len(parts) != 3 || parts[0] != shopTokenPrefix {
		return "", false
	}
	raw, err := b64.DecodeString(parts[1])
	if err != nil {
		return "", false
	}
	shopID := string(raw)
	if !validShopID(shopID) {
		return "", false
	}
	if subtle.ConstantTimeCompare([]byte(parts[2]), []byte(k.mac(shopID))) != 1 {
		return "", false
	}
	return shopID, true
}

// LicenseShopID is the opaque shop id of a licensed shop: "lic-" + the first 32 hex chars of
// HMAC-SHA256(shop-token key, "shop-id|"+licenseKey). It never reveals the license key (the sync token embeds
// the shop id in the clear) and cannot be computed without the server secret. "" when the key is unset.
func LicenseShopID(k ShopTokenKey, licenseKey string) string {
	if len(k) == 0 || licenseKey == "" {
		return ""
	}
	m := hmac.New(sha256.New, k)
	m.Write([]byte("shop-id|" + licenseKey))
	return "lic-" + hex.EncodeToString(m.Sum(nil))[:32]
}

// ShopIDFor maps signed claims to the shop they belong to: the signed ShopID claim when present, otherwise
// the opaque license shop id derived from the key (old license tokens carry no ShopID) or "trial-"+trial id
// (server generated, not client controlled). It returns "" when the claims do not identify a shop (for
// example a trial token handed out on a fuzzy fingerprint match, which has no trial id).
func ShopIDFor(k ShopTokenKey, c Claims) string {
	if c.ShopID != "" {
		return c.ShopID
	}
	switch c.Kind {
	case "license":
		return LicenseShopID(k, c.Key)
	case "trial":
		if c.TrialID == "" {
			return ""
		}
		return "trial-" + c.TrialID
	}
	return ""
}

// ShopIDFor is the Service form of the package function (it supplies the server's shop-token key).
func (s *Service) ShopIDFor(c Claims) string {
	if s == nil {
		return ""
	}
	return ShopIDFor(s.signer.ShopTokenKey(), c)
}

// ShopTokenKey returns the per-shop token key derived from the signing seed (nil without a signer).
func (s *Signer) ShopTokenKey() ShopTokenKey {
	if s == nil {
		return nil
	}
	return NewShopTokenKey(s.priv.Seed())
}

// ShopTokenKey returns the per-shop token key of the service's signer (nil without one).
func (s *Service) ShopTokenKey() ShopTokenKey {
	if s == nil {
		return nil
	}
	return s.signer.ShopTokenKey()
}

// MintSyncToken returns the per-shop sync token for a shop ("" when licensing is not configured).
func (s *Service) MintSyncToken(shopID string) string {
	if s == nil {
		return ""
	}
	return s.signer.ShopTokenKey().Mint(shopID)
}

// VerifySyncToken validates a per-shop sync token. Without a signing key nothing is accepted.
func (s *Service) VerifySyncToken(token string) (string, bool) {
	if s == nil {
		return "", false
	}
	return s.signer.ShopTokenKey().Verify(token)
}

// withShop fills the shop_id / sync_token fields of a result for the given claims.
func (s *Service) withShop(res Result, c Claims, issueToken bool) Result {
	res.ShopID = ShopIDFor(s.signer.ShopTokenKey(), c)
	if issueToken {
		res.SyncToken = s.MintSyncToken(res.ShopID)
	}
	return res
}
