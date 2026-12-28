package db

import (
	"encoding/json"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresCafeSaleSync(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE cafe_orders, cafe_order_lines, shop_features`); err != nil {
		t.Fatal(err)
	}
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		ev("f0", "cafe_features", stocklessFeatures), // dishes are stockless only with this profile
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

func TestPostgresCafeConfigSync(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE cafe_config`); err != nil {
		t.Fatal(err)
	}
	cfg := func(id, kind, key, ts, data string) models.OutboxEvent {
		return models.OutboxEvent{ID: id, EventType: "cafe_config", EntityID: kind + ":" + key, CreatedAt: ts,
			Payload: json.RawMessage(`{"kind":"` + kind + `","key":"` + key + `","updated_at":"` + ts + `","data":` + data + `}`)}
	}
	push(t, st, ctx, "k1",
		cfg("c1", "recipe", "dish", "2026-12-26T10:00:00Z", `{"product_id":"dish","lines":[{"ingredient_id":"meat","qty_base":150}]}`),
		cfg("c2", "dish_modifiers", "dish", "2026-12-26T10:00:00Z", `{"product_id":"dish","group_ids":["g1"]}`),
		cfg("c3", "modifier_group", "g1", "2026-12-26T10:00:00Z", `{"id":"g1","name":"Sous","options":[]}`),
		cfg("c4", "menu_item", "dish", "2026-12-26T10:00:00Z", `{"product_id":"dish","tile_color":"#111111"}`),
		cfg("c5", "table", "t1", "2026-12-26T10:00:00Z", `{"id":"t1","label":"5"}`),
		cfg("c6", "menu_item", "dish", "2026-12-26T09:00:00Z", `{"product_id":"dish","tile_color":"#222222"}`), // stale
		cfg("c7", "menu_item", "dish", "2026-12-26T15:30:00+05:00", `{"product_id":"dish","tile_color":"#333333"}`),
		cfg("c8", "table", "t1", "2026-12-26T10:05:00Z", `null`),
	)
	// other shops never see it
	push(t, st, WithShop(ctx, "shop-b"), "k9", cfg("b1", "table", "t1", "2026-12-26T11:00:00Z", `{"id":"t1","label":"B"}`))

	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{cfg("bad", "wifi", "x", "2026-12-26T10:00:00Z", `null`)})
	if err != nil || len(eff.RejectedIDs) != 1 {
		t.Fatalf("bad kind: %+v %v", eff, err)
	}

	// the stale edit is not relayed
	pull, err := st.PullEvents(ctx, "k2", 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	var relayed []string
	for _, e := range pull.Events {
		if e.EventType == "cafe_config" {
			relayed = append(relayed, e.EventID)
		}
	}
	if strings.Join(relayed, ",") != "c1,c2,c3,c4,c5,c7,c8" {
		t.Fatalf("relayed = %v", relayed)
	}

	// the restore snapshot carries the current state, dependency ordered, deletions included
	var items []map[string]any
	cursor := ""
	for {
		page, err := st.Snapshot(ctx, SectionCafeConfig, 0, cursor, 2)
		if err != nil {
			t.Fatal(err)
		}
		for _, raw := range page.Items {
			var m map[string]any
			if err := json.Unmarshal(raw, &m); err != nil {
				t.Fatal(err)
			}
			items = append(items, m)
		}
		if !page.More {
			break
		}
		cursor = page.NextCursor
	}
	var order []string
	for _, m := range items {
		order = append(order, m["kind"].(string)+":"+m["key"].(string))
	}
	if strings.Join(order, ",") != "table:t1,menu_item:dish,modifier_group:g1,dish_modifiers:dish,recipe:dish" {
		t.Fatalf("snapshot order = %v", order)
	}
	if items[0]["data"] != nil || items[0]["updated_at"] != "2026-12-26T10:05:00.000000Z" {
		t.Fatalf("table tombstone = %v", items[0])
	}
	if d, _ := items[1]["data"].(map[string]any); d["tile_color"] != "#333333" || items[1]["updated_at"] != "2026-12-26T10:30:00.000000Z" {
		t.Fatalf("menu item = %v", items[1])
	}
	// shop-b has its own row
	pageB, err := st.Snapshot(WithShop(ctx, "shop-b"), SectionCafeConfig, 0, "", 50)
	if err != nil || len(pageB.Items) != 1 || !strings.Contains(string(pageB.Items[0]), `"label": "B"`) {
		t.Fatalf("shop-b snapshot = %v %v", pageB, err)
	}
}

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresCafeDelivery(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE cafe_orders, cafe_order_lines, shop_features`); err != nil {
		t.Fatal(err)
	}
	if _, err := st.pool.Exec(ctx, `DELETE FROM sales WHERE id IN ('pd1','pd2','pt1','pr1')`); err != nil {
		t.Fatal(err)
	}
	delivery := func(id, saleID string, no int, fee int) string {
		o := cafeOrder(id, saleID, "delivery", no, 0)
		return strings.TrimSuffix(o, "}") + `,"delivery":{"phone":"+998 90 123 45 67","address":"Chilonzor 9","landmark":"Metro","note":"","fee_uzs":` + itoa(fee) + `,"payment":"cod"}}`
	}
	refund := `{"id":"pr1","shift_id":"psh","total_uzs":-50000,"is_refund":true,"refund_of_sale_id":"pd2","created_at":"` + nowISO() + `","items":[]}`
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		ev("pf0", "cafe_features", `{"business_type":"fastfood","delivery":true}`),
		ev("ps1", "sale", cafeSale("pd1", "psh", 60000, "", delivery("pdo1", "pd1", 1, 10000))),
		ev("ps2", "sale", cafeSale("pd2", "psh", 50000, "", delivery("pdo2", "pd2", 2, 5000))),
		ev("ps3", "sale", cafeSale("pt1", "psh", 30000, "", cafeOrder("pto1", "pt1", "takeaway", 3, 0))),
		ev("pr1", "sale", refund),
	})
	if err != nil || len(eff.RejectedIDs) != 0 {
		t.Fatalf("push: %+v %v", eff, err)
	}
	var fee int64
	var raw *string
	if err := st.pool.QueryRow(ctx, `SELECT delivery_fee_uzs, delivery::text FROM cafe_orders WHERE id = 'pdo1'`).Scan(&fee, &raw); err != nil {
		t.Fatal(err)
	}
	if fee != 10000 || raw == nil || !strings.Contains(*raw, "Chilonzor 9") {
		t.Fatalf("stored fee=%d delivery=%v", fee, raw)
	}
	if err := st.pool.QueryRow(ctx, `SELECT delivery_fee_uzs, delivery::text FROM cafe_orders WHERE id = 'pto1'`).Scan(&fee, &raw); err != nil {
		t.Fatal(err)
	}
	if fee != 0 || raw != nil {
		t.Fatalf("takeaway fee=%d delivery=%v", fee, raw)
	}
	sh, err := st.CafeStatsForShift(ctx, "psh")
	if err != nil {
		t.Fatal(err)
	}
	if sh.Orders != 2 || sh.Delivery != 1 || sh.DeliveryFeeUZS != 10000 {
		t.Fatalf("shift stats = %+v", sh)
	}
}

func TestPostgresCafePrepTimes(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE cafe_prep_times`); err != nil {
		t.Fatal(err)
	}
	now := time.Now().UTC()
	at := func(minAgo int) string { return now.Add(-time.Duration(minAgo) * time.Minute).Format(time.RFC3339) }
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		prepEv("e1", "t1", "Gril", at(30), 1200, 900),
		prepEv("e2", "t2", "Bar", at(20), 300, 900),
		prepEv("e3", "t3", "", at(10), 480, 900),
		prepEv("e1b", "t1", "Gril", at(5), 1500, 900),
		prepEv("e1c", "t1", "Gril", at(40), 60, 900),
		ev("bad", "cafe_prep_time", `{"ticket_id":"","ready_at":"x"}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	if strings.Join(eff.RejectedIDs, ",") != "bad" || len(eff.AcceptedIDs) != 5 {
		t.Fatalf("accepted %v rejected %v", eff.AcceptedIDs, eff.RejectedIDs)
	}
	var logged int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM sync_log WHERE event_type = 'cafe_prep_time'`).Scan(&logged); err != nil || logged != 0 {
		t.Fatalf("relayed: %d %v", logged, err)
	}
	day := now.In(tashkentZone).Format("2006-01-02")
	rep, err := st.CafeReport(ctx, day, day)
	if err != nil {
		t.Fatal(err)
	}
	want := models.CafePrepStats{Count: 3, AvgSec: 760, P90Sec: 1500, Late: 1, SlowestStation: "Gril", SlowestStationAvgSec: 1500}
	if rep.Prep != want && now.In(tashkentZone).Hour() > 0 {
		t.Fatalf("prep = %+v want %+v", rep.Prep, want)
	}
}

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresCafeDeliveryStatus(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE cafe_orders, cafe_order_lines, shop_features`); err != nil {
		t.Fatal(err)
	}
	if _, err := st.pool.Exec(ctx, `DELETE FROM sales WHERE id IN ('pds1','pds2','pdt1')`); err != nil {
		t.Fatal(err)
	}
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		ev("pdss1", "sale", cafeSale("pds1", "pdsh", 60000, "", deliveryOrder("pdso1", "pds1", 1, 10000, "cod"))),
		ev("pdss2", "sale", cafeSale("pds2", "pdsh", 50000, "", deliveryOrder("pdso2", "pds2", 2, 5000, "paid"))),
		ev("pdss3", "sale", cafeSale("pdt1", "pdsh", 30000, "", cafeOrder("pdto1", "pdt1", "takeaway", 3, 0))),
		deliveryStatusEv("pde1", "pds1", "on_way", "Ali", "2026-12-28T10:00:00Z"),
		deliveryStatusEv("pde2", "pds1", "delivered", "", "2026-12-28T10:30:00Z"),
		deliveryStatusEv("pde3", "pds1", "on_way", "Vali", "2026-12-28T10:40:00Z"),
		deliveryStatusEv("pde4", "nope", "delivered", "", "2026-12-28T10:00:00Z"),
		deliveryStatusEv("pde5", "pdt1", "delivered", "", "2026-12-28T10:00:00Z"),
		deliveryStatusEv("pde6", "pds2", "on_way", "Ali", "2026-12-28T10:00:00Z"),
		deliveryStatusEv("pde7", "pds2", "cancelled", "", "2026-12-28T09:00:00Z"),
		ev("pdbad", "cafe_delivery_status", `{"sale_id":"pds1","status":"lost","updated_at":"2026-12-28T10:00:00Z"}`),
	})
	if err != nil || strings.Join(eff.RejectedIDs, ",") != "pdbad" {
		t.Fatalf("push: %+v %v", eff, err)
	}
	var status, courier string
	var delivered *time.Time
	if err := st.pool.QueryRow(ctx, `SELECT delivery_status, delivery_courier, delivered_at FROM cafe_orders WHERE id = 'pdso1'`).Scan(&status, &courier, &delivered); err != nil {
		t.Fatal(err)
	}
	if status != "delivered" || courier != "Ali" || delivered == nil || !delivered.Equal(time.Date(2026, 12, 28, 10, 30, 0, 0, time.UTC)) {
		t.Fatalf("pdso1 = %s %s %v", status, courier, delivered)
	}
	if err := st.pool.QueryRow(ctx, `SELECT delivery_status, delivery_courier, delivered_at FROM cafe_orders WHERE id = 'pdso2'`).Scan(&status, &courier, &delivered); err != nil {
		t.Fatal(err)
	}
	if status != "cancelled" || courier != "Ali" || delivered != nil {
		t.Fatalf("pdso2 = %s %s %v (cancel keeps the courier)", status, courier, delivered)
	}
	if err := st.pool.QueryRow(ctx, `SELECT delivery_status FROM cafe_orders WHERE id = 'pdto1'`).Scan(&status); err != nil || status != "" {
		t.Fatalf("takeaway status = %q %v", status, err)
	}
	// the same two events in opposite orders on two orders end in the same state (order-independent merge)
	if _, err := st.pool.Exec(ctx, `DELETE FROM sales WHERE id IN ('pds3','pds4')`); err != nil {
		t.Fatal(err)
	}
	dlv := func(id, sale string) models.OutboxEvent {
		return deliveryStatusEv(id, sale, "delivered", "Ali", "2026-12-28T10:00:00Z")
	}
	way := func(id, sale string) models.OutboxEvent {
		return deliveryStatusEv(id, sale, "on_way", "Vali", "2026-12-28T11:00:00Z")
	}
	if _, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		ev("pdss4", "sale", cafeSale("pds3", "pdsh", 1000, "", deliveryOrder("pdso3", "pds3", 4, 0, "paid"))),
		ev("pdss5", "sale", cafeSale("pds4", "pdsh", 1000, "", deliveryOrder("pdso4", "pds4", 5, 0, "paid"))),
		dlv("pdo1", "pds3"), way("pdo2", "pds3"),
		way("pdo3", "pds4"), dlv("pdo4", "pds4"),
	}); err != nil {
		t.Fatal(err)
	}
	for _, id := range []string{"pdso3", "pdso4"} {
		if err := st.pool.QueryRow(ctx, `SELECT delivery_status, delivery_courier FROM cafe_orders WHERE id = $1`, id).Scan(&status, &courier); err != nil {
			t.Fatal(err)
		}
		if status != "delivered" || courier != "Ali" {
			t.Fatalf("%s = %s %s (order-independent merge)", id, status, courier)
		}
	}
	if _, err := st.pool.Exec(ctx, `DELETE FROM cafe_orders WHERE id IN ('pdso3','pdso4')`); err != nil {
		t.Fatal(err)
	}
	// /kuryer: the cancelled order is left out, the delivered COD order's cash is handed over
	rep, err := st.CafeCourierReport(ctx, todayTashkent(), todayTashkent())
	if err != nil {
		t.Fatal(err)
	}
	if len(rep.Couriers) != 1 || rep.Couriers[0].Courier != "Ali" || rep.Delivered != 1 || rep.Open != 0 ||
		rep.FeesUZS != 10000 || rep.CODCollectedUZS != 60000 || rep.CODOutstandingUZS != 0 {
		t.Fatalf("courier report = %+v", rep)
	}
}
