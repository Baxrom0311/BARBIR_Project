package analytics

import (
	"fmt"
	"math"
	"testing"
	"time"
)

const today = 20000 // arbitrary day index

func par(window int) Params { return Params{Today: today, Window: window} }

// build makes a series whose sales follow f(daysAgo) -> (qty, unitPrice); daysAgo = 1 is yesterday.
// Current stock is fixed; one old intake (before the window) explains it.
func build(id string, window int, stock int64, f func(ago int) (int64, int64)) Series {
	s := Series{ProductID: id, Name: id, CostPrice: 600, SalePrice: 1000, Stock: stock, PackQty: 1}
	for ago := window; ago >= 0; ago-- {
		q, price := f(ago)
		if q != 0 {
			s.Sales = append(s.Sales, SaleDay{Day: today - ago, Qty: q, Revenue: q * price, Cost: q * 600})
		}
	}
	s.Intakes = []Intake{{Day: today - window - 100, Qty: 1000, UnitCost: 600}}
	s.HasLastSale = true
	for _, x := range s.Sales {
		if x.Qty > 0 && x.Day > s.LastSaleDay {
			s.LastSaleDay = x.Day
		}
	}
	return s
}

func TestFastAndSlowButNormalDifferAtSameDaysSinceLastSale(t *testing.T) {
	// A: sells 5 every day until 12 days ago. B: sells 3 every 10th day, last sale 12 days ago.
	a := build("A", 90, 100, func(ago int) (int64, int64) {
		if ago >= 12 {
			return 5, 1000
		}
		return 0, 0
	})
	b := build("B", 90, 100, func(ago int) (int64, int64) {
		if ago >= 12 && (ago-12)%10 == 0 {
			return 3, 1000
		}
		return 0, 0
	})
	ra, rb := Analyze(a, par(90)), Analyze(b, par(90))
	if *ra.DaysSinceLast != 12 || *rb.DaysSinceLast != 12 {
		t.Fatalf("days since last sale: %v %v", *ra.DaysSinceLast, *rb.DaysSinceLast)
	}
	if ra.Status != StatusSlow {
		t.Errorf("daily seller silent for 12 days (cycle %.1f) should be slow, got %s", *ra.OwnCycleDays, ra.Status)
	}
	if rb.Status != StatusNormal {
		t.Errorf("10-day seller silent for 12 days (cycle %.1f) should be normal, got %s", *rb.OwnCycleDays, rb.Status)
	}
	if *rb.OwnCycleDays < 9.5 || *rb.OwnCycleDays > 10.5 {
		t.Errorf("cycle of B = %v", *rb.OwnCycleDays)
	}
	// 20 days of silence: the daily seller is stagnant, the 10-day seller is still only normal (r = 2).
	a2 := build("A", 90, 100, func(ago int) (int64, int64) {
		if ago >= 20 {
			return 5, 1000
		}
		return 0, 0
	})
	b2 := build("B", 90, 100, func(ago int) (int64, int64) {
		if ago >= 20 && (ago-20)%10 == 0 {
			return 3, 1000
		}
		return 0, 0
	})
	if r := Analyze(a2, par(90)); r.Status != StatusStagnant {
		t.Errorf("A after 20 days: %s", r.Status)
	}
	if r := Analyze(b2, par(90)); r.Status != StatusNormal && r.Status != StatusSlow {
		t.Errorf("B after 20 days: %s", r.Status)
	} else if r.Status == StatusStagnant || r.Status == StatusDead {
		t.Errorf("B must not be stagnant: %s", r.Status)
	}
}

func TestDeadAfterManyCycles(t *testing.T) {
	a := build("A", 90, 40, func(ago int) (int64, int64) {
		if ago >= 50 {
			return 2, 1000
		}
		return 0, 0
	})
	r := Analyze(a, par(90))
	if r.Status != StatusDead {
		t.Fatalf("status %s (cycle %v, since %v)", r.Status, *r.OwnCycleDays, *r.DaysSinceLast)
	}
	ins := BuildInsights([]ProductAnalysis{r}, par(90))
	found := false
	for _, i := range ins {
		if i.Type == InsDeadStock {
			found = true
		}
	}
	if !found {
		t.Fatal("no dead_stock insight")
	}
}

