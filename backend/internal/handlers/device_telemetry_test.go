package handlers

import (
	"context"
	"encoding/json"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5/pgxpool"
)

func TestSanitizeHeartbeatTelemetry(t *testing.T) {
	neg := int64(-5)
	days := int64(-3)
	skew := int64(999)
	hb := models.DeviceHeartbeat{Version: "v1"}
	hb.AppVersion = " 1.2.0 "
	hb.OSVersion = strings.Repeat("w", 200)
	hb.LastError = "line1\nline2 " + strings.Repeat("x", 400)
	hb.PrinterStatus = "PAPER_OUT"
	hb.PrinterTransport = "bluetooth"
	hb.LicenseState = "pirated"
	hb.UptimeSec = &neg
	hb.CrashCount24h = &neg
	hb.LicenseDaysLeft = &days
	hb.ClockSkewSec = &skew
	got := sanitizeHeartbeat(hb)
	if got.AppVersion != "1.2.0" || len(got.OSVersion) != 80 || strings.Contains(got.LastError, "\n") ||
		len([]rune(got.LastError)) != 300 {
		t.Fatalf("texts: %+v", got.DeviceTelemetry)
	}
	if got.PrinterStatus != "paper_out" || got.PrinterTransport != "" || got.LicenseState != "unknown" {
		t.Fatalf("enums: %q %q %q", got.PrinterStatus, got.PrinterTransport, got.LicenseState)
	}
	if got.UptimeSec == nil || *got.UptimeSec != 0 || got.CrashCount24h == nil || *got.CrashCount24h != 0 {
		t.Fatalf("counters: %+v", got.DeviceTelemetry)
	}
	if got.LicenseDaysLeft == nil || *got.LicenseDaysLeft != -3 || got.ClockSkewSec != nil || got.FreeDiskBytes != nil {
		t.Fatalf("days left kept, client skew dropped, absent stays absent: %+v", got.DeviceTelemetry)
	}
	if neg != -5 {
		t.Fatal("sanitize must not write through the client's pointers")
	}
	if empty := sanitizeHeartbeat(models.DeviceHeartbeat{}); empty.PrinterStatus != "" || empty.LicenseState != "" {
		t.Fatalf("not reported stays empty: %+v", empty.DeviceTelemetry)
	}
}

func TestClockSkewSec(t *testing.T) {
	server := time.Date(2026, 12, 28, 10, 0, 0, 0, time.UTC)
	if s := clockSkewSec("2026-12-28T15:02:00+05:00", server); s == nil || *s != 120 {
		t.Fatalf("kassa 2 minutes ahead: %v", s)
	}
	if s := clockSkewSec("2026-12-28T09:50:00Z", server); s == nil || *s != -600 {
		t.Fatalf("kassa 10 minutes behind: %v", s)
	}
	if clockSkewSec("", server) != nil || clockSkewSec("yesterday", server) != nil {
		t.Fatal("no or bad client_time: no skew")
	}
}

func TestCleanDiagnostics(t *testing.T) {
	if b, ok := cleanDiagnostics(json.RawMessage(` {"log_tail":["a\u0000b"]} `)); !ok || strings.Contains(string(b), `\u0000`) {
		t.Fatalf("NUL escape must be replaced: %s %v", b, ok)
	}
	for _, bad := range []string{``, `[]`, `"x"`, `null`, `{`} {
		if _, ok := cleanDiagnostics(json.RawMessage(bad)); ok {
			t.Fatalf("%q accepted", bad)
		}
	}
}

func TestTelemetryEndpointsNeedPostgres(t *testing.T) {
	_, h := pullAPI(t)
	cases := []struct{ method, path, device string }{
		{"POST", "/api/v1/devices/diagnostics", "kassa-a"},
		{"POST", "/api/v1/devices/kassa-a/diagnostics", ""},
		{"GET", "/api/v1/devices/kassa-a/diagnostics", ""},
	}
	for _, c := range cases {
		if rec := devReq(h, c.method, c.path, "secret-token", c.device, []byte(`{}`), nil); rec.Code != 501 {
			t.Fatalf("%s %s on local store: %d %s", c.method, c.path, rec.Code, rec.Body)
		}
		if rec := devReq(h, c.method, c.path, "wrong", c.device, []byte(`{}`), nil); rec.Code != 401 {
			t.Fatalf("%s %s without a valid token: %d", c.method, c.path, rec.Code)
		}
	}
}

