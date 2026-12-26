package handlers

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"net/http"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/license"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

// ---- item 1: single-shop JSON store ----

func TestLocalStoreOnlyAcceptsLegacyToken(t *testing.T) {
	a, _ := licAPI(t, "admin-token-0123456789-abcdefghij")
	ls, err := db.OpenLocal(filepath.Join(t.TempDir(), "s.json"))
	if err != nil {
		t.Fatal(err)
	}
	a.Store = ls
	h := a.Routes()
	shopTok := a.License.MintSyncToken("lic-" + strings.Repeat("a", 32))
	if shopTok == "" {
		t.Fatal("no token")
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", shopTok, nil); rec.Code != http.StatusUnauthorized {
		t.Fatalf("per-shop token on a LocalStore must be refused, got %d", rec.Code)
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/products", a.SyncToken, nil); rec.Code != 200 {
		t.Fatalf("legacy token: %d", rec.Code)
	}
	// the license endpoints must not hand out a token that can never work against this store
	fpr := map[string]string{"machine_guid": hx("g"), "bios": hx("b"), "disk": hx("d")}
	rec := post(h, "/api/v1/license/trial", "", map[string]any{"device_id": "dev1", "fingerprint": fpr})
	var res license.Result
	_ = json.Unmarshal(rec.Body.Bytes(), &res)
	if rec.Code != 200 || res.Token == "" || res.SyncToken != "" {
		t.Fatalf("trial on LocalStore: %d %+v", rec.Code, res)
	}
}

// ---- item 2: trial identity only on an exact fingerprint ----

func TestTrialEndpointFuzzyMatchGetsNoSyncToken(t *testing.T) {
	_, h := licAPI(t, "admin-token-0123456789-abcdefghij")
	owner := map[string]string{"machine_guid": hx("g"), "bios": hx("b"), "disk": hx("d")}
	evil := map[string]string{"machine_guid": hx("g"), "bios": hx("b"), "disk": hx("other")}
	var o, e license.Result
	_ = json.Unmarshal(post(h, "/api/v1/license/trial", "", map[string]any{"device_id": "d1", "fingerprint": owner}).Body.Bytes(), &o)
	rec := post(h, "/api/v1/license/trial", "", map[string]any{"device_id": "d2", "fingerprint": evil})
	_ = json.Unmarshal(rec.Body.Bytes(), &e)
	if o.SyncToken == "" || o.ShopID == "" {
		t.Fatalf("owner: %+v", o)
	}
	if rec.Code != 200 || e.Status != "trial" || e.SyncToken != "" || e.ShopID != "" {
		t.Fatalf("fuzzy: %d %s", rec.Code, rec.Body)
	}
	if !strings.Contains(rec.Body.String(), `"sync_token":""`) || !strings.Contains(rec.Body.String(), `"shop_id":""`) {
		t.Fatalf("fields must stay present but empty: %s", rec.Body)
	}
}

// ---- item 3: revocation reaches stateless shop tokens ----

type shopFixture struct {
	a          *API
	h          http.Handler
	licKey     string
	shop       string // opaque licensed shop id
	syncTok    string
	licToken   string
	trialTok   string // trial token of ANOTHER shop (valid, free)
	fpHeader   string
	trialFP    string
	trialShop  string
	trialSync  string
	trialToken string
}

func newShopFixture(t *testing.T) *shopFixture {
	t.Helper()
	a, _ := licAPI(t, "admin-token-0123456789-abcdefghij")
	a.Store = newShopRepo(t)
	a.LicenseEnforceSync = true
	f := &shopFixture{a: a, h: a.Routes()}
	fpr := license.Fingerprint{"machine_guid": hx("g"), "bios": hx("b"), "disk": hx("d")}
	lic, err := a.License.CreateLicense("Shop", 30, 2)
	if err != nil {
		t.Fatal(err)
	}
	res, err := a.License.Activate(lic.Key, "5.5.5.5", "dev1", fpr, true)
	if err != nil {
		t.Fatal(err)
	}
	f.licKey, f.shop, f.syncTok, f.licToken = lic.Key, res.ShopID, res.SyncToken, res.Token
	raw, _ := json.Marshal(fpr)
	f.fpHeader = string(raw)

	tfp := license.Fingerprint{"machine_guid": hx("tg"), "bios": hx("tb"), "disk": hx("td")}
	tr, err := a.License.StartTrial("6.6.6.6", "tdev", tfp)
	if err != nil {
		t.Fatal(err)
	}
	f.trialTok, f.trialShop, f.trialSync = tr.Token, tr.ShopID, tr.SyncToken
	rawT, _ := json.Marshal(tfp)
	f.trialFP = string(rawT)
	return f
}

