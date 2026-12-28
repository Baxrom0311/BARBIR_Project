package billing

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"regexp"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"
)

// Store is the PostgreSQL side of billing (migration 037). Owner-facing methods are shop scoped: they take the
// shop from the context (db.WithShop) and fail closed with db.ErrShopContextMissing without one. The provider
// webhooks resolve the shop from the invoice, and the admin listings are global by design.
type Store struct {
	pool      *pgxpool.Pool
	graceDays int
}

// NewStore wraps a pool; graceDays is the past_due grace (BILLING_GRACE_DAYS).
func NewStore(pool *pgxpool.Pool, graceDays int) *Store {
	if graceDays < 0 {
		graceDays = DefaultGraceDays
	}
	return &Store{pool: pool, graceDays: graceDays}
}

// GraceDays is the configured grace.
func (s *Store) GraceDays() int { return s.graceDays }

var uuidRe = regexp.MustCompile(`^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$`)

type querier interface {
	Exec(ctx context.Context, sql string, args ...any) (pgconn.CommandTag, error)
	Query(ctx context.Context, sql string, args ...any) (pgx.Rows, error)
	QueryRow(ctx context.Context, sql string, args ...any) pgx.Row
}

const invoiceCols = `id::text, number, tenant_id, plan_code, billing_cycle, period_months, amount_uzs, period_start,
	period_end, status, due_at, paid_at, COALESCE(provider, ''), COALESCE(provider_txn_id, ''), created_by, created_at`

func scanInvoice(row pgx.Row) (Invoice, error) {
	var i Invoice
	err := row.Scan(&i.ID, &i.Number, &i.TenantID, &i.PlanCode, &i.Cycle, &i.PeriodMonths, &i.AmountUZS, &i.PeriodStart,
		&i.PeriodEnd, &i.Status, &i.DueAt, &i.PaidAt, &i.Provider, &i.ProviderTxnID, &i.CreatedBy, &i.CreatedAt)
	if errors.Is(err, pgx.ErrNoRows) {
		return i, ErrNotFound
	}
	return i, err
}

const paymentCols = `id, provider, provider_txn_id, invoice_id::text, tenant_id, state, amount_uzs, provider_time,
	cancel_reason, created_at, performed_at, canceled_at`

func scanPayment(row pgx.Row) (Payment, error) {
	var p Payment
	var reason *int32
	err := row.Scan(&p.ID, &p.Provider, &p.ProviderTxnID, &p.InvoiceID, &p.TenantID, &p.State, &p.AmountUZS,
		&p.ProviderTime, &reason, &p.CreatedAt, &p.PerformedAt, &p.CanceledAt)
	if errors.Is(err, pgx.ErrNoRows) {
		return p, ErrNotFound
	}
	if reason != nil {
		r := int(*reason)
		p.CancelReason = &r
	}
	return p, err
}

const subCols = `tenant_id, plan_code, status, billing_cycle, period_start, period_end, grace_until,
	cancel_at_period_end, auto_renew, created_at, updated_at`

func scanSub(row pgx.Row) (Subscription, error) {
	var s Subscription
	err := row.Scan(&s.TenantID, &s.PlanCode, &s.Status, &s.Cycle, &s.PeriodStart, &s.PeriodEnd, &s.GraceUntil,
		&s.CancelAtPeriodEnd, &s.AutoRenew, &s.CreatedAt, &s.UpdatedAt)
	if errors.Is(err, pgx.ErrNoRows) {
		return s, ErrNotFound
	}
	return s, err
}

func scanPlan(row pgx.Row) (Plan, error) {
	var p Plan
	var limits []byte
	err := row.Scan(&p.Code, &p.Name, &p.PriceUZS, &p.PeriodDays, &limits)
	if errors.Is(err, pgx.ErrNoRows) {
		return p, ErrBadPlan
	}
	if err != nil {
		return p, err
	}
	p.Limits = map[string]any{}
	if len(limits) > 0 {
		_ = json.Unmarshal(limits, &p.Limits)
	}
	return p, nil
}

func planByCode(ctx context.Context, q querier, code string) (Plan, error) {
	return scanPlan(q.QueryRow(ctx, `SELECT code, name, price_uzs, period_days, limits FROM plans WHERE code = $1`, code))
}

