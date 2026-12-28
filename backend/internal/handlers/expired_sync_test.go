package handlers

import (
	"net/http"
	"testing"
	"time"
)

// Billing policy (docs/legal/oferta-billing-draft.md section 4): an expired (unpaid) trial or license keeps
// syncing with LICENSE_ENFORCE_SYNC=true. Only anti-piracy (no / foreign / copied token) and an explicit
// revocation still answer 402: a kassa's sales are never refused because a subscription ran out.
func TestEnforcementLetsExpiredShopsKeepSyncing(t *testing.T) {
	f := newShopFixture(t)
	far := time.Now().Add(400 * 24 * time.Hour)
	f.a.License.SetClock(func() time.Time { return far })
	for name, c := range map[string]int{
		"expired license desktop push": f.push("dev1", f.syncTok, f.licToken, f.fpHeader),
		"expired license desktop pull": f.pull("dev1", f.syncTok, f.licToken, f.fpHeader),
		"expired license phone pull":   f.pull("mob-1", f.syncTok, f.licToken, ""),
		"expired trial desktop push":   f.push("tdev", f.trialSync, f.trialTok, f.trialFP),
		"expired trial desktop pull":   f.pull("tdev", f.trialSync, f.trialTok, f.trialFP),
	} {
		if c != http.StatusOK {
			t.Errorf("%s: got %d, want 200", name, c)
		}
	}
	// anti-piracy still applies to an expired token
	if c := f.push("dev1", f.syncTok, f.licToken, f.trialFP); c != http.StatusPaymentRequired {
		t.Errorf("expired token on another computer: %d", c)
	}
	if c := f.push("tdev", f.syncTok, f.trialTok, f.trialFP); c != http.StatusPaymentRequired {
		t.Errorf("expired token of another shop: %d", c)
	}
	if c := f.push("dev1", f.syncTok, "", f.fpHeader); c != http.StatusPaymentRequired {
		t.Errorf("no token: %d", c)
	}
	// an explicit revocation is not billing: still refused after expiry (402 here or 403 from the auth layer)
	if err := f.a.License.Revoke(f.licKey); err != nil {
		t.Fatal(err)
	}
	if c := f.push("dev1", f.syncTok, f.licToken, f.fpHeader); c != http.StatusPaymentRequired && c != http.StatusForbidden {
		t.Errorf("revoked + expired push: %d", c)
	}
}