func (f *shopFixture) push(device, syncTok, licTok, fp string) int {
	body, _ := json.Marshal(models.SyncPushRequest{DeviceID: device, Events: []models.OutboxEvent{debtEv("e-" + device)}})
	return devReq(f.h, http.MethodPost, "/api/v1/sync/push", syncTok, device, body, map[string]string{"X-License-Token": licTok, "X-Device-Fingerprint": fp}).Code
}

func (f *shopFixture) pull(device, syncTok, licTok, fp string) int {
	return devReq(f.h, http.MethodGet, "/api/v1/sync/pull", syncTok, device, nil, map[string]string{"X-License-Token": licTok, "X-Device-Fingerprint": fp}).Code
}

func TestEnforcementChecksTheBearersShopOnSyncAndPull(t *testing.T) {
	f := newShopFixture(t)
	// healthy licensed desktop and phone
	if c := f.push("dev1", f.syncTok, f.licToken, f.fpHeader); c != 200 {
		t.Fatalf("desktop push: %d", c)
	}
	if c := f.pull("dev1", f.syncTok, f.licToken, f.fpHeader); c != 200 {
		t.Fatalf("desktop pull: %d", c)
	}
	if c := f.pull("mob-1", f.syncTok, f.licToken, ""); c != 200 {
		t.Fatalf("phone pull: %d", c)
	}
	// legacy owner token + a licensed desktop token keeps working (shop "default" has no registry entry)
	if c := f.push("dev1", f.a.SyncToken, f.licToken, f.fpHeader); c != 200 {
		t.Fatalf("legacy bearer: %d", c)
	}
	// a desktop presenting ANOTHER shop's valid trial token must not ride on this shop's sync token
	if c := f.push("tdev", f.syncTok, f.trialTok, f.trialFP); c != http.StatusPaymentRequired {
		t.Fatalf("foreign token on desktop: %d", c)
	}
	if c := f.pull("tdev", f.syncTok, f.trialTok, f.trialFP); c != http.StatusPaymentRequired {
		t.Fatalf("foreign token on desktop pull: %d", c)
	}
	// own trial shop works
	if c := f.push("tdev", f.trialSync, f.trialTok, f.trialFP); c != 200 {
		t.Fatalf("trial shop: %d", c)
	}

	// revoke the licensed shop: stateless sync tokens must stop working everywhere
	if err := f.a.License.Revoke(f.licKey); err != nil {
		t.Fatal(err)
	}
	for name, c := range map[string]int{
		"desktop push": f.push("dev1", f.syncTok, f.licToken, f.fpHeader),
		"desktop pull": f.pull("dev1", f.syncTok, f.licToken, f.fpHeader),
		"phone pull":   f.pull("mob-1", f.syncTok, f.licToken, ""),
		// a free trial token of another shop must not satisfy a revoked shop
		"phone pull with foreign trial token": f.pull("mob-1", f.syncTok, f.trialTok, ""),
		"phone push with foreign trial token": f.push("mob-1", f.syncTok, f.trialTok, ""),
	} {
		if c != http.StatusPaymentRequired {
			t.Errorf("%s after revoke: got %d, want 402", name, c)
		}
	}
	// the other shop is unaffected
	if c := f.pull("tdev", f.trialSync, f.trialTok, f.trialFP); c != 200 {
		t.Fatalf("trial shop after other shop revoked: %d", c)
	}
}

func TestEnforcementOffStillRefusesRevokedShop(t *testing.T) {
	f := newShopFixture(t)
	f.a.LicenseEnforceSync = false
	if err := f.a.License.Revoke(f.licKey); err != nil {
		t.Fatal(err)
	}
	// LICENSE_ENFORCE_SYNC stays an opt-in for the license-token requirement, but an explicitly revoked shop
	// is refused by the auth layer on every endpoint regardless.
	if c := f.push("dev1", f.syncTok, "", ""); c != http.StatusForbidden {
		t.Fatalf("revoked shop push: %d", c)
	}
	if c := f.pull("mob-1", f.syncTok, "", ""); c != http.StatusForbidden {
		t.Fatalf("revoked shop pull: %d", c)
	}
}

func TestEnforcementOldStyleTokenWithoutShopClaimStillMatches(t *testing.T) {
	// A license token minted before the shop_id claim existed has no ShopID: the shop is derived from the key.
	f := newShopFixture(t)
	seed := make([]byte, 32)
	seed[1] = 9 // same seed as licAPI
	signer, _ := license.NewSigner(base64.StdEncoding.EncodeToString(seed))
	claims, err := license.Verify(signer.PublicKey(), f.licToken)
	if err != nil || claims.ShopID != f.shop {
		t.Fatalf("new tokens carry the opaque shop id: %+v %v", claims, err)
	}
	claims.ShopID = ""
	if got := f.a.License.ShopIDFor(claims); got != f.shop {
		t.Fatalf("derived shop %q != %q", got, f.shop)
	}
}

