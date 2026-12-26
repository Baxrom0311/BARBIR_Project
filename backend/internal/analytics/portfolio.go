package analytics

import (
	"math"
	"sort"
)

// Result is the whole-portfolio analysis.
type Result struct {
	Today      string            `json:"today"`
	WindowDays int               `json:"window_days"`
	Products   []ProductAnalysis `json:"products"`
	Insights   []Insight         `json:"insights"`
	Summary    Summary           `json:"summary"`
}

// Summary counts for dashboards and for the AI facts.
type Summary struct {
	Products      int            `json:"products"`
	ByStatus      map[string]int `json:"by_status"`
	Revenue       int64          `json:"revenue"`
	Profit        int64          `json:"profit"`
	DeadCapitalUZ int64          `json:"dead_stock_capital"` // stock at cost of dead + stagnant products
	InsightCounts map[string]int `json:"insight_counts"`
}

// AnalyzeAll analyses every series, assigns ABC classes by profit and builds the insight list (sorted by
// severity, then estimated so'm impact).
func AnalyzeAll(series []Series, p Params) Result {
	p = p.normalized()
	res := Result{Today: DayString(p.Today), WindowDays: p.Window, Products: make([]ProductAnalysis, 0, len(series))}
	for _, s := range series {
		a := Analyze(s, p)
		res.Products = append(res.Products, a)
	}
	AssignABC(res.Products)
	res.Insights = BuildInsights(res.Products, p)
	res.Summary = summarize(res.Products, res.Insights)
	return res
}

// AssignABC classes products by profit contribution: A = top 80% of the cumulative positive profit, B = next 15%,
// C = the rest (including products without profit).
func AssignABC(ps []ProductAnalysis) {
	idx := make([]int, 0, len(ps))
	var total float64
	for i := range ps {
		ps[i].ABC = "C"
		if ps[i].Profit > 0 {
			idx = append(idx, i)
			total += float64(ps[i].Profit)
		}
	}
	if total <= 0 {
		return
	}
	sort.SliceStable(idx, func(a, b int) bool {
		if ps[idx[a]].Profit != ps[idx[b]].Profit {
			return ps[idx[a]].Profit > ps[idx[b]].Profit
		}
		return ps[idx[a]].ProductID < ps[idx[b]].ProductID
	})
	cum := 0.0
	for _, i := range idx {
		before := cum / total
		cum += float64(ps[i].Profit)
		switch {
		case before < 0.80:
			ps[i].ABC = "A"
		case before < 0.95:
			ps[i].ABC = "B"
		}
	}
}

func summarize(ps []ProductAnalysis, ins []Insight) Summary {
	s := Summary{Products: len(ps), ByStatus: map[string]int{}, InsightCounts: map[string]int{}}
	for _, a := range ps {
		s.ByStatus[a.Status]++
		s.Revenue += a.Revenue
		s.Profit += a.Profit
		if a.Status == StatusDead || a.Status == StatusStagnant {
			s.DeadCapitalUZ += a.StockValue
		}
	}
	for _, i := range ins {
		s.InsightCounts[i.Type]++
	}
	return s
}

func severityRank(s string) int {
	switch s {
	case SevCritical:
		return 3
	case SevWarning:
		return 2
	}
	return 1
}

// sortInsights: severity desc, impact desc, then stable keys.
func sortInsights(in []Insight) {
	sort.SliceStable(in, func(i, j int) bool {
		if ri, rj := severityRank(in[i].Severity), severityRank(in[j].Severity); ri != rj {
			return ri > rj
		}
		if in[i].Impact != in[j].Impact {
			return in[i].Impact > in[j].Impact
		}
		if in[i].Type != in[j].Type {
			return in[i].Type < in[j].Type
		}
		return in[i].ProductID < in[j].ProductID
	})
}

func finite(v float64) bool { return !math.IsNaN(v) && !math.IsInf(v, 0) }
