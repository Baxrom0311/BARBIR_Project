package db

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func TestShopFromNeverFallsBackToDefault(t *testing.T) {
	ctx := context.Background()
	if got := ShopFrom(ctx); got != "" {
		t.Fatalf("unscoped ShopFrom = %q, want empty", got)
	}
	if HasShop(ctx) || HasShop(WithShop(ctx, "")) {
		t.Fatal("an empty shop id must leave the context unscoped")
	}
	if _, err := RequireShop(ctx); !errors.Is(err, ErrShopContextMissing) {
		t.Fatalf("RequireShop unscoped: %v", err)
	}
	if id, err := RequireShop(WithShop(ctx, DefaultShop)); err != nil || id != DefaultShop {
		t.Fatalf("explicit default shop: %q %v", id, err)
	}
	if id, err := RequireShop(WithShop(ctx, "shop-a")); err != nil || id != "shop-a" {
		t.Fatalf("shop-a: %q %v", id, err)
	}
}

// Every shop-scoped Store entry point refuses an unscoped context before touching the database: the Store here
// has no pool at all, so a method that ran a query would panic instead of returning the error.
func TestStoreFailsClosedWithoutShop(t *testing.T) {
	s := &Store{}
	ctx := context.Background()
	now := time.Now()
	got := map[string]error{}
	_, got["ProcessSyncBatch"] = s.ProcessSyncBatch(ctx, "d", []models.OutboxEvent{{ID: "e", EventType: "sale"}})
	_, got["GetTodaySummary"] = s.GetTodaySummary(ctx)
	_, got["SearchStock"] = s.SearchStock(ctx, "x")
	_, got["ListProducts"] = s.ListProducts(ctx, "", 10)
	_, got["ListProductsPage"] = s.ListProductsPage(ctx, "", 10, "", "")
	_, got["GetLowStockProducts"] = s.GetLowStockProducts(ctx)
	_, got["GetDebtSummary"] = s.GetDebtSummary(ctx)
	_, got["GetServerStats"] = s.GetServerStats(ctx)
	_, got["ListMovements"] = s.ListMovements(ctx, 10)
	_, got["SaveCrashReport"] = s.SaveCrashReport(ctx, models.CrashReport{ID: "c"})
	_, got["ListCrashReports"] = s.ListCrashReports(ctx, 10)
	_, got["PullEvents"] = s.PullEvents(ctx, "d", 0, 10)
	_, got["PullEventsOpts"] = s.PullEventsOpts(ctx, "d", 0, 10, true)
	got["TouchDevice"] = s.TouchDevice(ctx, models.Device{DeviceID: "d"})
	_, got["ListDevices"] = s.ListDevices(ctx)
	_, got["AIScansUsed"] = s.AIScansUsed(ctx, now)
	_, got["AIRecordScan"] = s.AIRecordScan(ctx, now, 1, 1)
	_, got["AnalyticsSeries"] = s.AnalyticsSeries(ctx, 30, now)
	_, got["UnclassifiedProducts"] = s.UnclassifiedProducts(ctx, 10)
	got["SaveProductClasses"] = s.SaveProductClasses(ctx, []ProductClass{{ProductID: "p", Name: "n", Class: "x"}})
	_, got["AITextCallsUsed"] = s.AITextCallsUsed(ctx, now)
	_, got["AIRecordTextCall"] = s.AIRecordTextCall(ctx, now, 1, 1)
	got["SaveHeartbeat"] = s.SaveHeartbeat(ctx, "d", models.DeviceHeartbeat{})
	_, got["ListHeartbeats"] = s.ListHeartbeats(ctx)
	_, got["AssignKassaNo"] = s.AssignKassaNo(ctx, "d", 1)
	_, got["ReorderCandidates"] = s.ReorderCandidates(ctx)
	_, got["SalesVelocity"] = s.SalesVelocity(ctx, 30, now)
	_, got["DeadStockCount"] = s.DeadStockCount(ctx, 30, now)
	_, got["TodayReport"] = s.TodayReport(ctx, now)
	_, got["ListSessions"] = s.ListSessions(ctx)
	_, got["RevokeSession"] = s.RevokeSession(ctx, "id")
	_, got["RevokeOtherSessions"] = s.RevokeOtherSessions(ctx, "id")
	_, _, got["ListShifts"] = s.ListShifts(ctx, ShiftFilter{Now: now})
	_, got["ShiftSummary"] = s.ShiftSummary(ctx, now)
	_, _, got["GetShift"] = s.GetShift(ctx, "id", now)
	_, got["AcceptShift"] = s.AcceptShift(ctx, "id", 1, "x", now)
	_, got["Snapshot"] = s.Snapshot(ctx, SectionProducts, 0, "", 10)
	_, got["GetShopFeatures"] = s.GetShopFeatures(ctx)
	_, _, got["GetShopModules"] = s.GetShopModules(ctx)
	_, got["ListPriceLists"] = s.ListPriceLists(ctx)
	_, got["ListProductPrices"] = s.ListProductPrices(ctx, "pl")
	_, got["WebGetShopSettings"] = s.WebGetShopSettings(ctx)
	_, got["WebGetQuickProducts"] = s.WebGetQuickProducts(ctx)
	_, got["CafeStatsRange"] = s.CafeStatsRange(ctx, "2026-12-01", "2026-12-02")
	_, got["CafeReport"] = s.CafeReport(ctx, "2026-12-01", "2026-12-02")
	_, got["CafeDishReport"] = s.CafeDishReport(ctx, "osh", "2026-12-01", "2026-12-02", "2026-12-02")
	_, got["CafeCourierReport"] = s.CafeCourierReport(ctx, "2026-12-01", "2026-12-02")
	_, got["GetCafeAlertSettings"] = s.GetCafeAlertSettings(ctx)
	_, got["SetCafeAlertSettings"] = s.SetCafeAlertSettings(ctx, models.CafeAlertSettings{}, now)
	_, got["CafeAlertsSent"] = s.CafeAlertsSent(ctx, []string{"k"})
	_, got["ClaimCafeAlerts"] = s.ClaimCafeAlerts(ctx, []string{"k"}, now)
	_, got["CafeAlertFacts"] = s.CafeAlertFacts(ctx, models.CafeAlertQuery{})
	_, got["LoyaltyBalance"] = s.LoyaltyBalance(ctx, "+998 90 123 45 67", 10)
	_, got["PendingQRCalls"] = s.PendingQRCalls(ctx, now)
	_, got["AckQRCalls"] = s.AckQRCalls(ctx, []string{"c1"}, now)
	_, _, got["QueueDeviceCommand"] = s.QueueDeviceCommand(ctx, "d", CommandSendDiagnostics)
	_, got["TakeDeviceCommands"] = s.TakeDeviceCommands(ctx, "d")
	got["CompleteDiagnostics"] = s.CompleteDiagnostics(ctx, "d", "c", []byte(`{}`))
	_, got["ListDeviceCommands"] = s.ListDeviceCommands(ctx, "d", 5)
	_, got["CreateShopExport"] = s.CreateShopExport(ctx, "acc", now)
	_, got["GetShopExport"] = s.GetShopExport(ctx, "00000000-0000-0000-0000-000000000000")
	got["SetShopExportRunning"] = s.SetShopExportRunning(ctx, "id")
	got["FinishShopExport"] = s.FinishShopExport(ctx, "id", true, "f", 1, 1, "", now)
	for name, err := range got {
		if !errors.Is(err, ErrShopContextMissing) {
			t.Errorf("%s without shop: %v, want ErrShopContextMissing", name, err)
		}
	}
}

