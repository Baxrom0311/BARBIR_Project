package billing

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/jackc/pgx/v5/pgxpool"
)

// pgBilling opens a private schema (other packages TRUNCATE shared tables in parallel) with every migration
// applied. Runs only when BARIBR_TEST_DATABASE_URL is set.
func pgBilling(t *testing.T, schema string) *pgxpool.Pool {
	t.Helper()
	u := os.Getenv("BARIBR_TEST_DATABASE_URL")
	if u == "" {
		t.Skip("BARIBR_TEST_DATABASE_URL not set")
	}
	ctx := context.Background()
	admin, err := pgxpool.New(ctx, u)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(admin.Close)
	_, _ = admin.Exec(ctx, `DROP SCHEMA IF EXISTS `+schema+` CASCADE`)
	if _, err := admin.Exec(ctx, `CREATE SCHEMA `+schema); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _, _ = admin.Exec(context.Background(), `DROP SCHEMA `+schema+` CASCADE`) })
	sep := "?"
	if strings.Contains(u, "?") {
		sep = "&"
	}
	st, err := db.Connect(ctx, u+sep+"search_path="+schema)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(st.Close)
	return st.Pool()
}

type fakeLicense struct {
	mu    sync.Mutex
	calls map[string]time.Time
	fail  error
}

func (f *fakeLicense) ExtendShopUntil(shop string, until time.Time) (time.Time, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.fail != nil {
		return time.Time{}, f.fail
	}
	if f.calls == nil {
		f.calls = map[string]time.Time{}
	}
	if cur, ok := f.calls[shop]; !ok || until.After(cur) {
		f.calls[shop] = until
	}
	return f.calls[shop], nil
}

func (f *fakeLicense) get(shop string) time.Time {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.calls[shop]
}

func pgScalar[T any](t *testing.T, pool *pgxpool.Pool, sql string, args ...any) T {
	t.Helper()
	var v T
	if err := pool.QueryRow(context.Background(), sql, args...).Scan(&v); err != nil {
		t.Fatalf("%s: %v", sql, err)
	}
	return v
}

