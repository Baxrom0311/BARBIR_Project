package db

import (
	"context"
	"fmt"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// cafeReportEvents: cafeStatsEvents plus a full refund of cst2 (a cancellation), a partial refund of cst1 (its Cola),
// Lavash defined as a combo and stopped on 2025-01-15, a cafe profile with the stop-list on, and loyalty entries
// around the Tashkent midnight of 2025-01-15.
func cafeReportEvents() []models.OutboxEvent {
	linked := func(id, of, created string, total, profit int64, items string) string {
		s := cstSale(id, "", created, "", "", total, profit, 0, true, items)
		return strings.TrimSuffix(s, "}") + `,"refund_of_sale_id":"` + of + `"}`
	}
	evs := cafeStatsEvents()
	return append(evs,
		ev("cf1", "cafe_features", `{"business_type":"cafe","stop_list":true}`),
		ev("cr1", "sale", linked("cst2r", "cst2", "2025-01-15T09:10:00Z", -28000, -13000, cstItem("cst-r1", "dish", "Lavash", 1, -28000, -13000))),
		ev("cr2", "sale", linked("cst1r", "cst1", "2025-01-16T05:00:00Z", -8000, -4000, cstItem("cst-r2", "cola", "Cola", 1, -8000, -4000))),
		cafeConfigEv("cc1", "combo", "dish", "2025-01-01T00:00:00Z", `{"product_id":"dish","slots":[]}`),
		cafeConfigEv("cc2", "stop", "dish", "2025-01-15T06:00:00Z", `{"product_id":"dish","stop_day":"2025-01-15"}`),
		loyaltyEv("cl1", "l1", loyaltyPhone, models.LoyaltyKindEarn, "cst1", 5000, "2025-01-15T07:30:00Z"),
		loyaltyEv("cl2", "l2", loyaltyPhone, models.LoyaltyKindSpend, "cst1", -2000, "2025-01-15T07:30:00Z"),
		loyaltyEv("cl3", "l3", loyaltyPhone, models.LoyaltyKindEarn, "x1", 999, "2025-01-14T20:00:00Z"), // 01:00 on the 15th
		loyaltyEv("cl4", "l4", loyaltyPhone, models.LoyaltyKindEarn, "x2", 777, "2025-01-14T18:00:00Z"), // 23:00 on the 14th
	)
}

func checkCafeReport(t *testing.T, rs CafeReportStore, ctx context.Context) {
	t.Helper()
	r, err := rs.CafeReport(ctx, "2025-01-15", "2025-01-15")
	if err != nil {
		t.Fatal(err)
	}
	if r.Orders != 1 || r.RevenueUZS != 62000 || r.AvgCheckUZS != 62000 || r.DineIn != 1 || r.Takeaway != 0 {
		t.Fatalf("totals = %+v", r.CafePeriodStats)
	}
	if r.CancelledOrders != 1 || r.Refunds != 2 || r.RefundsUZS != 36000 {
		t.Fatalf("refunds = %d/%d/%d", r.CancelledOrders, r.Refunds, r.RefundsUZS)
	}
	if r.BonusEarned != 5999 || r.BonusSpent != 2000 {
		t.Fatalf("bonus = %d/%d", r.BonusEarned, r.BonusSpent)
	}
	if len(r.TopDishes) != 1 || r.TopDishes[0].ProductID != "dish" || r.TopDishes[0].Qty != 2 || r.TopDishes[0].RevenueUZS != 56000 {
		t.Fatalf("top = %+v", r.TopDishes)
	}
	if len(r.TopByRevenue) != 1 || len(r.TopCombos) != 1 || r.TopCombos[0].Name != "Lavash" {
		t.Fatalf("by revenue = %+v combos = %+v", r.TopByRevenue, r.TopCombos)
	}
	if r.PeakHour() != 12 {
		t.Fatalf("peak = %d", r.PeakHour())
	}

	week, err := rs.CafeReport(ctx, "2025-01-09", "2025-01-15")
	if err != nil {
		t.Fatal(err)
	}
	if week.Orders != 2 || week.RevenueUZS != 78000 || len(week.TopByRevenue) != 2 || week.TopByRevenue[0].Name != "Lavash" ||
		week.TopByRevenue[1].Qty != 2 || len(week.TopCombos) != 1 {
		t.Fatalf("week = %+v", week)
	}

	empty, err := rs.CafeReport(ctx, "2024-01-01", "2024-01-07")
	if err != nil || empty.Orders != 0 || empty.Refunds != 0 || len(empty.TopCombos) != 0 || empty.BonusEarned != 0 {
		t.Fatalf("empty = %+v %v", empty, err)
	}

	dishes, err := rs.CafeDishReport(ctx, "lav", "2025-01-09", "2025-01-15", "2025-01-15")
	if err != nil {
		t.Fatal(err)
	}
	if len(dishes) != 1 || dishes[0].ProductID != "dish" || !dishes[0].Stopped || len(dishes[0].Days) != 7 || dishes[0].SalePrice != 30000 {
		t.Fatalf("lavash = %+v", dishes)
	}
	last := dishes[0].Days[6]
	if dishes[0].Days[0].Day != "2025-01-09" || last.Day != "2025-01-15" || last.Qty != 2 || last.RevenueUZS != 56000 || dishes[0].Days[1].Qty != 0 {
		t.Fatalf("lavash days = %+v", dishes[0].Days)
	}
	// the stop counts only on its own day
	next, err := rs.CafeDishReport(ctx, "Lavash", "2025-01-10", "2025-01-16", "2025-01-16")
	if err != nil || len(next) != 1 || next[0].Stopped {
		t.Fatalf("next day = %+v %v", next, err)
	}
	cola, err := rs.CafeDishReport(ctx, "COLA", "2025-01-09", "2025-01-15", "2025-01-15")
	if err != nil || len(cola) != 1 || cola[0].Stopped {
		t.Fatalf("cola = %+v %v", cola, err)
	}
	if d := cola[0].Days[1]; d.Day != "2025-01-10" || d.Qty != 2 || d.RevenueUZS != 16000 {
		t.Fatalf("cola 10th = %+v", d)
	}
	if d := cola[0].Days[6]; d.Qty != 0 || d.RevenueUZS != 0 {
		t.Fatalf("cola 15th (sold then refunded) = %+v", d)
	}
	none, err := rs.CafeDishReport(ctx, "50%_", "2025-01-09", "2025-01-15", "2025-01-15")
	if err != nil || len(none) != 0 {
		t.Fatalf("wildcards must not match: %+v %v", none, err)
	}
}

func TestLocalCafeReport(t *testing.T) {
	st, err := OpenLocal(filepath.Join(t.TempDir(), "cr.json"))
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	eff, err := st.ProcessSyncBatch(ctx, "k1", cafeReportEvents())
	if err != nil || len(eff.RejectedIDs) != 0 {
		t.Fatalf("push: %+v %v", eff, err)
	}
	checkCafeReport(t, st, ctx)

	// guest calls (JSON store keeps them in memory)
	tgt := models.QRCallTarget{ShopID: DefaultShop, Token: "tok", Table: models.QRTable{ID: "t1", Label: "5"}}
	at := time.Date(2025, 1, 15, 8, 0, 0, 0, time.UTC)
	for i, kind := range []string{"waiter", "bill"} {
		if ok, err := st.CreateQRCall(ctx, tgt, kind, "", at.Add(time.Duration(i)*time.Minute)); err != nil || !ok {
			t.Fatalf("call %s: %v %v", kind, ok, err)
		}
	}
	r, err := st.CafeReport(ctx, "2025-01-15", "2025-01-15")
	if err != nil || r.WaiterCalls != 1 || r.BillCalls != 1 {
		t.Fatalf("calls = %d/%d %v", r.WaiterCalls, r.BillCalls, err)
	}
}

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresCafeReport(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE cafe_orders, cafe_order_lines, cafe_config, shop_features, loyalty_entries, qr_calls`); err != nil {
		t.Fatal(err)
	}
	eff := push(t, st, ctx, "k1", cafeReportEvents()...)
	if len(eff.RejectedIDs) != 0 {
		t.Fatalf("rejected = %v", eff.RejectedIDs)
	}
	checkCafeReport(t, st, ctx)
	if _, err := st.pool.Exec(ctx, `INSERT INTO qr_calls (id, shop_id, table_ref, kind, created_at) VALUES
		('q1', 'default', 'r', 'waiter', '2025-01-15T08:00:00Z'), ('q2', 'default', 'r', 'bill', '2025-01-14T20:30:00Z'),
		('q3', 'default', 'r', 'bill', '2025-01-14T18:30:00Z'), ('q4', 'shop-b', 'r', 'waiter', '2025-01-15T08:00:00Z')`); err != nil {
		t.Fatal(err)
	}
	r, err := st.CafeReport(ctx, "2025-01-15", "2025-01-15")
	if err != nil || r.WaiterCalls != 1 || r.BillCalls != 1 {
		t.Fatalf("calls = %d/%d %v", r.WaiterCalls, r.BillCalls, err)
	}
	other, err := st.CafeReport(WithShop(ctx, "shop-b"), "2025-01-01", "2025-01-31")
	if err != nil || other.Orders != 0 || other.BonusEarned != 0 || len(other.TopCombos) != 0 || other.WaiterCalls != 1 {
		t.Fatalf("shop-b = %+v %v", other, err)
	}
	if d, err := st.CafeDishReport(WithShop(ctx, "shop-b"), "lavash", "2025-01-09", "2025-01-15", "2025-01-15"); err != nil || len(d) != 0 {
		t.Fatalf("shop-b dish = %+v %v", d, err)
	}

	// /taom: more than 50 names contain the query and sort before the exact one; the exact name still comes back
	if _, err := st.pool.Exec(ctx, `DELETE FROM products WHERE shop_id = 'shop-taom'`); err != nil {
		t.Fatal(err)
	}
	for i := 0; i < 55; i++ {
		if _, err := st.pool.Exec(ctx, `INSERT INTO products (shop_id, id, name, barcode, cost_price, sale_price, stock_qty, created_at, updated_at)
			VALUES ('shop-taom', $1, $2, $1, 1000, 2000, 10, now(), now())`, fmt.Sprintf("taom-%02d", i), fmt.Sprintf("A somsa %02d", i)); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := st.pool.Exec(ctx, `INSERT INTO products (shop_id, id, name, barcode, cost_price, sale_price, stock_qty, created_at, updated_at)
		VALUES ('shop-taom', 'taom-exact', 'Somsa', 'taom-exact', 3000, 7000, 10, now(), now())`); err != nil {
		t.Fatal(err)
	}
	taom, err := st.CafeDishReport(WithShop(ctx, "shop-taom"), "somsa", "2025-01-09", "2025-01-15", "2025-01-15")
	if err != nil || len(taom) == 0 || taom[0].ProductID != "taom-exact" {
		t.Fatalf("exact name must come first: %+v %v", taom, err)
	}
	if _, err := st.pool.Exec(ctx, `DELETE FROM products WHERE shop_id = 'shop-taom'`); err != nil {
		t.Fatal(err)
	}
}
