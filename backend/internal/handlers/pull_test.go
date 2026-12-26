package handlers

import (
	"bytes"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

func pullAPI(t *testing.T) (*API, http.Handler) {
	t.Helper()
	store, err := db.OpenLocal(filepath.Join(t.TempDir(), "pull.json"))
	if err != nil {
		t.Fatal(err)
	}
	a := &API{Store: store, SyncToken: "secret-token"}
	return a, a.Routes()
}

func devReq(h http.Handler, method, path, token, device string, body []byte, hdr map[string]string) *httptest.ResponseRecorder {
	req := httptest.NewRequest(method, path, bytes.NewReader(body))
	req.RemoteAddr = "5.5.5.5:1234"
	if token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}
	if device != "" {
		req.Header.Set("X-Device-ID", device)
	}
	for k, v := range hdr {
		req.Header.Set(k, v)
	}
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	return rec
}

func pushEvents(t *testing.T, h http.Handler, token, device string, evs ...models.OutboxEvent) models.SyncPushResponse {
	t.Helper()
	body, _ := json.Marshal(models.SyncPushRequest{DeviceID: device, Events: evs})
	rec := devReq(h, http.MethodPost, "/api/v1/sync/push", token, device, body, nil)
	if rec.Code != 200 {
		t.Fatalf("push: %d %s", rec.Code, rec.Body)
	}
	var resp models.SyncPushResponse
	_ = json.Unmarshal(rec.Body.Bytes(), &resp)
	return resp
}

func pull(t *testing.T, h http.Handler, token, device, query string) models.PullResponse {
	t.Helper()
	rec := devReq(h, http.MethodGet, "/api/v1/sync/pull"+query, token, device, nil, nil)
	if rec.Code != 200 {
		t.Fatalf("pull: %d %s", rec.Code, rec.Body)
	}
	var resp models.PullResponse
	if err := json.Unmarshal(rec.Body.Bytes(), &resp); err != nil {
		t.Fatal(err)
	}
	if resp.Events == nil {
		t.Fatalf("events must be [] not null: %s", rec.Body)
	}
	return resp
}

func debtEv(id string) models.OutboxEvent {
	return models.OutboxEvent{ID: id, EventType: "customer_debt_tx", EntityID: "c-" + id, Payload: json.RawMessage(`{"amount": 5, "x":{"b":1,"a":2}}`), CreatedAt: "2026-12-01T00:00:00Z"}
}

func TestPullOrderingOwnDeviceExclusionAndCursor(t *testing.T) {
	_, h := pullAPI(t)
	tok := "secret-token"
	pushEvents(t, h, tok, "kassa-a", debtEv("e1"), debtEv("e2"))
	pushEvents(t, h, tok, "kassa-b", debtEv("e3"))
	pushEvents(t, h, tok, "kassa-a", debtEv("e4"), debtEv("e5"), debtEv("e6"))

	// Bootstrap from cursor 0 (default): kassa-b sees every event of kassa-a in order, never its own.
	r := pull(t, h, tok, "kassa-b", "")
	ids := ""
	for _, e := range r.Events {
		ids += e.EventID + ","
		if e.DeviceID != "kassa-a" {
			t.Fatalf("echo of own/other device: %+v", e)
		}
	}
	if ids != "e1,e2,e4,e5,e6," || r.More {
		t.Fatalf("ids=%s more=%v", ids, r.More)
	}
	for i := 1; i < len(r.Events); i++ {
		if r.Events[i].Seq <= r.Events[i-1].Seq {
			t.Fatalf("not ordered by seq: %+v", r.Events)
		}
	}
	if r.NextCursor != r.Events[len(r.Events)-1].Seq {
		t.Fatalf("next_cursor %d", r.NextCursor)
	}
	// payload comes back as raw JSON object, all other fields filled
	var pl map[string]any
	if err := json.Unmarshal(r.Events[0].Payload, &pl); err != nil || pl["amount"] != float64(5) {
		t.Fatalf("payload: %s %v", r.Events[0].Payload, err)
	}
	if r.Events[0].EntityID != "c-e1" || r.Events[0].EventType != "customer_debt_tx" || r.Events[0].CreatedAt != "2026-12-01T00:00:00Z" {
		t.Fatalf("event fields: %+v", r.Events[0])
	}

	// Paging: limit 2 -> more=true, cursor chains to the end.
	p1 := pull(t, h, tok, "kassa-b", "?limit=2")
	if len(p1.Events) != 2 || !p1.More || p1.Events[1].EventID != "e2" {
		t.Fatalf("page1: %+v", p1)
	}
	p2 := pull(t, h, tok, "kassa-b", fmt.Sprintf("?limit=2&cursor=%d", p1.NextCursor))
	if len(p2.Events) != 2 || !p2.More || p2.Events[0].EventID != "e4" {
		t.Fatalf("page2: %+v", p2)
	}
	p3 := pull(t, h, tok, "kassa-b", fmt.Sprintf("?limit=2&cursor=%d", p2.NextCursor))
	if len(p3.Events) != 1 || p3.More || p3.Events[0].EventID != "e6" {
		t.Fatalf("page3: %+v", p3)
	}
	// Empty result keeps the input cursor.
	p4 := pull(t, h, tok, "kassa-b", fmt.Sprintf("?cursor=%d", p3.NextCursor))
	if len(p4.Events) != 0 || p4.More || p4.NextCursor != p3.NextCursor {
		t.Fatalf("empty: %+v", p4)
	}
	// kassa-a only sees kassa-b's event.
	if ra := pull(t, h, tok, "kassa-a", ""); len(ra.Events) != 1 || ra.Events[0].EventID != "e3" {
		t.Fatalf("kassa-a: %+v", ra)
	}
	// limit above 500 is clamped, garbage rejected.
	_ = pull(t, h, tok, "kassa-b", "?limit=99999")
	for _, q := range []string{"?cursor=abc", "?cursor=-1", "?limit=x"} {
		if rec := devReq(h, http.MethodGet, "/api/v1/sync/pull"+q, tok, "kassa-b", nil, nil); rec.Code != 400 {
			t.Fatalf("%s: %d", q, rec.Code)
		}
	}
}

