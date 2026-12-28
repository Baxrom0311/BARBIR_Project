package license

import (
	"context"
	"errors"
	"path/filepath"
	"testing"
	"time"
)

func TestSnapshotIsDeepCopyWithShopIDs(t *testing.T) {
	svc, _, _ := newSvc(t, "")
	lic, err := svc.CreateLicense("Cola Market", 30, 2)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := svc.StartTrial("1.1.1.1", "dev-a", fp("g", "b", "d")); err != nil {
		t.Fatal(err)
	}
	snap, err := svc.Snapshot()
	if err != nil {
		t.Fatal(err)
	}
	if len(snap.Licenses) != 1 || len(snap.Trials) != 1 {
		t.Fatalf("snapshot sizes: %d licenses, %d trials", len(snap.Licenses), len(snap.Trials))
	}
	if want := LicenseShopID(svc.ShopTokenKey(), lic.Key); want == "" || snap.Licenses[0].ShopID != want {
		t.Fatalf("license shop id %q, want %q", snap.Licenses[0].ShopID, want)
	}
	tr := snap.Trials[0]
	if tr.ShopID != "trial-"+tr.Trial.ID || tr.Trial.ID == "" {
		t.Fatalf("trial shop id %q (trial %q)", tr.ShopID, tr.Trial.ID)
	}

	// the copy shares nothing with the registry
	tr.Trial.Fingerprint["bios"] = "changed"
	tr.Trial.DeviceIDs[0] = "changed"
	again, err := svc.Snapshot()
	if err != nil {
		t.Fatal(err)
	}
	if again.Trials[0].Trial.Fingerprint["bios"] == "changed" || again.Trials[0].Trial.DeviceIDs[0] == "changed" {
		t.Fatal("snapshot must be a deep copy")
	}

	noSigner, err := NewService("", nil, nil)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := noSigner.Snapshot(); !errors.Is(err, ErrNotConfigured) {
		t.Fatalf("snapshot without signer: %v", err)
	}
}

func TestMirrorReceivesSnapshotAfterEverySave(t *testing.T) {
	svc, _, _ := newSvc(t, filepath.Join(t.TempDir(), "licenses.json"))
	svc.mirrorDebounce = 10 * time.Millisecond
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()

	got := make(chan Snapshot, 16)
	svc.StartMirror(ctx, func(_ context.Context, s Snapshot) error {
		got <- s
		return nil
	})
	// a second mirror is ignored (it would be called from the same saves otherwise)
	svc.StartMirror(ctx, func(context.Context, Snapshot) error {
		panic("second mirror must never run")
	})

	lic, err := svc.CreateLicense("Cola Market", 30, 1)
	if err != nil {
		t.Fatal(err)
	}
	wait := func(cond func(Snapshot) bool) {
		t.Helper()
		deadline := time.After(5 * time.Second)
		for {
			select {
			case s := <-got:
				if cond(s) {
					return
				}
			case <-deadline:
				t.Fatal("mirror did not receive the expected snapshot")
			}
		}
	}
	wait(func(s Snapshot) bool { return len(s.Licenses) == 1 && s.Licenses[0].License.Key == lic.Key })

	if err := svc.Revoke(lic.Key); err != nil {
		t.Fatal(err)
	}
	wait(func(s Snapshot) bool { return len(s.Licenses) == 1 && s.Licenses[0].License.Status == "revoked" })
}

func TestMirrorPanicBecomesError(t *testing.T) {
	svc, _, _ := newSvc(t, "")
	err := svc.mirrorOnce(context.Background(), func(context.Context, Snapshot) error { panic("boom") })
	if err == nil {
		t.Fatal("a panicking mirror must report an error, not crash")
	}
}