// Plans lists every plan, cheapest first.
func (s *Store) Plans(ctx context.Context) ([]Plan, error) {
	rows, err := s.pool.Query(ctx, `SELECT code, name, price_uzs, period_days, limits FROM plans ORDER BY price_uzs, code`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []Plan
	for rows.Next() {
		p, err := scanPlan(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, p)
	}
	return out, rows.Err()
}

// lockTenant serializes billing changes of one shop for the rest of the transaction.
func lockTenant(ctx context.Context, tx pgx.Tx, tenant string) error {
	_, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock(hashtextextended('billing:' || $1, 0))`, tenant)
	return err
}

// ensureTenant creates the tenants row of a shop that has none yet (shops created before migration 029's
// backfill, or never seen by the license import).
func ensureTenant(ctx context.Context, q querier, tenant string) error {
	_, err := q.Exec(ctx, `INSERT INTO tenants (id, status) VALUES ($1, 'lead') ON CONFLICT (id) DO NOTHING`, tenant)
	return err
}

func subForUpdate(ctx context.Context, tx pgx.Tx, tenant string) (*Subscription, error) {
	sub, err := scanSub(tx.QueryRow(ctx, `SELECT `+subCols+` FROM subscriptions WHERE tenant_id = $1 FOR UPDATE`, tenant))
	if errors.Is(err, ErrNotFound) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	return &sub, nil
}

// writeSub upserts a subscription and mirrors its status / plan onto tenants.
func writeSub(ctx context.Context, q querier, sub Subscription, now time.Time) error {
	if _, err := q.Exec(ctx, `
		INSERT INTO subscriptions (tenant_id, plan_code, status, billing_cycle, period_start, period_end, grace_until,
		                           cancel_at_period_end, created_at, updated_at)
		VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9)
		ON CONFLICT (tenant_id) DO UPDATE SET
		    plan_code = EXCLUDED.plan_code, status = EXCLUDED.status, billing_cycle = EXCLUDED.billing_cycle,
		    period_start = EXCLUDED.period_start, period_end = EXCLUDED.period_end, grace_until = EXCLUDED.grace_until,
		    cancel_at_period_end = EXCLUDED.cancel_at_period_end, updated_at = EXCLUDED.updated_at`,
		sub.TenantID, sub.PlanCode, sub.Status, sub.Cycle, sub.PeriodStart.UTC(), sub.PeriodEnd.UTC(), sub.GraceUntil,
		sub.CancelAtPeriodEnd, now.UTC()); err != nil {
		return fmt.Errorf("billing: write subscription: %w", err)
	}
	_, err := q.Exec(ctx, `UPDATE tenants SET status = $2, plan_code = $3, updated_at = NOW() WHERE id = $1`,
		sub.TenantID, TenantStatus(sub.Status), sub.PlanCode)
	return err
}

func event(ctx context.Context, q querier, tenant string, invoiceID *string, paymentID *int64, kind, actor string, details any) error {
	raw := []byte("{}")
	if details != nil {
		b, err := json.Marshal(details)
		if err != nil {
			return err
		}
		raw = b
	}
	if actor == "" {
		actor = "system"
	}
	_, err := q.Exec(ctx, `INSERT INTO billing_events (tenant_id, invoice_id, payment_id, kind, actor, details)
		VALUES ($1, $2::uuid, $3, $4, $5, $6::jsonb)`, tenant, invoiceID, paymentID, kind, actor, string(raw))
	return err
}

// adminAudit appends to admin_audit_log (migration 029, append-only).
func adminAudit(ctx context.Context, q querier, actor, action, tenant string, details any) error {
	raw, err := json.Marshal(details)
	if err != nil {
		return err
	}
	var t any
	if tenant != "" {
		t = tenant
	}
	_, err = q.Exec(ctx, `INSERT INTO admin_audit_log (actor, action, tenant_id, details) VALUES ($1, $2, $3, $4::jsonb)`,
		actor, action, t, string(raw))
	return err
}

func strp(s string) *string { return &s }

// ---- Ledger (provider webhooks) ----

func (s *Store) InvoiceByID(ctx context.Context, id string) (Invoice, error) {
	if !uuidRe.MatchString(id) {
		return Invoice{}, ErrNotFound
	}
	return scanInvoice(s.pool.QueryRow(ctx, `SELECT `+invoiceCols+` FROM invoices WHERE id = $1::uuid`, id))
}

func (s *Store) PaymentByTxn(ctx context.Context, provider, txnID string) (Payment, error) {
	return scanPayment(s.pool.QueryRow(ctx, `SELECT `+paymentCols+` FROM payments WHERE provider = $1 AND provider_txn_id = $2`, provider, txnID))
}

func (s *Store) PendingPayment(ctx context.Context, provider, invoiceID string) (Payment, bool, error) {
	if !uuidRe.MatchString(invoiceID) {
		return Payment{}, false, nil
	}
	p, err := scanPayment(s.pool.QueryRow(ctx, `SELECT `+paymentCols+` FROM payments
		WHERE provider = $1 AND invoice_id = $2::uuid AND state = 'created' ORDER BY id LIMIT 1`, provider, invoiceID))
	if errors.Is(err, ErrNotFound) {
		return Payment{}, false, nil
	}
	return p, err == nil, err
}

func (s *Store) CreatePayment(ctx context.Context, p Payment, raw []byte) (Payment, bool, error) {
	if !json.Valid(raw) {
		raw = []byte("{}")
	}
	created := p.CreatedAt
	if created.IsZero() {
		created = time.Now()
	}
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return Payment{}, false, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	out, err := scanPayment(tx.QueryRow(ctx, `
		INSERT INTO payments (provider, provider_txn_id, invoice_id, tenant_id, state, amount_uzs, provider_time, raw, created_at, updated_at)
		VALUES ($1, $2, $3::uuid, $4, 'created', $5, $6, $7::jsonb, $8, $8)
		ON CONFLICT (provider, provider_txn_id) DO NOTHING
		RETURNING `+paymentCols,
		p.Provider, p.ProviderTxnID, p.InvoiceID, p.TenantID, p.AmountUZS, p.ProviderTime, string(raw), created.UTC()))
	if errors.Is(err, ErrNotFound) { // conflict: somebody stored it first
		existing, err := scanPayment(tx.QueryRow(ctx, `SELECT `+paymentCols+` FROM payments WHERE provider = $1 AND provider_txn_id = $2`, p.Provider, p.ProviderTxnID))
		return existing, false, err
	}
	if err != nil {
		return Payment{}, false, err
	}
	if err := event(ctx, tx, out.TenantID, strp(out.InvoiceID), &out.ID, "payment_created", out.Provider,
		map[string]any{"amount_uzs": out.AmountUZS, "provider_txn_id": out.ProviderTxnID}); err != nil {
		return Payment{}, false, err
	}
	if err := tx.Commit(ctx); err != nil {
		return Payment{}, false, err
	}
	return out, true, nil
}

// PaidResult is what a successful perform changed (for the license sync).
type PaidResult struct {
	Payment  Payment
	Invoice  Invoice
	Sub      Subscription
	JustPaid bool // false when the payment was already performed (repeat call)
}

func (s *Store) PerformPayment(ctx context.Context, paymentID int64, at time.Time, actor string) (Payment, error) {
	res, err := s.Perform(ctx, paymentID, at, actor)
	return res.Payment, err
}

// Perform is PerformPayment returning the full result.
func (s *Store) Perform(ctx context.Context, paymentID int64, at time.Time, actor string) (PaidResult, error) {
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return PaidResult{}, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	res, err := s.performTx(ctx, tx, paymentID, at, actor)
	if err != nil {
		return PaidResult{}, err
	}
	if err := tx.Commit(ctx); err != nil {
		return PaidResult{}, err
	}
	return res, nil
}

func (s *Store) performTx(ctx context.Context, tx pgx.Tx, paymentID int64, at time.Time, actor string) (PaidResult, error) {
	at = at.UTC()
	var tenant string
	if err := tx.QueryRow(ctx, `SELECT tenant_id FROM payments WHERE id = $1`, paymentID).Scan(&tenant); err != nil {
		if errors.Is(err, pgx.ErrNoRows) {
			return PaidResult{}, ErrNotFound
		}
		return PaidResult{}, err
	}
	if err := lockTenant(ctx, tx, tenant); err != nil {
		return PaidResult{}, err
	}
	pay, err := scanPayment(tx.QueryRow(ctx, `SELECT `+paymentCols+` FROM payments WHERE id = $1 FOR UPDATE`, paymentID))
	if err != nil {
		return PaidResult{}, err
	}
	inv, err := scanInvoice(tx.QueryRow(ctx, `SELECT `+invoiceCols+` FROM invoices WHERE id = $1::uuid FOR UPDATE`, pay.InvoiceID))
	if err != nil {
		return PaidResult{}, err
	}
	switch pay.State {
	case PaymentPerformed:
		sub, _ := subForUpdate(ctx, tx, tenant)
		res := PaidResult{Payment: pay, Invoice: inv}
		if sub != nil {
			res.Sub = *sub
		}
		return res, nil
	case PaymentCreated:
	default:
		return PaidResult{}, ErrStateConflict
	}
	if inv.Status != InvoiceOpen {
		return PaidResult{}, ErrInvoiceNotPayable
	}
	if pay.AmountUZS != inv.AmountUZS {
		return PaidResult{}, ErrAmountMismatch
	}
	if err := ensureTenant(ctx, tx, tenant); err != nil {
		return PaidResult{}, err
	}
	cur, err := subForUpdate(ctx, tx, tenant)
	if err != nil {
		return PaidResult{}, err
	}
	start, end := PaidPeriod(cur, inv.PeriodMonths, at, s.graceDays)
	sub := Subscription{TenantID: tenant, PlanCode: inv.PlanCode, Status: StatusActive, Cycle: inv.Cycle,
		PeriodStart: start, PeriodEnd: end}
	if cur != nil && cur.Status == StatusActive && !cur.PeriodEnd.Before(start) {
		sub.PeriodStart = cur.PeriodStart // a renewal keeps the running subscription's start
	}
	if err := writeSub(ctx, tx, sub, at); err != nil {
		return PaidResult{}, err
	}
	if _, err := tx.Exec(ctx, `UPDATE invoices SET status = 'paid', paid_at = $2, provider = $3, provider_txn_id = $4,
		period_start = $5, period_end = $6, updated_at = $2 WHERE id = $1::uuid`,
		inv.ID, at, pay.Provider, pay.ProviderTxnID, start, end); err != nil {
		return PaidResult{}, fmt.Errorf("billing: mark invoice paid: %w", err)
	}
	if _, err := tx.Exec(ctx, `UPDATE payments SET state = 'performed', performed_at = $2, updated_at = $2 WHERE id = $1`, pay.ID, at); err != nil {
		return PaidResult{}, fmt.Errorf("billing: perform payment: %w", err)
	}
	// Postgres license rows follow the paid period (+ grace, the same end licenses.json gets when
	// BILLING_LICENSE_SYNC is on). Never shortened; revoked / blocked rows untouched.
	licenseEnd := end.AddDate(0, 0, s.graceDays)
	if _, err := tx.Exec(ctx, `UPDATE licenses SET expires_at = GREATEST(COALESCE(expires_at, $2), $2), updated_at = NOW()
		WHERE tenant_id = $1 AND status IN ('active', 'trial')`, tenant, licenseEnd); err != nil {
		return PaidResult{}, fmt.Errorf("billing: extend licenses: %w", err)
	}
	if err := event(ctx, tx, tenant, strp(inv.ID), &pay.ID, "invoice_paid", actor, map[string]any{
		"number": inv.Number, "amount_uzs": inv.AmountUZS, "provider": pay.Provider, "plan_code": inv.PlanCode,
		"period_start": start, "period_end": end,
	}); err != nil {
		return PaidResult{}, err
	}
	pay.State, pay.PerformedAt = PaymentPerformed, &at
	inv.Status, inv.PaidAt, inv.Provider, inv.ProviderTxnID = InvoicePaid, &at, pay.Provider, pay.ProviderTxnID
	inv.PeriodStart, inv.PeriodEnd = &start, &end
	return PaidResult{Payment: pay, Invoice: inv, Sub: sub, JustPaid: true}, nil
}

func (s *Store) CancelPayment(ctx context.Context, paymentID int64, at time.Time, reason int) (Payment, error) {
	at = at.UTC()
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return Payment{}, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	pay, err := scanPayment(tx.QueryRow(ctx, `SELECT `+paymentCols+` FROM payments WHERE id = $1 FOR UPDATE`, paymentID))
	if err != nil {
		return Payment{}, err
	}
	switch pay.State {
	case PaymentCanceled, PaymentCanceledAfterPerform:
		return pay, nil
	case PaymentPerformed:
		return pay, ErrStateConflict
	}
	if _, err := tx.Exec(ctx, `UPDATE payments SET state = 'canceled', canceled_at = $2, cancel_reason = $3, updated_at = $2 WHERE id = $1`,
		pay.ID, at, reason); err != nil {
		return Payment{}, err
	}
	if err := event(ctx, tx, pay.TenantID, strp(pay.InvoiceID), &pay.ID, "payment_canceled", pay.Provider, map[string]any{"reason": reason}); err != nil {
		return Payment{}, err
	}
	if err := tx.Commit(ctx); err != nil {
		return Payment{}, err
	}
	pay.State, pay.CanceledAt, pay.CancelReason = PaymentCanceled, &at, &reason
	return pay, nil
}

func (s *Store) PaymentsByProviderTime(ctx context.Context, provider string, from, to int64) ([]Payment, error) {
	rows, err := s.pool.Query(ctx, `SELECT `+paymentCols+` FROM payments
		WHERE provider = $1 AND provider_time BETWEEN $2 AND $3 ORDER BY provider_time, id LIMIT 10000`, provider, from, to)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []Payment{}
	for rows.Next() {
		p, err := scanPayment(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, p)
	}
	return out, rows.Err()
}

// ---- owner (shop scoped) ----

// Subscription returns the shop's subscription (nil when it was never billed) and its plan.
func (s *Store) Subscription(ctx context.Context) (*Subscription, *Plan, error) {
	shop, err := db.RequireShop(ctx)
	if err != nil {
		return nil, nil, err
	}
	sub, err := scanSub(s.pool.QueryRow(ctx, `SELECT `+subCols+` FROM subscriptions WHERE tenant_id = $1`, shop))
	if errors.Is(err, ErrNotFound) {
		return nil, nil, nil
	}
	if err != nil {
		return nil, nil, err
	}
	p, err := planByCode(ctx, s.pool, sub.PlanCode)
	if err != nil {
		return &sub, nil, err
	}
	return &sub, &p, nil
}

// ListInvoices lists the shop's invoices, newest first.
func (s *Store) ListInvoices(ctx context.Context, limit int) ([]Invoice, error) {
	shop, err := db.RequireShop(ctx)
	if err != nil {
		return nil, err
	}
	return s.queryInvoices(ctx, `SELECT `+invoiceCols+` FROM invoices WHERE tenant_id = $1 ORDER BY created_at DESC, number DESC LIMIT $2`, shop, clampLimit(limit))
}

// ShopInvoice returns one of the shop's invoices (ErrNotFound for another shop's id).
func (s *Store) ShopInvoice(ctx context.Context, id string) (Invoice, error) {
	shop, err := db.RequireShop(ctx)
	if err != nil {
		return Invoice{}, err
	}
	if !uuidRe.MatchString(id) {
		return Invoice{}, ErrNotFound
	}
	return scanInvoice(s.pool.QueryRow(ctx, `SELECT `+invoiceCols+` FROM invoices WHERE id = $1::uuid AND tenant_id = $2`, id, shop))
}

func clampLimit(n int) int {
	if n <= 0 || n > 500 {
		return 100
	}
	return n
}

func (s *Store) queryInvoices(ctx context.Context, sql string, args ...any) ([]Invoice, error) {
	rows, err := s.pool.Query(ctx, sql, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []Invoice{}
	for rows.Next() {
		i, err := scanInvoice(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, i)
	}
	return out, rows.Err()
}

// CreateInvoice opens an invoice for the next period of a plan for the shop in ctx. An open invoice for the same
// plan and cycle is returned as is (created=false); a different open one is voided first, unless a provider
// transaction is in flight on it (ErrInvoiceBusy).
func (s *Store) CreateInvoice(ctx context.Context, planCode, cycle, actor string, now time.Time) (Invoice, bool, error) {
	shop, err := db.RequireShop(ctx)
	if err != nil {
		return Invoice{}, false, err
	}
	now = now.UTC()
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return Invoice{}, false, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	plan, err := planByCode(ctx, tx, planCode)
	if err != nil {
		return Invoice{}, false, err
	}
	amount, months, err := PriceFor(plan, cycle)
	if err != nil {
		return Invoice{}, false, err
	}
	if err := lockTenant(ctx, tx, shop); err != nil {
		return Invoice{}, false, err
	}
	if err := ensureTenant(ctx, tx, shop); err != nil {
		return Invoice{}, false, err
	}
	open, err := scanInvoice(tx.QueryRow(ctx, `SELECT `+invoiceCols+` FROM invoices WHERE tenant_id = $1 AND status = 'open' FOR UPDATE`, shop))
	switch {
	case err == nil:
		if open.PlanCode == plan.Code && open.Cycle == cycle && open.AmountUZS == amount {
			return open, false, tx.Commit(ctx)
		}
		var busy bool
		if err := tx.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM payments WHERE invoice_id = $1::uuid AND state = 'created')`, open.ID).Scan(&busy); err != nil {
			return Invoice{}, false, err
		}
		if busy {
			return Invoice{}, false, ErrInvoiceBusy
		}
		if _, err := tx.Exec(ctx, `UPDATE invoices SET status = 'void', updated_at = $2 WHERE id = $1::uuid`, open.ID, now); err != nil {
			return Invoice{}, false, err
		}
		if err := event(ctx, tx, shop, strp(open.ID), nil, "invoice_voided", actor, map[string]any{"number": open.Number, "reason": "replaced"}); err != nil {
			return Invoice{}, false, err
		}
	case !errors.Is(err, ErrNotFound):
		return Invoice{}, false, err
	}
	cur, err := subForUpdate(ctx, tx, shop)
	if err != nil {
		return Invoice{}, false, err
	}
	start, end := PaidPeriod(cur, months, now, s.graceDays)
	due := start
	if !due.After(now) {
		due = now.Add(72 * time.Hour)
	}
	year := InvoiceYear(now)
	var seq int64
	if err := tx.QueryRow(ctx, `INSERT INTO invoice_counters (year, last) VALUES ($1, 1)
		ON CONFLICT (year) DO UPDATE SET last = invoice_counters.last + 1 RETURNING last`, year).Scan(&seq); err != nil {
		return Invoice{}, false, err
	}
	inv, err := scanInvoice(tx.QueryRow(ctx, `
		INSERT INTO invoices (number, tenant_id, plan_code, billing_cycle, period_months, amount_uzs, period_start,
		                      period_end, status, due_at, created_by, created_at, updated_at)
		VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'open', $9, $10, $11, $11)
		RETURNING `+invoiceCols,
		InvoiceNumber(year, seq), shop, plan.Code, cycle, months, amount, start, end, due, actor, now))
	if err != nil {
		return Invoice{}, false, err
	}
	if err := event(ctx, tx, shop, strp(inv.ID), nil, "invoice_created", actor, map[string]any{
		"number": inv.Number, "plan_code": plan.Code, "billing_cycle": cycle, "amount_uzs": amount,
	}); err != nil {
		return Invoice{}, false, err
	}
	if err := tx.Commit(ctx); err != nil {
		return Invoice{}, false, err
	}
	return inv, true, nil
}

