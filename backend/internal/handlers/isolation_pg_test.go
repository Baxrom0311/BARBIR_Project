package handlers

import (
	"archive/zip"
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	neturl "net/url"
	"os"
	"sort"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/api"
	"github.com/Vafoyev/baribr-backend/internal/billing"
	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5/pgxpool"
	"gopkg.in/yaml.v3"
)

// isoShopRoutes are the spec operations that read or write one shop's data. TestPostgresCrossTenantIsolation
// must exercise every one of them (it fails otherwise), and TestIsolationCoversEveryEndpoint fails when a spec
// operation is in neither list: a new endpoint cannot ship without deciding whether it needs an isolation case.
var isoShopRoutes = []string{
	"get /api/v1/pairing",
	"post /api/v1/sync/push",
	"get /api/v1/sync/pull",
	"get /api/v1/restore/snapshot",
	"get /api/v1/devices",
	"post /api/v1/devices/kassa-no",
	"post /api/v1/heartbeat",
	"get /api/v1/reports/today",
	"get /api/v1/reports/reorder",
	"get /api/v1/reports/forecast",
	"post /api/v1/telemetry/crash",
	"get /api/v1/telemetry/crashes",
	"get /api/v1/shifts",
	"get /api/v1/shifts/summary",
	"get /api/v1/shifts/{id}",
	"post /api/v1/shifts/{id}/accept",
	"get /api/v1/dashboard/today",
	"get /api/v1/dashboard/low-stock",
	"get /api/v1/dashboard/debts",
	"get /api/v1/dashboard/stats",
	"post /api/v1/ai/receipt",
	"get /api/v1/ai/usage",
	"get /api/v1/ai/assistant/status",
	"post /api/v1/ai/assistant",
	"get /api/v1/analytics/products",
	"get /api/v1/analytics/products/{id}",
	"get /api/v1/analytics/insights",
	"get /api/v1/analytics/whatif",
	"get /api/v1/products",
	"post /api/v1/products",
	"get /api/v1/movements",
	"post /api/v1/auth/link/offer",
	"get /api/v1/auth/qr/info",
	"post /api/v1/auth/qr/approve",
	"get /api/v1/sessions",
	"delete /api/v1/sessions/{id}",
	"post /api/v1/sessions/revoke-others",
	"post /api/v1/auth/logout",
	"get /api/v1/web/me",
	"post /api/v1/web/shops",
	"get /api/v1/web/shops/{shop_id}/sessions",
	"delete /api/v1/web/shops/{shop_id}/sessions/{id}",
	"get /api/v1/web/sessions",
	"delete /api/v1/web/sessions/{id}",
	"get /api/v1/web/device-codes",
	"post /api/v1/web/device-codes/approve",
	"get /api/v1/web/shops/{shop_id}/dashboard",
	"get /api/v1/web/shops/{shop_id}/sales",
	"get /api/v1/web/shops/{shop_id}/sales/{id}",
	"get /api/v1/web/shops/{shop_id}/products",
	"post /api/v1/web/shops/{shop_id}/products",
	"get /api/v1/web/shops/{shop_id}/products/{id}",
	"put /api/v1/web/shops/{shop_id}/products/{id}",
	"patch /api/v1/web/shops/{shop_id}/products/{id}/price",
	"patch /api/v1/web/shops/{shop_id}/products/{id}/levels",
	"post /api/v1/web/shops/{shop_id}/products/{id}/stock-adjust",
	"get /api/v1/web/shops/{shop_id}/movements",
	"get /api/v1/web/shops/{shop_id}/intakes",
	"post /api/v1/web/shops/{shop_id}/intakes",
	"get /api/v1/web/shops/{shop_id}/writeoffs",
	"post /api/v1/web/shops/{shop_id}/writeoffs",
	"get /api/v1/web/shops/{shop_id}/suppliers",
	"get /api/v1/web/shops/{shop_id}/suppliers/{id}",
	"post /api/v1/web/shops/{shop_id}/suppliers/{id}/payments",
	"post /api/v1/web/shops/{shop_id}/suppliers",
	"put /api/v1/web/shops/{shop_id}/suppliers/{id}",
	"get /api/v1/web/shops/{shop_id}/customers",
	"get /api/v1/web/shops/{shop_id}/customers/{id}",
	"post /api/v1/web/shops/{shop_id}/customers/{id}/payments",
	"post /api/v1/web/shops/{shop_id}/customers",
	"put /api/v1/web/shops/{shop_id}/customers/{id}",
	"get /api/v1/web/shops/{shop_id}/settings",
	"put /api/v1/web/shops/{shop_id}/settings",
	"get /api/v1/web/shops/{shop_id}/quick-products",
	"put /api/v1/web/shops/{shop_id}/quick-products",
	"get /api/v1/web/shops/{shop_id}/shifts",
	"get /api/v1/web/shops/{shop_id}/shifts/{id}",
	"post /api/v1/web/shops/{shop_id}/shifts/{id}/accept",
	"get /api/v1/web/shops/{shop_id}/staff",
	"post /api/v1/web/shops/{shop_id}/staff",
	"put /api/v1/web/shops/{shop_id}/staff/{id}",
	"get /api/v1/web/shops/{shop_id}/devices",
	"get /api/v1/web/shops/{shop_id}/modules",
	"put /api/v1/web/shops/{shop_id}/modules",
	"get /api/v1/web/shops/{shop_id}/export/sales.csv",
	"get /api/v1/web/shops/{shop_id}/export/products.csv",
	"get /api/v1/web/shops/{shop_id}/export/stock.csv",
	"get /api/v1/shop/features",
	"put /api/v1/shop/features",
	"get /api/v1/shop/modules",
	"put /api/v1/shop/modules",
	"get /api/v1/price-lists",
	"get /api/v1/price-lists/{id}/prices",
	"get /api/v1/cafe/stats",
	"get /api/v1/cafe/calls",
	"post /api/v1/cafe/calls/ack",
	"get /api/v1/loyalty/{phone}",
	"post /api/v1/devices/diagnostics",
	"post /api/v1/devices/{id}/diagnostics",
	"get /api/v1/devices/{id}/diagnostics",
	"get /api/v1/web/shops/{shop_id}/billing",
	"get /api/v1/web/shops/{shop_id}/billing/invoices",
	"post /api/v1/web/shops/{shop_id}/billing/invoices",
	"get /api/v1/web/shops/{shop_id}/billing/invoices/{id}/pay-links",
	"post /api/v1/web/shops/{shop_id}/export",
	"get /api/v1/web/shops/{shop_id}/export/{id}",
	"get /api/v1/web/shops/{shop_id}/export/{id}/download",
}

