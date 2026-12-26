package db

import (
	"context"
	"encoding/json"
	"path/filepath"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func TestIsCreatedTodayTashkentBoundaries(t *testing.T) {
	// Simulate 2026-11-23 12:00:00 +05:00 (2026-11-23 07:00:00 UTC)
	now := time.Date(2026, 11, 23, 12, 0, 0, 0, tashkentZone)

	cases := []struct {
		name      string
		createdAt string
		want      bool
	}{
		// 2026-11-22 18:59:59 UTC == 2026-11-22 23:59:59 +05:00 (yesterday!)
		{"yesterday_2359_uzt", "2026-11-22T18:59:59Z", false},
		// 2026-11-22 19:00:00 UTC == 2026-11-23 00:00:00 +05:00 (today!)
		{"today_0000_uzt", "2026-11-22T19:00:00Z", true},
		// 2026-11-23 18:59:59 UTC == 2026-11-23 23:59:59 +05:00 (today!)
		{"today_2359_uzt", "2026-11-23T18:59:59Z", true},
		// 2026-11-23 19:00:00 UTC == 2026-11-24 00:00:00 +05:00 (tomorrow! previously miscounted as today!)
		{"tomorrow_0000_uzt", "2026-11-23T19:00:00Z", false},
		// 2026-11-23 21:30:00 UTC == 2026-11-24 02:30:00 +05:00 (tomorrow!)
		{"tomorrow_0230_uzt", "2026-11-23T21:30:00Z", false},
		// Explicit +05:00 offset
		{"explicit_uzt_offset", "2026-11-23T01:15:00+05:00", true},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if got := isCreatedTodayTashkent(tc.createdAt, now); got != tc.want {
				t.Fatalf("isCreatedTodayTashkent(%q) = %v, want %v", tc.createdAt, got, tc.want)
			}
		})
	}
}

func TestLocalStorePersistAndReload(t *testing.T) {
	path := filepath.Join(t.TempDir(), "sync.json")
	ls, err := OpenLocal(path)
	if err != nil {
		t.Fatalf("OpenLocal: %v", err)
	}

	nowUTC := time.Now().UTC().Format(time.RFC3339)
	salePayload, _ := json.Marshal(models.SaleRecord{
		ID:            "s-1",
		ReceiptNumber: 1,
		ShiftID:       "sh-1",
		CashierName:   "Kassir",
		PaymentMethod: "cash",
		SubtotalUZS:   20000,
		TotalUZS:      20000,
		PaidUZS:       20000,
		TotalCostUZS:  15000,
		NetProfitUZS:  5000,
		CreatedAt:     nowUTC,
	})
	_, err = ls.ProcessSyncBatch(context.Background(), "pos-1", []models.OutboxEvent{
		{ID: "ev-1", EventType: "sale", EntityID: "s-1", Payload: salePayload},
	})
	if err != nil {
		t.Fatalf("ProcessSyncBatch: %v", err)
	}

	// Reload from disk and verify summary survived fsync+rename
	ls2, err := OpenLocal(path)
	if err != nil {
		t.Fatalf("reopen: %v", err)
	}
	sum, err := ls2.GetTodaySummary(context.Background())
	if err != nil {
		t.Fatalf("GetTodaySummary: %v", err)
	}
	if sum.RevenueUZS != 20000 || sum.ProfitUZS != 5000 || sum.SalesCount != 1 {
		t.Fatalf("unexpected summary after reload: %+v", sum)
	}
}

func ev(id, typ, payload string) models.OutboxEvent {
	return models.OutboxEvent{ID: id, EventType: typ, EntityID: id, Payload: json.RawMessage(payload)}
}

func TestLocalUpsertKeepsStockCostAndActive(t *testing.T) {
	st, err := OpenLocal(filepath.Join(t.TempDir(), "s.json"))
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	if _, err := st.ProcessSyncBatch(ctx, "d", []models.OutboxEvent{
		ev("e1", "product_upsert", `{"id":"p1","name":"Cola","barcode":"111","pack_qty":6,"stock_qty":50,"cost_price":900,"sale_price":1500,"is_active":true}`),
		ev("e1b", "stock_adjust", `{"id":"a1","product_id":"p1","delta_base":50,"reason":"initial"}`),
		ev("e2", "sale", `{"id":"s1","items":[{"id":"i1","product_id":"p1","barcode":"111","base_qty":5}],"created_at":"2026-01-01T00:00:00Z"}`),
	}); err != nil {
		t.Fatal(err)
	}
	// Mobile-style upsert: no stock_qty change intended, cost_price and is_active omitted, stale stock_qty 50.
	if _, err := st.ProcessSyncBatch(ctx, "d", []models.OutboxEvent{
		ev("e3", "product_upsert", `{"id":"p1","name":"Cola 0.5","barcode":"111","pack_qty":6,"stock_qty":50,"sale_price":1600}`),
	}); err != nil {
		t.Fatal(err)
	}
	p := st.data.Products["p1"]
	if p.StockQty != 45 || p.CostPrice != 900 || !p.IsActive || p.SalePrice != 1600 || p.Name != "Cola 0.5" {
		t.Fatalf("unexpected product after upsert: %+v", p)
	}
	// explicit deactivation is honoured
	if _, err := st.ProcessSyncBatch(ctx, "d", []models.OutboxEvent{
		ev("e4", "product_upsert", `{"id":"p1","name":"Cola 0.5","barcode":"111","pack_qty":6,"is_active":false}`),
	}); err != nil {
		t.Fatal(err)
	}
	if st.data.Products["p1"].IsActive {
		t.Fatal("explicit is_active=false must be applied")
	}
}

