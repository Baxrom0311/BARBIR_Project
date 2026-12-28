package billing

import (
	"context"
	"errors"
	"log"
	"net/http"
	"sync"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/jackc/pgx/v5/pgxpool"
)

// LicenseExtender is the slice of the JSON license service billing needs (license.Service.ExtendShopUntil).
type LicenseExtender interface {
	ExtendShopUntil(shopID string, until time.Time) (time.Time, error)
}

const (
	cloudCacheTTL   = time.Minute
	runEvery        = time.Hour
	cloudLookupWait = 2 * time.Second
)

// Service ties the store, the provider webhooks, the optional license sync and the cloud entitlement together.
// It implements Ledger (the store's, plus the license sync after a payment).
type Service struct {
	Store   *Store
	Cfg     Config
	License LicenseExtender // nil or Cfg.LicenseSync=false: licenses.json is not touched
	Now     func() time.Time

	payme *Payme
	click *Click

	mu    sync.Mutex
	cache map[string]cloudEntry
}

type cloudEntry struct {
	allowed bool
	at      time.Time
}

// NewService builds the billing service over a PostgreSQL pool.
func NewService(pool *pgxpool.Pool, cfg Config, lic LicenseExtender) *Service {
	s := &Service{Store: NewStore(pool, cfg.GraceDays), Cfg: cfg, License: lic, cache: map[string]cloudEntry{}}
	if cfg.PaymeEnabled() {
		s.payme = &Payme{Key: cfg.PaymeKey, Ledger: s, Now: s.now}
	}
	if cfg.ClickEnabled() {
		s.click = &Click{ServiceID: cfg.ClickServiceID, SecretKey: cfg.ClickSecret, Ledger: s, Now: s.now}
	}
	return s
}

func (s *Service) now() time.Time {
	if s.Now != nil {
		return s.Now()
	}
	return time.Now()
}

// Payme returns the Merchant API handler, nil when Payme is not configured.
func (s *Service) Payme() http.Handler {
	if s == nil || s.payme == nil {
		return nil
	}
	return s.payme
}

// Click returns the SHOP API handler, nil when Click is not configured.
func (s *Service) Click() *Click {
	if s == nil {
		return nil
	}
	return s.click
}

// ---- Ledger ----

func (s *Service) InvoiceByID(ctx context.Context, id string) (Invoice, error) {
	return s.Store.InvoiceByID(ctx, id)
}

func (s *Service) PaymentByTxn(ctx context.Context, provider, txnID string) (Payment, error) {
	return s.Store.PaymentByTxn(ctx, provider, txnID)
}

func (s *Service) PendingPayment(ctx context.Context, provider, invoiceID string) (Payment, bool, error) {
	return s.Store.PendingPayment(ctx, provider, invoiceID)
}

func (s *Service) CreatePayment(ctx context.Context, p Payment, raw []byte) (Payment, bool, error) {
	return s.Store.CreatePayment(ctx, p, raw)
}

func (s *Service) PerformPayment(ctx context.Context, paymentID int64, at time.Time, actor string) (Payment, error) {
	res, err := s.Store.Perform(ctx, paymentID, at, actor)
	if err != nil {
		return Payment{}, err
	}
	s.afterPaid(ctx, res)
	return res.Payment, nil
}

func (s *Service) CancelPayment(ctx context.Context, paymentID int64, at time.Time, reason int) (Payment, error) {
	return s.Store.CancelPayment(ctx, paymentID, at, reason)
}

func (s *Service) PaymentsByProviderTime(ctx context.Context, provider string, from, to int64) ([]Payment, error) {
	return s.Store.PaymentsByProviderTime(ctx, provider, from, to)
}

// ---- payments and admin actions ----

// MarkPaidManual marks an invoice paid by cash / bank transfer (admin).
func (s *Service) MarkPaidManual(ctx context.Context, invoiceID, method, reference, actor string) (PaidResult, error) {
	res, err := s.Store.MarkPaidManual(ctx, invoiceID, method, reference, actor, s.now())
	if err != nil {
		return res, err
	}
	s.afterPaid(ctx, res)
	return res, nil
}

// ExtendTrial starts / extends the trial of the shop in ctx (admin).
func (s *Service) ExtendTrial(ctx context.Context, days int, actor string) (Subscription, error) {
	sub, err := s.Store.ExtendTrial(ctx, days, s.Cfg.TrialPlan, actor, s.now())
	if err == nil {
		s.forget(sub.TenantID)
		s.syncLicense(ctx, sub.TenantID, sub.PeriodEnd)
	}
	return sub, err
}

