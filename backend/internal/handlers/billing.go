package handlers

import (
	"encoding/json"
	"errors"
	"io"
	"log"
	"net/http"
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/Vafoyev/baribr-backend/internal/billing"
	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/entitlements"
)

// Subscription billing (internal/billing, migration 037): owner views on the website (cookie, own shops only),
// vendor admin actions (LICENSE_ADMIN_TOKEN, audited in admin_audit_log) and the Payme / Click webhooks.
//
// POLICY: nothing here is ever consulted by /sync/push or any other kassa path. An unpaid (suspended) shop keeps
// selling; only the cloud endpoints that call requireCloud answer 402 subscription_required.

const billingMaxBody = 8 << 10

// adminActor is the fallback actor of an admin action when no gate principal is in the request context (never the
// case behind adminGate; kept so a misrouted call still records something recognisable).
const adminActor = "admin-token"

// adminActorOf names the admin in billing_events / admin_audit_log: the admin gate's principal ("admin:<email>" for
// a personal session, "token" for LICENSE_ADMIN_TOKEN), else adminActor.
func adminActorOf(r *http.Request) string {
	if p := adminFrom(r.Context()); p != nil && p.Actor != "" {
		return p.Actor
	}
	return adminActor
}

func (a *API) registerBillingRoutes(handle func(string, func(http.ResponseWriter, *http.Request))) {
	handle("GET /api/v1/web/shops/{shop_id}/billing", a.webAuth(a.handleWebBilling))
	handle("GET /api/v1/web/shops/{shop_id}/billing/invoices", a.webAuth(a.handleWebBillingInvoices))
	handle("POST /api/v1/web/shops/{shop_id}/billing/invoices", a.webAuth(a.handleWebBillingCreateInvoice))
	handle("GET /api/v1/web/shops/{shop_id}/billing/invoices/{id}/pay-links", a.webAuth(a.handleWebBillingPayLinks))

	handle("GET /api/v1/admin/billing/subscriptions", a.adminGate(db.AdminRoleReadonly, "", false, a.handleAdminBillingSubscriptions))
	handle("GET /api/v1/admin/billing/invoices", a.adminGate(db.AdminRoleReadonly, "", false, a.handleAdminBillingInvoices))
	handle("POST /api/v1/admin/billing/invoices/{id}/mark-paid", a.adminGate(db.AdminRoleOwner, "billing.mark_paid", false, a.handleAdminBillingMarkPaid))
	handle("POST /api/v1/admin/billing/shops/{shop}/invoices", a.adminGate(db.AdminRoleSupport, "billing.create_invoice", false, a.adminShopScope(a.handleAdminBillingCreateInvoice)))
	handle("POST /api/v1/admin/billing/shops/{shop}/trial", a.adminGate(db.AdminRoleSupport, "billing.extend_trial", false, a.adminShopScope(a.handleAdminBillingTrial)))
	handle("POST /api/v1/admin/billing/shops/{shop}/plan", a.adminGate(db.AdminRoleOwner, "billing.change_plan", false, a.adminShopScope(a.handleAdminBillingPlan)))

	handle("POST /api/v1/billing/payme", a.handlePaymeWebhook)
	handle("POST /api/v1/billing/click/prepare", a.handleClickPrepare)
	handle("POST /api/v1/billing/click/complete", a.handleClickComplete)
}

// requireCloud answers 402 {"error":"subscription_required"} when the shop's subscription is suspended or
// canceled. Only cloud features call it (AI, phone / web edits); never a kassa sync path.
func (a *API) requireCloud(w http.ResponseWriter, r *http.Request) bool {
	shop := db.ShopFrom(r.Context())
	allowed := entitlements.CloudAllowed(shop)
	if a.Billing != nil {
		allowed = a.Billing.CloudAllowed(shop)
	}
	if !allowed {
		writeJSON(w, http.StatusPaymentRequired, map[string]string{"error": "subscription_required"})
		return false
	}
	return true
}

func (a *API) billingSvc(w http.ResponseWriter) (*billing.Service, bool) {
	if a.Billing == nil {
		writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "billing_requires_postgresql"})
		return nil, false
	}
	return a.Billing, true
}

// billingErr maps billing errors onto HTTP answers.
func billingErr(w http.ResponseWriter, op string, err error) {
	code, status := "internal_error", http.StatusInternalServerError
	switch {
	case errors.Is(err, billing.ErrBadPlan):
		code, status = "invalid_plan", http.StatusBadRequest
	case errors.Is(err, billing.ErrBadCycle):
		code, status = "invalid_cycle", http.StatusBadRequest
	case errors.Is(err, billing.ErrNotFound):
		code, status = "not_found", http.StatusNotFound
	case errors.Is(err, billing.ErrNoSubscription):
		code, status = "no_subscription", http.StatusNotFound
	case errors.Is(err, billing.ErrInvoiceBusy):
		code, status = "invoice_in_progress", http.StatusConflict
	case errors.Is(err, billing.ErrInvoiceNotPayable):
		code, status = "invoice_not_payable", http.StatusConflict
	case errors.Is(err, billing.ErrSubscriptionLive):
		code, status = "subscription_active", http.StatusConflict
	case errors.Is(err, billing.ErrAmountMismatch), errors.Is(err, billing.ErrStateConflict):
		code, status = "conflict", http.StatusConflict
	case errors.Is(err, db.ErrShopContextMissing):
		code = "shop_context_missing"
	default:
		log.Printf("[billing] %s: %v", op, err)
	}
	writeJSON(w, status, map[string]string{"error": code})
}

