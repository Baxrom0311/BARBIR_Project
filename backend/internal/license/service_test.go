package license

import (
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"path/filepath"
	"testing"
	"time"
)

func h(s string) string { x := sha256.Sum256([]byte(s)); return hex.EncodeToString(x[:]) }

func fp(guid, bios, disk string) Fingerprint {
	return Fingerprint{"machine_guid": h(guid), "bios": h(bios), "disk": h(disk)}
}

func newSvc(t *testing.T, path string) (*Service, *time.Time, *[]string) {
	t.Helper()
	seed := make([]byte, 32)
	seed[0] = 7
	signer, err := NewSigner(base64.StdEncoding.EncodeToString(seed))
	if err != nil {
		t.Fatal(err)
	}
	var alerts []string
	svc, err := NewService(path, signer, func(m string) { alerts = append(alerts, m) })
	if err != nil {
		t.Fatal(err)
	}
	clock := time.Date(2026, 1, 1, 10, 0, 0, 0, time.UTC)
	svc.SetClock(func() time.Time { return clock })
	return svc, &clock, &alerts
}

func TestTrialSurvivesReinstallAndDoesNotRestart(t *testing.T) {
	svc, clock, _ := newSvc(t, "")
	r1, err := svc.StartTrial("1.1.1.1", "dev-a", fp("g", "b", "d"))
	if err != nil || r1.Status != "trial" || r1.DaysLeft != 15 {
		t.Fatalf("first trial: %+v %v", r1, err)
	}
	*clock = clock.Add(14 * 24 * time.Hour)
	// reinstall: new device id, same hardware
	r2, err := svc.StartTrial("1.1.1.1", "dev-NEW", fp("g", "b", "d"))
	if err != nil || r2.Status != "trial" || r2.DaysLeft != 1 {
		t.Fatalf("reinstall must keep the original clock, got %+v %v", r2, err)
	}
	*clock = clock.Add(2 * 24 * time.Hour)
	r3, _ := svc.StartTrial("1.1.1.1", "dev-NEW2", fp("g", "b", "d"))
	if r3.Status != "trial_expired" || r3.Token != "" {
		t.Fatalf("expired trial must not get a token: %+v", r3)
	}
}

func TestTrialSurvivesPartialHardwareChange(t *testing.T) {
	svc, clock, _ := newSvc(t, "")
	svc.StartTrial("1.1.1.1", "a", fp("g", "b", "d"))
	*clock = clock.Add(20 * 24 * time.Hour)
	// disk replaced, guid+bios same => still the same machine
	r, _ := svc.StartTrial("1.1.1.1", "b", fp("g", "b", "NEW-DISK"))
	if r.Status != "trial_expired" {
		t.Fatalf("2-of-3 match must be recognised, got %+v", r)
	}
}

func TestFingerprintValidation(t *testing.T) {
	svc, _, _ := newSvc(t, "")
	if _, err := svc.StartTrial("1.1.1.1", "a", Fingerprint{"machine_guid": h("x")}); !errors.Is(err, ErrInvalidFingerprint) {
		t.Fatalf("one component must be rejected, got %v", err)
	}
	if _, err := svc.StartTrial("1.1.1.1", "a", Fingerprint{"machine_guid": "plain", "bios": h("y")}); !errors.Is(err, ErrInvalidFingerprint) {
		t.Fatalf("non-hash must be rejected, got %v", err)
	}
}

func TestTrialFarmingPerIPLimited(t *testing.T) {
	svc, _, alerts := newSvc(t, "")
	for i := 0; i < MaxTrialsPerIP; i++ {
		if _, err := svc.StartTrial("9.9.9.9", "d", fp(string(rune('a'+i)), string(rune('p'+i)), "x"+string(rune('a'+i)))); err != nil {
			t.Fatalf("trial %d: %v", i, err)
		}
	}
	_, err := svc.StartTrial("9.9.9.9", "d", fp("z", "y", "w"))
	if !errors.Is(err, ErrTrialLimit) {
		t.Fatalf("expected ErrTrialLimit, got %v", err)
	}
	svc.wait()
	if len(*alerts) == 0 {
		t.Fatal("owner alert expected")
	}
}

func TestPersistenceKeepsTrialAcrossServerRestart(t *testing.T) {
	path := filepath.Join(t.TempDir(), "lic.json")
	svc, clock, _ := newSvc(t, path)
	svc.StartTrial("1.1.1.1", "a", fp("g", "b", "d"))
	*clock = clock.Add(5 * 24 * time.Hour)
	svc2, _, _ := newSvc(t, path)
	svc2.SetClock(func() time.Time { return *clock })
	r, _ := svc2.StartTrial("1.1.1.1", "a", fp("g", "b", "d"))
	if r.DaysLeft != 10 {
		t.Fatalf("restart lost trial clock: %+v", r)
	}
}

