package analytics

import (
	"math"
	"sort"
)

// dayRec is one analysed day (window days only, today excluded).
type dayRec struct {
	day   int
	qty   int64
	rev   int64
	cost  int64
	avail bool // the product could be sold that day (stock-out days are NOT zero-demand days)
}

type prepared struct {
	s         *Series
	p         Params
	start     int // first analysed day
	days      []dayRec
	availDays int
	saleDays  []int // days with net qty > 0, ascending
	negDays   int   // days whose reconstructed end-of-day stock was negative (missing events)
	scale     float64
}

func priceScale(weighed bool) float64 {
	if weighed {
		return 1000
	}
	return 1
}

// prepare reconstructs the stock timeline backwards from the current stock and marks availability per day.
//
// A day counts as available when the product was sold that day (a sale proves availability) or when
// start-of-day stock + that day's intake is positive. Days before the product was created are not available.
// The reconstruction can be wrong when events never reached the server; a negative reconstructed stock is
// counted in negDays and surfaces as a data_gap insight rather than being silently trusted.
func prepare(s *Series, p Params) *prepared {
	p = p.normalized()
	W := p.Window
	start := p.Today - W
	sold := make([]int64, W+1)
	rev := make([]int64, W+1)
	cost := make([]int64, W+1)
	intake := make([]int64, W+1)
	other := make([]int64, W+1) // -writeoffs + adjustments
	idx := func(d int) int {
		i := d - start
		if i < 0 || i > W {
			return -1
		}
		return i
	}
	for _, x := range s.Sales {
		if i := idx(x.Day); i >= 0 {
			sold[i] += x.Qty
			rev[i] += x.Revenue
			cost[i] += x.Cost
		}
	}
	for _, x := range s.Intakes {
		if i := idx(x.Day); i >= 0 {
			intake[i] += x.Qty
		}
	}
	for _, x := range s.Writeoffs {
		if i := idx(x.Day); i >= 0 {
			other[i] -= x.Qty
		}
	}
	for _, x := range s.Adjust {
		if i := idx(x.Day); i >= 0 {
			other[i] += x.Qty
		}
	}
	pr := &prepared{s: s, p: p, start: start, days: make([]dayRec, W), scale: priceScale(s.IsWeighed)}
	end := s.Stock // end of day i
	for i := W; i >= 0; i-- {
		if end < 0 && i < W {
			pr.negDays++
		}
		delta := -sold[i] + intake[i] + other[i]
		sod := end - delta
		if i < W {
			d := &pr.days[i]
			d.day = start + i
			d.qty, d.rev, d.cost = sold[i], rev[i], cost[i]
			switch {
			case s.CreatedDay > 0 && d.day < s.CreatedDay:
				d.avail = false
			case sold[i] > 0:
				d.avail = true
			default:
				d.avail = sod+intake[i] > 0
			}
		}
		end = sod
	}
	for i := range pr.days {
		d := pr.days[i]
		if d.avail {
			pr.availDays++
		}
		if d.qty > 0 {
			pr.saleDays = append(pr.saleDays, d.day)
		}
	}
	return pr
}

func (pr *prepared) at(day int) *dayRec {
	i := day - pr.start
	if i < 0 || i >= len(pr.days) {
		return nil
	}
	return &pr.days[i]
}

// unavailableBetween counts unavailable window days strictly between a and b (exclusive).
func (pr *prepared) unavailableBetween(a, b int) int {
	n := 0
	for d := a + 1; d < b; d++ {
		if r := pr.at(d); r != nil && !r.avail {
			n++
		}
	}
	return n
}

// ---- small statistics helpers ------------------------------------------------------------------------

func median(xs []float64) float64 {
	if len(xs) == 0 {
		return 0
	}
	c := append([]float64(nil), xs...)
	sort.Float64s(c)
	n := len(c)
	if n%2 == 1 {
		return c[n/2]
	}
	return (c[n/2-1] + c[n/2]) / 2
}

func meanVar(xs []float64) (mean, variance float64) {
	n := float64(len(xs))
	if n == 0 {
		return 0, 0
	}
	for _, x := range xs {
		mean += x
	}
	mean /= n
	if n < 2 {
		return mean, 0
	}
	for _, x := range xs {
		variance += (x - mean) * (x - mean)
	}
	return mean, variance / (n - 1)
}

func round1(x float64) float64 { return math.Round(x*10) / 10 }
func round2(x float64) float64 { return math.Round(x*100) / 100 }
func ptr[T any](v T) *T        { return &v }

// tCrit is the two-sided 95% Student t critical value for df degrees of freedom.
func tCrit(df int) float64 {
	tab := []float64{0, 12.706, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262, 2.228}
	switch {
	case df < 1:
		return 12.706
	case df <= 10:
		return tab[df]
	case df <= 30:
		return 2.1
	}
	return 1.97
}
