package handlers

import (
	"context"
	"errors"
	"log"
	"net/http"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/ai"
	"github.com/Vafoyev/baribr-backend/internal/analytics"
	"github.com/Vafoyev/baribr-backend/internal/analytics/aitext"
	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/entitlements"
)

const (
	analyticsPerMinute     = 30
	analyticsDefaultTTL    = 15 * time.Minute
	analyticsMaxEntries    = 32 // cached (shop, window) results (each holds the shop's series)
	analyticsClassifyCalls = 3  // classifier calls (40 names each) per ai=1 request
	analyticsAITimeout     = 70 * time.Second
	analyticsDefaultPage   = 50
	analyticsMaxPage       = 200
)

type analyticsEntry struct {
	mu     sync.Mutex
	at     time.Time
	res    *analytics.Result
	series map[string]*analytics.Series
	narr   *aitext.Narrative
}

func (a *API) analyticsClock() time.Time {
	if a.analyticsNow != nil {
		return a.analyticsNow()
	}
	return time.Now()
}

func (a *API) analyticsTTLValue() time.Duration {
	if a.analyticsTTL > 0 {
		return a.analyticsTTL
	}
	return analyticsDefaultTTL
}

func (a *API) analyticsStore(w http.ResponseWriter) (db.AnalyticsStore, bool) {
	if st, ok := a.Store.(db.AnalyticsStore); ok && a.multiShop() {
		return st, true
	}
	writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "analytics_requires_postgresql"})
	return nil, false
}

// analyticsGate enforces store, plan and rate limit, in that order; it writes the error response itself.
func (a *API) analyticsGate(w http.ResponseWriter, r *http.Request) (db.AnalyticsStore, string, bool) {
	st, ok := a.analyticsStore(w)
	if !ok {
		return nil, "", false
	}
	shop := db.ShopFrom(r.Context())
	if !entitlements.Has(shop, entitlements.FeatureAnalyticsBasic) {
		writeJSON(w, http.StatusForbidden, map[string]string{"error": "plan_required", "feature": entitlements.FeatureAnalyticsBasic})
		return nil, "", false
	}
	if ok, wait := a.signup().push.take("analytics:"+shop, analyticsPerMinute); !ok {
		tooManyRequests(w, wait)
		return nil, "", false
	}
	return st, shop, true
}

func parseWindow(r *http.Request) (int, bool) {
	v := r.URL.Query().Get("window")
	if v == "" {
		return analytics.DefaultWindow, true
	}
	n, err := strconv.Atoi(v)
	if err != nil || n < analytics.MinWindow || n > analytics.MaxWindow {
		return 0, false
	}
	return n, true
}

// analyticsData returns the (cached) analysis of the shop for the window. The entry is returned LOCKED-free but
// immutable afterwards (results are replaced, never mutated), except narr which is guarded by e.mu.
func (a *API) analyticsData(ctx context.Context, st db.AnalyticsStore, shop string, window int, force bool) (*analyticsEntry, error) {
	key := shop + "|" + strconv.Itoa(window)
	a.analyticsMu.Lock()
	if a.analyticsCache == nil {
		a.analyticsCache = map[string]*analyticsEntry{}
	}
	e := a.analyticsCache[key]
	if e == nil {
		if len(a.analyticsCache) >= analyticsMaxEntries {
			a.evictAnalyticsLocked()
		}
		e = &analyticsEntry{}
		a.analyticsCache[key] = e
	}
	a.analyticsMu.Unlock()

	e.mu.Lock()
	defer e.mu.Unlock()
	now := a.analyticsClock()
	if !force && e.res != nil && now.Sub(e.at) < a.analyticsTTLValue() {
		return e, nil
	}
	series, err := st.AnalyticsSeries(ctx, window, now)
	if err != nil {
		return nil, err
	}
	res := analytics.AnalyzeAll(series, analytics.Params{Today: analytics.DayOf(now), Window: window})
	m := make(map[string]*analytics.Series, len(series))
	for i := range series {
		m[series[i].ProductID] = &series[i]
	}
	e.res, e.series, e.at, e.narr = &res, m, now, nil
	return e, nil
}

// evictAnalyticsLocked drops expired entries, then the oldest one if the cache is still full.
func (a *API) evictAnalyticsLocked() {
	now := a.analyticsClock()
	oldestKey, oldest := "", now
	for k, e := range a.analyticsCache {
		if !e.mu.TryLock() {
			continue
		}
		at, has := e.at, e.res != nil
		e.mu.Unlock()
		if !has || now.Sub(at) >= a.analyticsTTLValue() {
			delete(a.analyticsCache, k)
			continue
		}
		if at.Before(oldest) || oldestKey == "" {
			oldestKey, oldest = k, at
		}
	}
	if len(a.analyticsCache) >= analyticsMaxEntries && oldestKey != "" {
		delete(a.analyticsCache, oldestKey)
	}
}

