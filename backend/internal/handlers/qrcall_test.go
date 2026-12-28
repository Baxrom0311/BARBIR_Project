package handlers

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/url"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

const qrTableID = "01940000-0000-7000-8000-00000000t005"

// seedQRCall: a cafe with the QR menu, qr_call = calls, an active table "5" and a removed table "9".
func seedQRCall(t *testing.T, h http.Handler, calls bool) {
	t.Helper()
	resp := pushEvents(t, h, "secret-token", "kassa-1",
		qrEv("f1", "cafe_features", fmt.Sprintf(`{"business_type":"cafe","tables":true,"qr_menu":true,"qr_call":%t,"updated_at":"2026-12-27T08:00:00Z"}`, calls)),
		qrEv("p1", "product_upsert", `{"id":"p1","name":"Lavash","category":"Fast-fud","sale_price":28000,"cost_price":17777,"is_active":true}`),
		qrCfg("t1", "table", qrTableID, fmt.Sprintf(`{"id":%q,"label":"5 <i>","zone":"Zal","seats":4,"sort_order":0,"is_active":true}`, qrTableID), "2026-12-27T08:00:00Z"),
		qrCfg("t2", "table", "tbl-9", `{"id":"tbl-9","label":"9","zone":"","seats":4,"sort_order":1,"is_active":false}`, "2026-12-27T08:00:00Z"),
		qrCfg("q1", "qr_menu", "menu", fmt.Sprintf(`{"token":%q,"title":"Kafe"}`, qrTok), "2026-12-27T08:00:00Z"),
	)
	if len(resp.RejectedIDs) != 0 {
		t.Fatalf("seed: %+v", resp)
	}
}

func postCall(h http.Handler, token, ref, kind, ip string) (int, string) {
	form := url.Values{"t": {ref}, "kind": {kind}}.Encode()
	rec := devReq(h, http.MethodPost, "/menu/"+token+"/call", "", "", []byte(form),
		map[string]string{"Content-Type": "application/x-www-form-urlencoded", "X-Test-IP": ip})
	return rec.Code, rec.Body.String()
}

func listCalls(t *testing.T, h http.Handler) []models.QRCall {
	t.Helper()
	rec := devReq(h, http.MethodGet, "/api/v1/cafe/calls", "secret-token", "kassa-1", nil, nil)
	if rec.Code != 200 {
		t.Fatalf("list: %d %s", rec.Code, rec.Body)
	}
	var resp models.QRCallsResponse
	if err := json.Unmarshal(rec.Body.Bytes(), &resp); err != nil || resp.ServerTime == "" {
		t.Fatalf("list body: %v %s", err, rec.Body)
	}
	return resp.Calls
}

func TestQRMenuTablePageShowsTableAndCallButtons(t *testing.T) {
	_, h := pullAPI(t)
	seedQRCall(t, h, true)
	ref := models.QRTableRef(qrTok, qrTableID)

	rec := devReq(h, http.MethodGet, "/menu/"+qrTok+"?t="+ref, "", "", nil, nil)
	body := rec.Body.String()
	if rec.Code != 200 {
		t.Fatalf("table page: %d", rec.Code)
	}
	for _, want := range []string{"Stol: 5 &lt;i&gt;", "Ofitsiantni chaqirish", "Hisobni so'rash", `action="` + qrTok + `/call"`, `value="` + ref + `"`, "Lavash"} {
		if !strings.Contains(body, want) {
			t.Errorf("table page lacks %q", want)
		}
	}
	if strings.Contains(body, qrTableID) || strings.Contains(body, "17777") {
		t.Fatal("table page leaks the table id / cost")
	}
	if csp := rec.Header().Get("Content-Security-Policy"); !strings.Contains(csp, "form-action 'self'") {
		t.Fatalf("csp %q", csp)
	}
	// JSON carries the table name and the calls flag
	rec = devReq(h, http.MethodGet, "/menu/"+qrTok+".json?t="+ref, "", "", nil, nil)
	var m models.QRMenu
	if err := json.Unmarshal(rec.Body.Bytes(), &m); err != nil || m.Table != "5 <i>" || !m.Calls {
		t.Fatalf("json: %v %+v", err, m)
	}
	// plain menu card, an unknown ref and a removed table: menu without table or buttons
	for _, q := range []string{"", "?t=0123456789", "?t=" + models.QRTableRef(qrTok, "tbl-9"), "?t=<script>"} {
		rec := devReq(h, http.MethodGet, "/menu/"+qrTok+q, "", "", nil, nil)
		if rec.Code != 200 || strings.Contains(rec.Body.String(), "Stol:") || strings.Contains(rec.Body.String(), "chaqirish") {
			t.Fatalf("%q: %d", q, rec.Code)
		}
	}
}

