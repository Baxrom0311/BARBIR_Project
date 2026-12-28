package db

import (
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database (see pgTestStore).
func TestPostgresDataEpochIsStableUntilRotated(t *testing.T) {
	st, ctx := pgTestStore(t)
	first, err := st.DataEpoch(ctx)
	if err != nil || len(first) < 32 {
		t.Fatalf("seeded epoch: %q %v", first, err)
	}
	again, err := st.DataEpoch(ctx)
	if err != nil || again != first {
		t.Fatalf("epoch must be stable: %q then %q (%v)", first, again, err)
	}

	// The restore runbook statement (docs/ops/README.md).
	if _, err := st.pool.Exec(ctx, `UPDATE server_epoch SET epoch = gen_random_uuid()::text, created_at = NOW()`); err != nil {
		t.Fatal(err)
	}
	rotated, err := st.DataEpoch(ctx)
	if err != nil || rotated == first || rotated == "" {
		t.Fatalf("rotated epoch: %q (was %q) %v", rotated, first, err)
	}

	// A missing row is re-seeded instead of failing every push.
	if _, err := st.pool.Exec(ctx, `DELETE FROM server_epoch`); err != nil {
		t.Fatal(err)
	}
	reseeded, err := st.DataEpoch(ctx)
	if err != nil || reseeded == "" || reseeded == rotated {
		t.Fatalf("reseeded epoch: %q %v", reseeded, err)
	}
	var rows int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM server_epoch`).Scan(&rows); err != nil || rows != 1 {
		t.Fatalf("server_epoch rows=%d %v", rows, err)
	}
}

func TestPostgresCartRemovalIsStoredOnceAndLogged(t *testing.T) {
	st, ctx := pgTestStore(t)
	a := WithShop(ctx, "shop-cart")
	if _, err := st.pool.Exec(ctx, `DELETE FROM cart_removals WHERE shop_id = 'shop-cart'`); err != nil {
		t.Fatal(err)
	}
	payload := `{"id":"cr-1","shift_id":"s1","staff_id":"st1","cashier_name":"Dilnoza","product_id":"p1","product_name":"Cola","qty_base":2,"unit":"dona","amount":24000,"action":"remove","created_at":"2026-12-28T10:00:00Z"}`
	push(t, st, a, "k1", ev("cr-ev-1", "cart_removal", payload))
	// The same removal re-sent under a new event id (or after a server restore) adds nothing.
	push(t, st, a, "k1", ev("cr-ev-2", "cart_removal", payload))
	push(t, st, a, "k1", ev("cr-ev-1", "cart_removal", payload))

	var n int
	var qty, amount int64
	var name, device string
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*), MAX(qty_base), MAX(amount), MAX(cashier_name), MAX(device_id) FROM cart_removals WHERE shop_id = 'shop-cart'`).Scan(&n, &qty, &amount, &name, &device); err != nil {
		t.Fatal(err)
	}
	if n != 1 || qty != 2 || amount != 24000 || name != "Dilnoza" || device != "k1" {
		t.Fatalf("cart_removals: n=%d qty=%d amount=%d name=%q device=%q", n, qty, amount, name, device)
	}
	var logged int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM sync_log WHERE shop_id = 'shop-cart' AND event_type = 'cart_removal'`).Scan(&logged); err != nil || logged != 1 {
		t.Fatalf("sync_log rows=%d %v", logged, err)
	}

	eff, err := st.ProcessSyncBatch(a, "k1", []models.OutboxEvent{ev("cr-bad", "cart_removal", `{"id":"cr-2","qty_base":0}`)})
	if err != nil || len(eff.RejectedIDs) != 1 {
		t.Fatalf("zero quantity must be rejected: %+v %v", eff, err)
	}
}
