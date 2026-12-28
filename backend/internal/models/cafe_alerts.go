package models

import (
	"encoding/json"
	"time"
)

// Owner "nazorat" alerts of a cafe / fast-food shop (docs/superpowers/specs/2026-12-28-cafe-alerts.md): the Telegram
// bot watches refunds, kitchen delays, unanswered guest calls, couriers holding cash and big discounts, and pushes a
// short message. Per shop opt-in (/nazorat on|off), default off. A threshold of 0 switches that rule off.

// Default thresholds of the nazorat rules.
const (
	DefaultAlertRefundMinUZS   int64 = 50_000 // a refund at least this big always alerts
	DefaultAlertShiftRefunds   int64 = 3      // refunds by one cashier in one shift
	DefaultAlertShiftRefundPct int64 = 20     // ... or this share of the cashier's sales (needs MinShiftSalesForPct sales)
	DefaultAlertLateFactor     int64 = 2      // kitchen ticket prep time > factor × the screen's late threshold
	DefaultAlertCallAckMin     int64 = 5      // QR guest call unanswered this many minutes
	DefaultAlertCODMinutes     int64 = 120    // courier on the way with cash this long
	DefaultAlertDiscountMinUZS int64 = 50_000 // discount (manual + bonus) on one receipt
)

// AlertMinShiftSalesForPct: the percentage rule needs at least this many sales of the cashier in the shift (two refunds
// out of three sales is not a pattern), and at least AlertMinShiftRefundsForPct refunds.
const (
	AlertMinShiftSalesForPct   int64 = 10
	AlertMinShiftRefundsForPct int64 = 2
)

// CafeAlertSettings is the stored /nazorat configuration of one shop. Thresholds are JSON (cafe_alert_settings.config);
// a key missing from the stored JSON keeps its default, so a new rule added later starts with its default.
type CafeAlertSettings struct {
	Enabled bool `json:"-"`
	// EnabledAt: when /nazorat on was sent. Events before it never alert (no flood of old refunds on the first tick).
	EnabledAt time.Time `json:"-"`

	RefundMinUZS   int64 `json:"refund_min_uzs"`
	ShiftRefunds   int64 `json:"shift_refunds"`
	ShiftRefundPct int64 `json:"shift_refund_pct"`
	LateFactor     int64 `json:"late_factor"`
	CallAckMin     int64 `json:"call_ack_min"`
	CODMinutes     int64 `json:"cod_min"`
	DiscountMinUZS int64 `json:"discount_min_uzs"`
}

// DefaultCafeAlertSettings: off, default thresholds.
func DefaultCafeAlertSettings() CafeAlertSettings {
	return CafeAlertSettings{
		RefundMinUZS:   DefaultAlertRefundMinUZS,
		ShiftRefunds:   DefaultAlertShiftRefunds,
		ShiftRefundPct: DefaultAlertShiftRefundPct,
		LateFactor:     DefaultAlertLateFactor,
		CallAckMin:     DefaultAlertCallAckMin,
		CODMinutes:     DefaultAlertCODMinutes,
		DiscountMinUZS: DefaultAlertDiscountMinUZS,
	}
}

// ParseCafeAlertConfig reads the stored thresholds over the defaults (bad JSON = defaults) and clamps them.
func ParseCafeAlertConfig(raw []byte) CafeAlertSettings {
	s := DefaultCafeAlertSettings()
	if len(raw) > 0 {
		probe := s
		if err := json.Unmarshal(raw, &probe); err == nil {
			s = probe
		}
	}
	return s.Clamped()
}

// Limits of the thresholds (the /nazorat command refuses values outside; stored values are clamped).
const (
	AlertMaxUZS        int64 = 100_000_000
	AlertMaxShiftCount int64 = 100
	AlertMaxPct        int64 = 100
	AlertMaxLateFactor int64 = 10
	AlertMaxCallMin    int64 = 15 // a call is live for 15 minutes (models.QRCall)
	AlertMaxCODMinutes int64 = 24 * 60
)

func clamp(v, lo, hi int64) int64 {
	if v < lo {
		return lo
	}
	if v > hi {
		return hi
	}
	return v
}

