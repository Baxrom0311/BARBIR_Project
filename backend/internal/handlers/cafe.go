package handlers

import (
	"io"
	"log"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

func (a *API) cafeStore(w http.ResponseWriter) (db.CafeStore, bool) {
	if cs, ok := a.Store.(db.CafeStore); ok {
		return cs, true
	}
	writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "features_unsupported"})
	return nil, false
}

// handleGetShopFeatures: GET /api/v1/shop/features -> {features:{...}, updated_at}. Never set = {} and "".
func (a *API) handleGetShopFeatures(w http.ResponseWriter, r *http.Request) {
	cs, ok := a.cafeStore(w)
	if !ok {
		return
	}
	f, err := cs.GetShopFeatures(r.Context())
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[features] get failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	writeJSON(w, http.StatusOK, f)
}

// handlePutShopFeatures: PUT /api/v1/shop/features with the feature object itself as the body (the desktop
// CafeFeatures JSON). It is applied as a cafe_features sync event, so the kassas and phones pull it too.
func (a *API) handlePutShopFeatures(w http.ResponseWriter, r *http.Request) {
	if _, ok := a.cafeStore(w); !ok {
		return
	}
	r.Body = http.MaxBytesReader(w, r.Body, models.MaxShopFeaturesBytes+1)
	raw, err := io.ReadAll(r.Body)
	if err != nil {
		writeJSON(w, http.StatusRequestEntityTooLarge, map[string]string{"error": "features_too_large"})
		return
	}
	features, err := models.ValidateShopFeatures(raw)
	if err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_features", "detail": err.Error()})
		return
	}
	deviceID := strings.TrimSpace(r.Header.Get("X-Device-ID"))
	if !a.touchDevice(w, r, deviceID) {
		return
	}
	if deviceID == "" {
		deviceID = "api-client"
	}
	now := time.Now().UTC().Format(time.RFC3339Nano)
	// A body without updated_at (admin panel) is stamped now, so it wins over older kassa saves and the kassas
	// adopt it by last-writer-wins.
	if features, err = models.StampFeatures(features, now); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_features", "detail": err.Error()})
		return
	}
	evID := "direct-cf-" + strconv.FormatInt(time.Now().UnixNano(), 36)
	effects, err := a.Store.ProcessSyncBatch(r.Context(), deviceID, []models.OutboxEvent{{
		ID: evID, EventType: "cafe_features", EntityID: "cafe_features", Payload: features, CreatedAt: now,
	}})
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[features] put device=%s failed: %v", deviceID, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	if effects == nil || !containsString(effects.AcceptedIDs, evID) {
		writeJSON(w, http.StatusUnprocessableEntity, map[string]string{"error": "features_rejected"})
		return
	}
	a.handleGetShopFeatures(w, r)
}
