package analytics

import "math"

// Promotion parameters.
const (
	PromoMinCoverDays   = 30.0 // long cover: >= max(30 days, 3 own cycles)
	PromoCoverCycles    = 3.0
	PromoHealthyMargin  = 15.0 // % list margin considered healthy
	PromoMinDiscountPct = 3.0  // below this there is no room worth a promotion
	PromoMaxDiscountPct = 30.0 // never suggest more than 30%
	PromoKeepMarginPct  = 2.0  // keep >= 2% margin over cost (0 when expiry risk is high: clear the stock)
)

// PromoCandidate is a suggested discount band for a slow-moving, well-stocked product. The band never goes
// below the unit cost (margin >= 0).
type PromoCandidate struct {
	Reason        string        `json:"reason"` // long_cover_healthy_margin | expiry_risk
	DiscountLow   float64       `json:"discount_pct_low"`
	DiscountHigh  float64       `json:"discount_pct_high"`
	PriceHigh     int64         `json:"price_at_low_discount"`
	PriceLow      int64         `json:"price_at_high_discount"`
	MarginAtLow   float64       `json:"margin_pct_at_high_discount"`
	DaysOfCover   float64       `json:"days_of_cover"`
	WhatIfLow     *WhatIfResult `json:"whatif_low_discount,omitempty"`
	WhatIfHigh    *WhatIfResult `json:"whatif_high_discount,omitempty"`
	TiedCapitalUZ int64         `json:"capital_at_cost"`
}

// Promo decides whether a product is a promotion candidate and computes the discount band. a must come from
// Analyze for the same series.
func Promo(s Series, p Params, a *ProductAnalysis) *PromoCandidate {
	if a.Status == StatusInsufficient || a.Status == StatusFast || a.stockBase <= 0 || a.DaysOfCover == nil || s.SalePrice <= 0 {
		return nil
	}
	cover := *a.DaysOfCover
	longCover := cover >= math.Max(PromoMinCoverDays, PromoCoverCycles*math.Max(a.cycle, 1))
	if a.Status == StatusDead || a.Status == StatusStagnant {
		longCover = true
	}
	if !longCover {
		return nil
	}
	expiryHigh := a.Expiry != nil && a.Expiry.Risk == RiskHigh
	healthy := a.ListMarginPct != nil && *a.ListMarginPct >= PromoHealthyMargin
	if !healthy && !expiryHigh {
		return nil
	}
	cost := float64(s.CostPrice)
	price := float64(s.SalePrice)
	keep := PromoKeepMarginPct / 100
	if expiryHigh {
		keep = 0
	}
	// largest discount with price*(1-d) >= cost*(1+keep) (cost unknown (0): refuse to suggest anything deep)
	if cost <= 0 {
		return nil
	}
	dMax := 1 - cost*(1+keep)/price
	dMax = math.Min(dMax, PromoMaxDiscountPct/100)
	if dMax*100 < PromoMinDiscountPct {
		return nil
	}
	dMinPct := math.Max(PromoMinDiscountPct, math.Floor(dMax*100/3))
	dMaxPct := math.Floor(dMax * 100)
	if dMaxPct < dMinPct {
		dMaxPct = dMinPct
	}
	pc := &PromoCandidate{
		Reason: "long_cover_healthy_margin", DiscountLow: dMinPct, DiscountHigh: dMaxPct, DaysOfCover: cover,
		PriceHigh: int64(math.Round(price * (1 - dMinPct/100))), PriceLow: int64(math.Round(price * (1 - dMaxPct/100))),
		TiedCapitalUZ: a.StockValue,
	}
	if expiryHigh {
		pc.Reason = "expiry_risk"
	}
	// the rounded price must still cover the cost
	if float64(pc.PriceLow) < cost {
		pc.PriceLow = int64(math.Ceil(cost))
	}
	pc.MarginAtLow = round1((float64(pc.PriceLow) - cost) / float64(pc.PriceLow) * 100)
	w1 := WhatIf(s, p, pc.PriceHigh)
	w2 := WhatIf(s, p, pc.PriceLow)
	if w1.Status == WhatIfOK {
		pc.WhatIfLow = &w1
	}
	if w2.Status == WhatIfOK {
		pc.WhatIfHigh = &w2
	}
	return pc
}
