package analytics

import (
	"math"
)

// Thresholds. All status limits are multiples of the product's OWN cycle (own_cycle_days) plus small absolute
// floors so that a fast mover is not called "dead" after a long weekend and a slow mover is not condemned after
// one quiet week. They are heuristics, documented here and in docs/API.md; accuracy on real shops is unverified.
const (
	MinSaleDays        = 5    // fewer distinct sale days: insufficient_data, never advice
	MinAvailDays       = 14   // fewer available days: insufficient_data
	SlowMultiple       = 2.0  // r = days_since_last_sale / own_cycle: slow when r > 2
	StagnantMultiple   = 3.0  // stagnant when r > 3 ...
	StagnantFloorDays  = 14.0 // ... and at least 14 days without sale ...
	StagnantMinCover   = 21.0 // ... and cover long: > max(2*cycle, 21 days)
	DeadMultiple       = 6.0  // dead when r > 6 ...
	DeadFloorDays      = 45.0 // ... and at least 45 days without sale, stock on hand
	InactiveFloorDays  = 60.0 // pace unknown (<5 sale days): dead only after 60 days without sale and stock
	TrendMinRel        = 0.25 // trend needs >= 25% relative change ...
	TrendMinT          = 2.0  // ... and |Welch t| >= 2
	WeekdayMinAvail    = 42   // weekday profile needs >= 6 weeks of available days ...
	WeekdayMinSaleDays = 15   // ... and >= 15 sale days, >= 4 observed days per weekday
	XYZMinWeeks        = 6
	XYZXMax            = 0.5 // CV < 0.5 -> X, < 1.0 -> Y, else Z
	XYZYMax            = 1.0
	IntakeCycleWeight  = 0.3 // own cycle = 0.7*sales-gap median + 0.3*intake-gap median (>= 3 intakes)
	IntakeCycleCapMult = 4.0 // the intake gap is capped at 4x the sales-gap median (bulk buys)
)

// ProductAnalysis is the per-product result.
type ProductAnalysis struct {
	ProductID string `json:"product_id"`
	Name      string `json:"name"`
	Category  string `json:"category,omitempty"`
	Unit      string `json:"unit"` // "dona" | "kg" (display unit of all *_display fields)
	IsWeighed bool   `json:"is_weighed"`

	Status       string `json:"status"`
	StatusReason string `json:"status_reason"`
	Confidence   string `json:"confidence"`

	WindowDays    int `json:"window_days"`
	AvailableDays int `json:"available_days"` // days the product was in stock (denominator of velocity)
	SaleDays      int `json:"sale_days"`
	StockoutDays  int `json:"stockout_days"`

	// Velocity is in DISPLAY units per day (dona/day or kg/day), measured over available days only.
	Velocity        float64   `json:"velocity_per_day"`
	VelocityRecent  *float64  `json:"velocity_recent,omitempty"`
	VelocityEarlier *float64  `json:"velocity_earlier,omitempty"`
	Trend           string    `json:"trend"`
	TrendChangePct  *float64  `json:"trend_change_pct,omitempty"`
	WeekdayIndex    []float64 `json:"weekday_index,omitempty"` // 7 values, Sunday first, mean 1.0; omitted when data is thin

	StockDisplay  float64  `json:"stock"`
	DaysOfCover   *float64 `json:"days_of_cover"`
	OwnCycleDays  *float64 `json:"own_cycle_days"`
	CycleSource   string   `json:"cycle_source,omitempty"`
	DaysSinceLast *int     `json:"days_since_last_sale"`
	LastSaleDate  string   `json:"last_sale_date,omitempty"`

	Revenue       int64    `json:"revenue"`
	Profit        int64    `json:"profit"`
	MarginPct     *float64 `json:"margin_pct"`      // realized over the window
	ListMarginPct *float64 `json:"list_margin_pct"` // current sale price vs cost price
	AvgPrice      int64    `json:"avg_price"`
	CostPrice     int64    `json:"cost_price"`
	SalePrice     int64    `json:"sale_price"`
	StockValue    int64    `json:"stock_value_cost"` // stock at cost

	ABC string `json:"abc"` // A|B|C
	XYZ string `json:"xyz"` // X|Y|Z or "" (not enough weeks)

	Expiry *ExpiryRisk     `json:"expiry,omitempty"`
	Promo  *PromoCandidate `json:"promo,omitempty"`

	DataGaps []string `json:"data_gaps,omitempty"`

	// internal helpers for the insight generator (not serialised)
	marginRecent, marginEarlier *float64
	velBase                     float64 // base units / day
	stockBase                   int64
	cycle                       float64
	dSince                      int
	hasSince                    bool
	s                           *Series
}

