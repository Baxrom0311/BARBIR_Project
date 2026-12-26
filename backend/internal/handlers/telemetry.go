package handlers

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"log"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

const maxTelemetryBodyBytes = 1 << 20 // 1 MB per crash/log batch

// crashPerHour caps crash-report requests per device (a crash loop must not fill the database).
const crashPerHour = 30

type CrashBatchRequest struct {
	DeviceID string               `json:"device_id"`
	Reports  []models.CrashReport `json:"reports"`
}

type CrashBatchResponse struct {
	AcceptedIDs []string `json:"accepted_ids"`
	Stored      int      `json:"stored"`
}

// handleTelemetryCrash accepts either a single CrashReport JSON object OR a CrashBatchRequest
// (`{device_id, reports: [...]}`) so POS terminals can ship offline-queued crashes in one burst.
func (a *API) handleTelemetryCrash(w http.ResponseWriter, r *http.Request) {
	crashDev := strings.TrimSpace(r.Header.Get("X-Device-ID"))
	if len(crashDev) > maxDeviceIDLen {
		crashDev = crashDev[:maxDeviceIDLen]
	}
	if ok, wait := a.signup().crash.take("c:"+db.ShopFrom(r.Context())+"|"+crashDev, crashPerHour); !ok {
		tooManyRequests(w, wait)
		return
	}
	raw, err := io.ReadAll(io.LimitReader(r.Body, maxTelemetryBodyBytes))
	if err != nil {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid body"})
		return
	}

	var reports []models.CrashReport
	var batch CrashBatchRequest
	if err := json.Unmarshal(raw, &batch); err == nil && len(batch.Reports) > 0 {
		reports = batch.Reports
		for i := range reports {
			if reports[i].DeviceID == "" {
				reports[i].DeviceID = batch.DeviceID
			}
		}
	} else {
		var single models.CrashReport
		if err := json.Unmarshal(raw, &single); err != nil || strings.TrimSpace(single.Message) == "" {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid crash report payload"})
			return
		}
		reports = []models.CrashReport{single}
	}

	headerDevice := strings.TrimSpace(r.Header.Get("X-Device-ID"))
	ctx, cancel := context.WithTimeout(r.Context(), 8*time.Second)
	defer cancel()

	accepted := make([]string, 0, len(reports))
	stored := 0

	for _, rep := range reports {
		if strings.TrimSpace(rep.ID) == "" {
			rep.ID = fmt.Sprintf("crash-%d", time.Now().UnixNano())
		}
		if strings.TrimSpace(rep.DeviceID) == "" {
			if headerDevice != "" {
				rep.DeviceID = headerDevice
			} else {
				rep.DeviceID = "unknown-pos"
			}
		}
		if strings.TrimSpace(rep.Level) == "" {
			rep.Level = "error"
		}
		if strings.TrimSpace(rep.Title) == "" {
			rep.Title = "POS Runtime Error"
		}
		if strings.TrimSpace(rep.OccurredAt) == "" {
			rep.OccurredAt = time.Now().UTC().Format(time.RFC3339)
		}

		inserted, err := a.Store.SaveCrashReport(ctx, rep)
		if err != nil {
			log.Printf("[TELEMETRY] save crash report %s error: %v", rep.ID, err)
			writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "failed to store crash report"})
			return
		}
		accepted = append(accepted, rep.ID)
		if inserted {
			stored++
			log.Printf("[TELEMETRY][%s] device=%s v=%s title=%q msg=%q",
				strings.ToUpper(rep.Level), rep.DeviceID, rep.AppVersion, rep.Title, rep.Message)
			if a.Bot != nil && db.ShopFrom(ctx) == db.DefaultShop && (strings.EqualFold(rep.Level, "crash") || strings.EqualFold(rep.Level, "error")) {
				go a.Bot.NotifyCrashReport(rep)
			}
		}
	}

	writeJSON(w, http.StatusOK, CrashBatchResponse{
		AcceptedIDs: accepted,
		Stored:      stored,
	})
}

func (a *API) handleListCrashReports(w http.ResponseWriter, r *http.Request) {
	limit := 50
	if raw := strings.TrimSpace(r.URL.Query().Get("limit")); raw != "" {
		if n, err := strconv.Atoi(raw); err == nil && n > 0 {
			limit = n
		}
	}
	ctx, cancel := context.WithTimeout(r.Context(), 5*time.Second)
	defer cancel()

	list, err := a.Store.ListCrashReports(ctx, limit)
	if err != nil {
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "failed to list crash reports"})
		return
	}
	writeJSON(w, http.StatusOK, list)
}
