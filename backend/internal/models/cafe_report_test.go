package models

import (
	"encoding/json"
	"strings"
	"testing"
)

func TestFinishCafeReportRanksAndCombos(t *testing.T) {
	r := CafeReport{CafePeriodStats: NewCafePeriodStats("2025-01-01", "2025-01-01")}
	r.Orders = 3
	r.RevenueUZS = 300000
	dishes := []CafeTopDish{
		{ProductID: "a", Name: "Choy", Qty: 20, RevenueUZS: 40000},
		{ProductID: "b", Name: "Osh", Qty: 5, RevenueUZS: 150000},
		{ProductID: "c", Name: "Kombo 1", Qty: 3, RevenueUZS: 120000},
		{ProductID: "d", Name: "Kombo 2", Qty: 0, RevenueUZS: 0}, // fully refunded: never listed
		{ProductID: "e", Name: "Sous", Qty: 4, RevenueUZS: 0},    // free modifier: no revenue row
	}
	r.FinishCafeReport(dishes, map[string]bool{"c": true, "d": true})
	if r.TopDishes[0].ProductID != "a" || len(r.TopDishes) != 4 {
		t.Fatalf("by qty = %+v", r.TopDishes)
	}
	if len(r.TopByRevenue) != 3 || r.TopByRevenue[0].ProductID != "b" || r.TopByRevenue[1].ProductID != "c" {
		t.Fatalf("by revenue = %+v", r.TopByRevenue)
	}
	if len(r.TopCombos) != 1 || r.TopCombos[0].ProductID != "c" {
		t.Fatalf("combos = %+v", r.TopCombos)
	}
	var empty CafeReport
	empty.FinishCafeReport(nil, nil)
	if empty.TopCombos == nil || len(empty.TopByRevenue) != 0 {
		t.Fatalf("empty = %+v", empty)
	}
}

func TestPeakHour(t *testing.T) {
	s := NewCafePeriodStats("", "")
	if s.PeakHour() != -1 {
		t.Fatal("no orders must be -1")
	}
	s.Hourly[11], s.Hourly[13], s.Hourly[19] = 4, 7, 7
	if s.PeakHour() != 13 {
		t.Fatalf("peak = %d (ties go to the earlier hour)", s.PeakHour())
	}
}

func TestDishStopActive(t *testing.T) {
	stop := json.RawMessage(`{"product_id":"p","stop_day":"2025-01-15"}`)
	on := json.RawMessage(`{"business_type":"cafe","stop_list":true}`)
	cases := []struct {
		features, data json.RawMessage
		today          string
		want           bool
	}{
		{on, stop, "2025-01-15", true},
		{on, stop, "2025-01-16", false},
		{json.RawMessage(`{"stop_list":true,"stop_keep_overnight":true}`), stop, "2025-01-20", true},
		{json.RawMessage(`{"business_type":"cafe"}`), stop, "2025-01-15", false}, // module off
		{on, nil, "2025-01-15", false},
		{on, json.RawMessage(`null`), "2025-01-15", false},
		{nil, stop, "2025-01-15", false},
	}
	for i, c := range cases {
		if got := DishStopActive(c.features, c.data, c.today); got != c.want {
			t.Errorf("case %d: got %v want %v", i, got, c.want)
		}
	}
}

func TestRankDishMatches(t *testing.T) {
	names := map[string]string{"1": "Lavash katta", "2": "Lavash", "3": "Tandir lavash", "4": "Cola", "5": "Lavash mini", "6": "Lavash pishloqli"}
	if got := strings.Join(RankDishMatches("lavash", names), ","); got != "2" {
		t.Fatalf("exact match alone wins: %s", got)
	}
	if got := strings.Join(RankDishMatches("lav", names), ","); got != "2,1,5" {
		t.Fatalf("prefix first, by name, capped: %s", got)
	}
	if got := strings.Join(RankDishMatches("andir", names), ","); got != "3" {
		t.Fatalf("contains: %s", got)
	}
	if got := RankDishMatches("  ", names); len(got) != 0 {
		t.Fatalf("blank query: %v", got)
	}
}
