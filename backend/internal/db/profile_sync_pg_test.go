package db

import (
	"context"
	"encoding/json"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func relayedCount(t *testing.T, st *Store, ctx context.Context, eventID string) int {
	t.Helper()
	var n int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM sync_log WHERE shop_id = $1 AND event_id = $2`, ShopFrom(ctx), eventID).Scan(&n); err != nil {
		t.Fatal(err)
	}
	return n
}

func partyRow(t *testing.T, st *Store, ctx context.Context, supplier bool, id string) *WebParty {
	t.Helper()
	p, _, err := st.WebGetParty(ctx, supplier, id)
	if err != nil {
		t.Fatalf("party %s: %v", id, err)
	}
	return p
}

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresProfileSyncParties(t *testing.T) {
	st, ctx := pgTestStore(t)

	// a customer known only from a ledger line gets a profile; the balance is never touched by customer_upsert
	push(t, st, ctx, "k1",
		ev("d1", "customer_debt_tx", `{"id":"cd-1","customer_id":"c-1","customer_name":"Ali","tx_type":"debt","amount_uzs":5000,"created_at":"2026-12-01T00:00:00Z"}`),
		ev("cu1", "customer_upsert", `{"id":"c-1","full_name":"Ali Valiyev","phone":"+998 90 123 45 67","notes":"Doimiy","updated_at":"2026-12-02T00:00:00Z","balance_uzs":999}`),
	)
	c := partyRow(t, st, ctx, false, "c-1")
	if c.Name != "Ali Valiyev" || c.Phone != "+998 90 123 45 67" || c.Notes != "Doimiy" || c.BalanceUZS != 5000 || c.ProfileUpdatedAt != "2026-12-02T00:00:00Z" {
		t.Fatalf("customer = %+v", c)
	}

	// an older edit changes nothing and is not relayed; a newer partial edit keeps the absent fields
	push(t, st, ctx, "k2",
		ev("cu0", "customer_upsert", `{"id":"c-1","full_name":"Eski","phone":"","updated_at":"2026-12-01T12:00:00Z"}`),
		ev("cu2", "customer_upsert", `{"id":"c-1","notes":"","updated_at":"2026-12-03T00:00:00Z"}`),
	)
	if relayedCount(t, st, ctx, "cu0") != 0 || relayedCount(t, st, ctx, "cu2") != 1 {
		t.Fatal("stale edit relayed or fresh edit not relayed")
	}
	c = partyRow(t, st, ctx, false, "c-1")
	if c.Name != "Ali Valiyev" || c.Phone != "+998 90 123 45 67" || c.Notes != "" || c.BalanceUZS != 5000 {
		t.Fatalf("after partial edit = %+v", c)
	}

	// an unstamped seed only fills gaps: a new row is created, a known field is never overwritten
	push(t, st, ctx, "k3",
		ev("cs1", "customer_upsert", `{"id":"c-1","full_name":"Seed","notes":"seed izoh"}`),
		ev("cs2", "customer_upsert", `{"id":"c-2","full_name":"Vali","phone":"+998 91 000 00 01"}`),
	)
	c = partyRow(t, st, ctx, false, "c-1")
	if c.Name != "Ali Valiyev" || c.Notes != "seed izoh" {
		t.Fatalf("seed overwrote a known value or did not fill a gap: %+v", c)
	}
	if c2 := partyRow(t, st, ctx, false, "c-2"); c2.Name != "Vali" || c2.BalanceUZS != 0 || c2.ProfileUpdatedAt != "" {
		t.Fatalf("seeded customer = %+v", c2)
	}
	push(t, st, ctx, "k3", ev("cs3", "customer_upsert", `{"id":"c-1","full_name":"Seed","notes":"boshqa"}`))
	if relayedCount(t, st, ctx, "cs3") != 0 {
		t.Fatal("a seed that changed nothing was relayed")
	}

	// supplier: deadline, notes; a ledger line later keeps the profile
	push(t, st, ctx, "k1",
		ev("su1", "supplier_upsert", `{"id":"s-1","name":"Coca-Cola","phone":"+998 71 200 00 00","deadline_at":"2027-01-15","notes":"Har dushanba","updated_at":"2026-12-02T00:00:00Z"}`),
		ev("sx1", "supplier_tx", `{"id":"stx-1","supplier_id":"s-1","supplier_name":"Coca","tx_type":"debt","amount_uzs":10000,"created_at":"2026-12-04T00:00:00Z"}`),
		ev("su2", "supplier_upsert", `{"id":"s-1","deadline_at":"","updated_at":"2026-12-05T00:00:00Z"}`),
	)
	s := partyRow(t, st, ctx, true, "s-1")
	if s.Name != "Coca-Cola" || s.DeadlineAt != "" || s.Notes != "Har dushanba" || s.BalanceUZS != 10000 || s.Phone != "+998 71 200 00 00" {
		t.Fatalf("supplier = %+v", s)
	}
	list, err := st.WebListParties(ctx, true)
	if err != nil || len(list) != 1 || list[0].Notes != "Har dushanba" {
		t.Fatalf("supplier list = %+v %v", list, err)
	}

	// malformed payloads are rejected; another shop sees nothing
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		ev("bad1", "customer_upsert", `{"full_name":"x"}`),
		ev("bad2", "supplier_upsert", `{"id":"s-1","deadline_at":"15.01.2027","updated_at":"2026-12-06T00:00:00Z"}`),
	})
	if err != nil || len(eff.RejectedIDs) != 2 {
		t.Fatalf("bad events: %+v %v", eff, err)
	}
	if other, err := st.WebListParties(WithShop(ctx, "shop-b"), false); err != nil || len(other) != 0 {
		t.Fatalf("shop-b customers = %+v %v", other, err)
	}
}

func TestPostgresProfileSyncSettingsQuickAndTax(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE shop_settings, quick_products`); err != nil {
		t.Fatal(err)
	}
	v, err := st.WebGetShopSettings(ctx)
	if err != nil || len(v.Settings) != len(models.ShopSettingKeys) || v.Settings["store_name"] != "" {
		t.Fatalf("empty settings = %+v %v", v, err)
	}

	// per key last writer wins: an older footer from an offline kassa does not undo a newer one, but its other key lands
	push(t, st, ctx, "k1", ev("ss1", "shop_settings", `{"settings":{"store_name":"Baraka","receipt_footer":"Rahmat!","printer_name":"XP-80"},"updated_at":"2026-12-02T00:00:00Z"}`))
	push(t, st, ctx, "k2", ev("ss2", "shop_settings", `{"settings":{"receipt_footer":"Eski","receipt_address":"Chilonzor 5"},"updated_at":"2026-12-01T00:00:00Z"}`))
	v, _ = st.WebGetShopSettings(ctx)
	if v.Settings["store_name"] != "Baraka" || v.Settings["receipt_footer"] != "Rahmat!" || v.Settings["receipt_address"] != "Chilonzor 5" {
		t.Fatalf("settings = %+v", v.Settings)
	}
	if _, ok := v.Settings["printer_name"]; ok {
		t.Fatal("printer_name must never be stored")
	}
	// the relay of ss2 carries only the key that won
	var payload []byte
	if err := st.pool.QueryRow(ctx, `SELECT payload::text FROM sync_log WHERE shop_id = $1 AND event_id = 'ss2'`, DefaultShop).Scan(&payload); err != nil {
		t.Fatal(err)
	}
	var relayed models.ShopSettingsEvent
	if json.Unmarshal(payload, &relayed) != nil || len(relayed.Settings) != 1 || relayed.Settings["receipt_address"] != "Chilonzor 5" {
		t.Fatalf("relayed = %s", payload)
	}
	// a seed fills only unset keys; a fully stale event is not relayed
	push(t, st, ctx, "k3",
		ev("ss3", "shop_settings", `{"settings":{"store_name":"Seed","receipt_tagline":"Eng arzon"}}`),
		ev("ss4", "shop_settings", `{"settings":{"store_name":"Juda eski"},"updated_at":"2026-11-01T00:00:00Z"}`),
	)
	v, _ = st.WebGetShopSettings(ctx)
	if v.Settings["store_name"] != "Baraka" || v.Settings["receipt_tagline"] != "Eng arzon" || relayedCount(t, st, ctx, "ss4") != 0 {
		t.Fatalf("after seed = %+v", v.Settings)
	}

	// quick products: last writer wins on the whole layout; buttons resolve the product names
	push(t, st, ctx, "k1",
		ev("p1", "product_upsert", `{"id":"p-1","name":"Non","barcode":"111","pack_qty":1,"sale_price":4000,"is_active":true,"updated_at":"2026-12-01T00:00:00Z"}`),
		ev("q1", "quick_products", `{"groups":[{"id":"g1","name":"Non mahsulotlari","position":0,"items":["p-1","p-missing"]}],"updated_at":"2026-12-02T00:00:00Z"}`),
		ev("q0", "quick_products", `{"groups":[],"updated_at":"2026-12-01T00:00:00Z"}`),
		ev("qx", "quick_products", `{"updated_at":"2026-12-09T00:00:00Z"}`),
	)
	q, err := st.WebGetQuickProducts(ctx)
	if err != nil || len(q.Groups) != 1 || len(q.Groups[0].Items) != 2 || q.Groups[0].Items[0].Name != "Non" || q.Groups[0].Items[0].SalePrice != 4000 ||
		!q.Groups[0].Items[1].Missing || q.UpdatedAt != "2026-12-02T00:00:00Z" {
		t.Fatalf("quick = %+v %v", q, err)
	}
	if relayedCount(t, st, ctx, "q0") != 0 || relayedCount(t, st, ctx, "qx") != 0 {
		t.Fatal("stale or empty layout relayed")
	}
	push(t, st, ctx, "k2", ev("q2", "quick_products", `{"groups":[],"updated_at":"2026-12-03T00:00:00Z"}`))
	if q, _ := st.WebGetQuickProducts(ctx); len(q.Groups) != 0 {
		t.Fatalf("newer empty layout not applied: %+v", q)
	}

	// product tax: set by a product_upsert, absent keeps, invalid dropped without losing the rest of the edit
	push(t, st, ctx, "k1", ev("t1", "product_upsert", `{"id":"p-1","name":"Non","barcode":"111","pack_qty":1,"sale_price":4000,"is_active":true,"mxik":"02202001001000000","package_code":"7","vat_percent":12,"updated_at":"2026-12-02T00:00:00Z"}`))
	push(t, st, ctx, "k2", ev("t2", "product_upsert", `{"id":"p-1","name":"Non yangi","barcode":"111","pack_qty":1,"sale_price":4500,"is_active":true,"mxik":"123","updated_at":"2026-12-03T00:00:00Z"}`))
	p, err := st.WebGetProduct(ctx, "p-1")
	if err != nil || p.Name != "Non yangi" || p.MXIK == nil || *p.MXIK != "02202001001000000" || p.PackageCode == nil || *p.PackageCode != "7" ||
		p.VatPercent == nil || *p.VatPercent != 12 {
		t.Fatalf("product tax = %+v %v", p, err)
	}
	// a stale edit never writes tax codes
	push(t, st, ctx, "k2", ev("t3", "product_upsert", `{"id":"p-1","name":"Eski","barcode":"111","pack_qty":1,"sale_price":1,"is_active":true,"vat_percent":0,"updated_at":"2026-12-01T00:00:00Z"}`))
	if p, _ := st.WebGetProduct(ctx, "p-1"); *p.VatPercent != 12 {
		t.Fatalf("stale edit changed tax: %+v", p)
	}

	// other shops see none of it
	b := WithShop(ctx, "shop-b")
	if v, err := st.WebGetShopSettings(b); err != nil || v.Settings["store_name"] != "" {
		t.Fatalf("shop-b settings = %+v %v", v, err)
	}
	if q, err := st.WebGetQuickProducts(b); err != nil || len(q.Groups) != 0 {
		t.Fatalf("shop-b quick = %+v %v", q, err)
	}
}