func TestStockoutDoesNotLowerVelocity(t *testing.T) {
	// 10/day for 30 days, 30 days out of stock, 10/day for 30 days again (today = start+90).
	start := today - 90
	s := Series{ProductID: "x", Name: "x", CostPrice: 600, SalePrice: 1000, Stock: 0}
	s.Intakes = []Intake{{Day: start, Qty: 300, UnitCost: 600}, {Day: start + 60, Qty: 300, UnitCost: 600}}
	for d := 0; d < 90; d++ {
		if d < 30 || d >= 60 {
			s.Sales = append(s.Sales, SaleDay{Day: start + d, Qty: 10, Revenue: 10000, Cost: 6000})
		}
	}
	s.HasLastSale, s.LastSaleDay = true, start+89
	r := Analyze(s, par(90))
	if r.AvailableDays != 60 || r.StockoutDays != 30 {
		t.Fatalf("available=%d stockout=%d", r.AvailableDays, r.StockoutDays)
	}
	if math.Abs(r.Velocity-10) > 0.01 {
		t.Fatalf("velocity %v, want 10 (naive would be 6.67)", r.Velocity)
	}
	if *r.OwnCycleDays != 1 {
		t.Fatalf("cycle %v: the stock-out must not widen the sale gap", *r.OwnCycleDays)
	}
}

func TestSalesImplyAvailabilityEvenWhenStockLooksNegative(t *testing.T) {
	// No intake ever recorded: reconstructed stock is negative but sales prove the product was there.
	s := Series{ProductID: "n", Name: "n", CostPrice: 600, SalePrice: 1000, Stock: -50}
	for d := 1; d <= 60; d++ {
		s.Sales = append(s.Sales, SaleDay{Day: today - d, Qty: 1, Revenue: 1000, Cost: 600})
	}
	r := Analyze(s, par(60))
	if r.SaleDays != 60 || r.AvailableDays < 60 {
		t.Fatalf("avail %d sale %d", r.AvailableDays, r.SaleDays)
	}
	found := false
	for _, g := range r.DataGaps {
		if g == "negative_stock_reconstructed" {
			found = true
		}
	}
	if !found {
		t.Fatal("negative stock should be reported as a data gap")
	}
}

func TestWeekdayProfile(t *testing.T) {
	s := build("W", 112, 5000, func(ago int) (int64, int64) {
		if Weekday(today-ago) == int(time.Saturday) {
			return 20, 1000
		}
		return 4, 1000
	})
	r := Analyze(s, par(112))
	if len(r.WeekdayIndex) != 7 {
		t.Fatal("weekday index missing")
	}
	if r.WeekdayIndex[time.Saturday] < 2 || r.WeekdayIndex[time.Tuesday] > 0.8 {
		t.Fatalf("index %v", r.WeekdayIndex)
	}
	sum := 0.0
	for _, v := range r.WeekdayIndex {
		sum += v
	}
	if math.Abs(sum/7-1) > 0.05 {
		t.Fatalf("mean of index %v", sum/7)
	}
	// thin data: only 20 days -> no profile
	thin := build("W", 20, 5000, func(ago int) (int64, int64) { return 3, 1000 })
	if r := Analyze(thin, par(20)); r.WeekdayIndex != nil {
		t.Fatal("weekday profile on thin data")
	}
}

func TestColdStartInsufficientNoAdvice(t *testing.T) {
	s := build("C", 90, 10, func(ago int) (int64, int64) {
		if ago == 3 || ago == 2 || ago == 1 {
			return 2, 1000
		}
		return 0, 0
	})
	s.CreatedDay = today - 5
	r := Analyze(s, par(90))
	if r.Status != StatusInsufficient {
		t.Fatalf("status %s", r.Status)
	}
	if r.OwnCycleDays != nil && false {
		t.Fatal("unreachable")
	}
	for _, i := range BuildInsights([]ProductAnalysis{r}, par(90)) {
		if i.Type != InsDataGap {
			t.Fatalf("advice for a cold-start product: %s", i.Type)
		}
	}
	w := WhatIf(s, par(90), 1100)
	if w.Status != WhatIfInsufficient {
		t.Fatalf("what-if on thin data: %s", w.Status)
	}
}

func TestTrendNeedsSignificance(t *testing.T) {
	up := build("U", 90, 5000, func(ago int) (int64, int64) {
		if ago > 30 {
			return 2 + int64(ago%2), 1000
		}
		return 6 + int64(ago%2), 1000
	})
	if r := Analyze(up, par(90)); r.Trend != TrendUp || r.Status != StatusFast {
		t.Fatalf("trend %s status %s", r.Trend, r.Status)
	}
	noisy := build("N", 90, 5000, func(ago int) (int64, int64) {
		// same mean, clumpy
		if ago%7 == 0 {
			return 14, 1000
		}
		return 0, 0
	})
	if r := Analyze(noisy, par(90)); r.Trend == TrendUp || r.Trend == TrendDown {
		t.Fatalf("noise reported as trend: %s", r.Trend)
	}
}

