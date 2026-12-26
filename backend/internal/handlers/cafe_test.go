package handlers

import (
	"encoding/json"
	"net/http"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func TestShopFeaturesGetPut(t *testing.T) {
	_, h := pullAPI(t)
	tok := "secret-token"

	if rec := devReq(h, http.MethodGet, "/api/v1/shop/features", "", "d", nil, nil); rec.Code != 401 {
		t.Fatalf("no token: %d", rec.Code)
	}
	rec := devReq(h, http.MethodGet, "/api/v1/shop/features", tok, "phone-1", nil, nil)
	if rec.Code != 200 {
		t.Fatalf("get: %d %s", rec.Code, rec.Body)
	}
	var f models.ShopFeatures
	if err := json.Unmarshal(rec.Body.Bytes(), &f); err != nil || string(f.Features) != `{}` {
		t.Fatalf("empty profile: %s %v", rec.Body, err)
	}

	for _, bad := range []string{`[]`, `{"business_type":"bar"}`, `not json`} {
		if rec := devReq(h, http.MethodPut, "/api/v1/shop/features", tok, "phone-1", []byte(bad), nil); rec.Code != 400 {
			t.Fatalf("%s: %d %s", bad, rec.Code, rec.Body)
		}
	}
	if rec := devReq(h, http.MethodPut, "/api/v1/shop/features", tok, "phone-1", []byte(`{"x":"`+strings.Repeat("a", models.MaxShopFeaturesBytes)+`"}`), nil); rec.Code != 413 {
		t.Fatalf("too large: %d", rec.Code)
	}

	rec = devReq(h, http.MethodPut, "/api/v1/shop/features", tok, "phone-1", []byte(`{"business_type":"fastfood","menu_grid":true}`), nil)
	if rec.Code != 200 {
		t.Fatalf("put: %d %s", rec.Code, rec.Body)
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &f); err != nil || models.BusinessType(f.Features) != "fastfood" || f.UpdatedAt == "" {
		t.Fatalf("put reply: %s %v", rec.Body, err)
	}
	// the kassas receive it through pull
	r := pull(t, h, tok, "kassa-1", "")
	if len(r.Events) != 1 || r.Events[0].EventType != "cafe_features" {
		t.Fatalf("pull = %+v", r.Events)
	}
}

func TestSyncPushCafeSale(t *testing.T) {
	_, h := pullAPI(t)
	tok := "secret-token"
	good := models.OutboxEvent{ID: "e1", EventType: "sale", EntityID: "s1", Payload: json.RawMessage(
		`{"id":"s1","total_uzs":10,"created_at":"2026-12-26T09:00:00Z","items":[],"cafe":{"id":"o1","sale_id":"s1","order_no":5,"order_type":"dine_in","service_charge_uzs":0,"lines":[]}}`)}
	bad := models.OutboxEvent{ID: "e2", EventType: "sale", EntityID: "s2", Payload: json.RawMessage(
		`{"id":"s2","total_uzs":10,"created_at":"2026-12-26T09:00:00Z","items":[],"cafe":{"id":"o2","order_no":5,"order_type":"waiter","lines":[]}}`)}
	plain := models.OutboxEvent{ID: "e3", EventType: "sale", EntityID: "s3", Payload: json.RawMessage(
		`{"id":"s3","total_uzs":10,"created_at":"2026-12-26T09:00:00Z","items":[]}`)}
	resp := pushEvents(t, h, tok, "kassa-1", good, bad, plain)
	if strings.Join(resp.AcceptedIDs, ",") != "e1,e3" || strings.Join(resp.RejectedIDs, ",") != "e2" {
		t.Fatalf("accepted=%v rejected=%v", resp.AcceptedIDs, resp.RejectedIDs)
	}
}
