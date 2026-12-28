package db

import (
	"context"
	"encoding/json"
	"errors"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func telemetryTestStore(t *testing.T) (*Store, context.Context) {
	t.Helper()
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE device_heartbeats, devices, device_telemetry, device_commands`); err != nil {
		t.Fatal(err)
	}
	return st, ctx
}

func int64Ptr(v int64) *int64 { return &v }

func TestPostgresTelemetryStoredListedAndKeptAsHistory(t *testing.T) {
	st, ctx := telemetryTestStore(t)
	if err := st.TouchDevice(ctx, models.Device{DeviceID: "k1", KassaNo: 1}); err != nil {
		t.Fatal(err)
	}
	hb := models.DeviceHeartbeat{Version: "v1.2.0 (abc)", Pending: 4, Failed: 1, KassaNo: 1}
	hb.AppVersion = "1.2.0"
	hb.OSVersion = "Windows 10 Pro 22H2 (build 19045)"
	hb.ClientTime = "2026-12-28T10:00:00Z"
	hb.ClockSkewSec = int64Ptr(-120)
	hb.PrinterStatus = "paper_out"
	hb.PrinterTransport = "spooler"
	hb.LastError = "[ERROR] Printer — tel ***"
	hb.FreeDiskBytes = int64Ptr(5 << 30)
	hb.DBSizeBytes = int64Ptr(12 << 20)
	hb.IntegrityCheck = "ok"
	hb.LicenseState = "trial"
	hb.LicenseDaysLeft = int64Ptr(3)
	hb.CrashCount24h = int64Ptr(2)
	hb.OldestPendingAgeSec = int64Ptr(900)
	if err := st.SaveHeartbeat(ctx, "k1", hb); err != nil {
		t.Fatal(err)
	}
	// A v1 beat (old kassa) afterwards: the telemetry is cleared, the base fields stay valid.
	if err := st.SaveHeartbeat(ctx, "k1", models.DeviceHeartbeat{Version: "v1.1.0", Pending: 0, KassaNo: 1}); err != nil {
		t.Fatal(err)
	}
	list, err := st.ListDevices(ctx)
	if err != nil || len(list) != 1 || list[0].Heartbeat == nil {
		t.Fatalf("devices: %+v %v", list, err)
	}
	if got := list[0].Heartbeat; got.Version != "v1.1.0" || got.PrinterStatus != "" || got.ClockSkewSec != nil {
		t.Fatalf("v1 beat must replace the telemetry: %+v", got)
	}
	if err := st.SaveHeartbeat(ctx, "k1", hb); err != nil {
		t.Fatal(err)
	}
	list, err = st.ListDevices(ctx)
	if err != nil || len(list) != 1 || list[0].Heartbeat == nil {
		t.Fatalf("devices: %+v %v", list, err)
	}
	got := list[0].Heartbeat
	if got.PrinterStatus != "paper_out" || got.ClockSkewSec == nil || *got.ClockSkewSec != -120 ||
		got.FreeDiskBytes == nil || *got.FreeDiskBytes != 5<<30 || got.LicenseState != "trial" ||
		got.CrashCount24h == nil || *got.CrashCount24h != 2 || got.LastError != hb.LastError || got.Pending != 4 {
		t.Fatalf("latest telemetry: %+v", got)
	}
	m, err := st.ListHeartbeats(ctx)
	if err != nil || m["k1"].OSVersion != hb.OSVersion {
		t.Fatalf("list heartbeats: %+v %v", m, err)
	}
	var printer string
	var skew int64
	if err := st.pool.QueryRow(ctx, `SELECT printer_status, clock_skew_sec FROM device_heartbeats WHERE shop_id = $1 AND device_id = 'k1'`,
		DefaultShop).Scan(&printer, &skew); err != nil || printer != "paper_out" || skew != -120 {
		t.Fatalf("hot columns: %q %d %v", printer, skew, err)
	}
	var history int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM device_telemetry WHERE shop_id = $1 AND device_id = 'k1'`,
		DefaultShop).Scan(&history); err != nil || history != 3 {
		t.Fatalf("history rows=%d err=%v", history, err)
	}
	// Cleanup keeps the last 30 days only.
	if _, err := st.pool.Exec(ctx, `UPDATE device_telemetry SET received_at = NOW() - INTERVAL '31 days' WHERE id = (SELECT MIN(id) FROM device_telemetry)`); err != nil {
		t.Fatal(err)
	}
	n, err := st.CleanupTelemetry(ctx)
	if err != nil || n != 1 {
		t.Fatalf("cleanup removed %d (%v), want 1", n, err)
	}
	// Another shop sees nothing.
	if other, _ := st.ListDevices(WithShop(ctx, "shop-b")); len(other) != 0 {
		t.Fatalf("telemetry leaked across shops: %+v", other)
	}
}

