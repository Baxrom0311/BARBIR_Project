package db

import (
	"context"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func TestParseCartRemoval(t *testing.T) {
	e := ev("ev-1", "cart_removal", `{"id":"cr-1","shift_id":"s1","staff_id":"st1","cashier_name":"Dilnoza","product_id":"p1","product_name":"Cola","qty_base":2,"unit":"dona","amount":24000,"action":"remove","created_at":"2026-12-28T10:00:00Z"}`)
	cr, err := parseCartRemoval(e)
	if err != nil {
		t.Fatal(err)
	}
	if cr.ID != "cr-1" || cr.ShiftID != "s1" || cr.QtyBase != 2 || cr.Amount != 24000 || cr.Action != "remove" || cr.CashierName != "Dilnoza" {
		t.Fatalf("parsed: %+v", cr)
	}

	// Missing id / unit / created_at come from the event; a negative amount is stored as 0.
	e = ev("ev-2", "cart_removal", `{"qty_base":1250,"amount":-5}`)
	e.CreatedAt = "2026-12-28T11:00:00Z"
	cr, err = parseCartRemoval(e)
	if err != nil {
		t.Fatal(err)
	}
	if cr.ID != "ev-2" || cr.Unit != "dona" || cr.CreatedAt != "2026-12-28T11:00:00Z" || cr.Amount != 0 {
		t.Fatalf("defaults: %+v", cr)
	}

	for _, bad := range []string{`{oops`, `{"qty_base":0}`, `{"qty_base":-1}`, `{"qty_base":"2"}`, `{"qty_base":1.5}`} {
		if _, err := parseCartRemoval(ev("ev-bad", "cart_removal", bad)); err == nil {
			t.Fatalf("%s must be rejected", bad)
		}
	}
}

func TestLocalStoreAcceptsCartRemoval(t *testing.T) {
	ls := openLocalT(t)
	eff, err := ls.ProcessSyncBatch(context.Background(), "k1", []models.OutboxEvent{
		ev("cr-ev-1", "cart_removal", `{"id":"cr-1","qty_base":2,"product_name":"Cola"}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.AcceptedIDs) != 1 || len(eff.RejectedIDs) != 0 {
		t.Fatalf("accepted=%v rejected=%v", eff.AcceptedIDs, eff.RejectedIDs)
	}
}