func (a *ProductAnalysis) disp(base float64) float64 {
	if a.IsWeighed {
		return base / 1000
	}
	return base
}

func unitName(w bool) string {
	if w {
		return "kg"
	}
	return "dona"
}

// Analyze computes the per-product metrics (without ABC, which needs the whole portfolio: see AnalyzeAll).
func Analyze(s Series, p Params) ProductAnalysis {
	p = p.normalized()
	pr := prepare(&s, p)
	a := ProductAnalysis{
		ProductID: s.ProductID, Name: s.Name, Category: s.Category, IsWeighed: s.IsWeighed, Unit: unitName(s.IsWeighed),
		WindowDays: p.Window, AvailableDays: pr.availDays, SaleDays: len(pr.saleDays), CostPrice: s.CostPrice, SalePrice: s.SalePrice,
		Trend: TrendUnknown, ABC: "C", s: &s, stockBase: s.Stock,
	}
	a.StockoutDays = p.Window - pr.availDays
	if s.Stock > 0 {
		a.StockValue = mulDiv(s.Stock, s.CostPrice, int64(pr.scale))
	}
	a.StockDisplay = a.disp(float64(s.Stock))

	// ---- sales totals, margin, price
	var qty, rev, cost int64
	for _, d := range pr.days {
		qty += d.qty
		rev += d.rev
		cost += d.cost
	}
	a.Revenue = rev
	a.Profit = rev - cost
	if rev > 0 {
		a.MarginPct = ptr(round1(float64(rev-cost) / float64(rev) * 100))
	}
	if qty > 0 && rev > 0 {
		a.AvgPrice = int64(math.Round(float64(rev) * pr.scale / float64(qty)))
	}
	if s.SalePrice > 0 && s.CostPrice > 0 {
		a.ListMarginPct = ptr(round1(float64(s.SalePrice-s.CostPrice) / float64(s.SalePrice) * 100))
	}

	// ---- velocity over available days only
	if pr.availDays > 0 {
		a.velBase = float64(qty) / float64(pr.availDays)
		if a.velBase < 0 {
			a.velBase = 0
		}
	}
	a.Velocity = round2(a.disp(a.velBase))
	if s.Stock <= 0 {
		a.DaysOfCover = ptr(0.0)
	} else if a.velBase > 0 {
		a.DaysOfCover = ptr(round1(float64(s.Stock) / a.velBase))
	}

	pr.trend(&a)
	pr.weekday(&a)
	pr.xyz(&a)
	pr.cycle(&a)
	pr.sinceLast(&a)
	pr.margins(&a)
	if pr.negDays > 0 {
		a.DataGaps = append(a.DataGaps, "negative_stock_reconstructed")
	}
	if s.CostPrice <= 0 && qty > 0 {
		a.DataGaps = append(a.DataGaps, "cost_price_missing")
	}
	a.classify(pr)
	a.Expiry = ExpiryEstimate(s, p, &a)
	a.Promo = Promo(s, p, &a)
	return a
}

func mulDiv(a, b, d int64) int64 {
	if d == 0 {
		return 0
	}
	return int64(math.Round(float64(a) * float64(b) / float64(d)))
}