func TestLicenseLifecycle(t *testing.T) {
	svc, clock, alerts := newSvc(t, "")
	lic, err := svc.CreateLicense("Test do'kon", 30, 1)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := svc.Activate("BARI-AAAA-BBBB-CCCC-DDDD", "1.1.1.1", "d1", fp("g", "b", "d"), true); !errors.Is(err, ErrInvalidKey) {
		t.Fatalf("unknown key: %v", err)
	}
	res, err := svc.Activate(lic.Key, "1.1.1.1", "d1", fp("g", "b", "d"), true)
	if err != nil || res.Status != "licensed" || res.DaysLeft != 30 {
		t.Fatalf("activate: %+v %v", res, err)
	}
	// token verifies with the public key and is bound to the fingerprint
	pub := svc.signer.PublicKey()
	claims, err := Verify(pub, res.Token)
	if err != nil || claims.Kind != "license" || claims.Fingerprint["machine_guid"] != h("g") {
		t.Fatalf("claims: %+v %v", claims, err)
	}
	// tampered token fails
	// Flip one character in the middle of the signature (its last 2 chars may only carry padding bits, so
	// replacing the tail with a fixed string could leave the decoded signature unchanged and the test flaky).
	tampered := []byte(res.Token)
	mid := len(tampered) - 20
	if tampered[mid] == 'A' {
		tampered[mid] = 'B'
	} else {
		tampered[mid] = 'A'
	}
	if _, err := Verify(pub, string(tampered)); err == nil {
		t.Fatal("tampered signature accepted")
	}
	otherPub, _, _ := ed25519.GenerateKey(nil)
	if _, err := Verify(otherPub, res.Token); err == nil {
		t.Fatal("foreign key accepted")
	}

	// second PC with same key => device limit
	if _, err := svc.Activate(lic.Key, "2.2.2.2", "d2", fp("g2", "b2", "d2"), true); !errors.Is(err, ErrDeviceLimit) {
		t.Fatalf("want device limit, got %v", err)
	}
	svc.wait()
	if len(*alerts) == 0 {
		t.Fatal("alerts expected")
	}
	// reinstall on the same PC reuses its slot
	if _, err := svc.Activate(lic.Key, "1.1.1.1", "d1-new", fp("g", "b", "d"), true); err != nil {
		t.Fatalf("same machine reinstall: %v", err)
	}
	// refresh never adds devices
	if _, err := svc.Activate(lic.Key, "2.2.2.2", "d2", fp("g2", "b2", "d2"), false); !errors.Is(err, ErrNotActivated) {
		t.Fatalf("refresh on unknown device: %v", err)
	}
	// key typed sloppily still works
	if _, err := svc.Activate("bari aaaa", "1.1.1.1", "d1", fp("g", "b", "d"), true); !errors.Is(err, ErrInvalidKey) {
		t.Fatalf("garbage key: %v", err)
	}
	if _, err := svc.Activate(lowerNoDash(lic.Key), "1.1.1.1", "d1", fp("g", "b", "d"), false); err != nil {
		t.Fatalf("normalised key: %v", err)
	}

	// expiry
	*clock = clock.Add(31 * 24 * time.Hour)
	if _, err := svc.Activate(lic.Key, "1.1.1.1", "d1", fp("g", "b", "d"), false); !errors.Is(err, ErrExpired) {
		t.Fatalf("want expired, got %v", err)
	}
	// extend revives it
	if err := svc.Extend(lic.Key, 10); err != nil {
		t.Fatal(err)
	}
	if _, err := svc.Activate(lic.Key, "1.1.1.1", "d1", fp("g", "b", "d"), false); err != nil {
		t.Fatalf("after extend: %v", err)
	}
	// revoke
	if err := svc.Revoke(lic.Key); err != nil {
		t.Fatal(err)
	}
	if _, err := svc.Activate(lic.Key, "1.1.1.1", "d1", fp("g", "b", "d"), false); !errors.Is(err, ErrRevoked) {
		t.Fatalf("want revoked, got %v", err)
	}
}

