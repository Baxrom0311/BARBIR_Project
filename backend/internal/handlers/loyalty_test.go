package handlers

import (
	"encoding/json"
	"net/http"
	"net/url"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func loyaltyEvent(evID, id, kind, sale string, delta int64) models.OutboxEvent {
	return models.OutboxEvent{ID: evID, EventType: "loyalty_entry", EntityID: id, Payload: json.RawMessage(
		`{"id":"` + id + `","phone":"+998 90 123 45 67","delta":` + itoa64(delta) + `,"sale_id":"` + sale +
			`","kind":"` + kind + `","created_at":"2026-12-26T10:00:00Z"}`)}
}

func TestLoyaltyBalanceEndpointAndRelay(t *testing.T) {
	_, h := pullAPI(t)
	tok := "secret-token"
	resp := pushEvents(t, h, tok, "kassa-1",
		loyaltyEvent("e1", "l1", "earn", "s1", 5000),
		loyaltyEvent("e2", "l2", "spend", "s2", -4000),
		loyaltyEvent("e1-again", "l1", "earn", "s1", 5000),
		loyaltyEvent("bad", "l3", "earn", "s3", -1),
	)
	if len(resp.RejectedIDs) != 1 || resp.RejectedIDs[0] != "bad" {
		t.Fatalf("rejected = %v", resp.RejectedIDs)
	}
	// The other kassa pulls each ledger line once.
	n := 0
	for _, e := range pull(t, h, tok, "kassa-2", "?cursor=0").Events {
		if e.EventType == "loyalty_entry" {
			n++
		}
	}
	if n != 2 {
		t.Fatalf("relayed %d loyalty entries", n)
	}

	if rec := devReq(h, http.MethodGet, "/api/v1/loyalty/901234567", "", "phone", nil, nil); rec.Code != 401 {
		t.Fatalf("no token: %d", rec.Code)
	}
	if rec := devReq(h, http.MethodGet, "/api/v1/loyalty/12345", tok, "phone", nil, nil); rec.Code != 400 {
		t.Fatalf("bad phone: %d %s", rec.Code, rec.Body)
	}
	for _, p := range []string{"901234567", url.PathEscape("+998 90 123 45 67"), "%2B998901234567"} {
		rec := devReq(h, http.MethodGet, "/api/v1/loyalty/"+p, tok, "phone", nil, nil)
		if rec.Code != 200 {
			t.Fatalf("%s: %d %s", p, rec.Code, rec.Body)
		}
		var bal models.LoyaltyBalance
		if err := json.Unmarshal(rec.Body.Bytes(), &bal); err != nil {
			t.Fatal(err)
		}
		if bal.Phone != "+998 90 123 45 67" || bal.Balance != 1000 || len(bal.Entries) != 2 {
			t.Fatalf("%s: %+v", p, bal)
		}
	}
}