// trend compares the recent third (at least 14 days) with the earlier part, only over available days, with a
// Welch t-test guard so that noise on a clumpy seller is not reported as a trend.
func (pr *prepared) trend(a *ProductAnalysis) {
	W := len(pr.days)
	R := W / 3
	if R < 14 {
		R = 14
	}
	if R > W/2 {
		R = W / 2
	}
	if R < 7 {
		return
	}
	var recent, earlier []float64
	for i, d := range pr.days {
		if !d.avail {
			continue
		}
		if i >= W-R {
			recent = append(recent, float64(d.qty))
		} else {
			earlier = append(earlier, float64(d.qty))
		}
	}
	if len(recent) < 7 || len(earlier) < 7 {
		return
	}
	m1, v1 := meanVar(recent)
	m2, v2 := meanVar(earlier)
	a.VelocityRecent = ptr(round2(a.disp(m1)))
	a.VelocityEarlier = ptr(round2(a.disp(m2)))
	a.Trend = TrendFlat
	if m2 <= 0 {
		if m1 > 0 && len(pr.saleDays) >= MinSaleDays {
			a.Trend = TrendUp
		}
		return
	}
	rel := (m1 - m2) / m2
	a.TrendChangePct = ptr(round1(rel * 100))
	se := math.Sqrt(v1/float64(len(recent)) + v2/float64(len(earlier)))
	t := math.Inf(1)
	if se > 0 {
		t = math.Abs(m1-m2) / se
	}
	if math.Abs(rel) >= TrendMinRel && t >= TrendMinT {
		if rel > 0 {
			a.Trend = TrendUp
		} else {
			a.Trend = TrendDown
		}
	}
}

// weekday builds the day-of-week index (mean demand per weekday / overall mean) when the data supports it.
func (pr *prepared) weekday(a *ProductAnalysis) {
	if pr.availDays < WeekdayMinAvail || len(pr.saleDays) < WeekdayMinSaleDays {
		return
	}
	var sum [7]float64
	var cnt [7]int
	total, n := 0.0, 0
	for _, d := range pr.days {
		if !d.avail {
			continue
		}
		w := Weekday(d.day)
		sum[w] += float64(d.qty)
		cnt[w]++
		total += float64(d.qty)
		n++
	}
	if n == 0 || total <= 0 {
		return
	}
	for w := 0; w < 7; w++ {
		if cnt[w] < 4 {
			return
		}
	}
	mean := total / float64(n)
	idx := make([]float64, 7)
	for w := 0; w < 7; w++ {
		idx[w] = round2(sum[w] / float64(cnt[w]) / mean)
	}
	a.WeekdayIndex = idx
}

// xyz classes demand variability by the coefficient of variation of availability-scaled weekly demand.
func (pr *prepared) xyz(a *ProductAnalysis) {
	var weekly []float64
	for i := 0; i+7 <= len(pr.days); i += 7 {
		av, q := 0, int64(0)
		for _, d := range pr.days[i : i+7] {
			if d.avail {
				av++
			}
			q += d.qty
		}
		if av >= 4 {
			weekly = append(weekly, float64(q)/float64(av)*7)
		}
	}
	if len(weekly) < XYZMinWeeks {
		return
	}
	m, v := meanVar(weekly)
	if m <= 0 {
		return
	}
	cv := math.Sqrt(v) / m
	switch {
	case cv < XYZXMax:
		a.XYZ = "X"
	case cv < XYZYMax:
		a.XYZ = "Y"
	default:
		a.XYZ = "Z"
	}
}

// cycle: robust median of inter-sale gaps (stock-out days inside a gap do not count), blended with the intake
// interval when there are at least 3 intake days.
func (pr *prepared) cycle(a *ProductAnalysis) {
	sd := pr.saleDays
	if len(sd) < 3 {
		return
	}
	var gaps []float64
	for i := 1; i < len(sd); i++ {
		g := sd[i] - sd[i-1] - pr.unavailableBetween(sd[i-1], sd[i])
		if g < 1 {
			g = 1
		}
		gaps = append(gaps, float64(g))
	}
	if len(gaps) > 20 {
		gaps = gaps[len(gaps)-20:]
	}
	c := median(gaps)
	a.CycleSource = CycleSales
	days := map[int]bool{}
	for _, in := range pr.s.Intakes {
		if in.Qty > 0 {
			days[in.Day] = true
		}
	}
	if len(days) >= 3 {
		ds := make([]int, 0, len(days))
		for d := range days {
			ds = append(ds, d)
		}
		sortInts(ds)
		var ig []float64
		for i := 1; i < len(ds); i++ {
			ig = append(ig, float64(ds[i]-ds[i-1]))
		}
		ic := math.Min(median(ig), IntakeCycleCapMult*c)
		c = (1-IntakeCycleWeight)*c + IntakeCycleWeight*ic
		a.CycleSource = CycleSalesAndStock
	}
	a.cycle = c
	a.OwnCycleDays = ptr(round1(c))
}

