package models

import (
	"math"
	"sort"
)

// CafeStatsMaxDays is the longest from..to window of GET /api/v1/cafe/stats (both days included).
const CafeStatsMaxDays = 92

// CafeTopDishLimit is how many dishes CafePeriodStats.TopDishes keeps.
const CafeTopDishLimit = 10

// CafeTopDish is one row of the cafe TOP list: base units sold (dona; grams for weighed goods), revenue and
// profit (line_total / line_profit sums, so the unit_cost snapshot of every sale is used).
type CafeTopDish struct {
	ProductID  string `json:"product_id"`
	Name       string `json:"name"`
	Qty        int64  `json:"qty"`
	RevenueUZS int64  `json:"revenue_uzs"`
	ProfitUZS  int64  `json:"profit_uzs"`
}

// CafePeriodStats is the reply of GET /api/v1/cafe/stats: cafe orders whose order_day (Asia/Tashkent) is in
// [From, To]. A refund sale is never an order; refunds linked by refund_of_sale_id are netted out (fully refunded
// orders are left out, partly refunded ones count net). Money is whole so'm.
type CafePeriodStats struct {
	From             string `json:"from"`
	To               string `json:"to"`
	Orders           int64  `json:"orders"`
	RevenueUZS       int64  `json:"revenue_uzs"`
	AvgCheckUZS      int64  `json:"avg_check_uzs"`
	ServiceChargeUZS int64  `json:"service_charge_uzs"`
	ProfitUZS        int64  `json:"profit_uzs"`
	DineIn           int64  `json:"dine_in"`
	Takeaway         int64  `json:"takeaway"`
	Delivery         int64  `json:"delivery"`
	// ItemsQty is the number of base units on the orders; AvgItemsPerOrder = ItemsQty / Orders (one decimal).
	ItemsQty         int64   `json:"items_qty"`
	AvgItemsPerOrder float64 `json:"avg_items_per_order"`
	// KitchenFailed counts orders whose kitchen ticket did not print: the latest status from the sale or a later
	// cafe_kitchen_status event (the kassa prints after queueing the sale, so the result follows as its own event;
	// a successful reprint clears it).
	KitchenFailed int64 `json:"kitchen_failed"`
	// Hourly has 24 entries: orders per local (Tashkent) hour 0..23.
	Hourly    []int64       `json:"hourly"`
	TopDishes []CafeTopDish `json:"top_dishes"`
}

// NewCafePeriodStats returns empty stats for the window (24 zero hours, empty TOP list: never null in JSON).
func NewCafePeriodStats(from, to string) CafePeriodStats {
	return CafePeriodStats{From: from, To: to, Hourly: make([]int64, 24), TopDishes: []CafeTopDish{}}
}

// AddOrder counts one order (type, service charge, sale total and profit, kitchen status, local hour; hour < 0
// = unknown, not put on the hourly chart).
func (s *CafePeriodStats) AddOrder(orderType string, serviceCharge, total, profit int64, kitchenStatus string, hour int) {
	s.Orders++
	switch orderType {
	case OrderDineIn:
		s.DineIn++
	case OrderTakeaway:
		s.Takeaway++
	case OrderDelivery:
		s.Delivery++
	}
	s.ServiceChargeUZS += serviceCharge
	s.RevenueUZS += total
	s.ProfitUZS += profit
	if kitchenStatus == "failed" {
		s.KitchenFailed++
	}
	if hour >= 0 && hour < 24 {
		if len(s.Hourly) != 24 {
			s.Hourly = make([]int64, 24)
		}
		s.Hourly[hour]++
	}
}

// Finish derives the averages and keeps the TOP dishes (most sold first, then revenue, then name) from the
// per-product sums. ItemsQty is the sum of all quantities.
func (s *CafePeriodStats) Finish(dishes []CafeTopDish) {
	if len(s.Hourly) != 24 {
		h := make([]int64, 24)
		copy(h, s.Hourly)
		s.Hourly = h
	}
	s.ItemsQty = 0
	kept := make([]CafeTopDish, 0, len(dishes))
	for _, d := range dishes {
		if d.Qty <= 0 {
			continue
		}
		s.ItemsQty += d.Qty
		kept = append(kept, d)
	}
	sort.SliceStable(kept, func(i, j int) bool {
		if kept[i].Qty != kept[j].Qty {
			return kept[i].Qty > kept[j].Qty
		}
		if kept[i].RevenueUZS != kept[j].RevenueUZS {
			return kept[i].RevenueUZS > kept[j].RevenueUZS
		}
		return kept[i].Name < kept[j].Name
	})
	if len(kept) > CafeTopDishLimit {
		kept = kept[:CafeTopDishLimit]
	}
	s.TopDishes = kept
	if s.Orders > 0 {
		s.AvgCheckUZS = s.RevenueUZS / s.Orders
		s.AvgItemsPerOrder = math.Round(float64(s.ItemsQty)*10/float64(s.Orders)) / 10
	} else {
		s.AvgCheckUZS = 0
		s.AvgItemsPerOrder = 0
	}
}
