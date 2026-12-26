package handlers

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"log"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/ai"
	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/entitlements"
)

// fakeProvider is the AI provider double: no network.
type fakeProvider struct {
	mu    sync.Mutex
	calls int
	err   error
	raw   ai.RawReceipt
	use   ai.Usage

	// text completions (analytics helpers)
	textCalls int
	textReqs  []string
	textFn    func(system, user string) (string, ai.Usage, error)
}

func (f *fakeProvider) Name() string { return "fake" }
func (f *fakeProvider) ExtractReceipt(_ context.Context, imgs []ai.Image) (ai.RawReceipt, ai.Usage, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.calls++
	if f.err != nil {
		return ai.RawReceipt{}, ai.Usage{}, f.err
	}
	return f.raw, f.use, nil
}

func (f *fakeProvider) Complete(_ context.Context, sys, user string, _ ai.CompleteOpts) (string, ai.Usage, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.textCalls++
	f.textReqs = append(f.textReqs, user)
	if f.textFn != nil {
		return f.textFn(sys, user)
	}
	return "", ai.Usage{}, ai.ErrProviderFailed
}

// aiRepo adds the in-memory usage counter (per shop) to the per-shop test repository.
type aiRepo struct {
	*shopRepo
	umu   sync.Mutex
	scans map[string]int
	toks  map[string]int64
}

func (r *aiRepo) AIScansUsed(ctx context.Context, _ time.Time) (int, error) {
	r.umu.Lock()
	defer r.umu.Unlock()
	return r.scans[db.ShopFrom(ctx)], nil
}
func (r *aiRepo) AIRecordScan(ctx context.Context, _ time.Time, p, c int64) (int, error) {
	r.umu.Lock()
	defer r.umu.Unlock()
	s := db.ShopFrom(ctx)
	r.scans[s]++
	r.toks[s] += p + c
	return r.scans[s], nil
}

func fp(v float64) *float64 { return &v }

func goodReceipt() ai.RawReceipt {
	return ai.RawReceipt{DocType: "chek", Supplier: "Secret Supplier LLC", Date: time.Now().Format("2006-01-02"), Currency: "UZS",
		Items: []ai.RawItem{
			{Name: "A Cola 1.5л", Qty: fp(3), Unit: "шт", UnitPrice: fp(5000), Total: fp(15000)},
			{Name: "Noma'lum tovar xyz", Qty: fp(1), Unit: "dona", UnitPrice: fp(1000), Total: fp(1000)},
		}, Total: fp(16000)}
}

var jpegBytes = append([]byte{0xFF, 0xD8, 0xFF, 0xE0}, bytes.Repeat([]byte{1}, 64)...)

func imgBody(parts ...[]byte) []byte {
	var imgs []map[string]string
	for _, p := range parts {
		imgs = append(imgs, map[string]string{"mime": "image/jpeg", "data_base64": base64.StdEncoding.EncodeToString(p)})
	}
	b, _ := json.Marshal(map[string]any{"images": imgs, "consent": "ai-v1"})
	return b
}

type aiEnv struct {
	a    *API
	h    http.Handler
	repo *aiRepo
	prov *fakeProvider
	tokA string
	tokB string
}

func newAIEnv(t *testing.T) *aiEnv {
	t.Helper()
	entitlements.SetAIFreeMonthlyLimit(3)
	entitlements.SetAIScansResolver(nil)
	t.Cleanup(func() { entitlements.SetAIFreeMonthlyLimit(entitlements.DefaultAIFreeMonthlyLimit) })
	repo := &aiRepo{shopRepo: newShopRepo(t), scans: map[string]int{}, toks: map[string]int64{}}
	a, _ := licAPI(t, "")
	a.Store = repo
	prov := &fakeProvider{raw: goodReceipt(), use: ai.Usage{PromptTokens: 900, CompletionTokens: 150}}
	a.AI = prov
	h := a.Routes()
	e := &aiEnv{a: a, h: h, repo: repo, prov: prov,
		tokA: a.License.MintSyncToken("BARI-AAAA-AAAA-AAAA-AAAA"), tokB: a.License.MintSyncToken("trial-device-b")}
	pushShop(t, h, e.tokA, "A", 50) // product "A Cola", barcode 4780000000011
	pushShop(t, h, e.tokB, "B", 50) // product "B Cola", same barcode
	return e
}

func (e *aiEnv) scan(tok string, body []byte) *httptest.ResponseRecorder {
	return authedReq(e.h, http.MethodPost, "/api/v1/ai/receipt", tok, body)
}

