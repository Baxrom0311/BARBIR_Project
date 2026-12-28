package models

import (
	"encoding/json"
	"sort"
	"strings"
)

// CafeReportTopCombos is how many combos CafeReport.TopCombos keeps.
const CafeReportTopCombos = 5

// CafeReport is the owner's Telegram /kafe report for the order days From..To (Asia/Tashkent, inclusive). The embedded
// CafePeriodStats is exactly GET /api/v1/cafe/stats for the window (refunds netted, TOP-10 by quantity); the rest are
// extras that only the bot shows.
type CafeReport struct {
	CafePeriodStats
	// TopByRevenue: the dishes with the highest net revenue (at most CafeTopDishLimit).
	TopByRevenue []CafeTopDish `json:"top_by_revenue"`
	// TopCombos: sold combo products (cafe_config kind "combo"), most sold first (at most CafeReportTopCombos).
	TopCombos []CafeTopDish `json:"top_combos"`
	// CancelledOrders: orders of the window fully refunded (left out of Orders / RevenueUZS).
	CancelledOrders int64 `json:"cancelled_orders"`
	// Refunds / RefundsUZS: refund sales linked (refund_of_sale_id) to orders of the window, and their money as a
	// positive amount. Refunds of orders from other days count on their order's day.
	Refunds    int64 `json:"refunds"`
	RefundsUZS int64 `json:"refunds_uzs"`
	// BonusEarned / BonusSpent: loyalty earn entries (sum) and spend entries (as a positive sum) created in the
	// window (Tashkent day of created_at). Reversals are not counted.
	BonusEarned int64 `json:"bonus_earned"`
	BonusSpent  int64 `json:"bonus_spent"`
	// WaiterCalls / BillCalls: guest calls from table QR cards created in the window. The server keeps calls only
	// for 48 hours, so these are complete only for today and yesterday.
	WaiterCalls int64 `json:"waiter_calls"`
	BillCalls   int64 `json:"bill_calls"`
	// Prep: kitchen preparation times of tickets marked ready in the window (event cafe_prep_time; kitchen screen
	// module only). Count 0 = no data.
	Prep CafePrepStats `json:"prep"`
}

// FinishCafeReport fills the dish lists from the per-product sums of the window (all products, refunds netted):
// the embedded stats get TOP-10 by quantity via Finish, TopByRevenue the TOP-10 by revenue, TopCombos the products
// whose id is in combos.
func (r *CafeReport) FinishCafeReport(dishes []CafeTopDish, combos map[string]bool) {
	r.Finish(dishes)
	byRev := make([]CafeTopDish, 0, len(dishes))
	var comboRows []CafeTopDish
	for _, d := range dishes {
		if d.Qty <= 0 {
			continue
		}
		if d.RevenueUZS > 0 {
			byRev = append(byRev, d)
		}
		if combos[d.ProductID] {
			comboRows = append(comboRows, d)
		}
	}
	sort.SliceStable(byRev, func(i, j int) bool {
		if byRev[i].RevenueUZS != byRev[j].RevenueUZS {
			return byRev[i].RevenueUZS > byRev[j].RevenueUZS
		}
		if byRev[i].Qty != byRev[j].Qty {
			return byRev[i].Qty > byRev[j].Qty
		}
		return byRev[i].Name < byRev[j].Name
	})
	if len(byRev) > CafeTopDishLimit {
		byRev = byRev[:CafeTopDishLimit]
	}
	sort.SliceStable(comboRows, func(i, j int) bool {
		if comboRows[i].Qty != comboRows[j].Qty {
			return comboRows[i].Qty > comboRows[j].Qty
		}
		if comboRows[i].RevenueUZS != comboRows[j].RevenueUZS {
			return comboRows[i].RevenueUZS > comboRows[j].RevenueUZS
		}
		return comboRows[i].Name < comboRows[j].Name
	})
	if len(comboRows) > CafeReportTopCombos {
		comboRows = comboRows[:CafeReportTopCombos]
	}
	if comboRows == nil {
		comboRows = []CafeTopDish{}
	}
	r.TopByRevenue = byRev
	r.TopCombos = comboRows
}

// PeakHour is the local hour with the most orders (-1 without orders; ties go to the earlier hour).
func (s CafePeriodStats) PeakHour() int {
	best, bestN := -1, int64(0)
	for h, n := range s.Hourly {
		if n > bestN {
			best, bestN = h, n
		}
	}
	return best
}

// CafeDishDay is one order day of a dish (/taom): net quantity and revenue (refunds netted on the order's day).
type CafeDishDay struct {
	Day        string `json:"day"`
	Qty        int64  `json:"qty"`
	RevenueUZS int64  `json:"revenue_uzs"`
}

// CafeDishReport is the /taom reply for one product: its sales on each day From..To (every day present, zeros
// included, oldest first) and whether it is on today's stop-list.
type CafeDishReport struct {
	ProductID string        `json:"product_id"`
	Name      string        `json:"name"`
	SalePrice int64         `json:"sale_price"`
	Unit      string        `json:"unit"`
	Stopped   bool          `json:"stopped"`
	Days      []CafeDishDay `json:"days"`
}

// CafeDishMatches is how many products /taom reports for one query.
const CafeDishMatches = 3

// DishStopActive reports whether a dish's stop-list entity (cafe_config kind "stop", data not null) stops it today:
// the stop_list module must be on in the shop profile, and the stop counts only on its own Tashkent day unless the
// profile keeps stops overnight (the QR menu's rule).
func DishStopActive(features, stopData json.RawMessage, today string) bool {
	var probe struct {
		StopList          bool `json:"stop_list"`
		StopKeepOvernight bool `json:"stop_keep_overnight"`
	}
	if len(features) > 0 {
		_ = json.Unmarshal(features, &probe)
	}
	if !probe.StopList || len(stopData) == 0 || strings.TrimSpace(string(stopData)) == "null" {
		return false
	}
	return stopActive(stopData, today, probe.StopKeepOvernight)
}

// RankDishMatches orders product candidates for a /taom query: an exact (case-insensitive) name match first, then
// names starting with the query, then the rest, each by name; at most CafeDishMatches. An exact match alone wins.
func RankDishMatches(query string, names map[string]string) []string {
	q := strings.ToLower(strings.TrimSpace(query))
	type cand struct {
		id, name string
		rank     int
	}
	var cs []cand
	for id, n := range names {
		ln := strings.ToLower(strings.TrimSpace(n))
		if q == "" || !strings.Contains(ln, q) {
			continue
		}
		rank := 2
		if ln == q {
			rank = 0
		} else if strings.HasPrefix(ln, q) {
			rank = 1
		}
		cs = append(cs, cand{id, n, rank})
	}
	sort.Slice(cs, func(i, j int) bool {
		if cs[i].rank != cs[j].rank {
			return cs[i].rank < cs[j].rank
		}
		if cs[i].name != cs[j].name {
			return cs[i].name < cs[j].name
		}
		return cs[i].id < cs[j].id
	})
	var out []string
	for _, c := range cs {
		if c.rank != 0 && len(out) > 0 && cs[0].rank == 0 {
			break
		}
		out = append(out, c.id)
		if len(out) >= CafeDishMatches {
			break
		}
	}
	return out
}