// isoNonShopRoutes carry no shop data behind a shop token: public pages and bootstrap (trial, activation,
// login / signup, QR and link start, device onboarding codes: a kassa has no shop until the owner approves it and
// a refusal touches no shop), the license admin API, the vendor alert / fleet / shop-device views and the admin
// panel (customers, audit, admin accounts, admin sign-in: LICENSE_ADMIN_TOKEN or an admin session, never a shop
// token; covered by admin_auth_test.go / admin_pg_test.go), app updates (shared files) and the website login itself. /pair is the pairing QR page (covered by TestPairingHandsOutCallersShopToken).
// /menu/{token} (public QR menu + waiter call) resolves its shop from the unguessable menu token only, never from
// a shop token (covered by the qrmenu / qrcall tests).
var isoNonShopRoutes = []string{
	"get /menu/{token}",
	"post /menu/{token}/call",
	"get /",
	"get /health",
	"get /pair",
	"get /api/v1/updates/latest",
	"get /api/v1/updates/download/{filename}",
	"post /api/v1/license/trial",
	"post /api/v1/license/activate",
	"post /api/v1/license/refresh",
	"post /api/v1/auth/register",
	"post /api/v1/auth/login",
	"post /api/v1/auth/signup",
	"post /api/v1/auth/link/claim",
	"post /api/v1/auth/qr/start",
	"post /api/v1/auth/qr/status",
	"post /api/v1/device/codes",
	"post /api/v1/device/token",
	"get /api/v1/admin/licenses",
	"post /api/v1/admin/licenses",
	"post /api/v1/admin/licenses/{key}/revoke",
	"post /api/v1/admin/licenses/{key}/extend",
	"post /api/v1/admin/licenses/{key}/profile",
	"post /api/v1/admin/licenses/{key}/release",
	"get /api/v1/admin/shops/{shop}/devices",
	"get /api/v1/admin/alerts",
	"post /api/v1/admin/alerts/{id}/ack",
	"get /api/v1/admin/fleet",
	"post /api/v1/admin/shops/{shop}/devices/{id}/diagnostics",
	"get /api/v1/admin/shops/{shop}/devices/{id}/diagnostics",
	"get /api/v1/admin/shops/{shop}/modules",
	"put /api/v1/admin/shops/{shop}/modules",
	"post /api/v1/admin/auth/login",
	"post /api/v1/admin/auth/logout",
	"get /api/v1/admin/auth/me",
	"post /api/v1/admin/auth/totp/setup",
	"post /api/v1/admin/auth/totp/verify",
	"get /api/v1/admin/users",
	"post /api/v1/admin/users",
	"patch /api/v1/admin/users/{id}",
	"get /api/v1/admin/tenants",
	"get /api/v1/admin/tenants/{shop}",
	"patch /api/v1/admin/tenants/{shop}",
	"get /api/v1/admin/audit",
	"post /api/v1/web/auth/register",
	"post /api/v1/web/auth/login",
	"post /api/v1/web/auth/logout",
	"post /api/v1/web/device-codes/deny",
	// Billing: the vendor admin API (LICENSE_ADMIN_TOKEN) and the payment provider webhooks, which authenticate
	// with their own secret (Payme Basic auth, Click md5 sign) and resolve the shop from the invoice id only
	// (covered by internal/billing payme / click / store tests).
	"get /api/v1/admin/billing/subscriptions",
	"get /api/v1/admin/billing/invoices",
	"post /api/v1/admin/billing/invoices/{id}/mark-paid",
	"post /api/v1/admin/billing/shops/{shop}/invoices",
	"post /api/v1/admin/billing/shops/{shop}/trial",
	"post /api/v1/admin/billing/shops/{shop}/plan",
	"post /api/v1/billing/payme",
	"post /api/v1/billing/click/prepare",
	"post /api/v1/billing/click/complete",
	"post /api/v1/admin/tenants/{shop}/deletion",
	"delete /api/v1/admin/tenants/{shop}/deletion",
	"post /api/v1/admin/tenants/{shop}/purge",
}

func TestIsolationCoversEveryEndpoint(t *testing.T) {
	var spec struct {
		Paths map[string]map[string]yaml.Node `yaml:"paths"`
	}
	if err := yaml.Unmarshal(api.OpenAPIYAML, &spec); err != nil {
		t.Fatalf("parse openapi.yaml: %v", err)
	}
	listed := map[string]int{}
	for _, k := range isoShopRoutes {
		listed[k]++
	}
	for _, k := range isoNonShopRoutes {
		listed[k]++
	}
	documented := map[string]bool{}
	var problems []string
	for path, ops := range spec.Paths {
		for method := range ops {
			switch method {
			case "get", "post", "put", "delete", "patch":
			default:
				continue
			}
			k := method + " " + path
			documented[k] = true
			if listed[k] != 1 {
				problems = append(problems, fmt.Sprintf("%s is listed %d times in isoShopRoutes + isoNonShopRoutes (want exactly once)", k, listed[k]))
			}
		}
	}
	for k := range listed {
		if !documented[k] {
			problems = append(problems, "listed but not in openapi.yaml: "+k)
		}
	}
	sort.Strings(problems)
	for _, p := range problems {
		t.Error(p)
	}
}

// isoTenant is one shop of the isolation test. marker is planted in every record the shop owns; forbid lists the
// strings (marker, shop id, the shop's tokens) that must never appear in a response given to another shop.
type isoTenant struct {
	name      string
	marker    string
	phone     string
	shop      string
	tok       string
	logoutTok string
	cookie    string
	session   string
	webSess   string
	invoice   string // billing invoice opened in the write phase
	debt      int64
	products  int64
	forbid    []string
}

// isoCase is one request. route is the spec operation (coverage bookkeeping), web selects the website cookie
// instead of the bearer token, own requires a 200 answer that contains the caller's own marker, allow names one
// accepted 5xx status (the AI endpoints answer 503 without a provider) and check inspects a 200 body.
type isoCase struct {
	route  string
	method string
	path   string
	hdr    map[string]string
	body   any
	web    bool
	own    bool
	allow  int
	want   int
	check  func(t *testing.T, v *isoTenant, body []byte)
}

func isoDo(e *webEnv, v *isoTenant, c isoCase) *httptest.ResponseRecorder {
	if c.web {
		return e.do(c.method, c.path, c.body, wopt{cookie: v.cookie})
	}
	var raw []byte
	if c.body != nil {
		raw, _ = json.Marshal(c.body)
	}
	req := httptest.NewRequest(c.method, c.path, bytes.NewReader(raw))
	req.RemoteAddr = "5.5.5.5:1234"
	req.Header.Set("Authorization", "Bearer "+v.tok)
	req.Header.Set("Content-Type", "application/json")
	for k, val := range c.hdr {
		req.Header.Set(k, val)
	}
	rec := httptest.NewRecorder()
	e.h.ServeHTTP(rec, req)
	return rec
}

func isoEv(id, typ, payload string) models.OutboxEvent {
	return models.OutboxEvent{ID: id, EventType: typ, EntityID: id, Payload: json.RawMessage(payload)}
}