// ChangePlan switches the plan of the shop in ctx (admin).
func (s *Service) ChangePlan(ctx context.Context, planCode, actor string) (Subscription, error) {
	sub, err := s.Store.ChangePlan(ctx, planCode, actor, s.now())
	if err == nil {
		s.forget(sub.TenantID)
	}
	return sub, err
}

// CreateInvoice opens an invoice for the shop in ctx (owner).
func (s *Service) CreateInvoice(ctx context.Context, planCode, cycle, actor string) (Invoice, bool, error) {
	return s.Store.CreateInvoice(ctx, planCode, cycle, actor, s.now())
}

func (s *Service) afterPaid(ctx context.Context, res PaidResult) {
	if !res.JustPaid {
		return
	}
	s.forget(res.Sub.TenantID)
	s.syncLicense(ctx, res.Sub.TenantID, res.Sub.PeriodEnd)
}

// syncLicense extends licenses.json to periodEnd + grace when BILLING_LICENSE_SYNC is on. A failure is logged
// and recorded; the hourly reconciler retries it (ExtendShopUntil never shortens).
func (s *Service) syncLicense(ctx context.Context, shop string, periodEnd time.Time) {
	if !s.Cfg.LicenseSync || s.License == nil || shop == "" || shop == db.DefaultShop {
		return
	}
	until := periodEnd.AddDate(0, 0, s.Cfg.GraceDays)
	if _, err := s.License.ExtendShopUntil(shop, until); err != nil {
		log.Printf("[billing] license sync %s: %v", shop, err)
		_ = s.Store.RecordEvent(context.WithoutCancel(ctx), shop, "license_sync_failed", "system:billing",
			map[string]any{"until": until, "error": err.Error()})
	}
}

// ---- cloud entitlement ----

func (s *Service) forget(shop string) {
	s.mu.Lock()
	delete(s.cache, shop)
	s.mu.Unlock()
}

func (s *Service) forgetAll() {
	s.mu.Lock()
	s.cache = map[string]cloudEntry{}
	s.mu.Unlock()
}

// CloudAllowed reports whether the shop may use cloud features (cached for a minute). It FAILS OPEN: a
// database error never takes cloud features away from a shop. The legacy shop and unscoped calls are allowed.
func (s *Service) CloudAllowed(shop string) bool {
	if s == nil || shop == "" || shop == db.DefaultShop {
		return true
	}
	now := s.now()
	s.mu.Lock()
	e, ok := s.cache[shop]
	s.mu.Unlock()
	if ok && now.Sub(e.at) < cloudCacheTTL {
		return e.allowed
	}
	ctx, cancel := context.WithTimeout(context.Background(), cloudLookupWait)
	defer cancel()
	sub, plan, err := s.Store.Subscription(db.WithShop(ctx, shop))
	if err != nil && !errors.Is(err, ErrBadPlan) {
		log.Printf("[billing] entitlement lookup %s: %v (allowing)", shop, err)
		return true
	}
	allowed := CloudAllowed(sub, plan)
	s.mu.Lock()
	s.cache[shop] = cloudEntry{allowed: allowed, at: now}
	s.mu.Unlock()
	return allowed
}

// ---- background job ----

// RunOnce applies the due status transitions and re-syncs licenses.json. Exposed for tests and operators.
func (s *Service) RunOnce(ctx context.Context) {
	now := s.now()
	changed, err := s.Store.RunTransitions(ctx, now)
	if err != nil {
		log.Printf("[billing] transitions: %v", err)
	}
	for _, t := range changed {
		log.Printf("[billing] %s: %s -> %s", t.TenantID, t.From, t.To)
	}
	if len(changed) > 0 {
		s.forgetAll()
	}
	if s.Cfg.LicenseSync && s.License != nil {
		targets, err := s.Store.LicenseTargets(ctx, now)
		if err != nil {
			log.Printf("[billing] license targets: %v", err)
			return
		}
		for _, t := range targets {
			if t.TenantID == db.DefaultShop {
				continue
			}
			if _, err := s.License.ExtendShopUntil(t.TenantID, t.Until); err != nil {
				log.Printf("[billing] license reconcile %s: %v", t.TenantID, err)
			}
		}
	}
}

// Run calls RunOnce at start and then every hour until ctx ends (past_due after period_end, suspended after the
// grace). Hourly rather than daily so a status never lags more than an hour; every step is idempotent.
func (s *Service) Run(ctx context.Context) {
	s.RunOnce(ctx)
	t := time.NewTicker(runEvery)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
			s.RunOnce(ctx)
		}
	}
}
