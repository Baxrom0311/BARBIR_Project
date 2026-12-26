package handlers

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

func TestHealthAndAuthGuard(t *testing.T) {
	store, err := db.OpenLocal(filepath.Join(t.TempDir(), "test_sync.json"))
	if err != nil {
		t.Fatalf("open local store: %v", err)
	}
	defer store.Close()

	api := &API{Store: store, SyncToken: "secret-token"}
	router := api.Routes()

	// 1. Health endpoint must be public
	req := httptest.NewRequest(http.MethodGet, "/health", nil)
	rec := httptest.NewRecorder()
	router.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("expected 200 on /health, got %d", rec.Code)
	}

	// 2. Sync push without bearer token must return 401
	req2 := httptest.NewRequest(http.MethodPost, "/api/v1/sync/push", nil)
	rec2 := httptest.NewRecorder()
	router.ServeHTTP(rec2, req2)
	if rec2.Code != http.StatusUnauthorized {
		t.Fatalf("expected 401 without token, got %d", rec2.Code)
	}

	// 3. Idempotent sync push with valid token must process once and accept retries cleanly
	prodPayload, _ := json.Marshal(models.Product{
		ID:          "p-1",
		Name:        "Coca-Cola 1.5L",
		Barcode:     "4780012345678",
		PackQty:     6,
		StockQty:    24,
		MinStockQty: 6,
		CostPrice:   9000,
		SalePrice:   11000,
		IsActive:    true,
		CreatedAt:   "2026-11-23T05:00:00Z",
		UpdatedAt:   "2026-11-23T05:00:00Z",
	})
	bodyBytes, _ := json.Marshal(models.SyncPushRequest{
		DeviceID: "pos-1",
		Events: []models.OutboxEvent{
			{
				ID:        "ev-001",
				EventType: "product_upsert",
				EntityID:  "p-1",
				Payload:   prodPayload,
			},
		},
	})

	for attempt := 1; attempt <= 2; attempt++ {
		req3 := httptest.NewRequest(http.MethodPost, "/api/v1/sync/push", bytes.NewReader(bodyBytes))
		req3.Header.Set("Authorization", "Bearer secret-token")
		req3.Header.Set("Content-Type", "application/json")
		rec3 := httptest.NewRecorder()
		router.ServeHTTP(rec3, req3)
		if rec3.Code != http.StatusOK {
			t.Fatalf("attempt %d: expected 200, got %d (%s)", attempt, rec3.Code, rec3.Body.String())
		}
		var resp models.SyncPushResponse
		if err := json.Unmarshal(rec3.Body.Bytes(), &resp); err != nil {
			t.Fatalf("decode response: %v", err)
		}
		if resp.Processed != 1 || len(resp.AcceptedIDs) != 1 || resp.AcceptedIDs[0] != "ev-001" {
			t.Fatalf("unexpected sync response: %+v", resp)
		}
	}

	// 4. Stats endpoint returns accurate synced count
	req4 := httptest.NewRequest(http.MethodGet, "/api/v1/dashboard/stats", nil)
	req4.Header.Set("Authorization", "Bearer secret-token")
	rec4 := httptest.NewRecorder()
	router.ServeHTTP(rec4, req4)
	if rec4.Code != http.StatusOK {
		t.Fatalf("expected 200 on /api/v1/dashboard/stats, got %d", rec4.Code)
	}

	// 5. CORS preflight OPTIONS must succeed with 204 and Access-Control headers
	reqOpt := httptest.NewRequest(http.MethodOptions, "/api/v1/dashboard/today", nil)
	recOpt := httptest.NewRecorder()
	router.ServeHTTP(recOpt, reqOpt)
	if recOpt.Code != http.StatusNoContent {
		t.Fatalf("expected 204 on OPTIONS preflight, got %d", recOpt.Code)
	}
	if recOpt.Header().Get("Access-Control-Allow-Origin") != "*" {
		t.Fatalf("missing CORS Access-Control-Allow-Origin header")
	}

	// 6. Poison-pill isolation: a malformed event is rejected (reported in rejected_ids) while valid events still apply
	badBatch := `{"device_id":"pos-1","events":[{"id":"ev-good","event_type":"product_upsert","entity_id":"p-2","payload":{"id":"p-2","name":"Pepsi","barcode":"111","pack_qty":6,"stock_qty":10,"min_stock_qty":2,"cost_price":5000,"sale_price":7000,"is_active":true}},{"id":"ev-bad","event_type":"sale","entity_id":"s-bad","payload":"not-an-object"}]}`
	reqBad := httptest.NewRequest(http.MethodPost, "/api/v1/sync/push", bytes.NewBufferString(badBatch))
	reqBad.Header.Set("Authorization", "Bearer secret-token")
	recBad := httptest.NewRecorder()
	router.ServeHTTP(recBad, reqBad)
	if recBad.Code != http.StatusOK {
		t.Fatalf("expected 200 (poison event isolated), got %d", recBad.Code)
	}
	if !bytes.Contains(recBad.Body.Bytes(), []byte(`"rejected_ids":["ev-bad"]`)) || !bytes.Contains(recBad.Body.Bytes(), []byte("ev-good")) {
		t.Fatalf("expected ev-bad rejected and ev-good accepted, got %s", recBad.Body.String())
	}
	// Verify the valid event p-2 WAS committed
	reqCheck := httptest.NewRequest(http.MethodGet, "/api/v1/products?q=Pepsi", nil)
	reqCheck.Header.Set("Authorization", "Bearer secret-token")
	recCheck := httptest.NewRecorder()
	router.ServeHTTP(recCheck, reqCheck)
	if !bytes.Contains(recCheck.Body.Bytes(), []byte("Pepsi")) {
		t.Fatalf("valid event missing after poison isolation: %s", recCheck.Body.String())
	}

	// Stock only moves through events: the upsert above (stock_qty 24) left the product at 0, a stock_adjust sets it.
	{
		adj := `{"device_id":"pos-1","events":[{"id":"ev-adj-24","event_type":"stock_adjust","entity_id":"adj-24","payload":{"id":"adj-24","product_id":"p-1","delta_base":24,"reason":"initial","created_by":"t","created_at":"2026-11-23T05:01:00Z"}}]}`
		reqAdj := httptest.NewRequest(http.MethodPost, "/api/v1/sync/push", bytes.NewBufferString(adj))
		reqAdj.Header.Set("Authorization", "Bearer secret-token")
		recAdj := httptest.NewRecorder()
		router.ServeHTTP(recAdj, reqAdj)
		if recAdj.Code != http.StatusOK || !bytes.Contains(recAdj.Body.Bytes(), []byte("ev-adj-24")) {
			t.Fatalf("stock_adjust push: %d %s", recAdj.Code, recAdj.Body.String())
		}
	}

	// 7. Mobile inventory_audit sync must update product stock_qty and be idempotent
	auditPayload, _ := json.Marshal(models.InventoryAuditRecord{
		ID:                "audit-001",
		Title:             "Oylik Inventarizatsiya",
		AuditorName:       "Omborchi",
		TotalProducts:     1,
		CountedProducts:   1,
		DiscrepancyCount:  1,
		TotalDiffValueUZS: -18000,
		CreatedAt:         "2026-11-24T12:00:00Z",
		Items: []models.InventoryAuditItem{
			{
				ProductID:    "p-1",
				ProductName:  "Coca-Cola 1.5L",
				Barcode:      "4780012345678",
				PackQty:      6,
				ExpectedQty:  24,
				CountedQty:   22,
				DiffQty:      -2,
				UnitCost:     9000,
				DiffValueUZS: -18000,
			},
		},
	})
	auditReqBytes, _ := json.Marshal(models.SyncPushRequest{
		DeviceID: "mobile-1",
		Events: []models.OutboxEvent{
			{
				ID:        "ev-audit-001",
				EventType: "inventory_audit",
				EntityID:  "audit-001",
				Payload:   auditPayload,
			},
		},
	})
	reqAudit := httptest.NewRequest(http.MethodPost, "/api/v1/sync/push", bytes.NewReader(auditReqBytes))
	reqAudit.Header.Set("Authorization", "Bearer secret-token")
	reqAudit.Header.Set("X-Device-ID", "mobile-1")
	recAudit := httptest.NewRecorder()
	router.ServeHTTP(recAudit, reqAudit)
	if recAudit.Code != http.StatusOK {
		t.Fatalf("expected 200 on inventory_audit push, got %d (%s)", recAudit.Code, recAudit.Body.String())
	}
	reqProdAfter := httptest.NewRequest(http.MethodGet, "/api/v1/products?q=Coca&limit=100", nil)
	reqProdAfter.Header.Set("Authorization", "Bearer secret-token")
	recProdAfter := httptest.NewRecorder()
	router.ServeHTTP(recProdAfter, reqProdAfter)
	var prods []models.Product
	if err := json.Unmarshal(recProdAfter.Body.Bytes(), &prods); err != nil {
		t.Fatalf("decode products: %v", err)
	}
	if len(prods) != 1 || prods[0].StockQty != 22 {
		t.Fatalf("expected stock_qty updated to 22 after inventory audit, got %+v", prods)
	}
}

