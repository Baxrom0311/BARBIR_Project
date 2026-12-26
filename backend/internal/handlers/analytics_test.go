package handlers

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/ai"
	"github.com/Vafoyev/baribr-backend/internal/analytics"
	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/entitlements"
)

var anNow = time.Date(2026, 12, 19, 12, 0, 0, 0, time.UTC)

// analyticsRepo is an in-memory AnalyticsStore (the PostgreSQL implementation is tested in internal/db).
type analyticsRepo struct {
	*aiRepo
	mu         sync.Mutex
	loads      int
	shopsSeen  map[string]bool
	textCalls  map[string]int
	classes    map[string][]db.ProductClass
	classifyOK bool
}

func shopSeries(shop string, today int) []analytics.Series {
	mk := func(id, name string, stock int64, f func(ago int) int64) analytics.Series {
		s := analytics.Series{ProductID: id, Name: name, CostPrice: 600, SalePrice: 1000, Stock: stock, PackQty: 1}
		for ago := 90; ago >= 1; ago-- {
			if q := f(ago); q > 0 {
				s.Sales = append(s.Sales, analytics.SaleDay{Day: today - ago, Qty: q, Revenue: q * 1000, Cost: q * 600})
			}
		}
		s.Intakes = []analytics.Intake{{Day: today - 200, Qty: 5000, UnitCost: 600}}
		for _, x := range s.Sales {
			s.HasLastSale = true
			if x.Day > s.LastSaleDay {
				s.LastSaleDay = x.Day
			}
		}
		return s
	}
	return []analytics.Series{
		mk("cola-"+shop, "Cola "+shop, 12, func(int) int64 { return 5 }),
		mk("dead-"+shop, "Dead "+shop, 40, func(ago int) int64 {
			if ago > 70 {
				return 2
			}
			return 0
		}),
		mk("new-"+shop, "New "+shop, 5, func(ago int) int64 {
			if ago <= 2 {
				return 1
			}
			return 0
		}),
	}
}

func (r *analyticsRepo) AnalyticsSeries(ctx context.Context, window int, now time.Time) ([]analytics.Series, error) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.loads++
	shop := db.ShopFrom(ctx)
	r.shopsSeen[shop] = true
	return shopSeries(shop, analytics.DayOf(now)), nil
}
func (r *analyticsRepo) UnclassifiedProducts(ctx context.Context, limit int) ([]db.UnclassifiedProduct, error) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if len(r.classes[db.ShopFrom(ctx)]) > 0 {
		return nil, nil
	}
	return []db.UnclassifiedProduct{{ID: "cola-x", Name: "Cola X"}}, nil
}
func (r *analyticsRepo) SaveProductClasses(ctx context.Context, rows []db.ProductClass) error {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.classes[db.ShopFrom(ctx)] = append(r.classes[db.ShopFrom(ctx)], rows...)
	return nil
}
func (r *analyticsRepo) AITextCallsUsed(ctx context.Context, _ time.Time) (int, error) {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.textCalls[db.ShopFrom(ctx)], nil
}
func (r *analyticsRepo) AIRecordTextCall(ctx context.Context, _ time.Time, _, _ int64) (int, error) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.textCalls[db.ShopFrom(ctx)]++
	return r.textCalls[db.ShopFrom(ctx)], nil
}

type anEnv struct {
	a    *API
	h    http.Handler
	repo *analyticsRepo
	prov *fakeProvider
	tokA string
	tokB string
	now  time.Time
}

func newAnEnv(t *testing.T) *anEnv {
	t.Helper()
	entitlements.SetFeatureResolver(nil)
	entitlements.SetAITextCallsLimit(entitlements.DefaultAITextCallsLimit)
	t.Cleanup(func() {
		entitlements.SetFeatureResolver(nil)
		entitlements.SetAITextCallsLimit(entitlements.DefaultAITextCallsLimit)
	})
	repo := &analyticsRepo{aiRepo: &aiRepo{shopRepo: newShopRepo(t), scans: map[string]int{}, toks: map[string]int64{}},
		shopsSeen: map[string]bool{}, textCalls: map[string]int{}, classes: map[string][]db.ProductClass{}}
	a, _ := licAPI(t, "")
	a.Store = repo
	prov := &fakeProvider{}
	a.AI = prov
	e := &anEnv{a: a, repo: repo, prov: prov, now: anNow,
		tokA: a.License.MintSyncToken("BARI-AAAA-AAAA-AAAA-AAAA"), tokB: a.License.MintSyncToken("trial-device-b")}
	a.analyticsNow = func() time.Time { return e.now }
	e.h = a.Routes()
	return e
}