// ---- admin ----

// ListAllSubscriptions lists subscriptions (status filter optional), soonest period end first.
func (s *Store) ListAllSubscriptions(ctx context.Context, status, shop string, limit int) ([]Subscription, error) {
	rows, err := s.pool.Query(ctx, `SELECT `+subCols+` FROM subscriptions WHERE ($1 = '' OR status = $1) AND ($2 = '' OR tenant_id = $2)
		ORDER BY period_end, tenant_id LIMIT $3`, status, shop, clampLimit(limit))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []Subscription{}
	for rows.Next() {
		sub, err := scanSub(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, sub)
	}
	return out, rows.Err()
}

// ListAllInvoices lists invoices across shops (status and shop filters optional), newest first.
func (s *Store) ListAllInvoices(ctx context.Context, status, shop string, limit int) ([]Invoice, error) {
	return s.queryInvoices(ctx, `SELECT `+invoiceCols+` FROM invoices WHERE ($1 = '' OR status = $1) AND ($2 = '' OR tenant_id = $2)
		ORDER BY created_at DESC, number DESC LIMIT $3`, status, shop, clampLimit(limit))
}

// MarkPaidManual records a cash / bank transfer payment for an open invoice and performs it, with an
// admin_audit_log entry, in one transaction. The provider transaction id is the invoice id, so one invoice can be
// marked paid once per method; a second call returns the stored result.
func (s *Store) MarkPaidManual(ctx context.Context, invoiceID, method, reference, actor string, now time.Time) (PaidResult, error) {
	if method != ProviderCash && method != ProviderBank {
		return PaidResult{}, fmt.Errorf("method must be cash or bank")
	}
	inv, err := s.InvoiceByID(ctx, invoiceID)
	if err != nil {
		return PaidResult{}, err
	}
	now = now.UTC()
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return PaidResult{}, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	raw, _ := json.Marshal(map[string]string{"reference": reference, "actor": actor})
	var id int64
	err = tx.QueryRow(ctx, `
		INSERT INTO payments (provider, provider_txn_id, invoice_id, tenant_id, state, amount_uzs, provider_time, raw, created_at, updated_at)
		VALUES ($1, $2, $8::uuid, $3, 'created', $4, $5, $6::jsonb, $7, $7)
		ON CONFLICT (provider, provider_txn_id) DO UPDATE SET updated_at = payments.updated_at
		RETURNING id`, method, inv.ID, inv.TenantID, inv.AmountUZS, now.UnixMilli(), string(raw), now, inv.ID).Scan(&id)
	if err != nil {
		return PaidResult{}, err
	}
	res, err := s.performTx(ctx, tx, id, now, actor)
	if err != nil {
		return PaidResult{}, err
	}
	if res.JustPaid {
		if err := adminAudit(ctx, tx, actor, "billing_invoice_mark_paid", inv.TenantID, map[string]any{
			"invoice": inv.Number, "method": method, "reference": reference, "amount_uzs": inv.AmountUZS,
			"period_end": res.Sub.PeriodEnd,
		}); err != nil {
			return PaidResult{}, err
		}
	}
	if err := tx.Commit(ctx); err != nil {
		return PaidResult{}, err
	}
	return res, nil
}