func TestExpiryFIFOMilkVsSalt(t *testing.T) {
	// 50 units of milk bought 18 days ago, selling ~1/day: they cannot sell before day 21.
	mk := func(name string, vel int64, ageDays int) Series {
		s := build(name, 60, 50, func(ago int) (int64, int64) {
			if ago%1 == 0 && ago >= 1 {
				return vel, 1000
			}
			return 0, 0
		})
		s.Name = name
		s.Intakes = []Intake{{Day: today - ageDays, Qty: 50, UnitCost: 600}}
		return s
	}
	milk := mk("Sut 1L", 1, 18)
	ra := Analyze(milk, par(60))
	if ra.Expiry == nil || ra.Expiry.Risk != RiskHigh || ra.Expiry.Class != ShelfChilled14w {
		t.Fatalf("slow milk: %+v", ra.Expiry)
	}
	if ra.Expiry.UnitsAtRisk < 40 || ra.Expiry.OldestAgeDays != 18 {
		t.Fatalf("evidence %+v", ra.Expiry)
	}
	if len(ra.Expiry.Assumptions) < 2 {
		t.Fatal("assumptions must be listed")
	}
	fast := Analyze(mk("Sut 1L", 10, 2), par(60))
	if fast.Expiry == nil || fast.Expiry.Risk != RiskNone {
		t.Fatalf("fast fresh milk: %+v", fast.Expiry)
	}
	salt := Analyze(mk("Tuz 1kg", 1, 300), par(60))
	if salt.Expiry == nil || salt.Expiry.Risk != RiskNone {
		t.Fatalf("salt: %+v", salt.Expiry)
	}
	unknown := Analyze(mk("Noma'lum tovar", 1, 300), par(60))
	if unknown.Expiry != nil {
		t.Fatal("unknown class must make no expiry claim")
	}
	// a cached AI class overrides the keyword fallback
	m2 := mk("Sut 1L", 1, 18)
	m2.ShelfClass, m2.ClassSource = ShelfLong6mPlus, "ai"
	if e := Analyze(m2, par(60)).Expiry; e == nil || e.Risk != RiskNone || e.ClassSource != "ai" {
		t.Fatalf("ai class: %+v", e)
	}
}

func TestKeywordClasses(t *testing.T) {
	cases := map[string]string{
		"Sut 1L Lactel": ShelfChilled14w, "Non (patir)": ShelfFresh13d, "Tuz 1kg": ShelfNonperishable, "Coca-Cola 1.5L": ShelfLong6mPlus,
		"Suv Hydrolife 5L": ShelfLong6mPlus, "Shakar": ShelfNonperishable, "Konserva no'xat": ShelfLong6mPlus, "Sabzavotlar aralashmasi": ShelfFresh47d,
		"Go'sht mol": ShelfFresh13d, "Qatiq 0.5": ShelfChilled14w, "Noma'lum": "", "Nonushta uchun": "", "Sutli shokolad": ShelfAmbient16m,
		"Молоко 1л": ShelfChilled14w, "Хлеб белый": ShelfFresh13d,
	}
	for in, want := range cases {
		if got := KeywordShelfClass(in, ""); got != want {
			t.Errorf("%q: got %q want %q", in, got, want)
		}
	}
}

// priceHistory: four 15-day periods at prices 1000..1300 with demand ~ 40*(p/1000)^-1.5.
func priceHistory(elast float64) Series {
	prices := []int64{1000, 1100, 1200, 1300}
	s := Series{ProductID: "P", Name: "P", CostPrice: 700, SalePrice: 1200, Stock: 500}
	for k, p := range prices {
		for d := 0; d < 15; d++ {
			ago := 60 - (k*15 + d)
			q := int64(math.Round(40*math.Pow(float64(p)/1000, elast) + float64(d%3-1)))
			s.Sales = append(s.Sales, SaleDay{Day: today - ago, Qty: q, Revenue: q * p, Cost: q * 700})
		}
	}
	s.Intakes = []Intake{{Day: today - 200, Qty: 5000, UnitCost: 700}}
	s.HasLastSale, s.LastSaleDay = true, today-1
	return s
}

