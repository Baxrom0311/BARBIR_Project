package handlers

import (
	"log"
	"net/http"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

var cafeStatsZone = time.FixedZone("Asia/Tashkent", 5*60*60)

// cafeStatsRange reads ?from=YYYY-MM-DD&to=YYYY-MM-DD (Asia/Tashkent days, both included). Missing `to` = today,
// missing `from` = `to`. The error is the JSON error code of a 400 reply.
func cafeStatsRange(q interface{ Get(string) string }, now time.Time) (from, to string, errCode string) {
	today := now.In(cafeStatsZone).Format("2006-01-02")
	rawTo := strings.TrimSpace(q.Get("to"))
	if rawTo == "" {
		rawTo = today
	}
	rawFrom := strings.TrimSpace(q.Get("from"))
	if rawFrom == "" {
		rawFrom = rawTo
	}
	f, err1 := time.Parse("2006-01-02", rawFrom)
	t, err2 := time.Parse("2006-01-02", rawTo)
	if err1 != nil || err2 != nil {
		return "", "", "invalid_date"
	}
	if f.After(t) {
		return "", "", "invalid_range"
	}
	if days := int(t.Sub(f).Hours()/24) + 1; days > models.CafeStatsMaxDays {
		return "", "", "range_too_long"
	}
	return f.Format("2006-01-02"), t.Format("2006-01-02"), ""
}

// handleCafeStats: GET /api/v1/cafe/stats?from=YYYY-MM-DD&to=YYYY-MM-DD -> models.CafePeriodStats.
func (a *API) handleCafeStats(w http.ResponseWriter, r *http.Request) {
	cs, ok := a.cafeStore(w)
	if !ok {
		return
	}
	from, to, code := cafeStatsRange(r.URL.Query(), a.shiftNow())
	if code != "" {
		writeJSON(w, http.StatusBadRequest, map[string]any{"error": code, "max_days": models.CafeStatsMaxDays})
		return
	}
	st, err := cs.CafeStatsRange(r.Context(), from, to)
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[cafe] stats %s..%s failed: %v", from, to, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	writeJSON(w, http.StatusOK, st)
}