// ExtendTrial starts or extends a trial for the shop in ctx: a shop without a subscription (or a lapsed one)
// gets `days` from now on the trial plan; a running trial gets `days` added to its end. An active (paid)
// subscription is refused with ErrSubscriptionLive.
func (s *Store) ExtendTrial(ctx context.Context, days int, planCode, actor string, now time.Time) (Subscription, error) {
	shop, err := db.RequireShop(ctx)
	if err != nil {
		return Subscription{}, err
	}
	if days < 1 || days > 366 {
		return Subscription{}, fmt.Errorf("days must be 1..366")
	}
	now = now.UTC()
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return Subscription{}, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	if err := lockTenant(ctx, tx, shop); err != nil {
		return Subscription{}, err
	}
	if err := ensureTenant(ctx, tx, shop); err != nil {
		return Subscription{}, err
	}
	cur, err := subForUpdate(ctx, tx, shop)
	if err != nil {
		return Subscription{}, err
	}
	var sub Subscription
	switch {
	case cur != nil && cur.Status == StatusActive:
		return Subscription{}, ErrSubscriptionLive
	case cur != nil && cur.Status == StatusTrialing:
		sub = *cur
		base := cur.PeriodEnd
		if base.Before(now) {
			base = now
		}
		sub.PeriodEnd = base.AddDate(0, 0, days)
	default:
		if _, err := planByCode(ctx, tx, planCode); err != nil {
			return Subscription{}, err
		}
		sub = Subscription{TenantID: shop, PlanCode: planCode, Cycle: CycleMonthly, PeriodStart: now, PeriodEnd: now.AddDate(0, 0, days)}
		if cur != nil {
			sub.Cycle = cur.Cycle
		}
	}
	sub.Status, sub.GraceUntil, sub.CancelAtPeriodEnd = StatusTrialing, nil, false
	if err := writeSub(ctx, tx, sub, now); err != nil {
		return Subscription{}, err
	}
	details := map[string]any{"days": days, "plan_code": sub.PlanCode, "period_end": sub.PeriodEnd}
	if cur != nil {
		details["from_status"], details["from_period_end"] = cur.Status, cur.PeriodEnd
	}
	if err := event(ctx, tx, shop, nil, nil, "trial_extended", actor, details); err != nil {
		return Subscription{}, err
	}
	if err := adminAudit(ctx, tx, actor, "billing_trial_extend", shop, details); err != nil {
		return Subscription{}, err
	}
	if err := tx.Commit(ctx); err != nil {
		return Subscription{}, err
	}
	return sub, nil
}