func TestQRMenuTablePageWithoutQRCallHasNoButtons(t *testing.T) {
	_, h := pullAPI(t)
	seedQRCall(t, h, false)
	ref := models.QRTableRef(qrTok, qrTableID)
	body := devReq(h, http.MethodGet, "/menu/"+qrTok+"?t="+ref, "", "", nil, nil).Body.String()
	if !strings.Contains(body, "Stol: 5") || strings.Contains(body, "Ofitsiantni chaqirish") || strings.Contains(body, "<form") {
		t.Fatalf("page: %s", body)
	}
	if code, _ := postCall(h, qrTok, ref, "waiter", "1.1.1.1"); code != 404 {
		t.Fatalf("call with qr_call off: %d", code)
	}
	if n := len(listCalls(t, h)); n != 0 {
		t.Fatalf("calls stored: %d", n)
	}
}

func TestQRCallFlowCooldownAckAndValidation(t *testing.T) {
	_, h := pullAPI(t)
	seedQRCall(t, h, true)
	ref := models.QRTableRef(qrTok, qrTableID)

	code, body := postCall(h, qrTok, ref, "waiter", "1.1.1.1")
	if code != 200 || !strings.Contains(body, "Chaqiruv yuborildi") || !strings.Contains(body, "Ofitsiant chaqirildi") || !strings.Contains(body, "Stol: 5") {
		t.Fatalf("call: %d %s", code, body)
	}
	if !strings.Contains(body, `href="../`+qrTok+`?t=`+ref+`"`) {
		t.Fatalf("back link: %s", body)
	}
	// second tap: folded into the live call
	code, body = postCall(h, qrTok, ref, "waiter", "1.1.1.1")
	if code != 200 || !strings.Contains(body, "allaqachon yuborilgan") {
		t.Fatalf("repeat: %d %s", code, body)
	}
	// the bill is a separate call
	if code, body := postCall(h, qrTok, ref, "bill", "1.1.1.1"); code != 200 || !strings.Contains(body, "Hisob so&#39;raldi") {
		t.Fatalf("bill: %d %s", code, body)
	}
	calls := listCalls(t, h)
	if len(calls) != 2 || calls[0].Kind != "waiter" || calls[1].Kind != "bill" || calls[0].TableLabel != "5 <i>" || calls[0].TableRef != ref {
		t.Fatalf("calls = %+v", calls)
	}
	raw := devReq(h, http.MethodGet, "/api/v1/cafe/calls", "secret-token", "kassa-1", nil, nil).Body.String()
	if strings.Contains(raw, "1.1.1.1") || strings.Contains(raw, qrTableID) {
		t.Fatalf("list leaks ip / table id: %s", raw)
	}
	// ack one (twice: idempotent), plus junk ids
	ack := func(ids ...string) int {
		b, _ := json.Marshal(models.QRCallAckRequest{IDs: ids})
		rec := devReq(h, http.MethodPost, "/api/v1/cafe/calls/ack", "secret-token", "kassa-1", b, nil)
		var r map[string]int
		_ = json.Unmarshal(rec.Body.Bytes(), &r)
		if rec.Code != 200 {
			t.Fatalf("ack: %d %s", rec.Code, rec.Body)
		}
		return r["acked"]
	}
	if n := ack(calls[0].ID, "nope", ""); n != 1 {
		t.Fatalf("acked %d", n)
	}
	if n := ack(calls[0].ID); n != 0 {
		t.Fatalf("re-ack %d", n)
	}
	if left := listCalls(t, h); len(left) != 1 || left[0].Kind != "bill" {
		t.Fatalf("left = %+v", left)
	}
	// acked within the cooldown: still no new call
	if _, body := postCall(h, qrTok, ref, "waiter", "1.1.1.1"); !strings.Contains(body, "allaqachon") {
		t.Fatalf("cooldown after ack: %s", body)
	}

	// invalid inputs
	for _, c := range []struct {
		tok, ref, kind string
		want           int
	}{
		{qrTok, ref, "pizza", 400},
		{qrTok, "zz", "waiter", 400},
		{"short", ref, "waiter", 400},
		{qrTok, models.QRTableRef(qrTok, "tbl-9"), "waiter", 404}, // removed table
		{qrTok, "0123456789", "waiter", 404},                      // unknown ref
		{strings.Repeat("z", 32), ref, "waiter", 404},             // unknown token
	} {
		if code, _ := postCall(h, c.tok, c.ref, c.kind, "2.2.2.2"); code != c.want {
			t.Errorf("%+v: %d", c, code)
		}
	}
	// auth required for the kassa endpoints
	if rec := devReq(h, http.MethodGet, "/api/v1/cafe/calls", "", "", nil, nil); rec.Code != 401 {
		t.Fatalf("unauthenticated list: %d", rec.Code)
	}
	if rec := devReq(h, http.MethodPost, "/api/v1/cafe/calls/ack", "secret-token", "kassa-1", []byte("{bad"), nil); rec.Code != 400 {
		t.Fatalf("bad ack json: %d", rec.Code)
	}
}