// Clamped bounds every threshold to its range (0 = rule off).
func (s CafeAlertSettings) Clamped() CafeAlertSettings {
	s.RefundMinUZS = clamp(s.RefundMinUZS, 0, AlertMaxUZS)
	s.ShiftRefunds = clamp(s.ShiftRefunds, 0, AlertMaxShiftCount)
	s.ShiftRefundPct = clamp(s.ShiftRefundPct, 0, AlertMaxPct)
	s.LateFactor = clamp(s.LateFactor, 0, AlertMaxLateFactor)
	s.CallAckMin = clamp(s.CallAckMin, 0, AlertMaxCallMin)
	s.CODMinutes = clamp(s.CODMinutes, 0, AlertMaxCODMinutes)
	s.DiscountMinUZS = clamp(s.DiscountMinUZS, 0, AlertMaxUZS)
	return s
}

// ConfigJSON is the stored form of the thresholds.
func (s CafeAlertSettings) ConfigJSON() []byte {
	b, err := json.Marshal(s.Clamped())
	if err != nil {
		return []byte("{}")
	}
	return b
}

// Lookback windows of the alert queries. Events older than the window (a kassa offline for longer) never alert.
const (
	AlertEventLookback = 12 * time.Hour // refunds, discounts, kitchen tickets
	AlertCallLookback  = time.Hour      // guest calls (live 15 minutes)
	AlertCODLookback   = 24 * time.Hour // couriers on the way
)

// CafeAlertQuery selects the candidate rows of one check. Zero-valued switches skip that query.
type CafeAlertQuery struct {
	Since time.Time // refunds, shift refunds, kitchen tickets, discounts: created / ready at or after
	// Refunds: list refunds (rule 1) and the per-cashier shift counts (rule 2).
	Refunds bool
	Shifts  bool
	// LateFactor > 0: kitchen tickets with prep_sec > LateFactor × late_after_sec.
	LateFactor int64
	// Calls: unacknowledged guest calls created in [CallsSince, CallsBefore].
	Calls       bool
	CallsSince  time.Time
	CallsBefore time.Time
	// COD: cash-on-delivery orders "on_way" since [CODSince, CODBefore].
	COD       bool
	CODSince  time.Time
	CODBefore time.Time
	// DiscountMinUZS > 0: sales with discount_uzs >= it.
	DiscountMinUZS int64
}

// AlertRefund is one refund sale with the order it reverses (if linked and a cafe order).
type AlertRefund struct {
	SaleID    string
	ShiftID   string
	Cashier   string
	ReceiptNo int64
	AmountUZS int64 // positive
	CreatedAt time.Time
	// HasOrder: the refund is linked (refund_of_sale_id) to a cafe order.
	HasOrder    bool
	OrderNo     int64
	TableLabel  string
	KitchenSent bool  // the kitchen ticket was printed, or a kitchen screen ticket exists for it
	OrderUZS    int64 // the original sale total
	RefundedUZS int64 // all refunds linked to that sale (positive)
}

// Cancelled: the linked refunds cover the whole order.
func (r AlertRefund) Cancelled() bool {
	return r.HasOrder && r.OrderUZS > 0 && r.RefundedUZS >= r.OrderUZS
}

// AlertShiftRefunds is one cashier's refunds and sales in one shift.
type AlertShiftRefunds struct {
	ShiftID    string
	Cashier    string
	Refunds    int64
	Sales      int64
	RefundsUZS int64 // positive
}

// AlertLateTicket is a kitchen screen ticket that became ready far after its late threshold.
type AlertLateTicket struct {
	ID           string
	OrderNo      int64
	Station      string
	PrepSec      int64
	LateAfterSec int64
	ReadyAt      time.Time
}

// AlertCall is a guest call still unanswered.
type AlertCall struct {
	ID         string
	TableLabel string
	Kind       string
	CreatedAt  time.Time
}

// AlertCOD is a cash-on-delivery order whose courier left (status on_way) and did not come back.
type AlertCOD struct {
	OrderID  string
	OrderNo  int64
	Courier  string
	TotalUZS int64 // net of linked refunds
	Since    time.Time
}

// AlertDiscount is a sale with a big discount (manual + bonus; discount_uzs includes the bonus spend).
type AlertDiscount struct {
	SaleID      string
	Cashier     string
	ReceiptNo   int64
	OrderNo     int64
	SubtotalUZS int64
	DiscountUZS int64
	BonusUZS    int64
	CreatedAt   time.Time
}

// CafeAlertFacts are the candidates of one check; the rules (telegram package) decide what alerts.
type CafeAlertFacts struct {
	Refunds   []AlertRefund
	Shifts    []AlertShiftRefunds
	Late      []AlertLateTicket
	Calls     []AlertCall
	COD       []AlertCOD
	Discounts []AlertDiscount
}
