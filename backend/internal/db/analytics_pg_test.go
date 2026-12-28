package db

import (
	"context"
	"fmt"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/analytics"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

func isoAgo(days int, hour int) string {
	t := time.Now().UTC().AddDate(0, 0, -days)
	return time.Date(t.Year(), t.Month(), t.Day(), hour, 0, 0, 0, time.UTC).Format(time.RFC3339)
}

func dayAgo(n int) int {
	t, _ := time.Parse(time.RFC3339, isoAgo(n, 10))
	return analytics.DayOf(t)
}

func TestPostgresAnalyticsSeriesTenantIsolationAndMath(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE product_class, ai_usage`); err != nil {
		t.Fatal(err)
	}
	a, b := WithShop(ctx, "an-a"), WithShop(ctx, "an-b")
	prod := `{"id":"p1","name":"Sut 1L","barcode":"111","pack_qty":1,"cost_price":900,"sale_price":1500,"is_active":true,"created_at":"` + isoAgo(60, 8) + `","updated_at":"` + isoAgo(60, 8) + `"}`
	sale := func(id string, ago int, refund bool, qty int, total, profit int) string {
		return fmt.Sprintf(`{"id":"%s","is_refund":%v,"created_at":"%s","total_uzs":%d,"items":[{"id":"%s-i","product_id":"p1","barcode":"111","base_qty":%d,"input_qty":%d,"unit_price":1500,"unit_cost":900,"line_total":%d,"line_profit":%d}]}`,
			id, refund, isoAgo(ago, 10), total, id, qty, qty, total, profit)
	}
	evs := []models.OutboxEvent{
		ev("e0", "product_upsert", prod),
		ev("e1", "stock_adjust", `{"id":"a1","product_id":"p1","delta_base":100,"reason":"initial","created_at":"`+isoAgo(40, 9)+`"}`),
		ev("e2", "stock_intake", `{"id":"in1","product_id":"p1","product_name":"Sut 1L","total_base_qty":60,"unit_cost":900,"total_cost":54000,"created_at":"`+isoAgo(10, 9)+`"}`),
		ev("s1", "sale", sale("sa1", 5, false, 2, 3000, 1200)),
		ev("s2", "sale", sale("sa2", 3, false, 2, 3000, 1200)),
		ev("s3", "sale", sale("sr1", 3, true, 1, 1500, 600)),
		ev("s4", "sale", `{"id":"bad","created_at":"garbage","items":[{"id":"bad-i","product_id":"p1","barcode":"111","base_qty":1,"line_total":1,"line_profit":0}]}`),
		ev("e3", "writeoff", `{"id":"wo1","product_id":"p1","product_name":"Sut 1L","qty_base":4,"total_loss":3600,"reason":"r","created_at":"`+isoAgo(2, 9)+`"}`),
		ev("e4", "inventory_audit", `{"id":"au1","title":"t","created_at":"`+isoAgo(1, 9)+`","items":[{"product_id":"p1","barcode":"111","expected_qty":10,"counted_qty":7}]}`),
	}
	if eff, err := st.ProcessSyncBatch(a, "da", evs); err != nil || len(eff.RejectedIDs) != 0 {
		t.Fatalf("%v %v", err, eff.RejectedIDs)
	}
	// shop B: same product id, one big sale that must never show up in A
	if _, err := st.ProcessSyncBatch(b, "db", []models.OutboxEvent{
		ev("e0", "product_upsert", prod),
		ev("s1", "sale", sale("sb1", 4, false, 9, 13500, 5400)),
	}); err != nil {
		t.Fatal(err)
	}

	got, err := st.AnalyticsSeries(a, 90, time.Now())
	if err != nil || len(got) != 1 {
		t.Fatalf("%v %d", err, len(got))
	}
	s := got[0]
	// stock: +100 +60 -2 -2 +1 -1(bad row) -4 -3 = 149
	if s.Stock != 149 {
		t.Errorf("stock %d", s.Stock)
	}
	sales := map[int]analytics.SaleDay{}
	for _, x := range s.Sales {
		sales[x.Day] = x
	}
	if x := sales[dayAgo(5)]; x.Qty != 2 || x.Revenue != 3000 || x.Cost != 1800 {
		t.Errorf("day-5 %+v", x)
	}
	if x := sales[dayAgo(3)]; x.Qty != 1 || x.Revenue != 1500 || x.Cost != 900 {
		t.Errorf("refund must subtract: day-3 %+v", x)
	}
	if len(sales) != 2 {
		t.Errorf("garbage-dated row must be skipped, other tenant must not leak: %+v", s.Sales)
	}
	if !s.HasLastSale || s.LastSaleDay != dayAgo(3) {
		t.Errorf("last sale %v %d want %d", s.HasLastSale, s.LastSaleDay, dayAgo(3))
	}
	if len(s.Intakes) != 1 || s.Intakes[0].Qty != 60 || s.Intakes[0].UnitCost != 900 || s.Intakes[0].Day != dayAgo(10) {
		t.Errorf("intakes %+v", s.Intakes)
	}
	if len(s.Writeoffs) != 1 || s.Writeoffs[0].Qty != 4 {
		t.Errorf("writeoffs %+v", s.Writeoffs)
	}
	var adj int64
	for _, x := range s.Adjust {
		adj += x.Qty
	}
	if adj != 97 { // +100 initial, -3 audit
		t.Errorf("adjust sum %d %+v", adj, s.Adjust)
	}
	if s.ShelfClass != "" {
		t.Errorf("no class cached yet: %q", s.ShelfClass)
	}

	// B sees only its own sale
	gb, err := st.AnalyticsSeries(b, 90, time.Now())
	if err != nil || len(gb) != 1 || len(gb[0].Sales) != 1 || gb[0].Sales[0].Qty != 9 {
		t.Fatalf("shop b: %v %+v", err, gb)
	}
	// unknown shop: empty
	if g, err := st.AnalyticsSeries(WithShop(ctx, "an-none"), 90, time.Now()); err != nil || len(g) != 0 {
		t.Fatalf("empty shop: %v %v", err, g)
	}

	// class cache: per shop, invalidated by a rename, never created for a foreign product id
	un, err := st.UnclassifiedProducts(a, 10)
	if err != nil || len(un) != 1 || un[0].Name != "Sut 1L" {
		t.Fatalf("unclassified %v %v", un, err)
	}
	if err := st.SaveProductClasses(a, []ProductClass{{ProductID: "p1", Name: "Sut 1L", Class: "chilled_1_4w", Category: "Sut mahsulotlari", Source: "ai"}, {ProductID: "nope", Name: "x", Class: "fresh_1_3d"}, {ProductID: "p1", Name: "x", Class: "bogus"}}); err != nil {
		t.Fatal(err)
	}
	ga, _ := st.AnalyticsSeries(a, 90, time.Now())
	if ga[0].ShelfClass != "chilled_1_4w" || ga[0].ClassSource != "ai" || ga[0].Category != "Sut mahsulotlari" {
		t.Errorf("class %+v", ga[0])
	}
	gb, _ = st.AnalyticsSeries(b, 90, time.Now())
	if gb[0].ShelfClass != "" {
		t.Error("class leaked to another shop")
	}
	if un, _ := st.UnclassifiedProducts(a, 10); len(un) != 0 {
		t.Errorf("classified product still listed: %v", un)
	}
	if _, err := st.pool.Exec(ctx, `UPDATE products SET name = 'Boshqa nom' WHERE shop_id = 'an-a' AND id = 'p1'`); err != nil {
		t.Fatal(err)
	}
	if un, _ := st.UnclassifiedProducts(a, 10); len(un) != 1 {
		t.Errorf("renamed product must be unclassified again: %v", un)
	}
	if ga, _ := st.AnalyticsSeries(a, 90, time.Now()); ga[0].ShelfClass != "" {
		t.Error("stale class used after rename")
	}

	// AI text counter is separate from the scan counter
	now := time.Now()
	for i := 0; i < 3; i++ {
		if _, err := st.AIRecordTextCall(a, now, 10, 5); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := st.AIRecordScan(a, now, 1, 1); err != nil {
		t.Fatal(err)
	}
	if n, _ := st.AITextCallsUsed(a, now); n != 3 {
		t.Errorf("text calls %d", n)
	}
	if n, _ := st.AIScansUsed(a, now); n != 1 {
		t.Errorf("scans %d", n)
	}
	if n, _ := st.AITextCallsUsed(b, now); n != 0 {
		t.Errorf("other shop %d", n)
	}
	// engine runs on the real aggregation
	res := analytics.AnalyzeAll(got, analytics.Params{Today: analytics.DayOf(now), Window: 90})
	if len(res.Products) != 1 {
		t.Fatal("analyze")
	}
}

func TestPostgresAnalyticsPerformance(t *testing.T) {
	st, ctx := pgTestStore(t)
	const nProd, nSales = 10000, 100000 // 2 items per sale = 200k sale_items
	shop := "perf-shop"
	pctx := WithShop(ctx, shop)
	cleanup := func() {
		_, _ = st.pool.Exec(ctx, `DELETE FROM sales WHERE shop_id = $1`, shop)
		_, _ = st.pool.Exec(ctx, `DELETE FROM stock_intakes WHERE shop_id = $1`, shop)
		_, _ = st.pool.Exec(ctx, `DELETE FROM products WHERE shop_id = $1`, shop)
	}
	cleanup()
	t.Cleanup(cleanup)
	ts := `to_char((now() AT TIME ZONE 'UTC') - make_interval(days => (g %% 89), secs => (g * 7) %% 80000), 'YYYY-MM-DD"T"HH24:MI:SS"Z"')`
	stmts := []string{
		fmt.Sprintf(`INSERT INTO products (shop_id, id, name, barcode, cost_price, sale_price, stock_qty, created_at, updated_at)
			SELECT '%s', 'p'||g, 'Mahsulot '||g, 'b'||g, 600, 1000, 50 + g %% 200, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z' FROM generate_series(1,%d) g`, shop, nProd),
		fmt.Sprintf(`INSERT INTO sales (shop_id, id, device_id, receipt_number, shift_id, cashier_name, payment_method, subtotal_uzs, total_uzs, paid_uzs, created_at, is_refund)
			SELECT '%s', 's'||g, 'd', g, 'sh', 'c', 'cash', 1000, 1000, 1000, `+ts+`, (g %% 50 = 0) FROM generate_series(1,%d) g`, shop, nSales),
		fmt.Sprintf(`INSERT INTO sale_items (shop_id, id, sale_id, product_id, product_name, barcode, input_qty, base_qty, unit_price, unit_cost, line_total, line_profit)
			SELECT '%s', 'i'||g||'-'||k, 's'||g, 'p'||(1 + (g*7919 + k*104729) %% %d), 'n', 'b', 1, 1 + (g %% 3), 1000, 600, 1000*(1 + (g %% 3)), 400*(1 + (g %% 3))
			FROM generate_series(1,%d) g, generate_series(1,2) k`, shop, nProd, nSales),
		fmt.Sprintf(`INSERT INTO stock_intakes (shop_id, id, device_id, supplier_name, product_id, product_name, total_base_qty, unit_cost, pack_cost, total_cost, created_by, created_at)
			SELECT '%s', 'in'||g, 'd', 's', 'p'||(1 + g %% %d), 'n', 100, 600, 600, 60000, 'u', to_char(now() - make_interval(days => g %% 80), 'YYYY-MM-DD"T"HH24:MI:SS"Z"') FROM generate_series(1,30000) g`, shop, nProd),
		`ANALYZE sales`, `ANALYZE sale_items`, `ANALYZE products`, `ANALYZE stock_intakes`,
	}
	for _, q := range stmts {
		// bulk seeding: the raw pool, without the Store's per-query client deadline
		if _, err := st.Pool().Exec(ctx, q); err != nil {
			t.Fatalf("%v\n%s", err, q)
		}
	}
	t0 := time.Now()
	series, err := st.AnalyticsSeries(pctx, 90, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	dq := time.Since(t0)
	t1 := time.Now()
	res := analytics.AnalyzeAll(series, analytics.Params{Today: analytics.DayOf(time.Now()), Window: 90})
	de := time.Since(t1)
	t.Logf("%d products: SQL aggregation %v, engine %v, %d insights", len(series), dq, de, len(res.Insights))
	if len(series) != nProd || len(res.Products) != nProd {
		t.Fatalf("products %d", len(series))
	}
	var sales int
	for _, s := range series {
		sales += len(s.Sales)
	}
	if sales == 0 {
		t.Fatal("no sales aggregated")
	}
	if dq > 8*time.Second || de > 8*time.Second {
		t.Fatalf("too slow: sql %v engine %v", dq, de)
	}
	_ = context.Background
}