func (e *anEnv) get(tok, path string) *httptest.ResponseRecorder {
	return authedReq(e.h, http.MethodGet, path, tok, nil)
}

func anDecode(t *testing.T, rec *httptest.ResponseRecorder, v any) {
	t.Helper()
	if err := json.Unmarshal(rec.Body.Bytes(), v); err != nil {
		t.Fatalf("decode %q: %v", rec.Body.String(), err)
	}
}

type listResp struct {
	Total int `json:"total"`
	Items []struct {
		ProductID string `json:"product_id"`
		Name      string `json:"name"`
		Status    string `json:"status"`
		Revenue   int64  `json:"revenue"`
	} `json:"items"`
}

func TestAnalyticsProductsTenantIsolationSortFilterPaging(t *testing.T) {
	e := newAnEnv(t)
	var la, lb listResp
	rec := e.get(e.tokA, "/api/v1/analytics/products")
	if rec.Code != 200 {
		t.Fatal(rec.Code, rec.Body.String())
	}
	anDecode(t, rec, &la)
	anDecode(t, e.get(e.tokB, "/api/v1/analytics/products"), &lb)
	if la.Total != 3 || lb.Total != 3 {
		t.Fatalf("totals %d %d", la.Total, lb.Total)
	}
	suffixA := strings.TrimPrefix(la.Items[0].ProductID, strings.Split(la.Items[0].ProductID, "-")[0]+"-")
	for _, it := range la.Items {
		if !strings.HasSuffix(it.ProductID, suffixA) {
			t.Fatalf("foreign product in shop A list: %s", it.ProductID)
		}
	}
	for _, it := range lb.Items {
		if strings.HasSuffix(it.ProductID, suffixA) {
			t.Fatalf("shop A product in shop B list: %s", it.ProductID)
		}
	}
	if len(e.repo.shopsSeen) != 2 {
		t.Fatalf("each shop must be loaded under its own id: %v", e.repo.shopsSeen)
	}
	// default sort = profit desc: cola (5/day) first
	if !strings.HasPrefix(la.Items[0].ProductID, "cola-") {
		t.Fatalf("sort: %+v", la.Items)
	}
	// status filter + name sort + paging
	var dead listResp
	anDecode(t, e.get(e.tokA, "/api/v1/analytics/products?status=dead"), &dead)
	if dead.Total != 1 || !strings.HasPrefix(dead.Items[0].ProductID, "dead-") {
		t.Fatalf("dead filter: %+v", dead)
	}
	var page listResp
	anDecode(t, e.get(e.tokA, "/api/v1/analytics/products?sort=name&order=asc&limit=1&offset=1"), &page)
	if page.Total != 3 || len(page.Items) != 1 || !strings.HasPrefix(page.Items[0].Name, "Dead") {
		t.Fatalf("paging: %+v", page)
	}
	for _, bad := range []string{"window=3", "window=999", "window=abc", "sort=nope", "status=zzz", "limit=0", "limit=500", "order=up"} {
		if rec := e.get(e.tokA, "/api/v1/analytics/products?"+bad); rec.Code != 400 {
			t.Errorf("%s -> %d", bad, rec.Code)
		}
	}
	if rec := authedReq(e.h, http.MethodGet, "/api/v1/analytics/products", "", nil); rec.Code != 401 {
		t.Errorf("unauthenticated: %d", rec.Code)
	}
}