func TestReleaseDevicesAllowsNewPC(t *testing.T) {
	svc, _, _ := newSvc(t, "")
	lic, _ := svc.CreateLicense("x", 30, 1)
	svc.Activate(lic.Key, "i", "d1", fp("g", "b", "d"), true)
	if err := svc.ReleaseDevices(lic.Key); err != nil {
		t.Fatal(err)
	}
	if _, err := svc.Activate(lic.Key, "i", "d2", fp("g2", "b2", "d2"), true); err != nil {
		t.Fatalf("after release: %v", err)
	}
}

func TestCorruptRegistryRefusesToStart(t *testing.T) {
	path := filepath.Join(t.TempDir(), "lic.json")
	if err := writeFile(path, "{not json"); err != nil {
		t.Fatal(err)
	}
	if _, err := NewService(path, nil, nil); err == nil {
		t.Fatal("corrupt registry must not silently reset all trials")
	}
}

func TestUnconfiguredSignerFailsClosed(t *testing.T) {
	svc, _ := NewService("", nil, nil)
	if _, err := svc.StartTrial("1.1.1.1", "a", fp("g", "b", "d")); !errors.Is(err, ErrNotConfigured) {
		t.Fatalf("got %v", err)
	}
}

func lowerNoDash(k string) string {
	out := []byte{}
	for _, c := range []byte(k) {
		if c != '-' {
			if c >= 'A' && c <= 'Z' {
				c += 32
			}
			out = append(out, c)
		}
	}
	return string(out)
}

func TestProfileTravelsInsideSignedToken(t *testing.T) {
	svc, _, _ := newSvc(t, "")
	lic, _ := svc.CreateLicense("x", 30, 1)
	dev := fp("g", "b", "d")

	res, err := svc.Activate(lic.Key, "i", "d1", dev, true)
	if err != nil {
		t.Fatal(err)
	}
	c, err := Verify(svc.signer.PublicKey(), res.Token)
	if err != nil || c.Profile != nil {
		t.Fatalf("no profile expected before it is set: %v %+v", err, c.Profile)
	}

	p := Profile{EnforceMarking: false, Fiscal: FiscalProfile{Provider: "mock", TIN: "305-123"}}
	if err := svc.SetProfile(lic.Key, p); err != nil {
		t.Fatal(err)
	}
	res, err = svc.Activate(lic.Key, "i", "d1", dev, false) // refresh
	if err != nil {
		t.Fatal(err)
	}
	c, err = Verify(svc.signer.PublicKey(), res.Token)
	if err != nil || c.Profile == nil || c.Profile.Fiscal.Provider != "mock" || c.Profile.EnforceMarking {
		t.Fatalf("profile missing from token: %v %+v", err, c.Profile)
	}

	for _, bad := range []Profile{
		{Fiscal: FiscalProfile{Provider: "evil"}},
		{Fiscal: FiscalProfile{Provider: "off", TIN: "a b;c"}},
	} {
		if svc.SetProfile(lic.Key, bad) == nil {
			t.Fatalf("invalid profile accepted: %+v", bad)
		}
	}
	if err := svc.SetProfile("BARI-NOPE-NOPE-NOPE-NOPE", p); !errors.Is(err, ErrInvalidKey) {
		t.Fatalf("unknown key: %v", err)
	}
}

func TestSlowAlertNeverBlocksLicensing(t *testing.T) {
	seed := make([]byte, 32)
	seed[0] = 3
	signer, _ := NewSigner(base64.StdEncoding.EncodeToString(seed))
	release := make(chan struct{})
	svc, err := NewService("", signer, func(string) { <-release })
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan struct{})
	go func() {
		defer close(done)
		if _, err := svc.StartTrial("1.1.1.1", "a", fp("g", "b", "d")); err != nil {
			t.Error(err)
		}
		// a second call needs the locks again: must not deadlock behind the blocked alert
		if _, err := svc.StartTrial("1.1.1.1", "a", fp("g", "b", "d")); err != nil {
			t.Error(err)
		}
	}()
	select {
	case <-done:
	case <-time.After(3 * time.Second):
		t.Fatal("licensing blocked on a slow alert sink")
	}
	close(release)
	svc.wait()
}

func TestExtendDoesNotUnrevoke(t *testing.T) {
	svc, _, _ := newSvc(t, "")
	lic, _ := svc.CreateLicense("x", 30, 1)
	if err := svc.Revoke(lic.Key); err != nil {
		t.Fatal(err)
	}
	if err := svc.Extend(lic.Key, 10); !errors.Is(err, ErrRevoked) {
		t.Fatalf("extend of revoked license must fail with ErrRevoked, got %v", err)
	}
	if _, err := svc.Activate(lic.Key, "1.1.1.1", "d", fp("g", "b", "d"), true); !errors.Is(err, ErrRevoked) {
		t.Fatalf("license must stay revoked, got %v", err)
	}
}

