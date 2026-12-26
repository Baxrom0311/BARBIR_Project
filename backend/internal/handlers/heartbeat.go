package handlers

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"net/http"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

const (
	heartbeatMaxBody = 4 << 10
	// A kassa silent for longer than heartbeatSilent (during working hours) is reported once per
	// heartbeatThrottle; after heartbeatGiveUp it is considered switched off for good and no longer reported.
	heartbeatSilent   = 30 * time.Minute
	heartbeatThrottle = time.Hour
	heartbeatGiveUp   = 24 * time.Hour
	heartbeatTick     = 5 * time.Minute
	// Working hours (Tashkent): from workStartHour (inclusive) to workEndHour (exclusive).
	workStartHour = 8
	workEndHour   = 22
)

func (a *API) heartbeatStore(w http.ResponseWriter) (db.HeartbeatStore, bool) {
	if st, ok := a.Store.(db.HeartbeatStore); ok {
		return st, true
	}
	writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "heartbeat_requires_postgresql"})
	return nil, false
}

// deviceFromHeader reads and validates X-Device-ID, answering 400 itself.
func deviceFromHeader(w http.ResponseWriter, r *http.Request) (string, bool) {
	id := strings.TrimSpace(r.Header.Get("X-Device-ID"))
	if id == "" {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "device_id_required"})
		return "", false
	}
	if !validDeviceID(id) {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_device_id"})
		return "", false
	}
	return id, true
}

// handleHeartbeat: POST /api/v1/heartbeat. Stores the kassa's health snapshot; never blocks selling.
func (a *API) handleHeartbeat(w http.ResponseWriter, r *http.Request) {
	st, ok := a.heartbeatStore(w)
	if !ok {
		return
	}
	deviceID, ok := deviceFromHeader(w, r)
	if !ok {
		return
	}
	r.Body = http.MaxBytesReader(w, r.Body, heartbeatMaxBody)
	var hb models.DeviceHeartbeat
	if err := json.NewDecoder(r.Body).Decode(&hb); err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_body"})
		return
	}
	hb = sanitizeHeartbeat(hb)
	if !a.touchDevice(w, r, deviceID) {
		return
	}
	if err := st.SaveHeartbeat(r.Context(), deviceID, hb); err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[heartbeat] save %s failed: %v", deviceID, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true, "server_time": a.shiftNow().UTC().Format(time.RFC3339)})
}

// sanitizeHeartbeat clamps client values: counters >= 0, kassa_no 0..999, short valid-UTF-8 strings.
func sanitizeHeartbeat(hb models.DeviceHeartbeat) models.DeviceHeartbeat {
	hb.LastSeen = ""
	hb.Version = hbText(hb.Version, 32)
	hb.LastBackupAt = hbText(hb.LastBackupAt, 40)
	if hb.Pending < 0 {
		hb.Pending = 0
	}
	if hb.Failed < 0 {
		hb.Failed = 0
	}
	if hb.KassaNo < 0 || hb.KassaNo > 999 {
		hb.KassaNo = 0
	}
	return hb
}

// hbText trims s, drops invalid UTF-8 / control characters (PostgreSQL refuses them) and cuts it to n runes.
func hbText(s string, n int) string {
	s = strings.TrimSpace(s)
	if !utf8.ValidString(s) {
		return ""
	}
	var b strings.Builder
	count := 0
	for _, c := range s {
		if c < 0x20 || c == 0x7f {
			continue
		}
		if count == n {
			break
		}
		b.WriteRune(c)
		count++
	}
	return b.String()
}

// handleKassaNo: POST /api/v1/devices/kassa-no {"preferred": n} (body optional; X-Kassa-No is used when the
// body has no preferred number). Returns {kassa_no, conflict, suggested?}; never refuses a preferred number.
func (a *API) handleKassaNo(w http.ResponseWriter, r *http.Request) {
	st, ok := a.heartbeatStore(w)
	if !ok {
		return
	}
	deviceID, ok := deviceFromHeader(w, r)
	if !ok {
		return
	}
	r.Body = http.MaxBytesReader(w, r.Body, heartbeatMaxBody)
	var body struct {
		Preferred int `json:"preferred"`
		KassaNo   int `json:"kassa_no"`
	}
	if err := json.NewDecoder(r.Body).Decode(&body); err != nil && !errors.Is(err, io.EOF) {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_body"})
		return
	}
	preferred := body.Preferred
	if preferred == 0 {
		preferred = body.KassaNo
	}
	if preferred == 0 {
		if n, err := strconv.Atoi(strings.TrimSpace(r.Header.Get("X-Kassa-No"))); err == nil {
			preferred = n
		}
	}
	if preferred < 1 || preferred > 999 {
		preferred = 0
	}
	// Register the device without the header number: the number is decided below, under the shop lock.
	r.Header.Del("X-Kassa-No")
	if !a.touchDevice(w, r, deviceID) {
		return
	}
	res, err := st.AssignKassaNo(r.Context(), deviceID, preferred)
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[kassa-no] %s failed: %v", deviceID, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	writeJSON(w, http.StatusOK, res)
}