func TestPullAuthAndDeviceRequired(t *testing.T) {
	_, h := pullAPI(t)
	if rec := devReq(h, http.MethodGet, "/api/v1/sync/pull", "", "d", nil, nil); rec.Code != 401 {
		t.Fatalf("no token: %d", rec.Code)
	}
	if rec := devReq(h, http.MethodGet, "/api/v1/sync/pull", "secret-token", "", nil, nil); rec.Code != 400 {
		t.Fatalf("no device id: %d", rec.Code)
	}
}

func TestPullNoEchoForDuplicatesAndRejectedNotLogged(t *testing.T) {
	_, h := pullAPI(t)
	tok := "secret-token"
	sale := models.OutboxEvent{ID: "s1", EventType: "sale", EntityID: "sale-1", CreatedAt: "2026-12-01T00:00:00Z",
		Payload: json.RawMessage(`{"id":"sale-1","total_uzs":10,"created_at":"2026-12-01T00:00:00Z","items":[]}`)}
	bad := models.OutboxEvent{ID: "bad", EventType: "sale", EntityID: "x", Payload: json.RawMessage(`"not an object"`)}
	unknown := models.OutboxEvent{ID: "unk", EventType: "mystery", EntityID: "x", Payload: json.RawMessage(`{}`)}
	resp := pushEvents(t, h, tok, "kassa-a", sale, bad, unknown, debtEv("d1"))
	// The unknown type is accepted and relayed (forward compatibility); only the malformed sale is rejected.
	if len(resp.AcceptedIDs) != 3 || len(resp.RejectedIDs) != 1 || resp.RejectedIDs[0] != "bad" {
		t.Fatalf("accepted=%v rejected=%v", resp.AcceptedIDs, resp.RejectedIDs)
	}
	// Re-push of the same event ids, and the same sale under a NEW event id.
	dup := sale
	dup.ID = "s1-again"
	resp = pushEvents(t, h, tok, "kassa-a", sale, debtEv("d1"), dup)
	if len(resp.AcceptedIDs) != 3 {
		t.Fatalf("retry must still be accepted: %v", resp.AcceptedIDs)
	}
	r := pull(t, h, tok, "kassa-b", "")
	got := ""
	for _, e := range r.Events {
		got += e.EventID + ","
	}
	if got != "s1,unk,d1," {
		t.Fatalf("log must hold exactly the first accepted occurrences: %s", got)
	}
}

