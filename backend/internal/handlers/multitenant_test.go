package handlers

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"sync"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/license"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

// shopRepo is a test Repository that keeps one LocalStore per shop id carried by the request context,
// so handler-level tests exercise the real auth -> context -> store plumbing.
type shopRepo struct {
	mu   sync.Mutex
	t    *testing.T
	dir  string
	byID map[string]*db.LocalStore
}

func newShopRepo(t *testing.T) *shopRepo {
	return &shopRepo{t: t, dir: t.TempDir(), byID: map[string]*db.LocalStore{}}
}

func (r *shopRepo) for_(ctx context.Context) *db.LocalStore {
	r.mu.Lock()
	defer r.mu.Unlock()
	id := db.ShopFrom(ctx)
	if s, ok := r.byID[id]; ok {
		return s
	}
	s, err := db.OpenLocal(filepath.Join(r.dir, strings.NewReplacer("/", "_", ".", "_").Replace(id)+".json"))
	if err != nil {
		r.t.Fatal(err)
	}
	r.byID[id] = s
	return s
}

func (r *shopRepo) EngineName() string         { return "test" }
func (r *shopRepo) Ping(context.Context) error { return nil }
func (r *shopRepo) Close()                     {}
func (r *shopRepo) ProcessSyncBatch(ctx context.Context, d string, ev []models.OutboxEvent) (*db.SyncEffects, error) {
	return r.for_(ctx).ProcessSyncBatch(ctx, d, ev)
}
func (r *shopRepo) GetTodaySummary(ctx context.Context) (models.TodaySummary, error) {
	return r.for_(ctx).GetTodaySummary(ctx)
}
func (r *shopRepo) SearchStock(ctx context.Context, q string) ([]models.Product, error) {
	return r.for_(ctx).SearchStock(ctx, q)
}
func (r *shopRepo) ListProducts(ctx context.Context, q string, n int) ([]models.Product, error) {
	return r.for_(ctx).ListProducts(ctx, q, n)
}
func (r *shopRepo) GetLowStockProducts(ctx context.Context) ([]models.Product, error) {
	return r.for_(ctx).GetLowStockProducts(ctx)
}
func (r *shopRepo) GetDebtSummary(ctx context.Context) (models.DebtSummary, error) {
	return r.for_(ctx).GetDebtSummary(ctx)
}
func (r *shopRepo) GetServerStats(ctx context.Context) (models.ServerStats, error) {
	return r.for_(ctx).GetServerStats(ctx)
}
func (r *shopRepo) ListMovements(ctx context.Context, n int) ([]models.WarehouseMovement, error) {
	return r.for_(ctx).ListMovements(ctx, n)
}
func (r *shopRepo) SaveCrashReport(ctx context.Context, c models.CrashReport) (bool, error) {
	return r.for_(ctx).SaveCrashReport(ctx, c)
}
func (r *shopRepo) ListCrashReports(ctx context.Context, n int) ([]models.CrashReport, error) {
	return r.for_(ctx).ListCrashReports(ctx, n)
}

func (r *shopRepo) PullEvents(ctx context.Context, d string, c int64, n int) (*models.PullResponse, error) {
	return r.for_(ctx).PullEvents(ctx, d, c, n)
}
func (r *shopRepo) TouchDevice(ctx context.Context, d models.Device) error {
	return r.for_(ctx).TouchDevice(ctx, d)
}
func (r *shopRepo) ListDevices(ctx context.Context) ([]models.Device, error) {
	return r.for_(ctx).ListDevices(ctx)
}

func authedReq(h http.Handler, method, path, token string, body []byte) *httptest.ResponseRecorder {
	req := httptest.NewRequest(method, path, bytes.NewReader(body))
	req.RemoteAddr = "5.5.5.5:1234"
	if token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	return rec
}

