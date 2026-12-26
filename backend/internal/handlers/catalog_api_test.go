package handlers

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/Vafoyev/baribr-backend/internal/version"
)

type downRepo struct{ db.Repository }

func (downRepo) Ping(context.Context) error { return errors.New("database is down") }

func TestHealthReportsVersionAndDatabaseState(t *testing.T) {
	ls, err := db.OpenLocal(filepath.Join(t.TempDir(), "h.json"))
	if err != nil {
		t.Fatal(err)
	}
	defer ls.Close()

	// healthy: 200, real version, version header on every response
	h := (&API{Store: ls, SyncToken: "secret-token"}).Routes()
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/health", nil))
	var body map[string]any
	_ = json.Unmarshal(rec.Body.Bytes(), &body)
	if rec.Code != 200 || body["version"] != version.Version || body["db_status"] != "ok" || body["status"] != "ok" {
		t.Fatalf("healthy: %d %s", rec.Code, rec.Body)
	}
	if rec.Header().Get("X-Server-Version") != version.Version || version.Version == "" {
		t.Fatalf("X-Server-Version = %q", rec.Header().Get("X-Server-Version"))
	}
	rec = httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/api/v1/products", nil)) // 401 still carries the stamp
	if rec.Code != 401 || rec.Header().Get("X-Server-Version") != version.Version {
		t.Fatalf("unauthenticated: %d %q", rec.Code, rec.Header().Get("X-Server-Version"))
	}

	// database down: 503, db_status down
	h = (&API{Store: downRepo{ls}, SyncToken: "secret-token"}).Routes()
	rec = httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/health", nil))
	body = nil
	_ = json.Unmarshal(rec.Body.Bytes(), &body)
	if rec.Code != http.StatusServiceUnavailable || body["db_status"] != "down" || body["status"] != "degraded" {
		t.Fatalf("db down: %d %s", rec.Code, rec.Body)
	}
}

func TestPairingNeverHandsGlobalTokenToANonDefaultShop(t *testing.T) {
	// licensing not configured (License nil): a session of shop X must not receive the owner's SYNC_TOKEN
	a := &API{SyncToken: "global-sync-token-0123456789", PublicBaseURL: "https://sync.example"}
	req := httptest.NewRequest(http.MethodGet, "/api/v1/pairing", nil).WithContext(db.WithShop(context.Background(), "shop-x"))
	rec := httptest.NewRecorder()
	a.handlePairingJSON(rec, req)
	if rec.Code != http.StatusServiceUnavailable || strings.Contains(rec.Body.String(), a.SyncToken) {
		t.Fatalf("non-default shop without a minted token: %d %s", rec.Code, rec.Body)
	}
	if a.pairingToken("shop-x") != "" {
		t.Fatal("pairingToken must be empty for a non-default shop that cannot be minted")
	}
	// the default shop keeps the legacy behaviour
	req = httptest.NewRequest(http.MethodGet, "/api/v1/pairing", nil).WithContext(db.WithShop(context.Background(), db.DefaultShop))
	rec = httptest.NewRecorder()
	a.handlePairingJSON(rec, req)
	var p PairingPayload
	_ = json.Unmarshal(rec.Body.Bytes(), &p)
	if rec.Code != 200 || p.Token != a.SyncToken {
		t.Fatalf("default shop pairing: %d %s", rec.Code, rec.Body)
	}
}

func seedCatalog(t *testing.T, st db.Repository, names ...string) {
	t.Helper()
	var evs []models.OutboxEvent
	for i, n := range names {
		id := "p" + string(rune('a'+i))
		raw := `{"id":"` + id + `","name":"` + n + `","barcode":"90` + string(rune('0'+i)) + `","pack_qty":1,"sale_price":100,"is_active":true,"created_at":"2026-12-20T00:00:00Z","updated_at":"2026-12-20T00:00:00Z"}`
		evs = append(evs, models.OutboxEvent{ID: "e-" + id, EventType: "product_upsert", EntityID: id, Payload: json.RawMessage(raw)})
	}
	if _, err := st.ProcessSyncBatch(db.WithShop(context.Background(), db.DefaultShop), "k1", evs); err != nil {
		t.Fatal(err)
	}
}