// ---- items 5, 7, 10 ----

type stubRepo struct {
	*shopRepo
	busy   bool
	reject bool
}

func (s *stubRepo) ProcessSyncBatch(ctx context.Context, d string, ev []models.OutboxEvent) (*db.SyncEffects, error) {
	if s.busy {
		return nil, db.ErrBusy
	}
	if s.reject {
		eff := &db.SyncEffects{AcceptedIDs: []string{}}
		for _, e := range ev {
			eff.RejectedIDs = append(eff.RejectedIDs, e.ID)
		}
		return eff, nil
	}
	return s.shopRepo.ProcessSyncBatch(ctx, d, ev)
}

func stubAPI(t *testing.T) (*stubRepo, http.Handler) {
	t.Helper()
	repo := &stubRepo{shopRepo: newShopRepo(t)}
	a := &API{Store: repo, SyncToken: "secret-token"}
	return repo, a.Routes()
}

func TestProductPostValidatesDeviceAndRegistersIt(t *testing.T) {
	ls, err := db.OpenLocal(filepath.Join(t.TempDir(), "p.json"))
	if err != nil {
		t.Fatal(err)
	}
	a := &API{Store: ls, SyncToken: "secret-token"}
	h := a.Routes()
	body := []byte(`{"name":"Nestle","barcode":"478","pack_qty":6,"stock_qty":18,"sale_price":5500}`)

	for name, dev := range map[string]string{"invalid utf-8": "bad\xff\xfeid", "control char": "bad\x01id", "too long": strings.Repeat("x", 129)} {
		if rec := devReq(h, http.MethodPost, "/api/v1/products", "secret-token", dev, body, nil); rec.Code != http.StatusBadRequest {
			t.Errorf("%s: want 400, got %d", name, rec.Code)
		}
	}
	rec := devReq(h, http.MethodPost, "/api/v1/products", "secret-token", "mob-1", body, map[string]string{"X-Kassa-No": "2", "X-App-Version": "1.2.3"})
	var p models.Product
	_ = json.Unmarshal(rec.Body.Bytes(), &p)
	if rec.Code != 200 || p.Name != "Nestle" || p.StockQty != 0 {
		t.Fatalf("upsert: %d %s (stock_qty is ignored, a new product starts at 0)", rec.Code, rec.Body)
	}
	ds, _ := ls.ListDevices(context.Background())
	if len(ds) != 1 || ds[0].DeviceID != "mob-1" || ds[0].KassaNo != 2 || ds[0].AppVersion != "1.2.3" {
		t.Fatalf("device registry: %+v", ds)
	}
	// device cap applies here too
	for i := 0; i < db.MaxDevicesPerShop; i++ {
		_ = ls.TouchDevice(context.Background(), models.Device{DeviceID: "k" + strconv.Itoa(i)})
	}
	if rec := devReq(h, http.MethodPost, "/api/v1/products", "secret-token", "one-too-many", body, nil); rec.Code != http.StatusConflict {
		t.Fatalf("cap: %d %s", rec.Code, rec.Body)
	}
	// no header: allowed, just not registered (unchanged behaviour for legacy clients)
	if rec := devReq(h, http.MethodPost, "/api/v1/products", "secret-token", "", body, nil); rec.Code != 200 {
		t.Fatalf("no device header: %d", rec.Code)
	}
}

func TestProductPostRejectedEventIsAnError(t *testing.T) {
	repo, h := stubAPI(t)
	body := []byte(`{"name":"Nestle","barcode":"478","pack_qty":6}`)
	repo.reject = true
	rec := devReq(h, http.MethodPost, "/api/v1/products", "secret-token", "mob-1", body, nil)
	if rec.Code != http.StatusUnprocessableEntity || !strings.Contains(rec.Body.String(), "product_rejected") {
		t.Fatalf("rejected event must not be echoed as success: %d %s", rec.Code, rec.Body)
	}
	repo.reject, repo.busy = false, true
	rec = devReq(h, http.MethodPost, "/api/v1/products", "secret-token", "mob-1", body, nil)
	if rec.Code != http.StatusServiceUnavailable || !strings.Contains(rec.Body.String(), `"busy"`) {
		t.Fatalf("busy: %d %s", rec.Code, rec.Body)
	}
}

