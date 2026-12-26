package db

import (
	"context"
	"path/filepath"
	"sync"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func TestLocalPullIncludeSelf(t *testing.T) {
	ctx := context.Background()
	ls, err := OpenLocal(filepath.Join(t.TempDir(), "s.json"))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := ls.ProcessSyncBatch(ctx, "a", []models.OutboxEvent{ev("e1", "customer_debt_tx", `{"x":1}`), ev("e2", "supplier_tx", `{}`)}); err != nil {
		t.Fatal(err)
	}
	if _, err := ls.ProcessSyncBatch(ctx, "b", []models.OutboxEvent{ev("e3", "customer_debt_tx", `{"x":2}`)}); err != nil {
		t.Fatal(err)
	}
	def, err := ls.PullEvents(ctx, "a", 0, 0)
	if err != nil || len(def.Events) != 1 {
		t.Fatalf("default excludes own events: %+v %v", def, err)
	}
	self, err := ls.PullEventsOpts(ctx, "a", 0, 0, true)
	if err != nil || len(self.Events) != 3 || self.NextCursor != 3 {
		t.Fatalf("include_self returns every event: %+v %v", self, err)
	}
}

func heartbeatTestStore(t *testing.T) (*Store, context.Context) {
	t.Helper()
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE device_heartbeats, devices`); err != nil {
		t.Fatal(err)
	}
	return st, ctx
}

func TestPostgresPullIncludeSelf(t *testing.T) {
	st, ctx := heartbeatTestStore(t)
	if _, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{ev("e1", "customer_debt_tx", `{"x":1}`), ev("e2", "supplier_tx", `{}`)}); err != nil {
		t.Fatal(err)
	}
	if _, err := st.ProcessSyncBatch(ctx, "k2", []models.OutboxEvent{ev("e3", "customer_debt_tx", `{"x":2}`)}); err != nil {
		t.Fatal(err)
	}
	def, err := st.PullEvents(ctx, "k1", 0, 0)
	if err != nil || len(def.Events) != 1 || def.Events[0].DeviceID != "k2" {
		t.Fatalf("default excludes own events: %+v %v", def, err)
	}
	self, err := st.PullEventsOpts(ctx, "k1", 0, 0, true)
	if err != nil || len(self.Events) != 3 {
		t.Fatalf("include_self returns every event: %+v %v", self, err)
	}
	if page, err := st.PullEventsOpts(ctx, "k1", 0, 2, true); err != nil || len(page.Events) != 2 || !page.More {
		t.Fatalf("include_self paging: %+v %v", page, err)
	}
}

func TestPostgresHeartbeatStoredAndListedWithDevices(t *testing.T) {
	st, ctx := heartbeatTestStore(t)
	if err := st.TouchDevice(ctx, models.Device{DeviceID: "k1", KassaNo: 1}); err != nil {
		t.Fatal(err)
	}
	if err := st.TouchDevice(ctx, models.Device{DeviceID: "k2", KassaNo: 2}); err != nil {
		t.Fatal(err)
	}
	notOK := false
	if err := st.SaveHeartbeat(ctx, "k1", models.DeviceHeartbeat{Version: "1.0.0", Pending: 3, Failed: 1, LastBackupAt: "2026-12-26T01:00:00Z", QuickCheckOK: &notOK, KassaNo: 1}); err != nil {
		t.Fatal(err)
	}
	// a second beat overwrites; quick_check_ok not reported = NULL
	if err := st.SaveHeartbeat(ctx, "k1", models.DeviceHeartbeat{Version: "1.0.1", Pending: 0, Failed: 0, KassaNo: 1}); err != nil {
		t.Fatal(err)
	}
	list, err := st.ListDevices(ctx)
	if err != nil || len(list) != 2 {
		t.Fatalf("devices: %+v %v", list, err)
	}
	k1, k2 := list[0], list[1]
	if k1.DeviceID != "k1" || k1.Heartbeat == nil || k1.Heartbeat.Version != "1.0.1" || k1.Heartbeat.Pending != 0 ||
		k1.Heartbeat.QuickCheckOK != nil || k1.Heartbeat.LastSeen == "" {
		t.Fatalf("k1 heartbeat: %+v", k1.Heartbeat)
	}
	if k2.Heartbeat != nil {
		t.Fatalf("k2 never sent a heartbeat: %+v", k2.Heartbeat)
	}
	m, err := st.ListHeartbeats(ctx)
	if err != nil || len(m) != 1 || m["k1"].Version != "1.0.1" {
		t.Fatalf("list heartbeats: %+v %v", m, err)
	}
	if _, err := time.Parse(time.RFC3339, m["k1"].LastSeen); err != nil {
		t.Fatalf("last_seen format: %v", err)
	}
	// another shop sees nothing
	if other, _ := st.ListHeartbeats(WithShop(ctx, "shop-b")); len(other) != 0 {
		t.Fatalf("heartbeats leaked across shops: %+v", other)
	}
}

func TestPostgresAssignKassaNo(t *testing.T) {
	st, ctx := heartbeatTestStore(t)
	assign := func(c context.Context, dev string, pref int) models.KassaAssign {
		t.Helper()
		r, err := st.AssignKassaNo(c, dev, pref)
		if err != nil {
			t.Fatal(err)
		}
		return r
	}
	if r := assign(ctx, "d1", 0); r.KassaNo != 1 || r.Conflict {
		t.Fatalf("first device: %+v", r)
	}
	if r := assign(ctx, "d1", 0); r.KassaNo != 1 || r.Conflict {
		t.Fatalf("idempotent: %+v", r)
	}
	if r := assign(ctx, "d2", 0); r.KassaNo != 2 {
		t.Fatalf("second device: %+v", r)
	}
	// the device's own preferred number is never rejected: d2 moves to 5, a free number
	if r := assign(ctx, "d2", 5); r.KassaNo != 5 || r.Conflict {
		t.Fatalf("preferred free number: %+v", r)
	}
	// lowest free (2 was released by d2)
	if r := assign(ctx, "d3", 0); r.KassaNo != 2 {
		t.Fatalf("lowest free: %+v", r)
	}
	// d4 insists on 1, which d1 owns: accepted but reported
	r := assign(ctx, "d4", 1)
	if r.KassaNo != 1 || !r.Conflict || r.Suggested != 3 {
		t.Fatalf("conflict: %+v", r)
	}
	var stored int
	if err := st.pool.QueryRow(ctx, `SELECT kassa_no FROM devices WHERE shop_id = $1 AND device_id = 'd4'`, DefaultShop).Scan(&stored); err != nil || stored != 1 {
		t.Fatalf("stored kassa_no=%d err=%v", stored, err)
	}
	// out of range preferred is ignored, never an error
	if r := assign(ctx, "d1", 5000); r.KassaNo != 1 {
		t.Fatalf("out-of-range preferred: %+v", r)
	}
	// numbers are per shop
	if r := assign(WithShop(ctx, "shop-b"), "d1", 0); r.KassaNo != 1 || r.Conflict {
		t.Fatalf("other shop: %+v", r)
	}
}

func TestPostgresAssignKassaNoConcurrentDevicesGetDistinctNumbers(t *testing.T) {
	st, ctx := heartbeatTestStore(t)
	const n = 6
	got := make([]int, n)
	var wg sync.WaitGroup
	for i := 0; i < n; i++ {
		wg.Add(1)
		go func(i int) {
			defer wg.Done()
			r, err := st.AssignKassaNo(ctx, "dev-"+itoa(i), 0)
			if err != nil {
				t.Error(err)
				return
			}
			got[i] = r.KassaNo
		}(i)
	}
	wg.Wait()
	seen := map[int]bool{}
	for _, v := range got {
		if v < 1 || v > n || seen[v] {
			t.Fatalf("numbers must be distinct 1..%d: %v", n, got)
		}
		seen[v] = true
	}
}

func TestPostgresTodayReportExactFigures(t *testing.T) {
	st, ctx := heartbeatTestStore(t)
	sale := func(id, created string, kassa int, total, cash, card, debt, profit int64, refund bool, items string) models.OutboxEvent {
		r := "false"
		if refund {
			r = "true"
		}
		return ev("ev-"+id, "sale", `{"id":"`+id+`","kassa_no":`+itoa(kassa)+`,"total_uzs":`+i64(total)+`,"cash_uzs":`+i64(cash)+
			`,"card_uzs":`+i64(card)+`,"debt_uzs":`+i64(debt)+`,"net_profit_uzs":`+i64(profit)+`,"is_refund":`+r+
			`,"created_at":"`+created+`","items":[`+items+`]}`)
	}
	item := func(id string, cost int64) string {
		return `{"id":"` + id + `","product_id":"p1","barcode":"111","base_qty":2,"unit_price":5000,"unit_cost":` + i64(cost) + `}`
	}
	if _, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		sale("s1", "2026-12-26T06:00:00Z", 1, 10000, 6000, 4000, 0, 3000, false, item("i1", 500)),
		sale("s2", "2026-12-26T07:00:00Z", 1, 5000, 0, 0, 5000, 1000, false, item("i2", 0)),
		sale("s3", "2026-12-26T08:00:00Z", 2, 2000, 2000, 0, 0, 500, false, item("i3", 700)),
		sale("r1", "2026-12-26T09:00:00Z", 1, -2000, -2000, 0, 0, -500, true, ""),
		// Tashkent midnight (UTC+5) is 19:00 UTC: the first and the last instant of the day are inside ...
		sale("edge-start", "2026-12-25T19:00:00Z", 1, 1000, 1000, 0, 0, 0, false, ""),
		sale("edge-end", "2026-12-26T18:59:59Z", 2, 100, 100, 0, 0, 0, false, ""),
		// ... one second before / at the next midnight is outside.
		sale("before", "2026-12-25T18:59:59Z", 1, 9999, 9999, 0, 0, 0, false, ""),
		sale("after", "2026-12-26T19:00:00Z", 1, 777, 777, 0, 0, 0, false, ""),
	}); err != nil {
		t.Fatal(err)
	}
	now := time.Date(2026, 12, 26, 10, 0, 0, 0, time.UTC)
	rep, err := st.TodayReport(ctx, now)
	if err != nil {
		t.Fatal(err)
	}
	if rep.Date != "2026-12-26" || rep.Timezone != "Asia/Tashkent" {
		t.Fatalf("day: %+v", rep)
	}
	if rep.SalesTotal != 18100 || rep.Receipts != 5 || rep.Refunds != 2000 || rep.RefundCount != 1 || rep.NetTotal != 16100 ||
		rep.Profit != 4000 || rep.CostMissingLines != 1 ||
		rep.CashTotal != 7100 || rep.CardTotal != 4000 || rep.NasiyaTotal != 5000 {
		t.Fatalf("totals: %+v", rep)
	}
	if rep.CashTotal+rep.CardTotal+rep.NasiyaTotal != rep.NetTotal {
		t.Fatalf("payment split must add up to the net total: %+v", rep)
	}
	if len(rep.ByKassa) != 2 {
		t.Fatalf("by_kassa: %+v", rep.ByKassa)
	}
	k1, k2 := rep.ByKassa[0], rep.ByKassa[1]
	if k1 != (models.KassaDayReport{KassaNo: 1, Receipts: 3, SalesTotal: 16000, Refunds: 2000, Profit: 3500, CashTotal: 5000, CardTotal: 4000, NasiyaTotal: 5000}) {
		t.Fatalf("kassa 1: %+v", k1)
	}
	if k2 != (models.KassaDayReport{KassaNo: 2, Receipts: 2, SalesTotal: 2100, Profit: 500, CashTotal: 2100}) {
		t.Fatalf("kassa 2: %+v", k2)
	}

	// another shop (and an empty day) gives zeros and an empty, non-null by_kassa
	empty, err := st.TodayReport(WithShop(ctx, "shop-b"), now)
	if err != nil || empty.Receipts != 0 || empty.SalesTotal != 0 || empty.ByKassa == nil || len(empty.ByKassa) != 0 {
		t.Fatalf("empty shop: %+v %v", empty, err)
	}
}

func i64(n int64) string { return itoa(int(n)) }
