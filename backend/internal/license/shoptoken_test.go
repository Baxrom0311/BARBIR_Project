package license

import (
	"encoding/base64"
	"errors"
	"strings"
	"testing"
	"time"
)

func keyFor(b byte) ShopTokenKey {
	seed := make([]byte, 32)
	seed[0] = b
	return NewShopTokenKey(seed)
}

func TestShopTokenRoundTrip(t *testing.T) {
	k := keyFor(1)
	tok := k.Mint("BARI-AAAA-BBBB-CCCC-DDDD")
	if !strings.HasPrefix(tok, "bz1.") || strings.Count(tok, ".") != 2 {
		t.Fatalf("format: %q", tok)
	}
	shop, ok := k.Verify(tok)
	if !ok || shop != "BARI-AAAA-BBBB-CCCC-DDDD" {
		t.Fatalf("verify: %q %v", shop, ok)
	}
	if s, ok := k.Verify(k.Mint("trial-dev-1")); !ok || s != "trial-dev-1" {
		t.Fatalf("trial shop: %q %v", s, ok)
	}
}

func TestShopTokenRejectsTamperingAndGarbage(t *testing.T) {
	k := keyFor(1)
	tok := k.Mint("shop-a")
	parts := strings.Split(tok, ".")

	tamperedShop := parts[0] + "." + base64.RawURLEncoding.EncodeToString([]byte("shop-b")) + "." + parts[2]
	flipped := parts[2][:len(parts[2])-1] + map[bool]string{true: "1", false: "0"}[parts[2][len(parts[2])-1] == '0']
	cases := map[string]string{
		"tampered shop":  tamperedShop,
		"tampered mac":   parts[0] + "." + parts[1] + "." + flipped,
		"empty":          "",
		"legacy token":   "secret-token",
		"two parts":      parts[0] + "." + parts[1],
		"four parts":     tok + ".x",
		"wrong prefix":   "bz2." + parts[1] + "." + parts[2],
		"bad base64":     parts[0] + ".!!!." + parts[2],
		"empty shop":     parts[0] + ".." + parts[2],
		"default shop":   "bz1." + base64.RawURLEncoding.EncodeToString([]byte("default")) + "." + k.mac("default"),
		"wrong secret":   keyFor(2).Mint("shop-a"),
		"empty mac":      parts[0] + "." + parts[1] + ".",
		"uppercased mac": parts[0] + "." + parts[1] + "." + strings.ToUpper(parts[2]),
	}
	for name, c := range cases {
		if shop, ok := k.Verify(c); ok {
			t.Errorf("%s accepted as shop %q", name, shop)
		}
	}
}

func TestShopTokenNoKeyAcceptsNothing(t *testing.T) {
	var none ShopTokenKey
	if none.Mint("shop-a") != "" {
		t.Fatal("nil key must not mint")
	}
	if _, ok := none.Verify(keyFor(1).Mint("shop-a")); ok {
		t.Fatal("nil key must not verify")
	}
	if NewShopTokenKey(nil) != nil {
		t.Fatal("empty seed must give no key")
	}
	var svc *Service
	if svc.MintSyncToken("x") != "" {
		t.Fatal("nil service mints nothing")
	}
	noSigner, _ := NewService("", nil, nil)
	if _, ok := noSigner.VerifySyncToken(keyFor(1).Mint("shop-a")); ok {
		t.Fatal("service without signing key must reject per-shop tokens")
	}
}

func TestShopTokenKeyIsNotRawSeed(t *testing.T) {
	seed := make([]byte, 32)
	seed[0] = 1
	k := NewShopTokenKey(seed)
	if string(k) == string(seed) {
		t.Fatal("derived key must differ from the seed")
	}
}

func TestResultCarriesShopAndSyncToken(t *testing.T) {
	svc, _, _ := newSvc(t, "")
	tr, err := svc.StartTrial("1.1.1.1", "dev-a", fp("g", "b", "d"))
	if err != nil {
		t.Fatal(err)
	}
	wantShop := "trial-" + svc.fs.st.Trials[0].ID
	if tr.ShopID != wantShop || strings.Contains(tr.ShopID, "dev-a") || tr.SyncToken == "" {
		t.Fatalf("trial result: %+v", tr)
	}
	if shop, ok := svc.VerifySyncToken(tr.SyncToken); !ok || shop != wantShop {
		t.Fatalf("trial sync token: %q %v", shop, ok)
	}

	lic, err := svc.CreateLicense("Shop", 30, 1)
	if err != nil {
		t.Fatal(err)
	}
	act, err := svc.Activate(lic.Key, "1.1.1.1", "dev-a", fp("g", "b", "d"), true)
	if err != nil {
		t.Fatal(err)
	}
	wantLic := LicenseShopID(svc.signer.ShopTokenKey(), lic.Key)
	if act.ShopID != wantLic || act.SyncToken == "" || strings.Contains(act.ShopID, lic.Key) || strings.Contains(act.SyncToken, lic.Key) {
		t.Fatalf("activate result: %+v", act)
	}
	ref, err := svc.Activate(lic.Key, "1.1.1.1", "dev-a", fp("g", "b", "d"), false)
	if err != nil || ref.ShopID != wantLic || ref.SyncToken != act.SyncToken {
		t.Fatalf("refresh must return the same shop token: %+v %v", ref, err)
	}
	if shop, ok := svc.VerifySyncToken(act.SyncToken); !ok || shop != wantLic {
		t.Fatalf("license sync token: %q %v", shop, ok)
	}
}

