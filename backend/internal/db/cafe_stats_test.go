package db

import (
	"context"
	"path/filepath"
	"strconv"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func cstSale(saleID, day, created, typ, kitchen string, total, profit, charge int64, refund bool, items string) string {
	i64 := func(n int64) string { return strconv.FormatInt(n, 10) }
	s := `{"id":"` + saleID + `","shift_id":"cst","total_uzs":` + i64(total) + `,"net_profit_uzs":` + i64(profit) +
		`,"is_refund":` + strconv.FormatBool(refund) + `,"created_at":"` + created + `","items":[` + items + `]`
	if !refund {
		s += `,"cafe":{"id":"o-` + saleID + `","sale_id":"` + saleID + `","order_no":1,"order_day":"` + day + `","order_type":"` + typ +
			`","service_charge_uzs":` + i64(charge) + `,"kitchen_status":"` + kitchen + `","created_at":"` + created + `","lines":[]}`
	}
	return s + "}"
}

func cstItem(id, product, name string, qty, total, profit int64) string {
	i64 := func(n int64) string { return strconv.FormatInt(n, 10) }
	return `{"id":"` + id + `","product_id":"` + product + `","product_name":"` + name + `","barcode":"","base_qty":` + i64(qty) +
		`,"line_total":` + i64(total) + `,"line_profit":` + i64(profit) + `}`
}

// cafeStatsEvents: two orders on 2025-01-15 (12:30 and 12:50 Tashkent), one on 2025-01-10, a refund row and a plain
// shop sale on 2025-01-15.
func cafeStatsEvents() []models.OutboxEvent {
	return []models.OutboxEvent{
		ev("cp1", "product_upsert", dishUpsert),
		ev("cp2", "product_upsert", colaUpsert),
		ev("ca1", "stock_adjust", `{"id":"cadj1","product_id":"cola","delta_base":50,"reason":"initial"}`),
		ev("cs1", "sale", cstSale("cst1", "2025-01-15", "2025-01-15T07:30:00Z", "dine_in", "printed", 70000, 30000, 6000, false,
			cstItem("cst-i1", "dish", "Lavash", 2, 56000, 26000)+","+cstItem("cst-i2", "cola", "Cola", 1, 8000, 4000))),
		ev("cs2", "sale", cstSale("cst2", "2025-01-15", "2025-01-15T07:50:00Z", "takeaway", "failed", 28000, 13000, 0, false,
			cstItem("cst-i3", "dish", "Lavash", 1, 28000, 13000))),
		ev("cs3", "sale", cstSale("cst3", "2025-01-10", "2025-01-10T14:05:00Z", "delivery", "printed", 16000, 8000, 0, false,
			cstItem("cst-i4", "cola", "Cola", 2, 16000, 8000))),
		ev("cs4", "sale", cstSale("cst4", "2025-01-15", "2025-01-15T08:00:00Z", "", "", -28000, -13000, 0, true,
			cstItem("cst-i5", "dish", "Lavash", 1, -28000, -13000))),
		ev("cs5", "sale", `{"id":"cst5","shift_id":"cst","total_uzs":8000,"created_at":"2025-01-15T09:00:00Z","items":[`+
			cstItem("cst-i6", "cola", "Cola", 1, 8000, 4000)+`]}`),
	}
}

func checkCafeStatsRange(t *testing.T, cs CafeStore, ctx context.Context) {
	t.Helper()
	day, err := cs.CafeStatsRange(ctx, "2025-01-15", "2025-01-15")
	if err != nil {
		t.Fatal(err)
	}
	if day.Orders != 2 || day.RevenueUZS != 98000 || day.AvgCheckUZS != 49000 || day.ServiceChargeUZS != 6000 || day.ProfitUZS != 43000 {
		t.Fatalf("day totals = %+v", day)
	}
	if day.DineIn != 1 || day.Takeaway != 1 || day.Delivery != 0 || day.KitchenFailed != 1 {
		t.Fatalf("day split = %+v", day)
	}
	if day.ItemsQty != 4 || day.AvgItemsPerOrder != 2 || len(day.Hourly) != 24 || day.Hourly[12] != 2 {
		t.Fatalf("items/hourly = %+v", day)
	}
	if len(day.TopDishes) != 2 || day.TopDishes[0].ProductID != "dish" || day.TopDishes[0].Qty != 3 ||
		day.TopDishes[0].RevenueUZS != 84000 || day.TopDishes[0].ProfitUZS != 39000 || day.TopDishes[1].Name != "Cola" {
		t.Fatalf("top = %+v", day.TopDishes)
	}

	week, err := cs.CafeStatsRange(ctx, "2025-01-09", "2025-01-15")
	if err != nil {
		t.Fatal(err)
	}
	if week.Orders != 3 || week.Delivery != 1 || week.Hourly[19] != 1 || week.ItemsQty != 6 || week.TopDishes[1].Qty != 3 {
		t.Fatalf("week = %+v", week)
	}

	empty, err := cs.CafeStatsRange(ctx, "2024-01-01", "2024-01-31")
	if err != nil {
		t.Fatal(err)
	}
	if empty.Orders != 0 || empty.TopDishes == nil || len(empty.TopDishes) != 0 || len(empty.Hourly) != 24 || empty.AvgItemsPerOrder != 0 {
		t.Fatalf("empty = %+v", empty)
	}
}

func TestLocalCafeStatsRange(t *testing.T) {
	st, err := OpenLocal(filepath.Join(t.TempDir(), "cs.json"))
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	eff, err := st.ProcessSyncBatch(ctx, "k1", cafeStatsEvents())
	if err != nil || len(eff.RejectedIDs) != 0 {
		t.Fatalf("push: %+v %v", eff, err)
	}
	checkCafeStatsRange(t, st, ctx)
}

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresCafeStatsRange(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE cafe_orders, cafe_order_lines`); err != nil {
		t.Fatal(err)
	}
	eff := push(t, st, ctx, "k1", cafeStatsEvents()...)
	if len(eff.RejectedIDs) != 0 {
		t.Fatalf("rejected = %v", eff.RejectedIDs)
	}
	checkCafeStatsRange(t, st, ctx)
	// another shop sees nothing
	other, err := st.CafeStatsRange(WithShop(ctx, "shop-b"), "2025-01-01", "2025-01-31")
	if err != nil || other.Orders != 0 || len(other.TopDishes) != 0 {
		t.Fatalf("shop-b = %+v %v", other, err)
	}
}
