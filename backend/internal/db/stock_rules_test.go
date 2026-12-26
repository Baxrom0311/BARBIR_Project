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

func openLocalT(t *testing.T) *LocalStore {
	t.Helper()
	ls, err := OpenLocal(filepath.Join(t.TempDir(), "s.json"))
	if err != nil {
		t.Fatal(err)
	}
	return ls
}

func TestLocalIsSingleShop(t *testing.T) {
	if !openLocalT(t).SingleShop() {
		t.Fatal("LocalStore must report single-shop mode")
	}
}

func TestLocalUpsertIgnoresStockAndStockAdjustAppliesDelta(t *testing.T) {
	ctx := context.Background()
	ls := openLocalT(t)
	eff, err := ls.ProcessSyncBatch(ctx, "a", []models.OutboxEvent{
		ev("p1", "product_upsert", `{"id":"p1","name":"Cola","barcode":"111","pack_qty":6,"stock_qty":50,"min_stock_qty":5,"is_active":true,"updated_at":"U1"}`),
	})
	if err != nil || len(eff.AcceptedIDs) != 1 {
		t.Fatalf("%+v %v", eff, err)
	}
	if got := ls.data.Products["p1"].StockQty; got != 0 {
		t.Fatalf("a new product must start at 0 whatever stock_qty says, got %d", got)
	}
	eff, err = ls.ProcessSyncBatch(ctx, "a", []models.OutboxEvent{
		ev("a1", "stock_adjust", `{"id":"adj1","product_id":"p1","delta_base":30,"reason":"initial","created_by":"x","created_at":"2026-01-01T00:00:00Z"}`),
		// resolve by barcode when the id is unknown, and no clamp below zero
		ev("a2", "stock_adjust", `{"id":"adj2","product_id":"zzz","barcode":"111","delta_base":-100,"reason":"manual","created_at":"2026-01-02T00:00:00Z"}`),
		// replay under a new event id but the same payload id: no second effect
		ev("a3", "stock_adjust", `{"id":"adj1","product_id":"p1","delta_base":30}`),
		// replay of the same event id
		ev("a1", "stock_adjust", `{"id":"adj1","product_id":"p1","delta_base":30}`),
	})
	if err != nil || len(eff.AcceptedIDs) != 4 {
		t.Fatalf("%+v %v", eff, err)
	}
	p := ls.data.Products["p1"]
	if p.StockQty != -70 || p.UpdatedAt != "U1" {
		t.Fatalf("stock/updated_at: %+v", p)
	}
	if len(eff.LowStock) != 1 {
		t.Fatalf("a negative adjust below min must raise a low-stock alert: %+v", eff.LowStock)
	}
	// existing product: stock_qty in an upsert is still ignored
	if _, err := ls.ProcessSyncBatch(ctx, "a", []models.OutboxEvent{ev("p2", "product_upsert", `{"id":"p1","name":"Cola","barcode":"111","stock_qty":999,"is_active":true}`)}); err != nil {
		t.Fatal(err)
	}
	if ls.data.Products["p1"].StockQty != -70 {
		t.Fatalf("upsert changed stock: %d", ls.data.Products["p1"].StockQty)
	}
	// movements show the adjustments with the product name
	mv, _ := ls.ListMovements(ctx, 10)
	n := 0
	for _, m := range mv {
		if m.Kind == "tuzatish" {
			n++
			if m.ProductName != "Cola" || (m.QtyDelta != 30 && m.QtyDelta != -100) {
				t.Fatalf("movement: %+v", m)
			}
		}
	}
	if n != 2 {
		t.Fatalf("want 2 adjust movements: %+v", mv)
	}
	// logged for pull, once per accepted payload id
	r, _ := ls.PullEvents(ctx, "b", 0, 0)
	logged := 0
	for _, e := range r.Events {
		if e.EventType == "stock_adjust" {
			logged++
		}
	}
	if logged != 2 {
		t.Fatalf("pull log: %+v", r.Events)
	}
}

