package models

import "sort"

// CourierOrder is one kept (not fully refunded) delivery order of a window, as the courier report reads it: the last
// synced status (cafe_delivery_status; "" = none yet = cooking), courier, payment, fee and the order's net total.
type CourierOrder struct {
	Courier  string
	Status   string
	Payment  string
	FeeUZS   int64
	TotalUZS int64
}

// CourierDay is one courier's line of the Telegram /kuryer report. Courier "" = not assigned yet.
type CourierDay struct {
	Courier   string `json:"courier"`
	Delivered int64  `json:"delivered"`
	// Open: cooking or on the way.
	Open    int64 `json:"open"`
	FeesUZS int64 `json:"fees_uzs"`
	// CODCollectedUZS: cash-on-delivery money of delivered orders (the courier handed it over).
	CODCollectedUZS int64 `json:"cod_collected_uzs"`
	// CODOutstandingUZS: cash-on-delivery money of open orders (still with the courier / to collect).
	CODOutstandingUZS int64 `json:"cod_outstanding_uzs"`
}

// CourierReport is the per-courier delivery money of a window (Telegram /kuryer and the /kafe courier line). Same
// rules as the kassa's X/Z courier block (desktop delivery::summarize): cancelled orders are left out, fees count
// for delivered + open orders.
type CourierReport struct {
	Couriers          []CourierDay `json:"couriers"`
	Delivered         int64        `json:"delivered"`
	Open              int64        `json:"open"`
	FeesUZS           int64        `json:"fees_uzs"`
	CODCollectedUZS   int64        `json:"cod_collected_uzs"`
	CODOutstandingUZS int64        `json:"cod_outstanding_uzs"`
}

// SummarizeCouriers folds the window's delivery orders into per-courier lines (sorted by name, unassigned first).
func SummarizeCouriers(orders []CourierOrder) CourierReport {
	var rep CourierReport
	idx := map[string]int{}
	for _, o := range orders {
		status := o.Status
		if status == "" {
			status = DeliveryCooking
		}
		if status == DeliveryCancelled {
			continue
		}
		i, ok := idx[o.Courier]
		if !ok {
			i = len(rep.Couriers)
			idx[o.Courier] = i
			rep.Couriers = append(rep.Couriers, CourierDay{Courier: o.Courier})
		}
		c := &rep.Couriers[i]
		delivered := status == DeliveryDelivered
		if delivered {
			c.Delivered++
			rep.Delivered++
		} else {
			c.Open++
			rep.Open++
		}
		c.FeesUZS += o.FeeUZS
		rep.FeesUZS += o.FeeUZS
		if o.Payment == DeliveryCOD {
			if delivered {
				c.CODCollectedUZS += o.TotalUZS
				rep.CODCollectedUZS += o.TotalUZS
			} else {
				c.CODOutstandingUZS += o.TotalUZS
				rep.CODOutstandingUZS += o.TotalUZS
			}
		}
	}
	sort.Slice(rep.Couriers, func(a, b int) bool { return rep.Couriers[a].Courier < rep.Couriers[b].Courier })
	return rep
}
