package analytics

import (
	"fmt"
	"math"
	"sort"
)

// What-if parameters.
const (
	MinLevels          = 3    // distinct price levels needed for an own-history elasticity
	MinLevelSellDays   = 7    // selling days per level
	LevelMergeRatio    = 1.03 // prices within 3% are one level
	MaxPriceMovePct    = 50.0 // refuse proposals more than 50% away from the current price
	PriorElasticityLo  = -2.0 // wide category prior for staple beverages / groceries
	PriorElasticityHi  = -0.3
	ElasticityFloor    = -6.0
	WhatIfMinSaleDays  = MinSaleDays
	WhatIfMinAvailDays = MinAvailDays
)

// WhatIf statuses.
const (
	WhatIfOK           = "ok"
	WhatIfInsufficient = "insufficient_data"
	WhatIfOutOfRange   = "out_of_range"
	WhatIfInvalid      = "invalid"
)

// Elasticity is the price elasticity of demand (always <= 0 here: raising the price never raises demand).
type Elasticity struct {
	Point  float64 `json:"point"`
	Low    float64 `json:"low"`
	High   float64 `json:"high"`
	Levels int     `json:"price_levels"`
	R2     float64 `json:"r2,omitempty"`
}

// Range is a closed [Low, High] interval; a what-if never returns a single number.
type Range struct {
	Low  float64 `json:"low"`
	High float64 `json:"high"`
}

// WhatIfResult is the answer for one proposed price.
type WhatIfResult struct {
	ProductID     string      `json:"product_id"`
	Status        string      `json:"status"` // ok | insufficient_data | out_of_range | invalid
	Reason        string      `json:"reason,omitempty"`
	Confidence    string      `json:"confidence,omitempty"`
	Source        string      `json:"source,omitempty"` // own_history | category_prior
	CurrentPrice  int64       `json:"current_price"`
	NewPrice      int64       `json:"new_price"`
	Unit          string      `json:"unit"`
	Elasticity    *Elasticity `json:"elasticity,omitempty"`
	UnitsPerDay   *Range      `json:"units_per_day,omitempty"` // display units per day at the new price
	UnitsNow      float64     `json:"units_per_day_now"`
	UnitsChange   *Range      `json:"units_change_pct,omitempty"`
	RevenuePerDay *Range      `json:"revenue_per_day,omitempty"`
	RevenueNow    int64       `json:"revenue_per_day_now"`
	ProfitPerDay  *Range      `json:"profit_per_day,omitempty"` // omitted when the cost price is unknown
	ProfitNow     int64       `json:"profit_per_day_now"`
	ProfitChange  *Range      `json:"profit_change_per_day,omitempty"`
	Assumptions   []string    `json:"assumptions"`
}

type level struct {
	price   float64 // median observed unit price (per sale unit / kg)
	days    int     // days at this level (sale days + carried zero-sale days)
	selling int
	qty     float64 // base units sold at the level
}

// priceLevels builds price levels from the product's own history. Each available day gets the price last
// observed (carried forward over zero-sale days; days before the first observation are skipped).
func (pr *prepared) priceLevels() []level {
	type obs struct {
		day   int
		price float64
	}
	var observed []obs
	for _, d := range pr.days {
		if d.avail && d.qty > 0 && d.rev > 0 {
			observed = append(observed, obs{d.day, float64(d.rev) * pr.scale / float64(d.qty)})
		}
	}
	if len(observed) == 0 {
		return nil
	}
	prices := make([]float64, len(observed))
	for i, o := range observed {
		prices[i] = o.price
	}
	sort.Float64s(prices)
	var centers []float64 // cluster starts
	for _, p := range prices {
		if len(centers) == 0 || p > centers[len(centers)-1]*LevelMergeRatio {
			centers = append(centers, p)
		}
	}
	levelOf := func(p float64) int {
		best, bd := 0, math.Inf(1)
		for i, c := range centers {
			if d := math.Abs(math.Log(p / c)); d < bd {
				best, bd = i, d
			}
		}
		return best
	}
	lv := make([]level, len(centers))
	samples := make([][]float64, len(centers))
	cur, oi := -1, 0
	for _, d := range pr.days {
		for oi < len(observed) && observed[oi].day <= d.day {
			if observed[oi].day == d.day {
				cur = levelOf(observed[oi].price)
				samples[cur] = append(samples[cur], observed[oi].price)
			}
			oi++
		}
		if !d.avail || cur < 0 {
			continue
		}
		lv[cur].days++
		if d.qty > 0 {
			lv[cur].selling++
		}
		lv[cur].qty += float64(d.qty)
	}
	out := lv[:0]
	for i, l := range lv {
		if l.days == 0 {
			continue
		}
		l.price = median(samples[i])
		out = append(out, l)
	}
	return out
}

