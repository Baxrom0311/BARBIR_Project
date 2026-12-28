package db

import (
	"context"
	"encoding/json"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// cafeSale builds a sale payload created now; cafe == "" gives a plain shop sale.
func cafeSale(id, shift string, total int64, items, cafe string) string {
	s := `{"id":"` + id + `","shift_id":"` + shift + `","total_uzs":` + itoa(int(total)) + `,"created_at":"` + nowISO() + `","items":[` + items + `]`
	if cafe != "" {
		s += `,"cafe":` + cafe
	}
	return s + "}"
}

func cafeOrder(id, saleID, typ string, no, charge int) string {
	return `{"id":"` + id + `","sale_id":"` + saleID + `","order_no":` + itoa(no) + `,"order_day":"` + todayTashkent() +
		`","order_type":"` + typ + `","table_label":"","note":"","service_charge_uzs":` + itoa(charge) +
		`,"kitchen_status":"printed","created_at":"` + nowISO() + `","lines":[{"product_id":"dish","name":"Lavash","qty":1,"note":"piyozsiz","to_kitchen":true}]}`
}

const (
	stocklessFeatures = `{"business_type":"fastfood","sell_without_stock":true}`
	dishUpsert        = `{"id":"dish","name":"Lavash","barcode":"","sale_price":30000,"track_stock":false}`
	colaUpsert        = `{"id":"cola","name":"Cola","barcode":"478","sale_price":8000,"min_stock_qty":2}`
	dishItem          = `{"id":"i-%s","product_id":"dish","base_qty":1}`
	colaItemTpl       = `{"id":"c-%s","product_id":"cola","barcode":"478","base_qty":1}`
)

func item(tpl, id string) string { return strings.Replace(tpl, "%s", id, 1) }

func TestLocalCafeSaleStatsAndTrackStock(t *testing.T) {
	st, err := OpenLocal(filepath.Join(t.TempDir(), "c.json"))
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		ev("f0", "cafe_features", stocklessFeatures), // dishes are stockless only with this profile
		ev("p1", "product_upsert", dishUpsert),
		ev("p2", "product_upsert", colaUpsert),
		ev("a1", "stock_adjust", `{"id":"adj1","product_id":"cola","delta_base":10,"reason":"initial"}`),
		ev("s1", "sale", cafeSale("sale1", "sh1", 55000, item(dishItem, "1")+","+item(colaItemTpl, "1"), cafeOrder("o1", "sale1", "dine_in", 1, 5000))),
		ev("s2", "sale", cafeSale("sale2", "sh1", 30000, item(dishItem, "2"), cafeOrder("o2", "", "takeaway", 2, 0))),
		ev("s3", "sale", cafeSale("sale3", "sh2", 8000, item(colaItemTpl, "3"), "")), // plain shop sale
		ev("bad1", "sale", cafeSale("sale4", "sh1", 1, "", cafeOrder("o4", "sale4", "pickup", 3, 0))),
		ev("bad2", "sale", cafeSale("sale5", "sh1", 1, "", cafeOrder("o5", "sale5", "dine_in", 0, 0))),
		ev("bad3", "sale", cafeSale("sale6", "sh1", 1, "", cafeOrder("o6", "sale6", "dine_in", 1, -5))),
	})
	if err != nil {
		t.Fatal(err)
	}
	if strings.Join(eff.RejectedIDs, ",") != "bad1,bad2,bad3" {
		t.Fatalf("rejected = %v", eff.RejectedIDs)
	}
	if len(eff.AcceptedIDs) != 7 {
		t.Fatalf("accepted = %v", eff.AcceptedIDs)
	}

	// the dish never moves (and is never low stock), cola does
	if dish := st.data.Products["dish"]; dish.StockQty != 0 || dish.TracksStock() {
		t.Fatalf("dish = %+v", dish)
	}
	if cola := st.data.Products["cola"]; cola.StockQty != 8 || !cola.TracksStock() {
		t.Fatalf("cola stock = %d", cola.StockQty)
	}
	for _, p := range eff.LowStock {
		if p.ID == "dish" {
			t.Fatal("dish reported as low stock")
		}
	}
	low, _ := st.GetLowStockProducts(ctx)
	for _, p := range low {
		if p.ID == "dish" {
			t.Fatal("dish listed by /kam")
		}
	}

	// an upsert without track_stock keeps false; an explicit true switches it back
	if _, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{ev("p3", "product_upsert", `{"id":"dish","name":"Lavash XL","barcode":"","sale_price":32000}`)}); err != nil {
		t.Fatal(err)
	}
	if st.data.Products["dish"].TracksStock() {
		t.Fatal("track_stock lost on an upsert without the field")
	}

	today, _ := st.CafeStatsToday(ctx)
	if today.Orders != 2 || today.DineIn != 1 || today.Takeaway != 1 || today.ServiceChargeUZS != 5000 || today.AvgCheckUZS() != 42500 {
		t.Fatalf("today = %+v", today)
	}
	if sh, _ := st.CafeStatsForShift(ctx, "sh2"); sh.Orders != 0 {
		t.Fatalf("plain shift has cafe stats: %+v", sh)
	}
	if sh, _ := st.CafeStatsForShift(ctx, "sh1"); sh.Orders != 2 {
		t.Fatalf("sh1 = %+v", sh)
	}
	// the stored sale kept its normalized order (sale_id filled)
	if c := st.data.Sales["sale2"].Cafe; c == nil || c.SaleID != "sale2" {
		t.Fatalf("stored cafe = %+v", c)
	}
}