func analyticsFail(w http.ResponseWriter, shop, what string) {
	log.Printf("[analytics] %s failed shop=%s", what, aiShopTag(shop))
	writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
}

// listItem trims the heavy parts of a product analysis for list responses.
func listItem(p analytics.ProductAnalysis) analytics.ProductAnalysis {
	p.WeekdayIndex = nil
	if p.Promo != nil {
		c := *p.Promo
		c.WhatIfLow, c.WhatIfHigh = nil, nil
		p.Promo = &c
	}
	return p
}

var validStatuses = map[string]bool{
	analytics.StatusFast: true, analytics.StatusNormal: true, analytics.StatusSlow: true, analytics.StatusStagnant: true,
	analytics.StatusDead: true, analytics.StatusInsufficient: true,
}

func sortKey(p *analytics.ProductAnalysis, key string) (float64, bool) {
	opt := func(v *float64) (float64, bool) {
		if v == nil {
			return 0, false
		}
		return *v, true
	}
	switch key {
	case "profit":
		return float64(p.Profit), true
	case "revenue":
		return float64(p.Revenue), true
	case "velocity":
		return p.Velocity, true
	case "stock_value":
		return float64(p.StockValue), true
	case "cover":
		return opt(p.DaysOfCover)
	case "margin":
		return opt(p.MarginPct)
	case "cycle":
		return opt(p.OwnCycleDays)
	case "days_since_last_sale":
		if p.DaysSinceLast == nil {
			return 0, false
		}
		return float64(*p.DaysSinceLast), true
	}
	return 0, true
}

func intParam(r *http.Request, name string, def, min, max int) (int, bool) {
	v := r.URL.Query().Get(name)
	if v == "" {
		return def, true
	}
	n, err := strconv.Atoi(v)
	if err != nil || n < min || n > max {
		return 0, false
	}
	return n, true
}

// handleAnalyticsProducts: GET /api/v1/analytics/products.
func (a *API) handleAnalyticsProducts(w http.ResponseWriter, r *http.Request) {
	st, shop, ok := a.analyticsGate(w, r)
	if !ok {
		return
	}
	window, ok := parseWindow(r)
	if !ok {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_window"})
		return
	}
	q := r.URL.Query()
	sortBy := q.Get("sort")
	if sortBy == "" {
		sortBy = "profit"
	}
	allowedSort := map[string]bool{"profit": true, "revenue": true, "velocity": true, "stock_value": true, "cover": true, "margin": true, "cycle": true, "days_since_last_sale": true, "name": true}
	if !allowedSort[sortBy] {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_sort"})
		return
	}
	order := q.Get("order")
	if order == "" {
		order = "desc"
		if sortBy == "name" || sortBy == "cover" {
			order = "asc"
		}
	}
	if order != "asc" && order != "desc" {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_order"})
		return
	}
	statuses := map[string]bool{}
	if sv := q.Get("status"); sv != "" {
		for _, s := range strings.Split(sv, ",") {
			s = strings.TrimSpace(s)
			if !validStatuses[s] {
				writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_status"})
				return
			}
			statuses[s] = true
		}
	}
	limit, ok1 := intParam(r, "limit", analyticsDefaultPage, 1, analyticsMaxPage)
	offset, ok2 := intParam(r, "offset", 0, 0, 1<<30)
	if !ok1 || !ok2 {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_paging"})
		return
	}
	needle := strings.ToLower(strings.TrimSpace(q.Get("q")))

	e, err := a.analyticsData(r.Context(), st, shop, window, false)
	if err != nil {
		analyticsFail(w, shop, "products")
		return
	}
	var items []analytics.ProductAnalysis
	for _, p := range e.res.Products {
		if len(statuses) > 0 && !statuses[p.Status] {
			continue
		}
		if needle != "" && !strings.Contains(strings.ToLower(p.Name), needle) {
			continue
		}
		items = append(items, p)
	}
	sort.SliceStable(items, func(i, j int) bool {
		if sortBy == "name" {
			if order == "asc" {
				return strings.ToLower(items[i].Name) < strings.ToLower(items[j].Name)
			}
			return strings.ToLower(items[i].Name) > strings.ToLower(items[j].Name)
		}
		vi, oi := sortKey(&items[i], sortBy)
		vj, oj := sortKey(&items[j], sortBy)
		if oi != oj { // missing values always last
			return oi
		}
		if vi == vj {
			return items[i].ProductID < items[j].ProductID
		}
		if order == "asc" {
			return vi < vj
		}
		return vi > vj
	})
	total := len(items)
	if offset > total {
		offset = total
	}
	end := offset + limit
	if end > total {
		end = total
	}
	page := make([]analytics.ProductAnalysis, 0, end-offset)
	for _, p := range items[offset:end] {
		page = append(page, listItem(p))
	}
	writeJSON(w, http.StatusOK, map[string]any{
		"window_days": window, "generated_at": e.at.UTC().Format(time.RFC3339),
		"total": total, "limit": limit, "offset": offset, "items": page,
	})
}

