package analytics

import (
	"fmt"
	"math"
)

// Insight is one typed, evidence-backed finding. Text is template based (no AI). Impact is an estimated so'm
// amount used only for ordering.
type Insight struct {
	Type        string         `json:"type"`
	ProductID   string         `json:"product_id"`
	ProductName string         `json:"product_name"`
	Severity    string         `json:"severity"`
	Confidence  string         `json:"confidence"`
	Title       string         `json:"title"`
	Action      string         `json:"action"`
	Evidence    map[string]any `json:"evidence"`
	Impact      int64          `json:"impact_uzs"`
}

// Insight parameters.
const (
	ReorderCoverDays   = 3.0 // reorder when cover <= max(3 days, own cycle)
	OverstockMinCover  = 60.0
	OverstockCycleMult = 4.0
	MarginDropPP       = 5.0 // margin dropped by >= 5 percentage points between the halves
	WhatIfRaisePct     = 5.0 // the "try +5%" probe of price_whatif_opportunity
	ReorderTargetDays  = 14.0
)

// BuildInsights derives the typed insight list. It never raises advice for insufficient_data products, except
// data_gap (which is about the data, not the product).
func BuildInsights(ps []ProductAnalysis, p Params) []Insight {
	var out []Insight
	add := func(i Insight) { out = append(out, i) }
	for i := range ps {
		a := &ps[i]
		base := func(t, sev, conf, title, action string, ev map[string]any, impact int64) Insight {
			ev["unit"] = a.Unit
			return Insight{Type: t, ProductID: a.ProductID, ProductName: a.Name, Severity: sev, Confidence: conf,
				Title: title, Action: action, Evidence: ev, Impact: impact}
		}
		for _, g := range a.DataGaps {
			switch g {
			case "negative_stock_reconstructed":
				add(base(InsDataGap, SevInfo, ConfMedium, a.Name+": ombor hisobida nomuvofiqlik",
					"Qoldiq tarixi manfiyga tushgan: ba'zi kirim yoki tuzatishlar tizimga kirmagan. Inventarizatsiya o'tkazib, qoldiqni tuzating — shundan keyin tahlil aniqroq bo'ladi.",
					map[string]any{"stock": round1(a.StockDisplay)}, 0))
			case "cost_price_missing":
				add(base(InsDataGap, SevInfo, ConfHigh, a.Name+": tannarx kiritilmagan",
					"Mahsulot sotilmoqda, lekin tannarxi 0. Kirim orqali tannarxni kiriting — foyda va chegirma chegarasi shundan hisoblanadi.",
					map[string]any{"revenue": a.Revenue}, 0))
			}
		}
		if a.Status == StatusInsufficient {
			continue
		}
		cover := math.Inf(1)
		if a.DaysOfCover != nil {
			cover = *a.DaysOfCover
		}
		c := math.Max(a.cycle, 1)

		switch a.Status {
		case StatusDead:
			add(base(InsDeadStock, SevCritical, a.Confidence, a.Name+": o'lik zaxira",
				fmt.Sprintf("%s kundan beri sotilmayapti; qoldiq %s (tannarxda %s so'm band). Aksiya, qaytarish yoki hisobdan chiqarishni ko'rib chiqing; yangi buyurtma bermang.",
					num(float64(a.dSince)), qtyText(a, a.StockDisplay), uzs(a.StockValue)),
				map[string]any{"days_since_last_sale": a.dSince, "stock": round1(a.StockDisplay), "capital_at_cost": a.StockValue, "own_cycle_days": cyclePtr(a)}, a.StockValue))
		case StatusStagnant:
			add(base(InsStagnant, SevWarning, a.Confidence, a.Name+": sotuv to'xtab qoldi",
				fmt.Sprintf("Odatda har %s kunda sotilardi, lekin %s kundan beri sotilmadi. Qoldiq %s (tannarxda %s so'm). Chegirma yoki ko'rgazmada joyini almashtirishni sinab ko'ring.",
					num(c), num(float64(a.dSince)), qtyText(a, a.StockDisplay), uzs(a.StockValue)),
				map[string]any{"days_since_last_sale": a.dSince, "own_cycle_days": cyclePtr(a), "stock": round1(a.StockDisplay), "capital_at_cost": a.StockValue}, a.StockValue/2))
		}

		// reorder
		if a.velBase > 0 && (a.Status == StatusFast || a.Status == StatusNormal || a.Status == StatusSlow) {
			if a.stockBase <= 0 {
				sug := a.disp(math.Ceil(a.velBase * ReorderTargetDays))
				add(base(InsReorderSoon, SevCritical, a.Confidence, a.Name+": tugagan",
					fmt.Sprintf("Mahsulot tugagan, lekin kuniga o'rtacha %s sotilardi. Taxminan %s buyurtma qiling.", qtyText(a, a.Velocity), qtyText(a, round1(sug))),
					map[string]any{"stock": 0, "velocity_per_day": a.Velocity, "suggested_qty": round1(sug)}, a.dailyRevenue()*int64(c)))
			} else if cover <= math.Max(ReorderCoverDays, c) {
				sug := a.disp(math.Max(math.Ceil(a.velBase*ReorderTargetDays)-float64(a.stockBase), 0))
				sev := SevWarning
				if cover <= ReorderCoverDays {
					sev = SevCritical
				}
				add(base(InsReorderSoon, sev, a.Confidence, a.Name+": tez orada tugaydi",
					fmt.Sprintf("Zaxira taxminan %s kunga yetadi (kuniga ~%s sotiladi). %s kunlik zaxira uchun taxminan %s buyurtma qiling.",
						num(cover), qtyText(a, a.Velocity), num(ReorderTargetDays), qtyText(a, round1(sug))),
					map[string]any{"days_of_cover": cover, "stock": round1(a.StockDisplay), "velocity_per_day": a.Velocity, "own_cycle_days": cyclePtr(a), "suggested_qty": round1(sug)},
					a.dailyRevenue()*int64(c)))
			}
		}
		// overstock (dead/stagnant have their own insight)
		if a.velBase > 0 && a.Status != StatusDead && a.Status != StatusStagnant && a.stockBase > 0 &&
			cover >= math.Max(OverstockMinCover, OverstockCycleMult*c) {
			add(base(InsOverstock, SevWarning, a.Confidence, a.Name+": zaxira ortiqcha",
				fmt.Sprintf("Zaxira %s kunga yetadi (o'z aylanish davri ~%s kun). Yangi buyurtmani to'xtating; tannarxda %s so'm mablag' band.",
					num(cover), num(c), uzs(a.StockValue)),
				map[string]any{"days_of_cover": cover, "own_cycle_days": cyclePtr(a), "stock": round1(a.StockDisplay), "capital_at_cost": a.StockValue}, a.StockValue/3))
		}
		// expiry
		if a.Expiry != nil && a.Expiry.Risk != RiskNone {
			sev := SevWarning
			if a.Expiry.Risk == RiskHigh {
				sev = SevCritical
			}
			conf := ConfLow
			if a.Expiry.ClassSource == "ai" {
				conf = ConfMedium
			}
			add(base(InsExpiryRisk, sev, conf, a.Name+": muddati o'tish xavfi (taxminiy)",
				fmt.Sprintf("Taxminan %s muddati o'tishi mumkin (eng eski partiya %s kunlik, taxminiy saqlash muddati %s kun). Yaroqlilik sanasi kiritilmagan, bu kirim sanasiga asoslangan taxmin — javonni tekshiring.",
					qtyText(a, a.Expiry.UnitsAtRisk), num(float64(a.Expiry.OldestAgeDays)), num(a.Expiry.ShelfLifeDays)),
				map[string]any{"units_at_risk": a.Expiry.UnitsAtRisk, "oldest_age_days": a.Expiry.OldestAgeDays, "shelf_life_days": a.Expiry.ShelfLifeDays,
					"at_risk_pct": a.Expiry.AtRiskPct, "class": a.Expiry.Class, "class_source": a.Expiry.ClassSource},
				int64(a.Expiry.UnitsAtRisk*float64(a.CostPrice))))
		}
		// promotion
		if a.Promo != nil {
			pc := a.Promo
			txt := fmt.Sprintf("Chegirmani %s dan %s gacha sinab ko'ring (narx %s — %s so'm, tannarxdan past emas).",
				pctText(pc.DiscountLow), pctText(pc.DiscountHigh), uzs(pc.PriceLow), uzs(pc.PriceHigh))
			ev := map[string]any{"days_of_cover": pc.DaysOfCover, "discount_pct_low": pc.DiscountLow, "discount_pct_high": pc.DiscountHigh,
				"price_low": pc.PriceLow, "price_high": pc.PriceHigh, "margin_pct_at_max_discount": pc.MarginAtLow, "reason": pc.Reason, "capital_at_cost": pc.TiedCapitalUZ}
			if w := pc.WhatIfHigh; w != nil && w.ProfitChange != nil {
				txt += fmt.Sprintf(" Kutilayotgan foyda o'zgarishi: %s … %s so'm/kun (ishonch: past, taxminiy).", uzs(int64(w.ProfitChange.Low)), uzs(int64(w.ProfitChange.High)))
				ev["profit_change_per_day_low"] = int64(w.ProfitChange.Low)
				ev["profit_change_per_day_high"] = int64(w.ProfitChange.High)
			}
			sev := SevInfo
			if pc.Reason == "expiry_risk" {
				sev = SevWarning
			}
			add(base(InsPromoCandidate, sev, ConfLow, a.Name+": aksiya uchun nomzod", txt, ev, pc.TiedCapitalUZ/4))
		}
		// margin leak
		if a.Revenue > 0 {
			below := a.Profit < 0 || (a.SalePrice > 0 && a.CostPrice > 0 && a.SalePrice < a.CostPrice)
			dropped := a.marginRecent != nil && a.marginEarlier != nil && *a.marginEarlier-*a.marginRecent >= MarginDropPP
			if below {
				loss := -a.Profit
				if loss < 0 {
					loss = 0
				}
				add(base(InsMarginLeak, SevCritical, ConfHigh, a.Name+": tannarxdan past sotilmoqda",
					fmt.Sprintf("Sotuv narxi (%s so'm) tannarxdan (%s so'm) past yoki davr foydasi manfiy (%s so'm). Narxni tekshiring.", uzs(a.SalePrice), uzs(a.CostPrice), uzs(a.Profit)),
					map[string]any{"sale_price": a.SalePrice, "cost_price": a.CostPrice, "profit": a.Profit, "margin_pct": ptrVal(a.MarginPct)}, loss))
			} else if dropped {
				add(base(InsMarginLeak, SevWarning, ConfMedium, a.Name+": marja tushib ketdi",
					fmt.Sprintf("Marja %s dan %s ga tushdi: tannarx oshgan, lekin sotuv narxi o'zgarmagan bo'lishi mumkin. Narxni qayta ko'rib chiqing.", pctText(*a.marginEarlier), pctText(*a.marginRecent)),
					map[string]any{"margin_pct_earlier": round1(*a.marginEarlier), "margin_pct_recent": round1(*a.marginRecent)}, a.Profit/10))
			}
		}
	}
	out = append(out, whatIfInsights(ps, p)...)
	sortInsights(out)
	return out
}

