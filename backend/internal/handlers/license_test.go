package handlers

import (
	"bytes"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/license"
)

func hx(s string) string { x := sha256.Sum256([]byte(s)); return hex.EncodeToString(x[:]) }

func licAPI(t *testing.T, adminToken string) (*API, http.Handler) {
	t.Helper()
	seed := make([]byte, 32)
	seed[1] = 9
	signer, err := license.NewSigner(base64.StdEncoding.EncodeToString(seed))
	if err != nil {
		t.Fatal(err)
	}
	svc, err := license.NewService("", signer, nil)
	if err != nil {
		t.Fatal(err)
	}
	a := &API{License: svc, LicenseAdminToken: adminToken, SyncToken: "x-sync-token-0123456789"}
	return a, a.Routes()
}

func post(h http.Handler, path, bearer string, body any) *httptest.ResponseRecorder {
	raw, _ := json.Marshal(body)
	req := httptest.NewRequest(http.MethodPost, path, bytes.NewReader(raw))
	req.RemoteAddr = "5.5.5.5:1234"
	if bearer != "" {
		req.Header.Set("Authorization", "Bearer "+bearer)
	}
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	return rec
}

func TestLicenseHTTPFlow(t *testing.T) {
	_, h := licAPI(t, "admin-token-0123456789-abcdefghij")
	fpr := map[string]string{"machine_guid": hx("g"), "bios": hx("b"), "disk": hx("d")}

	rec := post(h, "/api/v1/license/trial", "", map[string]any{"device_id": "dev1", "fingerprint": fpr})
	if rec.Code != 200 {
		t.Fatalf("trial: %d %s", rec.Code, rec.Body)
	}
	var res license.Result
	_ = json.Unmarshal(rec.Body.Bytes(), &res)
	if res.Status != "trial" || res.Token == "" || res.DaysLeft != 15 {
		t.Fatalf("trial result: %+v", res)
	}

	// admin creates a license
	if rec := post(h, "/api/v1/admin/licenses", "wrong", map[string]any{"days": 30}); rec.Code != 401 {
		t.Fatalf("admin without token: %d", rec.Code)
	}
	rec = post(h, "/api/v1/admin/licenses", "admin-token-0123456789-abcdefghij", map[string]any{"customer": "Test", "days": 30, "max_devices": 1})
	if rec.Code != 201 {
		t.Fatalf("create: %d %s", rec.Code, rec.Body)
	}
	var lic license.License
	_ = json.Unmarshal(rec.Body.Bytes(), &lic)

	rec = post(h, "/api/v1/license/activate", "", map[string]any{"key": lic.Key, "device_id": "dev1", "fingerprint": fpr})
	if rec.Code != 200 {
		t.Fatalf("activate: %d %s", rec.Code, rec.Body)
	}
	other := map[string]string{"machine_guid": hx("g2"), "bios": hx("b2"), "disk": hx("d2")}
	if rec := post(h, "/api/v1/license/activate", "", map[string]any{"key": lic.Key, "device_id": "dev2", "fingerprint": other}); rec.Code != 409 {
		t.Fatalf("second device must be 409, got %d", rec.Code)
	}
	if rec := post(h, "/api/v1/license/activate", "", map[string]any{"key": "BARI-AAAA-AAAA-AAAA-AAAA", "device_id": "dev1", "fingerprint": fpr}); rec.Code != 404 {
		t.Fatalf("bad key must be 404, got %d", rec.Code)
	}
	if rec := post(h, "/api/v1/license/trial", "", map[string]any{"device_id": "dev1", "fingerprint": map[string]string{"bios": hx("b")}}); rec.Code != 400 {
		t.Fatalf("weak fingerprint must be 400, got %d", rec.Code)
	}
}

func TestLicenseAdminDisabledWithoutToken(t *testing.T) {
	_, h := licAPI(t, "")
	if rec := post(h, "/api/v1/admin/licenses", "", map[string]any{"days": 30}); rec.Code != 503 {
		t.Fatalf("admin must be off without a token, got %d", rec.Code)
	}
}

func TestLicenseEndpointsRateLimited(t *testing.T) {
	_, h := licAPI(t, "")
	var last int
	for i := 0; i < 40; i++ {
		last = post(h, "/api/v1/license/activate", "", map[string]any{"key": "BARI-AAAA-AAAA-AAAA-AAAA", "fingerprint": map[string]string{"bios": hx("b"), "disk": hx("d")}}).Code
	}
	if last != 429 {
		t.Fatalf("expected 429 after burst, got %d", last)
	}
}

func TestLicenseNotConfigured(t *testing.T) {
	a := &API{SyncToken: "x-sync-token-0123456789"}
	if rec := post(a.Routes(), "/api/v1/license/trial", "", map[string]any{}); rec.Code != 503 {
		t.Fatalf("got %d", rec.Code)
	}
}