// handleAnalyticsProduct: GET /api/v1/analytics/products/{id}.
func (a *API) handleAnalyticsProduct(w http.ResponseWriter, r *http.Request) {
	st, shop, ok := a.analyticsGate(w, r)
	if !ok {
		return
	}
	window, ok := parseWindow(r)
	if !ok {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_window"})
		return
	}
	e, err := a.analyticsData(r.Context(), st, shop, window, false)
	if err != nil {
		analyticsFail(w, shop, "product")
		return
	}
	id := r.PathValue("id")
	for _, p := range e.res.Products {
		if p.ProductID != id {
			continue
		}
		ins := []analytics.Insight{}
		for _, i := range e.res.Insights {
			if i.ProductID == id {
				ins = append(ins, i)
			}
		}
		writeJSON(w, http.StatusOK, map[string]any{"window_days": window, "generated_at": e.at.UTC().Format(time.RFC3339), "product": p, "insights": ins})
		return
	}
	writeJSON(w, http.StatusNotFound, map[string]string{"error": "not_found"})
}

// handleAnalyticsWhatIf: GET /api/v1/analytics/whatif?product_id=&price=&window=.
func (a *API) handleAnalyticsWhatIf(w http.ResponseWriter, r *http.Request) {
	st, shop, ok := a.analyticsGate(w, r)
	if !ok {
		return
	}
	window, ok := parseWindow(r)
	if !ok {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_window"})
		return
	}
	pid := strings.TrimSpace(r.URL.Query().Get("product_id"))
	price, err := strconv.ParseInt(r.URL.Query().Get("price"), 10, 64)
	if pid == "" {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "product_id_required"})
		return
	}
	if err != nil || price <= 0 || price > 1_000_000_000 {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_price"})
		return
	}
	e, derr := a.analyticsData(r.Context(), st, shop, window, false)
	if derr != nil {
		analyticsFail(w, shop, "whatif")
		return
	}
	s := e.series[pid]
	if s == nil {
		writeJSON(w, http.StatusNotFound, map[string]string{"error": "not_found"})
		return
	}
	res := analytics.WhatIf(*s, analytics.Params{Today: analytics.DayOf(e.at), Window: window}, price)
	writeJSON(w, http.StatusOK, res)
}

// handleAnalyticsInsights: GET /api/v1/analytics/insights.
func (a *API) handleAnalyticsInsights(w http.ResponseWriter, r *http.Request) {
	st, shop, ok := a.analyticsGate(w, r)
	if !ok {
		return
	}
	window, ok := parseWindow(r)
	if !ok {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_window"})
		return
	}
	limit, ok := intParam(r, "limit", analyticsDefaultPage, 1, analyticsMaxPage)
	aiv := r.URL.Query().Get("ai")
	if !ok || (aiv != "" && aiv != "0" && aiv != "1") {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_params"})
		return
	}
	types := map[string]bool{}
	if tv := r.URL.Query().Get("type"); tv != "" {
		for _, t := range strings.Split(tv, ",") {
			types[strings.TrimSpace(t)] = true
		}
	}
	e, err := a.analyticsData(r.Context(), st, shop, window, false)
	if err != nil {
		analyticsFail(w, shop, "insights")
		return
	}
	out := map[string]any{"window_days": window}
	if aiv == "1" {
		// A photo-less, aggregated-facts call can take two provider attempts per call: lift the server timeouts.
		rc := http.NewResponseController(w)
		_ = rc.SetWriteDeadline(time.Now().Add(analyticsAITimeout*time.Duration(analyticsClassifyCalls+1) + 20*time.Second))
		var narr aitext.Narrative
		e, narr = a.analyticsNarrative(r.Context(), st, shop, window, e)
		out["narrative"] = narr
	}
	res := e.res
	var list []analytics.Insight
	for _, i := range res.Insights {
		if len(types) > 0 && !types[i.Type] {
			continue
		}
		list = append(list, i)
	}
	total := len(list)
	if len(list) > limit {
		list = list[:limit]
	}
	if list == nil {
		list = []analytics.Insight{}
	}
	out["generated_at"] = e.at.UTC().Format(time.RFC3339)
	out["total"] = total
	out["insights"] = list
	out["summary"] = res.Summary
	writeJSON(w, http.StatusOK, out)
}

