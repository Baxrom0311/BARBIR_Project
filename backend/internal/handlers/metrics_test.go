package handlers

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/metrics"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

const testMetricsToken = "metrics-token-0123456789abcdef"

func scrape(t *testing.T, h http.Handler, token string) *httptest.ResponseRecorder {
	t.Helper()
	req := httptest.NewRequest(http.MethodGet, "/metrics", nil)
	if token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	return rec
}

func TestMetricsAccessControl(t *testing.T) {
	// No token: hidden from a non-loopback caller (httptest uses 192.0.2.1 and Host example.com).
	open := (&API{}).Routes()
	if rec := scrape(t, open, ""); rec.Code != http.StatusNotFound {
		t.Fatalf("no token, remote caller: got %d, want 404", rec.Code)
	}

	// No token: a direct loopback request is allowed.
	req := httptest.NewRequest(http.MethodGet, "/metrics", nil)
	req.RemoteAddr = "127.0.0.1:50000"
	req.Host = "localhost:8080"
	rec := httptest.NewRecorder()
	open.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("loopback: got %d, want 200", rec.Code)
	}

	// Loopback through a proxy (forwarding header) is not local.
	req = httptest.NewRequest(http.MethodGet, "/metrics", nil)
	req.RemoteAddr = "127.0.0.1:50000"
	req.Host = "localhost:8080"
	req.Header.Set("X-Forwarded-For", "203.0.113.9")
	rec = httptest.NewRecorder()
	open.ServeHTTP(rec, req)
	if rec.Code != http.StatusNotFound {
		t.Fatalf("proxied loopback: got %d, want 404", rec.Code)
	}

	// Token configured: wrong or missing token is 401, right token is 200 from anywhere.
	withToken := (&API{MetricsToken: testMetricsToken}).Routes()
	if rec := scrape(t, withToken, ""); rec.Code != http.StatusUnauthorized {
		t.Fatalf("missing token: got %d, want 401", rec.Code)
	}
	if rec := scrape(t, withToken, "wrong-token-0123456789abcdef"); rec.Code != http.StatusUnauthorized {
		t.Fatalf("wrong token: got %d, want 401", rec.Code)
	}
	rec = scrape(t, withToken, testMetricsToken)
	if rec.Code != http.StatusOK {
		t.Fatalf("right token: got %d, want 200", rec.Code)
	}
	if ct := rec.Header().Get("Content-Type"); ct != metrics.ContentType {
		t.Fatalf("Content-Type = %q", ct)
	}

	// A too short token keeps the endpoint closed even for a caller that sends it.
	short := (&API{MetricsToken: "short"}).Routes()
	if rec := scrape(t, short, "short"); rec.Code != http.StatusUnauthorized {
		t.Fatalf("short token: got %d, want 401", rec.Code)
	}
}

func TestMetricsCountsRequestsAndSyncEvents(t *testing.T) {
	store, err := db.OpenLocal(filepath.Join(t.TempDir(), "metrics_sync.json"))
	if err != nil {
		t.Fatalf("open local store: %v", err)
	}
	defer store.Close()

	statusDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(statusDir, "daily.last_success"), []byte("1767225600\n"), 0o600); err != nil {
		t.Fatal(err)
	}

	api := &API{Store: store, SyncToken: "secret-token", MetricsToken: testMetricsToken, BackupStatusDir: statusDir}
	h := api.Routes()

	for i := 0; i < 2; i++ {
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/health", nil))
		if rec.Code != http.StatusOK {
			t.Fatalf("/health: %d", rec.Code)
		}
	}
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/no/such/path/123", nil))

	payload, _ := json.Marshal(models.Product{ID: "p-m1", Name: "Suv 0.5L", Barcode: "4780000000001", PackQty: 12, IsActive: true, CreatedAt: "2026-12-01T05:00:00Z", UpdatedAt: "2026-12-01T05:00:00Z"})
	body, _ := json.Marshal(models.SyncPushRequest{DeviceID: "pos-m", Events: []models.OutboxEvent{{ID: "ev-m1", EventType: "product_upsert", EntityID: "p-m1", Payload: payload}}})
	req := httptest.NewRequest(http.MethodPost, "/api/v1/sync/push", bytes.NewReader(body))
	req.Header.Set("Authorization", "Bearer secret-token")
	req.Header.Set("Content-Type", "application/json")
	rec = httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("push: %d %s", rec.Code, rec.Body.String())
	}
	var resp models.SyncPushResponse
	if err := json.Unmarshal(rec.Body.Bytes(), &resp); err != nil {
		t.Fatalf("decode push response: %v", err)
	}

	out := scrape(t, h, testMetricsToken).Body.String()
	for _, line := range []string{
		`baribiz_http_requests_total{method="GET",route="/health",code="200"} 2`,
		`baribiz_http_requests_total{method="GET",route="unmatched",code="404"} 1`,
		`baribiz_http_requests_total{method="POST",route="/api/v1/sync/push",code="200"} 1`,
		`baribiz_sync_events_total{outcome="accepted"} ` + strconv.Itoa(len(resp.AcceptedIDs)),
		`baribiz_sync_events_total{outcome="rejected"} ` + strconv.Itoa(len(resp.RejectedIDs)),
		`baribiz_sync_events_total{outcome="failed"} 0`,
		`baribiz_backup_last_success_timestamp_seconds{kind="daily"} 1767225600`,
	} {
		if !strings.Contains(out, line+"\n") {
			t.Errorf("missing %q in\n%s", line, out)
		}
	}
	// The raw path never becomes a label value.
	if strings.Contains(out, "/no/such/path") {
		t.Errorf("raw request path leaked into labels:\n%s", out)
	}
	// The JSON-file store has no pool and no WAL archiver: those families are absent, not zero.
	if strings.Contains(out, "baribiz_db_pool_") || strings.Contains(out, "baribiz_pg_wal_") {
		t.Errorf("local store must not render pool/archiver metrics:\n%s", out)
	}
}

func TestRouteLabel(t *testing.T) {
	for pattern, want := range map[string]string{
		"GET /{$}":                 "/",
		"GET /api/v1/shifts/{id}":  "/api/v1/shifts/{id}",
		"POST /api/v1/sync/push":   "/api/v1/sync/push",
		"/plain":                   "/plain",
		"DELETE /api/v1/sessions/": "/api/v1/sessions/",
	} {
		if got := routeLabel(pattern); got != want {
			t.Errorf("routeLabel(%q) = %q, want %q", pattern, got, want)
		}
	}
}
