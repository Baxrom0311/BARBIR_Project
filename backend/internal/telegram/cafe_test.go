package telegram

import (
	"context"
	"encoding/json"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

func TestFormatCafeLines(t *testing.T) {
	st := models.CafeStats{}
	st.Add(models.OrderDineIn, 5000, 55000)
	st.Add(models.OrderTakeaway, 0, 42000)
	got := formatCafeLines(st)
	for _, want := range []string{
		"Buyurtmalar: 2 ta • O'rtacha chek: 48 500 so'm",
		"Shu yerda: 1 • Olib ketish: 1 • Yetkazish: 0",
		"Xizmat haqi: 5 000 so'm",
	} {
		if !strings.Contains(got, want) {
			t.Errorf("missing %q in\n%s", want, got)
		}
	}
}

func TestCafeLinesOnlyForCafeShops(t *testing.T) {
	store, err := db.OpenLocal(filepath.Join(t.TempDir(), "b.json"))
	if err != nil {
		t.Fatal(err)
	}
	b := &Bot{store: store}
	ctx := context.Background()
	now := time.Now().UTC().Format(time.RFC3339)
	push := func(evs ...models.OutboxEvent) {
		t.Helper()
		eff, err := store.ProcessSyncBatch(ctx, "k1", evs)
		if err != nil || len(eff.RejectedIDs) != 0 {
			t.Fatalf("push: %+v %v", eff, err)
		}
	}

	// plain shop with a plain sale: output unchanged
	push(models.OutboxEvent{ID: "s0", EventType: "sale", Payload: json.RawMessage(`{"id":"plain","shift_id":"sh1","total_uzs":1000,"created_at":"` + now + `","items":[]}`)})
	if got := b.cafeLines(ctx, ""); got != "" {
		t.Fatalf("shop /bugun got cafe lines: %q", got)
	}
	if got := b.cafeLines(ctx, "sh1"); got != "" {
		t.Fatalf("shop Z-report got cafe lines: %q", got)
	}

	// business_type cafe without orders yet: zero block
	push(models.OutboxEvent{ID: "f1", EventType: "cafe_features", Payload: json.RawMessage(`{"business_type":"cafe"}`)})
	if got := b.cafeLines(ctx, ""); !strings.Contains(got, "Buyurtmalar: 0 ta") {
		t.Fatalf("cafe shop without orders: %q", got)
	}

	day := time.Now().In(time.FixedZone("T", 5*3600)).Format("2006-01-02")
	push(models.OutboxEvent{ID: "s1", EventType: "sale", Payload: json.RawMessage(`{"id":"c1","shift_id":"sh2","total_uzs":44000,"created_at":"` + now +
		`","items":[],"cafe":{"id":"o1","order_no":1,"order_day":"` + day + `","order_type":"delivery","service_charge_uzs":4000,"lines":[]}}`)})
	if got := b.cafeLines(ctx, "sh2"); !strings.Contains(got, "Buyurtmalar: 1 ta • O'rtacha chek: 44 000 so'm") || !strings.Contains(got, "Yetkazish: 1") {
		t.Fatalf("Z-report: %q", got)
	}
}

func TestFormatCafeLinesDeliveryFee(t *testing.T) {
	st := models.CafeStats{}
	st.Add(models.OrderTakeaway, 0, 42000)
	if strings.Contains(formatCafeLines(st), "Yetkazish haqi") {
		t.Fatal("fee line without delivery fees")
	}
	st.Add(models.OrderDelivery, 0, 60000)
	st.DeliveryFeeUZS = 10000
	if got := formatCafeLines(st); !strings.Contains(got, "Yetkazish: 1") || !strings.Contains(got, "Yetkazish haqi: 10 000 so'm") {
		t.Fatalf("got %q", got)
	}
}