// analyticsNarrative runs the optional AI part: classify unclassified names (cached, a few calls per request),
// then the narrative with the verifier. Every failure degrades to the template narrative with ai_status.
func (a *API) analyticsNarrative(ctx context.Context, st db.AnalyticsStore, shop string, window int, e *analyticsEntry) (*analyticsEntry, aitext.Narrative) {
	start := time.Now()
	template := func(status string) (*analyticsEntry, aitext.Narrative) {
		n := aitext.TemplateNarrative(*e.res, aitext.MaxActions)
		n.AIStatus = status
		return e, n
	}
	if !entitlements.Has(shop, entitlements.FeatureAnalyticsAI) {
		return template("plan_required")
	}
	if a.AI == nil {
		return template("disabled")
	}
	e.mu.Lock()
	cached := e.narr
	e.mu.Unlock()
	if cached != nil {
		return e, *cached
	}
	// the text-call counter: failures of the counter itself must not break the page
	now := time.Now()
	used, err := st.AITextCallsUsed(ctx, now)
	if err != nil {
		aiLog(shop, start, ai.Usage{}, "analytics_usage_error")
		return template("failed")
	}
	limit := entitlements.AITextCallsLimit(shop)
	record := func(u ai.Usage) {
		if _, err := st.AIRecordTextCall(db.WithShop(context.Background(), shop), now, u.PromptTokens, u.CompletionTokens); err != nil {
			log.Printf("[analytics] text usage write failed shop=%s", aiShopTag(shop))
		}
		used++
	}

	actx, cancel := context.WithTimeout(ctx, analyticsAITimeout*time.Duration(analyticsClassifyCalls+1))
	defer cancel()

	// 1. classify names that have no cached class yet (names only)
	classified := 0
	if used < limit {
		pending, perr := st.UnclassifiedProducts(ctx, analyticsClassifyCalls*aitext.MaxClassifyBatch)
		if perr != nil {
			pending = nil
		}
		for off := 0; off < len(pending) && used < limit; off += aitext.MaxClassifyBatch {
			end := off + aitext.MaxClassifyBatch
			if end > len(pending) {
				end = len(pending)
			}
			items := make([]aitext.ClassItem, 0, end-off)
			names := map[string]string{}
			for _, p := range pending[off:end] {
				items = append(items, aitext.ClassItem{ProductID: p.ID, Name: p.Name})
				names[p.ID] = p.Name
			}
			res, u, cerr := aitext.ClassifyBatch(actx, a.AI, items)
			if cerr != nil && !errors.Is(cerr, ai.ErrBadOutput) {
				aiLog(shop, start, u, "analytics_classify_failed")
				break
			}
			record(u)
			rows := make([]db.ProductClass, 0, len(res))
			for _, c := range res {
				rows = append(rows, db.ProductClass{ProductID: c.ProductID, Name: names[c.ProductID], Class: c.Class, Category: c.Category, Source: "ai"})
			}
			if serr := st.SaveProductClasses(ctx, rows); serr != nil {
				log.Printf("[analytics] class save failed shop=%s", aiShopTag(shop))
				break
			}
			classified += len(rows)
		}
	}
	if classified > 0 { // expiry estimates change: recompute with the new classes
		if ne, rerr := a.analyticsData(ctx, st, shop, window, true); rerr == nil {
			e = ne
		}
	}

	// 2. the narrative over the computed insights
	if len(e.res.Insights) == 0 {
		n := aitext.TemplateNarrative(*e.res, aitext.MaxActions)
		n.AIStatus = "ok"
		return e, n
	}
	if used >= limit {
		aiLog(shop, start, ai.Usage{}, "analytics_quota_exceeded")
		return template("quota_exceeded")
	}
	narr, u, nerr := aitext.GenerateNarrative(actx, a.AI, *e.res, aitext.MaxActions)
	if narr.AIStatus != "failed" {
		record(u) // the provider answered (even if the verifier then rejected the text)
	}
	if nerr != nil {
		aiLog(shop, start, u, "analytics_"+narr.AIStatus)
	} else {
		aiLog(shop, start, u, "analytics_ok")
	}
	if narr.AIStatus != "failed" {
		e.mu.Lock()
		e.narr = &narr
		e.mu.Unlock()
	}
	return e, narr
}
