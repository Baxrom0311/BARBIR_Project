package db

import (
	"context"
	"errors"
	"os"
	"testing"
)

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresAccounts(t *testing.T) {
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

	if _, err := st.FindAccountByPhone(ctx, "+998901234567"); !errors.Is(err, ErrAccountNotFound) {
		t.Fatalf("want not found, got %v", err)
	}
	acc, err := st.CreateAccount(ctx, "+998901234567", "hash")
	if err != nil || acc.ID == "" {
		t.Fatalf("create: %v %+v", err, acc)
	}
	if _, err := st.CreateAccount(ctx, "+998901234567", "other"); !errors.Is(err, ErrPhoneTaken) {
		t.Fatalf("dup phone: %v", err)
	}
	got, err := st.FindAccountByPhone(ctx, "+998901234567")
	if err != nil || got.ID != acc.ID || got.PasswordHash != "hash" {
		t.Fatalf("find: %v %+v", err, got)
	}
	for _, l := range [][2]string{{"shop-a", "A"}, {"shop-b", "B"}, {"shop-a", ""}, {"shop-b", "B2"}} {
		if err := st.LinkShop(ctx, acc.ID, l[0], l[1]); err != nil {
			t.Fatal(err)
		}
	}
	shops, err := st.ListAccountShops(ctx, acc.ID)
	if err != nil || len(shops) != 2 || shops[0].StoreName != "A" || shops[1].StoreName != "B2" {
		t.Fatalf("shops: %v %+v", err, shops)
	}
}