// End-to-end heartbeat telemetry + remote diagnostics on the real PostgreSQL store. Runs only when
// BARIBR_TEST_DATABASE_URL is set; uses a private schema (other packages TRUNCATE shared tables in parallel).
func TestPostgresTelemetryAndDiagnosticsEndToEnd(t *testing.T) {
	url := os.Getenv("BARIBR_TEST_DATABASE_URL")
	if url == "" {
		t.Skip("BARIBR_TEST_DATABASE_URL not set")
	}
	ctx := context.Background()
	admin, err := pgxpool.New(ctx, url)
	if err != nil {
		t.Fatal(err)
	}
	defer admin.Close()
	const schema = "h_telemetry_e2e"
	_, _ = admin.Exec(ctx, `DROP SCHEMA IF EXISTS `+schema+` CASCADE`)
	if _, err := admin.Exec(ctx, `CREATE SCHEMA `+schema); err != nil {
		t.Fatal(err)
	}
	defer func() { _, _ = admin.Exec(ctx, `DROP SCHEMA `+schema+` CASCADE`) }()
	sep := "?"
	if strings.Contains(url, "?") {
		sep = "&"
	}
	st, err := db.Connect(ctx, url+sep+"search_path="+schema)
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	server := time.Date(2026, 12, 28, 10, 0, 0, 0, time.UTC)
	a := &API{Store: st, SyncToken: "secret-token", analyticsNow: func() time.Time { return server }}
	h := a.Routes()
	const tok = "secret-token"

	beat := `{"version":"v1.2.0 (abc)","pending":2,"failed":1,"kassa_no":1,"app_version":"1.2.0",
		"client_time":"2026-12-28T10:03:00Z","printer_status":"paper_out","printer_transport":"spooler",
		"free_disk_bytes":1073741824,"license_state":"trial","license_days_left":4,"crash_count_24h":0,
		"last_error":"[ERROR] Printer — tel ***","clock_skew_sec":5}`
	rec := devReq(h, "POST", "/api/v1/heartbeat", tok, "kassa-1", []byte(beat), nil)
	if rec.Code != 200 {
		t.Fatalf("heartbeat: %d %s", rec.Code, rec.Body)
	}
	var reply struct {
		OK           bool                   `json:"ok"`
		ClockSkewSec *int64                 `json:"clock_skew_sec"`
		Commands     []models.DeviceCommand `json:"commands"`
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &reply); err != nil || !reply.OK || reply.ClockSkewSec == nil ||
		*reply.ClockSkewSec != 180 || reply.Commands == nil || len(reply.Commands) != 0 {
		t.Fatalf("reply: %s %v", rec.Body, err)
	}

	// The owner sees the latest telemetry with the server-computed skew.
	rec = devReq(h, "GET", "/api/v1/devices", tok, "", nil, nil)
	var devs struct {
		Devices []models.Device `json:"devices"`
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &devs); err != nil || len(devs.Devices) != 1 || devs.Devices[0].Heartbeat == nil {
		t.Fatalf("devices: %d %s %v", rec.Code, rec.Body, err)
	}
	hb := devs.Devices[0].Heartbeat
	if hb.PrinterStatus != "paper_out" || hb.ClockSkewSec == nil || *hb.ClockSkewSec != 180 ||
		hb.FreeDiskBytes == nil || *hb.FreeDiskBytes != 1<<30 || hb.LicenseState != "trial" {
		t.Fatalf("telemetry: %+v", hb)
	}

	// Owner asks for diagnostics; unknown devices are refused.
	if rec := devReq(h, "POST", "/api/v1/devices/ghost/diagnostics", tok, "", nil, nil); rec.Code != 404 {
		t.Fatalf("unknown device: %d %s", rec.Code, rec.Body)
	}
	rec = devReq(h, "POST", "/api/v1/devices/kassa-1/diagnostics", tok, "", nil, nil)
	if rec.Code != 202 {
		t.Fatalf("request diagnostics: %d %s", rec.Code, rec.Body)
	}
	var queued struct {
		Command models.DeviceCommand `json:"command"`
		Created bool                 `json:"created"`
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &queued); err != nil || !queued.Created || queued.Command.ID == "" {
		t.Fatalf("queued: %s %v", rec.Body, err)
	}
	if rec := devReq(h, "POST", "/api/v1/devices/kassa-1/diagnostics", tok, "", nil, nil); rec.Code != 200 {
		t.Fatalf("second click reuses the open command: %d %s", rec.Code, rec.Body)
	}

	// The next heartbeat carries the command.
	rec = devReq(h, "POST", "/api/v1/heartbeat", tok, "kassa-1", []byte(`{"version":"v1.2.0","kassa_no":1}`), nil)
	reply.Commands = nil
	reply.ClockSkewSec = nil
	if err := json.Unmarshal(rec.Body.Bytes(), &reply); err != nil || len(reply.Commands) != 1 ||
		reply.Commands[0].ID != queued.Command.ID || reply.Commands[0].Kind != "send_diagnostics" || reply.ClockSkewSec != nil {
		t.Fatalf("command delivery: %d %s %v", rec.Code, rec.Body, err)
	}

	// The kassa uploads; a foreign device cannot answer it.
	upload := []byte(`{"command_id":"` + queued.Command.ID + `","diagnostics":{"app_version":"1.2.0","log_tail":["x"]}}`)
	if rec := devReq(h, "POST", "/api/v1/devices/diagnostics", tok, "kassa-2", upload, nil); rec.Code != 404 {
		t.Fatalf("foreign device upload: %d %s", rec.Code, rec.Body)
	}
	if rec := devReq(h, "POST", "/api/v1/devices/diagnostics", tok, "kassa-1", []byte(`{"command_id":"`+queued.Command.ID+`","diagnostics":[1]}`), nil); rec.Code != 400 {
		t.Fatalf("non-object bundle: %d %s", rec.Code, rec.Body)
	}
	if rec := devReq(h, "POST", "/api/v1/devices/diagnostics", tok, "kassa-1", upload, nil); rec.Code != 200 {
		t.Fatalf("upload: %d %s", rec.Code, rec.Body)
	}
	rec = devReq(h, "GET", "/api/v1/devices/kassa-1/diagnostics", tok, "", nil, nil)
	var list struct {
		Commands []models.DeviceCommand `json:"commands"`
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &list); err != nil || len(list.Commands) != 1 || list.Commands[0].DoneAt == "" ||
		!strings.Contains(string(list.Commands[0].Result), `"log_tail"`) {
		t.Fatalf("diagnostics list: %d %s %v", rec.Code, rec.Body, err)
	}
}
