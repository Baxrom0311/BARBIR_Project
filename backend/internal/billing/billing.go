// Package billing is the prepaid subscription layer (migration 037): plans are bought per period through an
// invoice, paid with Payme / Click (provider webhooks) or marked paid by an admin (cash / bank transfer). A paid
// invoice extends the shop's subscription and license. Nothing charges a card automatically yet; the schema
// keeps auto_renew / payment_method_id so card-token renewal can be added without a new model.
//
// POLICY: an unpaid shop is never stopped from selling. Kassas keep selling offline and keep pushing sales to
// /sync/push whatever the subscription says; only cloud features (AI, phone / web edits) answer
// 402 subscription_required, through CloudAllowed. Nothing in this package is consulted by the sync path.
package billing

import (
	"errors"
	"fmt"
	"time"
)

// Subscription statuses.
const (
	StatusTrialing  = "trialing"
	StatusActive    = "active"
	StatusPastDue   = "past_due"
	StatusSuspended = "suspended"
	StatusCanceled  = "canceled"
)

// Invoice statuses.
const (
	InvoiceDraft = "draft"
	InvoiceOpen  = "open"
	InvoicePaid  = "paid"
	InvoiceVoid  = "void"
)

// Payment states (Payme numbers in brackets).
const (
	PaymentCreated              = "created"                // 1
	PaymentPerformed            = "performed"              // 2
	PaymentCanceled             = "canceled"               // -1
	PaymentCanceledAfterPerform = "canceled_after_perform" // -2 (never set: a delivered period is not refunded here)
)

// Providers.
const (
	ProviderPayme = "payme"
	ProviderClick = "click"
	ProviderCash  = "cash"
	ProviderBank  = "bank"
)

// Billing cycles. Annual costs 10 months ("2 months free", MASTER-PLAN section 5).
const (
	CycleMonthly = "monthly"
	CycleAnnual  = "annual"
)

// DefaultGraceDays is how long a past_due shop keeps its cloud features before it is suspended.
const DefaultGraceDays = 14

var (
	ErrNotFound          = errors.New("not_found")
	ErrInvoiceNotPayable = errors.New("invoice_not_payable") // paid, void or draft
	ErrAmountMismatch    = errors.New("amount_mismatch")
	ErrStateConflict     = errors.New("state_conflict")
	ErrInvoiceBusy       = errors.New("invoice_in_progress") // a provider transaction is open on the invoice
	ErrBadPlan           = errors.New("invalid_plan")
	ErrBadCycle          = errors.New("invalid_cycle")
	ErrSubscriptionLive  = errors.New("subscription_active")
	ErrNoSubscription    = errors.New("no_subscription")
)

// Plan is a row of the plans table (prices are DRAFT, migration 029).
type Plan struct {
	Code       string         `json:"code"`
	Name       string         `json:"name"`
	PriceUZS   int64          `json:"price_uzs"`
	PeriodDays int            `json:"period_days"`
	Limits     map[string]any `json:"limits"`
}

// Cloud reports whether the plan includes cloud features (limits.cloud; absent means yes).
func (p Plan) Cloud() bool {
	if v, ok := p.Limits["cloud"].(bool); ok {
		return v
	}
	return true
}

// Subscription is one shop's subscription.
type Subscription struct {
	TenantID          string     `json:"shop_id"`
	PlanCode          string     `json:"plan_code"`
	Status            string     `json:"status"`
	Cycle             string     `json:"billing_cycle"`
	PeriodStart       time.Time  `json:"period_start"`
	PeriodEnd         time.Time  `json:"period_end"`
	GraceUntil        *time.Time `json:"grace_until"`
	CancelAtPeriodEnd bool       `json:"cancel_at_period_end"`
	AutoRenew         bool       `json:"auto_renew"`
	CreatedAt         time.Time  `json:"created_at"`
	UpdatedAt         time.Time  `json:"updated_at"`
}

// Invoice is one bill for one period of one plan.
type Invoice struct {
	ID            string     `json:"id"`
	Number        string     `json:"number"`
	TenantID      string     `json:"shop_id"`
	PlanCode      string     `json:"plan_code"`
	Cycle         string     `json:"billing_cycle"`
	PeriodMonths  int        `json:"period_months"`
	AmountUZS     int64      `json:"amount_uzs"`
	PeriodStart   *time.Time `json:"period_start"`
	PeriodEnd     *time.Time `json:"period_end"`
	Status        string     `json:"status"`
	DueAt         time.Time  `json:"due_at"`
	PaidAt        *time.Time `json:"paid_at"`
	Provider      string     `json:"provider"`
	ProviderTxnID string     `json:"provider_txn_id"`
	CreatedBy     string     `json:"created_by"`
	CreatedAt     time.Time  `json:"created_at"`
}

// Payment is one provider transaction (or a manual cash / bank entry).
type Payment struct {
	ID            int64      `json:"id"`
	Provider      string     `json:"provider"`
	ProviderTxnID string     `json:"provider_txn_id"`
	InvoiceID     string     `json:"invoice_id"`
	TenantID      string     `json:"shop_id"`
	State         string     `json:"state"`
	AmountUZS     int64      `json:"amount_uzs"`
	ProviderTime  int64      `json:"provider_time"`
	CancelReason  *int       `json:"cancel_reason"`
	CreatedAt     time.Time  `json:"created_at"`
	PerformedAt   *time.Time `json:"performed_at"`
	CanceledAt    *time.Time `json:"canceled_at"`
}

