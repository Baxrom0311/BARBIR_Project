package db

import (
	"context"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func clothingStock(t *testing.T, st *Store, ctx context.Context, table, id string) int64 {
	t.Helper()
	var n int64
	if err := st.pool.QueryRow(ctx, `SELECT stock_qty FROM `+table+` WHERE shop_id = $1 AND id = $2`, ShopFrom(ctx), id).Scan(&n); err != nil {
		t.Fatalf("%s %s: %v", table, id, err)
	}
	return n
}

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresClothingVariantsAndExchange(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE product_variants, discount_rules`); err != nil {
		t.Fatal(err)
	}
	push(t, st, ctx, "k1",
		ev("e1", "product_upsert", `{"id":"p1","name":"Ko'ylak","barcode":"111","pack_qty":1,"cost_price":50000,"sale_price":100000,"is_active":true,"created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z"}`),
		// stock_qty in the payload is ignored: a new variant starts at 0
		ev("v1a", "product_variant_upsert", `{"id":"v1","product_id":"p1","size":"M","color":"Qora","sku":"","barcode":"2000000012345","sale_price":120000,"stock_qty":99,"is_active":true,"created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z"}`),
		ev("v2a", "product_variant_upsert", `{"id":"v2","product_id":"p1","size":"L","color":"Oq","barcode":"","sale_price":null,"stock_qty":0,"is_active":true,"created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z"}`),
	)
	if n := clothingStock(t, st, ctx, "product_variants", "v1"); n != 0 {
		t.Fatalf("variant stock from payload: %d", n)
	}

	// intake of one variant fills the product (aggregate) and the variant
	push(t, st, ctx, "k1",
		ev("in1", "stock_intake", `{"id":"in1","product_id":"p1","product_name":"Ko'ylak","total_base_qty":10,"unit_cost":50000,"total_cost":500000,"variant_id":"v1","created_at":"2026-12-02T00:00:00Z"}`),
		ev("in2", "stock_intake", `{"id":"in2","product_id":"p1","product_name":"Ko'ylak","total_base_qty":4,"unit_cost":50000,"total_cost":200000,"variant_id":"v2","created_at":"2026-12-02T00:00:01Z"}`),
	)
	if p, v1, v2 := clothingStock(t, st, ctx, "products", "p1"), clothingStock(t, st, ctx, "product_variants", "v1"), clothingStock(t, st, ctx, "product_variants", "v2"); p != 14 || v1 != 10 || v2 != 4 {
		t.Fatalf("after intake: product %d v1 %d v2 %d", p, v1, v2)
	}
	var intakeVariant string
	if err := st.pool.QueryRow(ctx, `SELECT variant_id FROM stock_intakes WHERE shop_id = $1 AND id = 'in1'`, DefaultShop).Scan(&intakeVariant); err != nil || intakeVariant != "v1" {
		t.Fatalf("intake variant_id = %q %v", intakeVariant, err)
	}

	// a stale variant edit changes nothing and is not relayed; stock is kept on a newer edit
	push(t, st, ctx, "k2", ev("v1old", "product_variant_upsert", `{"id":"v1","product_id":"p1","size":"S","color":"Qora","barcode":"2000000012345","stock_qty":0,"is_active":true,"updated_at":"2026-11-01T00:00:00Z"}`))
	var size string
	if err := st.pool.QueryRow(ctx, `SELECT size FROM product_variants WHERE shop_id = $1 AND id = 'v1'`, DefaultShop).Scan(&size); err != nil || size != "M" {
		t.Fatalf("stale edit applied: %q %v", size, err)
	}
	var relayed int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM sync_log WHERE shop_id = $1 AND event_id = 'v1old'`, DefaultShop).Scan(&relayed); err != nil || relayed != 0 {
		t.Fatalf("stale edit relayed: %d %v", relayed, err)
	}
	push(t, st, ctx, "k2", ev("v1new", "product_variant_upsert", `{"id":"v1","product_id":"p1","size":"M","color":"Qora","barcode":"2000000012345","sale_price":110000,"stock_qty":0,"is_active":true,"updated_at":"2026-12-03T00:00:00Z"}`))
	if n := clothingStock(t, st, ctx, "product_variants", "v1"); n != 10 {
		t.Fatalf("newer edit touched stock: %d", n)
	}

	// a barcode taken by another variant is dropped, the edit still applies and is relayed without it
	push(t, st, ctx, "k2", ev("v2dup", "product_variant_upsert", `{"id":"v2","product_id":"p1","size":"L","color":"Oq","barcode":"2000000012345","is_active":true,"updated_at":"2026-12-03T00:00:00Z"}`))
	var bc string
	if err := st.pool.QueryRow(ctx, `SELECT barcode FROM product_variants WHERE shop_id = $1 AND id = 'v2'`, DefaultShop).Scan(&bc); err != nil || bc != "" {
		t.Fatalf("conflicting barcode stored: %q %v", bc, err)
	}
	var conflictFlag bool
	if err := st.pool.QueryRow(ctx, `SELECT (payload->>'barcode') = '' AND (payload->>'barcode_conflict')::boolean FROM sync_log WHERE shop_id = $1 AND event_id = 'v2dup'`, DefaultShop).Scan(&conflictFlag); err != nil || !conflictFlag {
		t.Fatalf("relayed conflict payload: %v %v", conflictFlag, err)
	}

	// missing ids are rejected
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		ev("vbad1", "product_variant_upsert", `{"product_id":"p1","size":"M"}`),
		ev("vbad2", "product_variant_upsert", `{"id":"v9","size":"M"}`),
	})
	if err != nil || len(eff.RejectedIDs) != 2 {
		t.Fatalf("bad variants: %+v %v", eff, err)
	}

	// exchange: a sale of v1 with a seasonal discount, then a PARTIAL refund + new sale under one exchange_id
	push(t, st, ctx, "k1",
		ev("s1", "sale", `{"id":"s1","total_uzs":176000,"payment_method":"cash","created_at":"2026-12-04T10:00:00Z","items":[
			{"id":"s1i1","product_id":"p1","barcode":"111","base_qty":2,"unit_price":110000,"line_total":176000,"variant_id":"v1","variant_label":"Ko'ylak · M · Qora","discount_uzs":44000,"discount_name":"Yozgi"},
			{"id":"s1i2","product_id":"p1","barcode":"111","base_qty":1,"unit_price":100000,"line_total":100000,"variant_id":"v2","variant_label":"Ko'ylak · L · Oq"}]}`),
	)
	if p, v1, v2 := clothingStock(t, st, ctx, "products", "p1"), clothingStock(t, st, ctx, "product_variants", "v1"), clothingStock(t, st, ctx, "product_variants", "v2"); p != 11 || v1 != 8 || v2 != 3 {
		t.Fatalf("after sale: product %d v1 %d v2 %d", p, v1, v2)
	}
	push(t, st, ctx, "k1",
		// only one M back (the L line of s1 is kept)
		ev("r1", "sale", `{"id":"r1","is_refund":true,"refund_of_sale_id":"s1","exchange_id":"x1","total_uzs":-88000,"payment_method":"cash","created_at":"2026-12-05T10:00:00Z","items":[
			{"id":"r1i1","product_id":"p1","barcode":"111","base_qty":1,"line_total":-88000,"variant_id":"v1","variant_label":"Ko'ylak · M · Qora"}]}`),
		ev("s2", "sale", `{"id":"s2","exchange_id":"x1","total_uzs":100000,"payment_method":"cash","created_at":"2026-12-05T10:00:01Z","items":[
			{"id":"s2i1","product_id":"p1","barcode":"111","base_qty":1,"line_total":100000,"variant_id":"v2","variant_label":"Ko'ylak · L · Oq"}]}`),
		// an unknown variant only moves the product
		ev("s3", "sale", `{"id":"s3","total_uzs":100000,"payment_method":"cash","created_at":"2026-12-05T11:00:00Z","items":[
			{"id":"s3i1","product_id":"p1","barcode":"111","base_qty":1,"line_total":100000,"variant_id":"nope"}]}`),
	)
	if p, v1, v2 := clothingStock(t, st, ctx, "products", "p1"), clothingStock(t, st, ctx, "product_variants", "v1"), clothingStock(t, st, ctx, "product_variants", "v2"); p != 10 || v1 != 9 || v2 != 2 {
		t.Fatalf("after exchange: product %d v1 %d v2 %d", p, v1, v2)
	}
	var exchanges int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM sales WHERE shop_id = $1 AND exchange_id = 'x1'`, DefaultShop).Scan(&exchanges); err != nil || exchanges != 2 {
		t.Fatalf("exchange_id rows = %d %v", exchanges, err)
	}
	var label, dname string
	var disc int64
	if err := st.pool.QueryRow(ctx, `SELECT variant_label, discount_uzs, discount_name FROM sale_items WHERE shop_id = $1 AND id = 's1i1'`, DefaultShop).Scan(&label, &disc, &dname); err != nil ||
		label != "Ko'ylak · M · Qora" || disc != 44000 || dname != "Yozgi" {
		t.Fatalf("sale item clothing fields = %q %d %q %v", label, disc, dname, err)
	}

	// GET /products view: active variants only, sorted by size then colour, one query
	push(t, st, ctx, "k1", ev("v3a", "product_variant_upsert", `{"id":"v3","product_id":"p1","size":"XL","color":"Qora","is_active":false,"updated_at":"2026-12-06T00:00:00Z"}`))
	byProduct, err := st.ListProductVariants(ctx, []string{"p1", "p-none"})
	if err != nil {
		t.Fatal(err)
	}
	got := byProduct["p1"]
	if len(got) != 2 || got[0].ID != "v2" || got[1].ID != "v1" || got[0].SalePrice != nil || got[1].SalePrice == nil || *got[1].SalePrice != 110000 {
		t.Fatalf("variants = %+v", got)
	}
	if len(byProduct["p-none"]) != 0 {
		t.Fatalf("unknown product has variants: %+v", byProduct["p-none"])
	}
	// other shops see nothing
	if other, err := st.ListProductVariants(WithShop(ctx, "shop-b"), []string{"p1"}); err != nil || len(other["p1"]) != 0 {
		t.Fatalf("shop-b variants = %+v %v", other, err)
	}
	// fails closed without a shop
	if _, err := st.ListProductVariants(context.Background(), []string{"p1"}); err == nil {
		t.Fatal("ListProductVariants without a shop must fail")
	}
}

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresDiscountRules(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE product_variants, discount_rules`); err != nil {
		t.Fatal(err)
	}
	push(t, st, ctx, "k1", ev("d1", "discount_rule_upsert", `{"id":"r1","name":"Yozgi chegirma","percent":20,"starts_on":"2026-06-01","ends_on":"2026-08-31","scope":"category","categories":["Ko'ylaklar"],"product_ids":[],"is_active":true,"created_at":"2026-05-01T00:00:00Z","updated_at":"2026-05-01T00:00:00Z"}`))
	var name string
	var pct int
	var cats string
	if err := st.pool.QueryRow(ctx, `SELECT name, percent, categories::text FROM discount_rules WHERE shop_id = $1 AND id = 'r1'`, DefaultShop).Scan(&name, &pct, &cats); err != nil ||
		name != "Yozgi chegirma" || pct != 20 || cats != `["Ko'ylaklar"]` {
		t.Fatalf("stored rule = %q %d %s %v", name, pct, cats, err)
	}
	// stale: ignored and not relayed; newer delete (is_active=false) wins
	push(t, st, ctx, "k2", ev("d0", "discount_rule_upsert", `{"id":"r1","name":"Eski","percent":10,"starts_on":"2026-06-01","ends_on":"2026-08-31","scope":"all","updated_at":"2026-04-01T00:00:00Z"}`))
	push(t, st, ctx, "k2", ev("d2", "discount_rule_upsert", `{"id":"r1","name":"Yozgi chegirma","percent":20,"starts_on":"2026-06-01","ends_on":"2026-08-31","scope":"category","categories":["Ko'ylaklar"],"is_active":false,"updated_at":"2026-05-02T00:00:00Z"}`))
	var active bool
	if err := st.pool.QueryRow(ctx, `SELECT name, is_active FROM discount_rules WHERE shop_id = $1 AND id = 'r1'`, DefaultShop).Scan(&name, &active); err != nil || name != "Yozgi chegirma" || active {
		t.Fatalf("after stale + delete: %q %v %v", name, active, err)
	}
	var relayed int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM sync_log WHERE shop_id = $1 AND event_id = 'd0'`, DefaultShop).Scan(&relayed); err != nil || relayed != 0 {
		t.Fatalf("stale rule relayed: %d %v", relayed, err)
	}
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		ev("dbad1", "discount_rule_upsert", `{"id":"r2","name":"X","percent":95,"starts_on":"2026-06-01","ends_on":"2026-08-31","scope":"all"}`),
		ev("dbad2", "discount_rule_upsert", `{"id":"r2","name":"X","percent":20,"starts_on":"2026-09-01","ends_on":"2026-08-31","scope":"all"}`),
		ev("dbad3", "discount_rule_upsert", `{"id":"r2","name":"X","percent":20,"starts_on":"2026-06-01","ends_on":"2026-08-31","scope":"brand"}`),
	})
	if err != nil || len(eff.RejectedIDs) != 3 {
		t.Fatalf("bad rules: %+v %v", eff, err)
	}
	// the same rule id in another shop is a separate row
	push(t, st, WithShop(ctx, "shop-b"), "kb", ev("d1", "discount_rule_upsert", `{"id":"r1","name":"B","percent":5,"starts_on":"2026-01-01","ends_on":"2026-01-31","scope":"all"}`))
	var n int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM discount_rules WHERE id = 'r1'`).Scan(&n); err != nil || n != 2 {
		t.Fatalf("rows for r1 across shops = %d %v", n, err)
	}
}
