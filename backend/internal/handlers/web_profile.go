package handlers

import (
	"net/http"
	"strings"
	"unicode/utf8"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Owner web back-office: profile edits (docs/SYNC_PROTOCOL.md "Profile sync").
//
//	POST/PUT /customers[/{id}]   -> customer_upsert   (name, phone, notes; never the balance)
//	POST/PUT /suppliers[/{id}]   -> supplier_upsert   (name, phone, notes, payment deadline)
//	GET/PUT  /settings           -> shop_settings     (shop name / phone, receipt address, header, footer)
//	GET/PUT  /quick-products     -> quick_products    (the sales screen's quick product buttons)
//
// Like every other web write these are ONE sync event each, processed by ProcessSyncBatch exactly like a kassa
// push (device "web:<account>"), stamped newer than the stored version so the edit wins last-writer-wins. Printer,
// paper, copies, kassa number and secrets are kassa-local and cannot be set here.

func (a *API) registerProfileRoutes(handle func(string, func(http.ResponseWriter, *http.Request))) {
	const p = "/api/v1/web/shops/{shop_id}"
	handle("POST "+p+"/customers", a.webShop(a.handleWebSaveParty(false, true)))
	handle("PUT "+p+"/customers/{id}", a.webShop(a.handleWebSaveParty(false, false)))
	handle("POST "+p+"/suppliers", a.webShop(a.handleWebSaveParty(true, true)))
	handle("PUT "+p+"/suppliers/{id}", a.webShop(a.handleWebSaveParty(true, false)))
	handle("GET "+p+"/settings", a.webShop(a.handleWebGetSettings))
	handle("PUT "+p+"/settings", a.webShop(a.handleWebPutSettings))
	handle("GET "+p+"/quick-products", a.webShop(a.handleWebGetQuick))
	handle("PUT "+p+"/quick-products", a.webShop(a.handleWebPutQuick))
}

func (a *API) profStore(w http.ResponseWriter) (db.ProfileStore, bool) {
	if st, ok := a.Store.(db.ProfileStore); ok {
		return st, true
	}
	authErr(w, http.StatusNotImplemented, "backoffice_requires_postgresql")
	return nil, false
}

// partyPhone normalizes a typed phone to the kassa's format "+998 90 123 45 67" ("" stays "").
func partyPhone(raw string) (string, bool) {
	p, ok := normalizeStaffPhone(raw)
	if !ok || p == "" {
		return p, ok
	}
	d := p[4:] // 9 digits
	return "+998 " + d[0:2] + " " + d[2:5] + " " + d[5:7] + " " + d[7:9], true
}

func phoneDigits(s string) string {
	var b strings.Builder
	for _, c := range s {
		if c >= '0' && c <= '9' {
			b.WriteRune(c)
		}
	}
	return b.String()
}

type webPartyIn struct {
	Name              *string `json:"name"`
	Phone             *string `json:"phone"`
	Notes             *string `json:"notes"`
	DeadlineAt        *string `json:"deadline_at"`
	ExpectedUpdatedAt string  `json:"expected_updated_at"`
}

// handleWebSaveParty creates (POST) or edits (PUT /{id}) a customer or supplier. Absent fields keep their value.
func (a *API) handleWebSaveParty(supplier, create bool) func(http.ResponseWriter, *http.Request, *webSess) {
	return func(w http.ResponseWriter, r *http.Request, s *webSess) {
		st, ok := a.boStore(w)
		if !ok {
			return
		}
		var in webPartyIn
		if !readWebJSON(w, r, &in) {
			return
		}
		ctx := r.Context()
		var existing *db.WebParty
		if !create {
			p, _, err := st.WebGetParty(ctx, supplier, r.PathValue("id"))
			if err != nil {
				webFail(w, err, "party")
				return
			}
			existing = p
			if in.ExpectedUpdatedAt != "" && in.ExpectedUpdatedAt != p.ProfileUpdatedAt {
				writeJSON(w, http.StatusConflict, map[string]any{"error": "stale", "party": p})
				return
			}
		}
		payload := map[string]any{}
		if in.Name != nil || create {
			raw := ""
			if in.Name != nil {
				raw = *in.Name
			}
			name, ok := cleanText(raw, models.MaxPartyName)
			if !ok || utf8.RuneCountInString(name) < 2 {
				authErr(w, http.StatusBadRequest, "invalid_name")
				return
			}
			key := "full_name"
			if supplier {
				key = "name"
			}
			payload[key] = name
		}
		if in.Phone != nil {
			phone, ok := partyPhone(*in.Phone)
			if !ok {
				authErr(w, http.StatusBadRequest, "invalid_phone")
				return
			}
			payload["phone"] = phone
		}
		if in.Notes != nil {
			notes := strings.TrimSpace(*in.Notes)
			if notes != "" {
				n, ok := cleanText(notes, models.MaxPartyNotes)
				if !ok {
					authErr(w, http.StatusBadRequest, "invalid_note")
					return
				}
				notes = n
			}
			payload["notes"] = notes
		}
		if in.DeadlineAt != nil {
			if !supplier {
				authErr(w, http.StatusBadRequest, "invalid_deadline")
				return
			}
			d := strings.TrimSpace(*in.DeadlineAt)
			if d != "" && !webDateRe.MatchString(d) {
				authErr(w, http.StatusBadRequest, "invalid_deadline")
				return
			}
			payload["deadline_at"] = d
		}
		// The kassas refuse a second customer / supplier with the same phone (or, on create, the same name).
		if dup, err := partyTaken(r, st, supplier, payload, existing); err != nil {
			webFail(w, err, "party duplicate check")
			return
		} else if dup != "" {
			writeJSON(w, http.StatusConflict, map[string]any{"error": dup})
			return
		}
		id, prev := "", ""
		if existing != nil {
			id, prev = existing.ID, existing.ProfileUpdatedAt
		} else {
			id = newUUIDv7()
			payload["created_at"] = webNowISO()
		}
		payload["id"] = id
		payload["updated_at"] = webStamp(prev)
		evType := "customer_upsert"
		if supplier {
			evType = "supplier_upsert"
		}
		evID, err := a.emitWebEvent(ctx, s, evType, id, payload)
		if err != nil {
			webFail(w, err, evType)
			return
		}
		p, lines, err := st.WebGetParty(ctx, supplier, id)
		if err != nil {
			webFail(w, err, "party reload")
			return
		}
		status := http.StatusOK
		if create {
			status = http.StatusCreated
		}
		writeJSON(w, status, map[string]any{"party": p, "ledger": lines, "event_id": evID})
	}
}

// partyTaken returns "phone_taken" / "name_taken" when another party of the same kind already uses them.
func partyTaken(r *http.Request, st db.BackofficeStore, supplier bool, payload map[string]any, existing *db.WebParty) (string, error) {
	phone, _ := payload["phone"].(string)
	name, _ := payload["name"].(string)
	if !supplier {
		name, _ = payload["full_name"].(string)
	}
	if existing != nil {
		name = "" // renaming to a name another party has is allowed (only phones identify a party)
	}
	if phone == "" && name == "" {
		return "", nil
	}
	list, err := st.WebListParties(r.Context(), supplier)
	if err != nil {
		return "", err
	}
	for _, o := range list {
		if existing != nil && o.ID == existing.ID {
			continue
		}
		if phone != "" && phoneDigits(o.Phone) == phoneDigits(phone) {
			return "phone_taken", nil
		}
		if name != "" && strings.EqualFold(o.Name, name) {
			return "name_taken", nil
		}
	}
	return "", nil
}

// --- shop & receipt settings -------------------------------------------------------------------------------------

func (a *API) handleWebGetSettings(w http.ResponseWriter, r *http.Request, _ *webSess) {
	st, ok := a.profStore(w)
	if !ok {
		return
	}
	v, err := st.WebGetShopSettings(r.Context())
	if err != nil {
		webFail(w, err, "settings")
		return
	}
	writeJSON(w, http.StatusOK, v)
}

// handleWebPutSettings: PUT {settings: {store_name?, store_phone?, receipt_address?, receipt_tagline?,
// receipt_footer?}}. Only the keys sent change; any other key is refused (device-local settings never sync).
func (a *API) handleWebPutSettings(w http.ResponseWriter, r *http.Request, s *webSess) {
	st, ok := a.profStore(w)
	if !ok {
		return
	}
	var in struct {
		Settings map[string]string `json:"settings"`
	}
	if !readWebJSON(w, r, &in) {
		return
	}
	if len(in.Settings) == 0 {
		authErr(w, http.StatusBadRequest, "invalid_settings")
		return
	}
	out := map[string]string{}
	for k, v := range in.Settings {
		max, known := models.ShopSettingKeys[k]
		if !known {
			authErr(w, http.StatusBadRequest, "unknown_setting")
			return
		}
		v = strings.TrimSpace(v)
		if v != "" {
			c, ok := cleanText(v, max)
			if !ok {
				authErr(w, http.StatusBadRequest, "invalid_"+k)
				return
			}
			v = c
		}
		switch k {
		case "store_name":
			if utf8.RuneCountInString(v) < 2 {
				authErr(w, http.StatusBadRequest, "invalid_store_name")
				return
			}
		case "store_phone":
			p, ok := partyPhone(v)
			if !ok {
				authErr(w, http.StatusBadRequest, "invalid_phone")
				return
			}
			v = p
		}
		out[k] = v
	}
	ctx := r.Context()
	cur, err := st.WebGetShopSettings(ctx)
	if err != nil {
		webFail(w, err, "settings")
		return
	}
	latest := ""
	for _, stamp := range cur.Stamps {
		if models.ProfileStampWins(stamp, latest) {
			latest = stamp
		}
	}
	evID, err := a.emitWebEvent(ctx, s, "shop_settings", "shop", models.ShopSettingsEvent{Settings: out, UpdatedAt: webStamp(latest)})
	if err != nil {
		webFail(w, err, "shop settings")
		return
	}
	v, err := st.WebGetShopSettings(ctx)
	if err != nil {
		webFail(w, err, "settings reload")
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"settings": v.Settings, "stamps": v.Stamps, "updated_at": v.UpdatedAt, "updated_by": v.UpdatedBy, "event_id": evID})
}

