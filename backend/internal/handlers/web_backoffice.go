package handlers

import (
	"context"
	"encoding/json"
	"errors"
	"log"
	"net/http"
	"regexp"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Owner web back-office: /api/v1/web/shops/{shop_id}/... (docs/research/web-backoffice.md).
//
// Authentication is the website cookie (webAuth, CSRF guard on writes); ownedShop then checks that the shop is
// linked to the logged-in account (404 otherwise, never 403) and puts the shop into the request context, so every
// store call below is scoped to that shop and fails closed without it.
//
// Writes never touch the projected tables directly: each one is ONE sync event of a type the kassas already apply
// (product_upsert, stock_adjust, stock_intake, writeoff, supplier_tx, customer_debt_tx, staff_upsert,
// business_modules, handover_accept), processed by the same ProcessSyncBatch as a kassa push. The device id is
// "web:<account id>", so every kassa pulls the change. Stock only ever moves by deltas (+N / -N, intake, write-off):
// the web has no "set stock to X".

const (
	webActor          = "Egasi (veb)"
	webMaxMoney       = int64(1_000_000_000_000) // 1 trillion so'm: far above any real price or payment
	webMaxQty         = int64(100_000_000)       // desktop MAX_INTAKE_QTY
	webMaxPeriodDays  = 366
	webSalesPage      = 50
	webSalesMaxPage   = 200
	webProductsPage   = 100
	webProductsMaxPag = 500
	webExportMaxRows  = 50000
	webBodyBytes      = 16 << 10
)

var (
	webZone             = time.FixedZone("Asia/Tashkent", 5*60*60)
	errWebEventRejected = errors.New("event_rejected")
	webDateRe           = regexp.MustCompile(`^\d{4}-\d{2}-\d{2}$`)
	webPhoneRe          = regexp.MustCompile(`^\+998\d{9}$`)
)

// webShop wraps a handler that works on one of the account's shops.
func (a *API) webShop(next func(http.ResponseWriter, *http.Request, *webSess)) http.HandlerFunc {
	return a.webAuth(func(w http.ResponseWriter, r *http.Request, s *webSess) {
		ctx, ok := a.ownedShop(w, r, s)
		if !ok {
			return
		}
		next(w, r.WithContext(ctx), s)
	})
}

// webShopH reuses a shop-token handler (it reads the shop from the context only) behind the website session.
func (a *API) webShopH(h http.HandlerFunc) http.HandlerFunc {
	return a.webShop(func(w http.ResponseWriter, r *http.Request, _ *webSess) { h(w, r) })
}

func (a *API) registerBackofficeRoutes(handle func(string, func(http.ResponseWriter, *http.Request))) {
	const p = "/api/v1/web/shops/{shop_id}"
	handle("GET "+p+"/dashboard", a.webShop(a.handleWebDashboard))
	handle("GET "+p+"/sales", a.webShop(a.handleWebSales))
	handle("GET "+p+"/sales/{id}", a.webShop(a.handleWebSale))
	handle("GET "+p+"/products", a.webShop(a.handleWebProducts))
	handle("POST "+p+"/products", a.webShop(a.handleWebCreateProduct))
	handle("GET "+p+"/products/{id}", a.webShop(a.handleWebProduct))
	handle("PUT "+p+"/products/{id}", a.webShop(a.handleWebUpdateProduct))
	handle("PATCH "+p+"/products/{id}/price", a.webShop(a.handleWebProductPrice))
	handle("PATCH "+p+"/products/{id}/levels", a.webShop(a.handleWebProductLevels))
	handle("POST "+p+"/products/{id}/stock-adjust", a.webShop(a.handleWebStockAdjust))
	handle("GET "+p+"/movements", a.webShopH(a.handleListMovements))
	handle("GET "+p+"/intakes", a.webShop(a.handleWebIntakes))
	handle("POST "+p+"/intakes", a.webShop(a.handleWebCreateIntake))
	handle("GET "+p+"/writeoffs", a.webShop(a.handleWebWriteoffs))
	handle("POST "+p+"/writeoffs", a.webShop(a.handleWebCreateWriteoff))
	handle("GET "+p+"/suppliers", a.webShop(a.handleWebParties(true)))
	handle("GET "+p+"/suppliers/{id}", a.webShop(a.handleWebParty(true)))
	handle("POST "+p+"/suppliers/{id}/payments", a.webShop(a.handleWebSupplierPayment))
	handle("GET "+p+"/customers", a.webShop(a.handleWebParties(false)))
	handle("GET "+p+"/customers/{id}", a.webShop(a.handleWebParty(false)))
	handle("POST "+p+"/customers/{id}/payments", a.webShop(a.handleWebCustomerPayment))
	handle("GET "+p+"/shifts", a.webShopH(a.handleListShifts))
	handle("GET "+p+"/shifts/{id}", a.webShop(a.handleWebShift))
	handle("POST "+p+"/shifts/{id}/accept", a.webShopH(a.handleAcceptShift))
	handle("GET "+p+"/staff", a.webShop(a.handleWebStaff))
	handle("POST "+p+"/staff", a.webShop(a.handleWebCreateStaff))
	handle("PUT "+p+"/staff/{id}", a.webShop(a.handleWebUpdateStaff))
	handle("GET "+p+"/devices", a.webShopH(a.handleListDevices))
	handle("GET "+p+"/modules", a.webShopH(a.handleGetShopModules))
	handle("PUT "+p+"/modules", a.webShop(a.handleWebPutModules))
	handle("GET "+p+"/export/sales.csv", a.webShop(a.handleWebExportSales))
	handle("GET "+p+"/export/products.csv", a.webShop(a.handleWebExportProducts))
	handle("GET "+p+"/export/stock.csv", a.webShop(a.handleWebExportStock))
}

func (a *API) boStore(w http.ResponseWriter) (db.BackofficeStore, bool) {
	if st, ok := a.Store.(db.BackofficeStore); ok {
		return st, true
	}
	authErr(w, http.StatusNotImplemented, "backoffice_requires_postgresql")
	return nil, false
}

// webFail answers a failed store call or event write.
func webFail(w http.ResponseWriter, err error, what string) {
	switch {
	case errors.Is(err, db.ErrWebNotFound):
		authErr(w, http.StatusNotFound, "not_found")
	case errors.Is(err, errWebEventRejected):
		authErr(w, http.StatusUnprocessableEntity, "event_rejected")
	case writeBusy(w, err):
	default:
		log.Printf("[web] %s failed: %v", what, err)
		authErr(w, http.StatusInternalServerError, "internal_error")
	}
}

func webDeviceID(s *webSess) string { return "web:" + s.AccountID }

func webNowISO() string { return time.Now().UTC().Format(time.RFC3339Nano) }

// emitWebEvent processes one event exactly like a kassa push and returns its id. errWebEventRejected when the
// server refused it (malformed payload: a bug on this side).
func (a *API) emitWebEvent(ctx context.Context, s *webSess, evType, entityID string, payload any) (string, error) {
	raw, err := json.Marshal(payload)
	if err != nil {
		return "", err
	}
	evID := "web-" + newUUIDv7()
	eff, err := a.Store.ProcessSyncBatch(ctx, webDeviceID(s), []models.OutboxEvent{{
		ID: evID, EventType: evType, EntityID: entityID, Payload: raw, CreatedAt: webNowISO(),
	}})
	if err != nil {
		return "", err
	}
	if eff == nil || !containsString(eff.AcceptedIDs, evID) {
		return "", errWebEventRejected
	}
	return evID, nil
}

func readWebJSON(w http.ResponseWriter, r *http.Request, v any) bool {
	r.Body = http.MaxBytesReader(w, r.Body, webBodyBytes)
	dec := json.NewDecoder(r.Body)
	if err := dec.Decode(v); err != nil {
		authErr(w, http.StatusBadRequest, "bad_request")
		return false
	}
	return true
}

// parseWebPeriod reads ?period=today|yesterday|7d|30d|90d|month or ?from=YYYY-MM-DD&to=YYYY-MM-DD (inclusive
// Tashkent days). def is used when neither is given; def "" means "no range" (ok with zero times).
func parseWebPeriod(r *http.Request, now time.Time, def string) (from, to time.Time, has, ok bool) {
	q := r.URL.Query()
	day := func(t time.Time) time.Time {
		l := t.In(webZone)
		return time.Date(l.Year(), l.Month(), l.Day(), 0, 0, 0, 0, webZone)
	}
	today := day(now)
	if f, t := q.Get("from"), q.Get("to"); f != "" || t != "" {
		if !webDateRe.MatchString(f) || (t != "" && !webDateRe.MatchString(t)) {
			return from, to, false, false
		}
		fd, err := time.ParseInLocation("2006-01-02", f, webZone)
		if err != nil {
			return from, to, false, false
		}
		td := today
		if t != "" {
			if td, err = time.ParseInLocation("2006-01-02", t, webZone); err != nil {
				return from, to, false, false
			}
		}
		end := td.AddDate(0, 0, 1)
		if end.Before(fd.AddDate(0, 0, 1)) || end.Sub(fd) > webMaxPeriodDays*24*time.Hour {
			return from, to, false, false
		}
		return fd, end, true, true
	}
	period := q.Get("period")
	if period == "" {
		period = def
	}
	switch period {
	case "":
		return from, to, false, true
	case "today":
		return today, today.AddDate(0, 0, 1), true, true
	case "yesterday":
		return today.AddDate(0, 0, -1), today, true, true
	case "7d":
		return today.AddDate(0, 0, -6), today.AddDate(0, 0, 1), true, true
	case "30d":
		return today.AddDate(0, 0, -29), today.AddDate(0, 0, 1), true, true
	case "90d":
		return today.AddDate(0, 0, -89), today.AddDate(0, 0, 1), true, true
	case "month":
		return time.Date(today.Year(), today.Month(), 1, 0, 0, 0, 0, webZone), today.AddDate(0, 0, 1), true, true
	}
	return from, to, false, false
}

func nextOffset(more bool, offset, n int) any {
	if !more {
		return nil
	}
	return offset + n
}

// --- reads ---------------------------------------------------------------------------------------------------

func (a *API) handleWebDashboard(w http.ResponseWriter, r *http.Request, _ *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	from, to, _, ok := parseWebPeriod(r, a.shiftNow(), "today")
	if !ok {
		authErr(w, http.StatusBadRequest, "invalid_period")
		return
	}
	d, err := st.WebDashboard(r.Context(), from, to)
	if err != nil {
		webFail(w, err, "dashboard")
		return
	}
	writeJSON(w, http.StatusOK, d)
}

func salesFilter(r *http.Request, now time.Time, def string) (db.WebSalesFilter, bool) {
	var f db.WebSalesFilter
	from, to, has, ok := parseWebPeriod(r, now, def)
	if !ok {
		return f, false
	}
	if has {
		f.From, f.To = &from, &to
	}
	q := r.URL.Query()
	if f.KassaNo, ok = intParam(r, "kassa_no", 0, 0, 999); !ok {
		return f, false
	}
	f.Cashier = strings.TrimSpace(q.Get("cashier"))
	f.Payment = strings.TrimSpace(q.Get("payment"))
	f.Refund = q.Get("refund")
	if utf8.RuneCountInString(f.Cashier) > 80 || len(f.Payment) > 20 || (f.Refund != "" && f.Refund != "only" && f.Refund != "none") {
		return f, false
	}
	if v := strings.TrimSpace(q.Get("receipt")); v != "" {
		n, err := strconv.ParseInt(v, 10, 64)
		if err != nil || n < 1 {
			return f, false
		}
		f.Receipt = n
	}
	return f, true
}

func (a *API) handleWebSales(w http.ResponseWriter, r *http.Request, _ *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	f, ok := salesFilter(r, a.shiftNow(), "")
	if !ok {
		authErr(w, http.StatusBadRequest, "invalid_params")
		return
	}
	var lok, ook bool
	f.Limit, lok = intParam(r, "limit", webSalesPage, 1, webSalesMaxPage)
	f.Offset, ook = intParam(r, "offset", 0, 0, 1_000_000)
	if !lok || !ook {
		authErr(w, http.StatusBadRequest, "invalid_params")
		return
	}
	list, more, err := st.WebListSales(r.Context(), f)
	if err != nil {
		webFail(w, err, "sales")
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"sales": list, "next_offset": nextOffset(more, f.Offset, len(list))})
}