func sortInts(x []int) {
	for i := 1; i < len(x); i++ {
		for j := i; j > 0 && x[j-1] > x[j]; j-- {
			x[j-1], x[j] = x[j], x[j-1]
		}
	}
}

// sinceLast: days since the last sale, minus stock-out days after it (a product that was not on the shelf did not
// "fail to sell").
func (pr *prepared) sinceLast(a *ProductAnalysis) {
	last, ok := 0, false
	if n := len(pr.saleDays); n > 0 {
		last, ok = pr.saleDays[n-1], true
	}
	if pr.s.HasLastSale && pr.s.LastSaleDay > last {
		last, ok = pr.s.LastSaleDay, true
	}
	if !ok {
		return
	}
	raw := pr.p.Today - last
	if raw < 0 {
		raw = 0
	}
	eff := raw - pr.unavailableBetween(last, pr.p.Today)
	if eff < 0 {
		eff = 0
	}
	a.hasSince, a.dSince = true, eff
	a.DaysSinceLast = ptr(raw)
	a.LastSaleDate = DayString(last)
}

// margins computes the realized margin of the recent and earlier halves (margin_leak: "margin dropped").
func (pr *prepared) margins(a *ProductAnalysis) {
	W := len(pr.days)
	var r1, c1, r2, c2 int64
	for i, d := range pr.days {
		if i >= W/2 {
			r1 += d.rev
			c1 += d.cost
		} else {
			r2 += d.rev
			c2 += d.cost
		}
	}
	if r1 > 0 && r2 > 0 && pr.availDays >= 28 {
		a.marginRecent = ptr(float64(r1-c1) / float64(r1) * 100)
		a.marginEarlier = ptr(float64(r2-c2) / float64(r2) * 100)
	}
}

// classify assigns the relative status. See the constants for the thresholds.
func (a *ProductAnalysis) classify(pr *prepared) {
	a.Confidence = ConfLow
	// pace unknown: too few sale days
	if len(pr.saleDays) < MinSaleDays || pr.availDays < MinAvailDays {
		a.Status = StatusInsufficient
		a.StatusReason = "few_sales"
		if a.stockBase > 0 && a.hasSince && float64(a.dSince) >= InactiveFloorDays && a.dSince >= 1 {
			a.Status, a.StatusReason, a.Confidence = StatusDead, "no_sales_long_inactivity", ConfMedium
		} else if a.stockBase > 0 && !a.hasSince && len(pr.saleDays) == 0 && pr.availDays >= int(InactiveFloorDays) {
			a.Status, a.StatusReason, a.Confidence = StatusDead, "never_sold_in_window", ConfMedium
		}
		return
	}
	c := a.cycle
	if c < 1 {
		c = 1
	}
	r := math.Inf(1)
	if a.hasSince {
		r = float64(a.dSince) / c
	}
	cover := math.Inf(1)
	if a.DaysOfCover != nil {
		cover = *a.DaysOfCover
	}
	d := float64(a.dSince)
	stock := a.stockBase > 0
	switch {
	case stock && r > DeadMultiple && d >= DeadFloorDays:
		a.Status, a.StatusReason = StatusDead, "no_sale_over_6_cycles"
	case stock && r > StagnantMultiple && d >= StagnantFloorDays && cover > math.Max(2*c, StagnantMinCover):
		a.Status, a.StatusReason = StatusStagnant, "no_sale_over_3_cycles_long_cover"
	case r > SlowMultiple || (a.Trend == TrendDown && r > 1):
		a.Status, a.StatusReason = StatusSlow, "late_vs_own_cycle_or_falling"
	case a.Trend == TrendUp && r <= 1:
		a.Status, a.StatusReason = StatusFast, "accelerating_vs_own_pace"
	default:
		a.Status, a.StatusReason = StatusNormal, "within_own_cycle"
	}
	switch {
	case len(pr.saleDays) >= 20 && pr.availDays >= 45:
		a.Confidence = ConfHigh
	case len(pr.saleDays) >= 10:
		a.Confidence = ConfMedium
	}
}