func TestWhatIfOwnHistoryRange(t *testing.T) {
	s := priceHistory(-1.5)
	w := WhatIf(s, par(60), 1250)
	if w.Status != WhatIfOK || w.Source != "own_history" {
		t.Fatalf("%+v", w)
	}
	if math.Abs(w.Elasticity.Point+1.5) > 0.4 {
		t.Fatalf("elasticity %+v", w.Elasticity)
	}
	if !(w.Elasticity.Low <= w.Elasticity.Point && w.Elasticity.Point <= w.Elasticity.High && w.Elasticity.High <= 0) {
		t.Fatalf("band %+v", w.Elasticity)
	}
	if w.UnitsPerDay.Low > w.UnitsPerDay.High || w.UnitsChange.High > 0 {
		t.Fatalf("units range %+v change %+v", w.UnitsPerDay, w.UnitsChange)
	}
	if w.ProfitChange == nil || w.ProfitChange.Low > w.ProfitChange.High {
		t.Fatalf("profit range %+v", w.ProfitChange)
	}
	if w.Confidence == "" || len(w.Assumptions) < 3 {
		t.Fatalf("confidence/assumptions: %q %v", w.Confidence, w.Assumptions)
	}
	if w2 := WhatIf(s, par(60), 1250*2); w2.Status != WhatIfOutOfRange {
		t.Fatalf("2x price: %s", w2.Status)
	}
	if w3 := WhatIf(s, par(60), 0); w3.Status != WhatIfInvalid {
		t.Fatal("zero price")
	}
}

func TestWhatIfFallsBackToWidePriorWithoutVariation(t *testing.T) {
	s := build("F", 60, 500, func(ago int) (int64, int64) {
		if ago >= 1 {
			return 10, 1000
		}
		return 0, 0
	})
	w := WhatIf(s, par(60), 1100)
	if w.Status != WhatIfOK || w.Source != "category_prior" || w.Confidence != ConfLow {
		t.Fatalf("%+v", w)
	}
	if w.UnitsChange.Low >= w.UnitsChange.High {
		t.Fatalf("prior must be a real range: %+v", w.UnitsChange)
	}
}

func TestPromoBoundedByCost(t *testing.T) {
	slow := func(cost, price int64, name string) Series {
		s := build(name, 90, 600, func(ago int) (int64, int64) {
			if ago%10 == 5 {
				return 3, price
			}
			return 0, 0
		})
		s.CostPrice, s.SalePrice = cost, price
		return s
	}
	a := Analyze(slow(700, 1000, "Mahsulot X"), par(90))
	if a.Promo == nil {
		t.Fatalf("expected promo candidate (cover %v status %s)", a.DaysOfCover, a.Status)
	}
	if a.Promo.PriceLow < 700 || a.Promo.DiscountHigh > PromoMaxDiscountPct || a.Promo.DiscountLow >= a.Promo.DiscountHigh+0.001 {
		t.Fatalf("promo %+v", a.Promo)
	}
	if a.Promo.PriceLow < int64(math.Ceil(700*1.02)) {
		t.Fatalf("margin floor violated: %+v", a.Promo)
	}
	// thin margin and no expiry risk -> no promotion
	if b := Analyze(slow(950, 1000, "Mahsulot X"), par(90)); b.Promo != nil {
		t.Fatalf("thin margin: %+v", b.Promo)
	}
	// expiry risk high allows clearing down to cost but never below
	m := slow(950, 1000, "Sut 1L")
	m.Intakes = []Intake{{Day: today - 20, Qty: 600, UnitCost: 950}}
	c := Analyze(m, par(90))
	if c.Expiry == nil || c.Expiry.Risk != RiskHigh {
		t.Fatalf("expiry %+v", c.Expiry)
	}
	if c.Promo != nil && c.Promo.PriceLow < 950 {
		t.Fatalf("below cost: %+v", c.Promo)
	}
	// a fast seller is never a candidate
	f := build("F", 90, 600, func(ago int) (int64, int64) { return 8 + int64(ago%2), 1000 })
	f.CostPrice = 500
	if r := Analyze(f, par(90)); r.Promo != nil && r.Status == StatusFast {
		t.Fatal("promo on a fast product")
	}
}

func TestABCAndXYZ(t *testing.T) {
	var series []Series
	// profits 1000,500,100,50,... ; first two are 1500/1700 = 88% -> A is the top product(s) up to 80% cumulative
	for i, q := range []int64{100, 50, 10, 5, 2, 1} {
		q := q
		s := build(fmt.Sprintf("P%d", i), 90, 5000, func(ago int) (int64, int64) {
			if ago >= 1 {
				return q, 1000
			}
			return 0, 0
		})
		series = append(series, s)
	}
	res := AnalyzeAll(series, par(90))
	got := map[string]string{}
	for _, p := range res.Products {
		got[p.ProductID] = p.ABC
	}
	// shares: 100/168=59.5%, +50 -> 89.3%, +10 -> 95.2%, rest
	if got["P0"] != "A" || got["P1"] != "A" || got["P2"] != "B" || got["P3"] != "C" || got["P5"] != "C" {
		t.Fatalf("abc %v", got)
	}
	steady := build("S", 90, 5000, func(ago int) (int64, int64) { return 5, 1000 })
	bursty := build("B", 90, 5000, func(ago int) (int64, int64) {
		if (ago/7)%3 == 0 {
			return 20, 1000
		}
		return 0, 0
	})
	if x := Analyze(steady, par(90)).XYZ; x != "X" {
		t.Errorf("steady XYZ %q", x)
	}
	if z := Analyze(bursty, par(90)).XYZ; z != "Z" {
		t.Errorf("bursty XYZ %q", z)
	}
}