func (a *API) handleWebSale(w http.ResponseWriter, r *http.Request, _ *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	v, err := st.WebGetSale(r.Context(), r.PathValue("id"))
	if err != nil {
		webFail(w, err, "sale")
		return
	}
	writeJSON(w, http.StatusOK, v)
}

func (a *API) handleWebProducts(w http.ResponseWriter, r *http.Request, _ *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	q := r.URL.Query()
	search, filter := strings.TrimSpace(q.Get("q")), q.Get("filter")
	switch filter {
	case "", "all", "low", "out", "archived":
	default:
		authErr(w, http.StatusBadRequest, "invalid_params")
		return
	}
	limit, lok := intParam(r, "limit", webProductsPage, 1, webProductsMaxPag)
	offset, ook := intParam(r, "offset", 0, 0, 1_000_000)
	if !lok || !ook || utf8.RuneCountInString(search) > 100 {
		authErr(w, http.StatusBadRequest, "invalid_params")
		return
	}
	list, more, err := st.WebListProducts(r.Context(), search, filter, limit, offset)
	if err != nil {
		webFail(w, err, "products")
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"products": list, "next_offset": nextOffset(more, offset, len(list))})
}

func (a *API) handleWebProduct(w http.ResponseWriter, r *http.Request, _ *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	p, err := st.WebGetProduct(r.Context(), r.PathValue("id"))
	if err != nil {
		webFail(w, err, "product")
		return
	}
	writeJSON(w, http.StatusOK, p)
}