func TestSyncEnforcementRequiresValidLicenseToken(t *testing.T) {
	a, _ := licAPI(t, "admin-token-0123456789-abcdefghij")
	a.LicenseEnforceSync = true
	h := a.Routes()
	fpr := map[string]string{"machine_guid": hx("g"), "bios": hx("b"), "disk": hx("d")}

	own, _ := json.Marshal(fpr)
	pushFP := func(deviceID, token, fingerprint string) int {
		raw, _ := json.Marshal(map[string]any{"device_id": deviceID, "events": []any{}})
		req := httptest.NewRequest(http.MethodPost, "/api/v1/sync/push", bytes.NewReader(raw))
		req.Header.Set("Authorization", "Bearer "+a.SyncToken)
		req.Header.Set("X-Device-ID", deviceID)
		if token != "" {
			req.Header.Set("X-License-Token", token)
		}
		if fingerprint != "" {
			req.Header.Set("X-Device-Fingerprint", fingerprint)
		}
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, req)
		return rec.Code
	}
	push := func(deviceID, token string) int { return pushFP(deviceID, token, string(own)) }

	if code := push("pos-1", ""); code != http.StatusPaymentRequired {
		t.Fatalf("no token must be 402, got %d", code)
	}
	if code := push("pos-1", "garbage.token"); code != http.StatusPaymentRequired {
		t.Fatalf("garbage token must be 402, got %d", code)
	}
	rec := post(h, "/api/v1/license/trial", "", map[string]any{"device_id": "pos-1", "fingerprint": fpr})
	var res license.Result
	_ = json.Unmarshal(rec.Body.Bytes(), &res)
	if code := push("pos-1", res.Token); code != http.StatusOK {
		t.Fatalf("valid trial token must pass, got %d", code)
	}
	if code := push("pos-OTHER", res.Token); code != http.StatusPaymentRequired {
		t.Fatalf("token bound to another device must be 402, got %d", code)
	}
	// same device id, but the token now sits on another computer
	other, _ := json.Marshal(map[string]string{"machine_guid": hx("g2"), "bios": hx("b2"), "disk": hx("d2")})
	oneDiskChanged, _ := json.Marshal(map[string]string{"machine_guid": hx("g"), "bios": hx("b"), "disk": hx("new")})
	twoChanged, _ := json.Marshal(map[string]string{"machine_guid": hx("g"), "bios": hx("x"), "disk": hx("y")})
	for name, bad := range map[string]string{
		"other computer": string(other), "two parts changed": string(twoChanged), "missing": "",
		"malformed": "not-json", "oversized": `{"bios":"` + strings.Repeat("a", 2000) + `"}`,
	} {
		if code := pushFP("pos-1", res.Token, bad); code != http.StatusPaymentRequired {
			t.Fatalf("%s fingerprint must be 402, got %d", name, code)
		}
	}
	if code := pushFP("pos-1", res.Token, string(oneDiskChanged)); code != http.StatusOK {
		t.Fatalf("one replaced part must still pass, got %d", code)
	}
	if code := pushFP("mob-abc", res.Token, ""); code != http.StatusOK {
		t.Fatalf("phone needs no fingerprint, got %d", code)
	}
	if code := push("mob-abc", ""); code != http.StatusPaymentRequired {
		t.Fatalf("phone without the shop token must be 402, got %d", code)
	}
	if code := push("mob-abc", res.Token); code != http.StatusOK {
		t.Fatalf("phone carrying the shop token must pass, got %d", code)
	}
}

func TestSyncEnforcementRequiresDeviceHeader(t *testing.T) {
	a, _ := licAPI(t, "admin-token-0123456789-abcdefghij")
	a.LicenseEnforceSync = true
	h := a.Routes()
	fpr := map[string]string{"machine_guid": hx("g"), "bios": hx("b"), "disk": hx("d")}
	rec := post(h, "/api/v1/license/trial", "", map[string]any{"device_id": "pos-1", "fingerprint": fpr})
	var res license.Result
	_ = json.Unmarshal(rec.Body.Bytes(), &res)

	raw, _ := json.Marshal(map[string]any{"device_id": "pos-1", "events": []any{}})
	req := httptest.NewRequest(http.MethodPost, "/api/v1/sync/push", bytes.NewReader(raw))
	req.Header.Set("Authorization", "Bearer "+a.SyncToken)
	req.Header.Set("X-License-Token", res.Token) // no X-Device-ID
	out := httptest.NewRecorder()
	h.ServeHTTP(out, req)
	if out.Code != http.StatusPaymentRequired {
		t.Fatalf("missing X-Device-ID must be 402, got %d", out.Code)
	}
}

func TestClientIPTrustProxyUsesRightmost(t *testing.T) {
	r := httptest.NewRequest(http.MethodGet, "/", nil)
	r.RemoteAddr = "127.0.0.1:1"
	r.Header.Set("X-Forwarded-For", "6.6.6.6, 7.7.7.7")
	if got := (&API{LicenseTrustProxy: true}).clientIP(r); got != "7.7.7.7" {
		t.Fatalf("trusted proxy: want rightmost 7.7.7.7, got %s", got)
	}
	if got := (&API{}).clientIP(r); got != "127.0.0.1" {
		t.Fatalf("untrusted: header must be ignored, got %s", got)
	}
}

func TestAdminExtendRevokedIsForbidden(t *testing.T) {
	_, h := licAPI(t, "admin-token-0123456789-abcdefghij")
	admin := "admin-token-0123456789-abcdefghij"
	rec := post(h, "/api/v1/admin/licenses", admin, map[string]any{"customer": "c", "days": 30, "max_devices": 1})
	var lic license.License
	_ = json.Unmarshal(rec.Body.Bytes(), &lic)
	post(h, "/api/v1/admin/licenses/"+lic.Key+"/revoke", admin, map[string]any{})
	if rec := post(h, "/api/v1/admin/licenses/"+lic.Key+"/extend", admin, map[string]any{"days": 5}); rec.Code != http.StatusForbidden {
		t.Fatalf("extend revoked: want 403, got %d %s", rec.Code, rec.Body)
	}
}