// isoSeed is the shop's data. Every shop uses the SAME ids (products, sale, shift, intake, audit, crash ...),
// so a query that forgets its shop filter returns or touches another shop's row.
func isoSeed(v *isoTenant, extra int) []models.OutboxEvent {
	m := v.marker
	now := time.Now().UTC()
	at := func(d time.Duration) string { return now.Add(d).Format(time.RFC3339) }
	evs := []models.OutboxEvent{
		isoEv("e-p1", "product_upsert", `{"id":"p-1","name":"Cola `+m+`","barcode":"4780000000011","pack_qty":6,"stock_qty":0,"min_stock_qty":5,"cost_price":900,"sale_price":1500,"is_active":true,"created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z"}`),
		isoEv("e-adj", "stock_adjust", `{"id":"adj-1","product_id":"p-1","delta_base":50,"reason":"initial","created_at":"2026-12-01T00:00:01Z"}`),
		isoEv("e-low", "product_upsert", `{"id":"p-low","name":"Kam `+m+`","barcode":"4780000000028","pack_qty":1,"stock_qty":0,"min_stock_qty":5,"cost_price":500,"sale_price":1000,"is_active":true,"created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z"}`),
		isoEv("e-shift", "shift_close", `{"id":"iso-sh1","shift_number":1,"cashier_name":"Kassir `+m+`","opened_at":"`+at(-3*time.Hour)+`","closed_at":"`+at(-time.Hour)+`","status":"closed","kassa_no":1,"handover_status":"pending","opening_cash":0,"expected_cash":100,"actual_cash":100,"cash_diff":0}`),
		isoEv("e-sale", "sale", `{"id":"sale-1","kassa_no":1,"shift_id":"iso-sh1","cashier_name":"Kassir `+m+`","total_uzs":3000,"paid_uzs":3000,"payment_method":"cash","created_at":"`+at(-2*time.Hour)+`","items":[{"id":"i-1","product_id":"p-1","barcode":"4780000000011","base_qty":2,"unit_price":1500}]}`),
		isoEv("e-in", "stock_intake", `{"id":"in-1","product_id":"p-1","product_name":"Cola `+m+`","total_base_qty":12,"unit_cost":900,"total_cost":10800,"debt_uzs":4000,"supplier_name":"Supplier `+m+`","created_at":"2026-12-02T00:00:00Z"}`),
		isoEv("e-op", "cash_op", `{"id":"op-1","shift_id":"iso-sh1","kind":"out","amount_uzs":5000,"reason":"xarajat","note":"Chiqim `+m+`","created_by":"Kassir `+m+`","created_at":"`+at(-90*time.Minute)+`"}`),
		isoEv("e-wo", "writeoff", `{"id":"wo-1","product_id":"p-1","product_name":"Cola `+m+`","qty_base":1,"total_loss":900,"reason":"Buzilgan `+m+`","created_at":"2026-12-03T00:00:00Z"}`),
		isoEv("e-au", "inventory_audit", `{"id":"au-1","title":"Sanoq `+m+`","created_at":"2026-12-04T00:00:00Z","items":[{"product_id":"p-1","barcode":"4780000000011","expected_qty":0,"counted_qty":0}]}`),
		isoEv("e-pl", "price_list_upsert", `{"id":"pl-1","name":"Ulgurji `+m+`","sort_order":1,"updated_at":"2026-12-01T00:00:00Z"}`),
		isoEv("e-pp", "product_price_upsert", `{"product_id":"p-1","price_list_id":"pl-1","price":1200,"tiers":[{"min_qty":12,"price":1100}],"updated_at":"2026-12-01T00:00:00Z"}`),
		isoEv("e-cpl", "customer_price_list", `{"customer_id":"c-1","customer_name":"Usta `+m+`","price_list_id":"pl-1","updated_at":"2026-12-01T00:00:00Z"}`),
		isoEv("e-cd", "customer_debt_tx", fmt.Sprintf(`{"id":"cd-1","customer_name":"Mijoz %s","tx_type":"debt","amount_uzs":%d,"payment_method":"cash","created_at":"2026-12-02T00:00:00Z"}`, m, v.debt)),
		// clothing: same variant id AND barcode in every shop (the barcode is unique per shop only)
		isoEv("e-var", "product_variant_upsert", `{"id":"var-1","product_id":"p-1","size":"M","color":"Rang `+m+`","barcode":"2000000000017","sale_price":null,"is_active":true,"created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z"}`),
		// profile sync: the same customer / supplier ids in every shop, a shop-wide setting and a quick layout
		isoEv("e-cu", "customer_upsert", `{"id":"cu-1","full_name":"Doimiy `+m+`","phone":"+998 90 111 22 33","notes":"Izoh `+m+`","updated_at":"2026-12-01T00:00:00Z"}`),
		isoEv("e-su", "supplier_upsert", `{"id":"su-1","name":"Yetkazuvchi `+m+`","deadline_at":"2027-01-15","updated_at":"2026-12-01T00:00:00Z"}`),
		isoEv("e-set", "shop_settings", `{"settings":{"store_name":"Dokon `+m+`","receipt_footer":"Rahmat `+m+`"},"updated_at":"2026-12-01T00:00:00Z"}`),
		isoEv("e-qp", "quick_products", `{"groups":[{"id":"qg-1","name":"Bolim `+m+`","position":0,"items":["p-1"]}],"updated_at":"2026-12-01T00:00:00Z"}`),
		isoEv("e-disc", "discount_rule_upsert", `{"id":"disc-1","name":"Chegirma `+m+`","percent":10,"starts_on":"2026-06-01","ends_on":"2026-08-31","scope":"all","is_active":true,"updated_at":"2026-12-01T00:00:00Z"}`),
	}
	for i := 1; i <= extra; i++ {
		evs = append(evs, isoEv(fmt.Sprintf("e-x%d", i), "product_upsert", fmt.Sprintf(`{"id":"p-x%d","name":"Extra %d %s","barcode":"47800000099%d","pack_qty":1,"stock_qty":0,"min_stock_qty":0,"sale_price":100,"is_active":true,"created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z"}`, i, i, m, i)))
	}
	return evs
}

func isoCheckDebts(t *testing.T, v *isoTenant, body []byte) {
	t.Helper()
	var d models.DebtSummary
	if err := json.Unmarshal(body, &d); err != nil || d.CustomerDebtUZS != v.debt || d.SupplierDebtUZS != 4000 {
		t.Errorf("%s debts: %s (want customer %d, supplier 4000)", v.name, body, v.debt)
	}
}

// isoBizType is the business type each shop sets in the write phase (all different, so a profile read from the
// wrong shop shows up).
func isoBizType(v *isoTenant) string {
	switch v.name {
	case "A":
		return "clothing"
	case "B":
		return "building"
	}
	return "grocery"
}

func isoCheckModules(t *testing.T, v *isoTenant, body []byte) {
	t.Helper()
	var m models.ShopModulesView
	if err := json.Unmarshal(body, &m); err != nil {
		t.Errorf("%s modules: %s", v.name, body)
		return
	}
	want := "grocery"
	if m.Configured {
		want = isoBizType(v)
	}
	if m.BusinessType != want {
		t.Errorf("%s modules: business_type %q, want %q (%s)", v.name, m.BusinessType, want, body)
	}
}

// isoCheckProductVariants: GET /products carries the shop's own variant of p-1 (clothing module), never another's.
func isoCheckProductVariants(t *testing.T, v *isoTenant, body []byte) {
	t.Helper()
	var ps []models.Product
	if err := json.Unmarshal(body, &ps); err != nil {
		t.Errorf("%s products: %s", v.name, body)
		return
	}
	for _, p := range ps {
		if p.ID != "p-1" {
			continue
		}
		if len(p.Variants) != 1 || p.Variants[0].ID != "var-1" || p.Variants[0].Color != "Rang "+v.marker {
			t.Errorf("%s products: p-1 variants = %+v", v.name, p.Variants)
		}
		return
	}
	t.Errorf("%s products: p-1 missing: %s", v.name, body)
}

func isoCheckStats(t *testing.T, v *isoTenant, body []byte) {
	t.Helper()
	var s models.ServerStats
	if err := json.Unmarshal(body, &s); err != nil || s.ProductsCount != v.products || s.SalesCount != 1 {
		t.Errorf("%s stats: %s (want %d products, 1 sale)", v.name, body, v.products)
	}
}