func (a *API) handleWebIntakes(w http.ResponseWriter, r *http.Request, _ *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	from, to, has, ok := parseWebPeriod(r, a.shiftNow(), "")
	limit, lok := intParam(r, "limit", 100, 1, 1000)
	if !ok || !lok {
		authErr(w, http.StatusBadRequest, "invalid_params")
		return
	}
	var fp, tp *time.Time
	if has {
		fp, tp = &from, &to
	}
	list, err := st.WebListIntakes(r.Context(), fp, tp, limit)
	if err != nil {
		webFail(w, err, "intakes")
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"intakes": list})
}

func (a *API) handleWebWriteoffs(w http.ResponseWriter, r *http.Request, _ *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	from, to, has, ok := parseWebPeriod(r, a.shiftNow(), "")
	limit, lok := intParam(r, "limit", 100, 1, 1000)
	if !ok || !lok {
		authErr(w, http.StatusBadRequest, "invalid_params")
		return
	}
	var fp, tp *time.Time
	if has {
		fp, tp = &from, &to
	}
	list, err := st.WebListWriteoffs(r.Context(), fp, tp, limit)
	if err != nil {
		webFail(w, err, "writeoffs")
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"writeoffs": list})
}

func (a *API) handleWebParties(supplier bool) func(http.ResponseWriter, *http.Request, *webSess) {
	return func(w http.ResponseWriter, r *http.Request, _ *webSess) {
		st, ok := a.boStore(w)
		if !ok {
			return
		}
		list, err := st.WebListParties(r.Context(), supplier)
		if err != nil {
			webFail(w, err, "parties")
			return
		}
		key := "customers"
		if supplier {
			key = "suppliers"
		}
		writeJSON(w, http.StatusOK, map[string]any{key: list})
	}
}

func (a *API) handleWebParty(supplier bool) func(http.ResponseWriter, *http.Request, *webSess) {
	return func(w http.ResponseWriter, r *http.Request, _ *webSess) {
		st, ok := a.boStore(w)
		if !ok {
			return
		}
		p, lines, err := st.WebGetParty(r.Context(), supplier, r.PathValue("id"))
		if err != nil {
			webFail(w, err, "party")
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"party": p, "ledger": lines})
	}
}

func (a *API) handleWebShift(w http.ResponseWriter, r *http.Request, _ *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	ss, ok := a.shiftStore(w)
	if !ok {
		return
	}
	v, ops, err := ss.GetShift(r.Context(), r.PathValue("id"), a.shiftNow())
	if err != nil {
		shiftError(w, err, "get shift")
		return
	}
	removals, err := st.WebShiftCartRemovals(r.Context(), v.ID)
	if err != nil {
		webFail(w, err, "cart removals")
		return
	}
	writeJSON(w, http.StatusOK, struct {
		shiftDetail
		CartRemovals []db.WebCartRemoval `json:"cart_removals"`
	}{shiftDetail{ShiftView: *v, CashOps: ops}, removals})
}

func (a *API) handleWebStaff(w http.ResponseWriter, r *http.Request, _ *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	list, err := st.WebListStaff(r.Context())
	if err != nil {
		webFail(w, err, "staff")
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"staff": list})
}

func (a *API) handleWebPutModules(w http.ResponseWriter, r *http.Request, s *webSess) {
	a.putShopModules(w, r, webDeviceID(s), false)
}

// --- products ------------------------------------------------------------------------------------------------

type webProductIn struct {
	Name              string  `json:"name"`
	Barcode           string  `json:"barcode"`
	PackBarcode       string  `json:"pack_barcode"`
	Category          string  `json:"category"`
	SKU               *string `json:"sku"`
	Unit              string  `json:"unit"`
	PackQty           int64   `json:"pack_qty"`
	SalePrice         int64   `json:"sale_price"`
	PackSalePrice     int64   `json:"pack_sale_price"`
	CostPrice         int64   `json:"cost_price"`
	MinStockQty       int64   `json:"min_stock_qty"`
	MinQty            int64   `json:"min_qty"`
	MaxQty            int64   `json:"max_qty"`
	IsMarked          bool    `json:"is_marked"`
	IsActive          *bool   `json:"is_active"`
	ExpectedUpdatedAt string  `json:"expected_updated_at"`
	// Tax codes (fiscal receipts): absent = keep, "" = clear.
	MXIK        *string `json:"mxik"`
	PackageCode *string `json:"package_code"`
	VatPercent  *int64  `json:"vat_percent"`
}

func moneyOK(v int64) bool { return v >= 0 && v <= webMaxMoney }

// validWebCode: a barcode / SKU: 1..64 visible characters without spaces.
func validWebCode(s string) bool {
	if s == "" || len(s) > 64 || strings.HasPrefix(s, "deleted-") {
		return false
	}
	for _, c := range s {
		if c <= ' ' || c == 0x7f {
			return false
		}
	}
	return utf8.ValidString(s)
}