func TestPostgresDeviceCommandsLifecycle(t *testing.T) {
	st, ctx := telemetryTestStore(t)
	if _, _, err := st.QueueDeviceCommand(ctx, "ghost", CommandSendDiagnostics); !errors.Is(err, ErrUnknownDevice) {
		t.Fatalf("unknown device: %v", err)
	}
	if err := st.TouchDevice(ctx, models.Device{DeviceID: "k1", KassaNo: 1}); err != nil {
		t.Fatal(err)
	}
	cmd, created, err := st.QueueDeviceCommand(ctx, "k1", CommandSendDiagnostics)
	if err != nil || !created || cmd.ID == "" || cmd.Kind != CommandSendDiagnostics || cmd.CreatedAt == "" {
		t.Fatalf("queue: %+v %v %v", cmd, created, err)
	}
	again, created, err := st.QueueDeviceCommand(ctx, "k1", CommandSendDiagnostics)
	if err != nil || created || again.ID != cmd.ID {
		t.Fatalf("double click must reuse the open command: %+v %v %v", again, created, err)
	}
	// Another shop cannot see or take it.
	if got, err := st.TakeDeviceCommands(WithShop(ctx, "shop-b"), "k1"); err != nil || len(got) != 0 {
		t.Fatalf("foreign shop took %+v %v", got, err)
	}
	took, err := st.TakeDeviceCommands(ctx, "k1")
	if err != nil || len(took) != 1 || took[0].ID != cmd.ID || took[0].DeliveredAt == "" {
		t.Fatalf("take: %+v %v", took, err)
	}
	if again, err := st.TakeDeviceCommands(ctx, "k1"); err != nil || len(again) != 0 {
		t.Fatalf("delivered moments ago: not offered again yet: %+v %v", again, err)
	}
	// Undelivered answer for 15+ minutes: offered again.
	if _, err := st.pool.Exec(ctx, `UPDATE device_commands SET delivered_at = NOW() - INTERVAL '16 minutes' WHERE id = $1`, cmd.ID); err != nil {
		t.Fatal(err)
	}
	if again, err := st.TakeDeviceCommands(ctx, "k1"); err != nil || len(again) != 1 {
		t.Fatalf("redelivery: %+v %v", again, err)
	}
	bundle := []byte(`{"app_version":"1.2.0","log_tail":["a","b"]}`)
	if err := st.CompleteDiagnostics(WithShop(ctx, "shop-b"), "k1", cmd.ID, bundle); !errors.Is(err, ErrCommandNotFound) {
		t.Fatalf("foreign shop completed: %v", err)
	}
	if err := st.CompleteDiagnostics(ctx, "k2", cmd.ID, bundle); !errors.Is(err, ErrCommandNotFound) {
		t.Fatalf("other device completed: %v", err)
	}
	if err := st.CompleteDiagnostics(ctx, "k1", cmd.ID, bundle); err != nil {
		t.Fatal(err)
	}
	if err := st.CompleteDiagnostics(ctx, "k1", cmd.ID, bundle); !errors.Is(err, ErrCommandNotFound) {
		t.Fatalf("answered twice: %v", err)
	}
	if again, err := st.TakeDeviceCommands(ctx, "k1"); err != nil || len(again) != 0 {
		t.Fatalf("done commands are never offered: %+v %v", again, err)
	}
	list, err := st.ListDeviceCommands(ctx, "k1", 5)
	if err != nil || len(list) != 1 || list[0].DoneAt == "" {
		t.Fatalf("list: %+v %v", list, err)
	}
	var stored map[string]any
	if err := json.Unmarshal(list[0].Result, &stored); err != nil || stored["app_version"] != "1.2.0" {
		t.Fatalf("result: %s %v", list[0].Result, err)
	}
	// A new request after the answer creates a new command.
	if next, created, err := st.QueueDeviceCommand(ctx, "k1", CommandSendDiagnostics); err != nil || !created || next.ID == cmd.ID {
		t.Fatalf("new request: %+v %v %v", next, created, err)
	}
	// Commands older than 24 hours are no longer offered; older than 30 days are cleaned up.
	if _, err := st.pool.Exec(ctx, `UPDATE device_commands SET created_at = NOW() - INTERVAL '25 hours' WHERE done_at IS NULL`); err != nil {
		t.Fatal(err)
	}
	if stale, err := st.TakeDeviceCommands(ctx, "k1"); err != nil || len(stale) != 0 {
		t.Fatalf("stale command offered: %+v %v", stale, err)
	}
	if _, err := st.pool.Exec(ctx, `UPDATE device_commands SET created_at = NOW() - INTERVAL '31 days'`); err != nil {
		t.Fatal(err)
	}
	if _, err := st.CleanupTelemetry(ctx); err != nil {
		t.Fatal(err)
	}
	if left, err := st.ListDeviceCommands(ctx, "k1", 5); err != nil || len(left) != 0 {
		t.Fatalf("old commands kept: %+v %v", left, err)
	}
}
