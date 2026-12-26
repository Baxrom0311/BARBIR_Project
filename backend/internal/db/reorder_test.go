package db

import "testing"

func TestSuggestOrderQty(t *testing.T) {
	cases := []struct{ stock, min, max, pack, want int64 }{
		{3, 0, 50, 6, 0},     // min unset
		{3, 10, 50, 1, 47},   // up to max
		{3, 10, 50, 6, 48},   // rounded up to whole packs
		{3, 10, 0, 1, 17},    // no max: target is 2*min
		{3, 10, 8, 1, 17},    // max below min is ignored
		{60, 10, 50, 6, 0},   // already above target
		{-4, 10, 20, 12, 24}, // negative stock counts
	}
	for _, c := range cases {
		if got := SuggestOrderQty(c.stock, c.min, c.max, c.pack); got != c.want {
			t.Errorf("SuggestOrderQty(%d,%d,%d,%d)=%d want %d", c.stock, c.min, c.max, c.pack, got, c.want)
		}
	}
}

func TestForecastDaysLeft(t *testing.T) {
	if ForecastDaysLeft(10, 0, 28) != nil || ForecastDaysLeft(10, -3, 28) != nil || ForecastDaysLeft(10, 5, 0) != nil {
		t.Fatal("no sales must give nil")
	}
	if v := ForecastDaysLeft(14, 28, 28); v == nil || *v != 14 {
		t.Fatalf("14 stock at 1/day: %v", v)
	}
	if v := ForecastDaysLeft(0, 28, 28); v == nil || *v != 0 {
		t.Fatalf("empty stock: %v", v)
	}
	if v := ForecastDaysLeft(-5, 28, 28); v == nil || *v != 0 {
		t.Fatalf("negative stock: %v", v)
	}
	if v := ForecastDaysLeft(10, 3, 28); v == nil || *v != 93.3 {
		t.Fatalf("rounding: %v", v)
	}
}

func TestSortForecast(t *testing.T) {
	f := func(v float64) *float64 { return &v }
	items := []ForecastItem{{Name: "d"}, {Name: "b", DaysLeft: f(5)}, {Name: "a"}, {Name: "c", DaysLeft: f(1)}}
	SortForecast(items)
	got := items[0].Name + items[1].Name + items[2].Name + items[3].Name
	if got != "cbad" {
		t.Fatalf("order %s", got)
	}
}

func TestParseProductUpsertMinMaxQtyPreservation(t *testing.T) {
	_, fl, err := parseProductUpsert([]byte(`{"id":"p1","name":"x","pack_qty":6}`))
	if err != nil || fl.minQtySet || fl.maxQtySet {
		t.Fatalf("absent keys must not be flagged: %+v %v", fl, err)
	}
	p, fl, err := parseProductUpsert([]byte(`{"id":"p1","name":"x","pack_qty":6,"min_qty":12,"max_qty":0}`))
	if err != nil || !fl.minQtySet || !fl.maxQtySet || p.MinQty != 12 || p.MaxQty != 0 {
		t.Fatalf("present keys: %+v %+v %v", p, fl, err)
	}
}