// applyProductInput builds the product to save from the form (existing == nil: a new product). It answers 400 and
// returns false on invalid input.
func applyProductInput(w http.ResponseWriter, in webProductIn, existing *models.Product) (models.Product, bool) {
	var p models.Product
	if existing != nil {
		p = *existing
	} else {
		p = models.Product{ID: newUUIDv7(), IsActive: true, CreatedAt: webNowISO()}
	}
	bad := func(code string) (models.Product, bool) { authErr(w, http.StatusBadRequest, code); return p, false }
	name, ok := cleanText(in.Name, 120)
	if !ok {
		return bad("invalid_name")
	}
	p.Name = name
	p.Barcode = strings.TrimSpace(in.Barcode)
	if p.Barcode != "" && !validWebCode(p.Barcode) {
		return bad("invalid_barcode")
	}
	if cat, ok := cleanText(in.Category, 60); ok {
		p.Category = cat
	} else if strings.TrimSpace(in.Category) != "" {
		return bad("invalid_category")
	} else if p.Category == "" {
		p.Category = "Ichimliklar"
	}
	if in.SKU != nil {
		sku := strings.TrimSpace(*in.SKU)
		if sku != "" && !validWebCode(sku) {
			return bad("invalid_sku")
		}
		p.SKU = sku
	}
	unit := strings.TrimSpace(in.Unit)
	if unit == "" {
		unit = models.UnitDona
	}
	if unit != models.UnitDona && !models.IsMeasuredUnit(unit) {
		return bad("invalid_unit")
	}
	p.Unit, p.IsWeighed = unit, models.IsMeasuredUnit(unit)
	if !moneyOK(in.SalePrice) || !moneyOK(in.PackSalePrice) || !moneyOK(in.CostPrice) {
		return bad("invalid_price")
	}
	p.SalePrice = in.SalePrice
	// 0 = keep: the server never lowers a known purchase price to 0 (it would differ from the kassas).
	if in.CostPrice > 0 || existing == nil {
		p.CostPrice = in.CostPrice
	}
	if in.MinStockQty < 0 || in.MinStockQty > webMaxQty || in.MinQty < 0 || in.MinQty > webMaxQty || in.MaxQty < 0 || in.MaxQty > webMaxQty {
		return bad("invalid_levels")
	}
	if in.MaxQty > 0 && in.MaxQty < in.MinQty {
		return bad("invalid_levels")
	}
	p.MinStockQty, p.MinQty, p.MaxQty = in.MinStockQty, in.MinQty, in.MaxQty
	p.IsMarked = in.IsMarked
	if in.IsActive != nil {
		p.IsActive = *in.IsActive
	}
	if in.MXIK != nil {
		v := strings.TrimSpace(*in.MXIK)
		if !models.ValidMXIK(v) {
			return bad("invalid_mxik")
		}
		p.MXIK = &v
	}
	if in.PackageCode != nil {
		v := strings.TrimSpace(*in.PackageCode)
		if !models.ValidPackageCode(v) {
			return bad("invalid_package_code")
		}
		p.PackageCode = &v
	}
	if in.VatPercent != nil {
		if !models.ValidVatPercent(*in.VatPercent) {
			return bad("invalid_vat")
		}
		v := *in.VatPercent
		p.VatPercent = &v
	}
	if p.IsWeighed {
		p.PackQty, p.PackBarcode, p.PackSalePrice = 1, nil, nil
	} else {
		if in.PackQty < 1 || in.PackQty > 10000 {
			return bad("invalid_pack_qty")
		}
		p.PackQty = in.PackQty
		p.PackBarcode, p.PackSalePrice = nil, nil
		if pb := strings.TrimSpace(in.PackBarcode); pb != "" {
			if !validWebCode(pb) || pb == p.Barcode {
				return bad("invalid_pack_barcode")
			}
			p.PackBarcode = &pb
		}
		if in.PackSalePrice > 0 {
			v := in.PackSalePrice
			p.PackSalePrice = &v
		}
	}
	return p, true
}

// productPayload is the product_upsert event of a web save: every field the kassas apply, with the stored values
// for what the form did not change (cost_price, is_active, sku, track_stock are always present so nothing is lost).
func productPayload(p models.Product) map[string]any {
	track := p.TracksStock()
	out := map[string]any{
		"id": p.ID, "name": p.Name, "barcode": p.Barcode, "pack_barcode": p.PackBarcode, "category": p.Category,
		"pack_qty": p.PackQty, "stock_qty": 0, "min_stock_qty": p.MinStockQty, "min_qty": p.MinQty, "max_qty": p.MaxQty,
		"cost_price": p.CostPrice, "sale_price": p.SalePrice, "pack_sale_price": p.PackSalePrice,
		"is_marked": p.IsMarked, "is_active": p.IsActive, "sku": p.SKU, "is_weighed": p.IsWeighed, "unit": p.Unit,
		"track_stock": track, "created_at": p.CreatedAt, "updated_at": p.UpdatedAt,
	}
	// tax codes travel only when known, so a kassa never loses its own codes to an absent value
	if p.MXIK != nil {
		out["mxik"] = *p.MXIK
	}
	if p.PackageCode != nil {
		out["package_code"] = *p.PackageCode
	}
	if p.VatPercent != nil {
		out["vat_percent"] = *p.VatPercent
	}
	return out
}

// webStamp returns a timestamp strictly newer than prev (RFC3339) and not older than now, so a web edit always
// wins the catalog's last-writer-wins rule even against a kassa whose clock runs a little ahead.
func webStamp(prev string) string {
	now := time.Now().UTC()
	if t, err := time.Parse(time.RFC3339Nano, strings.TrimSpace(prev)); err == nil && !now.After(t) {
		now = t.UTC().Add(time.Millisecond)
	}
	return now.Format(time.RFC3339Nano)
}

// saveWebProduct checks the barcodes, the unit lock and the optimistic lock, emits the product_upsert and answers
// the stored product.
func (a *API) saveWebProduct(w http.ResponseWriter, r *http.Request, s *webSess, st db.BackofficeStore, p models.Product, existing *models.Product, expected string) {
	ctx := r.Context()
	if existing != nil && expected != "" && expected != existing.UpdatedAt {
		writeJSON(w, http.StatusConflict, map[string]any{"error": "stale", "product": existing})
		return
	}
	if p.Barcode == "" {
		if existing != nil {
			authErr(w, http.StatusBadRequest, "invalid_barcode")
			return
		}
		for i := 0; i < 5 && p.Barcode == ""; i++ {
			code := newInStoreBarcode()
			owner, err := st.WebBarcodeOwner(ctx, code, p.ID)
			if err != nil {
				webFail(w, err, "barcode check")
				return
			}
			if owner == "" {
				p.Barcode = code
			}
		}
		if p.Barcode == "" {
			authErr(w, http.StatusConflict, "barcode_taken")
			return
		}
	}
	if existing == nil || existing.Barcode != p.Barcode {
		owner, err := st.WebBarcodeOwner(ctx, p.Barcode, p.ID)
		if err != nil {
			webFail(w, err, "barcode check")
			return
		}
		if owner != "" {
			writeJSON(w, http.StatusConflict, map[string]any{"error": "barcode_taken", "product_id": owner})
			return
		}
	}
	if p.PackBarcode != nil && (existing == nil || existing.PackBarcode == nil || *existing.PackBarcode != *p.PackBarcode) {
		owner, err := st.WebBarcodeOwner(ctx, *p.PackBarcode, p.ID)
		if err != nil {
			webFail(w, err, "barcode check")
			return
		}
		if owner != "" {
			writeJSON(w, http.StatusConflict, map[string]any{"error": "pack_barcode_taken", "product_id": owner})
			return
		}
	}
	if existing != nil && existing.Unit != p.Unit {
		hist, err := st.WebProductHasHistory(ctx, p.ID)
		if err != nil {
			webFail(w, err, "history check")
			return
		}
		if hist || existing.StockQty != 0 {
			authErr(w, http.StatusConflict, "unit_locked")
			return
		}
	}
	prev := ""
	if existing != nil {
		prev = existing.UpdatedAt
	}
	p.UpdatedAt = webStamp(prev)
	evID, err := a.emitWebEvent(ctx, s, "product_upsert", p.ID, productPayload(p))
	if err != nil {
		webFail(w, err, "product upsert")
		return
	}
	stored, err := st.WebGetProduct(ctx, p.ID)
	if err != nil {
		webFail(w, err, "product reload")
		return
	}
	status := http.StatusOK
	if existing == nil {
		status = http.StatusCreated
	}
	writeJSON(w, status, map[string]any{"product": stored, "event_id": evID})
}