// ChangePlan switches the plan of the shop in ctx, effective immediately and without proration (the next invoice
// uses the new price). A free plan reactivates a lapsed subscription (free plans never expire).
func (s *Store) ChangePlan(ctx context.Context, planCode, actor string, now time.Time) (Subscription, error) {
	shop, err := db.RequireShop(ctx)
	if err != nil {
		return Subscription{}, err
	}
	now = now.UTC()
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return Subscription{}, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	plan, err := planByCode(ctx, tx, planCode)
	if err != nil {
		return Subscription{}, err
	}
	if err := lockTenant(ctx, tx, shop); err != nil {
		return Subscription{}, err
	}
	cur, err := subForUpdate(ctx, tx, shop)
	if err != nil {
		return Subscription{}, err
	}
	if cur == nil {
		return Subscription{}, ErrNoSubscription
	}
	sub := *cur
	sub.PlanCode = plan.Code
	if plan.PriceUZS <= 0 && (sub.Status == StatusPastDue || sub.Status == StatusSuspended) {
		sub.Status, sub.GraceUntil = StatusActive, nil
	}
	if err := writeSub(ctx, tx, sub, now); err != nil {
		return Subscription{}, err
	}
	details := map[string]any{"from_plan": cur.PlanCode, "to_plan": plan.Code, "status": sub.Status}
	if err := event(ctx, tx, shop, nil, nil, "plan_changed", actor, details); err != nil {
		return Subscription{}, err
	}
	if err := adminAudit(ctx, tx, actor, "billing_plan_change", shop, details); err != nil {
		return Subscription{}, err
	}
	if err := tx.Commit(ctx); err != nil {
		return Subscription{}, err
	}
	return sub, nil
}