// handleReportToday: GET /api/v1/reports/today.
func (a *API) handleReportToday(w http.ResponseWriter, r *http.Request) {
	st, ok := a.Store.(db.ReportStore)
	if !ok {
		writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "reports_require_postgresql"})
		return
	}
	rep, err := st.TodayReport(r.Context(), a.shiftNow())
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[reports] today failed: %v", err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	writeJSON(w, http.StatusOK, rep)
}

// ---------------------------------------------------------------------------------------------------------
// Heartbeat alerts (optional: HEARTBEAT_ALERTS=true, default off). The Telegram bot serves the owner of the
// default shop only, so only that shop is watched.
// ---------------------------------------------------------------------------------------------------------

// inWorkingHours reports whether t (any zone) falls into the Tashkent working hours.
func inWorkingHours(t time.Time) bool {
	h := t.In(time.FixedZone("Asia/Tashkent", 5*60*60)).Hour()
	return h >= workStartHour && h < workEndHour
}

// heartbeatProblems lists what is wrong with one kassa right now (empty = healthy).
func heartbeatProblems(deviceID string, hb models.DeviceHeartbeat, now time.Time) []string {
	name := deviceID
	if hb.KassaNo > 0 {
		name = "Kassa " + strconv.Itoa(hb.KassaNo)
	}
	var out []string
	if seen, err := time.Parse(time.RFC3339, hb.LastSeen); err == nil {
		age := now.Sub(seen)
		if age > heartbeatSilent && age < heartbeatGiveUp && inWorkingHours(now) {
			out = append(out, fmt.Sprintf("%s: %d daqiqadan beri aloqa yo'q", name, int(age.Minutes())))
		}
	}
	if hb.Failed > 0 {
		out = append(out, fmt.Sprintf("%s: %d ta hodisa serverga yuborilmadi (xato)", name, hb.Failed))
	}
	if hb.QuickCheckOK != nil && !*hb.QuickCheckOK {
		out = append(out, name+": baza tekshiruvi (quick_check) xato berdi")
	}
	return out
}

// heartbeatAlertTick sends one message per problematic device, at most once per heartbeatThrottle each.
// sent remembers when a device was last reported (owned by the caller's loop).
func heartbeatAlertTick(now time.Time, hbs map[string]models.DeviceHeartbeat, sent map[string]time.Time, send func(string)) {
	for id, hb := range hbs {
		problems := heartbeatProblems(id, hb, now)
		if len(problems) == 0 {
			delete(sent, id)
			continue
		}
		if last, ok := sent[id]; ok && now.Sub(last) < heartbeatThrottle {
			continue
		}
		sent[id] = now
		send("KASSA OGOHLANTIRISH\n" + strings.Join(problems, "\n"))
	}
}

// RunHeartbeatAlerts checks the stored heartbeats every few minutes until ctx ends. Call it from main only
// when HEARTBEAT_ALERTS=true.
func (a *API) RunHeartbeatAlerts(ctx context.Context) {
	st, ok := a.Store.(db.HeartbeatStore)
	if !ok || a.Bot == nil {
		log.Printf("[heartbeat] alerts not started (needs PostgreSQL and the Telegram bot)")
		return
	}
	log.Printf("[heartbeat] alerts on")
	sent := map[string]time.Time{}
	t := time.NewTicker(heartbeatTick)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
			hbs, err := st.ListHeartbeats(db.WithShop(ctx, db.DefaultShop))
			if err != nil {
				log.Printf("[heartbeat] list failed: %v", err)
				continue
			}
			heartbeatAlertTick(time.Now(), hbs, sent, a.Bot.Alert)
		}
	}
}