func (a *API) handleWebCreateProduct(w http.ResponseWriter, r *http.Request, s *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	var in webProductIn
	if !readWebJSON(w, r, &in) {
		return
	}
	p, ok := applyProductInput(w, in, nil)
	if !ok {
		return
	}
	a.saveWebProduct(w, r, s, st, p, nil, "")
}

// loadWebProduct answers 404 itself when the product is missing.
func loadWebProduct(w http.ResponseWriter, r *http.Request, st db.BackofficeStore) (*models.Product, bool) {
	p, err := st.WebGetProduct(r.Context(), r.PathValue("id"))
	if err != nil {
		webFail(w, err, "product")
		return nil, false
	}
	return p, true
}

func (a *API) handleWebUpdateProduct(w http.ResponseWriter, r *http.Request, s *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	var in webProductIn
	if !readWebJSON(w, r, &in) {
		return
	}
	existing, ok := loadWebProduct(w, r, st)
	if !ok {
		return
	}
	p, ok := applyProductInput(w, in, existing)
	if !ok {
		return
	}
	a.saveWebProduct(w, r, s, st, p, existing, in.ExpectedUpdatedAt)
}

// handleWebProductPrice: PATCH {sale_price?, pack_sale_price? (0 = none), cost_price? (0 = keep), expected_updated_at?}.
func (a *API) handleWebProductPrice(w http.ResponseWriter, r *http.Request, s *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	var in struct {
		SalePrice         *int64 `json:"sale_price"`
		PackSalePrice     *int64 `json:"pack_sale_price"`
		CostPrice         *int64 `json:"cost_price"`
		ExpectedUpdatedAt string `json:"expected_updated_at"`
	}
	if !readWebJSON(w, r, &in) {
		return
	}
	existing, ok := loadWebProduct(w, r, st)
	if !ok {
		return
	}
	p := *existing
	for _, v := range []*int64{in.SalePrice, in.PackSalePrice, in.CostPrice} {
		if v != nil && !moneyOK(*v) {
			authErr(w, http.StatusBadRequest, "invalid_price")
			return
		}
	}
	if in.SalePrice != nil {
		p.SalePrice = *in.SalePrice
	}
	if in.PackSalePrice != nil && !p.IsWeighed {
		p.PackSalePrice = nil
		if *in.PackSalePrice > 0 {
			v := *in.PackSalePrice
			p.PackSalePrice = &v
		}
	}
	if in.CostPrice != nil && *in.CostPrice > 0 {
		p.CostPrice = *in.CostPrice
	}
	a.saveWebProduct(w, r, s, st, p, existing, in.ExpectedUpdatedAt)
}

// handleWebProductLevels: PATCH {min_stock_qty?, min_qty?, max_qty?, expected_updated_at?} (base units).
func (a *API) handleWebProductLevels(w http.ResponseWriter, r *http.Request, s *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	var in struct {
		MinStockQty       *int64 `json:"min_stock_qty"`
		MinQty            *int64 `json:"min_qty"`
		MaxQty            *int64 `json:"max_qty"`
		ExpectedUpdatedAt string `json:"expected_updated_at"`
	}
	if !readWebJSON(w, r, &in) {
		return
	}
	existing, ok := loadWebProduct(w, r, st)
	if !ok {
		return
	}
	p := *existing
	for _, f := range []struct {
		v   *int64
		dst *int64
	}{{in.MinStockQty, &p.MinStockQty}, {in.MinQty, &p.MinQty}, {in.MaxQty, &p.MaxQty}} {
		if f.v == nil {
			continue
		}
		if *f.v < 0 || *f.v > webMaxQty {
			authErr(w, http.StatusBadRequest, "invalid_levels")
			return
		}
		*f.dst = *f.v
	}
	if p.MaxQty > 0 && p.MaxQty < p.MinQty {
		authErr(w, http.StatusBadRequest, "invalid_levels")
		return
	}
	a.saveWebProduct(w, r, s, st, p, existing, in.ExpectedUpdatedAt)
}

// --- stock: deltas only --------------------------------------------------------------------------------------

// webReason cleans a free-text reason (required, at most 120 characters).
func webReason(raw string) (string, bool) { return cleanText(raw, 120) }

// handleWebStockAdjust: POST {delta, reason}. A signed correction (+N found, -N lost) in base units, never an
// absolute value: a kassa that sold offline meanwhile still ends up right.
func (a *API) handleWebStockAdjust(w http.ResponseWriter, r *http.Request, s *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	var in struct {
		Delta  int64  `json:"delta"`
		Reason string `json:"reason"`
	}
	if !readWebJSON(w, r, &in) {
		return
	}
	if in.Delta == 0 || in.Delta > webMaxQty || in.Delta < -webMaxQty {
		authErr(w, http.StatusBadRequest, "invalid_quantity")
		return
	}
	reason, ok := webReason(in.Reason)
	if !ok {
		authErr(w, http.StatusBadRequest, "invalid_reason")
		return
	}
	p, ok := loadWebProduct(w, r, st)
	if !ok {
		return
	}
	if !p.IsActive {
		authErr(w, http.StatusConflict, "product_archived")
		return
	}
	id := newUUIDv7()
	evID, err := a.emitWebEvent(r.Context(), s, "stock_adjust", p.ID, map[string]any{
		"id": id, "product_id": p.ID, "barcode": p.Barcode, "delta_base": in.Delta, "reason": reason,
		"created_by": webActor, "created_at": webNowISO(),
	})
	if err != nil {
		webFail(w, err, "stock adjust")
		return
	}
	stored, err := st.WebGetProduct(r.Context(), p.ID)
	if err != nil {
		webFail(w, err, "product reload")
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"product": stored, "event_id": evID})
}

func lineAmount(weighed bool, price, qty int64) int64 {
	if weighed {
		return models.WeighedLineTotal(price, qty)
	}
	return price * qty
}

// handleWebCreateWriteoff: POST {product_id, qty_base, reason}. The loss is valued at the product's cost price.
func (a *API) handleWebCreateWriteoff(w http.ResponseWriter, r *http.Request, s *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	var in struct {
		ProductID string `json:"product_id"`
		QtyBase   int64  `json:"qty_base"`
		Reason    string `json:"reason"`
	}
	if !readWebJSON(w, r, &in) {
		return
	}
	if in.QtyBase <= 0 || in.QtyBase > webMaxQty {
		authErr(w, http.StatusBadRequest, "invalid_quantity")
		return
	}
	reason, ok := webReason(in.Reason)
	if !ok {
		authErr(w, http.StatusBadRequest, "invalid_reason")
		return
	}
	p, err := st.WebGetProduct(r.Context(), strings.TrimSpace(in.ProductID))
	if err != nil {
		webFail(w, err, "product")
		return
	}
	if !p.IsActive {
		authErr(w, http.StatusConflict, "product_archived")
		return
	}
	id := newUUIDv7()
	evID, err := a.emitWebEvent(r.Context(), s, "writeoff", id, map[string]any{
		"id": id, "product_id": p.ID, "product_name": p.Name, "barcode": p.Barcode, "qty_base": in.QtyBase,
		"unit_cost": p.CostPrice, "total_loss": lineAmount(p.IsWeighed, p.CostPrice, in.QtyBase), "reason": reason,
		"created_by": webActor, "created_at": webNowISO(),
	})
	if err != nil {
		webFail(w, err, "writeoff")
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true, "id": id, "event_id": evID})
}

