package alerts

import (
	"context"
	"errors"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
)

const pgShop = "alerts-test-shop"

func pgEngine(t *testing.T) (*Engine, context.Context, *[]string) {
	t.Helper()
	u := os.Getenv("BARIBR_TEST_DATABASE_URL")
	if u == "" {
		t.Skip("BARIBR_TEST_DATABASE_URL not set")
	}
	ctx := context.Background()
	st, err := db.Connect(ctx, u) // applies the migrations, including 033
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(st.Close)
	if _, err := st.Pool().Exec(ctx, `TRUNCATE alerts, alert_notifications, sync_rejections, devices, device_heartbeats`); err != nil {
		t.Fatal(err)
	}
	sent := &[]string{}
	e := NewEngine(st.Pool(), Config{ChatID: 42}, func(chat int64, text string) error {
		if chat != 42 {
			t.Errorf("sent to chat %d", chat)
		}
		*sent = append(*sent, text)
		return nil
	}, nil)
	return e, ctx, sent
}

func pgExec(t *testing.T, e *Engine, ctx context.Context, sql string, args ...any) {
	t.Helper()
	if _, err := e.pool.Exec(ctx, sql, args...); err != nil {
		t.Fatalf("%s: %v", sql, err)
	}
}

func openFor(t *testing.T, e *Engine, ctx context.Context) map[string]Alert {
	t.Helper()
	list, err := e.store.List(ctx, "open", pgShop, 100)
	if err != nil {
		t.Fatal(err)
	}
	out := map[string]Alert{}
	for _, a := range list {
		out[a.Rule+"|"+a.DeviceID] = a
	}
	return out
}

func TestPostgresAlertLifecycle(t *testing.T) {
	e, ctx, sent := pgEngine(t)
	// The test shop is a known tenant, so orphan_shop stays quiet here.
	pgExec(t, e, ctx, `INSERT INTO tenants (id, status) VALUES ($1, 'active') ON CONFLICT (id) DO NOTHING`, pgShop)
	pgExec(t, e, ctx, `
		INSERT INTO devices (shop_id, device_id, kassa_no, first_seen, last_seen) VALUES
			($1, 'k-silent', 1, NOW() - INTERVAL '40 days', NOW() - INTERVAL '30 hours'),
			($1, 'k-failing', 2, NOW() - INTERVAL '40 days', NOW())`, pgShop)
	pgExec(t, e, ctx, `
		INSERT INTO device_heartbeats (shop_id, device_id, last_seen, version, pending, failed, kassa_no) VALUES
			($1, 'k-silent', NOW() - INTERVAL '30 hours', '1.0.0', 0, 0, 1),
			($1, 'k-failing', NOW(), '1.0.1', 0, 3, 2)`, pgShop)

	if err := e.Tick(ctx); err != nil {
		t.Fatal(err)
	}
	open := openFor(t, e, ctx)
	silent, ok1 := open[RuleDeviceSilent24h+"|k-silent"]
	failing, ok2 := open[RuleSyncFailed+"|k-failing"]
	if !ok1 || !ok2 || len(open) != 2 {
		t.Fatalf("open after first tick: %+v", open)
	}
	if silent.Severity != SevCritical || silent.Details["silent_hours"] != float64(30) || silent.Notified != 1 {
		t.Fatalf("silent alert: %+v", silent)
	}
	if len(*sent) != 1 || !strings.Contains((*sent)[0], "Kassa 1 (k-silent)") || !strings.Contains((*sent)[0], "Kassa 2 (k-failing)") {
		t.Fatalf("first tick messages: %q", *sent)
	}

	// Second tick: same rows (dedupe by fingerprint), no second message for the critical alerts yet.
	if err := e.Tick(ctx); err != nil {
		t.Fatal(err)
	}
	again := openFor(t, e, ctx)
	if len(again) != 2 || again[RuleSyncFailed+"|k-failing"].ID != failing.ID || again[RuleSyncFailed+"|k-failing"].Notified != 1 {
		t.Fatalf("open after second tick: %+v", again)
	}
	if len(*sent) != 1 {
		t.Fatalf("second tick must not repeat critical alerts within 6h: %q", *sent)
	}

	// The failing kassa recovers: its alert resolves (and, having been paged, gets a "resolved" message).
	pgExec(t, e, ctx, `UPDATE device_heartbeats SET failed = 0 WHERE shop_id = $1 AND device_id = 'k-failing'`, pgShop)
	if err := e.Tick(ctx); err != nil {
		t.Fatal(err)
	}
	if after := openFor(t, e, ctx); len(after) != 1 {
		t.Fatalf("open after recovery: %+v", after)
	}
	resolved, err := e.store.List(ctx, "resolved", pgShop, 10)
	if err != nil || len(resolved) != 1 || resolved[0].ID != failing.ID || resolved[0].ResolvedAt == nil || resolved[0].Notified != 2 {
		t.Fatalf("resolved: %+v %v", resolved, err)
	}
	if len(*sent) != 2 || !strings.HasPrefix((*sent)[1], "BARI BIZ VENDOR ALERT\n\nHAL QILINDI") {
		t.Fatalf("resolved message: %q", *sent)
	}

	// Ack is idempotent and keeps the first acknowledgement.
	acked, err := e.store.Ack(ctx, silent.ID, "vendor-1")
	if err != nil || acked.AckedBy != "vendor-1" || acked.AckedAt == nil {
		t.Fatalf("ack: %+v %v", acked, err)
	}
	if again, err := e.store.Ack(ctx, silent.ID, "vendor-2"); err != nil || again.AckedBy != "vendor-1" {
		t.Fatalf("second ack: %+v %v", again, err)
	}
	if _, err := e.store.Ack(ctx, 987654321, "x"); !errors.Is(err, ErrNotFound) {
		t.Fatalf("ack unknown: %v", err)
	}

	// Fleet helpers.
	devs, err := e.store.Devices(ctx, 0)
	if err != nil || len(devs) != 2 || devs[0].DeviceID != "k-silent" || !devs[0].HasHeartbeat || devs[1].Version != "1.0.1" {
		t.Fatalf("devices: %+v %v", devs, err)
	}
	counts, err := e.store.OpenCounts(ctx)
	if err != nil || counts[pgShop][SevCritical] != 1 {
		t.Fatalf("counts: %+v %v", counts, err)
	}
}

