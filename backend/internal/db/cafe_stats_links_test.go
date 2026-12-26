package db

import (
	"context"
	"encoding/json"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// cstRefund is a refund sale payload; of == "" leaves refund_of_sale_id out (a kassa older than the link).
func cstRefund(id, of, created string, total, profit int64, items string) string {
	i64 := func(n int64) string { return strconv.FormatInt(n, 10) }
	s := `{"id":"` + id + `","shift_id":"cst","total_uzs":` + i64(total) + `,"net_profit_uzs":` + i64(profit) +
		`,"is_refund":true,"created_at":"` + created + `","items":[` + items + `]`
	if of != "" {
		s += `,"refund_of_sale_id":"` + of + `"`
	}
	return s + "}"
}

func kitchenEv(id, order, sale, status, at string) models.OutboxEvent {
	return ev(id, "cafe_kitchen_status", `{"order_id":"`+order+`","sale_id":"`+sale+`","kitchen_status":"`+status+`","updated_at":"`+at+`"}`)
}

// cafeLinkEvents, all on 2025-02-01:
//   - crf1 (2 Lavash, 56 000) refunded in full by crf1-r (linked): not an order any more;
//   - crf2 (2 Lavash + 1 Cola, 64 000) refunded in part by crf2-r (1 Lavash, linked): counts net;
//   - crf3 (2 Cola, 16 000) refunded by crf3-r WITHOUT the link (old kassa): still counts in full.
//
// Kitchen: crf2 failed; crf3 failed then printed by a reprint, then a stale "failed" arrives late; an event for an
// unknown order is accepted and does nothing.
func cafeLinkEvents() []models.OutboxEvent { return cafeLinkEventsOn("2025-02-01") }

// cafeLinkEventsOn is cafeLinkEvents with the orders on order day `day` (timestamps unchanged).
func cafeLinkEventsOn(day string) []models.OutboxEvent {
	return []models.OutboxEvent{
		ev("lp1", "product_upsert", dishUpsert),
		ev("lp2", "product_upsert", colaUpsert),
		ev("la1", "stock_adjust", `{"id":"ladj1","product_id":"cola","delta_base":50,"reason":"initial"}`),
		ev("ls1", "sale", cstSale("crf1", day, "2025-02-01T06:00:00Z", "dine_in", "pending", 56000, 26000, 0, false,
			cstItem("crf1-i1", "dish", "Lavash", 2, 56000, 26000))),
		ev("ls2", "sale", cstSale("crf2", day, "2025-02-01T07:00:00Z", "takeaway", "pending", 64000, 30000, 0, false,
			cstItem("crf2-i1", "dish", "Lavash", 2, 56000, 26000)+","+cstItem("crf2-i2", "cola", "Cola", 1, 8000, 4000))),
		ev("ls3", "sale", cstSale("crf3", day, "2025-02-01T08:00:00Z", "delivery", "pending", 16000, 8000, 0, false,
			cstItem("crf3-i1", "cola", "Cola", 2, 16000, 8000))),
		ev("lr1", "sale", cstRefund("crf1-r", "crf1", "2025-02-01T06:30:00Z", -56000, -26000,
			cstItem("crf1-r-i1", "dish", "Lavash", 2, -56000, -26000))),
		ev("lr2", "sale", cstRefund("crf2-r", "crf2", "2025-02-01T07:30:00Z", -28000, -13000,
			cstItem("crf2-r-i1", "dish", "Lavash", 1, -28000, -13000))),
		ev("lr3", "sale", cstRefund("crf3-r", "", "2025-02-01T08:30:00Z", -16000, -8000,
			cstItem("crf3-r-i1", "cola", "Cola", 2, -16000, -8000))),
		kitchenEv("lk1", "o-crf2", "crf2", "failed", "2025-02-01T07:00:05Z"),
		kitchenEv("lk2", "o-crf3", "crf3", "failed", "2025-02-01T08:00:05Z"),
		kitchenEv("lk3", "o-crf3", "crf3", "printed", "2025-02-01T08:05:00Z"),
		kitchenEv("lk4", "o-crf3", "crf3", "failed", "2025-02-01T08:01:00Z"), // stale: older than the reprint
		kitchenEv("lk5", "o-missing", "", "failed", "2025-02-01T09:00:00Z"),
	}
}

// cafeLinkMalformed are cafe_kitchen_status payloads every store must reject.
func cafeLinkMalformed() []models.OutboxEvent {
	return []models.OutboxEvent{
		kitchenEv("lbad1", "", "crf2", "failed", "2025-02-01T09:00:00Z"),
		kitchenEv("lbad2", "o-crf2", "crf2", "burnt", "2025-02-01T09:00:00Z"),
		kitchenEv("lbad3", "o-crf2", "crf2", "failed", "yesterday"),
	}
}

func checkCafeLinkStats(t *testing.T, cs CafeStore, ctx context.Context) {
	t.Helper()
	st, err := cs.CafeStatsRange(ctx, "2025-02-01", "2025-02-01")
	if err != nil {
		t.Fatal(err)
	}
	// crf2 net 36 000 / 17 000 + crf3 16 000 / 8 000 (its unlinked refund cannot be matched).
	if st.Orders != 2 || st.RevenueUZS != 52000 || st.ProfitUZS != 25000 || st.AvgCheckUZS != 26000 {
		t.Fatalf("totals = %+v", st)
	}
	if st.DineIn != 0 || st.Takeaway != 1 || st.Delivery != 1 {
		t.Fatalf("split = %+v", st)
	}
	if st.KitchenFailed != 1 {
		t.Fatalf("kitchen_failed = %d, want 1 (crf2; crf3 was reprinted)", st.KitchenFailed)
	}
	if st.Hourly[12] != 1 || st.Hourly[13] != 1 || st.Hourly[11] != 0 {
		t.Fatalf("hourly = %v", st.Hourly)
	}
	// Cola: 1 (crf2) + 2 (crf3); Lavash: 2 - 1 refunded on crf2 (crf1 gone with its refund).
	if st.ItemsQty != 4 || len(st.TopDishes) != 2 {
		t.Fatalf("items = %d top = %+v", st.ItemsQty, st.TopDishes)
	}
	cola, dish := st.TopDishes[0], st.TopDishes[1]
	if cola.ProductID != "cola" || cola.Qty != 3 || cola.RevenueUZS != 24000 || cola.ProfitUZS != 12000 {
		t.Fatalf("cola = %+v", cola)
	}
	if dish.ProductID != "dish" || dish.Qty != 1 || dish.RevenueUZS != 28000 || dish.ProfitUZS != 13000 {
		t.Fatalf("dish = %+v", dish)
	}
}

// checkCafeLinkSummaries checks the Telegram summaries (today and the "cst" shift) of cafeLinkEventsOn(today):
// netted like the analytics (crf1 gone, crf2 at 36 000, crf3 in full).
func checkCafeLinkSummaries(t *testing.T, cs CafeStore, ctx context.Context) {
	t.Helper()
	today, err := cs.CafeStatsToday(ctx)
	if err != nil {
		t.Fatal(err)
	}
	shift, err := cs.CafeStatsForShift(ctx, "cst")
	if err != nil {
		t.Fatal(err)
	}
	for name, st := range map[string]models.CafeStats{"today": today, "shift": shift} {
		if st.Orders != 2 || st.DineIn != 0 || st.Takeaway != 1 || st.Delivery != 1 ||
			st.RevenueUZS != 52000 || st.ServiceChargeUZS != 0 || st.AvgCheckUZS() != 26000 {
			t.Fatalf("%s = %+v", name, st)
		}
	}
	if other, err := cs.CafeStatsForShift(ctx, "nope"); err != nil || other.Orders != 0 {
		t.Fatalf("other shift = %+v %v", other, err)
	}
}

func TestLocalCafeSummariesNetRefunds(t *testing.T) {
	st, err := OpenLocal(filepath.Join(t.TempDir(), "summaries.json"))
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	evs := cafeLinkEventsOn(todayTashkent())
	eff, err := st.ProcessSyncBatch(ctx, "k1", evs)
	if err != nil || len(eff.RejectedIDs) != 0 {
		t.Fatalf("push: %+v %v", eff, err)
	}
	checkCafeLinkSummaries(t, st, ctx)
}

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresCafeSummariesNetRefunds(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE cafe_orders, cafe_order_lines`); err != nil {
		t.Fatal(err)
	}
	push(t, st, ctx, "k1", cafeLinkEventsOn(todayTashkent())...)
	checkCafeLinkSummaries(t, st, ctx)
}

func countPulled(t *testing.T, events []models.PullEvent, typ string) int {
	t.Helper()
	n := 0
	for _, e := range events {
		if e.EventType == typ {
			n++
		}
	}
	return n
}

func TestLocalCafeStatsRefundLinksAndKitchenStatus(t *testing.T) {
	st, err := OpenLocal(filepath.Join(t.TempDir(), "links.json"))
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	evs := cafeLinkEvents()
	eff, err := st.ProcessSyncBatch(ctx, "k1", evs)
	if err != nil || len(eff.RejectedIDs) != 0 || len(eff.AcceptedIDs) != len(evs) {
		t.Fatalf("push: %+v %v", eff, err)
	}
	bad := cafeLinkMalformed()
	eff, err = st.ProcessSyncBatch(ctx, "k1", bad)
	if err != nil || len(eff.RejectedIDs) != len(bad) {
		t.Fatalf("malformed: %+v %v", eff, err)
	}
	checkCafeLinkStats(t, st, ctx)

	// the link is stored on the refund only
	st.mu.RLock()
	r1, s1 := st.data.Sales["crf1-r"].RefundOfSaleID, st.data.Sales["crf1"].RefundOfSaleID
	ks := st.data.Sales["crf3"].Cafe
	st.mu.RUnlock()
	if r1 != "crf1" || s1 != "" {
		t.Fatalf("refund link = %q / sale %q", r1, s1)
	}
	if ks == nil || ks.KitchenStatus != "printed" || ks.KitchenStatusAt != "2025-02-01T08:05:00Z" {
		t.Fatalf("crf3 kitchen = %+v", ks)
	}

	// relayed: the three applied kitchen events; not the stale one or the unknown order
	pulled, err := st.PullEvents(ctx, "k2", 0, 500)
	if err != nil {
		t.Fatal(err)
	}
	if n := countPulled(t, pulled.Events, "cafe_kitchen_status"); n != 3 {
		t.Fatalf("relayed kitchen events = %d, want 3", n)
	}

	// survives a reopen of the JSON file
	path := st.path
	st2, err := OpenLocal(path)
	if err != nil {
		t.Fatal(err)
	}
	checkCafeLinkStats(t, st2, ctx)
}

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresCafeStatsRefundLinksAndKitchenStatus(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE cafe_orders, cafe_order_lines`); err != nil {
		t.Fatal(err)
	}
	push(t, st, ctx, "k1", cafeLinkEvents()...)
	bad := cafeLinkMalformed()
	eff, err := st.ProcessSyncBatch(ctx, "k1", bad)
	if err != nil || len(eff.RejectedIDs) != len(bad) {
		t.Fatalf("malformed: %+v %v", eff, err)
	}
	checkCafeLinkStats(t, st, ctx)

	var r1, s1 string
	if err := st.pool.QueryRow(ctx, `SELECT
		(SELECT refund_of_sale_id FROM sales WHERE shop_id = $1 AND id = 'crf1-r'),
		(SELECT refund_of_sale_id FROM sales WHERE shop_id = $1 AND id = 'crf1')`, ShopFrom(ctx)).Scan(&r1, &s1); err != nil {
		t.Fatal(err)
	}
	if r1 != "crf1" || s1 != "" {
		t.Fatalf("refund link = %q / sale %q", r1, s1)
	}
	pulled, err := st.PullEvents(ctx, "k2", 0, 500)
	if err != nil {
		t.Fatal(err)
	}
	if n := countPulled(t, pulled.Events, "cafe_kitchen_status"); n != 3 {
		t.Fatalf("relayed kitchen events = %d, want 3", n)
	}
	// restore snapshot: a linked refund carries refund_of_sale_id, every other sale has no such key
	page, err := st.Snapshot(ctx, SectionSales, 0, "", 50)
	if err != nil {
		t.Fatal(err)
	}
	links := map[string]string{}
	for _, raw := range page.Items {
		var s models.SaleRecord
		if err := json.Unmarshal(raw, &s); err != nil {
			t.Fatal(err)
		}
		if s.RefundOfSaleID == "" && strings.Contains(string(raw), `refund_of_sale_id`) {
			t.Fatalf("snapshot key: %s", raw)
		}
		links[s.ID] = s.RefundOfSaleID
	}
	if len(links) != 6 || links["crf1-r"] != "crf1" || links["crf2-r"] != "crf2" || links["crf3-r"] != "" || links["crf1"] != "" {
		t.Fatalf("snapshot links = %v", links)
	}
	// another shop's kitchen event for the same order id changes nothing here
	other := WithShop(ctx, "shop-b")
	if _, err := st.ProcessSyncBatch(other, "kb", []models.OutboxEvent{
		kitchenEv("lk-b", "o-crf2", "crf2", "printed", "2025-02-02T00:00:00Z"),
	}); err != nil {
		t.Fatal(err)
	}
	checkCafeLinkStats(t, st, ctx)
}
