package db

import (
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresQRCalls(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE cafe_config, shop_features, qr_calls`); err != nil {
		t.Fatal(err)
	}
	tok := strings.Repeat("C", 32)
	shopA, shopB := WithShop(ctx, "qc-a"), WithShop(ctx, "qc-b")
	eff, err := st.ProcessSyncBatch(shopA, "k1", []models.OutboxEvent{
		ev("f1", "cafe_features", `{"business_type":"cafe","qr_menu":true,"qr_call":true}`),
		ev("t1", "cafe_config", `{"kind":"table","key":"tbl-5","data":{"id":"tbl-5","label":"5","zone":"","seats":4,"sort_order":0,"is_active":true},"updated_at":"2026-12-27T08:00:00Z"}`),
		ev("t2", "cafe_config", `{"kind":"table","key":"tbl-9","data":{"id":"tbl-9","label":"9","zone":"","seats":4,"sort_order":0,"is_active":false},"updated_at":"2026-12-27T08:00:00Z"}`),
		ev("q1", "cafe_config", `{"kind":"qr_menu","key":"menu","data":{"token":"`+tok+`","title":"Kafe"},"updated_at":"2026-12-27T08:00:00Z"}`),
	})
	if err != nil || len(eff.RejectedIDs) != 0 {
		t.Fatalf("seed: %v %+v", err, eff)
	}
	ref := models.QRTableRef(tok, "tbl-5")
	target, found, err := st.QRCallTarget(ctx, tok, ref)
	if err != nil || !found || target.ShopID != "qc-a" || target.Table.Label != "5" || !models.QRCallEnabled(target.Features) {
		t.Fatalf("target: %v %v %+v", err, found, target)
	}
	if _, found, _ := st.QRCallTarget(ctx, tok, models.QRTableRef(tok, "tbl-9")); found {
		t.Fatal("removed table found")
	}
	now := time.Now()
	if ok, err := st.CreateQRCall(ctx, target, models.QRCallWaiter, "1.2.3.4", now); err != nil || !ok {
		t.Fatalf("create: %v %v", ok, err)
	}
	if ok, err := st.CreateQRCall(ctx, target, models.QRCallWaiter, "1.2.3.4", now.Add(time.Second)); err != nil || ok {
		t.Fatalf("repeat: %v %v", ok, err)
	}
	calls, err := st.PendingQRCalls(shopA, now)
	if err != nil || len(calls) != 1 || calls[0].TableRef != ref || calls[0].TableLabel != "5" {
		t.Fatalf("pending: %v %+v", err, calls)
	}
	if other, _ := st.PendingQRCalls(shopB, now); len(other) != 0 {
		t.Fatalf("shop B sees %+v", other)
	}
	if n, _ := st.AckQRCalls(shopB, []string{calls[0].ID}, now); n != 0 {
		t.Fatal("shop B acked shop A's call")
	}
	if n, err := st.AckQRCalls(shopA, []string{calls[0].ID}, now); err != nil || n != 1 {
		t.Fatalf("ack: %v %d", err, n)
	}
	// after the cooldown a new call is accepted; after the TTL an unacked call disappears
	if ok, _ := st.CreateQRCall(ctx, target, models.QRCallWaiter, "", now.Add(61*time.Second)); !ok {
		t.Fatal("after cooldown")
	}
	if left, _ := st.PendingQRCalls(shopA, now.Add(61*time.Second+models.QRCallTTL)); len(left) != 0 {
		t.Fatalf("expired still live: %+v", left)
	}
}
