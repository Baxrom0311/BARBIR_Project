package handlers

import (
	"encoding/json"
	"net/http"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func TestShopModulesGetPut(t *testing.T) {
	_, h := pullAPI(t)
	tok := "secret-token"

	if rec := devReq(h, http.MethodGet, "/api/v1/shop/modules", "", "d", nil, nil); rec.Code != 401 {
		t.Fatalf("no token: %d", rec.Code)
	}
	rec := devReq(h, http.MethodGet, "/api/v1/shop/modules", tok, "phone-1", nil, nil)
	var v models.ShopModulesView
	if rec.Code != 200 || json.Unmarshal(rec.Body.Bytes(), &v) != nil {
		t.Fatalf("get: %d %s", rec.Code, rec.Body)
	}
	if v.Configured || v.BusinessType != "grocery" || len(v.Effective) != 8 || len(v.Registry) != len(models.Modules) {
		t.Fatalf("never configured: %s", rec.Body)
	}

	for body, code := range map[string]int{
		`[]`: 400, `not json`: 400, `{"business_type":"bar"}`: 400,
		`{"business_type":"grocery","modules":{"teleport":true}}`: 400,
		// not built yet: cannot be switched on (switching it off is harmless)
		`{"business_type":"building","modules":{"wholesale":true}}`: 400,
	} {
		if rec := devReq(h, http.MethodPut, "/api/v1/shop/modules", tok, "phone-1", []byte(body), nil); rec.Code != code {
			t.Fatalf("%s: %d %s", body, rec.Code, rec.Body)
		}
	}
	if rec := devReq(h, http.MethodPut, "/api/v1/shop/modules", tok, "phone-1", []byte(`{"business_type":"grocery","x":"`+strings.Repeat("a", models.MaxBusinessModulesBytes)+`"}`), nil); rec.Code != 413 {
		t.Fatalf("too large: %d", rec.Code)
	}

	rec = devReq(h, http.MethodPut, "/api/v1/shop/modules", tok, "phone-1", []byte(`{"business_type":"clothing","modules":{"nasiya":false,"variants":false}}`), nil)
	if rec.Code != 200 || json.Unmarshal(rec.Body.Bytes(), &v) != nil {
		t.Fatalf("put: %d %s", rec.Code, rec.Body)
	}
	if !v.Configured || v.BusinessType != "clothing" || strings.Join(v.Effective, " ") != "exchange price_tags seasonal_discounts" || v.UpdatedAt == "" {
		t.Fatalf("put reply: %s", rec.Body)
	}
	// the kassas receive it through pull
	r := pull(t, h, tok, "kassa-1", "")
	if len(r.Events) != 1 || r.Events[0].EventType != "business_modules" {
		t.Fatalf("pull = %+v", r.Events)
	}
}
