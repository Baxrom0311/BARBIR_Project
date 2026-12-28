package handlers

import (
	"bytes"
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

// TestPostgresWebProfileEdits: the owner creates and edits customers / suppliers, the shop and receipt settings, the
// quick product buttons and a product's tax codes on the website; a kassa pulls exactly the profile sync events and
// an older offline kassa edit never undoes the web edit. Runs only when BARIBR_TEST_DATABASE_URL is set.
func TestPostgresWebProfileEdits(t *testing.T) {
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
	const schema = "h_profile_e2e"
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

	const phone = "+998903338004"
	cookie := e.register(t, phone, "Profil Dokon", "7.4.0.1:1")
	shop := e.me(t, cookie).Shops[0].ShopID
	kassaTok := loginSession(t, e.h, phone, map[string]any{"device_id": "pr-kassa", "device_name": "Kassa", "kind": "pos"})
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
	kassa := func(method, path string, body any) *httptest.ResponseRecorder {
		t.Helper()
		var raw []byte
		if body != nil {
			raw, _ = json.Marshal(body)
		}
		req := httptest.NewRequest(method, path, bytes.NewReader(raw))
		req.Header.Set("Authorization", "Bearer "+kassaTok)
		req.Header.Set("X-Device-ID", "pr-kassa")
		req.Header.Set("Content-Type", "application/json")
		rec := httptest.NewRecorder()
		e.h.ServeHTTP(rec, req)
		return rec
	}
	pullLast := func(typ string) map[string]any {
		t.Helper()
		rec := kassa("GET", "/api/v1/sync/pull?limit=500", nil)
		var pr models.PullResponse
		if err := json.Unmarshal(rec.Body.Bytes(), &pr); err != nil || rec.Code != http.StatusOK {
			t.Fatalf("pull: %d %s", rec.Code, rec.Body)
		}
		for i := len(pr.Events) - 1; i >= 0; i-- {
			if pr.Events[i].EventType == typ {
				if !strings.HasPrefix(pr.Events[i].DeviceID, "web:") {
					t.Fatalf("%s from %q", typ, pr.Events[i].DeviceID)
				}
				var m map[string]any
				_ = json.Unmarshal(pr.Events[i].Payload, &m)
				return m
			}
		}
		t.Fatalf("no %s event pulled", typ)
		return nil
	}
	push := func(evs ...models.OutboxEvent) {
		t.Helper()
		rec := kassa("POST", "/api/v1/sync/push", models.SyncPushRequest{DeviceID: "pr-kassa", Events: evs})
		var pr models.SyncPushResponse
		if err := json.Unmarshal(rec.Body.Bytes(), &pr); rec.Code != http.StatusOK || err != nil || len(pr.AcceptedIDs) != len(evs) {
			t.Fatalf("push: %d %s", rec.Code, rec.Body)
		}
	}
	party := func(out map[string]any) map[string]any { return out["party"].(map[string]any) }

	// Customers: create (name required, phone in the kassa's format), edit keeps absent fields, duplicates refused.
	call("POST", "/customers", map[string]any{"name": "A"}, http.StatusBadRequest)
	call("POST", "/customers", map[string]any{"name": "Ali Valiyev", "phone": "12345"}, http.StatusBadRequest)
	c := party(call("POST", "/customers", map[string]any{"name": "Ali Valiyev", "phone": "90 123 45 67", "notes": "Doimiy"}, http.StatusCreated))
	cid := c["id"].(string)
	if c["phone"] != "+998 90 123 45 67" || c["notes"] != "Doimiy" || c["balance_uzs"].(float64) != 0 {
		t.Fatalf("created customer: %v", c)
	}
	cu := pullLast("customer_upsert")
	if cu["id"] != cid || cu["full_name"] != "Ali Valiyev" || cu["updated_at"] == "" || cu["created_at"] == "" {
		t.Fatalf("customer_upsert payload: %v", cu)
	}
	if _, has := cu["balance_uzs"]; has {
		t.Fatal("customer_upsert must never carry a balance")
	}
	call("POST", "/customers", map[string]any{"name": "Boshqa", "phone": "+998901234567"}, http.StatusConflict)
	call("POST", "/customers", map[string]any{"name": "ali valiyev"}, http.StatusConflict)
	stamp := c["profile_updated_at"].(string)
	c = party(call("PUT", "/customers/"+cid, map[string]any{"notes": "", "expected_updated_at": stamp}, http.StatusOK))
	if c["name"] != "Ali Valiyev" || c["phone"] != "+998 90 123 45 67" || c["notes"] != "" {
		t.Fatalf("partial edit: %v", c)
	}
	up := pullLast("customer_upsert")
	_, hasName := up["full_name"]
	_, hasPhone := up["phone"]
	if hasName || hasPhone || up["notes"] != "" || up["id"] != cid {
		t.Fatalf("a partial edit must carry only the changed fields: %v", up)
	}
	call("PUT", "/customers/"+cid, map[string]any{"name": "Eski forma", "expected_updated_at": stamp}, http.StatusConflict)
	call("PUT", "/customers/no-such", map[string]any{"name": "X Y"}, http.StatusNotFound)
	call("PUT", "/customers/"+cid, map[string]any{"deadline_at": "2027-01-01"}, http.StatusBadRequest)

	// An older offline kassa rename loses; a newer one wins.
	push(models.OutboxEvent{ID: "k-old", EventType: "customer_upsert", EntityID: cid, Payload: json.RawMessage(`{"id":"` + cid + `","full_name":"Kassa eski","updated_at":"2020-01-01T00:00:00Z"}`)})
	if got := party(call("GET", "/customers/"+cid, nil, http.StatusOK)); got["name"] != "Ali Valiyev" {
		t.Fatalf("stale kassa rename applied: %v", got)
	}
	future := time.Now().UTC().Add(time.Hour).Format(time.RFC3339)
	push(models.OutboxEvent{ID: "k-new", EventType: "customer_upsert", EntityID: cid, Payload: json.RawMessage(`{"id":"` + cid + `","full_name":"Ali Kassa","updated_at":"` + future + `"}`)})
	if got := party(call("GET", "/customers/"+cid, nil, http.StatusOK)); got["name"] != "Ali Kassa" || got["phone"] != "+998 90 123 45 67" {
		t.Fatalf("newer kassa rename: %v", got)
	}
	// the web edit after it is stamped newer still (never loses to a kassa clock slightly ahead)
	if got := party(call("PUT", "/customers/"+cid, map[string]any{"name": "Ali Web"}, http.StatusOK)); got["name"] != "Ali Web" {
		t.Fatalf("web edit after kassa: %v", got)
	}

	// Suppliers: deadline set and cleared.
	s := party(call("POST", "/suppliers", map[string]any{"name": "Coca-Cola", "phone": "+998 71 200 00 00", "deadline_at": "2027-01-15"}, http.StatusCreated))
	sid := s["id"].(string)
	if s["deadline_at"] != "2027-01-15" {
		t.Fatalf("supplier: %v", s)
	}
	if su := pullLast("supplier_upsert"); su["name"] != "Coca-Cola" || su["deadline_at"] != "2027-01-15" {
		t.Fatalf("supplier_upsert payload: %v", su)
	}
	call("PUT", "/suppliers/"+sid, map[string]any{"deadline_at": "15.01.2027"}, http.StatusBadRequest)
	if s = party(call("PUT", "/suppliers/"+sid, map[string]any{"deadline_at": "", "notes": "Har dushanba"}, http.StatusOK)); s["deadline_at"] != "" || s["notes"] != "Har dushanba" || s["name"] != "Coca-Cola" {
		t.Fatalf("supplier edit: %v", s)
	}

	// Settings: only allow-listed keys, per key; device-local keys refused.
	call("PUT", "/settings", map[string]any{"settings": map[string]string{"printer_name": "XP"}}, http.StatusBadRequest)
	call("PUT", "/settings", map[string]any{"settings": map[string]string{"store_name": "X"}}, http.StatusBadRequest)
	call("PUT", "/settings", map[string]any{"settings": map[string]string{"receipt_footer": strings.Repeat("r", 61)}}, http.StatusBadRequest)
	out := call("PUT", "/settings", map[string]any{"settings": map[string]string{"store_name": "Baraka", "store_phone": "712000000", "receipt_footer": "Rahmat!"}}, http.StatusOK)
	set := out["settings"].(map[string]any)
	if set["store_name"] != "Baraka" || set["store_phone"] != "+998 71 200 00 00" || set["receipt_footer"] != "Rahmat!" || set["receipt_address"] != "" {
		t.Fatalf("settings: %v", out)
	}
	ss := pullLast("shop_settings")
	if m := ss["settings"].(map[string]any); m["store_name"] != "Baraka" || len(m) != 3 {
		t.Fatalf("shop_settings payload: %v", ss)
	}
	call("PUT", "/settings", map[string]any{"settings": map[string]string{"receipt_address": "Chilonzor 5"}}, http.StatusOK)
	got := call("GET", "/settings", nil, http.StatusOK)["settings"].(map[string]any)
	if got["store_name"] != "Baraka" || got["receipt_address"] != "Chilonzor 5" {
		t.Fatalf("settings after a second key: %v", got)
	}
	// an older kassa save of the same key does not undo the web edit
	push(models.OutboxEvent{ID: "k-set", EventType: "shop_settings", EntityID: "shop", Payload: json.RawMessage(`{"settings":{"store_name":"Kassa eski"},"updated_at":"2020-01-01T00:00:00Z"}`)})
	if got := call("GET", "/settings", nil, http.StatusOK)["settings"].(map[string]any); got["store_name"] != "Baraka" {
		t.Fatalf("stale kassa setting applied: %v", got)
	}

	// Quick products: whole layout, new groups get ids, optimistic lock.
	prod := call("POST", "/products", map[string]any{"name": "Non", "barcode": "4780000000501", "pack_qty": 1, "sale_price": 4000}, http.StatusCreated)["product"].(map[string]any)
	pid := prod["id"].(string)
	call("PUT", "/quick-products", map[string]any{"groups": []map[string]any{{"name": "N", "items": []string{}}}}, http.StatusBadRequest)
	q := call("PUT", "/quick-products", map[string]any{"groups": []map[string]any{{"name": "Non mahsulotlari", "items": []string{pid}}}, "expected_updated_at": ""}, http.StatusOK)
	groups := q["groups"].([]any)
	g := groups[0].(map[string]any)
	items := g["items"].([]any)
	if len(groups) != 1 || g["id"] == "" || len(items) != 1 || items[0].(map[string]any)["name"] != "Non" {
		t.Fatalf("quick products: %v", q)
	}
	if qp := pullLast("quick_products"); len(qp["groups"].([]any)) != 1 {
		t.Fatalf("quick_products payload: %v", qp)
	}
	call("PUT", "/quick-products", map[string]any{"groups": []map[string]any{}, "expected_updated_at": "2020-01-01T00:00:00Z"}, http.StatusConflict)
	if q := call("PUT", "/quick-products", map[string]any{"groups": []map[string]any{}, "expected_updated_at": q["updated_at"]}, http.StatusOK); len(q["groups"].([]any)) != 0 {
		t.Fatalf("emptied layout: %v", q)
	}

	// Product tax codes travel in product_upsert; absent keeps them; invalid refused.
	call("PUT", "/products/"+pid, map[string]any{"name": "Non", "barcode": "4780000000501", "pack_qty": 1, "sale_price": 4000, "mxik": "123"}, http.StatusBadRequest)
	upd := call("PUT", "/products/"+pid, map[string]any{"name": "Non", "barcode": "4780000000501", "pack_qty": 1, "sale_price": 4000,
		"mxik": "02202001001000000", "package_code": "7", "vat_percent": 12}, http.StatusOK)["product"].(map[string]any)
	if upd["mxik"] != "02202001001000000" || upd["vat_percent"].(float64) != 12 {
		t.Fatalf("product tax: %v", upd)
	}
	if pu := pullLast("product_upsert"); pu["mxik"] != "02202001001000000" || pu["package_code"] != "7" {
		t.Fatalf("product_upsert tax: %v", pu)
	}
	upd = call("PUT", "/products/"+pid, map[string]any{"name": "Non yangi", "barcode": "4780000000501", "pack_qty": 1, "sale_price": 4500}, http.StatusOK)["product"].(map[string]any)
	if upd["mxik"] != "02202001001000000" || upd["package_code"] != "7" {
		t.Fatalf("absent tax fields were lost: %v", upd)
	}
}