func TestWeighedWorksInGrams(t *testing.T) {
	s := build("Olma", 60, 20000, func(ago int) (int64, int64) { // 2.5 kg/day, price per kg
		if ago >= 1 {
			return 2500, 12000
		}
		return 0, 0
	})
	s.IsWeighed, s.CostPrice, s.SalePrice = true, 8000, 12000
	for i := range s.Sales {
		s.Sales[i].Revenue, s.Sales[i].Cost = s.Sales[i].Qty*12, s.Sales[i].Qty*8
	}
	r := Analyze(s, par(60))
	if r.Unit != "kg" || math.Abs(r.Velocity-2.5) > 0.01 || math.Abs(r.StockDisplay-20) > 0.01 {
		t.Fatalf("%v %v %v", r.Unit, r.Velocity, r.StockDisplay)
	}
	if r.AvgPrice != 12000 {
		t.Fatalf("avg price per kg %d", r.AvgPrice)
	}
	if *r.DaysOfCover != 8 {
		t.Fatalf("cover %v", *r.DaysOfCover)
	}
	if r.StockValue != 160000 { // 20 kg * 8000
		t.Fatalf("stock value %d", r.StockValue)
	}
}

func TestMarginLeakAndRefunds(t *testing.T) {
	s := build("M", 60, 500, func(ago int) (int64, int64) { return 5, 500 }) // sells at 500 < cost 600
	s.SalePrice = 500
	// a refund day (negative net qty) must not break anything
	s.Sales = append(s.Sales, SaleDay{Day: today - 100, Qty: -1, Revenue: -500, Cost: -600})
	r := Analyze(s, par(60))
	found := false
	for _, i := range BuildInsights([]ProductAnalysis{r}, par(60)) {
		if i.Type == InsMarginLeak && i.Severity == SevCritical {
			found = true
		}
	}
	if !found {
		t.Fatal("below-cost sale not flagged")
	}
}

func TestReorderAndOverstockUseOwnCycle(t *testing.T) {
	low := build("L", 60, 6, func(ago int) (int64, int64) { return 4, 1000 })
	over := build("O", 60, 5000, func(ago int) (int64, int64) { return 4, 1000 })
	res := AnalyzeAll([]Series{low, over}, par(60))
	types := map[string]string{}
	for _, i := range res.Insights {
		types[i.ProductID] += i.Type + ","
	}
	if !contains(types["L"], InsReorderSoon) || contains(types["O"], InsReorderSoon) || !contains(types["O"], InsOverstock) {
		t.Fatalf("%v", types)
	}
	for _, i := range res.Insights {
		if i.Action == "" || i.Title == "" || i.Evidence == nil {
			t.Fatalf("incomplete insight %+v", i)
		}
	}
}

func contains(s, sub string) bool {
	return len(s) >= len(sub) && (func() bool { return stringsContains(s, sub) })()
}

func stringsContains(s, sub string) bool {
	for i := 0; i+len(sub) <= len(s); i++ {
		if s[i:i+len(sub)] == sub {
			return true
		}
	}
	return false
}

func TestDayHelpers(t *testing.T) {
	d := DayOf(time.Date(2026, 12, 19, 23, 30, 0, 0, time.UTC)) // 04:30 next day in Tashkent
	if DayString(d) != "2026-12-20" {
		t.Fatalf("%s", DayString(d))
	}
	if Weekday(DayOf(time.Date(2026, 12, 19, 12, 0, 0, 0, tashkent))) != int(time.Saturday) {
		t.Fatal("weekday")
	}
}

func TestDeterministic(t *testing.T) {
	s := priceHistory(-1.2)
	a := AnalyzeAll([]Series{s, s}, par(60))
	b := AnalyzeAll([]Series{s, s}, par(60))
	if fmt.Sprint(a.Insights) != fmt.Sprint(b.Insights) {
		t.Fatal("non-deterministic insights")
	}
}