func pushShop(t *testing.T, h http.Handler, token, prefix string, stock int64) {
	t.Helper()
	prod, _ := json.Marshal(models.Product{ID: "p-1", Name: prefix + " Cola", Barcode: "4780000000011", PackQty: 6, StockQty: stock, MinStockQty: 5, SalePrice: 1000, IsActive: true, CreatedAt: "2026-12-01T00:00:00Z", UpdatedAt: "2026-12-01T00:00:00Z"})
	sale, _ := json.Marshal(models.SaleRecord{ID: "sale-1", TotalUZS: 3000, PaymentMethod: "cash", CreatedAt: "2026-12-01T00:00:00Z", Items: []models.SaleItemRecord{{ID: "i-1", ProductID: "p-1", Barcode: "4780000000011", BaseQty: 2, UnitPrice: 1000}}})
	intake, _ := json.Marshal(models.StockIntakeRecord{ID: "in-1", ProductID: "p-1", ProductName: prefix + " Cola", TotalBaseQty: 12, TotalCost: 5000, SupplierName: prefix + "-supplier", CreatedAt: "2026-12-01T00:00:00Z"})
	adj, _ := json.Marshal(models.StockAdjustRecord{ID: "adj-1", ProductID: "p-1", DeltaBase: stock, Reason: "initial", CreatedAt: "2026-12-01T00:00:00Z"})
	body, _ := json.Marshal(models.SyncPushRequest{DeviceID: "dev-" + prefix, Events: []models.OutboxEvent{
		{ID: "e1", EventType: "product_upsert", EntityID: "p-1", Payload: prod},
		{ID: "e0", EventType: "stock_adjust", EntityID: "adj-1", Payload: adj},
		{ID: "e2", EventType: "sale", EntityID: "sale-1", Payload: sale},
		{ID: "e3", EventType: "stock_intake", EntityID: "in-1", Payload: intake},
	}})
	rec := authedReq(h, http.MethodPost, "/api/v1/sync/push", token, body)
	if rec.Code != 200 {
		t.Fatalf("push %s: %d %s", prefix, rec.Code, rec.Body)
	}
	var resp models.SyncPushResponse
	_ = json.Unmarshal(rec.Body.Bytes(), &resp)
	if len(resp.AcceptedIDs) != 4 {
		t.Fatalf("push %s accepted %v", prefix, resp.AcceptedIDs)
	}
}

func listProducts(t *testing.T, h http.Handler, token string) []models.Product {
	t.Helper()
	rec := authedReq(h, http.MethodGet, "/api/v1/products", token, nil)
	if rec.Code != 200 {
		t.Fatalf("products: %d %s", rec.Code, rec.Body)
	}
	var ps []models.Product
	_ = json.Unmarshal(rec.Body.Bytes(), &ps)
	return ps
}