// isoReadCases are the shop's read endpoints, called with its own credentials.
func isoReadCases(v *isoTenant) []isoCase {
	dev := map[string]string{"X-Device-ID": "phone-" + v.marker}
	snap := func(q string, own bool) isoCase {
		return isoCase{route: "get /api/v1/restore/snapshot", method: "GET", path: "/api/v1/restore/snapshot?" + q, hdr: dev, own: own}
	}
	cs := []isoCase{
		{route: "get /api/v1/pairing", method: "GET", path: "/api/v1/pairing"},
		{route: "get /api/v1/sync/pull", method: "GET", path: "/api/v1/sync/pull?limit=500", hdr: dev, own: true},
		snap("section=products", true),
		snap("section=customers", true),
		snap("section=suppliers", true),
		snap("section=sales&kassa_no=1", true),
		snap("section=shifts&kassa_no=1", true),
		snap("section=cash_ops&kassa_no=1", false),
		// bootstrap sections of a new kassa (docs/SYNC_PROTOCOL.md "Snapshot bootstrap")
		snap("section=stock&limit=20000", false),
		snap("section=variants", true),
		snap("section=discount_rules", false),
		snap("section=price_lists", false),
		snap("section=modules", false),
		snap("section=staff", false),
		{route: "get /api/v1/devices", method: "GET", path: "/api/v1/devices", own: true},
		{route: "get /api/v1/reports/today", method: "GET", path: "/api/v1/reports/today"},
		{route: "get /api/v1/reports/reorder", method: "GET", path: "/api/v1/reports/reorder"},
		{route: "get /api/v1/reports/forecast", method: "GET", path: "/api/v1/reports/forecast"},
		{route: "get /api/v1/telemetry/crashes", method: "GET", path: "/api/v1/telemetry/crashes", own: true},
		{route: "get /api/v1/shifts", method: "GET", path: "/api/v1/shifts", own: true},
		{route: "get /api/v1/shifts/summary", method: "GET", path: "/api/v1/shifts/summary"},
		{route: "get /api/v1/shifts/{id}", method: "GET", path: "/api/v1/shifts/iso-sh1", own: true},
		{route: "get /api/v1/dashboard/today", method: "GET", path: "/api/v1/dashboard/today"},
		{route: "get /api/v1/dashboard/low-stock", method: "GET", path: "/api/v1/dashboard/low-stock", own: true},
		{route: "get /api/v1/dashboard/debts", method: "GET", path: "/api/v1/dashboard/debts", check: isoCheckDebts},
		{route: "get /api/v1/dashboard/stats", method: "GET", path: "/api/v1/dashboard/stats", check: isoCheckStats},
		{route: "get /api/v1/ai/usage", method: "GET", path: "/api/v1/ai/usage"},
		{route: "get /api/v1/ai/assistant/status", method: "GET", path: "/api/v1/ai/assistant/status"},
		{route: "post /api/v1/ai/receipt", method: "POST", path: "/api/v1/ai/receipt", allow: http.StatusServiceUnavailable},
		{route: "post /api/v1/ai/assistant", method: "POST", path: "/api/v1/ai/assistant", body: map[string]any{"question": "Bugun nima sotildi?"}, allow: http.StatusServiceUnavailable},
		{route: "get /api/v1/analytics/products", method: "GET", path: "/api/v1/analytics/products"},
		{route: "get /api/v1/analytics/products/{id}", method: "GET", path: "/api/v1/analytics/products/p-1"},
		{route: "get /api/v1/analytics/insights", method: "GET", path: "/api/v1/analytics/insights"},
		{route: "get /api/v1/analytics/whatif", method: "GET", path: "/api/v1/analytics/whatif?product_id=p-1&price=2000"},
		{route: "get /api/v1/products", method: "GET", path: "/api/v1/products", own: true, check: isoCheckProductVariants},
		{route: "get /api/v1/movements", method: "GET", path: "/api/v1/movements", own: true},
		{route: "post /api/v1/auth/link/offer", method: "POST", path: "/api/v1/auth/link/offer", hdr: dev},
		{route: "get /api/v1/auth/qr/info", method: "GET", path: "/api/v1/auth/qr/info?code=ABCD-EFGH"},
		{route: "post /api/v1/auth/qr/approve", method: "POST", path: "/api/v1/auth/qr/approve", body: map[string]any{"code": "ABCD-EFGH", "approve": true}},
		{route: "get /api/v1/sessions", method: "GET", path: "/api/v1/sessions", own: v.session != ""},
		{route: "get /api/v1/shop/features", method: "GET", path: "/api/v1/shop/features"},
		{route: "get /api/v1/shop/modules", method: "GET", path: "/api/v1/shop/modules", check: isoCheckModules},
		{route: "get /api/v1/price-lists", method: "GET", path: "/api/v1/price-lists", own: true},
		{route: "get /api/v1/price-lists/{id}/prices", method: "GET", path: "/api/v1/price-lists/pl-1/prices", own: true},
		{route: "get /api/v1/cafe/stats", method: "GET", path: "/api/v1/cafe/stats"},
		{route: "get /api/v1/cafe/calls", method: "GET", path: "/api/v1/cafe/calls"},
		{route: "get /api/v1/loyalty/{phone}", method: "GET", path: "/api/v1/loyalty/901234567"},
		{route: "get /api/v1/devices/{id}/diagnostics", method: "GET", path: "/api/v1/devices/kassa1-" + v.marker + "/diagnostics"},
	}
	if v.cookie != "" {
		cs = append(cs,
			isoCase{route: "get /api/v1/web/me", method: "GET", path: "/api/v1/web/me", web: true, own: true},
			isoCase{route: "get /api/v1/web/shops/{shop_id}/sessions", method: "GET", path: "/api/v1/web/shops/" + v.shop + "/sessions", web: true, own: true},
			isoCase{route: "get /api/v1/web/sessions", method: "GET", path: "/api/v1/web/sessions", web: true},
			isoCase{route: "get /api/v1/web/shops/{shop_id}/billing", method: "GET", path: "/api/v1/web/shops/" + v.shop + "/billing", web: true},
			isoCase{route: "get /api/v1/web/shops/{shop_id}/billing/invoices", method: "GET", path: "/api/v1/web/shops/" + v.shop + "/billing/invoices", web: true},
		)
	}
	return cs
}

