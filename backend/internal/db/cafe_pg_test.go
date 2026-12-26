package db

import (
	"encoding/json"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresCafeSaleSync(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE cafe_orders, cafe_order_lines, shop_features`); err != nil {
		t.Fatal(err)
	}
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		ev("p1", "product_upsert", dishUpsert),
		ev("p2", "product_upsert", colaUpsert),
		ev("a1", "stock_adjust", `{"id":"adj1","product_id":"cola","delta_base":10,"reason":"initial"}`),
		ev("s1", "sale", cafeSale("sale1", "sh1", 55000, item(dishItem, "1")+","+item(colaItemTpl, "1"), cafeOrder("o1", "sale1", "dine_in", 1, 5000))),
		ev("s2", "sale", cafeSale("sale2", "sh1", 30000, item(dishItem, "2"), cafeOrder("o2", "", "takeaway", 2, 0))),
		ev("s3", "sale", cafeSale("sale3", "sh2", 8000, item(colaItemTpl, "3"), "")),
		ev("bad1", "sale", cafeSale("sale4", "sh1", 1, "", cafeOrder("o4", "sale4", "pickup", 3, 0))),
		ev("bad2", "sale", cafeSale("sale5", "sh1", 1, "", cafeOrder("o5", "sale5", "dine_in", 0, 0))),
		ev("bad3", "sale", cafeSale("sale6", "sh1", 1, "", cafeOrder("o6", "sale6", "dine_in", 1, -5))),
		// same sale under a new event id: no second order, no stock change
		ev("s1b", "sale", cafeSale("sale1", "sh1", 55000, item(dishItem, "1")+","+item(colaItemTpl, "1"), cafeOrder("o1", "sale1", "dine_in", 1, 5000))),
	})
	if err != nil {
		t.Fatal(err)
	}
	if strings.Join(eff.RejectedIDs, ",") != "bad1,bad2,bad3" {
		t.Fatalf("rejected = %v", eff.RejectedIDs)
	}
	// a rejected cafe sale leaves no sale row behind (same transaction)
	var n int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM sales WHERE id IN ('sale4','sale5','sale6')`).Scan(&n); err != nil || n != 0 {
		t.Fatalf("rejected sales stored: %d %v", n, err)
	}
	var dishStock, colaStock int64
	var dishTrack bool
	if err := st.pool.QueryRow(ctx, `SELECT stock_qty, track_stock FROM products WHERE shop_id='default' AND id='dish'`).Scan(&dishStock, &dishTrack); err != nil {
		t.Fatal(err)
	}
	if err := st.pool.QueryRow(ctx, `SELECT stock_qty FROM products WHERE shop_id='default' AND id='cola'`).Scan(&colaStock); err != nil {
		t.Fatal(err)
	}
	if dishStock != 0 || dishTrack || colaStock != 8 {
		t.Fatalf("dish=%d track=%v cola=%d", dishStock, dishTrack, colaStock)
	}
	for _, p := range eff.LowStock {
		if p.ID == "dish" {
			t.Fatal("dish reported as low stock")
		}
	}
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM cafe_orders`).Scan(&n); err != nil || n != 2 {
		t.Fatalf("orders = %d %v", n, err)
	}
	var saleID, note string
	var lineNo int
	var toKitchen bool
	if err := st.pool.QueryRow(ctx, `SELECT o.sale_id, l.line_no, l.note, l.to_kitchen FROM cafe_orders o
		JOIN cafe_order_lines l ON l.shop_id = o.shop_id AND l.order_id = o.id WHERE o.id = 'o2'`).Scan(&saleID, &lineNo, &note, &toKitchen); err != nil {
		t.Fatal(err)
	}
	if saleID != "sale2" || lineNo != 1 || note != "piyozsiz" || !toKitchen {
		t.Fatalf("o2 line: sale=%s no=%d note=%q kitchen=%v", saleID, lineNo, note, toKitchen)
	}

	// upsert without track_stock keeps false
	push(t, st, ctx, "k1", ev("p3", "product_upsert", `{"id":"dish","name":"Lavash XL","barcode":"","sale_price":32000}`))
	if err := st.pool.QueryRow(ctx, `SELECT track_stock FROM products WHERE shop_id='default' AND id='dish'`).Scan(&dishTrack); err != nil || dishTrack {
		t.Fatalf("track_stock lost: %v %v", dishTrack, err)
	}
	list, err := st.ListProducts(ctx, "Lavash", 10)
	if err != nil || len(list) != 1 || list[0].TrackStock == nil || *list[0].TrackStock {
		t.Fatalf("list = %+v %v", list, err)
	}
	low, _ := st.GetLowStockProducts(ctx)
	for _, p := range low {
		if p.ID == "dish" {
			t.Fatal("dish listed by /kam")
		}
	}

	today, err := st.CafeStatsToday(ctx)
	if err != nil || today.Orders != 2 || today.DineIn != 1 || today.Takeaway != 1 || today.ServiceChargeUZS != 5000 || today.AvgCheckUZS() != 42500 {
		t.Fatalf("today = %+v %v", today, err)
	}
	if sh, err := st.CafeStatsForShift(ctx, "sh2"); err != nil || sh.Orders != 0 {
		t.Fatalf("sh2 = %+v %v", sh, err)
	}

	// restore snapshot: cafe sales carry the order, plain sales keep the old shape
	page, err := st.Snapshot(ctx, SectionSales, 0, "", 50)
	if err != nil {
		t.Fatal(err)
	}
	seen := 0
	for _, raw := range page.Items {
		var s models.SaleRecord
		if err := json.Unmarshal(raw, &s); err != nil {
			t.Fatal(err)
		}
		switch s.ID {
		case "sale2":
			if s.Cafe == nil || s.Cafe.OrderNo != 2 || len(s.Cafe.Lines) != 1 {
				t.Fatalf("snapshot cafe = %s", raw)
			}
			seen++
		case "sale3":
			if strings.Contains(string(raw), `"cafe"`) {
				t.Fatalf("plain sale got a cafe key: %s", raw)
			}
			seen++
		}
	}
	if seen != 2 {
		t.Fatalf("snapshot rows: %d", seen)
	}
}

func TestPostgresShopFeatures(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE shop_features`); err != nil {
		t.Fatal(err)
	}
	f, err := st.GetShopFeatures(ctx)
	if err != nil || string(f.Features) != `{}` {
		t.Fatalf("empty = %+v %v", f, err)
	}
	push(t, st, ctx, "k1", models.OutboxEvent{ID: "f1", EventType: "cafe_features", EntityID: "cafe_features",
		CreatedAt: "2026-12-26T10:00:00Z", Payload: json.RawMessage(`{"business_type":"cafe","service_charge_pct":10}`)})
	f, err = st.GetShopFeatures(ctx)
	if err != nil || models.BusinessType(f.Features) != "cafe" || f.UpdatedAt != "2026-12-26T10:00:00Z" {
		t.Fatalf("stored = %s %q %v", f.Features, f.UpdatedAt, err)
	}
	// other shops are untouched
	if other, err := st.GetShopFeatures(WithShop(ctx, "shop-b")); err != nil || string(other.Features) != `{}` {
		t.Fatalf("shop-b = %s %v", other.Features, err)
	}
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{ev("f2", "cafe_features", `{"business_type":"bar"}`)})
	if err != nil || len(eff.RejectedIDs) != 1 {
		t.Fatalf("bad profile: %+v %v", eff, err)
	}
}