func TestListLicensesIsDeepCopy(t *testing.T) {
	svc, _, _ := newSvc(t, "")
	lic, _ := svc.CreateLicense("x", 30, 1)
	if _, err := svc.Activate(lic.Key, "1.1.1.1", "d", fp("g", "b", "d"), true); err != nil {
		t.Fatal(err)
	}
	list := svc.ListLicenses()
	list[0].Activations[0].Fingerprint["machine_guid"] = "tampered"
	if got := svc.ListLicenses()[0].Activations[0].Fingerprint["machine_guid"]; got != h("g") {
		t.Fatalf("ListLicenses leaked internal map, got %q", got)
	}
}

func TestVerifyTokenBindingAndBlockedTrial(t *testing.T) {
	svc, _, _ := newSvc(t, "")
	res, err := svc.StartTrial("1.1.1.1", "pos-1", fp("g", "b", "d"))
	if err != nil {
		t.Fatal(err)
	}
	if err := svc.VerifyClientToken(res.Token, "pos-1", fp("g", "b", "d")); err != nil {
		t.Fatalf("valid: %v", err)
	}
	if err := svc.VerifyClientToken(res.Token, "", fp("g", "b", "d")); !errors.Is(err, ErrNotActivated) {
		t.Fatalf("empty device id must not skip binding, got %v", err)
	}
	if err := svc.VerifyClientToken(res.Token, "pos-1", fp("g2", "b2", "d2")); !errors.Is(err, ErrNotActivated) {
		t.Fatalf("another computer must be refused, got %v", err)
	}
	if err := svc.VerifyClientToken(res.Token, "pos-1", nil); !errors.Is(err, ErrNotActivated) {
		t.Fatalf("missing fingerprint must be refused, got %v", err)
	}
	if err := svc.VerifyShopToken(res.Token); err != nil {
		t.Fatalf("shop token: %v", err)
	}
	svc.fs.mu.Lock()
	svc.fs.st.Trials[0].Blocked = true
	svc.fs.mu.Unlock()
	if err := svc.VerifyClientToken(res.Token, "pos-1", fp("g", "b", "d")); !errors.Is(err, ErrBlocked) {
		t.Fatalf("blocked trial must be refused, got %v", err)
	}
	if err := svc.VerifyShopToken(res.Token); !errors.Is(err, ErrBlocked) {
		t.Fatalf("blocked trial must be refused for phones too, got %v", err)
	}
}

// A block / revocation outranks expiry, so callers that tolerate an expired token (sync keeps working for an
// unpaid shop) still refuse a blocked trial or a revoked license.
func TestVerifyTokenReportsBlockAndRevocationBeforeExpiry(t *testing.T) {
	svc, clock, _ := newSvc(t, "")
	tr, err := svc.StartTrial("1.1.1.1", "pos-1", fp("g", "b", "d"))
	if err != nil {
		t.Fatal(err)
	}
	lic, _ := svc.CreateLicense("x", 1, 1)
	act, err := svc.Activate(lic.Key, "1.1.1.1", "pos-2", fp("g2", "b2", "d2"), true)
	if err != nil {
		t.Fatal(err)
	}
	*clock = clock.Add(400 * 24 * time.Hour)
	if err := svc.VerifyClientToken(tr.Token, "pos-1", fp("g", "b", "d")); !errors.Is(err, ErrExpired) {
		t.Fatalf("expired trial: %v", err)
	}
	if err := svc.VerifyClientToken(act.Token, "pos-2", fp("g2", "b2", "d2")); !errors.Is(err, ErrExpired) {
		t.Fatalf("expired license: %v", err)
	}
	svc.fs.mu.Lock()
	svc.fs.st.Trials[0].Blocked = true
	svc.fs.mu.Unlock()
	if err := svc.VerifyClientToken(tr.Token, "pos-1", fp("g", "b", "d")); !errors.Is(err, ErrBlocked) {
		t.Fatalf("blocked + expired trial must be ErrBlocked, got %v", err)
	}
	if err := svc.Revoke(lic.Key); err != nil {
		t.Fatal(err)
	}
	if err := svc.VerifyShopToken(act.Token); !errors.Is(err, ErrRevoked) {
		t.Fatalf("revoked + expired license must be ErrRevoked, got %v", err)
	}
}
