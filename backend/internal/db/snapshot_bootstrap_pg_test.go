package db

import (
	"encoding/json"
	"fmt"
	"testing"
	"time"
)

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
//
// A new kassa bootstraps from the snapshot instead of replaying sync_log from 0 (docs/SYNC_PROTOCOL.md "Snapshot
// bootstrap"): the bootstrap sections must cover what the desktop needs, stay shop-scoped, and every page must carry
// the log_seq its rows are consistent with.
func TestPostgresSnapshotBootstrapSections(t *testing.T) {
	st, ctx := pgTestStore(t)
	shop := fmt.Sprintf("boot-shop-%d", time.Now().UnixNano()) // fresh shop: reruns on the same database stay exact
	sctx := WithShop(ctx, shop)
	push(t, st, sctx, "k1",
		ev("b-p1", "product_upsert", `{"id":"bp1","name":"Ko'ylak","barcode":"9100","pack_qty":1,"sale_price":100,"is_active":true,"created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z"}`),
		ev("b-v1", "product_variant_upsert", `{"id":"bv1","product_id":"bp1","size":"M","color":"Qora","barcode":"9101","sale_price":120,"stock_qty":99,"is_active":true,"created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z"}`),
		ev("b-in1", "stock_intake", `{"id":"bin1","product_id":"bp1","product_name":"Ko'ylak","total_base_qty":10,"unit_cost":50,"total_cost":500,"variant_id":"bv1","created_at":"2026-12-02T00:00:00Z"}`),
		ev("b-d1", "discount_rule_upsert", `{"id":"br1","name":"Yozgi","percent":20,"starts_on":"2026-06-01","ends_on":"2026-08-31","scope":"all","categories":[],"product_ids":[],"is_active":true,"updated_at":"2026-05-01T00:00:00Z"}`),
		ev("b-l1", "price_list_upsert", `{"id":"bpl","name":"Ulgurji","sort_order":1,"updated_at":"2026-12-28T10:00:00Z"}`),
		ev("b-pp1", "product_price_upsert", `{"product_id":"bp1","price_list_id":"bpl","price":90,"tiers":[],"updated_at":"2026-12-28T10:00:00Z"}`),
		ev("b-c1", "customer_price_list", `{"customer_id":"bc1","customer_name":"Usta","phone":"+998901112233","price_list_id":"bpl","updated_at":"2026-12-28T10:00:00Z"}`),
		modEv("b-m1", `{"business_type":"shop","modules":{"nasiya":false},"updated_at":"2026-12-28T10:00:00Z"}`),
		ev("b-f1", "cafe_features", `{"business_type":"cafe","kds":true}`),
		ev("b-s1", "staff_upsert", `{"id":"bst1","full_name":"Ali","role":"kassir","pin_hash":"hash-1","active":true,"updated_at":"2026-12-01T00:00:00Z"}`),
	)
	head := func(c string) int64 {
		var n int64
		if err := st.pool.QueryRow(ctx, `SELECT COALESCE(MAX(seq), 0) FROM sync_log WHERE shop_id = $1`, c).Scan(&n); err != nil {
			t.Fatal(err)
		}
		return n
	}
	all := func(section string, limit int) (items []map[string]any, logSeqs []int64) {
		cursor := ""
		for i := 0; i < 50; i++ {
			pg, err := st.Snapshot(sctx, section, 0, cursor, limit)
			if err != nil {
				t.Fatalf("%s: %v", section, err)
			}
			logSeqs = append(logSeqs, pg.LogSeq)
			for _, raw := range pg.Items {
				var m map[string]any
				if err := json.Unmarshal(raw, &m); err != nil {
					t.Fatal(err)
				}
				items = append(items, m)
			}
			if !pg.More {
				return
			}
			cursor = pg.NextCursor
		}
		t.Fatalf("%s: cursor never ends", section)
		return
	}

	want := head(shop)
	stock, seqs := all(SectionStock, MaxStockSnapshotLimit)
	if len(seqs) != 1 || seqs[0] != want || want == 0 {
		t.Fatalf("stock log_seq %v, want one page at %d", seqs, want)
	}
	got := map[string]float64{}
	for _, it := range stock {
		got[fmt.Sprint(it["record"], ":", it["id"])] = it["stock_qty"].(float64)
	}
	if got["product:bp1"] != 10 || got["variant:bv1"] != 10 || len(got) != 2 {
		t.Fatalf("stock %v", got)
	}

	if v, _ := all(SectionVariants, 10); len(v) != 1 || v[0]["id"] != "bv1" || v[0]["product_id"] != "bp1" || v[0]["barcode"] != "9101" {
		t.Fatalf("variants %v", v)
	}
	if d, _ := all(SectionDiscountRules, 10); len(d) != 1 || d[0]["id"] != "br1" || d[0]["percent"].(float64) != 20 {
		t.Fatalf("discount rules %v", d)
	}
	pl, _ := all(SectionPriceLists, 1) // one row per page: the keyset crosses the three record kinds
	var kinds []string
	for _, it := range pl {
		kinds = append(kinds, fmt.Sprint(it["record"]))
	}
	if fmt.Sprint(kinds) != "[price_list product_price customer_price_list]" || pl[1]["price"].(float64) != 90 || pl[2]["customer_id"] != "bc1" {
		t.Fatalf("price lists %v", pl)
	}
	mods, _ := all(SectionModules, 10) // business_type "shop" is stored under its canonical name "grocery"
	if len(mods) != 2 || mods[0]["record"] != "business_modules" || mods[0]["business_type"] != "grocery" ||
		mods[1]["record"] != "cafe_features" || mods[1]["business_type"] != "cafe" || mods[1]["kds"] != true {
		t.Fatalf("modules %v", mods)
	}
	if s, _ := all(SectionStaff, 10); len(s) != 1 || s[0]["id"] != "bst1" || s[0]["pin_hash"] != "hash-1" || s[0]["active"] != true {
		t.Fatalf("staff %v", s)
	}

	// A sale after the snapshot: the next stock page moves together with its log_seq.
	push(t, st, sctx, "k2", ev("b-sale1", "sale", `{"id":"bsale1","receipt_number":1,"shift_id":"bsh","total_uzs":300,"kassa_no":2,"created_at":"2026-12-03T10:00:00Z","items":[{"id":"bit1","product_id":"bp1","barcode":"9100","base_qty":3,"unit_price":100}]}`))
	stock, seqs = all(SectionStock, MaxStockSnapshotLimit)
	if seqs[0] != head(shop) || seqs[0] <= want {
		t.Fatalf("log_seq after sale %v (head %d, before %d)", seqs, head(shop), want)
	}
	for _, it := range stock {
		if it["id"] == "bp1" && it["stock_qty"].(float64) != 7 {
			t.Fatalf("stock after sale %v", it)
		}
	}

	// Tenant isolation: another shop sees none of it, and its own log_seq.
	otherShop := shop + "-other"
	other := WithShop(ctx, otherShop)
	for _, sec := range []string{SectionStock, SectionVariants, SectionDiscountRules, SectionPriceLists, SectionModules, SectionStaff} {
		pg, err := st.Snapshot(other, sec, 0, "", 100)
		if err != nil || len(pg.Items) != 0 || pg.LogSeq != head(otherShop) {
			t.Fatalf("%s leaks to another shop: %v %+v", sec, err, pg)
		}
	}
}