func TestTrialShopIDIsServerGeneratedNotDeviceID(t *testing.T) {
	svc, _, _ := newSvc(t, "")
	a, err := svc.StartTrial("1.1.1.1", "dev-a", fp("g", "b", "d"))
	if err != nil {
		t.Fatal(err)
	}
	// Same machine, different client-chosen device id: same trial, same shop.
	b, err := svc.StartTrial("1.1.1.1", "dev-evil", fp("g", "b", "d"))
	if err != nil || b.ShopID != a.ShopID {
		t.Fatalf("same machine must keep its shop: %q vs %q (%v)", b.ShopID, a.ShopID, err)
	}
	// Another machine claiming dev-a's device id lands in its OWN shop: knowing a device id reveals nothing.
	c, err := svc.StartTrial("2.2.2.2", "dev-a", fp("g2", "b2", "d2"))
	if err != nil || c.ShopID == a.ShopID || c.SyncToken == a.SyncToken {
		t.Fatalf("device id must not select the shop: %q vs %q (%v)", c.ShopID, a.ShopID, err)
	}
	if strings.Contains(a.ShopID, "dev-a") || !strings.HasPrefix(a.ShopID, "trial-") {
		t.Fatalf("shop id: %q", a.ShopID)
	}
}

func TestLicenseShopIDIsOpaqueAndStable(t *testing.T) {
	k := keyFor(1)
	id := LicenseShopID(k, "BARI-AAAA-BBBB-CCCC-DDDD")
	if !strings.HasPrefix(id, "lic-") || len(id) != 4+32 || strings.Contains(id, "AAAA") {
		t.Fatalf("shop id: %q", id)
	}
	if id != LicenseShopID(k, "BARI-AAAA-BBBB-CCCC-DDDD") {
		t.Fatal("must be deterministic")
	}
	if id == LicenseShopID(k, "BARI-AAAA-BBBB-CCCC-DDDE") || id == LicenseShopID(keyFor(2), "BARI-AAAA-BBBB-CCCC-DDDD") {
		t.Fatal("must depend on key and secret")
	}
	if LicenseShopID(nil, "x") != "" || LicenseShopID(k, "") != "" {
		t.Fatal("unusable inputs must give empty id")
	}
	// the minted sync token must not contain the license key anywhere (base64 included)
	tok := k.Mint(id)
	raw, _ := base64.RawURLEncoding.DecodeString(strings.Split(tok, ".")[1])
	if string(raw) != id {
		t.Fatalf("token carries %q", raw)
	}
}

func TestShopIDForClaims(t *testing.T) {
	k := keyFor(1)
	want := LicenseShopID(k, "BARI-AAAA-BBBB-CCCC-DDDD")
	if got := ShopIDFor(k, Claims{Kind: "license", Key: "BARI-AAAA-BBBB-CCCC-DDDD"}); got != want {
		t.Fatalf("old license token (no shop_id claim) must derive: %q", got)
	}
	if got := ShopIDFor(k, Claims{Kind: "license", Key: "x", ShopID: "lic-explicit"}); got != "lic-explicit" {
		t.Fatalf("claim wins: %q", got)
	}
	if got := ShopIDFor(k, Claims{Kind: "trial", TrialID: "abc"}); got != "trial-abc" {
		t.Fatalf("trial: %q", got)
	}
	if ShopIDFor(k, Claims{Kind: "trial"}) != "" || ShopIDFor(k, Claims{Kind: "other"}) != "" {
		t.Fatal("unidentifiable claims must give empty shop")
	}
}