func readBillingBody(w http.ResponseWriter, r *http.Request, v any) bool {
	r.Body = http.MaxBytesReader(w, r.Body, billingMaxBody)
	if err := json.NewDecoder(r.Body).Decode(v); err != nil && !errors.Is(err, io.EOF) {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "bad_request"})
		return false
	}
	return true
}

type billingPlanJSON struct {
	Code       string         `json:"code"`
	Name       string         `json:"name"`
	MonthlyUZS int64          `json:"monthly_uzs"`
	AnnualUZS  int64          `json:"annual_uzs"`
	Limits     map[string]any `json:"limits"`
}

// ---- owner (website cookie, own shops only) ----

func (a *API) handleWebBilling(w http.ResponseWriter, r *http.Request, s *webSess) {
	ctx, ok := a.ownedShop(w, r, s)
	if !ok {
		return
	}
	svc, ok := a.billingSvc(w)
	if !ok {
		return
	}
	sub, plan, err := svc.Store.Subscription(ctx)
	if err != nil && !errors.Is(err, billing.ErrBadPlan) {
		billingErr(w, "subscription", err)
		return
	}
	plans, err := svc.Store.Plans(ctx)
	if err != nil {
		billingErr(w, "plans", err)
		return
	}
	offer := make([]billingPlanJSON, 0, len(plans))
	for _, p := range plans {
		pj := billingPlanJSON{Code: p.Code, Name: p.Name, Limits: p.Limits}
		if m, _, err := billing.PriceFor(p, billing.CycleMonthly); err == nil {
			pj.MonthlyUZS = m
		}
		if y, _, err := billing.PriceFor(p, billing.CycleAnnual); err == nil {
			pj.AnnualUZS = y
		}
		offer = append(offer, pj)
	}
	writeJSON(w, http.StatusOK, map[string]any{
		"subscription":  sub,
		"plan":          plan,
		"cloud_allowed": billing.CloudAllowed(sub, plan),
		"grace_days":    svc.Cfg.GraceDays,
		"plans":         offer,
		"providers":     map[string]bool{"payme": svc.Cfg.PaymeEnabled(), "click": svc.Cfg.ClickEnabled()},
	})
}

func (a *API) handleWebBillingInvoices(w http.ResponseWriter, r *http.Request, s *webSess) {
	ctx, ok := a.ownedShop(w, r, s)
	if !ok {
		return
	}
	svc, ok := a.billingSvc(w)
	if !ok {
		return
	}
	list, err := svc.Store.ListInvoices(ctx, 100)
	if err != nil {
		billingErr(w, "list invoices", err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"invoices": list})
}

func (a *API) handleWebBillingCreateInvoice(w http.ResponseWriter, r *http.Request, s *webSess) {
	ctx, ok := a.ownedShop(w, r, s)
	if !ok {
		return
	}
	svc, ok := a.billingSvc(w)
	if !ok {
		return
	}
	var body struct {
		PlanCode string `json:"plan_code"`
		Cycle    string `json:"billing_cycle"`
	}
	if !readWebBody(w, r, &body) {
		return
	}
	if body.Cycle == "" {
		body.Cycle = billing.CycleMonthly
	}
	inv, created, err := svc.CreateInvoice(ctx, strings.TrimSpace(body.PlanCode), body.Cycle, "web:"+s.AccountID)
	if err != nil {
		billingErr(w, "create invoice", err)
		return
	}
	status := http.StatusOK
	if created {
		status = http.StatusCreated
	}
	writeJSON(w, status, map[string]any{"invoice": inv, "pay_links": svc.Cfg.Links(inv)})
}

func (a *API) handleWebBillingPayLinks(w http.ResponseWriter, r *http.Request, s *webSess) {
	ctx, ok := a.ownedShop(w, r, s)
	if !ok {
		return
	}
	svc, ok := a.billingSvc(w)
	if !ok {
		return
	}
	inv, err := svc.Store.ShopInvoice(ctx, r.PathValue("id"))
	if err != nil {
		billingErr(w, "invoice", err)
		return
	}
	if inv.Status != billing.InvoiceOpen {
		writeJSON(w, http.StatusConflict, map[string]string{"error": "invoice_not_payable"})
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"invoice": inv, "pay_links": svc.Cfg.Links(inv)})
}

// ---- vendor admin (LICENSE_ADMIN_TOKEN) ----

func queryLimit(r *http.Request) int {
	n, _ := strconv.Atoi(r.URL.Query().Get("limit"))
	return n
}

