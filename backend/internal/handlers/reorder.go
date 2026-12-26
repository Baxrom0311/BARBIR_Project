package handlers

import (
	"log"
	"net/http"

	"github.com/Vafoyev/baribr-backend/internal/db"
)

// handleReportReorder: GET /api/v1/reports/reorder - products at or below their min_qty with a suggested order.
func (a *API) handleReportReorder(w http.ResponseWriter, r *http.Request) {
	st, ok := a.Store.(db.ReorderStore)
	if !ok {
		writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "reports_require_postgresql"})
		return
	}
	items, err := st.ReorderCandidates(r.Context())
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[reports] reorder failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"items": items})
}

// handleReportForecast: GET /api/v1/reports/forecast?days=28 - average daily sales and days of stock left.
func (a *API) handleReportForecast(w http.ResponseWriter, r *http.Request) {
	st, ok := a.Store.(db.ReorderStore)
	if !ok {
		writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "reports_require_postgresql"})
		return
	}
	days, ok := intParam(r, "days", 28, 1, 365)
	if !ok {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_days"})
		return
	}
	items, err := st.SalesVelocity(r.Context(), days, a.shiftNow())
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[reports] forecast failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	db.SortForecast(items)
	writeJSON(w, http.StatusOK, map[string]any{"days": days, "items": items})
}
