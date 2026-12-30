package handlers

import (
	"bytes"
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/entitlements"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

// POLICY test: a shop whose subscription is suspended loses cloud features (402 subscription_required) but its
// kassa keeps pushing sales.
func TestSuspendedShopKeepsSyncingButLosesCloudFeatures(t *testing.T) {
	store, err := db.OpenLocal(filepath.Join(t.TempDir(), "billing.json"))
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	a := &API{Store: store, SyncToken: "secret-token-billing", PublicBaseURL: "https://pos.example"}
	h := a.Routes()

	denied := map[string]bool{}
	entitlements.SetCloudResolver(func(shop string) bool { return !denied[shop] })
	t.Cleanup(func() { entitlements.SetCloudResolver(nil) })

	do := func(method, path string, body any) *httptest.ResponseRecorder {
		raw, _ := json.Marshal(body)
		req := httptest.NewRequest(method, path, bytes.NewReader(raw))
		req.Header.Set("Authorization", "Bearer secret-token-billing")
		req.Header.Set("Content-Type", "application/json")
		req.Header.Set("X-Device-ID", "kassa-1")
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, req)
		return rec
	}
	product := map[string]any{"id": "p-1", "name": "Cola", "barcode": "4780000000011", "pack_qty": 6, "sale_price": 1500, "is_active": true}
	sale := models.SyncPushRequest{DeviceID: "kassa-1", Events: []models.OutboxEvent{{
		ID: "ev-sale-1", EventType: "sale", EntityID: "sale-1",
		Payload: json.RawMessage(`{"id":"sale-1","kassa_no":1,"total_uzs":1500,"paid_uzs":1500,"payment_method":"cash","created_at":"2027-01-05T10:00:00Z","items":[{"id":"i-1","product_id":"p-1","barcode":"4780000000011","base_qty":1,"unit_price":1500}]}`),
	}}}

	// paying (or never billed) shop: cloud edit works
	if rec := do(http.MethodPost, "/api/v1/products", product); rec.Code != http.StatusOK {
		t.Fatalf("product upsert while allowed: %d %s", rec.Code, rec.Body)
	}

	denied[db.DefaultShop] = true
	rec := do(http.MethodPost, "/api/v1/products", product)
	if rec.Code != http.StatusPaymentRequired || !strings.Contains(rec.Body.String(), `"subscription_required"`) {
		t.Fatalf("suspended shop product edit: want 402 subscription_required, got %d %s", rec.Code, rec.Body)
	}
	// the assistant is a cloud feature too (402 comes before the disabled check only when enabled; here it is
	// disabled, which answers 503 first: the gate never turns a 503 into something else)
	if rec := do(http.MethodPost, "/api/v1/ai/assistant", map[string]any{"question": "x"}); rec.Code != http.StatusServiceUnavailable {
		t.Fatalf("assistant (disabled): %d %s", rec.Code, rec.Body)
	}
	// the kassa keeps selling: /sync/push is never gated
	rec = do(http.MethodPost, "/api/v1/sync/push", sale)
	var pr models.SyncPushResponse
	if err := json.Unmarshal(rec.Body.Bytes(), &pr); rec.Code != http.StatusOK || err != nil || len(pr.AcceptedIDs) != 1 {
		t.Fatalf("suspended shop sync push must be accepted: %d %s", rec.Code, rec.Body)
	}
	// reads the kassa / phone need for selling stay open
	if rec := do(http.MethodGet, "/api/v1/products", nil); rec.Code != http.StatusOK {
		t.Fatalf("catalog read: %d", rec.Code)
	}
	if rec := do(http.MethodGet, "/api/v1/sync/pull?limit=10", nil); rec.Code != http.StatusOK {
		t.Fatalf("sync pull: %d", rec.Code)
	}
}

func TestBillingEndpointsWithoutPostgres(t *testing.T) {
	a := &API{SyncToken: "secret-token-billing", LicenseAdminToken: strings.Repeat("a", MinAdminTokenLen)}
	h := a.Routes()
	call := func(method, path, auth, ctype string) *httptest.ResponseRecorder {
		req := httptest.NewRequest(method, path, strings.NewReader("{}"))
		if auth != "" {
			req.Header.Set("Authorization", auth)
		}
		if ctype != "" {
			req.Header.Set("Content-Type", ctype)
		}
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, req)
		return rec
	}
	// provider webhooks: disabled until configured, never a crash
	for _, p := range []string{"/api/v1/billing/payme", "/api/v1/billing/click/prepare", "/api/v1/billing/click/complete"} {
		if rec := call(http.MethodPost, p, "", "application/json"); rec.Code != http.StatusServiceUnavailable {
			t.Errorf("%s without billing: %d %s", p, rec.Code, rec.Body)
		}
	}
	// admin: token checked first, then 501 without PostgreSQL
	if rec := call(http.MethodGet, "/api/v1/admin/billing/invoices", "Bearer wrong", ""); rec.Code != http.StatusUnauthorized {
		t.Errorf("admin without token: %d", rec.Code)
	}
	admin := "Bearer " + strings.Repeat("a", MinAdminTokenLen)
	if rec := call(http.MethodGet, "/api/v1/admin/billing/subscriptions", admin, ""); rec.Code != http.StatusNotImplemented {
		t.Errorf("admin subscriptions without billing: %d %s", rec.Code, rec.Body)
	}
	if rec := call(http.MethodPost, "/api/v1/admin/billing/shops/lic-x/trial", admin, "application/json"); rec.Code != http.StatusNotImplemented {
		t.Errorf("admin trial without billing: %d %s", rec.Code, rec.Body)
	}
}

// Billing admin actions record who did them: the admin gate's principal, not a shared hardcoded name.
func TestAdminActorOfUsesGatePrincipal(t *testing.T) {
	req := httptest.NewRequest("POST", "/api/v1/admin/billing/shops/x/trial", nil)
	if got := adminActorOf(req); got != adminActor {
		t.Fatalf("no principal: %q", got)
	}
	for _, p := range []*adminPrincipal{
		{Actor: "admin:owner@example.uz", Role: db.AdminRoleOwner},
		{Actor: "token", Role: db.AdminRoleOwner},
	} {
		r := req.WithContext(context.WithValue(req.Context(), adminCtxKey{}, p))
		if got := adminActorOf(r); got != p.Actor {
			t.Fatalf("principal %q: got %q", p.Actor, got)
		}
		if got := lifecycleActor(r); got != p.Actor {
			t.Fatalf("lifecycle principal %q: got %q", p.Actor, got)
		}
	}
	empty := req.WithContext(context.WithValue(req.Context(), adminCtxKey{}, &adminPrincipal{}))
	if got := adminActorOf(empty); got != adminActor {
		t.Fatalf("empty principal: %q", got)
	}
}