func TestQRCallPerIPRateLimit(t *testing.T) {
	_, h := pullAPI(t)
	seedQRCall(t, h, true)
	var last int
	for i := 0; i < qrCallPerIPWindow+1; i++ {
		last, _ = postCall(h, qrTok, "0123456789", "waiter", "3.3.3.3")
	}
	if last != http.StatusTooManyRequests {
		t.Fatalf("after %d posts: %d", qrCallPerIPWindow+1, last)
	}
}

func TestQRMenuStaleKassaCanNotUndoARotation(t *testing.T) {
	_, h := pullAPI(t)
	oldTok, newTok := strings.Repeat("o", 32), strings.Repeat("n", 32)
	pushEvents(t, h, "secret-token", "kassa-1",
		qrEv("f1", "cafe_features", `{"business_type":"cafe","qr_menu":true,"updated_at":"2026-12-27T08:00:00Z"}`),
		qrCfg("q1", "qr_menu", "menu", fmt.Sprintf(`{"token":%q,"title":"Kafe","rotated_at":"2026-12-27T08:00:00Z"}`, oldTok), "2026-12-27T08:00:00Z"),
	)
	// kassa 1 rotates
	pushEvents(t, h, "secret-token", "kassa-1",
		qrCfg("q2", "qr_menu", "menu", fmt.Sprintf(`{"token":%q,"title":"Kafe","rotated_at":"2026-12-27T10:00:00Z"}`, newTok), "2026-12-27T10:00:00Z"))
	// kassa 2 has not pulled yet and pushes a title change with the old token and a newer updated_at
	pushEvents(t, h, "secret-token", "kassa-2",
		qrCfg("q3", "qr_menu", "menu", fmt.Sprintf(`{"token":%q,"title":"Kafe Lavash","rotated_at":"2026-12-27T08:00:00Z"}`, oldTok), "2026-12-27T11:00:00Z"))
	rec := devReq(h, http.MethodGet, "/menu/"+newTok+".json", "", "", nil, nil)
	var m models.QRMenu
	if rec.Code != 200 || json.Unmarshal(rec.Body.Bytes(), &m) != nil || m.Title != "Kafe Lavash" {
		t.Fatalf("new token after stale push: %d %s", rec.Code, rec.Body)
	}
	if rec := devReq(h, http.MethodGet, "/menu/"+oldTok+".json", "", "", nil, nil); rec.Code != 404 {
		t.Fatalf("old token came back: %d", rec.Code)
	}
}
