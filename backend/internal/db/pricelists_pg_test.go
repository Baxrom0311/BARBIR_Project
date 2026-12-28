package db

import (
	"context"
	"path/filepath"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresPriceLists(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE price_lists, product_prices, customer_price_lists`); err != nil {
		t.Fatal(err)
	}
	v, err := st.ListPriceLists(ctx)
	if err != nil || len(v.Lists) != 0 || len(v.Customers) != 0 {
		t.Fatalf("empty = %+v %v", v, err)
	}
	push(t, st, ctx, "k1",
		ev("p1", "product_upsert", `{"id":"p-1","name":"Sement","barcode":"111","pack_qty":1,"stock_qty":0,"sale_price":60000,"is_active":true,"updated_at":"2026-12-01T00:00:00Z"}`),
		ev("l1", "price_list_upsert", `{"id":"pl-u","name":"Ulgurji","sort_order":1,"updated_at":"2026-12-28T10:00:00Z"}`),
		ev("l2", "price_list_upsert", `{"id":"pl-a","name":"Usta","sort_order":2,"updated_at":"2026-12-28T10:00:00Z"}`),
		ev("pp1", "product_price_upsert", `{"product_id":"p-1","price_list_id":"pl-u","price":55000,"tiers":[{"min_qty":50,"price":52000},{"min_qty":10,"price":54000}],"updated_at":"2026-12-28T10:00:00Z"}`),
		ev("pp2", "product_price_upsert", `{"product_id":"p-1","price_list_id":"chakana","tiers":[{"min_qty":20,"price":58000}],"updated_at":"2026-12-28T10:00:00Z"}`),
		ev("c1", "customer_price_list", `{"customer_id":"c-1","customer_name":"Usta Karim","phone":"+998 90 123 45 67","price_list_id":"pl-a","updated_at":"2026-12-28T10:00:00Z"}`),
	)
	v, err = st.ListPriceLists(ctx)
	if err != nil || len(v.Lists) != 2 || v.Lists[0].ID != "pl-u" || v.Lists[0].Products != 1 || v.Lists[1].Products != 0 {
		t.Fatalf("lists = %+v %v", v, err)
	}
	if len(v.Customers) != 1 || v.Customers[0].CustomerName != "Usta Karim" || v.Customers[0].PriceListID != "pl-a" {
		t.Fatalf("customers = %+v", v.Customers)
	}
	prices, err := st.ListProductPrices(ctx, "pl-u")
	if err != nil || len(prices) != 1 || prices[0].ProductName != "Sement" || prices[0].SalePrice != 60000 ||
		prices[0].Price == nil || *prices[0].Price != 55000 || len(prices[0].Tiers) != 2 || prices[0].Tiers[0].MinQty != 10 {
		t.Fatalf("prices = %+v %v", prices, err)
	}
	if retail, err := st.ListProductPrices(ctx, "chakana"); err != nil || len(retail) != 1 || retail[0].Price != nil {
		t.Fatalf("retail tiers = %+v %v", retail, err)
	}

	// an older version changes nothing and is not relayed; a newer one wins (rename, removal of a price)
	push(t, st, ctx, "k2",
		ev("l0", "price_list_upsert", `{"id":"pl-u","name":"Eski","updated_at":"2026-12-27T10:00:00Z"}`),
		ev("l3", "price_list_upsert", `{"id":"pl-a","deleted":true,"updated_at":"2026-12-28T11:00:00Z"}`),
		ev("pp3", "product_price_upsert", `{"product_id":"p-1","price_list_id":"chakana","price":null,"tiers":[],"updated_at":"2026-12-28T11:00:00Z"}`),
	)
	var relayed int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM sync_log WHERE shop_id = $1 AND event_id = 'l0'`, DefaultShop).Scan(&relayed); err != nil || relayed != 0 {
		t.Fatalf("stale list relayed: %d %v", relayed, err)
	}
	v, _ = st.ListPriceLists(ctx)
	if len(v.Lists) != 1 || v.Lists[0].Name != "Ulgurji" {
		t.Fatalf("after stale + delete = %+v", v.Lists)
	}
	if retail, _ := st.ListProductPrices(ctx, "chakana"); len(retail) != 0 {
		t.Fatalf("removed retail tiers still listed: %+v", retail)
	}

	// the sale keeps the list it was rung up at
	push(t, st, ctx, "k1", ev("s1", "sale", `{"id":"sale-pl","shift_id":"sh","cashier_name":"K","total_uzs":55000,"paid_uzs":55000,"payment_method":"cash","created_at":"2026-12-28T12:00:00Z","price_list_id":"pl-u","price_list_name":"Ulgurji","items":[{"id":"i-1","product_id":"p-1","barcode":"111","base_qty":1,"unit_price":55000}]}`))
	var listID, listName string
	if err := st.pool.QueryRow(ctx, `SELECT price_list_id, price_list_name FROM sales WHERE shop_id = $1 AND id = 'sale-pl'`, DefaultShop).Scan(&listID, &listName); err != nil || listID != "pl-u" || listName != "Ulgurji" {
		t.Fatalf("sale price list = %q %q %v", listID, listName, err)
	}

	// malformed payloads are rejected; other shops see nothing
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		ev("bad1", "price_list_upsert", `{"id":"chakana","name":"x"}`),
		ev("bad2", "product_price_upsert", `{"product_id":"p-1","price_list_id":"pl-u","price":-5}`),
	})
	if err != nil || len(eff.RejectedIDs) != 2 {
		t.Fatalf("bad events: %+v %v", eff, err)
	}
	other, err := st.ListPriceLists(WithShop(ctx, "shop-b"))
	if err != nil || len(other.Lists) != 0 || len(other.Customers) != 0 {
		t.Fatalf("shop-b = %+v %v", other, err)
	}
}

// The single-shop local store relays the wholesale events without projection (forward compatible).
func TestLocalStoreRelaysPriceListEvents(t *testing.T) {
	st, err := OpenLocal(filepath.Join(t.TempDir(), "s.json"))
	if err != nil {
		t.Fatal(err)
	}
	eff, err := st.ProcessSyncBatch(context.Background(), "k1", []models.OutboxEvent{
		ev("l1", "price_list_upsert", `{"id":"pl-u","name":"Ulgurji"}`),
		ev("pp1", "product_price_upsert", `{"product_id":"p-1","price_list_id":"pl-u","price":1}`),
	})
	if err != nil || len(eff.AcceptedIDs) != 2 {
		t.Fatalf("local push: %+v %v", eff, err)
	}
	var _ PriceListStore = (*Store)(nil)
	if _, ok := any(st).(PriceListStore); ok {
		t.Fatal("the local store must not claim price list reads")
	}
}