// isoListID returns the id of the first row of a web back-office list (suppliers / customers).
func isoListID(t *testing.T, e *webEnv, v *isoTenant, kind string) string {
	t.Helper()
	rec := isoDo(e, v, isoCase{method: "GET", path: "/api/v1/web/shops/" + v.shop + "/" + kind, web: true})
	var l map[string][]struct {
		ID string `json:"id"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &l)
	if rec.Code != http.StatusOK || len(l[kind]) == 0 || l[kind][0].ID == "" {
		t.Fatalf("%s %s: %d %s", v.name, kind, rec.Code, rec.Body)
	}
	return l[kind][0].ID
}

func isoCheckDashboard(t *testing.T, v *isoTenant, body []byte) {
	t.Helper()
	var d struct {
		Receipts int64 `json:"receipts"`
		Revenue  int64 `json:"revenue"`
	}
	if err := json.Unmarshal(body, &d); err != nil || d.Receipts != 1 || d.Revenue != 3000 {
		t.Errorf("%s dashboard: %s (want 1 receipt of 3000)", v.name, body)
	}
}

// isoBackofficeReads are the web back-office reads of shop (the caller's own shop or another one).
func isoBackofficeReads(shop string, ids map[string]string) []isoCase {
	b := "/api/v1/web/shops/" + shop
	r := func(route, path string, own bool, check func(*testing.T, *isoTenant, []byte)) isoCase {
		return isoCase{route: "get /api/v1/web/shops/{shop_id}" + route, method: "GET", path: b + path, web: true, own: own, check: check}
	}
	return []isoCase{
		r("/dashboard", "/dashboard?period=7d", false, isoCheckDashboard),
		r("/sales", "/sales", true, nil),
		r("/sales/{id}", "/sales/sale-1", true, nil),
		r("/products", "/products", true, nil),
		r("/products/{id}", "/products/p-1", true, nil),
		r("/movements", "/movements", true, nil),
		r("/intakes", "/intakes", true, nil),
		r("/writeoffs", "/writeoffs", true, nil),
		r("/suppliers", "/suppliers", true, nil),
		r("/suppliers/{id}", "/suppliers/"+ids["supplier"], true, nil),
		r("/customers", "/customers", true, nil),
		r("/customers/{id}", "/customers/"+ids["customer"], true, nil),
		r("/settings", "/settings", true, nil),
		r("/quick-products", "/quick-products", true, nil),
		r("/shifts", "/shifts", true, nil),
		r("/shifts/{id}", "/shifts/iso-sh1", true, nil),
		r("/staff", "/staff", false, nil),
		r("/devices", "/devices", true, nil),
		r("/modules", "/modules", false, isoCheckModules),
		r("/export/sales.csv", "/export/sales.csv?period=7d", true, nil),
		r("/export/products.csv", "/export/products.csv", true, nil),
		r("/export/stock.csv", "/export/stock.csv", true, nil),
	}
}

// isoBackofficeWrites are the web back-office writes of tenant v on shop. Each one emits the sync event a kassa
// would send.
func isoBackofficeWrites(v *isoTenant, shop string, ids map[string]string) []isoCase {
	b := "/api/v1/web/shops/" + shop
	m := v.marker
	w := func(route, method, path string, body any, want int, own bool) isoCase {
		return isoCase{route: strings.ToLower(method) + " /api/v1/web/shops/{shop_id}" + route, method: method, path: b + path,
			body: body, web: true, want: want, own: own}
	}
	mods := w("/modules", "PUT", "/modules", map[string]any{"business_type": isoBizType(v), "modules": map[string]bool{"nasiya": true}}, http.StatusOK, false)
	mods.check = isoCheckModules
	return []isoCase{
		w("/products", "POST", "/products", map[string]any{"name": "Web " + m, "sale_price": 1000, "pack_qty": 1}, http.StatusCreated, true),
		w("/products/{id}", "PUT", "/products/p-1", map[string]any{"name": "Cola " + m + " v2", "barcode": "4780000000011", "pack_qty": 6,
			"sale_price": 1600, "min_stock_qty": 5}, http.StatusOK, true),
		w("/products/{id}/price", "PATCH", "/products/p-1/price", map[string]any{"sale_price": 1700}, http.StatusOK, true),
		w("/products/{id}/levels", "PATCH", "/products/p-1/levels", map[string]any{"min_qty": 5, "max_qty": 50}, http.StatusOK, true),
		w("/products/{id}/stock-adjust", "POST", "/products/p-1/stock-adjust", map[string]any{"delta": 3, "reason": "Topildi"}, http.StatusOK, true),
		w("/intakes", "POST", "/intakes", map[string]any{"product_id": "p-1", "packs": 1, "units": 2, "unit_cost": 900, "paid_uzs": 0,
			"supplier_name": "Supplier " + m}, http.StatusOK, true),
		w("/writeoffs", "POST", "/writeoffs", map[string]any{"product_id": "p-1", "qty_base": 1, "reason": "Singan"}, http.StatusOK, false),
		w("/suppliers/{id}/payments", "POST", "/suppliers/"+ids["supplier"]+"/payments", map[string]any{"amount_uzs": 1000}, http.StatusOK, true),
		w("/customers/{id}/payments", "POST", "/customers/"+ids["customer"]+"/payments", map[string]any{"amount_uzs": 100, "payment_method": "cash"},
			http.StatusOK, true),
		w("/customers", "POST", "/customers", map[string]any{"name": "Yangi mijoz " + m, "phone": "90 555 66 77", "notes": "veb"}, http.StatusCreated, true),
		w("/customers/{id}", "PUT", "/customers/"+ids["customer"], map[string]any{"name": "Mijoz " + m + " v2", "notes": "tahrir"}, http.StatusOK, true),
		w("/suppliers", "POST", "/suppliers", map[string]any{"name": "Yangi taminotchi " + m, "deadline_at": "2027-02-01"}, http.StatusCreated, true),
		w("/suppliers/{id}", "PUT", "/suppliers/"+ids["supplier"], map[string]any{"notes": "Izoh " + m, "deadline_at": ""}, http.StatusOK, true),
		w("/settings", "PUT", "/settings", map[string]any{"settings": map[string]string{"receipt_address": "Manzil " + m, "store_phone": "+998 71 200 00 00"}}, http.StatusOK, true),
		w("/quick-products", "PUT", "/quick-products", map[string]any{"groups": []map[string]any{{"name": "Veb " + m, "items": []string{"p-1"}}}}, http.StatusOK, true),
		w("/staff", "POST", "/staff", map[string]any{"full_name": "Kassir2 " + m, "role": "kassir", "pin": "4821"}, http.StatusCreated, true),
		// the shift was already taken over in the write phase above
		w("/shifts/{id}/accept", "POST", "/shifts/iso-sh1/accept", map[string]any{"received_cash": 100, "accepted_by": "Egasi (veb)"},
			http.StatusConflict, false),
		mods,
	}
}

func isoStaffEdit(v *isoTenant, shop, staffID string) isoCase {
	return isoCase{route: "put /api/v1/web/shops/{shop_id}/staff/{id}", method: "PUT", path: "/api/v1/web/shops/" + shop + "/staff/" + staffID,
		body: map[string]any{"full_name": "Omborchi " + v.marker, "role": "omborchi"}, web: true, want: http.StatusOK, own: true}
}

func isoCurrentSession(t *testing.T, h http.Handler, tok string) string {
	t.Helper()
	for _, s := range listSessions(t, h, tok).Sessions {
		if s.Current {
			return s.ID
		}
	}
	t.Fatal("no current device session")
	return ""
}

func isoCurrentWebSession(t *testing.T, e *webEnv, cookie string) string {
	t.Helper()
	rec := e.do("GET", "/api/v1/web/sessions", nil, wopt{cookie: cookie})
	var l struct {
		Sessions []struct {
			ID      string `json:"id"`
			Current bool   `json:"current"`
		} `json:"sessions"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &l)
	for _, s := range l.Sessions {
		if s.Current {
			return s.ID
		}
	}
	t.Fatalf("no current web session: %d %s", rec.Code, rec.Body)
	return ""
}

