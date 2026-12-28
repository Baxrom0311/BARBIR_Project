package handlers

import (
	"context"
	"errors"
	"log"
	"net/http"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/Vafoyev/baribr-backend/internal/alerts"
	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/license"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Vendor customer views for the admin panel: tenant list, tenant card, tenant status / plan / notes, audit log.
// PostgreSQL only (501 admin_requires_postgresql otherwise). Behind adminGate.

const (
	tenantNotesMax   = 4000
	tenantQueryMax   = 100
	tenantListMax    = 5000
	auditListDefault = 100
	auditListMax     = 500
)

// handleAdminTenants: GET /api/v1/admin/tenants?status=&plan=&q=&limit=
func (a *API) handleAdminTenants(w http.ResponseWriter, r *http.Request) {
	st, ok := a.adminStore(w)
	if !ok {
		return
	}
	q := r.URL.Query()
	f := db.TenantFilter{Status: strings.TrimSpace(q.Get("status")), Plan: strings.TrimSpace(q.Get("plan")), Q: strings.TrimSpace(q.Get("q"))}
	if f.Status != "" && !db.ValidTenantStatus(f.Status) {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_status"})
		return
	}
	if len(f.Plan) > 32 || len(f.Q) > tenantQueryMax || !utf8.ValidString(f.Q) || !utf8.ValidString(f.Plan) {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_query"})
		return
	}
	f.Limit = tenantListMax
	if raw := strings.TrimSpace(q.Get("limit")); raw != "" {
		n, err := strconv.Atoi(raw)
		if err != nil || n < 1 {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_limit"})
			return
		}
		f.Limit = min(n, tenantListMax)
	}
	list, err := st.ListTenants(r.Context(), f)
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[admin] list tenants failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	plans, err := st.ListPlans(r.Context())
	if err != nil {
		log.Printf("[admin] list plans failed: %v", err)
		plans = []db.Plan{}
	}
	writeJSON(w, http.StatusOK, map[string]any{
		"generated_at": time.Now().UTC().Format(time.RFC3339),
		"tenants":      list,
		"plans":        plans,
		"statuses":     db.TenantStatuses,
	})
}

type registryLicenseJSON struct {
	Key         string     `json:"key"`
	KeyLast4    string     `json:"key_last4"`
	Customer    string     `json:"customer"`
	Status      string     `json:"status"`
	MaxDevices  int        `json:"max_devices"`
	Activations int        `json:"activations"`
	ValidUntil  *time.Time `json:"valid_until"`
	CreatedAt   *time.Time `json:"created_at"`
}

type registryTrialJSON struct {
	ID        string     `json:"id"`
	StartedAt *time.Time `json:"started_at"`
	EndsAt    *time.Time `json:"ends_at"`
	Devices   int        `json:"devices"`
	Blocked   bool       `json:"blocked"`
}

type licenseInfoJSON struct {
	State    string     `json:"state"`
	Plan     string     `json:"plan"`
	EndsAt   *time.Time `json:"ends_at"`
	DaysLeft *int       `json:"days_left"`
}

// registryForShop reads the JSON license registry entries of one shop. Raw keys are shown to support and owner
// admins (they extend / revoke them); readonly admins get the last four characters only.
func (a *API) registryForShop(shop string, showKeys bool) ([]registryLicenseJSON, []registryTrialJSON, *licenseInfoJSON) {
	lics, trials := []registryLicenseJSON{}, []registryTrialJSON{}
	if a.License == nil {
		return lics, trials, nil
	}
	info := a.License.ShopInfo(shop)
	li := &licenseInfoJSON{State: info.State, Plan: info.Plan, EndsAt: info.EndsAt, DaysLeft: info.DaysLeft}
	snap, err := a.License.Snapshot()
	if err != nil {
		if !errors.Is(err, license.ErrNotConfigured) {
			log.Printf("[admin] license snapshot failed: %v", err)
		}
		return lics, trials, li
	}
	for _, sl := range snap.Licenses {
		if sl.ShopID != shop {
			continue
		}
		l := sl.License
		key := ""
		if showKeys {
			key = l.Key
		}
		lics = append(lics, registryLicenseJSON{
			Key: key, KeyLast4: keyTail(l.Key), Customer: l.Customer, Status: l.Status, MaxDevices: l.MaxDevices,
			Activations: len(l.Activations), ValidUntil: optTime(l.ValidUntil), CreatedAt: optTime(l.CreatedAt),
		})
	}
	for _, sr := range snap.Trials {
		if sr.ShopID != shop {
			continue
		}
		t := sr.Trial
		trials = append(trials, registryTrialJSON{ID: t.ID, StartedAt: optTime(t.StartedAt), EndsAt: optTime(t.EndsAt), Devices: len(t.DeviceIDs), Blocked: t.Blocked})
	}
	return lics, trials, li
}

// handleAdminTenant: GET /api/v1/admin/tenants/{shop}. Everything the customer card shows in one answer: the
// tenant, its devices with the latest telemetry, licenses (Postgres mirror + JSON registry), modules, alerts,
// recent sync rejections, the audit trail and the plan list.
func (a *API) handleAdminTenant(w http.ResponseWriter, r *http.Request) {
	st, ok := a.adminStore(w)
	if !ok {
		return
	}
	ctx := r.Context()
	shop := db.ShopFrom(ctx)
	t, err := st.GetTenant(ctx, shop)
	if errors.Is(err, db.ErrTenantNotFound) {
		writeJSON(w, http.StatusNotFound, map[string]string{"error": "tenant_not_found"})
		return
	}
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[admin] tenant %s failed: %v", shop, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	out := map[string]any{"tenant": t, "statuses": db.TenantStatuses}

	devices, err := a.Store.ListDevices(ctx)
	if err != nil {
		log.Printf("[admin] tenant %s devices failed: %v", shop, err)
		devices = nil
	}
	if devices == nil {
		devices = []models.Device{}
	}
	out["devices"] = devices

	mirror, err := st.TenantLicenses(ctx, shop)
	if err != nil {
		log.Printf("[admin] tenant %s licenses failed: %v", shop, err)
		mirror = []db.TenantLicense{}
	}
	out["licenses"] = mirror
	p := adminFrom(ctx)
	showKeys := p != nil && db.AdminRoleRank(p.Role) >= db.AdminRoleRank(db.AdminRoleSupport)
	regLics, regTrials, info := a.registryForShop(shop, showKeys)
	out["registry_licenses"] = regLics
	out["registry_trials"] = regTrials
	out["license_info"] = info

	if ms, ok := a.Store.(db.ModulesStore); ok {
		if bm, features, err := ms.GetShopModules(ctx); err == nil {
			out["modules"] = models.BuildShopModulesView(bm, features)
		} else {
			log.Printf("[admin] tenant %s modules failed: %v", shop, err)
		}
	}

	if pg, ok := a.Store.(*db.Store); ok && pg != nil && pg.Pool() != nil {
		list, err := alerts.NewStore(pg.Pool()).List(ctx, "all", shop, 100)
		if err != nil {
			log.Printf("[admin] tenant %s alerts failed: %v", shop, err)
		}
		if list == nil {
			list = []alerts.Alert{}
		}
		out["alerts"] = list
	}

	rej, err := st.TenantSyncRejections(ctx, shop, 50)
	if err != nil {
		log.Printf("[admin] tenant %s rejections failed: %v", shop, err)
		rej = []db.SyncRejection{}
	}
	out["sync_rejections"] = rej

	audit, err := st.ListAdminAudit(ctx, db.AuditFilter{TenantID: shop, Limit: 50})
	if err != nil {
		log.Printf("[admin] tenant %s audit failed: %v", shop, err)
		audit = []db.AuditEntry{}
	}
	out["audit"] = audit

	plans, err := st.ListPlans(ctx)
	if err != nil {
		plans = []db.Plan{}
	}
	out["plans"] = plans
	writeJSON(w, http.StatusOK, out)
}

// handleAdminPatchTenant: PATCH /api/v1/admin/tenants/{shop} {status?, plan_code?, notes?}. The tenants row is a
// vendor record: changing status or plan here does not revoke or extend a license (use the license routes).
func (a *API) handleAdminPatchTenant(w http.ResponseWriter, r *http.Request) {
	st, ok := a.adminStore(w)
	if !ok {
		return
	}
	var body struct {
		Status   *string `json:"status"`
		PlanCode *string `json:"plan_code"`
		Notes    *string `json:"notes"`
	}
	if !readAdminBody(w, r, &body) {
		return
	}
	if body.Status == nil && body.PlanCode == nil && body.Notes == nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "nothing_to_change"})
		return
	}
	if body.Status != nil {
		s := strings.TrimSpace(*body.Status)
		if !db.ValidTenantStatus(s) {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_status"})
			return
		}
		body.Status = &s
	}
	if body.PlanCode != nil && (len(*body.PlanCode) > 32 || !utf8.ValidString(*body.PlanCode)) {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "unknown_plan"})
		return
	}
	if body.Notes != nil {
		n := strings.TrimSpace(*body.Notes)
		if utf8.RuneCountInString(n) > tenantNotesMax || !utf8.ValidString(n) || strings.ContainsRune(n, 0) {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_notes"})
			return
		}
		body.Notes = &n
	}
	ctx := r.Context()
	shop := db.ShopFrom(ctx)
	p := adminFrom(ctx)
	actor := "token"
	if p != nil {
		actor = p.Actor
	}
	_, after, err := st.UpdateTenant(ctx, shop, db.TenantUpdate{Status: body.Status, PlanCode: body.PlanCode, Notes: body.Notes},
		actor, map[string]any{"ip": maskIP(a.clientIP(r))})
	switch {
	case errors.Is(err, db.ErrTenantNotFound):
		writeJSON(w, http.StatusNotFound, map[string]string{"error": "tenant_not_found"})
		return
	case errors.Is(err, db.ErrUnknownPlan):
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "unknown_plan"})
		return
	case err != nil:
		if writeBusy(w, err) {
			return
		}
		log.Printf("[admin] update tenant %s failed: %v", shop, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	if p != nil {
		p.audit.done = true // written in the same transaction as the change
	}
	writeJSON(w, http.StatusOK, map[string]any{"tenant": after})
}

