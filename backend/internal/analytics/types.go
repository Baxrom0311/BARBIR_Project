// Package analytics is the pure product-analytics engine ("Tahlil"): velocity, own sell-through cycle, relative
// status, ABC/XYZ, FIFO expiry-risk estimate, price what-if and promotion candidates, plus the typed insight list.
//
// Everything here is deterministic and free of I/O: the input is a per-product time series (built by the database
// layer with SQL aggregation) and the output is plain data. Quantities are base units (dona, or GRAMS for weighed
// products); money is whole so'm (int64); prices of weighed products are per kg. Days are integer day indexes in
// shop time (Asia/Tashkent, UTC+5, no DST): see DayOf.
package analytics

import "time"

// Window limits (days).
const (
	DefaultWindow = 90
	MinWindow     = 7
	MaxWindow     = 365
)

// Status values (relative to the product's OWN sell-through cycle).
const (
	StatusFast         = "fast"
	StatusNormal       = "normal"
	StatusSlow         = "slow"
	StatusStagnant     = "stagnant"
	StatusDead         = "dead"
	StatusInsufficient = "insufficient_data"
)

// Insight types.
const (
	InsReorderSoon     = "reorder_soon"
	InsOverstock       = "overstock"
	InsStagnant        = "stagnant"
	InsDeadStock       = "dead_stock"
	InsExpiryRisk      = "expiry_risk"
	InsPromoCandidate  = "promo_candidate"
	InsMarginLeak      = "margin_leak"
	InsPriceWhatIf     = "price_whatif_opportunity"
	InsDataGap         = "data_gap"
	SevInfo            = "info"
	SevWarning         = "warning"
	SevCritical        = "critical"
	ConfLow            = "low"
	ConfMedium         = "medium"
	ConfHigh           = "high"
	TrendUp            = "up"
	TrendDown          = "down"
	TrendFlat          = "flat"
	TrendUnknown       = "unknown"
	RiskNone           = "none"
	RiskWatch          = "watch"
	RiskHigh           = "high"
	CycleSales         = "sales_gaps"
	CycleSalesAndStock = "sales_gaps+intakes"
)

// Shelf-life classes.
const (
	ShelfFresh13d      = "fresh_1_3d"
	ShelfFresh47d      = "fresh_4_7d"
	ShelfChilled14w    = "chilled_1_4w"
	ShelfAmbient16m    = "ambient_1_6m"
	ShelfLong6mPlus    = "long_6m_plus"
	ShelfNonperishable = "nonperishable"
)

// ShelfClasses lists every valid class name.
var ShelfClasses = []string{ShelfFresh13d, ShelfFresh47d, ShelfChilled14w, ShelfAmbient16m, ShelfLong6mPlus, ShelfNonperishable}

// ValidShelfClass reports whether c is a known class.
func ValidShelfClass(c string) bool {
	for _, x := range ShelfClasses {
		if x == c {
			return true
		}
	}
	return false
}

var tashkent = time.FixedZone("Asia/Tashkent", 5*3600)

// DayOf is the shop-time day index (days since 1970-01-01) of t.
func DayOf(t time.Time) int {
	s := t.Unix() + 5*3600
	d := s / 86400
	if s%86400 < 0 {
		d--
	}
	return int(d)
}

// DayTime is midnight (shop time) of day index d.
func DayTime(d int) time.Time { return time.Unix(int64(d)*86400-5*3600, 0).In(tashkent) }

// DayString formats a day index as YYYY-MM-DD.
func DayString(d int) string { return DayTime(d).Format("2006-01-02") }

// Weekday of a day index (time.Sunday = 0).
func Weekday(d int) int { return ((d+4)%7 + 7) % 7 }

// SaleDay is one product's net sales of one day (refunds already subtracted). Cost is the unit_cost snapshot sum.
type SaleDay struct {
	Day     int
	Qty     int64
	Revenue int64
	Cost    int64
}

// DayQty is a per-day quantity (write-off: outflow, positive; adjustment/audit: signed stock delta).
type DayQty struct {
	Day int
	Qty int64
}

// Intake is one day's supplier intake of a product with its weighted unit cost.
type Intake struct {
	Day      int
	Qty      int64
	UnitCost int64
}

// Series is everything the engine needs about one product. Built by the DB layer (SQL aggregation).
type Series struct {
	ProductID  string
	Name       string
	Category   string
	IsWeighed  bool
	PackQty    int64
	CostPrice  int64 // current, per base unit (per kg when weighed)
	SalePrice  int64 // current, per sale unit (per kg when weighed)
	Stock      int64 // current stock, base units
	CreatedDay int   // 0 when unknown

	HasLastSale bool
	LastSaleDay int // all-time last day with a (non-refund) sale; may be older than the window

	ShelfClass  string // cached classification ("" = unknown)
	ClassSource string // "ai" | "keyword" | ""

	Sales     []SaleDay // within the window and today
	Intakes   []Intake  // up to ~400 days back (FIFO age); also used for the stock timeline inside the window
	Writeoffs []DayQty
	Adjust    []DayQty // signed deltas, stock adjustments and audit corrections
}

// Params fixes the analysis frame. Today is the (incomplete) current day: it is used to reconstruct the stock
// timeline but never counted as a demand day. The window is the Window days before Today.
type Params struct {
	Today  int
	Window int
}

func (p Params) normalized() Params {
	if p.Window < MinWindow {
		p.Window = MinWindow
	}
	if p.Window > MaxWindow {
		p.Window = MaxWindow
	}
	return p
}