func TestDeviceRegistryAndCap(t *testing.T) {
	_, h := pullAPI(t)
	tok := "secret-token"
	rec := devReq(h, http.MethodGet, "/api/v1/sync/pull", tok, "kassa-1", nil, map[string]string{"X-Kassa-No": "2", "X-App-Version": "1.4.0"})
	if rec.Code != 200 {
		t.Fatal(rec.Code, rec.Body)
	}
	// garbage optional headers are ignored; known values survive
	devReq(h, http.MethodGet, "/api/v1/sync/pull", tok, "kassa-1", nil, map[string]string{"X-Kassa-No": "zzz", "X-App-Version": "\x01bad"})
	// push registers too (id taken from the body when the header is missing)
	body, _ := json.Marshal(models.SyncPushRequest{DeviceID: "kassa-2", Events: nil})
	if rec := devReq(h, http.MethodPost, "/api/v1/sync/push", tok, "", body, nil); rec.Code != 200 {
		t.Fatal(rec.Code)
	}

	rec = devReq(h, http.MethodGet, "/api/v1/devices", tok, "", nil, nil)
	var out struct {
		Devices []models.Device `json:"devices"`
	}
	if rec.Code != 200 || json.Unmarshal(rec.Body.Bytes(), &out) != nil || len(out.Devices) != 2 {
		t.Fatalf("devices: %d %s", rec.Code, rec.Body)
	}
	d := out.Devices[0]
	if d.DeviceID != "kassa-1" || d.KassaNo != 2 || d.AppVersion != "1.4.0" || d.FirstSeen == "" || d.LastSeen == "" {
		t.Fatalf("device: %+v", d)
	}
	if out.Devices[1].DeviceID != "kassa-2" || out.Devices[1].KassaNo != 0 {
		t.Fatalf("device2: %+v", out.Devices[1])
	}
	if rec := devReq(h, http.MethodGet, "/api/v1/devices", "", "", nil, nil); rec.Code != 401 {
		t.Fatalf("devices unauth: %d", rec.Code)
	}

	// Cap: fill up to 20, the 21st NEW id is refused with 409, known ids keep working.
	for i := 3; i <= db.MaxDevicesPerShop; i++ {
		if rec := devReq(h, http.MethodGet, "/api/v1/sync/pull", tok, fmt.Sprintf("kassa-%d", i), nil, nil); rec.Code != 200 {
			t.Fatalf("device %d: %d", i, rec.Code)
		}
	}
	rec = devReq(h, http.MethodGet, "/api/v1/sync/pull", tok, "one-too-many", nil, nil)
	if rec.Code != 409 || !bytes.Contains(rec.Body.Bytes(), []byte("too_many_devices")) {
		t.Fatalf("cap: %d %s", rec.Code, rec.Body)
	}
	body, _ = json.Marshal(models.SyncPushRequest{Events: []models.OutboxEvent{debtEv("x")}})
	if rec := devReq(h, http.MethodPost, "/api/v1/sync/push", tok, "one-too-many", body, nil); rec.Code != 409 {
		t.Fatalf("push cap: %d", rec.Code)
	}
	if rec := devReq(h, http.MethodGet, "/api/v1/sync/pull", tok, "kassa-1", nil, nil); rec.Code != 200 {
		t.Fatalf("known device after cap: %d", rec.Code)
	}
}

func TestPullShopIsolation(t *testing.T) {
	repo := newShopRepo(t)
	a, _ := licAPI(t, "")
	a.Store = repo
	h := a.Routes()
	tokA := a.License.MintSyncToken("BARI-AAAA-AAAA-AAAA-AAAA")
	tokB := a.License.MintSyncToken("trial-b")
	pushEvents(t, h, tokA, "kassa-a1", debtEv("a1"))
	pushEvents(t, h, tokB, "kassa-b1", debtEv("b1"))
	if r := pull(t, h, tokA, "kassa-a2", ""); len(r.Events) != 1 || r.Events[0].EventID != "a1" {
		t.Fatalf("A sees: %+v", r)
	}
	if r := pull(t, h, tokB, "kassa-b2", ""); len(r.Events) != 1 || r.Events[0].EventID != "b1" {
		t.Fatalf("B sees: %+v", r)
	}
	if r := pull(t, h, a.SyncToken, "kassa-x", ""); len(r.Events) != 0 {
		t.Fatalf("legacy shop sees foreign events: %+v", r)
	}
	// devices are per shop too
	rec := devReq(h, http.MethodGet, "/api/v1/devices", tokA, "", nil, nil)
	var out struct{ Devices []models.Device }
	_ = json.Unmarshal(rec.Body.Bytes(), &out)
	if len(out.Devices) != 2 {
		t.Fatalf("A devices: %s", rec.Body)
	}
}