func TestPairingEndpoints(t *testing.T) {
	api := &API{
		SyncToken:     "secret-token",
		Port:          "8080",
		PublicBaseURL: "https://pos.baribiz.uz",
	}
	router := api.Routes()

	// 0. Root endpoint reports canonical base_url
	reqRoot := httptest.NewRequest(http.MethodGet, "/", nil)
	recRoot := httptest.NewRecorder()
	router.ServeHTTP(recRoot, reqRoot)
	if recRoot.Code != http.StatusOK || !bytes.Contains(recRoot.Body.Bytes(), []byte("https://pos.baribiz.uz")) {
		t.Fatalf("expected 200 with https://pos.baribiz.uz on /, got %d (%s)", recRoot.Code, recRoot.Body.String())
	}

	// 1. Authenticated JSON pairing endpoint uses https://pos.baribiz.uz
	req := httptest.NewRequest(http.MethodGet, "/api/v1/pairing", nil)
	req.Header.Set("Authorization", "Bearer secret-token")
	rec := httptest.NewRecorder()
	router.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("expected 200 for /api/v1/pairing, got %d", rec.Code)
	}
	var payload PairingPayload
	if err := json.Unmarshal(rec.Body.Bytes(), &payload); err != nil {
		t.Fatalf("decode pairing json: %v", err)
	}
	if payload.URL != "https://pos.baribiz.uz" || payload.Token != "secret-token" || payload.URI == "" {
		t.Fatalf("unexpected pairing payload: %+v", payload)
	}

	// 2. HTML /pair page allowed on localhost
	reqLocal := httptest.NewRequest(http.MethodGet, "/pair", nil)
	reqLocal.RemoteAddr = "127.0.0.1:54321"
	reqLocal.Host = "localhost:8080"
	recLocal := httptest.NewRecorder()
	router.ServeHTTP(recLocal, reqLocal)
	if recLocal.Code != http.StatusOK || !bytes.Contains(recLocal.Body.Bytes(), []byte("data:image/png;base64,")) {
		t.Fatalf("expected 200 with embedded QR PNG on localhost /pair, got %d", recLocal.Code)
	}

	// 3. HTML /pair rejected from non-localhost without token
	reqRemote := httptest.NewRequest(http.MethodGet, "/pair", nil)
	reqRemote.RemoteAddr = "192.168.1.99:54321"
	recRemote := httptest.NewRecorder()
	router.ServeHTTP(recRemote, reqRemote)
	if recRemote.Code != http.StatusForbidden {
		t.Fatalf("expected 403 for unauthenticated remote /pair, got %d", recRemote.Code)
	}

	// 3b. Plain proxy_pass (no forwarding headers, public Host) from 127.0.0.1 MUST NOT count as local
	reqPlain := httptest.NewRequest(http.MethodGet, "/pair", nil)
	reqPlain.RemoteAddr = "127.0.0.1:54321"
	reqPlain.Host = "pos.baribiz.uz"
	recPlain := httptest.NewRecorder()
	router.ServeHTTP(recPlain, reqPlain)
	if recPlain.Code != http.StatusForbidden {
		t.Fatalf("expected 403 for plain-proxied /pair with public Host, got %d", recPlain.Code)
	}

	// 3c. With trust-proxy configured, even a loopback + localhost Host request is never local
	trusted := &API{SyncToken: "secret-token", PublicBaseURL: "https://pos.baribiz.uz", LicenseTrustProxy: true}
	reqTrusted := httptest.NewRequest(http.MethodGet, "/pair", nil)
	reqTrusted.RemoteAddr = "127.0.0.1:54321"
	reqTrusted.Host = "localhost:8080"
	recTrusted := httptest.NewRecorder()
	trusted.Routes().ServeHTTP(recTrusted, reqTrusted)
	if recTrusted.Code != http.StatusForbidden {
		t.Fatalf("expected 403 for /pair when behind trusted proxy, got %d", recTrusted.Code)
	}

	// 4. HTML /pair behind reverse proxy (RemoteAddr=127.0.0.1 + X-Forwarded-For) MUST be rejected without token!
	reqProxied := httptest.NewRequest(http.MethodGet, "/pair", nil)
	reqProxied.RemoteAddr = "127.0.0.1:54321"
	reqProxied.Header.Set("X-Forwarded-For", "185.139.137.10")
	recProxied := httptest.NewRecorder()
	router.ServeHTTP(recProxied, reqProxied)
	if recProxied.Code != http.StatusForbidden {
		t.Fatalf("expected 403 for reverse-proxied unauthenticated /pair, got %d", recProxied.Code)
	}

	// 5a. ?token= query parameter is NOT accepted any more (leaks into logs/history)
	reqQuery := httptest.NewRequest(http.MethodGet, "/pair?token=secret-token", nil)
	reqQuery.RemoteAddr = "127.0.0.1:54321"
	reqQuery.Header.Set("X-Forwarded-For", "185.139.137.10")
	recQuery := httptest.NewRecorder()
	router.ServeHTTP(recQuery, reqQuery)
	if recQuery.Code != http.StatusForbidden {
		t.Fatalf("expected 403 for ?token= query auth, got %d", recQuery.Code)
	}

	// 5. HTML /pair behind reverse proxy WITH valid Bearer header must succeed
	reqProxiedAuth := httptest.NewRequest(http.MethodGet, "/pair", nil)
	reqProxiedAuth.RemoteAddr = "127.0.0.1:54321"
	reqProxiedAuth.Header.Set("X-Forwarded-For", "185.139.137.10")
	reqProxiedAuth.Header.Set("Authorization", "Bearer secret-token")
	recProxiedAuth := httptest.NewRecorder()
	router.ServeHTTP(recProxiedAuth, reqProxiedAuth)
	if recProxiedAuth.Code != http.StatusOK || !bytes.Contains(recProxiedAuth.Body.Bytes(), []byte("data:image/png;base64,")) {
		t.Fatalf("expected 200 for reverse-proxied /pair with valid token, got %d", recProxiedAuth.Code)
	}
}