type scanResp struct {
	Items []struct {
		Idx     int      `json:"idx"`
		Name    string   `json:"name"`
		Flags   []string `json:"flags"`
		Matches []struct {
			ProductID string  `json:"product_id"`
			Name      string  `json:"name"`
			Score     float64 `json:"score"`
		} `json:"matches"`
	} `json:"items"`
	Total  int64 `json:"total"`
	Checks struct {
		SumOK      bool `json:"sum_ok"`
		LineMathOK bool `json:"line_math_ok"`
		DateOK     bool `json:"date_ok"`
	} `json:"checks"`
	Usage struct {
		Used   int    `json:"scans_used"`
		Limit  int    `json:"scans_limit"`
		Resets string `json:"resets"`
	} `json:"usage"`
	Error string `json:"error"`
}

func decodeScan(t *testing.T, rec *httptest.ResponseRecorder) scanResp {
	t.Helper()
	var r scanResp
	if err := json.Unmarshal(rec.Body.Bytes(), &r); err != nil {
		t.Fatalf("body: %s", rec.Body)
	}
	return r
}

func TestAIReceiptSuccessAndMatching(t *testing.T) {
	e := newAIEnv(t)
	rec := e.scan(e.tokA, imgBody(jpegBytes))
	if rec.Code != 200 {
		t.Fatalf("%d %s", rec.Code, rec.Body)
	}
	r := decodeScan(t, rec)
	if len(r.Items) != 2 || r.Total != 16000 || !r.Checks.SumOK || !r.Checks.LineMathOK || !r.Checks.DateOK {
		t.Fatalf("%+v", r)
	}
	if len(r.Items[0].Matches) == 0 || r.Items[0].Matches[0].Name != "A Cola" || r.Items[0].Matches[0].ProductID != "p-1" {
		t.Errorf("matches: %+v", r.Items[0].Matches)
	}
	if len(r.Items[1].Matches) != 0 || r.Items[1].Matches == nil {
		t.Errorf("unrelated line must have an empty (not null) matches list: %s", rec.Body)
	}
	if r.Usage.Used != 1 || r.Usage.Limit != 3 || len(r.Usage.Resets) != 10 || !strings.HasSuffix(r.Usage.Resets, "-01") {
		t.Errorf("usage %+v", r.Usage)
	}
	if rec2 := authedReq(e.h, http.MethodGet, "/api/v1/ai/usage", e.tokA, nil); rec2.Code != 200 || !strings.Contains(rec2.Body.String(), `"scans_used":1`) {
		t.Errorf("usage endpoint: %d %s", rec2.Code, rec2.Body)
	}
}

func TestAIReceiptTenantIsolationOfMatching(t *testing.T) {
	e := newAIEnv(t)
	e.prov.raw = ai.RawReceipt{Items: []ai.RawItem{{Name: "B Cola", Qty: fp(1), Unit: "dona", UnitPrice: fp(1), Total: fp(1)},
		{Name: "x 4780000000011", Qty: fp(1), Unit: "dona", UnitPrice: fp(1), Total: fp(1)}}, Total: fp(2)}
	ra := decodeScan(t, e.scan(e.tokA, imgBody(jpegBytes)))
	rb := decodeScan(t, e.scan(e.tokB, imgBody(jpegBytes)))
	for _, m := range ra.Items[0].Matches {
		if strings.HasPrefix(m.Name, "B ") {
			t.Fatalf("shop A saw shop B product: %+v", ra.Items[0].Matches)
		}
	}
	if len(rb.Items[0].Matches) == 0 || rb.Items[0].Matches[0].Name != "B Cola" {
		t.Errorf("shop B: %+v", rb.Items[0].Matches)
	}
	if ra.Items[1].Matches[0].Name != "A Cola" || rb.Items[1].Matches[0].Name != "B Cola" {
		t.Errorf("barcode match crossed shops: %+v / %+v", ra.Items[1].Matches, rb.Items[1].Matches)
	}
	if e.repo.scans[mustShop(t, e.a, e.tokA)] != 1 || e.repo.scans[mustShop(t, e.a, e.tokB)] != 1 {
		t.Errorf("usage is per shop: %v", e.repo.scans)
	}
}

func mustShop(t *testing.T, a *API, tok string) string {
	t.Helper()
	s, ok := a.authenticate(tok)
	if !ok {
		t.Fatal("token")
	}
	return s
}

func TestAIReceiptMathFlags(t *testing.T) {
	e := newAIEnv(t)
	e.prov.raw = ai.RawReceipt{Date: "2020-01-01", Items: []ai.RawItem{{Name: "X", Qty: fp(3), Unit: "dona", UnitPrice: fp(5000), Total: fp(16000)}}, Total: fp(99999)}
	r := decodeScan(t, e.scan(e.tokA, imgBody(jpegBytes)))
	if r.Checks.SumOK || r.Checks.LineMathOK || r.Checks.DateOK || len(r.Items[0].Flags) != 1 || r.Items[0].Flags[0] != "line_math" {
		t.Errorf("%+v", r)
	}
}

