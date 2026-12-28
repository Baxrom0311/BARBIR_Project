package models

import (
	"strings"
	"testing"
)

func TestParsePriceList(t *testing.T) {
	p, err := ParsePriceList([]byte(`{"id":" pl-1 ","name":"  Ulgurji ","sort_order":2,"updated_at":"2026-12-28T10:00:00Z"}`))
	if err != nil || p.ID != "pl-1" || p.Name != "Ulgurji" || p.SortOrder != 2 || p.Deleted {
		t.Fatalf("parse = %+v %v", p, err)
	}
	if p, err := ParsePriceList([]byte(`{"id":"pl-1","deleted":true}`)); err != nil || !p.Deleted {
		t.Fatalf("a removal needs no name: %+v %v", p, err)
	}
	for _, bad := range []string{`[]`, `{"name":"x"}`, `{"id":"pl","name":""}`, `{"id":"chakana","name":"Chakana"}`,
		`{"id":"CHAKANA","name":"x"}`, `{"id":"pl","name":"` + strings.Repeat("a", MaxPriceListName+1) + `"}`,
		`{"id":"pl","name":"x","sort_order":-1}`} {
		if _, err := ParsePriceList([]byte(bad)); err == nil {
			t.Errorf("accepted %s", bad)
		}
	}
}

func TestParseProductPrice(t *testing.T) {
	p, err := ParseProductPrice([]byte(`{"product_id":"p-1","price_list_id":"pl-1","price":9000,"tiers":[{"min_qty":100,"price":8000},{"min_qty":10,"price":8500}]}`))
	if err != nil || p.Price == nil || *p.Price != 9000 || len(p.Tiers) != 2 || p.Tiers[0].MinQty != 10 || p.Removed() {
		t.Fatalf("parse = %+v %v", p, err)
	}
	if p, err := ParseProductPrice([]byte(`{"product_id":"p-1","price_list_id":"Chakana","tiers":[{"min_qty":24,"price":1400}]}`)); err != nil || p.PriceListID != RetailPriceListID {
		t.Fatalf("retail tiers: %+v %v", p, err)
	}
	if p, err := ParseProductPrice([]byte(`{"product_id":"p-1","price_list_id":"pl-1","price":null,"tiers":[]}`)); err != nil || !p.Removed() {
		t.Fatalf("removal: %+v %v", p, err)
	}
	for _, bad := range []string{
		`{"price_list_id":"pl","price":1}`,
		`{"product_id":"p","price":1}`,
		`{"product_id":"p","price_list_id":"chakana","price":1}`,
		`{"product_id":"p","price_list_id":"pl","price":-1}`,
		`{"product_id":"p","price_list_id":"pl","tiers":[{"min_qty":0,"price":1}]}`,
		`{"product_id":"p","price_list_id":"pl","tiers":[{"min_qty":5,"price":1},{"min_qty":5,"price":2}]}`,
		`{"product_id":"p","price_list_id":"pl","tiers":[{"min_qty":1,"price":1},{"min_qty":2,"price":1},{"min_qty":3,"price":1},{"min_qty":4,"price":1},{"min_qty":5,"price":1},{"min_qty":6,"price":1}]}`,
	} {
		if _, err := ParseProductPrice([]byte(bad)); err == nil {
			t.Errorf("accepted %s", bad)
		}
	}
}

func TestParseCustomerPriceList(t *testing.T) {
	c, err := ParseCustomerPriceList([]byte(`{"customer_id":"c-1","customer_name":" Ali ","phone":"+998 90 123 45 67","price_list_id":"pl-1"}`))
	if err != nil || c.CustomerName != "Ali" || c.PriceListID != "pl-1" {
		t.Fatalf("parse = %+v %v", c, err)
	}
	if c, err := ParseCustomerPriceList([]byte(`{"customer_id":"c-1","price_list_id":"chakana"}`)); err != nil || c.PriceListID != "" {
		t.Fatalf("chakana = retail: %+v %v", c, err)
	}
	if _, err := ParseCustomerPriceList([]byte(`{"price_list_id":"pl"}`)); err == nil {
		t.Error("accepted a customer without id")
	}
}

func TestUnitPriceSelection(t *testing.T) {
	price := int64(9000)
	list := &ProductPrice{Price: &price, Tiers: []PriceTier{{MinQty: 10, Price: 8500}, {MinQty: 100, Price: 8000}}}
	for _, c := range []struct {
		p    *ProductPrice
		qty  int64
		want int64
	}{
		{nil, 5, 10000},
		{list, 1, 9000},
		{list, 10, 8500},
		{list, 99, 8500},
		{list, 100, 8000},
		{&ProductPrice{Tiers: []PriceTier{{MinQty: 24, Price: 9500}}}, 23, 10000}, // tiers only: falls back to sale_price
		{&ProductPrice{Tiers: []PriceTier{{MinQty: 24, Price: 9500}}}, 24, 9500},
	} {
		if got := UnitPrice(10000, c.p, c.qty); got != c.want {
			t.Errorf("qty %d: %d, want %d", c.qty, got, c.want)
		}
	}
}