func TestPoolOptionsDefaultsAndSessionTimeouts(t *testing.T) {
	if d := (PoolOptions{}).queryTimeout(); d != DefaultQueryTimeout {
		t.Fatalf("default query timeout %v", d)
	}
	if d := (PoolOptions{QueryTimeout: -1}).queryTimeout(); d != 0 {
		t.Fatalf("disabled query timeout %v", d)
	}
	if d := (PoolOptions{StatementTimeout: 5 * time.Second}).statementTimeout(); d != 5*time.Second {
		t.Fatalf("statement timeout %v", d)
	}
	cfg, err := pgxpool.ParseConfig("postgres://u:p@localhost:5432/x")
	if err != nil {
		t.Fatal(err)
	}
	applyPoolOptions(cfg, PoolOptions{StatementTimeout: 15 * time.Second, MaxConns: 2})
	if cfg.MaxConns != 2 || cfg.MinConns != 2 {
		t.Fatalf("conns max=%d min=%d", cfg.MaxConns, cfg.MinConns)
	}
	if v := cfg.ConnConfig.RuntimeParams["statement_timeout"]; v != "15000" {
		t.Fatalf("statement_timeout = %q", v)
	}
	if v := cfg.ConnConfig.RuntimeParams["idle_in_transaction_session_timeout"]; v != "60000" {
		t.Fatalf("idle_in_transaction_session_timeout = %q", v)
	}
	// an explicit value in DATABASE_URL wins
	cfg, err = pgxpool.ParseConfig("postgres://u:p@localhost:5432/x?statement_timeout=0")
	if err != nil {
		t.Fatal(err)
	}
	applyPoolOptions(cfg, PoolOptions{})
	if v := cfg.ConnConfig.RuntimeParams["statement_timeout"]; v != "0" {
		t.Fatalf("explicit statement_timeout overridden: %q", v)
	}
}

func TestTimedPoolBoundsContext(t *testing.T) {
	ctx, cancel := boundCtx(context.Background(), time.Second)
	defer cancel()
	if dl, ok := ctx.Deadline(); !ok || time.Until(dl) > time.Second {
		t.Fatalf("deadline %v %v", dl, ok)
	}
	// an earlier caller deadline wins
	early, cancelEarly := context.WithTimeout(context.Background(), 10*time.Millisecond)
	defer cancelEarly()
	bounded, cancelBounded := boundCtx(early, time.Hour)
	defer cancelBounded()
	want, _ := early.Deadline()
	if got, _ := bounded.Deadline(); !got.Equal(want) {
		t.Fatalf("caller deadline lost: %v vs %v", got, want)
	}
	// disabled: the context is passed through untouched
	plain := context.Background()
	if c, _ := boundCtx(plain, 0); c != plain {
		t.Fatal("a zero timeout must not wrap the context")
	}
}

// The RLS setting of one call: the explicit bypass wins over a shop, no shop and no bypass = unscoped.
func TestRLSSetting(t *testing.T) {
	ctx := context.Background()
	if _, _, ok := rlsSetting(ctx); ok {
		t.Error("unscoped context must not set anything")
	}
	if n, v, ok := rlsSetting(WithShop(ctx, "s1")); !ok || n != "app.shop_id" || v != "s1" {
		t.Errorf("shop: %s=%s %v", n, v, ok)
	}
	if n, v, ok := rlsSetting(WithRLSBypass(WithShop(ctx, "s1"))); !ok || n != "app.rls_bypass" || v != "on" {
		t.Errorf("bypass: %s=%s %v", n, v, ok)
	}
	p := &timedPool{}
	if _, _, ok := p.scope(WithShop(ctx, "s1")); ok {
		t.Error("a pool without the RLS context must run statements as is")
	}
	if !(PoolOptions{RLSForce: true}).rlsContext() || (PoolOptions{}).rlsContext() {
		t.Error("RLSForce implies the per-call context; the default is off")
	}
}