// Transitioned is one reconciler state change.
type Transitioned struct {
	TenantID string
	From, To string
}

// RunTransitions applies Transition to every subscription that may be due (trialing / active / past_due on a
// paid plan), each in its own short transaction. Idempotent.
func (s *Store) RunTransitions(ctx context.Context, now time.Time) ([]Transitioned, error) {
	now = now.UTC()
	rows, err := s.pool.Query(ctx, `SELECT s.tenant_id FROM subscriptions s JOIN plans p ON p.code = s.plan_code
		WHERE p.price_uzs > 0 AND (
		      (s.status IN ('trialing', 'active') AND s.period_end <= $1)
		   OR (s.status = 'past_due' AND (s.grace_until IS NULL OR s.grace_until <= $1)))
		ORDER BY s.period_end LIMIT 5000`, now)
	if err != nil {
		return nil, err
	}
	var due []string
	for rows.Next() {
		var t string
		if err := rows.Scan(&t); err != nil {
			rows.Close()
			return nil, err
		}
		due = append(due, t)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return nil, err
	}
	var out []Transitioned
	for _, t := range due {
		tr, changed, err := s.transitionOne(ctx, t, now)
		if err != nil {
			return out, fmt.Errorf("billing: transition %s: %w", t, err)
		}
		if changed {
			out = append(out, tr)
		}
	}
	return out, nil
}