func TestAnalyticsProductDetailAndForeignID(t *testing.T) {
	e := newAnEnv(t)
	var l listResp
	anDecode(t, e.get(e.tokA, "/api/v1/analytics/products"), &l)
	own := l.Items[0].ProductID
	rec := e.get(e.tokA, "/api/v1/analytics/products/"+own)
	if rec.Code != 200 {
		t.Fatal(rec.Code, rec.Body.String())
	}
	var d struct {
		Product  analytics.ProductAnalysis `json:"product"`
		Insights []analytics.Insight       `json:"insights"`
	}
	anDecode(t, rec, &d)
	if d.Product.ProductID != own || d.Product.OwnCycleDays == nil || len(d.Product.WeekdayIndex) != 7 {
		t.Fatalf("detail incomplete: %+v", d.Product)
	}
	// the same id under the OTHER shop is a different (or missing) product
	if rec := e.get(e.tokB, "/api/v1/analytics/products/"+own); rec.Code != 404 {
		t.Fatalf("foreign id: %d", rec.Code)
	}
}

func TestAnalyticsInsightsCacheAndFilter(t *testing.T) {
	e := newAnEnv(t)
	rec := e.get(e.tokA, "/api/v1/analytics/insights?limit=50")
	if rec.Code != 200 {
		t.Fatal(rec.Code, rec.Body.String())
	}
	var r struct {
		Total     int                 `json:"total"`
		Insights  []analytics.Insight `json:"insights"`
		Narrative *json.RawMessage    `json:"narrative"`
	}
	anDecode(t, rec, &r)
	if r.Total == 0 || r.Narrative != nil {
		t.Fatalf("%+v", r)
	}
	types := map[string]bool{}
	for _, i := range r.Insights {
		types[i.Type] = true
		if !strings.HasSuffix(i.ProductID, strings.TrimPrefix(r.Insights[0].ProductID, strings.Split(r.Insights[0].ProductID, "-")[0])) {
			t.Fatalf("foreign insight %s", i.ProductID)
		}
	}
	if !types[analytics.InsReorderSoon] || !types[analytics.InsDeadStock] {
		t.Fatalf("types %v", types)
	}
	var f struct {
		Total    int                 `json:"total"`
		Insights []analytics.Insight `json:"insights"`
	}
	anDecode(t, e.get(e.tokA, "/api/v1/analytics/insights?type=dead_stock"), &f)
	if f.Total != 1 || f.Insights[0].Type != analytics.InsDeadStock {
		t.Fatalf("type filter %+v", f)
	}
	anDecode(t, e.get(e.tokA, "/api/v1/analytics/insights?limit=1"), &f)
	if len(f.Insights) != 1 || f.Total < 2 {
		t.Fatalf("limit %+v", f)
	}
	// cache: the three calls above hit the store once; after 15 minutes it reloads
	if e.repo.loads != 1 {
		t.Fatalf("loads %d", e.repo.loads)
	}
	e.get(e.tokA, "/api/v1/analytics/insights?window=30") // other window = other entry
	if e.repo.loads != 2 {
		t.Fatalf("loads %d", e.repo.loads)
	}
	e.now = e.now.Add(16 * time.Minute)
	e.get(e.tokA, "/api/v1/analytics/insights")
	if e.repo.loads != 3 {
		t.Fatalf("expired entry must reload: %d", e.repo.loads)
	}
}

func classifyReply(user string) string {
	return `{"items":[{"i":1,"category":"Ichimliklar","shelf_life_class":"long_6m_plus"}]}`
}

