package handlers

import (
	"errors"
	"log"
	"net/http"
	"strconv"
	"strings"

	"github.com/Vafoyev/baribr-backend/internal/db"
)

// handleRestoreSnapshot serves GET /api/v1/restore/snapshot: a paginated export of the caller's shop so a
// new or reinstalled kassa can rebuild its state (docs/SYNC_PROTOCOL.md "Restore snapshot").
func (a *API) handleRestoreSnapshot(w http.ResponseWriter, r *http.Request) {
	deviceID := strings.TrimSpace(r.Header.Get("X-Device-ID"))
	if deviceID == "" {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "device_id_required"})
		return
	}
	if !validDeviceID(deviceID) {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_device_id"})
		return
	}
	rs, ok := a.Store.(db.Restorer)
	if !ok {
		writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "restore_unsupported"})
		return
	}
	if !a.checkLicenseForSync(w, r) {
		return
	}
	if !a.touchDevice(w, r, deviceID) {
		return
	}
	q := r.URL.Query()
	section := strings.TrimSpace(q.Get("section"))
	switch section {
	case db.SectionProducts, db.SectionCustomers, db.SectionSuppliers, db.SectionSales, db.SectionShifts, db.SectionCashOps,
		db.SectionCafeConfig, db.SectionLoyalty, db.SectionStock, db.SectionVariants, db.SectionDiscountRules,
		db.SectionPriceLists, db.SectionModules:
	case db.SectionStaff:
		// PIN hashes go to kassas only (exactly what their sync pull already carries); a phone never needs them.
		if isMobileDevice(deviceID) {
			writeJSON(w, http.StatusForbidden, map[string]string{"error": "kassa_only_section"})
			return
		}
	default:
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_section"})
		return
	}
	kassa := 0
	if raw := strings.TrimSpace(q.Get("kassa_no")); raw != "" {
		n, err := strconv.Atoi(raw)
		if err != nil || n < 0 || n > 999 {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_kassa_no"})
			return
		}
		kassa = n
	} else if section == db.SectionSales || section == db.SectionShifts || section == db.SectionCashOps {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "kassa_no_required"})
		return
	}
	limit := 0
	if raw := strings.TrimSpace(q.Get("limit")); raw != "" {
		n, err := strconv.Atoi(raw)
		if err != nil || n < 1 {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_limit"})
			return
		}
		limit = n // the store clamps to 500
	}
	page, err := rs.Snapshot(r.Context(), section, kassa, q.Get("cursor"), limit)
	if err != nil {
		if errors.Is(err, db.ErrInvalidCursor) {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_cursor"})
			return
		}
		log.Printf("[restore] snapshot section=%s device=%s failed: %v", section, deviceID, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "snapshot failed"})
		return
	}
	writeJSON(w, http.StatusOK, page)
}