func TestAIReceiptQuotaAndCountingOnlyOnSuccess(t *testing.T) {
	e := newAIEnv(t)
	shop := mustShop(t, e.a, e.tokA)
	e.prov.err = ai.ErrProviderFailed
	if rec := e.scan(e.tokA, imgBody(jpegBytes)); rec.Code != 502 || errCode(rec) != "ai_provider_failed" {
		t.Fatalf("%d %s", rec.Code, rec.Body)
	}
	if e.repo.scans[shop] != 0 {
		t.Fatal("failed call must not count")
	}
	e.prov.err = nil
	for i := 1; i <= 3; i++ {
		if rec := e.scan(e.tokA, imgBody(jpegBytes)); rec.Code != 200 {
			t.Fatalf("scan %d: %d %s", i, rec.Code, rec.Body)
		}
	}
	callsBefore := e.prov.calls
	rec := e.scan(e.tokA, imgBody(jpegBytes))
	if rec.Code != 429 {
		t.Fatalf("%d %s", rec.Code, rec.Body)
	}
	r := decodeScan(t, rec)
	if r.Error != "ai_quota_exceeded" || r.Usage.Used != 3 || r.Usage.Limit != 3 || r.Usage.Resets == "" {
		t.Errorf("%+v", r)
	}
	if e.prov.calls != callsBefore {
		t.Error("provider must not be called when over quota")
	}
	// another shop is unaffected, and a per-shop override (tariffs) takes effect
	if rec := e.scan(e.tokB, imgBody(jpegBytes)); rec.Code != 200 {
		t.Errorf("shop B: %d", rec.Code)
	}
	entitlements.SetAIScansResolver(func(s string) (int, bool) { return 50, s == shop })
	t.Cleanup(func() { entitlements.SetAIScansResolver(nil) })
	if rec := e.scan(e.tokA, imgBody(jpegBytes)); rec.Code != 200 {
		t.Errorf("after tariff: %d %s", rec.Code, rec.Body)
	}
}

func TestAIReceiptRateLimit(t *testing.T) {
	e := newAIEnv(t)
	entitlements.SetAIFreeMonthlyLimit(1000)
	for i := 0; i < 6; i++ {
		if rec := e.scan(e.tokA, imgBody(jpegBytes)); rec.Code != 200 {
			t.Fatalf("%d: %d %s", i, rec.Code, rec.Body)
		}
	}
	rec := e.scan(e.tokA, imgBody(jpegBytes))
	if rec.Code != 429 || rec.Header().Get("Retry-After") == "" {
		t.Fatalf("%d %s %v", rec.Code, rec.Body, rec.Header())
	}
	if rec := e.scan(e.tokB, imgBody(jpegBytes)); rec.Code != 200 {
		t.Errorf("other shop limited too: %d", rec.Code)
	}
}

func TestAIReceiptBadInput(t *testing.T) {
	e := newAIEnv(t)
	e.a.AIMaxImageBytes = 1000
	big := append([]byte{0xFF, 0xD8, 0xFF}, bytes.Repeat([]byte{2}, 2000)...)
	png := append([]byte("\x89PNG\r\n\x1a\n"), 1, 2, 3)
	webp := append([]byte("RIFF\x00\x00\x00\x00WEBP"), 1, 2, 3)
	cases := []struct {
		name string
		body []byte
		want string
	}{
		{"no images", []byte(`{"consent":"ai-v1","images":[]}`), "invalid_image"},
		{"not json", []byte(`nope`), "invalid_image"},
		{"bad base64", []byte(`{"consent":"ai-v1","images":[{"mime":"image/jpeg","data_base64":"@@@"}]}`), "invalid_image"},
		{"text file", imgBody([]byte("hello world, not an image")), "invalid_image"},
		{"gif", imgBody([]byte("GIF89a......")), "invalid_image"},
		{"too many", imgBody(jpegBytes, jpegBytes, jpegBytes, jpegBytes), "too_many_images"},
		{"too large", imgBody(big), "image_too_large"},
	}
	for _, c := range cases {
		e.a.signup().push = newHitLimiter(time.Minute)
		rec := e.scan(e.tokA, c.body)
		if rec.Code != 400 || errCode(rec) != c.want {
			t.Errorf("%s: %d %s", c.name, rec.Code, rec.Body)
		}
	}
	if e.prov.calls != 0 {
		t.Error("provider called for invalid input")
	}
	e.a.signup().push = newHitLimiter(time.Minute)
	if rec := e.scan(e.tokA, imgBody(jpegBytes, png, webp)); rec.Code != 200 {
		t.Errorf("3 valid formats: %d %s", rec.Code, rec.Body)
	}
	if rec := authedReq(e.h, http.MethodPost, "/api/v1/ai/receipt", "", imgBody(jpegBytes)); rec.Code != 401 {
		t.Errorf("unauthenticated: %d", rec.Code)
	}
	// total body cap
	e.a.signup().push = newHitLimiter(time.Minute)
	huge := bytes.Repeat([]byte("A"), aiMaxBodyBytes+1024)
	rec := e.scan(e.tokA, []byte(`{"consent":"ai-v1","images":[{"mime":"image/jpeg","data_base64":"`+string(huge)+`"}]}`))
	if rec.Code != 400 || errCode(rec) != "image_too_large" {
		t.Errorf("huge: %d %.100s", rec.Code, rec.Body)
	}
}

