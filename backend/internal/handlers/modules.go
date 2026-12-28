package handlers

import (
	"encoding/json"
	"io"
	"log"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Business type + modules (docs/design/business-types.md, models/modules.go).
//   GET/PUT /api/v1/shop/modules                 the owner (shop token)
//   GET/PUT /api/v1/admin/shops/{shop}/modules   the vendor (LICENSE_ADMIN_TOKEN)
// A PUT is applied as a business_modules sync event, so the kassas and phones pull it like any other change.

func (a *API) modulesStore(w http.ResponseWriter) (db.ModulesStore, bool) {
	if ms, ok := a.Store.(db.ModulesStore); ok {
		return ms, true
	}
	writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "modules_unsupported"})
	return nil, false
}

// handleGetShopModules answers models.ShopModulesView: resolved business type, overrides, effective modules and
// the registry. A shop that never saved a profile gets configured=false with every built module effective.
func (a *API) handleGetShopModules(w http.ResponseWriter, r *http.Request) {
	ms, ok := a.modulesStore(w)
	if !ok {
		return
	}
	bm, features, err := ms.GetShopModules(r.Context())
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[modules] get failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	writeJSON(w, http.StatusOK, models.BuildShopModulesView(bm, features))
}

// handlePutShopModules: body {business_type, modules:{code: bool}}. Unknown codes and switching ON a module that is
// not built yet ("Tez orada") are refused with 400. Answers the GET view.
func (a *API) handlePutShopModules(w http.ResponseWriter, r *http.Request) {
	a.putShopModules(w, r, strings.TrimSpace(r.Header.Get("X-Device-ID")), true)
}

// handleAdminPutShopModules is the vendor's PUT (shop from the path, adminShopScope).
func (a *API) handleAdminPutShopModules(w http.ResponseWriter, r *http.Request) {
	a.putShopModules(w, r, "vendor-admin", false)
}

func (a *API) putShopModules(w http.ResponseWriter, r *http.Request, deviceID string, touch bool) {
	if _, ok := a.modulesStore(w); !ok {
		return
	}
	r.Body = http.MaxBytesReader(w, r.Body, models.MaxBusinessModulesBytes+1)
	raw, err := io.ReadAll(r.Body)
	if err != nil {
		writeJSON(w, http.StatusRequestEntityTooLarge, map[string]string{"error": "modules_too_large"})
		return
	}
	bm, err := models.ParseBusinessModules(raw, true)
	if err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_modules", "detail": err.Error()})
		return
	}
	for code, on := range bm.Modules {
		if m, _ := models.ModuleByCode(code); on && m.Kind == models.ModuleSoon {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "module_not_available", "detail": code})
			return
		}
	}
	if touch && !a.touchDevice(w, r, deviceID) {
		return
	}
	if deviceID == "" {
		deviceID = "api-client"
	}
	now := time.Now().UTC().Format(time.RFC3339Nano)
	// The server's clock stamps a direct PUT so it wins over older kassa saves (last writer wins).
	bm.UpdatedAt = now
	payload, err := json.Marshal(bm)
	if err != nil {
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	evID := "direct-bm-" + strconv.FormatInt(time.Now().UnixNano(), 36)
	effects, err := a.Store.ProcessSyncBatch(r.Context(), deviceID, []models.OutboxEvent{{
		ID: evID, EventType: "business_modules", EntityID: "business_modules", Payload: payload, CreatedAt: now,
	}})
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[modules] put device=%s failed: %v", deviceID, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	if effects == nil || !containsString(effects.AcceptedIDs, evID) {
		writeJSON(w, http.StatusUnprocessableEntity, map[string]string{"error": "modules_rejected"})
		return
	}
	a.handleGetShopModules(w, r)
}