func TestLocalShopFeatures(t *testing.T) {
	path := filepath.Join(t.TempDir(), "f.json")
	st, err := OpenLocal(path)
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	f, _ := st.GetShopFeatures(ctx)
	if string(f.Features) != `{}` || f.UpdatedAt != "" {
		t.Fatalf("empty = %+v", f)
	}
	at := time.Now().UTC().Format(time.RFC3339)
	feat := models.OutboxEvent{ID: "f1", EventType: "cafe_features", EntityID: "cafe_features", CreatedAt: at,
		Payload: json.RawMessage(`{"business_type":"fastfood","menu_grid":true}`)}
	bad := ev("f2", "cafe_features", `{"business_type":"bar"}`)
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{feat, bad})
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.AcceptedIDs) != 1 || len(eff.RejectedIDs) != 1 {
		t.Fatalf("accepted=%v rejected=%v", eff.AcceptedIDs, eff.RejectedIDs)
	}
	reopened, err := OpenLocal(path)
	if err != nil {
		t.Fatal(err)
	}
	f, _ = reopened.GetShopFeatures(ctx)
	if models.BusinessType(f.Features) != "fastfood" || f.UpdatedAt != at {
		t.Fatalf("persisted = %s %q", f.Features, f.UpdatedAt)
	}
	// other kassas pull it
	r, _ := reopened.PullEvents(ctx, "k2", 0, 50)
	if len(r.Events) != 1 || r.Events[0].EventType != "cafe_features" {
		t.Fatalf("pull = %+v", r.Events)
	}
}

func cafeConfigEv(id, kind, key, ts, data string) models.OutboxEvent {
	return models.OutboxEvent{ID: id, EventType: "cafe_config", EntityID: kind + ":" + key, CreatedAt: ts,
		Payload: json.RawMessage(`{"kind":"` + kind + `","key":"` + key + `","updated_at":"` + ts + `","data":` + data + `}`)}
}