func cyclePtr(a *ProductAnalysis) float64 {
	if a.OwnCycleDays == nil {
		return 0
	}
	return *a.OwnCycleDays
}

func ptrVal(p *float64) float64 {
	if p == nil {
		return 0
	}
	return *p
}

// AvgPriceOrList is the average realised price, or the list price when nothing sold.
func (a *ProductAnalysis) AvgPriceOrList() int64 {
	if a.AvgPrice > 0 {
		return a.AvgPrice
	}
	return a.SalePrice
}

// whatIfInsights: price_whatif_opportunity from the product's OWN price history only: when a +5% probe gives a
// profit range that is positive at both ends with at least medium confidence.
func whatIfInsights(ps []ProductAnalysis, p Params) []Insight {
	var out []Insight
	for i := range ps {
		a := &ps[i]
		if a.Status == StatusInsufficient || a.SalePrice <= 0 || a.CostPrice <= 0 || a.s == nil || a.SaleDays < 20 {
			continue
		}
		np := int64(math.Round(float64(a.SalePrice) * (1 + WhatIfRaisePct/100)))
		w := WhatIf(*a.s, p, np)
		if w.Status != WhatIfOK || w.Source != "own_history" || w.Confidence == ConfLow || w.ProfitChange == nil || w.ProfitChange.Low <= 0 {
			continue
		}
		out = append(out, Insight{Type: InsPriceWhatIf, ProductID: a.ProductID, ProductName: a.Name, Severity: SevInfo, Confidence: w.Confidence,
			Title: a.Name + ": narxni biroz oshirish foyda keltirishi mumkin",
			Action: fmt.Sprintf("Narxni %s so'mga (+%s) ko'tarish talabni %s dan %s gacha o'zgartirishi, foydani esa %s … %s so'm/kun ga o'zgartirishi mumkin (o'z narx tarixingizdan baholandi; kafolat emas). Avval kichik sinab ko'ring.",
				uzs(np), pctText(WhatIfRaisePct), pctText(w.UnitsChange.Low), pctText(w.UnitsChange.High), uzs(int64(w.ProfitChange.Low)), uzs(int64(w.ProfitChange.High))),
			Evidence: map[string]any{"new_price": np, "price_change_pct": WhatIfRaisePct, "units_change_pct_low": w.UnitsChange.Low, "units_change_pct_high": w.UnitsChange.High,
				"profit_change_per_day_low": int64(w.ProfitChange.Low), "profit_change_per_day_high": int64(w.ProfitChange.High),
				"elasticity_low": round2(w.Elasticity.Low), "elasticity_high": round2(w.Elasticity.High), "unit": a.Unit},
			Impact: int64(w.ProfitChange.Low) * 30})
	}
	return out
}

// dailyRevenue is the average so'm sold per day (velocity x price).
func (a *ProductAnalysis) dailyRevenue() int64 {
	return int64(math.Round(a.velBase * float64(a.AvgPriceOrList()) / priceScale(a.IsWeighed)))
}
