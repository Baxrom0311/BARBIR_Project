package db

import (
	"context"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func TestParseProductUpsertUnits(t *testing.T) {
	cases := []struct {
		name         string
		payload      string
		unit         string
		weighed      bool
		unitSet      bool
		weighedFlagd bool
	}{
		{"old dona client", `{"id":"p","name":"A","barcode":"1","is_weighed":false}`, "dona", false, true, true},
		{"old weighed client", `{"id":"p","name":"A","barcode":"1","is_weighed":true}`, "kg", true, true, true},
		{"litr", `{"id":"p","name":"A","barcode":"1","unit":"litr","is_weighed":true}`, "litr", true, true, true},
		{"unit only", `{"id":"p","name":"A","barcode":"1","unit":"metr"}`, "metr", true, true, true},
		{"explicit dona", `{"id":"p","name":"A","barcode":"1","unit":"dona"}`, "dona", false, true, true},
		{"unit and is_weighed disagree", `{"id":"p","name":"A","barcode":"1","unit":"dona","is_weighed":true}`, "kg", true, true, true},
		{"nothing sent keeps stored", `{"id":"p","name":"A","barcode":"1"}`, "dona", false, false, false},
	}
	for _, c := range cases {
		p, flags, err := parseProductUpsert([]byte(c.payload))
		if err != nil {
			t.Fatalf("%s: %v", c.name, err)
		}
		if p.Unit != c.unit || p.IsWeighed != c.weighed || flags.unitSet != c.unitSet || flags.weighedSet != c.weighedFlagd {
			t.Errorf("%s: unit=%q weighed=%v flags=%+v", c.name, p.Unit, p.IsWeighed, flags)
		}
	}
}

func TestLocalUnitRoundTripAndKeepWhenOmitted(t *testing.T) {
	ctx := context.Background()
	ls := openLocalT(t)
	_, err := ls.ProcessSyncBatch(ctx, "a", []models.OutboxEvent{
		ev("e1", "product_upsert", `{"id":"p1","name":"Sut","barcode":"111","unit":"litr","is_active":true,"updated_at":"U1"}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	// a later edit by a client that does not know units must not reset it
	_, err = ls.ProcessSyncBatch(ctx, "a", []models.OutboxEvent{
		ev("e2", "product_upsert", `{"id":"p1","name":"Sut 2","barcode":"111","sale_price":9000,"updated_at":"U2"}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	list, err := ls.ListProducts(ctx, "", 10)
	if err != nil || len(list) != 1 {
		t.Fatalf("%v %v", list, err)
	}
	if list[0].Unit != "litr" || !list[0].IsWeighed || list[0].Name != "Sut 2" {
		t.Fatalf("unit lost: %+v", list[0])
	}
	// measured quantities are plain integer thousandths: intake of 2.5 litr, sale of 0.75 litr
	_, err = ls.ProcessSyncBatch(ctx, "a", []models.OutboxEvent{
		ev("e3", "stock_intake", `{"id":"i1","product_id":"p1","total_base_qty":2500,"unit_cost":5000,"created_at":"2026-12-01T00:00:00Z","expiry_date":"2027-01-25"}`),
		ev("e4", "stock_intake", `{"id":"i2","product_id":"p1","total_base_qty":1000,"created_at":"2026-12-10T00:00:00Z"}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	list, _ = ls.ListProducts(ctx, "", 10)
	if list[0].StockQty != 3500 {
		t.Fatalf("stock = %d", list[0].StockQty)
	}
	// the latest DATED delivery decides, an undated later one does not clear it
	if list[0].ExpiryDate == nil || *list[0].ExpiryDate != "2027-01-25" || list[0].ExpiryDays == nil {
		t.Fatalf("expiry: %+v", list[0])
	}
}

func TestExpiryDaysLeft(t *testing.T) {
	now := time.Date(2026, 12, 20, 23, 30, 0, 0, time.UTC) // 04:30 on 21 Dec in Tashkent
	cases := []struct {
		date string
		want int
		ok   bool
	}{
		{"2026-12-21", 0, true},
		{"2027-01-20", 30, true},
		{"2026-12-20", -1, true},
		{"", 0, false},
		{"25.01.2027", 0, false},
	}
	for _, c := range cases {
		got, ok := expiryDaysLeft(c.date, now)
		if ok != c.ok || (ok && got != c.want) {
			t.Errorf("expiryDaysLeft(%q)=%d,%v want %d,%v", c.date, got, ok, c.want, c.ok)
		}
	}
	var p models.Product
	setProductExpiry(&p, " 2027-01-20 ", now)
	if p.ExpiryDate == nil || *p.ExpiryDate != "2027-01-20" || *p.ExpiryDays != 30 {
		t.Fatalf("%+v", p)
	}
	setProductExpiry(&p, "", now)
	if p.ExpiryDate != nil || p.ExpiryDays != nil {
		t.Fatalf("expiry must clear: %+v", p)
	}
}

func TestClampDiscountPct(t *testing.T) {
	for in, want := range map[int]int{-5: 0, 0: 0, 15: 15, 100: 100, 250: 100} {
		if got := ClampDiscountPct(in); got != want {
			t.Errorf("ClampDiscountPct(%d)=%d want %d", in, got, want)
		}
	}
}