func TestAnalyticsAINarrativeAndQuota(t *testing.T) {
	e := newAnEnv(t)
	e.prov.textFn = func(sys, user string) (string, ai.Usage, error) {
		u := ai.Usage{PromptTokens: 100, CompletionTokens: 20}
		if strings.Contains(user, `"items":[{"i":1`) {
			if strings.Contains(user, "cola-x") {
				t.Errorf("product ids must not be sent to the classifier: %s", user)
			}
			return classifyReply(user), u, nil
		}
		if strings.Contains(user, "cola-") || strings.Contains(user, "dead-") {
			t.Errorf("narrative facts must not carry real product ids: %.200s", user)
		}
		return `{"summary":"Qisqa xulosa: ba'zi mahsulotlar e'tibor talab qiladi.","actions":[{"ref":"p1","text":"Birinchi mahsulotni tekshiring."}]}`, u, nil
	}
	type resp struct {
		Narrative struct {
			Source   string `json:"source"`
			AIStatus string `json:"ai_status"`
			Summary  string `json:"summary"`
			Actions  []struct {
				ProductID string `json:"product_id"`
				Text      string
			} `json:"actions"`
		} `json:"narrative"`
	}
	var r resp
	rec := e.get(e.tokA, "/api/v1/analytics/insights?ai=1")
	if rec.Code != 200 {
		t.Fatal(rec.Code, rec.Body.String())
	}
	anDecode(t, rec, &r)
	if r.Narrative.Source != "ai" || r.Narrative.AIStatus != "ok" || len(r.Narrative.Actions) != 1 || r.Narrative.Actions[0].ProductID == "" {
		t.Fatalf("%+v", r.Narrative)
	}
	shopCounts := 0
	for _, n := range e.repo.textCalls {
		shopCounts += n
	}
	if shopCounts != 2 || e.prov.textCalls != 2 {
		t.Fatalf("1 classify + 1 narrative expected, counted %d provider %d", shopCounts, e.prov.textCalls)
	}
	var saved int
	for _, c := range e.repo.classes {
		saved += len(c)
	}
	if saved != 1 {
		t.Fatalf("classes saved %d", saved)
	}
	if e.repo.loads != 2 { // initial load + recompute after new classes
		t.Fatalf("loads %d", e.repo.loads)
	}
	// second call is served from the narrative cache: no new AI calls
	e.get(e.tokA, "/api/v1/analytics/insights?ai=1")
	if e.prov.textCalls != 2 {
		t.Fatalf("narrative not cached: %d", e.prov.textCalls)
	}
	// other shop has its own quota counter
	e.get(e.tokB, "/api/v1/analytics/insights?ai=1")
	if len(e.repo.textCalls) != 2 {
		t.Fatalf("per-shop counters: %v", e.repo.textCalls)
	}
	// the scan quota (receipts) is untouched
	if len(e.repo.scans) != 0 {
		t.Fatal("analytics must not consume receipt scans")
	}
}

func TestAnalyticsAIDegradesSilently(t *testing.T) {
	status := func(e *anEnv, tok string) (string, string) {
		rec := e.get(tok, "/api/v1/analytics/insights?ai=1")
		if rec.Code != 200 {
			t.Fatalf("ai failure must not fail the request: %d %s", rec.Code, rec.Body.String())
		}
		var r struct {
			Narrative struct {
				Source   string `json:"source"`
				AIStatus string `json:"ai_status"`
				Summary  string `json:"summary"`
			} `json:"narrative"`
			Insights []analytics.Insight `json:"insights"`
		}
		anDecode(t, rec, &r)
		if r.Narrative.Summary == "" || len(r.Insights) == 0 {
			t.Fatalf("template content missing: %+v", r)
		}
		return r.Narrative.Source, r.Narrative.AIStatus
	}
	// provider failure
	e := newAnEnv(t)
	if s, st := status(e, e.tokA); s != "template" || st != "failed" {
		t.Fatalf("failed: %s %s", s, st)
	}
	// invented number
	e = newAnEnv(t)
	e.prov.textFn = func(_, user string) (string, ai.Usage, error) {
		if strings.Contains(user, `"items":[{"i":1`) {
			return `{"items":[]}`, ai.Usage{}, nil
		}
		return `{"summary":"Foyda 987654321 so'm bo'ldi.","actions":[{"ref":"p1","text":"x"}]}`, ai.Usage{PromptTokens: 1}, nil
	}
	if s, st := status(e, e.tokA); s != "template" || st != "verification_failed" {
		t.Fatalf("invented: %s %s", s, st)
	}
	// quota: limit 1 is consumed by the classifier, the narrative is refused
	e = newAnEnv(t)
	entitlements.SetAITextCallsLimit(1)
	e.prov.textFn = func(_, user string) (string, ai.Usage, error) {
		if strings.Contains(user, `"items":[{"i":1`) {
			return classifyReply(user), ai.Usage{PromptTokens: 1}, nil
		}
		t.Error("narrative must not be requested over quota")
		return "", ai.Usage{}, ai.ErrProviderFailed
	}
	if s, st := status(e, e.tokA); s != "template" || st != "quota_exceeded" {
		t.Fatalf("quota: %s %s", s, st)
	}
	// no provider
	e = newAnEnv(t)
	e.a.AI = nil
	if s, st := status(e, e.tokA); s != "template" || st != "disabled" {
		t.Fatalf("disabled: %s %s", s, st)
	}
	// plan without analytics_ai: base analytics still work
	e = newAnEnv(t)
	entitlements.SetFeatureResolver(func(_, f string) (bool, bool) { return f != entitlements.FeatureAnalyticsAI, true })
	if s, st := status(e, e.tokA); s != "template" || st != "plan_required" {
		t.Fatalf("plan: %s %s", s, st)
	}
	if e.prov.textCalls != 0 {
		t.Fatal("no provider call without the plan")
	}
}

