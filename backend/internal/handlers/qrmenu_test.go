package handlers

import (
	"encoding/json"
	"fmt"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

const qrTok = "AbCdEfGhIjKlMnOpQrStUvWx12345678"

func qrEv(id, typ string, payload string) models.OutboxEvent {
	return models.OutboxEvent{ID: id, EventType: typ, EntityID: id, Payload: json.RawMessage(payload), CreatedAt: "2026-12-27T08:00:00Z"}
}

func qrCfg(id, kind, key, data, ts string) models.OutboxEvent {
	return qrEv(id, "cafe_config", fmt.Sprintf(`{"kind":%q,"key":%q,"data":%s,"updated_at":%q}`, kind, key, data, ts))
}

// seedQRMenu pushes a cafe profile (qr_menu on/off), products, a hidden dish, a stop and the token.
func seedQRMenu(t *testing.T, h http.Handler, enabled bool) {
	t.Helper()
	today := time.Now().In(qrMenuZone).Format("2006-01-02")
	resp := pushEvents(t, h, "secret-token", "kassa-1",
		qrEv("f1", "cafe_features", fmt.Sprintf(`{"business_type":"cafe","stop_list":true,"qr_menu":%t,"updated_at":"2026-12-27T08:00:00Z"}`, enabled)),
		qrEv("p1", "product_upsert", `{"id":"p1","name":"Lavash","category":"Fast-fud","sale_price":28000,"cost_price":17777,"stock_qty":41,"is_active":true}`),
		qrEv("p2", "product_upsert", `{"id":"p2","name":"Shaurma","category":"Fast-fud","sale_price":32000,"cost_price":19999,"is_active":true}`),
		qrEv("p3", "product_upsert", `{"id":"p3","name":"Un (xomashyo)","category":"Xomashyo","sale_price":9000,"cost_price":7000,"is_active":true}`),
		qrEv("p4", "product_upsert", `{"id":"p4","name":"Eski taom","category":"Fast-fud","sale_price":5000,"is_active":false}`),
		qrEv("p5", "product_upsert", `{"id":"p5","name":"Choy <b>","category":"Ichimlik","sale_price":4000,"is_active":true}`),
		// Lavash in stock (stock only moves through events); the others stay at 0 (the profile is not stockless).
		qrEv("s1", "stock_adjust", `{"id":"adj-p1","product_id":"p1","delta_base":41,"reason":"initial","created_by":"owner","created_at":"2026-12-27T08:00:00Z"}`),
		qrCfg("c1", "menu_item", "p3", `{"product_id":"p3","sort_order":0,"tile_color":"","is_visible":false,"send_to_kitchen":false}`, "2026-12-27T08:00:00Z"),
		qrCfg("c2", "stop", "p2", fmt.Sprintf(`{"product_id":"p2","stop_day":%q,"stopped_at":"","stopped_by":"Vali"}`, today), "2026-12-27T08:00:00Z"),
		qrCfg("c3", "qr_menu", "menu", fmt.Sprintf(`{"token":%q,"title":"Oqtepa <Test>"}`, qrTok), "2026-12-27T08:00:00Z"),
	)
	if len(resp.RejectedIDs) != 0 || len(resp.AcceptedIDs) != 10 {
		t.Fatalf("seed push: %+v", resp)
	}
}

func TestQRMenuHTMLAndJSON(t *testing.T) {
	_, h := pullAPI(t)
	seedQRMenu(t, h, true)

	rec := devReq(h, http.MethodGet, "/menu/"+qrTok, "", "", nil, nil)
	if rec.Code != 200 {
		t.Fatalf("html: %d %s", rec.Code, rec.Body)
	}
	body := rec.Body.String()
	if ct := rec.Header().Get("Content-Type"); !strings.HasPrefix(ct, "text/html") {
		t.Fatalf("content-type %q", ct)
	}
	if cc := rec.Header().Get("Cache-Control"); cc != "public, max-age=60" {
		t.Fatalf("cache-control %q", cc)
	}
	if csp := rec.Header().Get("Content-Security-Policy"); !strings.Contains(csp, "default-src 'none'") {
		t.Fatalf("csp %q", csp)
	}
	for _, want := range []string{"Lavash", "28 000", "Shaurma", "Hozir yo'q", "Oqtepa &lt;Test&gt;", "Choy &lt;b&gt;", "Ichimlik"} {
		if !strings.Contains(body, want) {
			t.Errorf("html lacks %q", want)
		}
	}
	for _, leak := range []string{"17777", "17 777", "19999", "Un (xomashyo)", "Eski taom", "<script", "p1", "kassa-1", "Vali"} {
		if strings.Contains(body, leak) {
			t.Errorf("html leaks %q", leak)
		}
	}

	rec = devReq(h, http.MethodGet, "/menu/"+qrTok+".json", "", "", nil, nil)
	if rec.Code != 200 {
		t.Fatalf("json: %d %s", rec.Code, rec.Body)
	}
	if strings.Contains(rec.Body.String(), "cost") || strings.Contains(rec.Body.String(), "stock") {
		t.Fatalf("json leaks private fields: %s", rec.Body)
	}
	var m models.QRMenu
	if err := json.Unmarshal(rec.Body.Bytes(), &m); err != nil {
		t.Fatal(err)
	}
	if m.Title != "Oqtepa <Test>" || len(m.Categories) != 2 || m.Categories[0].Name != "Fast-fud" || m.Categories[1].Name != "Ichimlik" {
		t.Fatalf("menu = %+v", m)
	}
	items := m.Categories[0].Items
	if len(items) != 2 || items[0].Name != "Lavash" || !items[0].Available || items[1].Name != "Shaurma" || items[1].Available {
		t.Fatalf("fast-fud items = %+v", items)
	}
}

func TestQRMenuDisabledUnknownAndRotated(t *testing.T) {
	_, h := pullAPI(t)
	seedQRMenu(t, h, false)
	if rec := devReq(h, http.MethodGet, "/menu/"+qrTok, "", "", nil, nil); rec.Code != 404 || !strings.Contains(rec.Body.String(), "Menyu topilmadi") {
		t.Fatalf("disabled: %d %s", rec.Code, rec.Body)
	}
	if rec := devReq(h, http.MethodGet, "/menu/"+qrTok+".json", "", "", nil, nil); rec.Code != 404 {
		t.Fatalf("disabled json: %d", rec.Code)
	}
	// switch on
	pushEvents(t, h, "secret-token", "kassa-1",
		qrEv("f2", "cafe_features", `{"business_type":"cafe","qr_menu":true,"updated_at":"2026-12-27T09:00:00Z"}`))
	if rec := devReq(h, http.MethodGet, "/menu/"+qrTok, "", "", nil, nil); rec.Code != 200 {
		t.Fatalf("enabled: %d", rec.Code)
	}
	for _, bad := range []string{"nope", strings.Repeat("Z", 32), "a.b.c", qrTok + "x.json"} {
		if rec := devReq(h, http.MethodGet, "/menu/"+bad, "", "", nil, nil); rec.Code != 404 {
			t.Fatalf("%s: %d", bad, rec.Code)
		}
	}
	// rotate: the old token dies (after the 30 s page cache; a fresh API has none), the new one works
	newTok := strings.Repeat("n", 32)
	pushEvents(t, h, "secret-token", "kassa-1",
		qrCfg("c9", "qr_menu", "menu", fmt.Sprintf(`{"token":%q,"title":""}`, newTok), "2026-12-27T10:00:00Z"))
	if rec := devReq(h, http.MethodGet, "/menu/"+newTok+".json", "", "", nil, nil); rec.Code != 200 {
		t.Fatalf("new token: %d", rec.Code)
	}
	if rec := devReq(h, http.MethodGet, "/menu/"+qrTok+".json", "", "", nil, nil); rec.Code != 404 {
		t.Fatalf("old token json (never cached): %d", rec.Code)
	}
	// a shop profile switched back to "shop" hides the menu
	pushEvents(t, h, "secret-token", "kassa-1",
		qrEv("f3", "cafe_features", `{"business_type":"shop","qr_menu":true,"updated_at":"2026-12-27T11:00:00Z"}`))
	if rec := devReq(h, http.MethodGet, "/menu/"+newTok, "", "", nil, nil); rec.Code != 404 {
		t.Fatalf("shop profile: %d", rec.Code)
	}
}

func TestQRMenuRejectsBadSettings(t *testing.T) {
	_, h := pullAPI(t)
	resp := pushEvents(t, h, "secret-token", "kassa-1",
		qrCfg("b1", "qr_menu", "menu", `{"token":"short","title":""}`, "2026-12-27T08:00:00Z"),
		qrCfg("b2", "qr_menu", "other", fmt.Sprintf(`{"token":%q}`, qrTok), "2026-12-27T08:00:00Z"),
		qrCfg("b3", "qr_menu", "menu", fmt.Sprintf(`{"token":%q,"title":%q}`, qrTok, strings.Repeat("x", 101)), "2026-12-27T08:00:00Z"),
		qrCfg("ok", "qr_menu", "menu", "null", "2026-12-27T08:00:00Z"),
	)
	rejected := strings.Join(resp.RejectedIDs, ",")
	if rejected != "b1,b2,b3" {
		t.Fatalf("resp = %+v", resp)
	}
}

func TestQRMenuMissRateLimit(t *testing.T) {
	_, h := pullAPI(t)
	tok := strings.Repeat("q", 32)
	var last int
	for i := 0; i < qrMenuMissPerMinute+1; i++ {
		last = devReq(h, http.MethodGet, "/menu/"+tok, "", "", nil, nil).Code
	}
	if last != http.StatusTooManyRequests {
		t.Fatalf("after %d misses: %d", qrMenuMissPerMinute+1, last)
	}
}