// tashkent is the business timezone: invoice years follow the shop's calendar.
var tashkent = time.FixedZone("Asia/Tashkent", 5*60*60)

// InvoiceNumber formats the yearly sequence number: BB-2027-000123.
func InvoiceNumber(year int, seq int64) string {
	return fmt.Sprintf("BB-%04d-%06d", year, seq)
}

// InvoiceYear is the calendar year (Tashkent) an invoice created at t is numbered in.
func InvoiceYear(t time.Time) int { return t.In(tashkent).Year() }

// PriceFor returns the invoice amount and the number of months a cycle buys. Free plans cannot be invoiced.
func PriceFor(p Plan, cycle string) (amount int64, months int, err error) {
	if p.Code == "" || p.PriceUZS <= 0 {
		return 0, 0, ErrBadPlan
	}
	switch cycle {
	case CycleMonthly:
		return p.PriceUZS, 1, nil
	case CycleAnnual:
		return p.PriceUZS * 10, 12, nil
	}
	return 0, 0, ErrBadCycle
}

// AddMonths adds n calendar months, clamping the day to the target month's length (Jan 31 + 1 = Feb 28/29), so
// a monthly period never skips a month.
func AddMonths(t time.Time, n int) time.Time {
	y, m, d := t.Date()
	hh, mm, ss := t.Clock()
	first := time.Date(y, m+time.Month(n), 1, hh, mm, ss, t.Nanosecond(), t.Location())
	last := time.Date(first.Year(), first.Month()+1, 0, 0, 0, 0, 0, t.Location()).Day()
	if d > last {
		d = last
	}
	return time.Date(first.Year(), first.Month(), d, hh, mm, ss, t.Nanosecond(), t.Location())
}

// PaidPeriod is the period a payment for `months` months buys at `now`:
//   - no subscription, or a suspended / canceled one, or one whose grace is over: starts now;
//   - a running period (trialing / active, end in the future): starts at its end, so paying early loses nothing;
//   - past_due (still within the grace): starts at the old period end, so the grace days are not free.
func PaidPeriod(sub *Subscription, months int, now time.Time, graceDays int) (time.Time, time.Time) {
	start := now
	if sub != nil {
		switch sub.Status {
		case StatusTrialing, StatusActive, StatusPastDue:
			grace := sub.PeriodEnd.AddDate(0, 0, graceDays)
			if sub.GraceUntil != nil {
				grace = *sub.GraceUntil
			}
			if sub.PeriodEnd.After(now) || now.Before(grace) {
				start = sub.PeriodEnd
			}
		}
	}
	start = start.UTC()
	return start, AddMonths(start, months).UTC()
}

// Transition is the reconciler's state machine for one subscription at `now`. Free plans never expire.
//   - trialing / active whose period ended: canceled when cancel_at_period_end, else past_due with
//     grace_until = period_end + graceDays;
//   - past_due whose grace ended: suspended.
//
// It returns the new status, the new grace_until and whether anything changed.
func Transition(sub Subscription, planPrice int64, now time.Time, graceDays int) (string, *time.Time, bool) {
	if planPrice <= 0 {
		return sub.Status, sub.GraceUntil, false
	}
	switch sub.Status {
	case StatusTrialing, StatusActive:
		if now.Before(sub.PeriodEnd) {
			return sub.Status, sub.GraceUntil, false
		}
		if sub.CancelAtPeriodEnd {
			return StatusCanceled, nil, true
		}
		g := sub.PeriodEnd.AddDate(0, 0, graceDays).UTC()
		if !now.Before(g) { // the reconciler was down longer than the whole grace
			return StatusSuspended, &g, true
		}
		return StatusPastDue, &g, true
	case StatusPastDue:
		g := sub.PeriodEnd.AddDate(0, 0, graceDays).UTC()
		if sub.GraceUntil != nil {
			g = *sub.GraceUntil
		}
		if !now.Before(g) {
			return StatusSuspended, &g, true
		}
		if sub.GraceUntil == nil {
			return StatusPastDue, &g, true
		}
	}
	return sub.Status, sub.GraceUntil, false
}

// CloudAllowed decides the entitlement of a shop to cloud features. No subscription means the shop was never
// billed (grandfathered): allowed. trialing / active / past_due (grace) are allowed on a cloud plan; suspended
// and canceled are not. Kassa selling and /sync/push never depend on this.
func CloudAllowed(sub *Subscription, plan *Plan) bool {
	if sub == nil {
		return true
	}
	switch sub.Status {
	case StatusTrialing, StatusActive, StatusPastDue:
		return plan == nil || plan.Cloud()
	}
	return false
}

// TenantStatus maps a subscription status onto tenants.status (migration 029 vocabulary).
func TenantStatus(subStatus string) string {
	switch subStatus {
	case StatusTrialing:
		return "trial"
	case StatusActive:
		return "active"
	case StatusPastDue:
		return "past_due"
	case StatusSuspended:
		return "suspended"
	case StatusCanceled:
		return "churned"
	}
	return "lead"
}

// paymeState is the Payme protocol number of a payment state.
func paymeState(s string) int {
	switch s {
	case PaymentCreated:
		return 1
	case PaymentPerformed:
		return 2
	case PaymentCanceled:
		return -1
	case PaymentCanceledAfterPerform:
		return -2
	}
	return 0
}