// TestPostgresCrossTenantIsolation: shops A and B (website accounts, device session tokens) and the original
// shop (global SYNC_TOKEN, shop "default") hold the same ids with different data. Every shop-data endpoint is
// called with each shop's credentials: no response may contain another shop's data, and writes (product upsert,
// shift accept, kassa numbers, session revocation, logout, website shop add) never reach another shop.
// Runs only when BARIBR_TEST_DATABASE_URL is set.
func TestPostgresCrossTenantIsolation(t *testing.T) {
	url := os.Getenv("BARIBR_TEST_DATABASE_URL")
	if url == "" {
		t.Skip("BARIBR_TEST_DATABASE_URL not set")
	}
	// Private schema: other packages' PostgreSQL tests TRUNCATE shared tables while `go test ./...` runs in parallel.
	ctx := context.Background()
	admin, err := pgxpool.New(ctx, url)
	if err != nil {
		t.Fatal(err)
	}
	defer admin.Close()
	const schema = "h_isolation_e2e"
	_, _ = admin.Exec(ctx, `DROP SCHEMA IF EXISTS `+schema+` CASCADE`)
	if _, err := admin.Exec(ctx, `CREATE SCHEMA `+schema); err != nil {
		t.Fatal(err)
	}
	defer func() { _, _ = admin.Exec(ctx, `DROP SCHEMA `+schema+` CASCADE`) }()
	sep := "?"
	if strings.Contains(url, "?") {
		sep = "&"
	}
	st := isoStore(t, admin, url+sep+"search_path="+schema, schema)
	a, _ := licAPI(t, "")
	a.Store = st
	a.Billing = billing.NewService(st.Pool(), billing.Config{GraceDays: 14, TrialPlan: "dokon"}, nil)
	a.ExportDir = t.TempDir()
	a.PublicBaseURL = "https://sync.example"
	a.shopCheckTTL = -1
	e := &webEnv{a: a, h: a.Routes(), now: time.Now().UTC()}
	a.webNow = func() time.Time { e.mu.Lock(); defer e.mu.Unlock(); return e.now }

	A := &isoTenant{name: "A", marker: "Alfa7", phone: "+998901117001", debt: 1100, products: 2}
	B := &isoTenant{name: "B", marker: "Beta7", phone: "+998902227002", debt: 2200, products: 3}
	L := &isoTenant{name: "original", marker: "Gamma7", shop: db.DefaultShop, tok: a.SyncToken, debt: 3300, products: 4}
	all := []*isoTenant{A, B, L}
	for i, v := range []*isoTenant{A, B} {
		v.cookie = e.register(t, v.phone, "Dokon "+v.marker, fmt.Sprintf("7.1.0.%d:1", i+1))
		v.shop = e.me(t, v.cookie).Shops[0].ShopID
		login := func(dev, name string) string {
			return loginSession(t, e.h, v.phone, map[string]any{"device_id": dev + "-" + v.marker, "device_name": name + " " + v.marker, "kind": "pos"})
		}
		v.tok = login("pos", "Kassa")
		_ = login("pos2", "Kassa2") // revoked later by revoke-others
		v.logoutTok = login("out", "Chiqish")
		v.session = isoCurrentSession(t, e.h, v.tok)
		v.webSess = isoCurrentWebSession(t, e, v.cookie)
		v.forbid = []string{v.marker, v.shop, a.License.MintSyncToken(v.shop)}
	}
	L.logoutTok = L.tok
	L.forbid = []string{L.marker, a.SyncToken}
	if A.shop == "" || B.shop == "" || A.shop == B.shop {
		t.Fatalf("shops: %q %q", A.shop, B.shop)
	}

	exercised := map[string]bool{}
	run := func(phase string, v *isoTenant, c isoCase) *httptest.ResponseRecorder {
		t.Helper()
		exercised[c.route] = true
		rec := isoDo(e, v, c)
		body := rec.Body.String()
		what := fmt.Sprintf("[%s] %s %s %s", phase, v.name, c.method, c.path)
		if rec.Code >= 500 && rec.Code != c.allow {
			t.Errorf("%s: status %d %s", what, rec.Code, body)
		}
		for _, o := range all {
			if o == v {
				continue
			}
			for _, s := range o.forbid {
				if s != "" && strings.Contains(body, s) {
					t.Errorf("%s: leaks shop %s data (%q): %s", what, o.name, s, body)
				}
			}
		}
		okCode := http.StatusOK
		if c.want != 0 {
			okCode = c.want
			if rec.Code != c.want {
				t.Errorf("%s: want %d, got %d %s", what, c.want, rec.Code, body)
			}
		}
		if c.own && (rec.Code != okCode || !strings.Contains(body, v.marker)) {
			t.Errorf("%s: want %d with own data (%q): %d %s", what, okCode, v.marker, rec.Code, body)
		}
		if c.check != nil && rec.Code == http.StatusOK {
			c.check(t, v, rec.Body.Bytes())
		}
		return rec
	}
	expect := func(rec *httptest.ResponseRecorder, want int, what string) {
		t.Helper()
		if rec.Code != want {
			t.Errorf("%s: want %d, got %d %s", what, want, rec.Code, rec.Body)
		}
	}

	// Seed: every shop pushes the same ids with its own data, a heartbeat and a crash report.
	for i, v := range all {
		kassa := map[string]string{"X-Device-ID": "kassa1-" + v.marker, "X-Kassa-No": "1"}
		rec := run("seed", v, isoCase{route: "post /api/v1/sync/push", method: "POST", path: "/api/v1/sync/push", hdr: kassa,
			body: models.SyncPushRequest{DeviceID: "kassa1-" + v.marker, Events: isoSeed(v, i)}})
		var pr models.SyncPushResponse
		_ = json.Unmarshal(rec.Body.Bytes(), &pr)
		if rec.Code != http.StatusOK || len(pr.RejectedIDs) != 0 || len(pr.AcceptedIDs) != 19+i {
			t.Fatalf("seed %s: %d %s", v.name, rec.Code, rec.Body)
		}
		expect(run("seed", v, isoCase{route: "post /api/v1/heartbeat", method: "POST", path: "/api/v1/heartbeat", hdr: kassa,
			body: map[string]any{"version": "1.0.0", "pending": 0, "failed": 0}}), http.StatusOK, "heartbeat "+v.name)
		expect(run("seed", v, isoCase{route: "post /api/v1/telemetry/crash", method: "POST", path: "/api/v1/telemetry/crash", hdr: kassa,
			body: CrashBatchRequest{DeviceID: "kassa1-" + v.marker, Reports: []models.CrashReport{{ID: "iso-c1", Title: "boom " + v.marker, Message: "x", Level: "error", OccurredAt: "2026-12-01T00:00:00Z"}}}}), http.StatusOK, "crash "+v.name)
	}

	readPass := func(phase string) {
		for _, v := range all {
			for _, c := range isoReadCases(v) {
				run(phase, v, c)
			}
		}
	}
	readPass("read")

	// Writes: each shop changes its own copy of the shared ids and tries to reach the others' sessions.
	for _, v := range all {
		dev := map[string]string{"X-Device-ID": "phone-" + v.marker}
		expect(run("write", v, isoCase{route: "post /api/v1/products", method: "POST", path: "/api/v1/products", hdr: dev,
			body: map[string]any{"id": "p-1", "name": "Hijack " + v.marker, "barcode": "4780000000011", "pack_qty": 6, "sale_price": 2000, "is_active": true}}), http.StatusOK, "product upsert "+v.name)
		// every shop's copy of iso-sh1 is still pending when its owner accepts it
		expect(run("write", v, isoCase{route: "post /api/v1/shifts/{id}/accept", method: "POST", path: "/api/v1/shifts/iso-sh1/accept",
			body: map[string]any{"received_cash": 100, "accepted_by": "Boss " + v.marker}}), http.StatusOK, "shift accept "+v.name)
		// the feature profile is per shop: each shop's PUT answers its own profile only
		expect(run("write", v, isoCase{route: "put /api/v1/shop/features", method: "PUT", path: "/api/v1/shop/features", hdr: dev,
			body: map[string]any{"business_type": "shop", "iso_marker": v.marker}, own: true}), http.StatusOK, "features put "+v.name)
		// business type + modules are per shop: each shop's PUT answers (and later reads) its own type only
		expect(run("write", v, isoCase{route: "put /api/v1/shop/modules", method: "PUT", path: "/api/v1/shop/modules", hdr: dev,
			body: map[string]any{"business_type": isoBizType(v), "modules": map[string]bool{"nasiya": v.name != "B"}}, check: isoCheckModules}), http.StatusOK, "modules put "+v.name)
		expect(run("write", v, isoCase{route: "post /api/v1/cafe/calls/ack", method: "POST", path: "/api/v1/cafe/calls/ack",
			body: map[string]any{"ids": []string{"iso-call-1"}}}), http.StatusOK, "calls ack "+v.name)
		// diagnostics: a shop queues a command for its own kassa only; an unknown command id is refused
		expect(run("write", v, isoCase{route: "post /api/v1/devices/{id}/diagnostics", method: "POST", path: "/api/v1/devices/kassa1-" + v.marker + "/diagnostics"}),
			http.StatusAccepted, "diagnostics request "+v.name)
		expect(run("write", v, isoCase{route: "post /api/v1/devices/diagnostics", method: "POST", path: "/api/v1/devices/diagnostics",
			hdr: map[string]string{"X-Device-ID": "kassa1-" + v.marker}, body: map[string]any{"command_id": "iso-no-such-cmd", "diagnostics": map[string]any{"ok": true}}}),
			http.StatusNotFound, "diagnostics upload "+v.name)
		// kassa numbers are per shop: every shop gets number 5 without a conflict
		rec := run("write", v, isoCase{route: "post /api/v1/devices/kassa-no", method: "POST", path: "/api/v1/devices/kassa-no",
			hdr: map[string]string{"X-Device-ID": "kassa5-" + v.marker}, body: map[string]any{"preferred": 5}})
		var ka models.KassaAssign
		if err := json.Unmarshal(rec.Body.Bytes(), &ka); rec.Code != http.StatusOK || err != nil || ka.KassaNo != 5 || ka.Conflict {
			t.Errorf("kassa-no %s: %d %s", v.name, rec.Code, rec.Body)
		}
		for _, o := range all {
			if o == v {
				continue
			}
			expect(run("write", v, isoCase{route: "post /api/v1/devices/{id}/diagnostics", method: "POST", path: "/api/v1/devices/kassa1-" + o.marker + "/diagnostics"}),
				http.StatusNotFound, v.name+" queues diagnostics for "+o.name+"'s kassa")
			if o.session != "" {
				expect(run("write", v, isoCase{route: "delete /api/v1/sessions/{id}", method: "DELETE", path: "/api/v1/sessions/" + o.session}),
					http.StatusNotFound, v.name+" revokes "+o.name+"'s device session")
			}
			if v.cookie != "" && o.cookie != "" {
				expect(run("write", v, isoCase{route: "get /api/v1/web/shops/{shop_id}/sessions", method: "GET", path: "/api/v1/web/shops/" + o.shop + "/sessions", web: true}),
					http.StatusNotFound, v.name+" lists "+o.name+"'s shop sessions")
				expect(run("write", v, isoCase{route: "delete /api/v1/web/shops/{shop_id}/sessions/{id}", method: "DELETE", path: "/api/v1/web/shops/" + o.shop + "/sessions/" + o.session, web: true}),
					http.StatusNotFound, v.name+" revokes "+o.name+"'s device from the website")
				expect(run("write", v, isoCase{route: "delete /api/v1/web/sessions/{id}", method: "DELETE", path: "/api/v1/web/sessions/" + o.webSess, web: true}),
					http.StatusNotFound, v.name+" revokes "+o.name+"'s website session")
			}
		}
		if v.cookie != "" {
			expect(run("write", v, isoCase{route: "post /api/v1/web/shops", method: "POST", path: "/api/v1/web/shops", web: true,
				body: map[string]any{"store_name": "Filial " + v.marker}}), http.StatusOK, "add shop "+v.name)
			// Billing: every shop opens an invoice for its own shop; the numbers come from one shared yearly sequence.
			rec := run("write", v, isoCase{route: "post /api/v1/web/shops/{shop_id}/billing/invoices", method: "POST",
				path: "/api/v1/web/shops/" + v.shop + "/billing/invoices", web: true, body: map[string]any{"plan_code": "dokon", "billing_cycle": "monthly"}})
			expect(rec, http.StatusCreated, "open invoice "+v.name)
			var ci struct {
				Invoice struct {
					ID     string `json:"id"`
					ShopID string `json:"shop_id"`
				} `json:"invoice"`
			}
			if err := json.Unmarshal(rec.Body.Bytes(), &ci); err != nil || ci.Invoice.ID == "" || ci.Invoice.ShopID != v.shop {
				t.Errorf("%s invoice: %s", v.name, rec.Body)
			}
			v.invoice = ci.Invoice.ID
			expect(run("write", v, isoCase{route: "get /api/v1/web/shops/{shop_id}/billing/invoices/{id}/pay-links", method: "GET",
				path: "/api/v1/web/shops/" + v.shop + "/billing/invoices/" + v.invoice + "/pay-links", web: true}), http.StatusOK, "pay links "+v.name)
			// Device onboarding: the code lists only the caller's shops, and a kassa can be put into own shops only.
			dc := newDeviceCode(t, e.h, "9.7.7.1:1", "iso-kassa-"+v.marker, v.marker)
			run("write", v, isoCase{route: "get /api/v1/web/device-codes", method: "GET", path: "/api/v1/web/device-codes?code=" + dc.UserCode, web: true, own: true})
			for _, o := range all {
				if o != v && o.cookie != "" {
					expect(run("write", v, isoCase{route: "post /api/v1/web/device-codes/approve", method: "POST", path: "/api/v1/web/device-codes/approve", web: true,
						body: map[string]any{"code": dc.UserCode, "shop_id": o.shop, "business_type": "grocery", "plan": "bepul"}}),
						http.StatusNotFound, v.name+" puts a kassa into "+o.name+"'s shop")
				}
			}
			expect(run("write", v, isoCase{route: "post /api/v1/web/device-codes/approve", method: "POST", path: "/api/v1/web/device-codes/approve", web: true,
				body: map[string]any{"code": dc.UserCode, "shop_id": v.shop, "business_type": "grocery", "plan": "bepul"}}), http.StatusOK, "approve kassa "+v.name)
			if p := pollDevice(t, e.h, dc, "iso-kassa-"+v.marker, v.marker); p.Status != "approved" || p.ShopID != v.shop {
				t.Errorf("%s onboarding poll: %+v", v.name, p)
			}
			isoExport(t, v, all, run, expect)
		}
		logout := *v
		logout.tok = v.logoutTok
		expect(run("write", &logout, isoCase{route: "post /api/v1/auth/logout", method: "POST", path: "/api/v1/auth/logout"}), http.StatusOK, "logout "+v.name)
		if v.session != "" { // the global token has no session to keep
			expect(run("write", v, isoCase{route: "post /api/v1/sessions/revoke-others", method: "POST", path: "/api/v1/sessions/revoke-others"}),
				http.StatusOK, "revoke others "+v.name)
		}
	}

	// Billing across shops: another shop's billing, invoices and pay links are 404 (never 403), whether the foreign
	// id is in the shop path or only in the invoice path.
	for _, v := range all {
		if v.cookie == "" {
			continue
		}
		for _, o := range all {
			if o == v || o.cookie == "" {
				continue
			}
			base := "/api/v1/web/shops/" + o.shop + "/billing"
			expect(run("write", v, isoCase{route: "get /api/v1/web/shops/{shop_id}/billing", method: "GET", path: base, web: true}),
				http.StatusNotFound, v.name+" reads "+o.name+"'s subscription")
			expect(run("write", v, isoCase{route: "get /api/v1/web/shops/{shop_id}/billing/invoices", method: "GET", path: base + "/invoices", web: true}),
				http.StatusNotFound, v.name+" lists "+o.name+"'s invoices")
			expect(run("write", v, isoCase{route: "post /api/v1/web/shops/{shop_id}/billing/invoices", method: "POST", path: base + "/invoices", web: true,
				body: map[string]any{"plan_code": "biznes"}}), http.StatusNotFound, v.name+" opens an invoice for "+o.name)
			expect(run("write", v, isoCase{route: "get /api/v1/web/shops/{shop_id}/billing/invoices/{id}/pay-links", method: "GET",
				path: base + "/invoices/" + o.invoice + "/pay-links", web: true}), http.StatusNotFound, v.name+" reads "+o.name+"'s pay links")
			expect(run("write", v, isoCase{route: "get /api/v1/web/shops/{shop_id}/billing/invoices/{id}/pay-links", method: "GET",
				path: "/api/v1/web/shops/" + v.shop + "/billing/invoices/" + o.invoice + "/pay-links", web: true}),
				http.StatusNotFound, v.name+" reads "+o.name+"'s invoice through its own shop")
		}
	}

	// Every shop's main credentials survived the other shops' writes, and nothing leaked afterwards either.
	for _, v := range all {
		expect(isoDo(e, v, isoCase{method: "GET", path: "/api/v1/products"}), http.StatusOK, v.name+" token after the other shops' writes")
		if v.cookie != "" {
			expect(isoDo(e, v, isoCase{method: "GET", path: "/api/v1/web/me", web: true}), http.StatusOK, v.name+" website session after the other shops' writes")
		}
	}
	readPass("read after writes")

	// Web back-office (/api/v1/web/shops/{shop_id}/...): each website owner reads and changes its own shop, then
	// calls every route on the other owner's shop (404 each time: nothing read, nothing written), and every shop is
	// read again (a write that crossed over would show the other shop's marker there).
	web := []*isoTenant{A, B}
	ids := map[*isoTenant]map[string]string{}
	for _, v := range web {
		ids[v] = map[string]string{"supplier": isoListID(t, e, v, "suppliers"), "customer": isoListID(t, e, v, "customers")}
	}
	for _, v := range web {
		for _, c := range isoBackofficeReads(v.shop, ids[v]) {
			run("backoffice read", v, c)
		}
		for _, c := range isoBackofficeWrites(v, v.shop, ids[v]) {
			rec := run("backoffice write", v, c)
			if c.method == "POST" && strings.HasSuffix(c.path, "/staff") {
				var out struct {
					Staff struct {
						ID string `json:"id"`
					} `json:"staff"`
				}
				_ = json.Unmarshal(rec.Body.Bytes(), &out)
				ids[v]["staff"] = out.Staff.ID
			}
		}
		if ids[v]["staff"] == "" {
			t.Fatalf("%s: web staff create gave no id", v.name)
		}
		run("backoffice write", v, isoStaffEdit(v, v.shop, ids[v]["staff"]))
	}
	for _, v := range web {
		for _, o := range web {
			if o == v {
				continue
			}
			cross := append(isoBackofficeReads(o.shop, ids[o]), isoBackofficeWrites(v, o.shop, ids[o])...)
			cross = append(cross, isoStaffEdit(v, o.shop, ids[o]["staff"]))
			for _, c := range cross {
				c.want, c.own, c.check = http.StatusNotFound, false, nil
				run("backoffice cross-tenant", v, c)
			}
			// the other shop's record ids mean nothing inside the caller's own shop either
			for _, p := range []string{"/suppliers/" + ids[o]["supplier"], "/customers/" + ids[o]["customer"], "/staff/" + ids[o]["staff"]} {
				method, body := "GET", any(nil)
				if strings.HasPrefix(p, "/staff/") {
					method, body = "PUT", map[string]any{"full_name": "Hijack " + v.marker, "role": "kassir"}
				}
				expect(isoDo(e, v, isoCase{method: method, path: "/api/v1/web/shops/" + v.shop + p, body: body, web: true}), http.StatusNotFound,
					v.name+" uses "+o.name+"'s "+p+" inside its own shop")
			}
		}
	}
	for _, v := range web {
		for _, c := range isoBackofficeReads(v.shop, ids[v]) {
			run("backoffice read after writes", v, c)
		}
	}

	var missing []string
	for _, k := range isoShopRoutes {
		if !exercised[k] {
			missing = append(missing, k)
		}
	}
	if len(missing) > 0 {
		t.Errorf("shop routes without an isolation case: %v", missing)
	}
}