func TestSkuAndWeighedRoundTrip(t *testing.T) {
	_, h := pullAPI(t)
	tok := "secret-token"
	rec := devReq(h, http.MethodPost, "/api/v1/products", tok, "api", []byte(`{"id":"p1","name":"Olma","barcode":"2000001","sku":"OLMA-01","is_weighed":true,"sale_price":12000}`), nil)
	if rec.Code != 200 {
		t.Fatal(rec.Code, rec.Body)
	}
	var p models.Product
	_ = json.Unmarshal(rec.Body.Bytes(), &p)
	if p.SKU != "OLMA-01" || !p.IsWeighed {
		t.Fatalf("post echo: %+v", p)
	}
	for _, q := range []string{"", "?q=olma-01", "?q=Olma"} {
		rec = devReq(h, http.MethodGet, "/api/v1/products"+q, tok, "", nil, nil)
		var ps []models.Product
		_ = json.Unmarshal(rec.Body.Bytes(), &ps)
		if len(ps) != 1 || ps[0].SKU != "OLMA-01" || !ps[0].IsWeighed {
			t.Fatalf("list %q: %s", q, rec.Body)
		}
	}
	// An old payload without the new fields keeps them; an explicit empty sku clears it.
	pushEvents(t, h, tok, "kassa-a", models.OutboxEvent{ID: "pu1", EventType: "product_upsert", EntityID: "p1",
		Payload: json.RawMessage(`{"id":"p1","name":"Olma 2","barcode":"2000001","sale_price":13000,"is_active":true,"created_at":"x","updated_at":"x"}`)})
	ps := listProducts(t, h, tok)
	if len(ps) != 1 || ps[0].Name != "Olma 2" || ps[0].SKU != "OLMA-01" || !ps[0].IsWeighed {
		t.Fatalf("old payload clobbered sku: %+v", ps)
	}
	pushEvents(t, h, tok, "kassa-a", models.OutboxEvent{ID: "pu2", EventType: "product_upsert", EntityID: "p1",
		Payload: json.RawMessage(`{"id":"p1","name":"Olma 2","barcode":"2000001","sku":"","is_weighed":false,"is_active":true,"created_at":"x","updated_at":"x"}`)})
	if ps := listProducts(t, h, tok); ps[0].SKU != "" || ps[0].IsWeighed {
		t.Fatalf("explicit clear: %+v", ps)
	}
	// the product_upsert event reaches other kassas with the sku in its raw payload
	r := pull(t, h, tok, "kassa-b", "")
	found := false
	for _, e := range r.Events {
		if e.EventID == "pu2" {
			found = bytes.Contains(e.Payload, []byte(`"sku"`))
		}
	}
	if !found {
		t.Fatalf("pull: %+v", r)
	}
}

func TestPullLatestSeqEmptyAfterPushesAndShopIsolation(t *testing.T) {
	repo := newShopRepo(t)
	a, _ := licAPI(t, "")
	a.Store = repo
	h := a.Routes()
	tokA := a.License.MintSyncToken("BARI-AAAA-AAAA-AAAA-AAAA")
	tokB := a.License.MintSyncToken("trial-b")
	if r := pull(t, h, tokA, "kassa-a2", ""); r.LatestSeq != 0 {
		t.Fatalf("empty log latest_seq=%d", r.LatestSeq)
	}
	pushEvents(t, h, tokA, "kassa-a1", debtEv("a1"), debtEv("a2"))
	pushEvents(t, h, tokB, "kassa-b1", debtEv("b1"))
	ra := pull(t, h, tokA, "kassa-a2", "")
	rb := pull(t, h, tokB, "kassa-b2", "")
	if ra.LatestSeq != ra.NextCursor || ra.LatestSeq < 2 || rb.LatestSeq < 1 {
		t.Fatalf("A=%+v B=%+v", ra, rb)
	}
	// the pushing device sees no events but still gets the shop's latest_seq (cursor safety)
	if own := pull(t, h, tokA, "kassa-a1", ""); len(own.Events) != 0 || own.LatestSeq != ra.LatestSeq {
		t.Fatalf("own: %+v", own)
	}
	// a page limit does not hide latest_seq
	if lim := pull(t, h, tokA, "kassa-a2", "?limit=1"); !lim.More || lim.LatestSeq != ra.LatestSeq {
		t.Fatalf("limited: %+v", lim)
	}
	// other shop's pushes do not move A's value
	pushEvents(t, h, tokB, "kassa-b1", debtEv("b2"))
	if again := pull(t, h, tokA, "kassa-a2", ""); again.LatestSeq != ra.LatestSeq {
		t.Fatalf("A moved by B: %d -> %d", ra.LatestSeq, again.LatestSeq)
	}
}
