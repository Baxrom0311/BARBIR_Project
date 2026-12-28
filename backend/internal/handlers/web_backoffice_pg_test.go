package handlers

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5/pgxpool"
)

// TestPostgresWebBackofficeFlow: the owner edits the shop from the website and a kassa pulls exactly the sync events
// it already understands. Stock moves only by deltas, barcodes stay unique, a PIN set on the web verifies like a
// kassa PIN, and the owner row is protected. Runs only when BARIBR_TEST_DATABASE_URL is set.
func TestPostgresWebBackofficeFlow(t *testing.T) {
	url := os.Getenv("BARIBR_TEST_DATABASE_URL")
	if url == "" {
		t.Skip("BARIBR_TEST_DATABASE_URL not set")
	}
	ctx := context.Background()
	admin, err := pgxpool.New(ctx, url)
	if err != nil {
		t.Fatal(err)
	}
	defer admin.Close()
	const schema = "h_backoffice_e2e"
	_, _ = admin.Exec(ctx, `DROP SCHEMA IF EXISTS `+schema+` CASCADE`)
	if _, err := admin.Exec(ctx, `CREATE SCHEMA `+schema); err != nil {
		t.Fatal(err)
	}
	defer func() { _, _ = admin.Exec(ctx, `DROP SCHEMA `+schema+` CASCADE`) }()
	sep := "?"
	if strings.Contains(url, "?") {
		sep = "&"
	}
	st, err := db.Connect(ctx, url+sep+"search_path="+schema)
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	a, _ := licAPI(t, "")
	a.Store = st
	a.shopCheckTTL = -1
	e := &webEnv{a: a, h: a.Routes(), now: time.Now().UTC()}
	a.webNow = func() time.Time { e.mu.Lock(); defer e.mu.Unlock(); return e.now }

	const phone = "+998903337003"
	cookie := e.register(t, phone, "Web Dokon", "7.3.0.1:1")
	shop := e.me(t, cookie).Shops[0].ShopID
	kassaTok := loginSession(t, e.h, phone, map[string]any{"device_id": "bo-kassa", "device_name": "Kassa", "kind": "pos"})
	base := "/api/v1/web/shops/" + shop

	call := func(method, path string, body any, want int) map[string]any {
		t.Helper()
		rec := e.do(method, base+path, body, wopt{cookie: cookie})
		if rec.Code != want {
			t.Fatalf("%s %s: want %d, got %d %s", method, path, want, rec.Code, rec.Body)
		}
		var out map[string]any
		_ = json.Unmarshal(rec.Body.Bytes(), &out)
		return out
	}
	stock := func(id string) int64 {
		t.Helper()
		p := call("GET", "/products/"+id, nil, http.StatusOK)
		return int64(p["stock_qty"].(float64))
	}
	pull := func() []models.PullEvent {
		t.Helper()
		req := httptest.NewRequest("GET", "/api/v1/sync/pull?limit=500", nil)
		req.Header.Set("Authorization", "Bearer "+kassaTok)
		req.Header.Set("X-Device-ID", "bo-kassa")
		rec := httptest.NewRecorder()
		e.h.ServeHTTP(rec, req)
		var pr models.PullResponse
		if err := json.Unmarshal(rec.Body.Bytes(), &pr); err != nil || rec.Code != http.StatusOK {
			t.Fatalf("pull: %d %s", rec.Code, rec.Body)
		}
		return pr.Events
	}
	lastOf := func(evs []models.PullEvent, typ string) map[string]any {
		t.Helper()
		for i := len(evs) - 1; i >= 0; i-- {
			if evs[i].EventType == typ {
				if !strings.HasPrefix(evs[i].DeviceID, "web:") {
					t.Fatalf("%s event from device %q", typ, evs[i].DeviceID)
				}
				var m map[string]any
				_ = json.Unmarshal(evs[i].Payload, &m)
				return m
			}
		}
		t.Fatalf("no %s event pulled", typ)
		return nil
	}

	// Create: a full product_upsert the kassas accept (cost_price / is_active / sku always present, stock 0).
	created := call("POST", "/products", map[string]any{"name": "Pepsi 1L", "barcode": "4780000000301", "pack_qty": 6,
		"sale_price": 9000, "pack_sale_price": 50000, "cost_price": 7000, "min_stock_qty": 4}, http.StatusCreated)
	prod := created["product"].(map[string]any)
	pid := prod["id"].(string)
	up := lastOf(pull(), "product_upsert")
	for _, k := range []string{"cost_price", "is_active", "sku", "unit", "updated_at", "min_qty", "max_qty"} {
		if _, ok := up[k]; !ok {
			t.Fatalf("product_upsert without %s: %v", k, up)
		}
	}
	if up["id"] != pid || up["stock_qty"].(float64) != 0 || up["cost_price"].(float64) != 7000 {
		t.Fatalf("product_upsert payload: %v", up)
	}
	// generated barcode for a product without one
	gen := call("POST", "/products", map[string]any{"name": "Non", "pack_qty": 1, "sale_price": 3000}, http.StatusCreated)
	if bc := gen["product"].(map[string]any)["barcode"].(string); len(bc) != 13 || !strings.HasPrefix(bc, "200") {
		t.Fatalf("generated barcode %q", bc)
	}
	// a taken barcode never reaches the event log (the server would merge the two products)
	call("POST", "/products", map[string]any{"name": "Copy", "barcode": "4780000000301", "pack_qty": 1}, http.StatusConflict)

	// Stock: deltas only.
	call("POST", "/products/"+pid+"/stock-adjust", map[string]any{"delta": 5, "reason": "Topildi"}, http.StatusOK)
	call("POST", "/products/"+pid+"/stock-adjust", map[string]any{"delta": -2, "reason": "Yo'qoldi"}, http.StatusOK)
	call("POST", "/products/"+pid+"/stock-adjust", map[string]any{"delta": 0, "reason": "x"}, http.StatusBadRequest)
	if got := stock(pid); got != 3 {
		t.Fatalf("stock after +5 -2 = %d, want 3", got)
	}
	if adj := lastOf(pull(), "stock_adjust"); adj["delta_base"].(float64) != -2 || adj["product_id"] != pid {
		t.Fatalf("stock_adjust payload: %v", adj)
	}

	// Intake: 1 pack (6) + 2 units at 6000 per pack, unpaid -> supplier debt; cost price becomes 1000.
	call("POST", "/intakes", map[string]any{"product_id": pid, "packs": 1, "units": 2, "pack_cost": 6000, "paid_uzs": 0}, http.StatusBadRequest) // debt needs a supplier
	in := call("POST", "/intakes", map[string]any{"product_id": pid, "packs": 1, "units": 2, "pack_cost": 6000, "paid_uzs": 0,
		"supplier_name": "Coca Distrib"}, http.StatusOK)
	if in["total_base_qty"].(float64) != 8 || in["total_cost"].(float64) != 8000 || in["debt_uzs"].(float64) != 8000 {
		t.Fatalf("intake: %v", in)
	}
	if got := stock(pid); got != 11 {
		t.Fatalf("stock after intake = %d, want 11", got)
	}
	if p := call("GET", "/products/"+pid, nil, http.StatusOK); p["cost_price"].(float64) != 1000 {
		t.Fatalf("cost after intake: %v", p["cost_price"])
	}
	sups := call("GET", "/suppliers", nil, http.StatusOK)["suppliers"].([]any)
	if len(sups) != 1 || sups[0].(map[string]any)["balance_uzs"].(float64) != 8000 {
		t.Fatalf("suppliers: %v", sups)
	}
	sid := sups[0].(map[string]any)["id"].(string)
	paid := call("POST", "/suppliers/"+sid+"/payments", map[string]any{"amount_uzs": 3000}, http.StatusOK)
	if paid["party"].(map[string]any)["balance_uzs"].(float64) != 5000 {
		t.Fatalf("supplier after payment: %v", paid)
	}
	if tx := lastOf(pull(), "supplier_tx"); tx["tx_type"] != "payment" || tx["supplier_id"] != sid || tx["amount_uzs"].(float64) != 3000 {
		t.Fatalf("supplier_tx payload: %v", tx)
	}

	// Write-off at cost price.
	call("POST", "/writeoffs", map[string]any{"product_id": pid, "qty_base": 1, "reason": "Singan"}, http.StatusOK)
	if got := stock(pid); got != 10 {
		t.Fatalf("stock after write-off = %d, want 10", got)
	}
	if wo := lastOf(pull(), "writeoff"); wo["total_loss"].(float64) != 1000 {
		t.Fatalf("writeoff payload: %v", wo)
	}

	// Edits: optimistic lock, unit lock, price patch keeps everything else.
	cur := call("GET", "/products/"+pid, nil, http.StatusOK)
	call("PUT", "/products/"+pid, map[string]any{"name": "Pepsi", "barcode": "4780000000301", "pack_qty": 6, "sale_price": 9500,
		"expected_updated_at": "2000-01-01T00:00:00Z"}, http.StatusConflict)
	call("PUT", "/products/"+pid, map[string]any{"name": "Pepsi", "barcode": "4780000000301", "unit": "kg", "sale_price": 9500,
		"expected_updated_at": cur["updated_at"]}, http.StatusConflict) // unit_locked: stock and history
	priced := call("PATCH", "/products/"+pid+"/price", map[string]any{"sale_price": 9900, "expected_updated_at": cur["updated_at"]}, http.StatusOK)
	pp := priced["product"].(map[string]any)
	if pp["sale_price"].(float64) != 9900 || pp["pack_sale_price"].(float64) != 50000 || pp["name"] != "Pepsi 1L" || pp["stock_qty"].(float64) != 10 {
		t.Fatalf("after price patch: %v", pp)
	}
	call("PATCH", "/products/"+pid+"/levels", map[string]any{"min_qty": 10, "max_qty": 5}, http.StatusBadRequest)
	if lv := call("PATCH", "/products/"+pid+"/levels", map[string]any{"min_qty": 10, "max_qty": 40}, http.StatusOK)["product"].(map[string]any); lv["max_qty"].(float64) != 40 || lv["sale_price"].(float64) != 9900 {
		t.Fatalf("levels: %v", lv)
	}

	// Staff: PIN hashed in the kassa format, never shown, unique among active people; the owner is protected.
	sc := call("POST", "/staff", map[string]any{"full_name": "Dilnoza", "role": "kassir", "pin": "1234", "phone": "90 123 45 67"}, http.StatusCreated)
	staffID := sc["staff"].(map[string]any)["id"].(string)
	su := lastOf(pull(), "staff_upsert")
	if h, _ := su["pin_hash"].(string); !pinMatchesHash(h, "1234") || su["role"] != "kassir" || su["max_discount_pct"].(float64) != 5 || su["phone"] != "+998901234567" {
		t.Fatalf("staff_upsert payload: %v", su)
	}
	call("POST", "/staff", map[string]any{"full_name": "Aziz", "role": "kassir", "pin": "1234"}, http.StatusConflict)
	call("POST", "/staff", map[string]any{"full_name": "Aziz", "role": "egasi", "pin": "5678"}, http.StatusBadRequest)
	call("PUT", "/staff/"+staffID, map[string]any{"full_name": "Dilnoza A", "role": "kassir", "active": false}, http.StatusOK)
	if su2 := lastOf(pull(), "staff_upsert"); su2["pin_hash"] != su["pin_hash"] || su2["active"] != false {
		t.Fatalf("edit without a PIN must keep the hash: %v", su2)
	}
	call("PUT", "/staff/owner", map[string]any{"full_name": "Boss", "role": "kassir"}, http.StatusForbidden)
	rec := e.do("GET", base+"/staff", nil, wopt{cookie: cookie})
	if rec.Code != http.StatusOK || strings.Contains(rec.Body.String(), "pbkdf2") || !strings.Contains(rec.Body.String(), "Dilnoza A") {
		t.Fatalf("staff list: %d %s", rec.Code, rec.Body)
	}

	// CSV exports open in Excel: UTF-8 BOM and ';'.
	rec = e.do("GET", base+"/export/products.csv", nil, wopt{cookie: cookie})
	if rec.Code != http.StatusOK || !strings.HasPrefix(rec.Body.String(), "\xEF\xBB\xBFNomi;") || !strings.Contains(rec.Body.String(), "Pepsi 1L;4780000000301") {
		t.Fatalf("products.csv: %d %q", rec.Code, rec.Body.String())
	}
	rec = e.do("GET", base+"/export/stock.csv", nil, wopt{cookie: cookie})
	if !strings.Contains(rec.Body.String(), "Pepsi 1L;4780000000301;dona;10;dona;1;4;") {
		t.Fatalf("stock.csv: %q", rec.Body.String())
	}

	// Dashboard with no sales yet; another account never sees the shop.
	d := call("GET", "/dashboard?period=30d", nil, http.StatusOK)
	if d["receipts"].(float64) != 0 || len(d["days"].([]any)) != 30 {
		t.Fatalf("dashboard: %v", d)
	}
	other := e.register(t, "+998904447004", "Boshqa", "7.3.0.2:1")
	if rec := e.do("GET", base+"/products", nil, wopt{cookie: other}); rec.Code != http.StatusNotFound {
		t.Fatalf("foreign shop: %d %s", rec.Code, rec.Body)
	}
	if rec := e.do("GET", base+"/products", nil, wopt{}); rec.Code != http.StatusUnauthorized {
		t.Fatalf("no cookie: %d", rec.Code)
	}
}