// isoStore is the store of the isolation test. With BARIBR_TEST_RLS=1 (the CI RLS job) the schema is migrated by
// the owner with FORCE ROW LEVEL SECURITY (DB_RLS_FORCE=true) and the API runs as a role that owns nothing and
// cannot bypass RLS, so every request is also checked by the database policies (migration 040).
func isoStore(t *testing.T, admin *pgxpool.Pool, scopedURL, schema string) *db.Store {
	t.Helper()
	ctx := context.Background()
	if os.Getenv("BARIBR_TEST_RLS") != "1" {
		st, err := db.Connect(ctx, scopedURL)
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(st.Close)
		return st
	}
	owner, err := db.ConnectOpts(ctx, scopedURL, db.PoolOptions{SetRLSForce: true, RLSForce: true})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(owner.Close)
	const role, pass = "baribiz_rls_iso", "rls-iso-test-only"
	if err := db.PrepareAppRole(ctx, admin, role, pass, schema); err != nil {
		t.Fatal(err)
	}
	st, err := db.ConnectAsRole(ctx, scopedURL, role, pass, db.PoolOptions{})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(st.Close)
	t.Logf("isolation test runs as non-owner role %s with FORCE ROW LEVEL SECURITY", role)
	return st
}

type isoExportJSON struct {
	ID          string `json:"id"`
	Status      string `json:"status"`
	DownloadURL string `json:"download_url"`
}