func TestLocalCafeConfigLastWriterWins(t *testing.T) {
	path := filepath.Join(t.TempDir(), "cfg.json")
	st, err := OpenLocal(path)
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		cafeConfigEv("c1", "menu_item", "p1", "2026-12-26T10:00:00Z", `{"tile_color":"#111111"}`),
		cafeConfigEv("c2", "menu_item", "p1", "2026-12-26T09:00:00Z", `{"tile_color":"#222222"}`), // stale
		cafeConfigEv("c3", "table", "t1", "2026-12-26T10:00:00Z", `{"label":"5"}`),
		cafeConfigEv("c4", "table", "t1", "2026-12-26T10:05:00Z", `null`),
		cafeConfigEv("bad", "wifi", "x", "2026-12-26T10:00:00Z", `null`),
		cafeConfigEv("c5", "combo", "k1", "2026-12-26T10:06:00Z",
			`{"product_id":"k1","slots":[{"name":"Ichimlik","qty":1,"default_product_id":"cola","swaps":[{"product_id":"fanta","surcharge":3000}]}]}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.AcceptedIDs) != 5 || len(eff.RejectedIDs) != 1 || eff.RejectedIDs[0] != "bad" {
		t.Fatalf("accepted=%v rejected=%v", eff.AcceptedIDs, eff.RejectedIDs)
	}
	st2, err := OpenLocal(path) // persisted
	if err != nil {
		t.Fatal(err)
	}
	m := st2.data.CafeConfig[cafeConfigKey("menu_item", "p1")]
	if !strings.Contains(string(m.Data), "#111111") {
		t.Fatalf("menu_item = %s", m.Data)
	}
	if tb := st2.data.CafeConfig[cafeConfigKey("table", "t1")]; !tb.Deleted() || !tb.UpdatedAt.Equal(time.Date(2026, 12, 26, 10, 5, 0, 0, time.UTC)) {
		t.Fatalf("table tombstone = %+v", tb)
	}
	// the stale event is accepted but not relayed
	pull, err := st2.PullEvents(ctx, "k2", 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	var ids []string
	for _, e := range pull.Events {
		ids = append(ids, e.EventID)
	}
	if cb := st2.data.CafeConfig[cafeConfigKey("combo", "k1")]; !strings.Contains(string(cb.Data), `"surcharge":3000`) {
		t.Fatalf("combo = %s", cb.Data)
	}
	if strings.Join(ids, ",") != "c1,c3,c4,c5" {
		t.Fatalf("relayed = %v", ids)
	}
}

func TestLocalShopFeaturesLastWriterWinsByUpdatedAt(t *testing.T) {
	st, err := OpenLocal(filepath.Join(t.TempDir(), "lww.json"))
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	push := func(id, payload string) {
		t.Helper()
		e := models.OutboxEvent{ID: id, EventType: "cafe_features", EntityID: "cafe_features",
			CreatedAt: time.Now().UTC().Format(time.RFC3339), Payload: json.RawMessage(payload)}
		if _, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{e}); err != nil {
			t.Fatal(err)
		}
	}
	push("n1", `{"business_type":"cafe","updated_at":"2026-12-26T10:00:00Z"}`)
	push("n2", `{"business_type":"fastfood","updated_at":"2026-12-26T09:00:00Z"}`)  // older: ignored
	push("n3", `{"business_type":"shop","updated_at":"2026-12-26T10:00:00+00:00"}`) // tie: ignored
	f, _ := st.GetShopFeatures(ctx)
	if models.BusinessType(f.Features) != "cafe" || f.UpdatedAt != "2026-12-26T10:00:00Z" {
		t.Fatalf("stale profile won: %s %q", f.Features, f.UpdatedAt)
	}
	r, _ := st.PullEvents(ctx, "k2", 0, 50)
	if len(r.Events) != 1 || r.Events[0].EventID != "n1" {
		t.Fatalf("only the winning profile is relayed: %+v", r.Events)
	}
	push("n4", `{"business_type":"fastfood","updated_at":"2026-12-26T11:00:00Z"}`) // newer
	push("n5", `{"business_type":"shop"}`)                                         // older client: accepted
	f, _ = st.GetShopFeatures(ctx)
	if models.BusinessType(f.Features) != "shop" {
		t.Fatalf("unstamped profile from an older client is accepted: %s", f.Features)
	}
}

func TestLocalCafeConfigStopListLastWriterWins(t *testing.T) {
	path := filepath.Join(t.TempDir(), "stop.json")
	st, err := OpenLocal(path)
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		cafeConfigEv("s1", "stop", "p1", "2026-12-26T10:00:00Z", `{"product_id":"p1","stop_day":"2026-12-26"}`),
		cafeConfigEv("s2", "stop", "p1", "2026-12-26T11:00:00Z", `null`),                                        // resumed
		cafeConfigEv("s3", "stop", "p1", "2026-12-26T10:30:00Z", `{"product_id":"p1","stop_day":"2026-12-26"}`), // stale
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.AcceptedIDs) != 3 || len(eff.RejectedIDs) != 0 {
		t.Fatalf("accepted=%v rejected=%v", eff.AcceptedIDs, eff.RejectedIDs)
	}
	if s := st.data.CafeConfig[cafeConfigKey("stop", "p1")]; !s.Deleted() {
		t.Fatalf("stop = %+v, want resumed (tombstone)", s)
	}
	pull, err := st.PullEvents(ctx, "k2", 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	var ids []string
	for _, e := range pull.Events {
		ids = append(ids, e.EventID)
	}
	if strings.Join(ids, ",") != "s1,s2" {
		t.Fatalf("relayed = %v (the stale stop must not be relayed)", ids)
	}
}

func TestLocalCafeDeliveryFeeStats(t *testing.T) {
	st, err := OpenLocal(filepath.Join(t.TempDir(), "d.json"))
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	delivery := func(id, saleID string, no int, fee int) string {
		o := cafeOrder(id, saleID, "delivery", no, 0)
		return strings.TrimSuffix(o, "}") + `,"delivery":{"phone":"+998 90 123 45 67","address":"Chilonzor 9","landmark":"","note":"","fee_uzs":` + itoa(fee) + `,"payment":"cod"}}`
	}
	refund := `{"id":"r1","shift_id":"sh1","total_uzs":-50000,"is_refund":true,"refund_of_sale_id":"d2","created_at":"` + nowISO() + `","items":[]}`
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		ev("f0", "cafe_features", `{"business_type":"fastfood","delivery":true}`),
		ev("s1", "sale", cafeSale("d1", "sh1", 60000, "", delivery("o1", "d1", 1, 10000))),
		ev("s2", "sale", cafeSale("d2", "sh1", 50000, "", delivery("o2", "d2", 2, 5000))),
		ev("s3", "sale", cafeSale("t1", "sh1", 30000, "", cafeOrder("o3", "t1", "takeaway", 3, 0))),
		ev("r1", "sale", refund), // d2 fully refunded: its fee is not counted
	})
	if err != nil || len(eff.RejectedIDs) != 0 {
		t.Fatalf("push: %+v %v", eff, err)
	}
	today, _ := st.CafeStatsToday(ctx)
	if today.Orders != 2 || today.Delivery != 1 || today.DeliveryFeeUZS != 10000 {
		t.Fatalf("today = %+v", today)
	}
	if c := st.data.Sales["d1"].Cafe; c == nil || c.Delivery == nil || c.Delivery.Address != "Chilonzor 9" {
		t.Fatalf("stored delivery = %+v", c)
	}
	if c := st.data.Sales["t1"].Cafe; c.Delivery != nil {
		t.Fatal("takeaway got delivery")
	}
}

func prepEv(id, ticket, station, readyAt string, prepSec, late int) models.OutboxEvent {
	return ev(id, "cafe_prep_time", `{"ticket_id":"`+ticket+`","order_ref":"o1","sale_id":"","order_no":3,"order_type":"dine_in","station":"`+
		station+`","items":2,"sent_at":"2026-12-28T06:00:00Z","ready_at":"`+readyAt+`","prep_sec":`+itoa(prepSec)+`,"late_after_sec":`+itoa(late)+`}`)
}