func TestPostgresBillingLifecycle(t *testing.T) {
	pool := pgBilling(t, "billing_lifecycle")
	ctx := context.Background()
	now := time.Date(2027, 3, 10, 7, 0, 0, 0, time.UTC)
	lic := &fakeLicense{}
	svc := NewService(pool, Config{GraceDays: 14, LicenseSync: true, TrialPlan: "dokon", PaymeMerchantID: "m", PaymeKey: "k"}, lic)
	svc.Now = func() time.Time { return now }
	const shopA, shopB = "lic-billing-a", "trial-billing-b"
	ctxA, ctxB := db.WithShop(ctx, shopA), db.WithShop(ctx, shopB)
	// shop A has a mirrored license row that billing must extend
	if _, err := pool.Exec(ctx, `INSERT INTO tenants (id, status) VALUES ($1, 'active')`, shopA); err != nil {
		t.Fatal(err)
	}
	if _, err := pool.Exec(ctx, `INSERT INTO licenses (id, tenant_id, kind, expires_at, status) VALUES ('lk_a', $1, 'license', $2, 'active')`,
		shopA, now.AddDate(0, 0, 3)); err != nil {
		t.Fatal(err)
	}

	// fail closed without a shop
	if _, _, err := svc.CreateInvoice(ctx, "dokon", CycleMonthly, "t"); !errors.Is(err, db.ErrShopContextMissing) {
		t.Fatalf("unscoped create: %v", err)
	}
	if _, err := svc.Store.ListInvoices(ctx, 10); !errors.Is(err, db.ErrShopContextMissing) {
		t.Fatalf("unscoped list: %v", err)
	}
	if _, _, err := svc.Store.Subscription(ctx); !errors.Is(err, db.ErrShopContextMissing) {
		t.Fatalf("unscoped subscription: %v", err)
	}
	// free plan and bad cycle are refused
	if _, _, err := svc.CreateInvoice(ctxA, "bepul", CycleMonthly, "t"); !errors.Is(err, ErrBadPlan) {
		t.Fatalf("free plan: %v", err)
	}
	if _, _, err := svc.CreateInvoice(ctxA, "nope", CycleMonthly, "t"); !errors.Is(err, ErrBadPlan) {
		t.Fatalf("unknown plan: %v", err)
	}
	if _, _, err := svc.CreateInvoice(ctxA, "dokon", "weekly", "t"); !errors.Is(err, ErrBadCycle) {
		t.Fatalf("bad cycle: %v", err)
	}

	// never billed: cloud allowed
	if !svc.CloudAllowed(shopA) {
		t.Fatal("never-billed shop must keep cloud features")
	}

	inv, created, err := svc.CreateInvoice(ctxA, "dokon", CycleMonthly, "web:owner")
	if err != nil || !created || inv.Number != "BB-2027-000001" || inv.AmountUZS != 149000 || inv.Status != InvoiceOpen || inv.TenantID != shopA {
		t.Fatalf("first invoice: %+v %v %v", inv, created, err)
	}
	same, created, err := svc.CreateInvoice(ctxA, "dokon", CycleMonthly, "web:owner")
	if err != nil || created || same.ID != inv.ID {
		t.Fatalf("same plan again must return the open invoice: %+v %v %v", same, created, err)
	}
	annual, created, err := svc.CreateInvoice(ctxA, "dokon", CycleAnnual, "web:owner")
	if err != nil || !created || annual.Number != "BB-2027-000002" || annual.AmountUZS != 1490000 || annual.PeriodMonths != 12 {
		t.Fatalf("annual invoice: %+v %v %v", annual, created, err)
	}
	if old, _ := svc.InvoiceByID(ctx, inv.ID); old.Status != InvoiceVoid {
		t.Fatalf("replaced invoice must be void: %s", old.Status)
	}
	// tenant isolation: B never sees A's invoice
	if _, err := svc.Store.ShopInvoice(ctxB, annual.ID); !errors.Is(err, ErrNotFound) {
		t.Fatalf("cross-shop invoice: %v", err)
	}
	if l, err := svc.Store.ListInvoices(ctxB, 10); err != nil || len(l) != 0 {
		t.Fatalf("cross-shop list: %v %v", l, err)
	}

	// Payme pays the annual invoice through the real store
	p := &Payme{Key: "k", Ledger: svc, Now: svc.Now}
	pay, _, err := svc.CreatePayment(ctx, Payment{Provider: ProviderPayme, ProviderTxnID: "pm-1", InvoiceID: annual.ID,
		TenantID: shopA, AmountUZS: annual.AmountUZS, ProviderTime: now.UnixMilli(), CreatedAt: now}, []byte(`{"x":1}`))
	if err != nil || pay.State != PaymentCreated {
		t.Fatalf("create payment: %+v %v", pay, err)
	}
	// a provider transaction in flight blocks replacing the invoice
	if _, _, err := svc.CreateInvoice(ctxA, "biznes", CycleMonthly, "web:owner"); !errors.Is(err, ErrInvoiceBusy) {
		t.Fatalf("busy invoice: %v", err)
	}
	if dup, created, err := svc.CreatePayment(ctx, Payment{Provider: ProviderPayme, ProviderTxnID: "pm-1", InvoiceID: annual.ID,
		TenantID: shopA, AmountUZS: annual.AmountUZS, CreatedAt: now}, nil); err != nil || created || dup.ID != pay.ID {
		t.Fatalf("idempotent create: %+v %v %v", dup, created, err)
	}
	if pend, ok, err := svc.PendingPayment(ctx, ProviderPayme, annual.ID); err != nil || !ok || pend.ID != pay.ID {
		t.Fatalf("pending: %+v %v %v", pend, ok, err)
	}
	done, err := svc.PerformPayment(ctx, pay.ID, now, "payme")
	if err != nil || done.State != PaymentPerformed {
		t.Fatalf("perform: %+v %v", done, err)
	}
	again, err := svc.PerformPayment(ctx, pay.ID, now.Add(time.Hour), "payme")
	if err != nil || again.State != PaymentPerformed || !again.PerformedAt.Equal(*done.PerformedAt) {
		t.Fatalf("repeat perform must be a no-op: %+v %v", again, err)
	}
	if _, err := svc.CancelPayment(ctx, pay.ID, now, 5); !errors.Is(err, ErrStateConflict) {
		t.Fatalf("cancel performed: %v", err)
	}
	wantEnd := AddMonths(now, 12)
	sub, plan, err := svc.Store.Subscription(ctxA)
	if err != nil || sub == nil || sub.Status != StatusActive || sub.PlanCode != "dokon" || sub.Cycle != CycleAnnual ||
		!sub.PeriodEnd.Equal(wantEnd) || plan == nil || plan.Code != "dokon" {
		t.Fatalf("subscription after payment: %+v %+v %v", sub, plan, err)
	}
	paid, _ := svc.InvoiceByID(ctx, annual.ID)
	if paid.Status != InvoicePaid || paid.Provider != ProviderPayme || paid.ProviderTxnID != "pm-1" || paid.PeriodEnd == nil || !paid.PeriodEnd.Equal(wantEnd) {
		t.Fatalf("paid invoice: %+v", paid)
	}
	if st := pgScalar[string](t, pool, `SELECT status FROM tenants WHERE id = $1`, shopA); st != "active" {
		t.Fatalf("tenant status: %s", st)
	}
	licEnd := wantEnd.AddDate(0, 0, 14)
	if got := pgScalar[time.Time](t, pool, `SELECT expires_at FROM licenses WHERE id = 'lk_a'`); !got.Equal(licEnd) {
		t.Fatalf("pg license expires_at %s want %s", got, licEnd)
	}
	if got := lic.get(shopA); !got.Equal(licEnd) {
		t.Fatalf("licenses.json sync %s want %s", got, licEnd)
	}
	if n := pgScalar[int64](t, pool, `SELECT count(*) FROM billing_events WHERE tenant_id = $1 AND kind = 'invoice_paid'`, shopA); n != 1 {
		t.Fatalf("invoice_paid events: %d", n)
	}
	// a second payment of the same (paid) invoice cannot perform
	pay2, _, _ := svc.CreatePayment(ctx, Payment{Provider: ProviderClick, ProviderTxnID: "ck-1", InvoiceID: annual.ID, TenantID: shopA, AmountUZS: annual.AmountUZS, CreatedAt: now}, nil)
	if _, err := svc.PerformPayment(ctx, pay2.ID, now, "click"); !errors.Is(err, ErrInvoiceNotPayable) {
		t.Fatalf("double pay: %v", err)
	}
	// Payme statement sees the performed transaction
	if l, err := svc.PaymentsByProviderTime(ctx, ProviderPayme, now.UnixMilli()-1, now.UnixMilli()+1); err != nil || len(l) != 1 || l[0].ProviderTxnID != "pm-1" {
		t.Fatalf("statement: %+v %v", l, err)
	}
	_ = p

	// the license import must not flip a billed tenant's status any more
	if _, err := pool.Exec(ctx, `UPDATE tenants SET status = 'active' WHERE id = $1`, shopA); err != nil {
		t.Fatal(err)
	}

	// period ends: past_due (cloud still allowed), then suspended after the grace (cloud refused)
	now = wantEnd.Add(time.Minute)
	svc.RunOnce(ctx)
	if sub, _, _ := svc.Store.Subscription(ctxA); sub.Status != StatusPastDue || sub.GraceUntil == nil || !sub.GraceUntil.Equal(wantEnd.AddDate(0, 0, 14)) {
		t.Fatalf("past_due: %+v", sub)
	}
	if !svc.CloudAllowed(shopA) {
		t.Fatal("past_due keeps cloud features during the grace")
	}
	now = wantEnd.AddDate(0, 0, 14).Add(time.Minute)
	svc.RunOnce(ctx)
	svc.RunOnce(ctx) // idempotent
	if sub, _, _ := svc.Store.Subscription(ctxA); sub.Status != StatusSuspended {
		t.Fatalf("suspended: %+v", sub)
	}
	if svc.CloudAllowed(shopA) {
		t.Fatal("suspended shop must lose cloud features")
	}
	if st := pgScalar[string](t, pool, `SELECT status FROM tenants WHERE id = $1`, shopA); st != "suspended" {
		t.Fatalf("tenant status: %s", st)
	}
	if n := pgScalar[int64](t, pool, `SELECT count(*) FROM billing_events WHERE tenant_id = $1 AND kind LIKE 'status_%'`, shopA); n != 2 {
		t.Fatalf("status events: %d", n)
	}

	// bank transfer: admin marks a new invoice paid; the period starts now (suspension days are not billed)
	inv3, _, err := svc.CreateInvoice(ctxA, "biznes", CycleMonthly, adminActorForTest)
	if err != nil {
		t.Fatal(err)
	}
	res, err := svc.MarkPaidManual(ctx, inv3.ID, ProviderBank, "p/p 1234", adminActorForTest)
	if err != nil || !res.JustPaid || res.Sub.Status != StatusActive || !res.Sub.PeriodStart.Equal(now) || !res.Sub.PeriodEnd.Equal(AddMonths(now, 1)) || res.Sub.PlanCode != "biznes" {
		t.Fatalf("manual pay: %+v %v", res, err)
	}
	if res2, err := svc.MarkPaidManual(ctx, inv3.ID, ProviderBank, "p/p 1234", adminActorForTest); err != nil || res2.JustPaid {
		t.Fatalf("repeat manual pay: %+v %v", res2, err)
	}
	if _, err := svc.MarkPaidManual(ctx, inv3.ID, ProviderCash, "", adminActorForTest); !errors.Is(err, ErrInvoiceNotPayable) {
		t.Fatalf("second method on a paid invoice: %v", err)
	}
	if !svc.CloudAllowed(shopA) {
		t.Fatal("payment must restore cloud features at once (cache invalidated)")
	}
	if n := pgScalar[int64](t, pool, `SELECT count(*) FROM admin_audit_log WHERE tenant_id = $1 AND action = 'billing_invoice_mark_paid'`, shopA); n != 1 {
		t.Fatalf("mark paid audit entries: %d", n)
	}

	// trials: B gets one, A (active) is refused; plan change is audited
	if _, err := svc.ExtendTrial(ctxA, 7, adminActorForTest); !errors.Is(err, ErrSubscriptionLive) {
		t.Fatalf("trial on active: %v", err)
	}
	tr, err := svc.ExtendTrial(ctxB, 10, adminActorForTest)
	if err != nil || tr.Status != StatusTrialing || !tr.PeriodEnd.Equal(now.AddDate(0, 0, 10)) || tr.PlanCode != "dokon" {
		t.Fatalf("trial: %+v %v", tr, err)
	}
	tr, err = svc.ExtendTrial(ctxB, 5, adminActorForTest)
	if err != nil || !tr.PeriodEnd.Equal(now.AddDate(0, 0, 15)) {
		t.Fatalf("trial extension: %+v %v", tr, err)
	}
	if got := lic.get(shopB); !got.Equal(now.AddDate(0, 0, 15+14)) {
		t.Fatalf("trial license sync: %s", got)
	}
	if st := pgScalar[string](t, pool, `SELECT status FROM tenants WHERE id = $1`, shopB); st != "trial" {
		t.Fatalf("trial tenant status: %s", st)
	}
	if _, err := svc.ChangePlan(db.WithShop(ctx, "never-billed"), "biznes", adminActorForTest); !errors.Is(err, ErrNoSubscription) {
		t.Fatalf("plan change without subscription: %v", err)
	}
	if s, err := svc.ChangePlan(ctxB, "biznes", adminActorForTest); err != nil || s.PlanCode != "biznes" {
		t.Fatalf("plan change: %+v %v", s, err)
	}
	if n := pgScalar[int64](t, pool, `SELECT count(*) FROM admin_audit_log WHERE action IN ('billing_trial_extend', 'billing_plan_change')`); n != 3 {
		t.Fatalf("trial / plan audit entries: %d", n)
	}
	// admin listings
	if l, err := svc.Store.ListAllSubscriptions(ctx, StatusTrialing, "", 10); err != nil || len(l) != 1 || l[0].TenantID != shopB {
		t.Fatalf("admin subscriptions: %+v %v", l, err)
	}
	if l, err := svc.Store.ListAllInvoices(ctx, InvoicePaid, "", 10); err != nil || len(l) != 2 {
		t.Fatalf("admin invoices: %+v %v", l, err)
	}
	// billing_events is append-only
	if _, err := pool.Exec(ctx, `DELETE FROM billing_events`); err == nil {
		t.Fatal("billing_events must refuse DELETE")
	}
}

