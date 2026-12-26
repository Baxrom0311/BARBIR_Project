package handlers

import (
	"encoding/json"
	"net/http"
	"strconv"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func cafeStatsSale(evID, saleID, day, created, typ, kitchen string, total, profit, charge int64, refund bool, items string) models.OutboxEvent {
	cafe := `,"cafe":{"id":"o-` + saleID + `","sale_id":"` + saleID + `","order_no":1,"order_day":"` + day + `","order_type":"` + typ +
		`","service_charge_uzs":` + itoa64(charge) + `,"kitchen_status":"` + kitchen + `","created_at":"` + created + `","lines":[]}`
	if refund {
		cafe = ""
	}
	isRefund := "false"
	if refund {
		isRefund = "true"
	}
	return models.OutboxEvent{ID: evID, EventType: "sale", EntityID: saleID, Payload: json.RawMessage(
		`{"id":"` + saleID + `","shift_id":"sh1","total_uzs":` + itoa64(total) + `,"net_profit_uzs":` + itoa64(profit) +
			`,"is_refund":` + isRefund + `,"created_at":"` + created + `","items":[` + items + `]` + cafe + `}`)}
}

func itoa64(n int64) string { return strconv.FormatInt(n, 10) }

func cafeItem(id, product, name string, qty, total, profit int64) string {
	return `{"id":"` + id + `","product_id":"` + product + `","product_name":"` + name + `","barcode":"","base_qty":` + itoa64(qty) +
		`,"line_total":` + itoa64(total) + `,"line_profit":` + itoa64(profit) + `}`
}

func TestCafeStatsEndpoint(t *testing.T) {
	a, h := pullAPI(t)
	a.analyticsNow = func() time.Time { return time.Date(2026, 12, 26, 20, 0, 0, 0, time.UTC) } // 27-dekabr 01:00 Toshkent
	tok := "secret-token"

	resp := pushEvents(t, h, tok, "kassa-1",
		// 26-dekabr 12:30 Toshkent: dine-in, two lavash + cola
		cafeStatsSale("e1", "s1", "2026-12-26", "2026-12-26T07:30:00Z", "dine_in", "printed", 70000, 30000, 6000, false,
			cafeItem("i1", "lavash", "Lavash", 2, 56000, 26000)+","+cafeItem("i2", "cola", "Cola", 1, 8000, 4000)),
		// 26-dekabr 12:50: takeaway, kitchen ticket failed
		cafeStatsSale("e2", "s2", "2026-12-26", "2026-12-26T07:50:00Z", "takeaway", "failed", 28000, 13000, 0, false,
			cafeItem("i3", "lavash", "Lavash", 1, 28000, 13000)),
		// 20-dekabr 19:05: delivery (outside a one-day window)
		cafeStatsSale("e3", "s3", "2026-12-20", "2026-12-20T14:05:00Z", "delivery", "printed", 16000, 8000, 0, false,
			cafeItem("i4", "cola", "Cola", 2, 16000, 8000)),
		// a refund row is never counted
		cafeStatsSale("e4", "r1", "2026-12-26", "2026-12-26T08:00:00Z", "dine_in", "", -28000, -13000, 0, true,
			cafeItem("i5", "lavash", "Lavash", 1, -28000, -13000)),
	)
	if len(resp.RejectedIDs) != 0 {
		t.Fatalf("rejected = %v", resp.RejectedIDs)
	}

	if rec := devReq(h, http.MethodGet, "/api/v1/cafe/stats", "", "phone", nil, nil); rec.Code != 401 {
		t.Fatalf("no token: %d", rec.Code)
	}
	for q, code := range map[string]string{
		"?from=2026-12-26&to=2026-12-20": "invalid_range",
		"?from=26.12.2026":               "invalid_date",
		"?from=2026-12-01&to=2026-13-01": "invalid_date",
		"?from=2026-01-01&to=2026-12-26": "range_too_long",
		"?from=2026-09-25&to=2026-12-26": "range_too_long", // 93 days
	} {
		rec := devReq(h, http.MethodGet, "/api/v1/cafe/stats"+q, tok, "phone", nil, nil)
		var body map[string]any
		_ = json.Unmarshal(rec.Body.Bytes(), &body)
		if rec.Code != 400 || body["error"] != code {
			t.Fatalf("%s: %d %s", q, rec.Code, rec.Body)
		}
	}
	if rec := devReq(h, http.MethodGet, "/api/v1/cafe/stats?from=2026-09-26&to=2026-12-26", tok, "phone", nil, nil); rec.Code != 200 {
		t.Fatalf("92 days must be allowed: %d %s", rec.Code, rec.Body)
	}

	get := func(q string) models.CafePeriodStats {
		t.Helper()
		rec := devReq(h, http.MethodGet, "/api/v1/cafe/stats"+q, tok, "phone", nil, nil)
		if rec.Code != 200 {
			t.Fatalf("%s: %d %s", q, rec.Code, rec.Body)
		}
		var st models.CafePeriodStats
		if err := json.Unmarshal(rec.Body.Bytes(), &st); err != nil {
			t.Fatal(err)
		}
		return st
	}

	day := get("?from=2026-12-26&to=2026-12-26")
	if day.Orders != 2 || day.RevenueUZS != 98000 || day.AvgCheckUZS != 49000 || day.ServiceChargeUZS != 6000 || day.ProfitUZS != 43000 {
		t.Fatalf("day totals = %+v", day)
	}
	if day.DineIn != 1 || day.Takeaway != 1 || day.Delivery != 0 || day.KitchenFailed != 1 {
		t.Fatalf("day split = %+v", day)
	}
	if day.ItemsQty != 4 || day.AvgItemsPerOrder != 2 {
		t.Fatalf("items = %d avg %v", day.ItemsQty, day.AvgItemsPerOrder)
	}
	if len(day.Hourly) != 24 || day.Hourly[12] != 2 {
		t.Fatalf("hourly = %v", day.Hourly)
	}
	if len(day.TopDishes) != 2 || day.TopDishes[0].ProductID != "lavash" || day.TopDishes[0].Qty != 3 ||
		day.TopDishes[0].RevenueUZS != 84000 || day.TopDishes[0].ProfitUZS != 39000 || day.TopDishes[1].Name != "Cola" {
		t.Fatalf("top = %+v", day.TopDishes)
	}

	week := get("?from=2026-12-20&to=2026-12-26")
	if week.Orders != 3 || week.Delivery != 1 || week.Hourly[19] != 1 || week.From != "2026-12-20" || week.To != "2026-12-26" {
		t.Fatalf("week = %+v", week)
	}
	if week.TopDishes[0].ProductID != "lavash" || week.TopDishes[1].Qty != 3 {
		t.Fatalf("week top = %+v", week.TopDishes)
	}

	// no params = today in Tashkent (already 27-dekabr): empty, but well-formed
	rec := devReq(h, http.MethodGet, "/api/v1/cafe/stats", tok, "phone", nil, nil)
	if rec.Code != 200 {
		t.Fatalf("default: %d %s", rec.Code, rec.Body)
	}
	var raw map[string]json.RawMessage
	if err := json.Unmarshal(rec.Body.Bytes(), &raw); err != nil {
		t.Fatal(err)
	}
	if string(raw["from"]) != `"2026-12-27"` || string(raw["top_dishes"]) != `[]` || string(raw["orders"]) != `0` {
		t.Fatalf("default body = %s", rec.Body)
	}
	if def := get(""); len(def.Hourly) != 24 {
		t.Fatalf("hourly = %v", def.Hourly)
	}
	// only `to`: a single day
	if only := get("?to=2026-12-20"); only.From != "2026-12-20" || only.Orders != 1 {
		t.Fatalf("to only = %+v", only)
	}
}