func TestPostgresRejectionsAndSales(t *testing.T) {
	e, ctx, _ := pgEngine(t)
	if err := RecordRejections(ctx, e.pool, pgShop, "k1", 15); err != nil {
		t.Fatal(err)
	}
	if err := RecordRejections(ctx, e.pool, pgShop, "k1", 10); err != nil {
		t.Fatal(err)
	}
	rej, err := e.store.Rejections(ctx)
	if err != nil || rej[pgShop] != 25 {
		t.Fatalf("rejections: %+v %v", rej, err)
	}

	pgExec(t, e, ctx, `DELETE FROM sales WHERE shop_id = $1`, pgShop)
	at := time.Now().UTC().Add(-2 * time.Hour)
	for i, id := range []string{"al-s1", "al-s2", "al-s3"} {
		refund := i == 2
		pgExec(t, e, ctx, `
			INSERT INTO sales (shop_id, id, device_id, receipt_number, shift_id, cashier_name, payment_method,
			                   subtotal_uzs, total_uzs, paid_uzs, is_refund, created_at)
			VALUES ($1, $2, 'k1', $3, 'sh', 'c', 'cash', 1000, 1000, 1000, $4, $5)`,
			pgShop, id, i+1, refund, at.Format(time.RFC3339))
	}
	sales, err := e.store.SalesByDay(ctx, time.Now().Add(-36*24*time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	if got := sales[pgShop][tashkentDay(at, 0)]; got != 2 {
		t.Fatalf("sales by day: %+v", sales[pgShop])
	}
	pgExec(t, e, ctx, `DELETE FROM sales WHERE shop_id = $1`, pgShop)

	// Optional sources degrade to "unavailable", never to an error.
	if _, ok, err := e.store.Telemetry(ctx); err != nil {
		t.Fatalf("telemetry: ok=%v err=%v", ok, err)
	}
	if _, ok, err := e.store.TenantShops(ctx); err != nil {
		t.Fatalf("tenants: ok=%v err=%v", ok, err)
	}
	if _, err := e.store.NewShops(ctx, time.Now().Add(-24*time.Hour)); err != nil {
		t.Fatalf("new shops: %v", err)
	}
}
