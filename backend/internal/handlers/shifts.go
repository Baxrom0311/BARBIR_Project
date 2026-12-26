package handlers

import (
	"encoding/json"
	"errors"
	"log"
	"net/http"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

const (
	shiftsDefaultPage = 50
	shiftsMaxPage     = 200
	shiftsMaxBody     = 4 << 10
	defaultAcceptedBy = "Egasi (telefon)"
)

// shiftStore returns the PostgreSQL shift store; other stores answer 501 (same rule as analytics).
func (a *API) shiftStore(w http.ResponseWriter) (db.ShiftStore, bool) {
	if st, ok := a.Store.(db.ShiftStore); ok {
		return st, true
	}
	writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "shifts_require_postgresql"})
	return nil, false
}

func (a *API) shiftNow() time.Time {
	if a.analyticsNow != nil {
		return a.analyticsNow()
	}
	return time.Now()
}

func shiftError(w http.ResponseWriter, err error, what string) {
	switch {
	case errors.Is(err, db.ErrShiftNotFound):
		writeJSON(w, http.StatusNotFound, map[string]string{"error": "shift_not_found"})
	case errors.Is(err, db.ErrShiftNotPending):
		writeJSON(w, http.StatusConflict, map[string]string{"error": "shift_not_pending"})
	case errors.Is(err, db.ErrInvalidAmount):
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_amount"})
	case errors.Is(err, db.ErrInvalidShiftCursor):
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_cursor"})
	case writeBusy(w, err):
	default:
		log.Printf("[shifts] %s failed: %v", what, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
	}
}

// handleListShifts: GET /api/v1/shifts.
func (a *API) handleListShifts(w http.ResponseWriter, r *http.Request) {
	st, ok := a.shiftStore(w)
	if !ok {
		return
	}
	q := r.URL.Query()
	f := db.ShiftFilter{Status: q.Get("status"), Cashier: strings.TrimSpace(q.Get("cashier")), Cursor: q.Get("cursor"), Now: a.shiftNow()}
	switch f.Status {
	case "", "open", "closed", "pending", "forgotten", "attention":
	default:
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_status"})
		return
	}
	var pok bool
	if f.Limit, pok = intParam(r, "limit", shiftsDefaultPage, 1, shiftsMaxPage); !pok {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_params"})
		return
	}
	if f.KassaNo, pok = intParam(r, "kassa_no", 0, 0, 999); !pok {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_params"})
		return
	}
	for name, dst := range map[string]**time.Time{"from": &f.From, "to": &f.To} {
		if v := q.Get(name); v != "" {
			t, err := time.Parse(time.RFC3339, v)
			if err != nil {
				writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_params"})
				return
			}
			*dst = &t
		}
	}
	list, next, err := st.ListShifts(r.Context(), f)
	if err != nil {
		shiftError(w, err, "list shifts")
		return
	}
	var cursor any
	if next != "" {
		cursor = next
	}
	writeJSON(w, http.StatusOK, map[string]any{"shifts": list, "next_cursor": cursor})
}

// handleShiftsSummary: GET /api/v1/shifts/summary.
func (a *API) handleShiftsSummary(w http.ResponseWriter, r *http.Request) {
	st, ok := a.shiftStore(w)
	if !ok {
		return
	}
	sum, err := st.ShiftSummary(r.Context(), a.shiftNow())
	if err != nil {
		shiftError(w, err, "shift summary")
		return
	}
	writeJSON(w, http.StatusOK, sum)
}

type shiftDetail struct {
	models.ShiftView
	CashOps []models.CashOp `json:"cash_ops"`
}

// handleGetShift: GET /api/v1/shifts/{id}.
func (a *API) handleGetShift(w http.ResponseWriter, r *http.Request) {
	st, ok := a.shiftStore(w)
	if !ok {
		return
	}
	v, ops, err := st.GetShift(r.Context(), r.PathValue("id"), a.shiftNow())
	if err != nil {
		shiftError(w, err, "get shift")
		return
	}
	writeJSON(w, http.StatusOK, shiftDetail{ShiftView: *v, CashOps: ops})
}

// handleAcceptShift: POST /api/v1/shifts/{id}/accept {"received_cash": n, "accepted_by": "optional name"}.
func (a *API) handleAcceptShift(w http.ResponseWriter, r *http.Request) {
	st, ok := a.shiftStore(w)
	if !ok {
		return
	}
	r.Body = http.MaxBytesReader(w, r.Body, shiftsMaxBody)
	var body struct {
		ReceivedCash *int64 `json:"received_cash"`
		AcceptedBy   string `json:"accepted_by"`
	}
	if err := json.NewDecoder(r.Body).Decode(&body); err != nil || body.ReceivedCash == nil || *body.ReceivedCash < 0 {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_amount"})
		return
	}
	by := strings.TrimSpace(body.AcceptedBy)
	if by == "" {
		by = defaultAcceptedBy
	}
	if rs := []rune(by); len(rs) > 80 {
		by = string(rs[:80])
	}
	v, err := st.AcceptShift(r.Context(), r.PathValue("id"), *body.ReceivedCash, by, a.shiftNow())
	if err != nil {
		shiftError(w, err, "accept shift")
		return
	}
	writeJSON(w, http.StatusOK, v)
}