func TestLocalCafePrepTimes(t *testing.T) {
	path := filepath.Join(t.TempDir(), "p.json")
	st, err := OpenLocal(path)
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	now := time.Now().UTC()
	at := func(minAgo int) string { return now.Add(-time.Duration(minAgo) * time.Minute).Format(time.RFC3339) }
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		prepEv("e1", "t1", "Gril", at(30), 1200, 900),
		prepEv("e2", "t2", "Bar", at(20), 300, 900),
		prepEv("e3", "t3", "", at(10), 480, 900),
		prepEv("e1b", "t1", "Gril", at(5), 1500, 900), // undo + ready again: newer ready_at wins
		prepEv("e1c", "t1", "Gril", at(40), 60, 900),  // older replay: ignored
		ev("bad", "cafe_prep_time", `{"ticket_id":"","ready_at":"x"}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	if strings.Join(eff.RejectedIDs, ",") != "bad" || len(eff.AcceptedIDs) != 5 {
		t.Fatalf("accepted %v rejected %v", eff.AcceptedIDs, eff.RejectedIDs)
	}
	pull, err := st.PullEvents(ctx, "k2", 0, 50)
	if err != nil {
		t.Fatal(err)
	}
	for _, e := range pull.Events {
		if e.EventType == "cafe_prep_time" {
			t.Fatal("prep times are not relayed to other devices")
		}
	}
	day := now.In(tashkentZone).Format("2006-01-02")
	check := func(s CafeReportStore) {
		t.Helper()
		rep, err := s.CafeReport(ctx, day, day)
		if err != nil {
			t.Fatal(err)
		}
		// t1 = 1500 (replaced), t2 = 300, t3 = 480
		want := models.CafePrepStats{Count: 3, AvgSec: 760, P90Sec: 1500, Late: 1, SlowestStation: "Gril", SlowestStationAvgSec: 1500}
		if rep.Prep != want && now.In(tashkentZone).Hour() > 0 { // just after midnight some rows fall on yesterday
			t.Fatalf("prep = %+v want %+v", rep.Prep, want)
		}
	}
	check(st)
	st.Close()
	reopened, err := OpenLocal(path)
	if err != nil {
		t.Fatal(err)
	}
	check(reopened) // persisted in the JSON file
}

func TestLocalCafeConfigCourierLastWriterWins(t *testing.T) {
	st, err := OpenLocal(filepath.Join(t.TempDir(), "couriers.json"))
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		cafeConfigEv("a1", "courier", "ali", "2026-12-28T10:00:00Z", `{"name":"Ali","sort_order":0}`),
		cafeConfigEv("a2", "courier", "ali", "2026-12-28T10:05:00Z", `null`),
		cafeConfigEv("a3", "courier", "ali", "2026-12-28T10:01:00Z", `{"name":"Ali","sort_order":0}`), // stale
		cafeConfigEv("v1", "courier", "vali", "2026-12-28T10:00:00Z", `{"name":"Vali","sort_order":1}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.AcceptedIDs) != 4 || len(eff.RejectedIDs) != 0 {
		t.Fatalf("accepted=%v rejected=%v", eff.AcceptedIDs, eff.RejectedIDs)
	}
	if c := st.data.CafeConfig[cafeConfigKey("courier", "ali")]; !c.Deleted() {
		t.Fatalf("ali should stay removed: %+v", c)
	}
	pull, err := st.PullEvents(ctx, "k2", 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	var ids []string
	for _, e := range pull.Events {
		ids = append(ids, e.EventID)
	}
	if strings.Join(ids, ",") != "a1,a2,v1" {
		t.Fatalf("relayed = %v", ids)
	}
}

// Two servers (or one server receiving pushes from two kassas) get the same status events in opposite orders and
// end in the same state: delivered beats a newer on_way from a kassa with a fast clock.
func TestLocalCafeDeliveryStatusOrderIndependent(t *testing.T) {
	ctx := context.Background()
	delivered := func(id string) models.OutboxEvent {
		return deliveryStatusEv(id, "d1", "delivered", "Ali", "2026-12-28T10:00:00Z")
	}
	onWay := func(id string) models.OutboxEvent {
		return deliveryStatusEv(id, "d1", "on_way", "Vali", "2026-12-28T11:00:00Z")
	}
	sale := ev("s1", "sale", cafeSale("d1", "sh1", 60000, "", deliveryOrder("o1", "d1", 1, 10000, "cod")))
	var got []models.CafeOrder
	for _, order := range [][]models.OutboxEvent{{sale, delivered("e1"), onWay("e2")}, {sale, onWay("e2"), delivered("e1")}} {
		st, err := OpenLocal(filepath.Join(t.TempDir(), "o.json"))
		if err != nil {
			t.Fatal(err)
		}
		if _, err := st.ProcessSyncBatch(ctx, "k1", order); err != nil {
			t.Fatal(err)
		}
		got = append(got, *st.data.Sales["d1"].Cafe)
	}
	for i, c := range got {
		if c.DeliveryStatus != "delivered" || c.DeliveryCourier != "Ali" || c.DeliveredAt != "2026-12-28T10:00:00Z" {
			t.Fatalf("order %d: %+v", i, c)
		}
	}
}

// deliveryOrder is a delivery cafe order payload (fee, payment cod|paid).
func deliveryOrder(id, saleID string, no, fee int, payment string) string {
	o := cafeOrder(id, saleID, "delivery", no, 0)
	return strings.TrimSuffix(o, "}") + `,"delivery":{"phone":"+998 90 123 45 67","address":"Chilonzor 9","landmark":"","note":"","fee_uzs":` +
		itoa(fee) + `,"payment":"` + payment + `"}}`
}

func deliveryStatusEv(id, saleID, status, courier, ts string) models.OutboxEvent {
	return ev(id, "cafe_delivery_status", `{"sale_id":"`+saleID+`","order_id":"","status":"`+status+`","courier":"`+courier+`","updated_at":"`+ts+`"}`)
}

func TestLocalCafeDeliveryStatus(t *testing.T) {
	path := filepath.Join(t.TempDir(), "ds.json")
	st, err := OpenLocal(path)
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	// a sale payload that tries to carry a status: cleared (status comes from events only)
	sneaky := strings.TrimSuffix(deliveryOrder("o2", "d2", 2, 5000, "paid"), "}") + `,"delivery_status":"delivered"}`
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		ev("s1", "sale", cafeSale("d1", "sh1", 60000, "", deliveryOrder("o1", "d1", 1, 10000, "cod"))),
		ev("s2", "sale", cafeSale("d2", "sh1", 50000, "", sneaky)),
		ev("s3", "sale", cafeSale("t1", "sh1", 30000, "", cafeOrder("o3", "t1", "takeaway", 3, 0))),
		deliveryStatusEv("e1", "d1", "on_way", "Ali", "2026-12-28T10:00:00Z"),
		deliveryStatusEv("e2", "d1", "delivered", "Ali", "2026-12-28T10:30:00Z"),
		deliveryStatusEv("e3", "d1", "on_way", "Vali", "2026-12-28T10:40:00Z"),  // delivered only yields to cancelled
		deliveryStatusEv("e4", "nope", "delivered", "", "2026-12-28T10:00:00Z"), // unknown order
		deliveryStatusEv("e5", "t1", "delivered", "", "2026-12-28T10:00:00Z"),   // not a delivery
		deliveryStatusEv("e6", "d2", "cancelled", "", "2026-12-28T09:00:00Z"),
		ev("bad", "cafe_delivery_status", `{"sale_id":"d1","status":"lost","updated_at":"2026-12-28T10:00:00Z"}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	if strings.Join(eff.RejectedIDs, ",") != "bad" || len(eff.AcceptedIDs) != 9 {
		t.Fatalf("accepted=%v rejected=%v", eff.AcceptedIDs, eff.RejectedIDs)
	}
	st2, err := OpenLocal(path) // persisted
	if err != nil {
		t.Fatal(err)
	}
	c := st2.data.Sales["d1"].Cafe
	if c.DeliveryStatus != "delivered" || c.DeliveryCourier != "Ali" || c.DeliveredAt != "2026-12-28T10:30:00Z" {
		t.Fatalf("d1 = %+v", c)
	}
	if c := st2.data.Sales["d2"].Cafe; c.DeliveryStatus != "cancelled" || c.DeliveredAt != "" {
		t.Fatalf("d2 = %+v", c)
	}
	if c := st2.data.Sales["t1"].Cafe; c.DeliveryStatus != "" {
		t.Fatalf("takeaway got a delivery status: %+v", c)
	}
	pull, err := st2.PullEvents(ctx, "k2", 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	var ids []string
	for _, e := range pull.Events {
		ids = append(ids, e.EventID)
	}
	if strings.Join(ids, ",") != "s1,s2,s3,e1,e2,e6" {
		t.Fatalf("relayed = %v (losing / unknown statuses are not relayed)", ids)
	}
}