func (s *Store) transitionOne(ctx context.Context, tenant string, now time.Time) (Transitioned, bool, error) {
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return Transitioned{}, false, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	if err := lockTenant(ctx, tx, tenant); err != nil {
		return Transitioned{}, false, err
	}
	cur, err := subForUpdate(ctx, tx, tenant)
	if err != nil || cur == nil {
		return Transitioned{}, false, err
	}
	plan, err := planByCode(ctx, tx, cur.PlanCode)
	if err != nil {
		return Transitioned{}, false, err
	}
	status, grace, changed := Transition(*cur, plan.PriceUZS, now, s.graceDays)
	if !changed {
		return Transitioned{}, false, nil
	}
	sub := *cur
	sub.Status, sub.GraceUntil = status, grace
	if err := writeSub(ctx, tx, sub, now); err != nil {
		return Transitioned{}, false, err
	}
	if err := event(ctx, tx, tenant, nil, nil, "status_"+status, "system:billing", map[string]any{
		"from": cur.Status, "to": status, "period_end": cur.PeriodEnd, "grace_until": grace,
	}); err != nil {
		return Transitioned{}, false, err
	}
	if err := tx.Commit(ctx); err != nil {
		return Transitioned{}, false, err
	}
	return Transitioned{TenantID: tenant, From: cur.Status, To: status}, true, nil
}