func TestLocalStockAdjustRejectsMalformed(t *testing.T) {
	ls := openLocalT(t)
	eff, err := ls.ProcessSyncBatch(context.Background(), "a", []models.OutboxEvent{
		ev("m1", "stock_adjust", `{"id":"x","delta_base":5}`),                                // no product
		ev("m2", "stock_adjust", `{"id":"x","product_id":"p1","delta_base":0}`),              // zero delta
		ev("m3", "stock_adjust", `{"id":"x","product_id":"p1"}`),                             // missing delta
		ev("m4", "stock_adjust", `{"id":"x","product_id":"p1","delta_base":1.5}`),            // non-integer
		ev("m5", "stock_adjust", `{"id":"x","product_id":"p1","delta_base":"5"}`),            // string
		ev("m6", "stock_adjust", `{"id":"x","product_id":" ","barcode":" ","delta_base":5}`), // blank product
		ev("m7", "stock_adjust", `null`),
		ev("m8", "stock_adjust", `[1]`),
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.AcceptedIDs) != 0 || len(eff.RejectedIDs) != 8 {
		t.Fatalf("accepted=%v rejected=%v", eff.AcceptedIDs, eff.RejectedIDs)
	}
}

func TestLocalWriteoffAndAuditDoNotClamp(t *testing.T) {
	ctx := context.Background()
	ls := openLocalT(t)
	if _, err := ls.ProcessSyncBatch(ctx, "a", []models.OutboxEvent{
		ev("p1", "product_upsert", `{"id":"p1","name":"Olma","barcode":"1","is_weighed":true,"pack_qty":1,"is_active":true}`),
		ev("w1", "writeoff", `{"id":"w","product_id":"p1","qty_base":300,"created_at":"x"}`),
	}); err != nil {
		t.Fatal(err)
	}
	if got := ls.data.Products["p1"].StockQty; got != -300 {
		t.Fatalf("writeoff clamped: %d", got)
	}
	if _, err := ls.ProcessSyncBatch(ctx, "a", []models.OutboxEvent{
		ev("au1", "inventory_audit", `{"id":"au","items":[{"product_id":"p1","barcode":"1","expected_qty":100,"counted_qty":0}]}`),
	}); err != nil {
		t.Fatal(err)
	}
	if got := ls.data.Products["p1"].StockQty; got != -400 {
		t.Fatalf("audit clamped: %d", got)
	}
}

func TestLocalMovementsCarryIsWeighed(t *testing.T) {
	ctx := context.Background()
	ls := openLocalT(t)
	if _, err := ls.ProcessSyncBatch(ctx, "a", []models.OutboxEvent{
		ev("p1", "product_upsert", `{"id":"p1","name":"Olma","barcode":"1","is_weighed":true,"pack_qty":1,"is_active":true}`),
		ev("p2", "product_upsert", `{"id":"p2","name":"Cola","barcode":"2","pack_qty":6,"is_active":true}`),
		ev("i1", "stock_intake", `{"id":"in1","product_id":"p1","product_name":"Olma","total_base_qty":2050,"created_at":"2026-01-01"}`),
		ev("i2", "stock_intake", `{"id":"in2","product_id":"p2","product_name":"Cola","total_base_qty":12,"created_at":"2026-01-02"}`),
		ev("a1", "stock_adjust", `{"id":"ad","product_id":"p1","delta_base":-50,"created_at":"2026-01-03"}`),
	}); err != nil {
		t.Fatal(err)
	}
	mv, _ := ls.ListMovements(ctx, 10)
	got := map[string]bool{}
	for _, m := range mv {
		got[m.ID] = m.IsWeighed
	}
	if !got["in-in1"] || got["in-in2"] || !got["ad-ad"] || len(got) != 3 {
		t.Fatalf("is_weighed: %+v", got)
	}
	raw, _ := json.Marshal(mv[0])
	if !strings.Contains(string(raw), `"is_weighed":`) {
		t.Fatalf("is_weighed must always be present in JSON: %s", raw)
	}
}

func TestLocalPullIsSizeCapped(t *testing.T) {
	ctx := context.Background()
	ls := openLocalT(t)
	big := `{"x":"` + strings.Repeat("a", 1500*1024) + `"}`
	for i := 0; i < 4; i++ {
		if _, err := ls.ProcessSyncBatch(ctx, "a", []models.OutboxEvent{ev("big"+itoa(i), "customer_debt_tx", big)}); err != nil {
			t.Fatal(err)
		}
	}
	r, err := ls.PullEvents(ctx, "b", 0, 500)
	if err != nil {
		t.Fatal(err)
	}
	if len(r.Events) != 2 || !r.More || r.NextCursor != r.Events[1].Seq {
		t.Fatalf("expected a 2-event page with more=true, got %d events more=%v", len(r.Events), r.More)
	}
	r2, _ := ls.PullEvents(ctx, "b", r.NextCursor, 500)
	if len(r2.Events) != 2 || r2.More {
		t.Fatalf("second page: %d more=%v", len(r2.Events), r2.More)
	}
	// a single oversized event is still delivered alone (never stall a client)
	ls2 := openLocalT(t)
	huge := `{"x":"` + strings.Repeat("a", 3*1024*1024) + `"}`
	_, _ = ls2.ProcessSyncBatch(ctx, "a", []models.OutboxEvent{ev("h1", "customer_debt_tx", huge), ev("h2", "customer_debt_tx", huge)})
	if r, _ := ls2.PullEvents(ctx, "b", 0, 500); len(r.Events) != 1 || !r.More {
		t.Fatalf("oversized: %d more=%v", len(r.Events), r.More)
	}
}

func TestLocalTouchDeviceThrottleAndPrune(t *testing.T) {
	ctx := context.Background()
	ls := openLocalT(t)
	if err := ls.TouchDevice(ctx, models.Device{DeviceID: "k1", KassaNo: 1}); err != nil {
		t.Fatal(err)
	}
	first := ls.data.Devices["k1"].LastSeen
	// make it look 10 s old: a second touch inside 60 s must not rewrite last_seen
	d := ls.data.Devices["k1"]
	d.LastSeen = time.Now().UTC().Add(-10 * time.Second).Format(time.RFC3339)
	ls.data.Devices["k1"] = d
	stale := d.LastSeen
	if err := ls.TouchDevice(ctx, models.Device{DeviceID: "k1"}); err != nil {
		t.Fatal(err)
	}
	if ls.data.Devices["k1"].LastSeen != stale {
		t.Fatalf("last_seen written inside the throttle window (%s -> %s, first %s)", stale, ls.data.Devices["k1"].LastSeen, first)
	}
	// a changed field is written immediately
	if err := ls.TouchDevice(ctx, models.Device{DeviceID: "k1", KassaNo: 2}); err != nil || ls.data.Devices["k1"].KassaNo != 2 {
		t.Fatalf("kassa change lost: %+v %v", ls.data.Devices["k1"], err)
	}
	// older than the window: refreshed
	d = ls.data.Devices["k1"]
	d.LastSeen = time.Now().UTC().Add(-2 * time.Minute).Format(time.RFC3339)
	ls.data.Devices["k1"] = d
	_ = ls.TouchDevice(ctx, models.Device{DeviceID: "k1"})
	if ls.data.Devices["k1"].LastSeen == d.LastSeen {
		t.Fatal("stale last_seen must be refreshed")
	}

	// cap: fill up, then one device unseen for 91 days is pruned to make room; fresh ones are not
	for i := 0; i < MaxDevicesPerShop-1; i++ {
		if err := ls.TouchDevice(ctx, models.Device{DeviceID: "x" + itoa(i)}); err != nil {
			t.Fatal(err)
		}
	}
	if err := ls.TouchDevice(ctx, models.Device{DeviceID: "new"}); err != ErrTooManyDevices {
		t.Fatalf("cap: %v", err)
	}
	old := ls.data.Devices["x3"]
	old.LastSeen = time.Now().UTC().Add(-91 * 24 * time.Hour).Format(time.RFC3339)
	ls.data.Devices["x3"] = old
	if err := ls.TouchDevice(ctx, models.Device{DeviceID: "new"}); err != nil {
		t.Fatalf("stale device must free a slot: %v", err)
	}
	if _, ok := ls.data.Devices["x3"]; ok || len(ls.data.Devices) != MaxDevicesPerShop {
		t.Fatalf("pruning: %d devices, x3 present=%v", len(ls.data.Devices), ok)
	}
	if err := ls.TouchDevice(ctx, models.Device{DeviceID: "again"}); err != ErrTooManyDevices {
		t.Fatalf("no more stale devices: %v", err)
	}
}
