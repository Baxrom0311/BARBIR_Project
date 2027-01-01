package db

import (
	"context"
	"errors"
	"os"
	"testing"
)

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresSignupAtomic(t *testing.T) {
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
	_, _ = st.pool.Exec(ctx, `TRUNCATE accounts CASCADE`)

	acc, err := st.CreateAccountWithShop(ctx, "+998901112233", "hash", "trial-abc", "Magazin")
	if err != nil || acc.ID == "" {
		t.Fatalf("create: %v", err)
	}
	shops, err := st.ListAccountShops(ctx, acc.ID)
	if err != nil || len(shops) != 1 || shops[0].ShopID != "trial-abc" || shops[0].StoreName != "Magazin" {
		t.Fatalf("shops: %v %+v", err, shops)
	}
	// the shop has its control-plane row from the same transaction (migration 042)
	var tStatus, tName, tOwner string
	if err := st.pool.QueryRow(ctx, `SELECT status, name, COALESCE(owner_account_id::text, '') FROM tenants WHERE id = 'trial-abc'`).
		Scan(&tStatus, &tName, &tOwner); err != nil || tStatus != "trial" || tName != "Magazin" || tOwner != acc.ID {
		t.Fatalf("tenant row: %v %q %q %q", err, tStatus, tName, tOwner)
	}
	// linking an existing shop creates its row too, and never overwrites a status billing already set
	if _, err := st.pool.Exec(ctx, `INSERT INTO tenants (id, status) VALUES ('trial-paid', 'active') ON CONFLICT (id) DO UPDATE SET status = 'active', name = '', owner_account_id = NULL`); err != nil {
		t.Fatal(err)
	}
	if err := st.LinkShop(ctx, acc.ID, "trial-paid", "Ikkinchi"); err != nil {
		t.Fatalf("link: %v", err)
	}
	if err := st.pool.QueryRow(ctx, `SELECT status, name, COALESCE(owner_account_id::text, '') FROM tenants WHERE id = 'trial-paid'`).
		Scan(&tStatus, &tName, &tOwner); err != nil || tStatus != "active" || tName != "Ikkinchi" || tOwner != acc.ID {
		t.Fatalf("linked tenant row: %v %q %q %q", err, tStatus, tName, tOwner)
	}
	if n, err := st.ShopStoreName(ctx, "trial-abc"); err != nil || n != "Magazin" {
		t.Fatalf("store name: %q %v", n, err)
	}
	if n, err := st.ShopStoreName(ctx, "trial-none"); err != nil || n != "" {
		t.Fatalf("unknown shop: %q %v", n, err)
	}
	// duplicate phone: ErrPhoneTaken and NOTHING written (no second link)
	if _, err := st.CreateAccountWithShop(ctx, "+998901112233", "h2", "trial-def", "X"); !errors.Is(err, ErrPhoneTaken) {
		t.Fatalf("dup phone: %v", err)
	}
	var n int
	_ = st.pool.QueryRow(ctx, `SELECT count(*) FROM account_shops WHERE shop_id = 'trial-def'`).Scan(&n)
	if n != 0 {
		t.Fatalf("orphan link written: %d", n)
	}
	// link failure (same shop twice for a new account violates nothing, so force one with an invalid uuid path):
	// a shop id link failure must roll the account back.
	if _, err := st.pool.Exec(ctx, `ALTER TABLE account_shops ADD CONSTRAINT tmp_fail CHECK (shop_id <> 'boom')`); err != nil {
		t.Fatal(err)
	}
	defer st.pool.Exec(ctx, `ALTER TABLE account_shops DROP CONSTRAINT tmp_fail`)
	if _, err := st.CreateAccountWithShop(ctx, "+998907778899", "h3", "boom", "X"); err == nil {
		t.Fatal("expected link failure")
	}
	if _, err := st.FindAccountByPhone(ctx, "+998907778899"); !errors.Is(err, ErrAccountNotFound) {
		t.Fatalf("account not rolled back: %v", err)
	}
}