// LicenseTarget is the license end a billed shop is owed (period end + grace).
type LicenseTarget struct {
	TenantID string
	Until    time.Time
}

// LicenseTargets lists the shops whose paid / trial period should keep their license alive (reconciler for the
// optional licenses.json sync; ExtendShopUntil never shortens, so repeating it is harmless).
func (s *Store) LicenseTargets(ctx context.Context, now time.Time) ([]LicenseTarget, error) {
	rows, err := s.pool.Query(ctx, `SELECT s.tenant_id, s.period_end FROM subscriptions s JOIN plans p ON p.code = s.plan_code
		WHERE s.status IN ('active', 'trialing', 'past_due') AND s.period_end > $1 - make_interval(days => $2)
		ORDER BY s.tenant_id LIMIT 10000`, now.UTC(), s.graceDays)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []LicenseTarget
	for rows.Next() {
		var t LicenseTarget
		if err := rows.Scan(&t.TenantID, &t.Until); err != nil {
			return nil, err
		}
		t.Until = t.Until.AddDate(0, 0, s.graceDays)
		out = append(out, t)
	}
	return out, rows.Err()
}

// AdminAudit appends one admin_audit_log entry.
func (s *Store) AdminAudit(ctx context.Context, actor, action, tenant string, details any) error {
	return adminAudit(ctx, s.pool, actor, action, tenant, details)
}

// RecordEvent appends a billing event outside any other change (e.g. a failed license sync).
func (s *Store) RecordEvent(ctx context.Context, tenant, kind, actor string, details any) error {
	return event(ctx, s.pool, tenant, nil, nil, kind, actor, details)
}