const adminActorForTest = "admin-token"

func TestPostgresInvoiceNumbersAreUniqueUnderConcurrency(t *testing.T) {
	pool := pgBilling(t, "billing_numbers")
	ctx := context.Background()
	now := time.Date(2027, 1, 5, 7, 0, 0, 0, time.UTC)
	st := NewStore(pool, 14)
	const n = 12
	var wg sync.WaitGroup
	numbers := make([]string, n)
	errs := make([]error, n)
	for i := 0; i < n; i++ {
		wg.Add(1)
		go func(i int) {
			defer wg.Done()
			inv, _, err := st.CreateInvoice(db.WithShop(ctx, fmt.Sprintf("shop-num-%02d", i)), "dokon", CycleMonthly, "t", now)
			numbers[i], errs[i] = inv.Number, err
		}(i)
	}
	wg.Wait()
	seen := map[string]bool{}
	for i := 0; i < n; i++ {
		if errs[i] != nil {
			t.Fatalf("invoice %d: %v", i, errs[i])
		}
		if seen[numbers[i]] {
			t.Fatalf("duplicate number %s", numbers[i])
		}
		seen[numbers[i]] = true
	}
	for i := 1; i <= n; i++ {
		if !seen[InvoiceNumber(2027, int64(i))] {
			t.Fatalf("numbers must be gapless 1..%d: %v", n, numbers)
		}
	}
	// a new year starts again at 1
	inv, _, err := st.CreateInvoice(db.WithShop(ctx, "shop-next-year"), "dokon", CycleMonthly, "t", time.Date(2028, 1, 2, 0, 0, 0, 0, time.UTC))
	if err != nil || inv.Number != "BB-2028-000001" {
		t.Fatalf("new year: %s %v", inv.Number, err)
	}
}