// handleWebCreateIntake: POST {product_id, packs, units, unit_cost | pack_cost, paid_uzs?, supplier_id | supplier_name,
// expiry_date?, notes?}. total = packs * pack_qty + units (grams for weighed goods, which have no packs). An
// unpaid part needs a supplier (it books on that supplier's ledger, the same way on the server and every kassa).
func (a *API) handleWebCreateIntake(w http.ResponseWriter, r *http.Request, s *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	var in struct {
		ProductID    string `json:"product_id"`
		Packs        int64  `json:"packs"`
		Units        int64  `json:"units"`
		UnitCost     int64  `json:"unit_cost"`
		PackCost     int64  `json:"pack_cost"`
		PaidUZS      *int64 `json:"paid_uzs"`
		SupplierID   string `json:"supplier_id"`
		SupplierName string `json:"supplier_name"`
		ExpiryDate   string `json:"expiry_date"`
		Notes        string `json:"notes"`
	}
	if !readWebJSON(w, r, &in) {
		return
	}
	ctx := r.Context()
	p, err := st.WebGetProduct(ctx, strings.TrimSpace(in.ProductID))
	if err != nil {
		webFail(w, err, "product")
		return
	}
	if !p.IsActive {
		authErr(w, http.StatusConflict, "product_archived")
		return
	}
	pq := p.PackQty
	if p.IsWeighed || pq < 1 {
		pq = 1
	}
	if in.Packs < 0 || in.Units < 0 || in.Packs > webMaxQty || in.Units > webMaxQty || (p.IsWeighed && in.Packs != 0) {
		authErr(w, http.StatusBadRequest, "invalid_quantity")
		return
	}
	total := in.Packs*pq + in.Units
	if total <= 0 || total > webMaxQty {
		authErr(w, http.StatusBadRequest, "invalid_quantity")
		return
	}
	if !moneyOK(in.UnitCost) || !moneyOK(in.PackCost) {
		authErr(w, http.StatusBadRequest, "invalid_price")
		return
	}
	unitCost, packCost, totalCost := in.UnitCost, int64(0), int64(0)
	if in.PackCost > 0 && !p.IsWeighed {
		packCost = in.PackCost
		unitCost = (in.PackCost + pq/2) / pq
		totalCost = in.Packs*in.PackCost + in.Units*unitCost
	} else {
		packCost = unitCost * pq
		totalCost = lineAmount(p.IsWeighed, unitCost, total)
	}
	if totalCost < 0 || totalCost > webMaxMoney {
		authErr(w, http.StatusBadRequest, "invalid_price")
		return
	}
	paid := totalCost
	if in.PaidUZS != nil {
		if *in.PaidUZS < 0 {
			authErr(w, http.StatusBadRequest, "invalid_amount")
			return
		}
		paid = min(*in.PaidUZS, totalCost)
	}
	debt := totalCost - paid
	var supplierID *string
	supplierName := ""
	if sid := strings.TrimSpace(in.SupplierID); sid != "" {
		sp, _, err := st.WebGetParty(ctx, true, sid)
		if err != nil {
			webFail(w, err, "supplier")
			return
		}
		supplierID, supplierName = &sp.ID, sp.Name
	} else if strings.TrimSpace(in.SupplierName) != "" {
		n, ok := cleanText(in.SupplierName, 80)
		if !ok {
			authErr(w, http.StatusBadRequest, "invalid_supplier")
			return
		}
		supplierName = n
	}
	if debt > 0 && supplierName == "" {
		authErr(w, http.StatusBadRequest, "supplier_required")
		return
	}
	expiry := strings.TrimSpace(in.ExpiryDate)
	if expiry != "" {
		if _, err := time.Parse("2006-01-02", expiry); err != nil || !webDateRe.MatchString(expiry) {
			authErr(w, http.StatusBadRequest, "invalid_expiry")
			return
		}
	}
	notes := ""
	if strings.TrimSpace(in.Notes) != "" {
		n, ok := cleanText(in.Notes, 200)
		if !ok {
			authErr(w, http.StatusBadRequest, "invalid_notes")
			return
		}
		notes = n
	}
	packs, units := in.Packs, in.Units
	id := newUUIDv7()
	payload := map[string]any{
		"id": id, "product_id": p.ID, "product_name": p.Name, "barcode": p.Barcode,
		"supplier_id": supplierID, "supplier_name": supplierName,
		"packs_qty": packs, "units_qty": units, "pack_qty": pq, "total_base_qty": total,
		"unit_cost": unitCost, "pack_cost": packCost, "total_cost": totalCost, "paid_uzs": paid, "debt_uzs": debt,
		"notes": notes, "created_by": webActor, "created_at": webNowISO(),
	}
	if expiry != "" {
		payload["expiry_date"] = expiry
	}
	evID, err := a.emitWebEvent(ctx, s, "stock_intake", id, payload)
	if err != nil {
		webFail(w, err, "intake")
		return
	}
	stored, err := st.WebGetProduct(ctx, p.ID)
	if err != nil {
		webFail(w, err, "product reload")
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true, "id": id, "event_id": evID, "total_base_qty": total,
		"total_cost": totalCost, "debt_uzs": debt, "product": stored})
}

// --- debts ---------------------------------------------------------------------------------------------------

func readPayment(w http.ResponseWriter, r *http.Request) (amount int64, method, note string, ok bool) {
	var in struct {
		AmountUZS     int64  `json:"amount_uzs"`
		PaymentMethod string `json:"payment_method"`
		Note          string `json:"note"`
	}
	if !readWebJSON(w, r, &in) {
		return 0, "", "", false
	}
	if in.AmountUZS <= 0 || in.AmountUZS > webMaxMoney {
		authErr(w, http.StatusBadRequest, "invalid_amount")
		return 0, "", "", false
	}
	method = in.PaymentMethod
	if method == "" {
		method = "cash"
	}
	if method != "cash" && method != "card" {
		authErr(w, http.StatusBadRequest, "invalid_payment_method")
		return 0, "", "", false
	}
	if strings.TrimSpace(in.Note) != "" {
		n, ok := cleanText(in.Note, 200)
		if !ok {
			authErr(w, http.StatusBadRequest, "invalid_note")
			return 0, "", "", false
		}
		note = n
	}
	return in.AmountUZS, method, note, true
}