// pageThrough follows X-Next-Cursor until it disappears and returns the names in order.
func pageThrough(t *testing.T, h http.Handler, token string, limit string) []string {
	t.Helper()
	var names []string
	after := ""
	for i := 0; i < 20; i++ {
		path := "/api/v1/products?limit=" + limit
		if after != "" {
			path += "&after=" + after
		}
		rec := authedReq(h, http.MethodGet, path, token, nil)
		if rec.Code != 200 {
			t.Fatalf("%s: %d %s", path, rec.Code, rec.Body)
		}
		var items []models.Product
		if err := json.Unmarshal(rec.Body.Bytes(), &items); err != nil {
			t.Fatalf("body must stay a plain array: %v %s", err, rec.Body)
		}
		for _, p := range items {
			names = append(names, p.Name)
		}
		after = rec.Header().Get("X-Next-Cursor")
		if after == "" {
			return names
		}
	}
	t.Fatal("paging does not terminate")
	return nil
}

func TestProductsKeysetPaging(t *testing.T) {
	want := "Anor,Banan,Cola,Dulona,Erik"
	seed := []string{"Cola", "Anor", "Erik", "Banan", "Dulona"}

	// store with keyset support (LocalStore implements db.ProductPager)
	ls, err := db.OpenLocal(filepath.Join(t.TempDir(), "p.json"))
	if err != nil {
		t.Fatal(err)
	}
	defer ls.Close()
	seedCatalog(t, ls, seed...)
	h := (&API{Store: ls, SyncToken: "secret-token"}).Routes()
	for _, limit := range []string{"2", "5", "1", "2000"} {
		if got := strings.Join(pageThrough(t, h, "secret-token", limit), ","); got != want {
			t.Fatalf("pager store limit=%s: %s", limit, got)
		}
	}

	// store without keyset support: the handler cuts the cursor itself
	a, h2 := authAPI(t)
	seedCatalog(t, a.Store, seed...)
	for _, limit := range []string{"2", "5", "3"} {
		if got := strings.Join(pageThrough(t, h2, "x-sync-token-0123456789", limit), ","); got != want {
			t.Fatalf("fallback limit=%s: %s", limit, got)
		}
	}

	// last (short) page has no cursor; old clients without params still get the plain array
	rec := authedReq(h, http.MethodGet, "/api/v1/products", "secret-token", nil)
	var items []models.Product
	if rec.Code != 200 || json.Unmarshal(rec.Body.Bytes(), &items) != nil || len(items) != 5 || rec.Header().Get("X-Next-Cursor") != "" {
		t.Fatalf("default: %d %s %q", rec.Code, rec.Body, rec.Header().Get("X-Next-Cursor"))
	}

	// envelope + invalid cursor
	rec = authedReq(h, http.MethodGet, "/api/v1/products?limit=2&envelope=1", "secret-token", nil)
	var env struct {
		Items []models.Product `json:"items"`
		Next  string           `json:"next"`
	}
	if rec.Code != 200 || json.Unmarshal(rec.Body.Bytes(), &env) != nil || len(env.Items) != 2 || env.Next == "" || env.Next != rec.Header().Get("X-Next-Cursor") {
		t.Fatalf("envelope: %d %s", rec.Code, rec.Body)
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products?after=%21%21", "secret-token", nil); rec.Code != 400 || !strings.Contains(rec.Body.String(), "invalid_cursor") {
		t.Fatalf("bad cursor: %d %s", rec.Code, rec.Body)
	}
}

func TestProductCursorRoundTrip(t *testing.T) {
	n, id, ok := decodeProductCursor(encodeProductCursor("Coca-Cola 1.5L", "p-7"))
	if !ok || n != "Coca-Cola 1.5L" || id != "p-7" {
		t.Fatalf("%q %q %v", n, id, ok)
	}
	for _, bad := range []string{"!!", "", "YWJj"} { // not base64, empty, no separator
		if _, _, ok := decodeProductCursor(bad); ok {
			t.Fatalf("%q must be invalid", bad)
		}
	}
}