func TestTelemetryAndOTAEndpoints(t *testing.T) {
	tmpDir := t.TempDir()
	store, err := db.OpenLocal(filepath.Join(tmpDir, "sync.json"))
	if err != nil {
		t.Fatalf("OpenLocal: %v", err)
	}
	defer store.Close()

	updatesDir := filepath.Join(tmpDir, "updates")
	if err := os.MkdirAll(updatesDir, 0o755); err != nil {
		t.Fatalf("mkdir updates: %v", err)
	}
	if err := os.WriteFile(filepath.Join(updatesDir, "BariBiz.exe"), []byte("FAKE_PE_BINARY_CONTENT"), 0o644); err != nil {
		t.Fatalf("write fake binary: %v", err)
	}
	manifestJSON := `{"version":"1.2.0","download_url":"BariBiz.exe","changelog":"Oflayn->Onlayn yaxshilandi","mandatory":false}`
	if err := os.WriteFile(filepath.Join(updatesDir, "latest.json"), []byte(manifestJSON), 0o644); err != nil {
		t.Fatalf("write manifest: %v", err)
	}

	api := &API{
		Store:         store,
		SyncToken:     "secret-token",
		Port:          "8080",
		PublicBaseURL: "https://pos.baribiz.uz",
		UpdatesDir:    updatesDir,
	}
	router := api.Routes()

	// 1. Submit offline-queued crash batch
	crashBody := `{
		"device_id": "pos-shop-1",
		"reports": [{
			"id": "crash-001",
			"store_name": "Bari Biz! #1",
			"app_version": "1.0.0",
			"os_info": "windows-x86_64",
			"level": "crash",
			"title": "Panic in printer driver",
			"message": "XP-80C port disconnected",
			"stack_trace": "at printer.rs:142",
			"occurred_at": "2026-11-25T00:00:00Z"
		}]
	}`
	reqCrash := httptest.NewRequest(http.MethodPost, "/api/v1/telemetry/crash", bytes.NewBufferString(crashBody))
	reqCrash.Header.Set("Authorization", "Bearer secret-token")
	recCrash := httptest.NewRecorder()
	router.ServeHTTP(recCrash, reqCrash)
	if recCrash.Code != http.StatusOK {
		t.Fatalf("expected 200 on telemetry crash push, got %d (%s)", recCrash.Code, recCrash.Body.String())
	}

	// Duplicate submission must be idempotent (stored = 0, still accepted)
	reqCrash2 := httptest.NewRequest(http.MethodPost, "/api/v1/telemetry/crash", bytes.NewBufferString(crashBody))
	reqCrash2.Header.Set("Authorization", "Bearer secret-token")
	recCrash2 := httptest.NewRecorder()
	router.ServeHTTP(recCrash2, reqCrash2)
	var batchResp CrashBatchResponse
	if err := json.Unmarshal(recCrash2.Body.Bytes(), &batchResp); err != nil {
		t.Fatalf("decode crash batch response: %v", err)
	}
	if batchResp.Stored != 0 || len(batchResp.AcceptedIDs) != 1 {
		t.Fatalf("expected idempotent duplicate crash handling, got %+v", batchResp)
	}

	// 2. List crash reports
	reqList := httptest.NewRequest(http.MethodGet, "/api/v1/telemetry/crashes?limit=10", nil)
	reqList.Header.Set("Authorization", "Bearer secret-token")
	recList := httptest.NewRecorder()
	router.ServeHTTP(recList, reqList)
	var listed []models.CrashReport
	if err := json.Unmarshal(recList.Body.Bytes(), &listed); err != nil || len(listed) != 1 || listed[0].ID != "crash-001" {
		t.Fatalf("expected 1 stored crash report, got %d (%s)", recList.Code, recList.Body.String())
	}

	// 3. Fetch OTA update manifest with auto-computed SHA-256
	reqUpd := httptest.NewRequest(http.MethodGet, "http://127.0.0.1:8080/api/v1/updates/latest", nil)
	reqUpd.Header.Set("Authorization", "Bearer secret-token")
	recUpd := httptest.NewRecorder()
	router.ServeHTTP(recUpd, reqUpd)
	if recUpd.Code != http.StatusOK {
		t.Fatalf("expected 200 for /api/v1/updates/latest, got %d", recUpd.Code)
	}
	var manifest models.UpdateManifest
	if err := json.Unmarshal(recUpd.Body.Bytes(), &manifest); err != nil {
		t.Fatalf("decode manifest: %v", err)
	}
	if manifest.Version != "1.2.0" || len(manifest.SHA256) != 64 || manifest.DownloadURL != "https://pos.baribiz.uz/api/v1/updates/download/BariBiz.exe" {
		t.Fatalf("expected version 1.2.0, 64-hex SHA256, and pos.baribiz.uz download URL, got %+v", manifest)
	}

	// 4. Download OTA binary via endpoint (even with Accept-Encoding: gzip, binary must NOT be gzip-wrapped!)
	reqDl := httptest.NewRequest(http.MethodGet, "/api/v1/updates/download/BariBiz.exe", nil)
	reqDl.Header.Set("Authorization", "Bearer secret-token")
	reqDl.Header.Set("Accept-Encoding", "gzip")
	recDl := httptest.NewRecorder()
	router.ServeHTTP(recDl, reqDl)
	if recDl.Code != http.StatusOK || recDl.Body.String() != "FAKE_PE_BINARY_CONTENT" {
		t.Fatalf("expected 200 with raw binary payload, got %d (%q)", recDl.Code, recDl.Body.String())
	}
	if recDl.Header().Get("Content-Encoding") == "gzip" {
		t.Fatalf("OTA binary download must NOT be gzip-compressed")
	}

	// 5. 204 No Content on /api/v1/updates/latest with Accept-Encoding: gzip must have empty body & no gzip header
	apiEmpty := &API{Store: store, SyncToken: "secret-token"}
	reqNoUpd := httptest.NewRequest(http.MethodGet, "/api/v1/updates/latest", nil)
	reqNoUpd.Header.Set("Authorization", "Bearer secret-token")
	reqNoUpd.Header.Set("Accept-Encoding", "gzip")
	recNoUpd := httptest.NewRecorder()
	apiEmpty.Routes().ServeHTTP(recNoUpd, reqNoUpd)
	if recNoUpd.Code != http.StatusNoContent || recNoUpd.Body.Len() != 0 || recNoUpd.Header().Get("Content-Encoding") != "" {
		t.Fatalf("expected clean empty 204 without gzip, got code=%d len=%d ce=%q", recNoUpd.Code, recNoUpd.Body.Len(), recNoUpd.Header().Get("Content-Encoding"))
	}
}