// handleWebSupplierPayment: POST {amount_uzs, note?}: the shop paid the supplier (supplier_tx payment).
func (a *API) handleWebSupplierPayment(w http.ResponseWriter, r *http.Request, s *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	amount, _, note, ok := readPayment(w, r)
	if !ok {
		return
	}
	sp, _, err := st.WebGetParty(r.Context(), true, r.PathValue("id"))
	if err != nil {
		webFail(w, err, "supplier")
		return
	}
	id := newUUIDv7()
	evID, err := a.emitWebEvent(r.Context(), s, "supplier_tx", id, map[string]any{
		"id": id, "supplier_id": sp.ID, "supplier_name": sp.Name, "supplier_phone": sp.Phone, "tx_type": "payment",
		"amount_uzs": amount, "delta_uzs": -amount, "note": note, "created_by": webActor, "created_at": webNowISO(),
	})
	if err != nil {
		webFail(w, err, "supplier payment")
		return
	}
	a.answerParty(w, r, st, true, sp.ID, evID)
}

// handleWebCustomerPayment: POST {amount_uzs, payment_method (cash|card), note?}: a nasiya customer paid back. The
// kassas never let a balance go below zero, so a payment above the debt is refused.
func (a *API) handleWebCustomerPayment(w http.ResponseWriter, r *http.Request, s *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	amount, method, note, ok := readPayment(w, r)
	if !ok {
		return
	}
	c, _, err := st.WebGetParty(r.Context(), false, r.PathValue("id"))
	if err != nil {
		webFail(w, err, "customer")
		return
	}
	if c.BalanceUZS <= 0 {
		authErr(w, http.StatusConflict, "no_debt")
		return
	}
	if amount > c.BalanceUZS {
		authErr(w, http.StatusBadRequest, "amount_exceeds_debt")
		return
	}
	id := newUUIDv7()
	evID, err := a.emitWebEvent(r.Context(), s, "customer_debt_tx", id, map[string]any{
		"id": id, "customer_id": c.ID, "customer_name": c.Name, "customer_phone": c.Phone, "tx_type": "payment",
		"payment_method": method, "amount_uzs": amount, "note": note, "created_by": webActor, "created_at": webNowISO(),
	})
	if err != nil {
		webFail(w, err, "customer payment")
		return
	}
	a.answerParty(w, r, st, false, c.ID, evID)
}

func (a *API) answerParty(w http.ResponseWriter, r *http.Request, st db.BackofficeStore, supplier bool, id, evID string) {
	p, lines, err := st.WebGetParty(r.Context(), supplier, id)
	if err != nil {
		webFail(w, err, "party reload")
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"party": p, "ledger": lines, "event_id": evID})
}

// --- staff ---------------------------------------------------------------------------------------------------

const (
	staffOwnerID     = "owner" // desktop OWNER_STAFF_ID: never created, changed or deactivated from the web
	staffRoleCashier = "kassir"
	staffRoleStore   = "omborchi"
	staffDefDiscount = 5 // desktop DEFAULT_MAX_DISCOUNT_PCT for cashiers
)

type webStaffIn struct {
	FullName       string `json:"full_name"`
	Role           string `json:"role"`
	Pin            string `json:"pin"`
	Phone          string `json:"phone"`
	MaxDiscountPct *int   `json:"max_discount_pct"`
	Active         *bool  `json:"active"`
}

func normalizeStaffPhone(raw string) (string, bool) {
	var b strings.Builder
	for _, c := range raw {
		if c == '+' || (c >= '0' && c <= '9') {
			b.WriteRune(c)
		}
	}
	p := b.String()
	if p == "" {
		return "", true
	}
	if len(p) == 9 && !strings.HasPrefix(p, "+") {
		p = "+998" + p
	} else if strings.HasPrefix(p, "998") {
		p = "+" + p
	}
	return p, webPhoneRe.MatchString(p)
}

// pinTaken reports whether another active person already uses the PIN (a kassa logs people in by PIN alone).
func pinTaken(ctx context.Context, st db.BackofficeStore, pin, exceptID string) (bool, error) {
	hashes, err := st.WebActivePinHashes(ctx)
	if err != nil {
		return false, err
	}
	n := 0
	for id, h := range hashes {
		if id == exceptID {
			continue
		}
		if n++; n > 100 {
			break
		}
		if pinMatchesHash(h, pin) {
			return true, nil
		}
	}
	return false, nil
}

// staffPayload is the staff_upsert event: every field a kassa reads (max_discount_pct always present).
func staffPayload(v models.StaffRecord) map[string]any {
	return map[string]any{
		"id": v.ID, "full_name": v.FullName, "role": v.Role, "pin_hash": v.PinHash, "active": v.Active,
		"updated_at": v.UpdatedAt, "phone": v.Phone, "max_discount_pct": v.MaxDiscountPct,
	}
}

// applyStaffInput validates the form onto rec (create: rec is new). It answers 400 itself.
func applyStaffInput(w http.ResponseWriter, in webStaffIn, rec *models.StaffRecord) bool {
	name, ok := cleanText(in.FullName, 80)
	if !ok || utf8.RuneCountInString(name) < 2 {
		authErr(w, http.StatusBadRequest, "invalid_name")
		return false
	}
	if in.Role != staffRoleCashier && in.Role != staffRoleStore {
		authErr(w, http.StatusBadRequest, "invalid_role")
		return false
	}
	phone, ok := normalizeStaffPhone(in.Phone)
	if !ok {
		authErr(w, http.StatusBadRequest, "invalid_phone")
		return false
	}
	disc := rec.MaxDiscountPct
	if in.MaxDiscountPct != nil {
		disc = *in.MaxDiscountPct
	} else if rec.ID == "" || rec.Role != in.Role {
		disc = 100
		if in.Role == staffRoleCashier {
			disc = staffDefDiscount
		}
	}
	if disc < 0 || disc > 100 {
		authErr(w, http.StatusBadRequest, "invalid_discount")
		return false
	}
	rec.FullName, rec.Role, rec.Phone, rec.MaxDiscountPct = name, in.Role, phone, disc
	if in.Active != nil {
		rec.Active = *in.Active
	}
	return true
}

func (a *API) saveWebStaff(w http.ResponseWriter, r *http.Request, s *webSess, st db.BackofficeStore, rec models.StaffRecord, pin string, created bool) {
	ctx := r.Context()
	if pin != "" {
		if !validStaffPIN(pin) {
			authErr(w, http.StatusBadRequest, "invalid_pin")
			return
		}
		if rec.Active {
			taken, err := pinTaken(ctx, st, pin, rec.ID)
			if err != nil {
				webFail(w, err, "pin check")
				return
			}
			if taken {
				authErr(w, http.StatusConflict, "pin_taken")
				return
			}
		}
		h, err := hashStaffPIN(pin)
		if err != nil {
			webFail(w, err, "pin hash")
			return
		}
		rec.PinHash = h
	}
	if !strings.HasPrefix(rec.PinHash, pinHashScheme+"$") {
		authErr(w, http.StatusBadRequest, "pin_required") // the kassas refuse a person without a PIN hash
		return
	}
	rec.UpdatedAt = webStamp(rec.UpdatedAt)
	evID, err := a.emitWebEvent(ctx, s, "staff_upsert", rec.ID, staffPayload(rec))
	if err != nil {
		webFail(w, err, "staff upsert")
		return
	}
	status := http.StatusOK
	if created {
		status = http.StatusCreated
	}
	writeJSON(w, status, map[string]any{"staff": db.WebStaff{
		ID: rec.ID, FullName: rec.FullName, Role: rec.Role, Active: rec.Active, Phone: rec.Phone,
		MaxDiscountPct: rec.MaxDiscountPct, UpdatedAt: rec.UpdatedAt, HasPin: true,
	}, "event_id": evID})
}