func TestLocalRejectsEmptyIDUnknownAndMalformedWithoutBlockingBatch(t *testing.T) {
	st, err := OpenLocal(filepath.Join(t.TempDir(), "s.json"))
	if err != nil {
		t.Fatal(err)
	}
	eff, err := st.ProcessSyncBatch(context.Background(), "d", []models.OutboxEvent{
		ev("", "product_upsert", `{"id":"x","name":"n","barcode":"1"}`),
		ev("bad", "sale", `{not json`),
		ev("unk", "mystery", `{}`),
		ev("good", "product_upsert", `{"id":"p1","name":"n","barcode":"1","pack_qty":1}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	// An unknown (but well-formed) event type is accepted for forward compatibility.
	if len(eff.AcceptedIDs) != 2 || eff.AcceptedIDs[0] != "unk" || eff.AcceptedIDs[1] != "good" {
		t.Fatalf("accepted: %v", eff.AcceptedIDs)
	}
	// The empty-id event has no id to report, so only the malformed sale is listed as rejected.
	if len(eff.RejectedIDs) != 1 || eff.RejectedIDs[0] != "bad" {
		t.Fatalf("rejected: %v", eff.RejectedIDs)
	}
	if _, ok := st.data.Products["x"]; ok {
		t.Fatal("event with empty id must not be applied")
	}
}

// The desktop POS emits these two ledger events; the server must accept them (not park them as failed).
func TestLocalAcceptsPOSLedgerEvents(t *testing.T) {
	st, err := OpenLocal(filepath.Join(t.TempDir(), "s.json"))
	if err != nil {
		t.Fatal(err)
	}
	eff, err := st.ProcessSyncBatch(context.Background(), "d", []models.OutboxEvent{
		ev("c1", "customer_debt_tx", `{"id":"c1"}`),
		ev("s1", "supplier_tx", `{"id":"s1"}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.AcceptedIDs) != 2 || len(eff.RejectedIDs) != 0 {
		t.Fatalf("accepted=%v rejected=%v", eff.AcceptedIDs, eff.RejectedIDs)
	}
}

func TestLocalPullLogPersistsAndSeqIsMonotonic(t *testing.T) {
	path := filepath.Join(t.TempDir(), "s.json")
	ctx := context.Background()
	ls, err := OpenLocal(path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := ls.ProcessSyncBatch(ctx, "a", []models.OutboxEvent{ev("e1", "customer_debt_tx", `{"x":1}`), ev("bad", "sale", `{oops`), ev("e2", "supplier_tx", `{}`)}); err != nil {
		t.Fatal(err)
	}
	ls2, err := OpenLocal(path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := ls2.ProcessSyncBatch(ctx, "a", []models.OutboxEvent{ev("e1", "customer_debt_tx", `{"x":1}`), ev("e3", "customer_debt_tx", `{}`)}); err != nil {
		t.Fatal(err)
	}
	r, err := ls2.PullEvents(ctx, "b", 0, 0)
	if err != nil || len(r.Events) != 3 || r.Events[0].EventID != "e1" || r.Events[2].EventID != "e3" || r.Events[2].Seq <= r.Events[1].Seq {
		t.Fatalf("pull after reopen: %+v %v", r, err)
	}
}

func TestLocalLatestSeqAndWeighedEffects(t *testing.T) {
	ctx := context.Background()
	ls, err := OpenLocal(filepath.Join(t.TempDir(), "s.json"))
	if err != nil {
		t.Fatal(err)
	}
	r, err := ls.PullEvents(ctx, "b", 0, 0)
	if err != nil || r.LatestSeq != 0 {
		t.Fatalf("empty log: %+v %v", r, err)
	}
	eff, err := ls.ProcessSyncBatch(ctx, "a", []models.OutboxEvent{
		ev("p1", "product_upsert", `{"id":"p1","name":"Olma","barcode":"1","is_weighed":true,"pack_qty":1,"is_active":true,"min_stock_qty":500}`),
		ev("i1", "stock_intake", `{"id":"in1","product_id":"p1","product_name":"Olma","total_base_qty":2050,"created_at":"x"}`),
		ev("a1", "inventory_audit", `{"id":"au1","items":[{"product_id":"p1","barcode":"1","expected_qty":2050,"counted_qty":2000}]}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.Intakes) != 1 || !eff.Intakes[0].IsWeighed || len(eff.InventoryAudits) != 1 || !eff.InventoryAudits[0].Items[0].IsWeighed {
		t.Fatalf("weighed flag missing in effects: %+v", eff)
	}
	// the stored audit stays untouched / own device still sees latest_seq of the whole log
	own, _ := ls.PullEvents(ctx, "a", 0, 0)
	other, _ := ls.PullEvents(ctx, "b", 0, 1)
	if own.LatestSeq != 3 || other.LatestSeq != 3 || len(own.Events) != 0 || !other.More {
		t.Fatalf("latest_seq: own=%+v other=%+v", own, other)
	}
}