// estimateElasticity runs a day-weighted log-log regression of mean demand per day on price across levels with
// enough selling days. ok=false when the data cannot support it.
func estimateElasticity(levels []level) (Elasticity, bool) {
	var xs, ys, ws []float64
	for _, l := range levels {
		if l.selling >= MinLevelSellDays && l.qty > 0 && l.price > 0 {
			xs = append(xs, math.Log(l.price))
			ys = append(ys, math.Log(l.qty/float64(l.days)))
			ws = append(ws, float64(l.days))
		}
	}
	n := len(xs)
	if n < MinLevels {
		return Elasticity{}, false
	}
	mw := 0.0
	for _, w := range ws {
		mw += w
	}
	mw /= float64(n)
	var sw, sx, sy float64
	for i := range xs {
		w := ws[i] / mw
		sw += w
		sx += w * xs[i]
		sy += w * ys[i]
	}
	mx, my := sx/sw, sy/sw
	var sxx, sxy, syy float64
	for i := range xs {
		w := ws[i] / mw
		sxx += w * (xs[i] - mx) * (xs[i] - mx)
		sxy += w * (xs[i] - mx) * (ys[i] - my)
		syy += w * (ys[i] - my) * (ys[i] - my)
	}
	if sxx < 1e-6 { // price spread under ~0.1%: nothing to learn
		return Elasticity{}, false
	}
	beta := sxy / sxx
	var rss float64
	for i := range xs {
		w := ws[i] / mw
		r := ys[i] - my - beta*(xs[i]-mx)
		rss += w * r * r
	}
	df := n - 2
	se := math.Sqrt(rss / float64(df) / sxx)
	half := tCrit(df) * se
	r2 := 0.0
	if syy > 0 {
		r2 = 1 - rss/syy
	}
	e := Elasticity{Point: beta, Low: beta - half, High: beta + half, Levels: n, R2: r2}
	return e, true
}

func clampElasticity(e Elasticity) Elasticity {
	cl := func(x float64) float64 { return math.Max(ElasticityFloor, math.Min(0, x)) }
	e.Point, e.Low, e.High = cl(e.Point), cl(e.Low), cl(e.High)
	return e
}