func TestAIReceiptProviderErrors(t *testing.T) {
	e := newAIEnv(t)
	entitlements.SetAIFreeMonthlyLimit(1000)
	cases := []struct {
		err    error
		status int
		code   string
	}{
		{ai.ErrBadOutput, 502, "ai_provider_failed"},
		{errors.New("raw provider text with sk-LEAK"), 502, "ai_provider_failed"},
		{ai.ErrTimeout, 504, "ai_timeout"},
		{ai.ErrRateLimited, 503, "ai_busy"},
		{ai.ErrNotConfigured, 503, "ai_not_configured"},
	}
	for _, c := range cases {
		e.prov.err = c.err
		rec := e.scan(e.tokA, imgBody(jpegBytes))
		if rec.Code != c.status || errCode(rec) != c.code || strings.Contains(rec.Body.String(), "LEAK") {
			t.Errorf("%v: %d %s", c.err, rec.Code, rec.Body)
		}
		e.a.signup().push = newHitLimiter(time.Minute) // keep the per-minute limit out of this test
	}
}

func TestAIReceiptNotConfiguredAndJSONStore(t *testing.T) {
	e := newAIEnv(t)
	e.a.AI = nil
	if rec := e.scan(e.tokA, imgBody(jpegBytes)); rec.Code != 503 || errCode(rec) != "ai_not_configured" {
		t.Errorf("%d %s", rec.Code, rec.Body)
	}
	// single-shop JSON store: no usage storage
	ls, err := db.OpenLocal(t.TempDir() + "/s.json")
	if err != nil {
		t.Fatal(err)
	}
	a, _ := licAPI(t, "")
	a.Store = ls
	a.AI = &fakeProvider{raw: goodReceipt()}
	h := a.Routes()
	if rec := authedReq(h, http.MethodPost, "/api/v1/ai/receipt", a.SyncToken, imgBody(jpegBytes)); rec.Code != 501 || errCode(rec) != "ai_requires_postgresql" {
		t.Errorf("receipt: %d %s", rec.Code, rec.Body)
	}
	if rec := authedReq(h, http.MethodGet, "/api/v1/ai/usage", a.SyncToken, nil); rec.Code != 501 || errCode(rec) != "ai_requires_postgresql" {
		t.Errorf("usage: %d %s", rec.Code, rec.Body)
	}
}

func TestAIReceiptNoSecretsOrContentInLogs(t *testing.T) {
	e := newAIEnv(t)
	var buf bytes.Buffer
	log.SetOutput(&buf)
	t.Cleanup(func() { log.SetOutput(os.Stderr) })
	e.prov.raw.Items[0].Name = "TOP-SECRET-ITEM-NAME"
	e.scan(e.tokA, imgBody(jpegBytes))
	e.prov.err = errors.New("boom sk-LEAKED-KEY Secret Supplier")
	e.a.signup().push = newHitLimiter(time.Minute)
	e.scan(e.tokA, imgBody(jpegBytes))
	e.scan(e.tokA, []byte(`{"consent":"ai-v1","images":[{"mime":"image/jpeg","data_base64":"SECRETPAYLOADxx"}]}`))
	out := buf.String()
	if !strings.Contains(out, "[ai] ") {
		t.Fatalf("expected [ai] log lines, got %q", out)
	}
	for _, bad := range []string{"TOP-SECRET-ITEM-NAME", "LEAKED", "Secret Supplier", "SECRETPAYLOAD", e.tokA, base64.StdEncoding.EncodeToString(jpegBytes), mustShop(t, e.a, e.tokA)} {
		if strings.Contains(out, bad) {
			t.Errorf("log leaks %q:\n%s", bad, out)
		}
	}
}

func TestAIReceiptRequiresConsent(t *testing.T) {
	e := newAIEnv(t)
	body := []byte(`{"images":[{"mime":"image/jpeg","data_base64":"AAAA"}]}`)
	rec := e.scan(e.tokA, body)
	if rec.Code != http.StatusBadRequest || !strings.Contains(rec.Body.String(), "ai_consent_required") {
		t.Fatalf("want 400 ai_consent_required, got %d %s", rec.Code, rec.Body.String())
	}
	if e.prov.calls != 0 {
		t.Fatalf("provider must not be called without consent, calls=%d", e.prov.calls)
	}
}
