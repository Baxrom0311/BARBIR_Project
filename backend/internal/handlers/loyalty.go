package handlers

import (
	"log"
	"net/http"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

// handleLoyaltyBalance: GET /api/v1/loyalty/{phone} -> models.LoyaltyBalance (balance + newest entries) of the
// caller's shop. The phone may be written any way the kassa accepts (901234567, +998901234567, "+998 90 123 45 67").
func (a *API) handleLoyaltyBalance(w http.ResponseWriter, r *http.Request) {
	ls, ok := a.Store.(db.LoyaltyStore)
	if !ok {
		writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "loyalty_unsupported"})
		return
	}
	phone, err := models.NormalizeUzPhone(r.PathValue("phone"))
	if err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_phone", "detail": err.Error()})
		return
	}
	out, err := ls.LoyaltyBalance(r.Context(), phone, models.LoyaltyEntriesLimit)
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[loyalty] balance failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	writeJSON(w, http.StatusOK, out)
}
