package db

import (
	"encoding/json"
	"errors"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func TestPostgresStockAdjustAndNoClamp(t *testing.T) {
	st, ctx := pgTestStore(t)
	a := WithShop(ctx, "shop-a")
	eff, err := st.ProcessSyncBatch(a, "k1", []models.OutboxEvent{
		// stock_qty in an upsert is ignored on insert...
		ev("p1", "product_upsert", `{"id":"p1","name":"Olma","barcode":"111","is_weighed":true,"pack_qty":1,"stock_qty":5000,"min_stock_qty":500,"is_active":true,"created_at":"x","updated_at":"U1"}`),
	})
	if err != nil || len(eff.AcceptedIDs) != 1 {
		t.Fatalf("%+v %v", eff, err)
	}
	stock := func() (int64, string) {
		var s int64
		var u string
		if err := st.pool.QueryRow(ctx, `SELECT stock_qty, updated_at FROM products WHERE shop_id='shop-a' AND id='p1'`).Scan(&s, &u); err != nil {
			t.Fatal(err)
		}
		return s, u
	}
	if s, _ := stock(); s != 0 {
		t.Fatalf("new product must start at 0, got %d", s)
	}
	eff, err = st.ProcessSyncBatch(a, "k1", []models.OutboxEvent{
		ev("a1", "stock_adjust", `{"id":"adj1","product_id":"p1","delta_base":1000,"reason":"initial","created_by":"owner","created_at":"2026-01-01T00:00:00Z"}`),
		ev("a2", "stock_adjust", `{"id":"adj2","product_id":"nope","barcode":"111","delta_base":-1600,"reason":"manual","created_at":"2026-01-02T00:00:00Z"}`),
		ev("a3", "stock_adjust", `{"id":"adj1","product_id":"p1","delta_base":1000}`), // same payload id, new event id
		ev("a1", "stock_adjust", `{"id":"adj1","product_id":"p1","delta_base":1000}`), // same event id
		ev("bad1", "stock_adjust", `{"id":"b","delta_base":5}`),
		ev("bad2", "stock_adjust", `{"id":"b","product_id":"p1","delta_base":0}`),
		ev("bad3", "stock_adjust", `{"id":"b","product_id":"p1","delta_base":2.5}`),
		ev("bad4", "stock_adjust", `{"id":"b","product_id":"p1","delta_base":-9223372036854775807}`), // overflows stock_qty: data error, rolled back alone
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.AcceptedIDs) != 4 || len(eff.RejectedIDs) != 4 {
		t.Fatalf("accepted=%v rejected=%v", eff.AcceptedIDs, eff.RejectedIDs)
	}
	if s, u := stock(); s != -600 || u != "U1" {
		t.Fatalf("stock=%d updated_at=%q (no clamp, no updated_at bump)", s, u)
	}
	if len(eff.LowStock) != 1 || !eff.LowStock[0].IsWeighed {
		t.Fatalf("low stock effect: %+v", eff.LowStock)
	}
	// upsert of the EXISTING product never touches stock
	if _, err := st.ProcessSyncBatch(a, "k1", []models.OutboxEvent{ev("p2", "product_upsert", `{"id":"p1","name":"Olma","barcode":"111","stock_qty":777,"is_active":true,"updated_at":"U2"}`)}); err != nil {
		t.Fatal(err)
	}
	if s, _ := stock(); s != -600 {
		t.Fatalf("upsert changed stock: %d", s)
	}
	// writeoff and audit go below zero too
	if _, err := st.ProcessSyncBatch(a, "k1", []models.OutboxEvent{
		ev("w1", "writeoff", `{"id":"w1","product_id":"p1","qty_base":400,"created_at":"x"}`),
		ev("au1", "inventory_audit", `{"id":"au1","created_at":"x","items":[{"product_id":"p1","barcode":"111","expected_qty":100,"counted_qty":0}]}`),
	}); err != nil {
		t.Fatal(err)
	}
	if s, _ := stock(); s != -1100 {
		t.Fatalf("writeoff/audit clamped: %d", s)
	}
	// movements: adjustments visible, is_weighed from the product, JSON key always present
	mv, err := st.ListMovements(a, 50)
	if err != nil {
		t.Fatal(err)
	}
	adj, weighed := 0, 0
	for _, m := range mv {
		if m.Kind == "tuzatish" {
			adj++
			if m.ProductName != "Olma" || (m.QtyDelta != 1000 && m.QtyDelta != -1600) || !m.IsWeighed {
				t.Fatalf("adjust movement: %+v", m)
			}
		}
		if m.Kind == "inventar" && m.IsWeighed {
			t.Fatalf("inventar rows are never weighed: %+v", m)
		}
		if m.IsWeighed {
			weighed++
		}
	}
	if adj != 2 || weighed != 3 { // 2 adjustments + the writeoff
		t.Fatalf("movements: adj=%d weighed=%d %+v", adj, weighed, mv)
	}
	if raw, _ := json.Marshal(mv[0]); !strings.Contains(string(raw), `"is_weighed":`) {
		t.Fatalf("json: %s", raw)
	}
	// the sync log carries the accepted adjustments (once each) for the other kassas
	r, _ := st.PullEvents(a, "k2", 0, 0)
	n := 0
	for _, e := range r.Events {
		if e.EventType == "stock_adjust" {
			n++
		}
	}
	if n != 2 {
		t.Fatalf("pull log has %d stock_adjust events: %+v", n, r.Events)
	}
	// another shop never sees them
	if mv, _ := st.ListMovements(WithShop(ctx, "shop-b"), 50); len(mv) != 0 {
		t.Fatalf("shop-b movements: %+v", mv)
	}
}

func TestPostgresPullIsSizeCapped(t *testing.T) {
	st, ctx := pgTestStore(t)
	a := WithShop(ctx, "shop-a")
	big := `{"x":"` + strings.Repeat("a", 1500*1024) + `"}`
	for i := 0; i < 4; i++ {
		if _, err := st.ProcessSyncBatch(a, "k1", []models.OutboxEvent{ev("big"+itoa(i), "customer_debt_tx", big)}); err != nil {
			t.Fatal(err)
		}
	}
	r, err := st.PullEvents(a, "k2", 0, 500)
	if err != nil {
		t.Fatal(err)
	}
	if len(r.Events) != 2 || !r.More || r.NextCursor != r.Events[1].Seq {
		t.Fatalf("expected 2 events with more=true, got %d more=%v", len(r.Events), r.More)
	}
	r2, _ := st.PullEvents(a, "k2", r.NextCursor, 500)
	if len(r2.Events) != 2 || r2.More {
		t.Fatalf("page 2: %d more=%v", len(r2.Events), r2.More)
	}
}

func TestPostgresPushLockIsBounded(t *testing.T) {
	st, ctx := pgTestStore(t)
	a := WithShop(ctx, "shop-a")
	old := lockWait
	lockWait = 300 * time.Millisecond
	defer func() { lockWait = old }()

	holder, err := st.pool.Begin(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := holder.Exec(ctx, `SELECT pg_advisory_xact_lock(hashtext('sync_log:' || $1))`, "shop-a"); err != nil {
		t.Fatal(err)
	}
	start := time.Now()
	_, err = st.ProcessSyncBatch(a, "k1", []models.OutboxEvent{ev("e1", "customer_debt_tx", `{}`)})
	if !errors.Is(err, ErrBusy) {
		t.Fatalf("want ErrBusy, got %v", err)
	}
	if d := time.Since(start); d > 3*time.Second {
		t.Fatalf("lock wait not bounded: %s", d)
	}
	// another shop is not blocked
	if _, err := st.ProcessSyncBatch(WithShop(ctx, "shop-b"), "k1", []models.OutboxEvent{ev("e1", "customer_debt_tx", `{}`)}); err != nil {
		t.Fatalf("other shop: %v", err)
	}
	_ = holder.Rollback(ctx)
	// and the connection of the failed push went back to the pool in a healthy state
	if eff, err := st.ProcessSyncBatch(a, "k1", []models.OutboxEvent{ev("e1", "customer_debt_tx", `{}`)}); err != nil || len(eff.AcceptedIDs) != 1 {
		t.Fatalf("after release: %+v %v", eff, err)
	}
}

func TestPostgresDevicePruneAndThrottle(t *testing.T) {
	st, ctx := pgTestStore(t)
	a := WithShop(ctx, "shop-a")
	for i := 0; i < MaxDevicesPerShop; i++ {
		if err := st.TouchDevice(a, models.Device{DeviceID: "d" + itoa(i)}); err != nil {
			t.Fatal(err)
		}
	}
	if err := st.TouchDevice(a, models.Device{DeviceID: "new"}); err != ErrTooManyDevices {
		t.Fatalf("cap: %v", err)
	}
	// two devices vanished 91 days ago, one only 30 days ago
	if _, err := st.pool.Exec(ctx, `UPDATE devices SET last_seen = NOW() - INTERVAL '91 days' WHERE shop_id='shop-a' AND device_id IN ('d1','d2')`); err != nil {
		t.Fatal(err)
	}
	if _, err := st.pool.Exec(ctx, `UPDATE devices SET last_seen = NOW() - INTERVAL '30 days' WHERE shop_id='shop-a' AND device_id = 'd3'`); err != nil {
		t.Fatal(err)
	}
	if err := st.TouchDevice(a, models.Device{DeviceID: "new"}); err != nil {
		t.Fatalf("pruning must free a slot: %v", err)
	}
	ds, _ := st.ListDevices(a)
	have := map[string]bool{}
	for _, d := range ds {
		have[d.DeviceID] = true
	}
	if have["d1"] || have["d2"] || !have["d3"] || !have["new"] || len(ds) != MaxDevicesPerShop-1 {
		t.Fatalf("devices after prune: %d %v", len(ds), have)
	}
	// another shop is untouched by the prune
	if err := st.TouchDevice(WithShop(ctx, "shop-b"), models.Device{DeviceID: "d1"}); err != nil {
		t.Fatal(err)
	}
	// with the cap full of fresh devices a newcomer is still refused (409 rule)
	for i := 0; ; i++ {
		if err := st.TouchDevice(a, models.Device{DeviceID: "f" + itoa(i)}); err != nil {
			if err != ErrTooManyDevices {
				t.Fatal(err)
			}
			break
		}
	}

	// last_seen throttle: a touch inside 60 s changes nothing, after 60 s it does, a changed field is immediate
	lastSeen := func(id string) time.Time {
		var ts time.Time
		if err := st.pool.QueryRow(ctx, `SELECT last_seen FROM devices WHERE shop_id='shop-a' AND device_id=$1`, id).Scan(&ts); err != nil {
			t.Fatal(err)
		}
		return ts
	}
	if _, err := st.pool.Exec(ctx, `UPDATE devices SET last_seen = NOW() - INTERVAL '10 seconds' WHERE shop_id='shop-a' AND device_id='d5'`); err != nil {
		t.Fatal(err)
	}
	before := lastSeen("d5")
	if err := st.TouchDevice(a, models.Device{DeviceID: "d5"}); err != nil {
		t.Fatal(err)
	}
	if got := lastSeen("d5"); !got.Equal(before) {
		t.Fatalf("last_seen written inside the throttle window: %s -> %s", before, got)
	}
	if err := st.TouchDevice(a, models.Device{DeviceID: "d5", KassaNo: 4, AppVersion: "2.0"}); err != nil {
		t.Fatal(err)
	}
	ds, _ = st.ListDevices(a)
	for _, d := range ds {
		if d.DeviceID == "d5" && (d.KassaNo != 4 || d.AppVersion != "2.0") {
			t.Fatalf("field change lost: %+v", d)
		}
	}
	if _, err := st.pool.Exec(ctx, `UPDATE devices SET last_seen = NOW() - INTERVAL '2 minutes' WHERE shop_id='shop-a' AND device_id='d6'`); err != nil {
		t.Fatal(err)
	}
	before = lastSeen("d6")
	if err := st.TouchDevice(a, models.Device{DeviceID: "d6"}); err != nil {
		t.Fatal(err)
	}
	if got := lastSeen("d6"); !got.After(before) {
		t.Fatalf("stale last_seen must be refreshed: %s -> %s", before, got)
	}
}