func (a *API) handleAdminBillingSubscriptions(w http.ResponseWriter, r *http.Request) {
	svc, ok := a.billingSvc(w)
	if !ok {
		return
	}
	q := r.URL.Query()
	list, err := svc.Store.ListAllSubscriptions(r.Context(), strings.TrimSpace(q.Get("status")), strings.TrimSpace(q.Get("shop")), queryLimit(r))
	if err != nil {
		billingErr(w, "admin subscriptions", err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"subscriptions": list})
}

func (a *API) handleAdminBillingInvoices(w http.ResponseWriter, r *http.Request) {
	svc, ok := a.billingSvc(w)
	if !ok {
		return
	}
	q := r.URL.Query()
	list, err := svc.Store.ListAllInvoices(r.Context(), strings.TrimSpace(q.Get("status")), strings.TrimSpace(q.Get("shop")), queryLimit(r))
	if err != nil {
		billingErr(w, "admin invoices", err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"invoices": list})
}

func (a *API) handleAdminBillingMarkPaid(w http.ResponseWriter, r *http.Request) {
	svc, ok := a.billingSvc(w)
	if !ok {
		return
	}
	var body struct {
		Method    string `json:"method"`
		Reference string `json:"reference"`
	}
	if !readBillingBody(w, r, &body) {
		return
	}
	if body.Method != billing.ProviderCash && body.Method != billing.ProviderBank {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_method"})
		return
	}
	ref := strings.TrimSpace(body.Reference)
	if utf8.RuneCountInString(ref) > 200 || !utf8.ValidString(ref) {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_reference"})
		return
	}
	res, err := svc.MarkPaidManual(r.Context(), r.PathValue("id"), body.Method, ref, adminActorOf(r))
	if err != nil {
		billingErr(w, "mark paid", err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"invoice": res.Invoice, "subscription": res.Sub, "payment": res.Payment})
}

func (a *API) handleAdminBillingCreateInvoice(w http.ResponseWriter, r *http.Request) {
	svc, ok := a.billingSvc(w)
	if !ok {
		return
	}
	var body struct {
		PlanCode string `json:"plan_code"`
		Cycle    string `json:"billing_cycle"`
	}
	if !readBillingBody(w, r, &body) {
		return
	}
	if body.Cycle == "" {
		body.Cycle = billing.CycleMonthly
	}
	inv, created, err := svc.CreateInvoice(r.Context(), strings.TrimSpace(body.PlanCode), body.Cycle, adminActorOf(r))
	if err != nil {
		billingErr(w, "admin create invoice", err)
		return
	}
	if created {
		if err := svc.Store.AdminAudit(r.Context(), adminActorOf(r), "billing_invoice_create", inv.TenantID,
			map[string]any{"invoice": inv.Number, "plan_code": inv.PlanCode, "billing_cycle": inv.Cycle, "amount_uzs": inv.AmountUZS}); err != nil {
			log.Printf("[billing] audit invoice create: %v", err)
		}
	}
	status := http.StatusOK
	if created {
		status = http.StatusCreated
	}
	writeJSON(w, status, map[string]any{"invoice": inv, "pay_links": svc.Cfg.Links(inv)})
}

func (a *API) handleAdminBillingTrial(w http.ResponseWriter, r *http.Request) {
	svc, ok := a.billingSvc(w)
	if !ok {
		return
	}
	var body struct {
		Days int `json:"days"`
	}
	if !readBillingBody(w, r, &body) {
		return
	}
	if body.Days < 1 || body.Days > 366 {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_days"})
		return
	}
	sub, err := svc.ExtendTrial(r.Context(), body.Days, adminActorOf(r))
	if err != nil {
		billingErr(w, "extend trial", err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"subscription": sub})
}

func (a *API) handleAdminBillingPlan(w http.ResponseWriter, r *http.Request) {
	svc, ok := a.billingSvc(w)
	if !ok {
		return
	}
	var body struct {
		PlanCode string `json:"plan_code"`
	}
	if !readBillingBody(w, r, &body) {
		return
	}
	sub, err := svc.ChangePlan(r.Context(), strings.TrimSpace(body.PlanCode), adminActorOf(r))
	if err != nil {
		billingErr(w, "change plan", err)
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"subscription": sub})
}

// ---- provider webhooks (their own authentication) ----

func (a *API) handlePaymeWebhook(w http.ResponseWriter, r *http.Request) {
	h := a.Billing.Payme()
	if h == nil {
		writeJSON(w, http.StatusServiceUnavailable, map[string]string{"error": "payme_disabled"})
		return
	}
	h.ServeHTTP(w, r)
}

func (a *API) handleClickPrepare(w http.ResponseWriter, r *http.Request) {
	c := a.Billing.Click()
	if c == nil {
		writeJSON(w, http.StatusServiceUnavailable, map[string]string{"error": "click_disabled"})
		return
	}
	c.Prepare(w, r)
}

func (a *API) handleClickComplete(w http.ResponseWriter, r *http.Request) {
	c := a.Billing.Click()
	if c == nil {
		writeJSON(w, http.StatusServiceUnavailable, map[string]string{"error": "click_disabled"})
		return
	}
	c.Complete(w, r)
}
