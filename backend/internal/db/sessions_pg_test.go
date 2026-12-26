package db

import (
	"context"
	"crypto/sha256"
	"errors"
	"fmt"
	"os"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresSessions(t *testing.T) {
	url := os.Getenv("BARIBR_TEST_DATABASE_URL")
	if url == "" {
		t.Skip("BARIBR_TEST_DATABASE_URL not set")
	}
	ctx := context.Background()
	st, err := Connect(ctx, url)
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	if _, err := reset(ctx, st); err != nil {
		t.Fatal(err)
	}
	a, b := WithShop(ctx, "shop-a"), WithShop(ctx, "shop-b")
	mk := func(c context.Context, shop, dev, name string) Session {
		h := sha256.Sum256([]byte(shop + dev + name + time.Now().String()))
		s, err := st.CreateSession(c, Session{ShopID: shop, DeviceID: dev, DeviceName: name, Kind: "pos", CreatedVia: "login", LastIP: "1.2.x.x"}, h[:])
		if err != nil {
			t.Fatalf("create %s/%s: %v", shop, dev, err)
		}
		return s
	}
	s1 := mk(a, "shop-a", "dev-1", "One")
	sb := mk(b, "shop-b", "dev-1", "Other shop, same device id")

	got, hash, err := st.LookupSession(ctx, s1.ID)
	if err != nil || got.ShopID != "shop-a" || got.DeviceName != "One" || got.Revoked || len(hash) != 32 {
		t.Fatalf("lookup: %v %+v", err, got)
	}
	for _, bad := range []string{"", "nope", "00000000-0000-0000-0000-000000000000", "zzzzzzzz-zzzz-zzzz-zzzz-zzzzzzzzzzzz"} {
		if _, _, err := st.LookupSession(ctx, bad); !errors.Is(err, ErrSessionNotFound) {
			t.Fatalf("lookup %q: %v", bad, err)
		}
	}
	// same (shop, device) again replaces the earlier session
	s1b := mk(a, "shop-a", "dev-1", "One again")
	if old, _, _ := st.LookupSession(ctx, s1.ID); !old.Revoked {
		t.Fatal("older session of the same device must be revoked")
	}
	if l, _ := st.ListSessions(a); len(l) != 1 || l[0].ID != s1b.ID {
		t.Fatalf("list: %+v", l)
	}
	// isolation
	if ok, _ := st.RevokeSession(a, sb.ID); ok {
		t.Fatal("shop A revoked a shop B session")
	}
	if ok, _ := st.RevokeSession(b, "not-a-uuid"); ok {
		t.Fatal("garbage id")
	}
	if n, _ := st.RevokeOtherSessions(a, s1b.ID); n != 0 {
		t.Fatalf("revoke-others touched %d", n)
	}
	if l, _ := st.ListSessions(b); len(l) != 1 {
		t.Fatalf("shop B list: %+v", l)
	}
	// touch is throttled to once per interval
	if _, err := st.pool.Exec(ctx, `UPDATE device_sessions SET last_seen = NOW() - interval '5 minutes' WHERE id = $1::uuid`, s1b.ID); err != nil {
		t.Fatal(err)
	}
	if err := st.TouchSession(ctx, s1b.ID, "9.9.x.x"); err != nil {
		t.Fatal(err)
	}
	ls, _, _ := st.LookupSession(ctx, s1b.ID)
	if ls.LastIP != "9.9.x.x" || time.Since(ls.LastSeen) > time.Minute {
		t.Fatalf("touch: %+v", ls)
	}
	_ = st.TouchSession(ctx, s1b.ID, "7.7.x.x")
	if ls, _, _ = st.LookupSession(ctx, s1b.ID); ls.LastIP != "9.9.x.x" {
		t.Fatalf("second touch within a minute must be a no-op: %+v", ls)
	}

	// cap: MaxDevicesPerShop distinct devices, then refusal; revoke frees a slot
	if _, err := reset(ctx, st); err != nil {
		t.Fatal(err)
	}
	var ids []string
	for i := 0; i < MaxDevicesPerShop; i++ {
		ids = append(ids, mk(a, "shop-a", fmt.Sprintf("dev-%02d", i), "D").ID)
	}
	h := sha256.Sum256([]byte("x"))
	if _, err := st.CreateSession(a, Session{ShopID: "shop-a", DeviceID: "dev-new", DeviceName: "N", Kind: "pos", CreatedVia: "login"}, h[:]); !errors.Is(err, ErrTooManyDevices) {
		t.Fatalf("cap: %v", err)
	}
	if ok, err := st.RevokeSession(a, ids[3]); !ok || err != nil {
		t.Fatalf("revoke: %v %v", ok, err)
	}
	mk(a, "shop-a", "dev-new", "N")
	// registry devices count against the cap, and a revoked device's registry row stops holding a slot
	if _, err := reset(ctx, st); err != nil {
		t.Fatal(err)
	}
	for i := 0; i < MaxDevicesPerShop-1; i++ {
		if err := st.TouchDevice(a, models.Device{DeviceID: fmt.Sprintf("reg-%02d", i)}); err != nil {
			t.Fatal(err)
		}
	}
	mk(a, "shop-a", "dev-s1", "S1") // 20th distinct device
	if _, err := st.CreateSession(a, Session{ShopID: "shop-a", DeviceID: "dev-s2", DeviceName: "S2", Kind: "pos", CreatedVia: "login"}, h[:]); !errors.Is(err, ErrTooManyDevices) {
		t.Fatalf("registry + sessions cap: %v", err)
	}
	s1c, _, _ := st.LookupSession(ctx, mustID(t, st, "dev-s1"))
	if _, err := st.RevokeSession(a, s1c.ID); err != nil {
		t.Fatal(err)
	}
	// TouchDevice of a new device now succeeds because the revoked device's slot is free again
	if err := st.TouchDevice(a, models.Device{DeviceID: "reg-new"}); err != nil {
		t.Fatalf("revocation must free the device slot: %v", err)
	}
	// stale slots are reclaimed
	if _, err := reset(ctx, st); err != nil {
		t.Fatal(err)
	}
	for i := 0; i < MaxDevicesPerShop; i++ {
		mk(a, "shop-a", fmt.Sprintf("old-%02d", i), "Old")
	}
	if _, err := st.pool.Exec(ctx, `UPDATE device_sessions SET last_seen = NOW() - interval '200 days' WHERE device_id = 'old-00'`); err != nil {
		t.Fatal(err)
	}
	mk(a, "shop-a", "fresh", "Fresh")
}

func mustID(t *testing.T, st *Store, device string) string {
	t.Helper()
	var id string
	if err := st.pool.QueryRow(context.Background(), `SELECT id::text FROM device_sessions WHERE device_id = $1 AND revoked_at IS NULL`, device).Scan(&id); err != nil {
		t.Fatal(err)
	}
	return id
}

// reset clears only this test's shops (other packages share the database while tests run in parallel).
func reset(ctx context.Context, st *Store) (struct{}, error) {
	if _, err := st.pool.Exec(ctx, `DELETE FROM device_sessions WHERE shop_id IN ('shop-a', 'shop-b')`); err != nil {
		return struct{}{}, err
	}
	_, err := st.pool.Exec(ctx, `DELETE FROM devices WHERE shop_id IN ('shop-a', 'shop-b')`)
	return struct{}{}, err
}