func TestAnalyticsPlanGateRateLimitAndNonPostgres(t *testing.T) {
	e := newAnEnv(t)
	entitlements.SetFeatureResolver(func(_, f string) (bool, bool) { return f != entitlements.FeatureAnalyticsBasic, true })
	for _, p := range []string{"/api/v1/analytics/products", "/api/v1/analytics/insights", "/api/v1/analytics/whatif?product_id=x&price=1", "/api/v1/analytics/products/x"} {
		rec := e.get(e.tokA, p)
		if rec.Code != 403 || !strings.Contains(rec.Body.String(), `"plan_required"`) || !strings.Contains(rec.Body.String(), `"feature":"analytics_basic"`) {
			t.Errorf("%s: %d %s", p, rec.Code, rec.Body.String())
		}
	}
	entitlements.SetFeatureResolver(nil)
	var last int
	for i := 0; i < 31; i++ {
		last = e.get(e.tokA, "/api/v1/analytics/insights").Code
	}
	if last != 429 {
		t.Fatalf("31st request in a minute: %d", last)
	}
	if rec := e.get(e.tokB, "/api/v1/analytics/insights"); rec.Code != 200 {
		t.Fatalf("limit is per shop: %d", rec.Code)
	}
	// JSON store
	e2 := newAnEnv(t)
	e2.a.Store = newShopRepo(t)
	if rec := e2.get(e2.tokA, "/api/v1/analytics/products"); rec.Code != 501 {
		t.Fatalf("non-postgres: %d", rec.Code)
	}
}

func TestAnalyticsWhatIfEndpoint(t *testing.T) {
	e := newAnEnv(t)
	var l listResp
	anDecode(t, e.get(e.tokA, "/api/v1/analytics/products?status=normal,fast,slow"), &l)
	if len(l.Items) == 0 {
		t.Fatal("no analysable product")
	}
	id := l.Items[0].ProductID
	rec := e.get(e.tokA, fmt.Sprintf("/api/v1/analytics/whatif?product_id=%s&price=1100", id))
	if rec.Code != 200 {
		t.Fatal(rec.Code, rec.Body.String())
	}
	var w analytics.WhatIfResult
	anDecode(t, rec, &w)
	if w.Status != analytics.WhatIfOK || w.UnitsPerDay == nil || w.UnitsPerDay.Low > w.UnitsPerDay.High || len(w.Assumptions) == 0 || w.Confidence == "" {
		t.Fatalf("%+v", w)
	}
	// the cold-start product is refused, not guessed
	anDecode(t, e.get(e.tokA, "/api/v1/analytics/products?status=insufficient_data"), &l)
	var thin analytics.WhatIfResult
	anDecode(t, e.get(e.tokA, "/api/v1/analytics/whatif?product_id="+l.Items[0].ProductID+"&price=1100"), &thin)
	if thin.Status != analytics.WhatIfInsufficient {
		t.Fatalf("thin: %+v", thin)
	}
	for path, want := range map[string]int{
		"/api/v1/analytics/whatif?product_id=" + id + "&price=0":            400,
		"/api/v1/analytics/whatif?product_id=" + id + "&price=abc":          400,
		"/api/v1/analytics/whatif?price=100":                                400,
		"/api/v1/analytics/whatif?product_id=zzz&price=100":                 404,
		"/api/v1/analytics/whatif?product_id=" + id + "&price=100&window=2": 400,
	} {
		if rec := e.get(e.tokA, path); rec.Code != want {
			t.Errorf("%s -> %d want %d", path, rec.Code, want)
		}
	}
	// the other shop cannot price a product of this shop
	if rec := e.get(e.tokB, "/api/v1/analytics/whatif?product_id="+id+"&price=1100"); rec.Code != 404 {
		t.Fatalf("foreign product: %d", rec.Code)
	}
}