func TestTwoShopsAreIsolated(t *testing.T) {
	repo := newShopRepo(t)
	a, _ := licAPI(t, "")
	a.Store = repo
	h := a.Routes()
	key := a.License

	tokA := key.MintSyncToken("BARI-AAAA-AAAA-AAAA-AAAA")
	tokB := key.MintSyncToken("trial-device-b")
	if tokA == "" || tokB == "" || tokA == tokB {
		t.Fatalf("tokens: %q %q", tokA, tokB)
	}

	pushShop(t, h, tokA, "A", 50)
	pushShop(t, h, tokB, "B", 20)
	pushShop(t, h, a.SyncToken, "L", 7) // legacy owner shop

	for _, c := range []struct {
		name, tok, prefix string
		stock             int64
	}{{"A", tokA, "A", 50 - 2 + 12}, {"B", tokB, "B", 20 - 2 + 12}, {"legacy", a.SyncToken, "L", 7 - 2 + 12}} {
		ps := listProducts(t, h, c.tok)
		if len(ps) != 1 || ps[0].Name != c.prefix+" Cola" || ps[0].StockQty != c.stock {
			t.Fatalf("%s sees %+v", c.name, ps)
		}
		rec := authedReq(h, http.MethodGet, "/api/v1/movements", c.tok, nil)
		var mv []models.WarehouseMovement
		_ = json.Unmarshal(rec.Body.Bytes(), &mv)
		if len(mv) != 2 || mv[0].Note != c.prefix+"-supplier" && mv[1].Note != c.prefix+"-supplier" {
			t.Fatalf("%s movements: %+v", c.name, mv)
		}
		rec = authedReq(h, http.MethodGet, "/api/v1/dashboard/stats", c.tok, nil)
		var st models.ServerStats
		_ = json.Unmarshal(rec.Body.Bytes(), &st)
		if st.ProductsCount != 1 || st.SalesCount != 1 {
			t.Fatalf("%s stats: %+v", c.name, st)
		}
	}

	// B edits its own product through the API: A must be unaffected.
	upd, _ := json.Marshal(models.Product{ID: "p-1", Name: "B renamed", Barcode: "4780000000011", PackQty: 6, SalePrice: 2000, IsActive: true})
	if rec := authedReq(h, http.MethodPost, "/api/v1/products", tokB, upd); rec.Code != 200 {
		t.Fatalf("upsert: %d %s", rec.Code, rec.Body)
	}
	if ps := listProducts(t, h, tokA); ps[0].Name != "A Cola" || ps[0].SalePrice != 1000 {
		t.Fatalf("A was altered by B: %+v", ps)
	}
	if ps := listProducts(t, h, tokB); ps[0].Name != "B renamed" {
		t.Fatalf("B update lost: %+v", ps)
	}

	// Crash reports are per shop too.
	crash, _ := json.Marshal(map[string]any{"device_id": "d", "reports": []models.CrashReport{{ID: "c1", Title: "boom", Message: "x", Level: "error", OccurredAt: "2026-12-01T00:00:00Z"}}})
	if rec := authedReq(h, http.MethodPost, "/api/v1/telemetry/crash", tokA, crash); rec.Code != 200 {
		t.Fatalf("crash: %d %s", rec.Code, rec.Body)
	}
	var crashesB []models.CrashReport
	_ = json.Unmarshal(authedReq(h, http.MethodGet, "/api/v1/telemetry/crashes", tokB, nil).Body.Bytes(), &crashesB)
	if len(crashesB) != 0 {
		t.Fatalf("B sees A crashes: %+v", crashesB)
	}
	var crashesA []models.CrashReport
	_ = json.Unmarshal(authedReq(h, http.MethodGet, "/api/v1/telemetry/crashes", tokA, nil).Body.Bytes(), &crashesA)
	if len(crashesA) != 1 {
		t.Fatalf("A crashes: %+v", crashesA)
	}
}

func TestPerShopTokenTamperingAndFallbacks(t *testing.T) {
	a, _ := licAPI(t, "")
	a.Store = newShopRepo(t)
	h := a.Routes()

	tokA := a.License.MintSyncToken("shop-a")
	parts := strings.Split(tokA, ".")
	// Same mac, shop id swapped for another shop: must be rejected.
	forged := parts[0] + ".c2hvcC1i." + parts[2] // base64url("shop-b")
	for name, tok := range map[string]string{"forged shop": forged, "garbage": "bz1.x.y", "empty": ""} {
		if rec := authedReq(h, http.MethodGet, "/api/v1/products", tok, nil); rec.Code != http.StatusUnauthorized {
			t.Errorf("%s: want 401, got %d", name, rec.Code)
		}
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", tokA, nil); rec.Code != 200 {
		t.Fatalf("valid per-shop token: %d", rec.Code)
	}

	// Without a licensing/signing key only the legacy token works.
	noLic := &API{Store: newShopRepo(t), SyncToken: "legacy-token-0123456789"}
	nh := noLic.Routes()
	if rec := authedReq(nh, http.MethodGet, "/api/v1/products", tokA, nil); rec.Code != http.StatusUnauthorized {
		t.Fatalf("per-shop token without signing key: %d", rec.Code)
	}
	if rec := authedReq(nh, http.MethodGet, "/api/v1/products", "legacy-token-0123456789", nil); rec.Code != 200 {
		t.Fatalf("legacy token: %d", rec.Code)
	}
	// A server without SYNC_TOKEN still fails closed, even for valid per-shop tokens.
	a.SyncToken = ""
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", tokA, nil); rec.Code != http.StatusServiceUnavailable {
		t.Fatalf("no SYNC_TOKEN must fail closed, got %d", rec.Code)
	}
}