// handleAdminAudit: GET /api/v1/admin/audit?tenant=&actor=&action=&before_id=&limit=
func (a *API) handleAdminAudit(w http.ResponseWriter, r *http.Request) {
	st, ok := a.adminStore(w)
	if !ok {
		return
	}
	q := r.URL.Query()
	f := db.AuditFilter{
		TenantID: strings.TrimSpace(q.Get("tenant")),
		Actor:    strings.TrimSpace(q.Get("actor")),
		Action:   strings.TrimSpace(q.Get("action")),
		Limit:    auditListDefault,
	}
	for _, v := range []string{f.TenantID, f.Actor, f.Action} {
		if len(v) > 254 || !utf8.ValidString(v) {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_query"})
			return
		}
	}
	if raw := strings.TrimSpace(q.Get("before_id")); raw != "" {
		n, err := strconv.ParseInt(raw, 10, 64)
		if err != nil || n < 1 {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_before_id"})
			return
		}
		f.BeforeID = n
	}
	if raw := strings.TrimSpace(q.Get("limit")); raw != "" {
		n, err := strconv.Atoi(raw)
		if err != nil || n < 1 {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_limit"})
			return
		}
		f.Limit = min(n, auditListMax)
	}
	list, err := st.ListAdminAudit(r.Context(), f)
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[admin] audit list failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"entries": list})
}

// alertAckBy is the name recorded on an acknowledged alert: the admin's email for a session, else the body's
// "by" (token callers), else "admin".
func alertAckBy(ctx context.Context, by string) string {
	if p := adminFrom(ctx); p != nil && p.User != nil {
		return p.User.Email
	}
	if by == "" {
		return "admin"
	}
	return by
}
