package handlers

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"log"
	"net/http"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/Vafoyev/baribr-backend/internal/db"
)

const (
	// diagnosticsMaxBody caps one uploaded diagnostics bundle (200 masked log lines + settings + outbox stats).
	diagnosticsMaxBody = 1 << 20
	// telemetryJanitorEvery is how often the 30-day telemetry history and old commands are pruned.
	telemetryJanitorEvery = time.Hour
	maxCommandIDLen       = 64
	maxShopIDLen          = 128
)

func (a *API) telemetryStore(w http.ResponseWriter) (db.TelemetryStore, bool) {
	if st, ok := a.Store.(db.TelemetryStore); ok {
		return st, true
	}
	writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "telemetry_requires_postgresql"})
	return nil, false
}

// pathDeviceID reads and validates the {id} path segment, answering 400 itself.
func pathDeviceID(w http.ResponseWriter, r *http.Request) (string, bool) {
	id := strings.TrimSpace(r.PathValue("id"))
	if !validDeviceID(id) {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_device_id"})
		return "", false
	}
	return id, true
}

// handleRequestDiagnostics: POST /api/v1/devices/{id}/diagnostics. Queues send_diagnostics for one device of the
// caller's shop; the kassa uploads the bundle after its next heartbeat (within ~5 minutes when online).
func (a *API) handleRequestDiagnostics(w http.ResponseWriter, r *http.Request) {
	st, ok := a.telemetryStore(w)
	if !ok {
		return
	}
	deviceID, ok := pathDeviceID(w, r)
	if !ok {
		return
	}
	cmd, created, err := st.QueueDeviceCommand(r.Context(), deviceID, db.CommandSendDiagnostics)
	if err != nil {
		if errors.Is(err, db.ErrUnknownDevice) {
			writeJSON(w, http.StatusNotFound, map[string]string{"error": "device_not_found"})
			return
		}
		if writeBusy(w, err) {
			return
		}
		log.Printf("[diagnostics] queue for %s failed: %v", deviceID, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	status := http.StatusOK
	if created {
		status = http.StatusAccepted
	}
	writeJSON(w, status, map[string]any{"command": cmd, "created": created})
}

// handleListDiagnostics: GET /api/v1/devices/{id}/diagnostics?limit=n. The device's newest commands (default 5,
// at most 20), each with its uploaded bundle once done.
func (a *API) handleListDiagnostics(w http.ResponseWriter, r *http.Request) {
	st, ok := a.telemetryStore(w)
	if !ok {
		return
	}
	deviceID, ok := pathDeviceID(w, r)
	if !ok {
		return
	}
	limit := 5
	if raw := strings.TrimSpace(r.URL.Query().Get("limit")); raw != "" {
		if n, err := strconv.Atoi(raw); err == nil && n > 0 {
			limit = n
		}
	}
	if limit > 20 {
		limit = 20
	}
	cmds, err := st.ListDeviceCommands(r.Context(), deviceID, limit)
	if err != nil {
		if writeBusy(w, err) {
			return
		}
		log.Printf("[diagnostics] list for %s failed: %v", deviceID, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"commands": cmds})
}

// cleanDiagnostics validates an uploaded bundle: a JSON object. PostgreSQL JSONB refuses the \u0000 escape, so it
// is replaced by U+FFFD (the bundle is for people, not for exact replay).
func cleanDiagnostics(raw json.RawMessage) ([]byte, bool) {
	b := bytes.TrimSpace(raw)
	if len(b) < 2 || b[0] != '{' {
		return nil, false
	}
	b = bytes.ReplaceAll(b, []byte(`\u0000`), []byte(`�`))
	if !json.Valid(b) {
		return nil, false
	}
	return b, true
}

// handleDiagnosticsUpload: POST /api/v1/devices/diagnostics {command_id, diagnostics}. The kassa (X-Device-ID)
// answers a send_diagnostics command with its PII-free bundle.
func (a *API) handleDiagnosticsUpload(w http.ResponseWriter, r *http.Request) {
	st, ok := a.telemetryStore(w)
	if !ok {
		return
	}
	deviceID, ok := deviceFromHeader(w, r)
	if !ok {
		return
	}
	r.Body = http.MaxBytesReader(w, r.Body, diagnosticsMaxBody)
	var body struct {
		CommandID   string          `json:"command_id"`
		Diagnostics json.RawMessage `json:"diagnostics"`
	}
	if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
		var mbe *http.MaxBytesError
		if errors.As(err, &mbe) {
			writeJSON(w, http.StatusRequestEntityTooLarge, map[string]string{"error": "too_large"})
			return
		}
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_body"})
		return
	}
	cmdID := strings.TrimSpace(body.CommandID)
	if cmdID == "" || len(cmdID) > maxCommandIDLen || !utf8.ValidString(cmdID) {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "command_id_required"})
		return
	}
	diag, ok := cleanDiagnostics(body.Diagnostics)
	if !ok {
		writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_diagnostics"})
		return
	}
	if !a.touchDevice(w, r, deviceID) {
		return
	}
	if err := st.CompleteDiagnostics(r.Context(), deviceID, cmdID, diag); err != nil {
		if errors.Is(err, db.ErrCommandNotFound) {
			writeJSON(w, http.StatusNotFound, map[string]string{"error": "command_not_found"})
			return
		}
		if writeBusy(w, err) {
			return
		}
		log.Printf("[diagnostics] upload from %s failed: %v", deviceID, err)
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true})
}

// adminShopScope runs next scoped to the {shop} path segment (vendor routes behind requireLicenseAdmin).
func (a *API) adminShopScope(next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		shop := strings.TrimSpace(r.PathValue("shop"))
		if shop == "" || len(shop) > maxShopIDLen || !utf8.ValidString(shop) {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": "invalid_shop"})
			return
		}
		next(w, r.WithContext(db.WithShop(r.Context(), shop)))
	}
}

// RunTelemetryJanitor prunes the 30-day telemetry history and old device commands every hour until ctx ends.
// A no-op without PostgreSQL.
func (a *API) RunTelemetryJanitor(ctx context.Context) {
	st, ok := a.Store.(db.TelemetryStore)
	if !ok {
		return
	}
	run := func() {
		n, err := st.CleanupTelemetry(ctx)
		if err != nil {
			log.Printf("[telemetry] cleanup failed: %v", err)
		} else if n > 0 {
			log.Printf("[telemetry] removed %d telemetry rows older than 30 days", n)
		}
	}
	run()
	t := time.NewTicker(telemetryJanitorEvery)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
			run()
		}
	}
}