func TestPairingHandsOutCallersShopToken(t *testing.T) {
	a, _ := licAPI(t, "")
	a.Store = newShopRepo(t)
	h := a.Routes()
	tokA := a.License.MintSyncToken("shop-a")

	var p PairingPayload
	rec := authedReq(h, http.MethodGet, "/api/v1/pairing", tokA, nil)
	_ = json.Unmarshal(rec.Body.Bytes(), &p)
	if rec.Code != 200 || p.Token != tokA || strings.Contains(p.URI, a.SyncToken) {
		t.Fatalf("per-shop pairing: %d %+v", rec.Code, p)
	}
	rec = authedReq(h, http.MethodGet, "/api/v1/pairing", a.SyncToken, nil)
	_ = json.Unmarshal(rec.Body.Bytes(), &p)
	if rec.Code != 200 || p.Token != a.SyncToken {
		t.Fatalf("legacy pairing: %d %+v", rec.Code, p)
	}
	// /pair page: remote caller needs a valid token (per-shop accepted), localhost rule untouched.
	req := httptest.NewRequest(http.MethodGet, "/pair", nil)
	req.Host = "pos.example.uz"
	req.RemoteAddr = "5.5.5.5:1"
	rec2 := httptest.NewRecorder()
	h.ServeHTTP(rec2, req)
	if rec2.Code != http.StatusForbidden {
		t.Fatalf("remote /pair without token: %d", rec2.Code)
	}
	req = httptest.NewRequest(http.MethodGet, "/pair", nil)
	req.Host = "pos.example.uz"
	req.RemoteAddr = "5.5.5.5:1"
	req.Header.Set("Authorization", "Bearer "+tokA)
	rec2 = httptest.NewRecorder()
	h.ServeHTTP(rec2, req)
	if rec2.Code != 200 {
		t.Fatalf("remote /pair with per-shop token: %d", rec2.Code)
	}
}

func TestLicenseEndpointsReturnShopAndSyncToken(t *testing.T) {
	a, h := licAPI(t, "admin-token-0123456789-abcdefghij")
	fpr := map[string]string{"machine_guid": hx("g"), "bios": hx("b"), "disk": hx("d")}

	rec := post(h, "/api/v1/license/trial", "", map[string]any{"device_id": "dev1", "fingerprint": fpr})
	var raw map[string]any
	_ = json.Unmarshal(rec.Body.Bytes(), &raw)
	if !strings.HasPrefix(fmt.Sprint(raw["shop_id"]), "trial-") || strings.Contains(fmt.Sprint(raw["shop_id"]), "dev1") || raw["sync_token"] == "" || raw["sync_token"] == nil {
		t.Fatalf("trial JSON: %s", rec.Body)
	}
	for _, f := range []string{"status", "token", "server_time", "valid_until", "days_left"} {
		if _, ok := raw[f]; !ok {
			t.Fatalf("existing field %q missing", f)
		}
	}
	if shop, ok := a.License.VerifySyncToken(raw["sync_token"].(string)); !ok || shop != raw["shop_id"] {
		t.Fatalf("trial sync token invalid: %q %v", shop, ok)
	}

	rec = post(h, "/api/v1/admin/licenses", "admin-token-0123456789-abcdefghij", map[string]any{"customer": "T", "days": 30, "max_devices": 1})
	var lic license.License
	_ = json.Unmarshal(rec.Body.Bytes(), &lic)
	for _, path := range []string{"/api/v1/license/activate", "/api/v1/license/refresh"} {
		rec = post(h, path, "", map[string]any{"key": lic.Key, "device_id": "dev1", "fingerprint": fpr})
		var res license.Result
		_ = json.Unmarshal(rec.Body.Bytes(), &res)
		wantShop := license.LicenseShopID(a.License.ShopTokenKey(), lic.Key)
		if rec.Code != 200 || res.ShopID != wantShop || strings.Contains(res.ShopID, lic.Key) || res.SyncToken == "" {
			t.Fatalf("%s: %d %s", path, rec.Code, rec.Body)
		}
		if shop, ok := a.License.VerifySyncToken(res.SyncToken); !ok || shop != wantShop {
			t.Fatalf("%s sync token invalid", path)
		}
	}
}