func TestPushLimitsAndBusy(t *testing.T) {
	repo, h := stubAPI(t)
	evs := make([]models.OutboxEvent, 501)
	for i := range evs {
		evs[i] = debtEv("e" + strconv.Itoa(i))
	}
	body, _ := json.Marshal(models.SyncPushRequest{DeviceID: "k1", Events: evs})
	rec := devReq(h, http.MethodPost, "/api/v1/sync/push", "secret-token", "k1", body, nil)
	if rec.Code != http.StatusRequestEntityTooLarge || !strings.Contains(rec.Body.String(), "too_many_events") {
		t.Fatalf("501 events: %d %s", rec.Code, rec.Body)
	}
	body, _ = json.Marshal(models.SyncPushRequest{DeviceID: "k1", Events: evs[:500]})
	if rec := devReq(h, http.MethodPost, "/api/v1/sync/push", "secret-token", "k1", body, nil); rec.Code != 200 {
		t.Fatalf("500 events must be fine: %d %s", rec.Code, rec.Body)
	}
	repo.busy = true
	body, _ = json.Marshal(models.SyncPushRequest{DeviceID: "k1", Events: []models.OutboxEvent{debtEv("zz")}})
	rec = devReq(h, http.MethodPost, "/api/v1/sync/push", "secret-token", "k1", body, nil)
	if rec.Code != http.StatusServiceUnavailable || !strings.Contains(rec.Body.String(), `"busy"`) || rec.Header().Get("Retry-After") == "" {
		t.Fatalf("busy: %d %s", rec.Code, rec.Body)
	}
}

func TestInvalidDeviceIDOnPullIs400Not500(t *testing.T) {
	_, h := pullAPI(t)
	for name, dev := range map[string]string{
		"invalid utf-8":  "k\xff\xfe1",
		"lone surrogate": "k\xed\xa0\x801",
		"control char":   "k\x01",
		"delete":         "k\x7f",
		"too long":       strings.Repeat("k", 200),
	} {
		rec := devReq(h, http.MethodGet, "/api/v1/sync/pull", "secret-token", dev, nil, nil)
		if rec.Code != http.StatusBadRequest {
			t.Errorf("%s: want 400, got %d %s", name, rec.Code, rec.Body)
		}
	}
	if rec := devReq(h, http.MethodGet, "/api/v1/sync/pull", "secret-token", "ok-device", nil, nil); rec.Code != 200 {
		t.Fatalf("valid: %d", rec.Code)
	}
	// push too
	body, _ := json.Marshal(models.SyncPushRequest{Events: []models.OutboxEvent{debtEv("a")}})
	if rec := devReq(h, http.MethodPost, "/api/v1/sync/push", "secret-token", "k\xff", body, nil); rec.Code != http.StatusBadRequest {
		t.Fatalf("push invalid utf-8: %d", rec.Code)
	}
}

// ---- items 8 + 9 over HTTP ----

func TestStockAdjustHTTPAndMovementsIsWeighed(t *testing.T) {
	_, h := pullAPI(t)
	tok := "secret-token"
	prod := models.OutboxEvent{ID: "p1", EventType: "product_upsert", EntityID: "p1", Payload: json.RawMessage(`{"id":"p1","name":"Olma","barcode":"111","is_weighed":true,"pack_qty":1,"stock_qty":9999,"min_stock_qty":500,"is_active":true}`)}
	adj := models.OutboxEvent{ID: "a1", EventType: "stock_adjust", EntityID: "adj1", Payload: json.RawMessage(`{"id":"adj1","product_id":"p1","delta_base":2500,"reason":"initial","created_by":"owner","created_at":"2026-12-01T00:00:00Z"}`)}
	bad := models.OutboxEvent{ID: "a2", EventType: "stock_adjust", EntityID: "x", Payload: json.RawMessage(`{"id":"x","product_id":"p1","delta_base":0}`)}
	resp := pushEvents(t, h, tok, "kassa-a", prod, adj, bad)
	if len(resp.AcceptedIDs) != 2 || len(resp.RejectedIDs) != 1 || resp.RejectedIDs[0] != "a2" {
		t.Fatalf("push: %+v", resp)
	}
	rec := devReq(h, http.MethodGet, "/api/v1/products", tok, "", nil, nil)
	var ps []models.Product
	_ = json.Unmarshal(rec.Body.Bytes(), &ps)
	if len(ps) != 1 || ps[0].StockQty != 2500 {
		t.Fatalf("products: %+v", ps)
	}
	rec = devReq(h, http.MethodGet, "/api/v1/movements", tok, "", nil, nil)
	var raw []map[string]any
	_ = json.Unmarshal(rec.Body.Bytes(), &raw)
	if len(raw) != 1 || raw[0]["kind"] != "tuzatish" || raw[0]["is_weighed"] != true || raw[0]["qty_delta"].(float64) != 2500 {
		t.Fatalf("movements: %s", rec.Body)
	}
	// other kassas receive the adjust through pull
	p := pull(t, h, tok, "kassa-b", "?cursor=0")
	found := false
	for _, e := range p.Events {
		found = found || e.EventType == "stock_adjust"
	}
	if !found {
		t.Fatalf("pull: %+v", p)
	}
}