// --- quick products ------------------------------------------------------------------------------------------------

func (a *API) handleWebGetQuick(w http.ResponseWriter, r *http.Request, _ *webSess) {
	st, ok := a.profStore(w)
	if !ok {
		return
	}
	v, err := st.WebGetQuickProducts(r.Context())
	if err != nil {
		webFail(w, err, "quick products")
		return
	}
	writeJSON(w, http.StatusOK, v)
}

// handleWebPutQuick: PUT {groups: [{id?, name, items: [product id]}], expected_updated_at?}: the whole layout in
// the order given (a group without id is new). 409 stale when the layout changed since the form was opened.
func (a *API) handleWebPutQuick(w http.ResponseWriter, r *http.Request, s *webSess) {
	st, ok := a.profStore(w)
	if !ok {
		return
	}
	var in struct {
		Groups            []models.QuickGroup `json:"groups"`
		ExpectedUpdatedAt *string             `json:"expected_updated_at"`
	}
	if !readWebJSON(w, r, &in) {
		return
	}
	if in.Groups == nil {
		authErr(w, http.StatusBadRequest, "invalid_groups")
		return
	}
	for i := range in.Groups {
		if strings.TrimSpace(in.Groups[i].ID) == "" {
			in.Groups[i].ID = newUUIDv7()
		}
		in.Groups[i].Position = i
	}
	groups, err := models.NormalizeQuickGroups(in.Groups)
	if err != nil {
		authErr(w, http.StatusBadRequest, "invalid_groups")
		return
	}
	ctx := r.Context()
	cur, err := st.WebGetQuickProducts(ctx)
	if err != nil {
		webFail(w, err, "quick products")
		return
	}
	if in.ExpectedUpdatedAt != nil && *in.ExpectedUpdatedAt != cur.UpdatedAt {
		writeJSON(w, http.StatusConflict, map[string]any{"error": "stale", "quick_products": cur})
		return
	}
	evID, err := a.emitWebEvent(ctx, s, "quick_products", "quick_products", models.QuickProducts{Groups: groups, UpdatedAt: webStamp(cur.UpdatedAt)})
	if err != nil {
		webFail(w, err, "quick products save")
		return
	}
	v, err := st.WebGetQuickProducts(ctx)
	if err != nil {
		webFail(w, err, "quick products reload")
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"groups": v.Groups, "updated_at": v.UpdatedAt, "updated_by": v.UpdatedBy, "event_id": evID})
}