// handleWebCreateStaff: POST {full_name, role (kassir|omborchi), pin (4 digits), phone?, max_discount_pct?}.
func (a *API) handleWebCreateStaff(w http.ResponseWriter, r *http.Request, s *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	var in webStaffIn
	if !readWebJSON(w, r, &in) {
		return
	}
	rec := models.StaffRecord{Active: true}
	if !applyStaffInput(w, in, &rec) {
		return
	}
	rec.ID = newUUIDv7()
	rec.Active = true
	if in.Pin == "" {
		authErr(w, http.StatusBadRequest, "pin_required")
		return
	}
	a.saveWebStaff(w, r, s, st, rec, in.Pin, true)
}

// handleWebUpdateStaff: PUT {full_name, role, phone?, max_discount_pct?, active?, pin? (empty = keep)}. The owner
// row is never changed from the web (each kassa protects the owner's PIN itself).
func (a *API) handleWebUpdateStaff(w http.ResponseWriter, r *http.Request, s *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	var in webStaffIn
	if !readWebJSON(w, r, &in) {
		return
	}
	id := r.PathValue("id")
	if id == staffOwnerID {
		authErr(w, http.StatusForbidden, "owner_protected")
		return
	}
	rec, err := st.WebStaffRecord(r.Context(), id)
	if err != nil {
		webFail(w, err, "staff")
		return
	}
	if rec.Role == "egasi" {
		authErr(w, http.StatusForbidden, "owner_protected")
		return
	}
	if !applyStaffInput(w, in, rec) {
		return
	}
	a.saveWebStaff(w, r, s, st, *rec, in.Pin, false)
}

// --- CSV exports ---------------------------------------------------------------------------------------------

func (a *API) handleWebExportSales(w http.ResponseWriter, r *http.Request, _ *webSess) {
	st, ok := a.boStore(w)
	if !ok {
		return
	}
	f, ok := salesFilter(r, a.shiftNow(), "30d")
	if !ok {
		authErr(w, http.StatusBadRequest, "invalid_params")
		return
	}
	f.Limit = webExportMaxRows
	list, _, err := st.WebListSales(r.Context(), f)
	if err != nil {
		webFail(w, err, "export sales")
		return
	}
	rows := make([][]string, 0, len(list))
	for _, v := range list {
		kind := "Sotuv"
		if v.IsRefund {
			kind = "Vozvrat"
		}
		rows = append(rows, []string{
			csvText(v.CreatedAt), csvInt(v.ReceiptNumber), strconv.Itoa(v.KassaNo), csvText(v.CashierName), kind,
			csvText(v.PaymentMethod), csvInt(v.CashUZS), csvInt(v.CardUZS), csvInt(v.DebtUZS), csvInt(v.DiscountUZS),
			csvInt(v.TotalUZS), csvInt(v.NetProfitUZS), csvInt(v.ItemsCount), csvText(v.CustomerName),
		})
	}
	writeCSV(w, "savdo.csv", []string{"Sana", "Chek raqami", "Kassa", "Kassir", "Turi", "To'lov", "Naqd", "Karta",
		"Nasiya", "Chegirma", "Jami", "Foyda", "Qatorlar", "Mijoz"}, rows)
}

func (a *API) exportProducts(w http.ResponseWriter, r *http.Request) ([]models.Product, bool) {
	st, ok := a.boStore(w)
	if !ok {
		return nil, false
	}
	list, _, err := st.WebListProducts(r.Context(), "", "all", webExportMaxRows, 0)
	if err != nil {
		webFail(w, err, "export products")
		return nil, false
	}
	return list, true
}

func optInt(v *int64) string {
	if v == nil {
		return ""
	}
	return csvInt(*v)
}

func (a *API) handleWebExportProducts(w http.ResponseWriter, r *http.Request, _ *webSess) {
	list, ok := a.exportProducts(w, r)
	if !ok {
		return
	}
	rows := make([][]string, 0, len(list))
	for _, p := range list {
		pb := ""
		if p.PackBarcode != nil {
			pb = *p.PackBarcode
		}
		rows = append(rows, []string{
			csvText(p.Name), csvText(p.Barcode), csvText(pb), csvText(p.SKU), csvText(p.Category), csvText(p.Unit),
			csvInt(p.PackQty), csvInt(p.SalePrice), optInt(p.PackSalePrice), csvInt(p.CostPrice),
			csvInt(p.MinStockQty), csvInt(p.MinQty), csvInt(p.MaxQty), csvInt(p.StockQty),
		})
	}
	writeCSV(w, "tovarlar.csv", []string{"Nomi", "Shtrix-kod", "Blok shtrix-kodi", "SKU", "Kategoriya", "Birlik",
		"Blokda (dona)", "Sotish narxi", "Blok narxi", "Kelish narxi", "Kam qoldiq chegarasi", "Min", "Max", "Qoldiq"}, rows)
}

func (a *API) handleWebExportStock(w http.ResponseWriter, r *http.Request, _ *webSess) {
	list, ok := a.exportProducts(w, r)
	if !ok {
		return
	}
	rows := make([][]string, 0, len(list))
	for _, p := range list {
		blocks, units := "", ""
		if !p.IsWeighed && p.PackQty > 1 {
			blocks, units = csvInt(p.StockQty/p.PackQty), csvInt(p.StockQty%p.PackQty)
		}
		qtyUnit := "dona"
		if p.IsWeighed {
			qtyUnit = "gramm/ml/mm"
		}
		rows = append(rows, []string{
			csvText(p.Name), csvText(p.Barcode), csvText(p.Unit), csvInt(p.StockQty), qtyUnit, blocks, units,
			csvInt(p.CostPrice), csvInt(lineAmount(p.IsWeighed, p.CostPrice, p.StockQty)),
			csvInt(lineAmount(p.IsWeighed, p.SalePrice, p.StockQty)),
		})
	}
	writeCSV(w, "qoldiq.csv", []string{"Nomi", "Shtrix-kod", "Birlik", "Qoldiq", "Qoldiq birligi", "Blok", "Dona",
		"Kelish narxi", "Qiymati (kelish)", "Qiymati (sotish)"}, rows)
}