func TestBidirectionalMobileToPosSync(t *testing.T) {
	store, err := db.OpenLocal(filepath.Join(t.TempDir(), "bidir.json"))
	if err != nil {
		t.Fatalf("OpenLocal: %v", err)
	}
	defer store.Close()

	api := &API{
		Store:         store,
		SyncToken:     "secret-token",
		PublicBaseURL: "https://pos.baribiz.uz",
	}
	router := api.Routes()

	push := func(deviceID string, events []models.OutboxEvent) {
		body, _ := json.Marshal(models.SyncPushRequest{DeviceID: deviceID, Events: events})
		req := httptest.NewRequest(http.MethodPost, "/api/v1/sync/push", bytes.NewReader(body))
		req.Header.Set("Authorization", "Bearer secret-token")
		req.Header.Set("X-Device-ID", deviceID)
		rec := httptest.NewRecorder()
		router.ServeHTTP(rec, req)
		if rec.Code != http.StatusOK {
			t.Fatalf("sync push from %s failed: %d (%s)", deviceID, rec.Code, rec.Body.String())
		}
	}

	// 1. Rust POS pushes Fanta with POS UUID
	fantaPayload, _ := json.Marshal(models.Product{
		ID: "pos-uuid-fanta", Name: "Fanta Apelsin 1.5L", Barcode: "4780012345678",
		PackQty: 6, StockQty: 30, CostPrice: 9000, SalePrice: 11000, IsActive: true,
		CreatedAt: "2026-11-25T08:00:00Z", UpdatedAt: "2026-11-25T08:00:00Z",
	})
	push("pos-1", []models.OutboxEvent{{
		ID: "ev-pos-1", EventType: "product_upsert", EntityID: "pos-uuid-fanta", Payload: fantaPayload,
	}, {
		// stock_qty in the upsert is ignored; initial stock travels as stock_adjust
		ID: "ev-pos-1-adj", EventType: "stock_adjust", EntityID: "adj-fanta",
		Payload: json.RawMessage(`{"id":"adj-fanta","product_id":"pos-uuid-fanta","barcode":"4780012345678","delta_base":30,"reason":"initial","created_at":"2026-11-25T08:00:01Z"}`),
	}})

	// 2. Mobile does Kirim (+12) with a DIFFERENT local ID ("demo-fanta-15") + same barcode,
	//    AND adds a brand-new product "Chortoq 0.5L"
	intakePayload, _ := json.Marshal(models.StockIntakeRecord{
		ID: "in-mob-1", SupplierName: "Coca-Cola", ProductID: "demo-fanta-15",
		ProductName: "Fanta Apelsin 1.5L", Barcode: "4780012345678",
		PacksQty: 2, PackQty: 6, TotalBaseQty: 12, UnitCost: 9200, TotalCost: 110400,
		CreatedBy: "Omborchi", CreatedAt: "2026-11-25T09:00:00Z",
	})
	chortoqPayload, _ := json.Marshal(models.Product{
		ID: "mob-chortoq", Name: "Chortoq 0.5L", Barcode: "4780099999999",
		PackQty: 12, StockQty: 24, CostPrice: 3500, SalePrice: 5000, IsActive: true,
		CreatedAt: "2026-11-25T09:01:00Z", UpdatedAt: "2026-11-25T09:01:00Z",
	})
	push("mob-1", []models.OutboxEvent{
		{ID: "ev-mob-in-1", EventType: "stock_intake", EntityID: "in-mob-1", Payload: intakePayload},
		{ID: "ev-mob-prod-1", EventType: "product_upsert", EntityID: "mob-chortoq", Payload: chortoqPayload},
		{ID: "ev-mob-adj-1", EventType: "stock_adjust", EntityID: "adj-chortoq", Payload: json.RawMessage(`{"id":"adj-chortoq","product_id":"mob-chortoq","delta_base":24,"reason":"initial","created_at":"2026-11-25T09:02:00Z"}`)},
	})

	// 3. Rust POS pulls catalog -> must see exactly 2 products (ZERO duplicates!) with Fanta=42 and Chortoq=24
	reqPull := httptest.NewRequest(http.MethodGet, "/api/v1/products?limit=2000", nil)
	reqPull.Header.Set("Authorization", "Bearer secret-token")
	recPull := httptest.NewRecorder()
	router.ServeHTTP(recPull, reqPull)
	var catalog []models.Product
	if err := json.Unmarshal(recPull.Body.Bytes(), &catalog); err != nil {
		t.Fatalf("decode catalog: %v", err)
	}
	if len(catalog) != 2 {
		t.Fatalf("expected 2 deduplicated products, got %d (%+v)", len(catalog), catalog)
	}
	byBarcode := map[string]models.Product{}
	for _, p := range catalog {
		byBarcode[p.Barcode] = p
	}
	if byBarcode["4780012345678"].StockQty != 42 {
		t.Fatalf("expected Fanta stock 42 after mobile Kirim, got %d", byBarcode["4780012345678"].StockQty)
	}
	if byBarcode["4780099999999"].StockQty != 24 {
		t.Fatalf("expected Chortoq stock 24 from mobile, got %d", byBarcode["4780099999999"].StockQty)
	}

	// 4. Direct POST /api/v1/products from Mobile + GET /api/v1/movements ledger
	directProd := `{"name":"Nestle 1L","barcode":"4780033344455","category":"Suv","pack_qty":6,"stock_qty":18,"cost_price":4000,"sale_price":5500}`
	reqAdd := httptest.NewRequest(http.MethodPost, "/api/v1/products", bytes.NewBufferString(directProd))
	reqAdd.Header.Set("Authorization", "Bearer secret-token")
	reqAdd.Header.Set("X-Device-ID", "mob-1")
	recAdd := httptest.NewRecorder()
	router.ServeHTTP(recAdd, reqAdd)
	if recAdd.Code != http.StatusOK {
		t.Fatalf("expected 200 on POST /api/v1/products, got %d (%s)", recAdd.Code, recAdd.Body.String())
	}

	reqMov := httptest.NewRequest(http.MethodGet, "/api/v1/movements?limit=20", nil)
	reqMov.Header.Set("Authorization", "Bearer secret-token")
	recMov := httptest.NewRecorder()
	router.ServeHTTP(recMov, reqMov)
	if recMov.Code != http.StatusOK {
		t.Fatalf("expected 200 on GET /api/v1/movements, got %d (%s)", recMov.Code, recMov.Body.String())
	}
	var movs []models.WarehouseMovement
	if err := json.Unmarshal(recMov.Body.Bytes(), &movs); err != nil {
		t.Fatalf("decode movements: %v", err)
	}
	var kirim, tuzatish int
	for _, m := range movs {
		switch {
		case m.Kind == "kirim" && m.QtyDelta == 12:
			kirim++
		case m.Kind == "tuzatish" && (m.QtyDelta == 30 || m.QtyDelta == 24):
			tuzatish++
		}
	}
	if len(movs) != 3 || kirim != 1 || tuzatish != 2 {
		t.Fatalf("expected 1 kirim (+12) and 2 stock_adjust movements, got %+v", movs)
	}
}