func TestTrialSyncTokenOnlyOnExactFingerprint(t *testing.T) {
	svc, _, _ := newSvc(t, "")
	owner, err := svc.StartTrial("1.1.1.1", "dev-a", fp("g", "b", "d"))
	if err != nil || owner.SyncToken == "" || owner.ShopID == "" {
		t.Fatalf("owner: %+v %v", owner, err)
	}
	// Attacker knows two components and sends a different third one: same trial clock, no identity.
	evil := Fingerprint{"machine_guid": h("g"), "bios": h("b"), "disk": h("attacker-disk")}
	got, err := svc.StartTrial("6.6.6.6", "evil", evil)
	if err != nil || got.Status != "trial" || got.SyncToken != "" || got.ShopID != "" {
		t.Fatalf("fuzzy match must not receive identity: %+v %v", got, err)
	}
	if got.Token == "" {
		t.Fatal("the trial status token is still issued")
	}
	claims, err := Verify(svc.signer.PublicKey(), got.Token)
	if err != nil || claims.TrialID != "" || claims.ShopID != "" || svc.ShopIDFor(claims) != "" {
		t.Fatalf("fuzzy token must carry no shop identity: %+v %v", claims, err)
	}
	// Fuzzy requests must not rewrite the stored fingerprint, so the attacker can never graduate to an exact match.
	for i := 0; i < 3; i++ {
		_, _ = svc.StartTrial("6.6.6.6", "evil", evil)
	}
	again, _ := svc.StartTrial("6.6.6.6", "evil", evil)
	if again.SyncToken != "" || again.ShopID != "" {
		t.Fatalf("repeated fuzzy requests must stay identity-less: %+v", again)
	}
	if !fingerprintsEqual(svc.fs.st.Trials[0].Fingerprint, fp("g", "b", "d")) {
		t.Fatalf("stored fingerprint was modified: %v", svc.fs.st.Trials[0].Fingerprint)
	}
	// The real owner still gets the identity.
	back, _ := svc.StartTrial("1.1.1.1", "dev-b", fp("g", "b", "d"))
	if back.ShopID != owner.ShopID || back.SyncToken != owner.SyncToken {
		t.Fatalf("owner lost identity: %+v", back)
	}
	// a subset (same values, fewer keys) is also not exact
	subset, _ := svc.StartTrial("1.1.1.1", "dev-b", Fingerprint{"machine_guid": h("g"), "bios": h("b")})
	if subset.SyncToken != "" {
		t.Fatalf("subset fingerprint must not be exact: %+v", subset)
	}
}

func TestCheckShopReflectsRevocationExpiryAndBlock(t *testing.T) {
	svc, clock, _ := newSvc(t, "")
	lic, _ := svc.CreateLicense("Shop", 30, 1)
	act, err := svc.Activate(lic.Key, "1.1.1.1", "dev-a", fp("g", "b", "d"), true)
	if err != nil {
		t.Fatal(err)
	}
	if err := svc.CheckShop(act.ShopID); err != nil {
		t.Fatalf("active: %v", err)
	}
	if err := svc.CheckShop("lic-" + strings.Repeat("0", 32)); !errors.Is(err, ErrInvalidKey) {
		t.Fatalf("unknown: %v", err)
	}
	if err := svc.CheckShop("default"); !errors.Is(err, ErrInvalidKey) {
		t.Fatalf("default is not a licensed shop: %v", err)
	}
	if err := svc.Revoke(lic.Key); err != nil {
		t.Fatal(err)
	}
	if err := svc.CheckShop(act.ShopID); !errors.Is(err, ErrRevoked) {
		t.Fatalf("revoked: %v", err)
	}

	tr, _ := svc.StartTrial("2.2.2.2", "dev-t", fp("g2", "b2", "d2"))
	if err := svc.CheckShop(tr.ShopID); err != nil {
		t.Fatalf("trial: %v", err)
	}
	svc.fs.st.Trials[0].Blocked = true
	if err := svc.CheckShop(tr.ShopID); !errors.Is(err, ErrBlocked) {
		t.Fatalf("blocked: %v", err)
	}
	svc.fs.st.Trials[0].Blocked = false
	*clock = clock.Add(16 * 24 * time.Hour)
	if err := svc.CheckShop(tr.ShopID); !errors.Is(err, ErrExpired) {
		t.Fatalf("trial expired: %v", err)
	}
	// license expiry
	lic2, _ := svc.CreateLicense("Shop2", 1, 1)
	act2, _ := svc.Activate(lic2.Key, "1.1.1.1", "dev-a", fp("g3", "b3", "d3"), true)
	if err := svc.CheckShop(act2.ShopID); err != nil {
		t.Fatal(err)
	}
	*clock = clock.Add(48 * time.Hour)
	if err := svc.CheckShop(act2.ShopID); !errors.Is(err, ErrExpired) {
		t.Fatalf("license expired: %v", err)
	}
}