// WhatIf estimates the effect of selling at newPrice (per sale unit; per kg for weighed products) as RANGES.
// It refuses (insufficient_data) when the product has too little history and never returns a single promise.
func WhatIf(s Series, p Params, newPrice int64) WhatIfResult {
	p = p.normalized()
	pr := prepare(&s, p)
	res := WhatIfResult{ProductID: s.ProductID, NewPrice: newPrice, CurrentPrice: s.SalePrice, Unit: unitName(s.IsWeighed), Assumptions: []string{}}
	if newPrice <= 0 {
		res.Status, res.Reason = WhatIfInvalid, "price_not_positive"
		return res
	}
	if len(pr.saleDays) < WhatIfMinSaleDays || pr.availDays < WhatIfMinAvailDays {
		res.Status, res.Reason = WhatIfInsufficient, "few_sales"
		return res
	}
	var qty, rev int64
	for _, d := range pr.days {
		qty += d.qty
		rev += d.rev
	}
	if qty <= 0 {
		res.Status, res.Reason = WhatIfInsufficient, "no_net_sales"
		return res
	}
	p0 := float64(s.SalePrice)
	if p0 <= 0 {
		p0 = float64(rev) * pr.scale / float64(qty)
		res.CurrentPrice = int64(math.Round(p0))
	}
	move := (float64(newPrice)/p0 - 1) * 100
	if math.Abs(move) > MaxPriceMovePct {
		res.Status, res.Reason = WhatIfOutOfRange, "price_move_over_50pct"
		return res
	}
	v0 := float64(qty) / float64(pr.availDays) // base units per day
	cost := float64(s.CostPrice)

	levels := pr.priceLevels()
	el, ok := estimateElasticity(levels)
	res.Source = "own_history"
	conf := ConfLow
	if ok {
		el = clampElasticity(el)
		half := (el.High - el.Low) / 2
		minP, maxP := math.Inf(1), 0.0
		for _, l := range levels {
			if l.selling >= MinLevelSellDays {
				minP, maxP = math.Min(minP, l.price), math.Max(maxP, l.price)
			}
		}
		inside := float64(newPrice) >= minP*0.9 && float64(newPrice) <= maxP*1.1
		switch {
		case el.Levels >= 4 && half <= 0.5 && el.R2 >= 0.7 && inside:
			conf = ConfHigh
		case half <= 1.0 && el.R2 >= 0.4 && inside:
			conf = ConfMedium
		}
		res.Assumptions = append(res.Assumptions,
			fmt.Sprintf("Elastiklik mahsulotning o'z narx tarixidan baholandi (%d ta narx darajasi, har birida kamida %d sotuv kuni).", el.Levels, MinLevelSellDays))
		if !inside {
			res.Assumptions = append(res.Assumptions, "Taklif etilgan narx kuzatilgan narx oralig'idan tashqarida: natija ekstrapolyatsiya, ishonch pasaytirildi.")
		}
		res.Assumptions = append(res.Assumptions, "Narx o'zgarishi bilan bir paytda aksiya, mavsum yoki raqobat o'zgarmagan deb faraz qilindi; ular baholashni buzishi mumkin.")
	} else {
		res.Source = "category_prior"
		el = Elasticity{Point: (PriorElasticityLo + PriorElasticityHi) / 2, Low: PriorElasticityLo, High: PriorElasticityHi, Levels: len(levels)}
		res.Assumptions = append(res.Assumptions,
			"Mahsulotning o'z narx tarixi yetarli emas (kamida 3 ta narx darajasi, har birida 7 sotuv kuni kerak): keng kategoriya oralig'i ishlatildi.",
			"Oziq-ovqat va ichimliklar uchun elastiklik odatda -0,3 dan -2,0 gacha deb olindi (taxminiy).")
	}
	res.Confidence = conf
	res.Elasticity = &el
	res.Assumptions = append(res.Assumptions,
		"Narx oshsa talab oshmaydi deb olindi (elastiklik 0 dan katta emas).",
		"Hozirgi o'rtacha sotuv sur'ati (mavjud kunlar bo'yicha) o'zgarmagan sharoitda davom etadi.")

	ratio := float64(newPrice) / p0
	disp := func(b float64) float64 {
		if s.IsWeighed {
			return b / 1000
		}
		return b
	}
	qa, qb := v0*math.Pow(ratio, el.Low), v0*math.Pow(ratio, el.High)
	qlo, qhi := math.Min(qa, qb), math.Max(qa, qb)
	res.UnitsNow = round2(disp(v0))
	res.UnitsPerDay = &Range{round2(disp(qlo)), round2(disp(qhi))}
	res.UnitsChange = &Range{round1((qlo/v0 - 1) * 100), round1((qhi/v0 - 1) * 100)}
	perUnit := func(price float64) float64 { return price / pr.scale }
	r0 := perUnit(p0) * v0
	ra, rb := perUnit(float64(newPrice))*qlo, perUnit(float64(newPrice))*qhi
	res.RevenueNow = int64(math.Round(r0))
	res.RevenuePerDay = &Range{math.Round(math.Min(ra, rb)), math.Round(math.Max(ra, rb))}
	if cost > 0 {
		m1 := perUnit(float64(newPrice)) - perUnit(cost)
		pa, pb := m1*qlo, m1*qhi
		res.ProfitNow = int64(math.Round((perUnit(p0) - perUnit(cost)) * v0))
		lo, hi := math.Min(pa, pb), math.Max(pa, pb)
		res.ProfitPerDay = &Range{math.Round(lo), math.Round(hi)}
		res.ProfitChange = &Range{math.Round(lo) - float64(res.ProfitNow), math.Round(hi) - float64(res.ProfitNow)}
	} else {
		res.Assumptions = append(res.Assumptions, "Tannarx noma'lum: foyda diapazoni hisoblanmadi, faqat tushum.")
	}
	res.Status = WhatIfOK
	return res
}
