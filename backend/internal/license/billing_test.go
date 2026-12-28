package license

import (
	"errors"
	"testing"
	"time"
)

func TestExtendShopUntilTrialNeverShortens(t *testing.T) {
	svc, clock, _ := newSvc(t, "")
	r, err := svc.StartTrial("1.1.1.1", "dev-a", fp("g", "b", "d"))
	if err != nil || r.ShopID == "" {
		t.Fatalf("trial: %+v %v", r, err)
	}
	until := clock.Add(60 * 24 * time.Hour)
	got, err := svc.ExtendShopUntil(r.ShopID, until)
	if err != nil || !got.Equal(until) {
		t.Fatalf("extend: %v %v", got, err)
	}
	// earlier date: no-op, keeps the later end
	got, err = svc.ExtendShopUntil(r.ShopID, clock.Add(24*time.Hour))
	if err != nil || !got.Equal(until) {
		t.Fatalf("shorten must be a no-op: %v %v", got, err)
	}
	if info := svc.ShopInfo(r.ShopID); info.State != "trial" || info.EndsAt == nil || !info.EndsAt.Equal(until) {
		t.Fatalf("shop info after extend: %+v", info)
	}
	// the trial now survives its original 15 days
	*clock = clock.Add(30 * 24 * time.Hour)
	if err := svc.CheckShop(r.ShopID); err != nil {
		t.Fatalf("extended trial must still be valid: %v", err)
	}
}

func TestExtendShopUntilLicense(t *testing.T) {
	svc, clock, _ := newSvc(t, "")
	lic, err := svc.CreateLicense("Do'kon", 30, 1)
	if err != nil {
		t.Fatal(err)
	}
	shop := LicenseShopID(svc.signer.ShopTokenKey(), lic.Key)
	// never activated: the end is set directly and the first activation keeps it
	until := clock.Add(90 * 24 * time.Hour)
	if got, err := svc.ExtendShopUntil(shop, until); err != nil || !got.Equal(until) {
		t.Fatalf("extend unactivated: %v %v", got, err)
	}
	res, err := svc.Activate(lic.Key, "1.1.1.1", "dev", fp("g", "b", "d"), true)
	if err != nil || res.ValidUntil != until.Unix() {
		t.Fatalf("activate after extend: %+v %v", res, err)
	}
	if err := svc.Revoke(lic.Key); err != nil {
		t.Fatal(err)
	}
	if _, err := svc.ExtendShopUntil(shop, until.Add(time.Hour)); !errors.Is(err, ErrRevoked) {
		t.Fatalf("revoked license must stay revoked: %v", err)
	}
	if _, err := svc.ExtendShopUntil("lic-unknown", until); !errors.Is(err, ErrInvalidKey) {
		t.Fatalf("unknown shop: %v", err)
	}
	if _, err := svc.ExtendShopUntil("default", until); !errors.Is(err, ErrInvalidKey) {
		t.Fatalf("legacy shop: %v", err)
	}
}

func TestExtendShopUntilBlockedTrial(t *testing.T) {
	svc, clock, _ := newSvc(t, "")
	r, err := svc.StartTrial("1.1.1.1", "dev-a", fp("g", "b", "d"))
	if err != nil {
		t.Fatal(err)
	}
	svc.fs.mu.Lock()
	svc.fs.st.Trials[0].Blocked = true
	svc.fs.mu.Unlock()
	if _, err := svc.ExtendShopUntil(r.ShopID, clock.Add(60*24*time.Hour)); !errors.Is(err, ErrBlocked) {
		t.Fatalf("blocked trial: %v", err)
	}
}