// isoExport: the owner exports the shop (async job), polls it, downloads the signed ZIP (own data only), and
// can reach neither another shop's job nor a download through another shop's path.
func isoExport(t *testing.T, v *isoTenant, all []*isoTenant, run func(string, *isoTenant, isoCase) *httptest.ResponseRecorder,
	expect func(*httptest.ResponseRecorder, int, string)) {
	t.Helper()
	base := "/api/v1/web/shops/" + v.shop + "/export"
	rec := run("write", v, isoCase{route: "post /api/v1/web/shops/{shop_id}/export", method: "POST", path: base, web: true})
	expect(rec, http.StatusAccepted, "export start "+v.name)
	var job isoExportJSON
	if err := json.Unmarshal(rec.Body.Bytes(), &job); err != nil || job.ID == "" {
		t.Errorf("export start %s: %s", v.name, rec.Body)
		return
	}
	deadline := time.Now().Add(30 * time.Second)
	for job.Status != "done" && job.Status != "failed" && time.Now().Before(deadline) {
		time.Sleep(50 * time.Millisecond)
		rec = run("write", v, isoCase{route: "get /api/v1/web/shops/{shop_id}/export/{id}", method: "GET", path: base + "/" + job.ID, web: true})
		_ = json.Unmarshal(rec.Body.Bytes(), &job)
	}
	if job.Status != "done" || job.DownloadURL == "" {
		t.Errorf("export %s did not finish: %+v", v.name, job)
		return
	}
	u, err := neturl.Parse(job.DownloadURL)
	if err != nil {
		t.Fatal(err)
	}
	run("write", v, isoCase{route: "get /api/v1/web/shops/{shop_id}/export/{id}/download", method: "GET", path: u.RequestURI(),
		check: func(t *testing.T, v *isoTenant, body []byte) { isoCheckExportZip(t, v, all, body) }})
	for _, o := range all {
		if o == v || o.cookie == "" {
			continue
		}
		other := "/api/v1/web/shops/" + o.shop + "/export"
		expect(run("write", v, isoCase{route: "get /api/v1/web/shops/{shop_id}/export/{id}", method: "GET", path: other + "/" + job.ID, web: true}),
			http.StatusNotFound, v.name+" reads its export through "+o.name+"'s shop")
		expect(run("write", v, isoCase{route: "post /api/v1/web/shops/{shop_id}/export", method: "POST", path: other, web: true}),
			http.StatusNotFound, v.name+" exports "+o.name+"'s shop")
		forged := strings.Replace(u.RequestURI(), "/shops/"+neturl.PathEscape(v.shop)+"/", "/shops/"+neturl.PathEscape(o.shop)+"/", 1)
		expect(run("write", v, isoCase{route: "get /api/v1/web/shops/{shop_id}/export/{id}/download", method: "GET", path: forged}),
			http.StatusNotFound, v.name+" downloads with its link moved to "+o.name+"'s shop")
	}
}

// isoCheckExportZip: every file of the ZIP together holds the caller's marker and no other shop's data.
func isoCheckExportZip(t *testing.T, v *isoTenant, all []*isoTenant, body []byte) {
	t.Helper()
	zr, err := zip.NewReader(bytes.NewReader(body), int64(len(body)))
	if err != nil {
		t.Errorf("%s export: not a zip: %v", v.name, err)
		return
	}
	var text strings.Builder
	names := map[string]bool{}
	for _, f := range zr.File {
		names[f.Name] = true
		rc, err := f.Open()
		if err != nil {
			t.Errorf("%s export %s: %v", v.name, f.Name, err)
			continue
		}
		b, _ := io.ReadAll(rc)
		_ = rc.Close()
		text.Write(b)
	}
	for _, want := range []string{"README.txt", "json/products.json", "csv/products.csv", "json/sync_log.json"} {
		if !names[want] {
			t.Errorf("%s export: %s missing (%v)", v.name, want, names)
		}
	}
	got := text.String()
	if !strings.Contains(got, v.marker) {
		t.Errorf("%s export: own marker %q missing", v.name, v.marker)
	}
	for _, o := range all {
		if o == v {
			continue
		}
		for _, f := range o.forbid {
			if f != "" && strings.Contains(got, f) {
				t.Errorf("%s export leaks shop %s data (%q)", v.name, o.name, f)
			}
		}
	}
}
