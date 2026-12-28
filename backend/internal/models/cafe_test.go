package models

import (
	"encoding/json"
	"strings"
	"testing"
	"time"
)

const cafeSaleJSON = `{"id":"sale-1","total_uzs":55000,"created_at":"2026-12-26T09:05:00Z","items":[],
	"cafe":{"id":"co-1","sale_id":"sale-1","order_no":27,"order_day":"2026-12-26","order_type":"takeaway",
	"table_label":"","note":"tezroq","service_charge_uzs":5000,"kitchen_status":"printed","created_at":"2026-12-26T09:05:00Z",
	"lines":[{"product_id":"p-lavash","name":"Lavash katta","qty":2,"note":"piyozsiz","to_kitchen":true},
	         {"product_id":"p-cola","name":"Cola","qty":1,"note":"","to_kitchen":false}]}}`

func TestSalePayloadWithCafeParses(t *testing.T) {
	var s SaleRecord
	if err := json.Unmarshal([]byte(cafeSaleJSON), &s); err != nil {
		t.Fatal(err)
	}
	if s.Cafe == nil {
		t.Fatal("cafe object lost")
	}
	c := s.Cafe
	if c.ID != "co-1" || c.OrderNo != 27 || c.OrderType != OrderTakeaway || c.ServiceChargeUZS != 5000 ||
		c.KitchenStatus != "printed" || c.Note != "tezroq" || len(c.Lines) != 2 {
		t.Fatalf("cafe = %+v", c)
	}
	if l := c.Lines[0]; l.ProductID != "p-lavash" || l.Name != "Lavash katta" || l.Qty != 2 || l.Note != "piyozsiz" || !l.ToKitchen {
		t.Fatalf("line = %+v", l)
	}
	if c.Lines[1].ToKitchen {
		t.Fatal("to_kitchen=false lost")
	}
	if err := c.Normalize(s.ID, s.CreatedAt); err != nil {
		t.Fatal(err)
	}
}

func TestSalePayloadWithoutCafeUnchanged(t *testing.T) {
	old := `{"id":"sale-2","receipt_number":3,"total_uzs":1500,"created_at":"2026-12-26T09:05:00Z","items":[]}`
	var s SaleRecord
	if err := json.Unmarshal([]byte(old), &s); err != nil {
		t.Fatal(err)
	}
	if s.Cafe != nil {
		t.Fatal("old payload must not get a cafe object")
	}
	out, err := json.Marshal(s)
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(out), "cafe") {
		t.Fatalf("plain sale must serialize without a cafe key: %s", out)
	}
	// "cafe": null (a serde Option that was not skipped) is the same as absent
	if err := json.Unmarshal([]byte(`{"id":"s","cafe":null}`), &s); err != nil || s.Cafe != nil {
		t.Fatalf("cafe null: %+v %v", s.Cafe, err)
	}
}

func TestCafeOrderNormalizeValidation(t *testing.T) {
	ok := func() CafeOrder {
		return CafeOrder{ID: "o", SaleID: "s", OrderNo: 1, OrderType: OrderDineIn, CreatedAt: "2026-12-26T20:30:00Z"}
	}
	bad := map[string]func(c *CafeOrder){
		"no id":           func(c *CafeOrder) { c.ID = " " },
		"order_no 0":      func(c *CafeOrder) { c.OrderNo = 0 },
		"order_no <0":     func(c *CafeOrder) { c.OrderNo = -3 },
		"unknown type":    func(c *CafeOrder) { c.OrderType = "pickup" },
		"empty type":      func(c *CafeOrder) { c.OrderType = "" },
		"negative charge": func(c *CafeOrder) { c.ServiceChargeUZS = -1 },
		"other sale":      func(c *CafeOrder) { c.SaleID = "other" },
		"bad day":         func(c *CafeOrder) { c.OrderDay = "26.12.2026" },
		"too many lines":  func(c *CafeOrder) { c.Lines = make([]CafeOrderLine, 501) },
	}
	for name, mut := range bad {
		c := ok()
		mut(&c)
		if err := c.Normalize("s", ""); err == nil {
			t.Errorf("%s: accepted", name)
		}
	}
	for _, typ := range []string{OrderDineIn, OrderTakeaway, OrderDelivery} {
		c := ok()
		c.OrderType = typ
		c.ServiceChargeUZS = 0
		if err := c.Normalize("s", ""); err != nil {
			t.Errorf("%s: %v", typ, err)
		}
	}
	// over-long text is clipped to 500 characters (runes), never rejected
	c := ok()
	c.Note = strings.Repeat("ш", 600)
	c.TableLabel = strings.Repeat("x", 501)
	c.Lines = []CafeOrderLine{{Name: strings.Repeat("я", 700), Note: "piyozsiz " + strings.Repeat("ö", 600)}}
	if err := c.Normalize("s", ""); err != nil {
		t.Fatalf("long text rejected: %v", err)
	}
	if n := len([]rune(c.Note)); n != 500 || c.Note != strings.Repeat("ш", 500) {
		t.Fatalf("note clipped to %d runes", n)
	}
	if len(c.TableLabel) != 500 || len([]rune(c.Lines[0].Name)) != 500 || len([]rune(c.Lines[0].Note)) != 500 {
		t.Fatalf("clip: table=%d name=%d note=%d", len(c.TableLabel), len([]rune(c.Lines[0].Name)), len([]rune(c.Lines[0].Note)))
	}
	if clipRunes("abc", 5) != "abc" || clipRunes("abcdef", 3) != "abc" || clipRunes("", 0) != "" {
		t.Fatal("clipRunes basics")
	}
	// derived fields: empty sale_id = the sale, empty order_day = created_at in Tashkent (20:30Z = 01:30 next day)
	c = ok()
	c.SaleID = ""
	if err := c.Normalize("s", ""); err != nil {
		t.Fatal(err)
	}
	if c.SaleID != "s" || c.OrderDay != "2026-12-27" {
		t.Fatalf("derived sale_id=%q order_day=%q", c.SaleID, c.OrderDay)
	}
	// empty created_at falls back to the sale's
	c = ok()
	c.CreatedAt = ""
	if err := c.Normalize("s", "2026-12-26T05:00:00Z"); err != nil || c.CreatedAt != "2026-12-26T05:00:00Z" || c.OrderDay != "2026-12-26" {
		t.Fatalf("fallback created_at=%q day=%q err=%v", c.CreatedAt, c.OrderDay, err)
	}
}

func TestCafeStatsAvgCheck(t *testing.T) {
	var s CafeStats
	if s.AvgCheckUZS() != 0 {
		t.Fatal("avg without orders")
	}
	s.Add(OrderDineIn, 5000, 55000)
	s.Add(OrderTakeaway, 0, 42000)
	s.Add(OrderDelivery, 0, 48500)
	if s.Orders != 3 || s.DineIn != 1 || s.Takeaway != 1 || s.Delivery != 1 || s.ServiceChargeUZS != 5000 || s.AvgCheckUZS() != 48500 {
		t.Fatalf("stats = %+v avg=%d", s, s.AvgCheckUZS())
	}
}

func TestValidateShopFeatures(t *testing.T) {
	for _, good := range []string{`{}`, `{"business_type":"cafe","menu_grid":true,"future_flag":1}`, `{"business_type":"shop"}`, `{"business_type":"fastfood"}`} {
		out, err := ValidateShopFeatures([]byte(good))
		if err != nil {
			t.Errorf("%s: %v", good, err)
		}
		if good != `{}` && !strings.Contains(string(out), "business_type") {
			t.Errorf("%s lost keys: %s", good, out)
		}
	}
	for _, bad := range []string{``, `null`, `[]`, `"cafe"`, `{"business_type":"bar"}`, `{"business_type":1}`, `{` + strings.Repeat(" ", MaxShopFeaturesBytes) + `}`} {
		if _, err := ValidateShopFeatures([]byte(bad)); err == nil {
			t.Errorf("%.40q accepted", bad)
		}
	}
	if BusinessType(nil) != BusinessShop || BusinessType(json.RawMessage(`{}`)) != BusinessShop || BusinessType(json.RawMessage(`{"business_type":"cafe"}`)) != BusinessCafe {
		t.Fatal("BusinessType")
	}
}

func TestProductTrackStockOptional(t *testing.T) {
	var p Product
	if err := json.Unmarshal([]byte(`{"id":"p"}`), &p); err != nil || p.TrackStock != nil || !p.TracksStock() {
		t.Fatalf("absent track_stock: %+v %v", p.TrackStock, err)
	}
	if out, _ := json.Marshal(p); strings.Contains(string(out), "track_stock") {
		t.Fatalf("absent track_stock must stay absent: %s", out)
	}
	if err := json.Unmarshal([]byte(`{"id":"p","track_stock":false}`), &p); err != nil || p.TrackStock == nil || p.TracksStock() {
		t.Fatalf("track_stock false: %v", err)
	}
}

func TestFeaturesLastWriterWins(t *testing.T) {
	if got := FeaturesUpdatedAt(json.RawMessage(`{"business_type":"cafe","updated_at":"2026-12-26T10:00:00+00:00"}`)); got != "2026-12-26T10:00:00+00:00" {
		t.Fatalf("updated_at = %q", got)
	}
	if got := FeaturesUpdatedAt(json.RawMessage(`{"business_type":"cafe"}`)); got != "" {
		t.Fatalf("unstamped = %q", got)
	}
	cases := []struct {
		in, stored string
		want       bool
	}{
		{"", "2026-12-26T10:00:00Z", true},                           // older client: accept
		{"2026-12-26T09:00:00Z", "", true},                           // nothing stamped stored yet
		{"2026-12-26T10:00:01Z", "2026-12-26T10:00:00Z", true},       // newer
		{"2026-12-26T10:00:00Z", "2026-12-26T10:00:00+00:00", false}, // tie (other spelling): ignored
		{"2026-12-26T09:59:59.5Z", "2026-12-26T10:00:00Z", false},    // older
		{"2026-12-26T15:00:00+05:00", "2026-12-26T09:00:00Z", true},  // offsets compared as instants
	}
	for _, c := range cases {
		if got := FeaturesNewer(c.in, c.stored); got != c.want {
			t.Errorf("FeaturesNewer(%q, %q) = %v, want %v", c.in, c.stored, got, c.want)
		}
	}
	stamped, err := StampFeatures(json.RawMessage(`{"business_type":"cafe"}`), "2026-12-26T11:00:00Z")
	if err != nil || FeaturesUpdatedAt(stamped) != "2026-12-26T11:00:00Z" || BusinessType(stamped) != "cafe" {
		t.Fatalf("stamped = %s %v", stamped, err)
	}
	kept, err := StampFeatures(json.RawMessage(`{"updated_at":"2026-12-26T08:00:00Z"}`), "2026-12-26T11:00:00Z")
	if err != nil || FeaturesUpdatedAt(kept) != "2026-12-26T08:00:00Z" {
		t.Fatalf("kept = %s %v", kept, err)
	}
}

func TestParseCafeKitchenStatus(t *testing.T) {
	ks, err := ParseCafeKitchenStatus([]byte(`{"order_id":" o1 ","sale_id":"s1","kitchen_status":"failed","updated_at":"2026-12-26T14:05:00+05:00"}`))
	if err != nil {
		t.Fatal(err)
	}
	if ks.OrderID != "o1" || ks.SaleID != "s1" || ks.KitchenStatus != "failed" || ks.UpdatedAt.Format(time.RFC3339) != "2026-12-26T09:05:00Z" {
		t.Fatalf("parsed = %+v", ks)
	}
	if _, err := ParseCafeKitchenStatus([]byte(`{"order_id":"o1","kitchen_status":"printed","updated_at":"2026-12-26T09:05:00.123456Z"}`)); err != nil {
		t.Fatalf("sale_id is optional: %v", err)
	}
	for _, bad := range []string{
		`[]`,
		`{"kitchen_status":"failed","updated_at":"2026-12-26T09:05:00Z"}`,
		`{"order_id":"o1","kitchen_status":"burnt","updated_at":"2026-12-26T09:05:00Z"}`,
		`{"order_id":"o1","kitchen_status":"failed"}`,
		`{"order_id":"o1","kitchen_status":"failed","updated_at":"26.12.2026"}`,
	} {
		if _, err := ParseCafeKitchenStatus([]byte(bad)); err == nil {
			t.Fatalf("accepted %s", bad)
		}
	}
}

func TestSaleRefundLinkNormalize(t *testing.T) {
	s := SaleRecord{ID: "r1", IsRefund: true, RefundOfSaleID: " s1 "}
	s.NormalizeRefundLink()
	if s.RefundOfSaleID != "s1" {
		t.Fatalf("refund link = %q", s.RefundOfSaleID)
	}
	plain := SaleRecord{ID: "s2", RefundOfSaleID: "s1"}
	plain.NormalizeRefundLink()
	self := SaleRecord{ID: "r2", IsRefund: true, RefundOfSaleID: "r2"}
	self.NormalizeRefundLink()
	if plain.RefundOfSaleID != "" || self.RefundOfSaleID != "" {
		t.Fatalf("plain = %q self = %q", plain.RefundOfSaleID, self.RefundOfSaleID)
	}
	// a shop sale without the key keeps its wire shape
	out, err := json.Marshal(SaleRecord{ID: "s3", Items: []SaleItemRecord{}})
	if err != nil || strings.Contains(string(out), "refund_of_sale_id") {
		t.Fatalf("marshal = %s %v", out, err)
	}
}

func TestCafeDeliveryParsesAndNormalizes(t *testing.T) {
	raw := `{"id":"s-d","total_uzs":60000,"created_at":"2026-12-27T09:05:00Z","items":[],
	"cafe":{"id":"o-d","sale_id":"s-d","order_no":4,"order_type":"delivery","service_charge_uzs":0,"lines":[],
	"delivery":{"phone":"+998 90 123 45 67","address":"Chilonzor 9","landmark":"Metro","note":"","fee_uzs":10000,"payment":"cod"}}}`
	var s SaleRecord
	if err := json.Unmarshal([]byte(raw), &s); err != nil {
		t.Fatal(err)
	}
	if err := s.Cafe.Normalize(s.ID, s.CreatedAt); err != nil {
		t.Fatal(err)
	}
	d := s.Cafe.Delivery
	if d == nil || d.Address != "Chilonzor 9" || d.FeeUZS != 10000 || d.Payment != DeliveryCOD || s.Cafe.DeliveryFee() != 10000 {
		t.Fatalf("delivery = %+v", d)
	}

	// unknown payment -> paid; long text clipped; negative fee rejected
	c := CafeOrder{ID: "o", OrderNo: 1, OrderType: OrderDelivery, Delivery: &CafeDelivery{Address: strings.Repeat("a", 900), Payment: "card"}}
	if err := c.Normalize("s", "2026-12-27T09:05:00Z"); err != nil {
		t.Fatal(err)
	}
	if c.Delivery.Payment != DeliveryPaid || len([]rune(c.Delivery.Address)) != 500 {
		t.Fatalf("normalized = %+v", c.Delivery)
	}
	neg := CafeOrder{ID: "o", OrderNo: 1, OrderType: OrderDelivery, Delivery: &CafeDelivery{FeeUZS: -1}}
	if err := neg.Normalize("s", ""); err == nil {
		t.Fatal("negative fee accepted")
	}
	// details on a non-delivery order are dropped
	take := CafeOrder{ID: "o", OrderNo: 1, OrderType: OrderTakeaway, Delivery: &CafeDelivery{FeeUZS: 5000}}
	if err := take.Normalize("s", ""); err != nil || take.Delivery != nil || take.DeliveryFee() != 0 {
		t.Fatalf("takeaway kept delivery: %+v %v", take.Delivery, err)
	}
	// orders without delivery serialize without the key (older payload shape)
	out, _ := json.Marshal(take)
	if strings.Contains(string(out), "delivery\":{") || strings.Contains(string(out), `"delivery":`) {
		t.Fatalf("delivery key on a non-delivery order: %s", out)
	}
	var nilOrder *CafeOrder
	if nilOrder.DeliveryFee() != 0 {
		t.Fatal("nil order fee")
	}
}

func TestParseCafeDeliveryStatus(t *testing.T) {
	ds, err := ParseCafeDeliveryStatus([]byte(`{"sale_id":" s1 ","order_id":"o1","status":"on_way","courier":" Ali ","updated_at":"2026-12-28T15:00:00+05:00"}`))
	if err != nil || ds.SaleID != "s1" || ds.Status != DeliveryOnWay || ds.Courier != "Ali" || !ds.UpdatedAt.Equal(time.Date(2026, 12, 28, 10, 0, 0, 0, time.UTC)) {
		t.Fatalf("parsed = %+v %v", ds, err)
	}
	for _, bad := range []string{
		`[]`,
		`{"sale_id":"","status":"on_way","updated_at":"2026-12-28T10:00:00Z"}`,
		`{"sale_id":"s1","status":"cooking","updated_at":"2026-12-28T10:00:00Z"}`,
		`{"sale_id":"s1","status":"lost","updated_at":"2026-12-28T10:00:00Z"}`,
		`{"sale_id":"s1","status":"delivered","updated_at":"kecha"}`,
		`{"sale_id":"` + strings.Repeat("s", 101) + `","status":"delivered","updated_at":"2026-12-28T10:00:00Z"}`,
	} {
		if _, err := ParseCafeDeliveryStatus([]byte(bad)); err == nil {
			t.Errorf("%.60s accepted", bad)
		}
	}
}

func TestDeliveryStatusWins(t *testing.T) {
	t1 := time.Date(2026, 12, 28, 10, 0, 0, 0, time.UTC)
	t2 := t1.Add(5 * time.Minute)
	cases := []struct {
		cur, curCourier   string
		curAt             *time.Time
		next, nextCourier string
		at                time.Time
		want              bool
	}{
		{"", "", nil, DeliveryOnWay, "Ali", t1, true},
		{DeliveryOnWay, "Ali", &t1, DeliveryOnWay, "Vali", t2, true},
		{DeliveryOnWay, "Ali", &t2, DeliveryOnWay, "Vali", t1, false},
		{DeliveryOnWay, "Ali", &t1, DeliveryOnWay, "Ali", t1, true},  // idempotent replay
		{DeliveryOnWay, "Ali", &t1, DeliveryOnWay, "Vali", t1, true}, // equal stamp: greater courier
		{DeliveryOnWay, "Vali", &t1, DeliveryOnWay, "Ali", t1, false},
		{DeliveryDelivered, "Ali", &t1, DeliveryOnWay, "Vali", t2, false},
		{DeliveryOnWay, "Vali", &t2, DeliveryDelivered, "Ali", t1, true}, // delivered beats open, even older
		{DeliveryDelivered, "Ali", &t1, DeliveryDelivered, "Ali", t2, true},
		{DeliveryDelivered, "Ali", &t2, DeliveryDelivered, "Ali", t1, false},
		{DeliveryDelivered, "Ali", &t2, DeliveryCancelled, "", t1, true},
		{DeliveryCancelled, "Ali", &t1, DeliveryDelivered, "Ali", t2, false},
	}
	for i, c := range cases {
		if got := DeliveryStatusWins(c.cur, c.curCourier, c.curAt, c.next, c.nextCourier, c.at); got != c.want {
			t.Errorf("%d: %+v = %v", i, c, got)
		}
	}
}

// The merge converges whatever order two events arrive in (same rule as desktop delivery::status_wins).
func TestDeliveryStatusWinsIsOrderIndependent(t *testing.T) {
	type ver struct {
		status, courier string
		at              time.Time
	}
	base := time.Date(2026, 12, 28, 10, 0, 0, 0, time.UTC)
	vs := []ver{
		{DeliveryOnWay, "Ali", base},
		{DeliveryOnWay, "Vali", base},
		{DeliveryOnWay, "Sardor", base.Add(30 * time.Minute)},
		{DeliveryDelivered, "Ali", base.Add(10 * time.Minute)},
		{DeliveryDelivered, "Vali", base.Add(20 * time.Minute)},
		{DeliveryCancelled, "Ali", base.Add(5 * time.Minute)},
		{DeliveryCancelled, "", base.Add(6 * time.Minute)},
	}
	fold := func(order ...ver) ver {
		cur := ver{}
		var curAt *time.Time
		for _, v := range order {
			if DeliveryStatusWins(cur.status, cur.courier, curAt, v.status, v.courier, v.at) {
				cur = v
				at := v.at
				curAt = &at
			}
		}
		return cur
	}
	for _, a := range vs {
		for _, b := range vs {
			if x, y := fold(a, b), fold(b, a); x != y {
				t.Errorf("%+v / %+v: %+v vs %+v", a, b, x, y)
			}
		}
	}
	if got := fold(vs[2], vs[3]); got.status != DeliveryDelivered {
		t.Fatalf("a newer on_way reopened a delivered order: %+v", got)
	}
}

func TestCafeOrderNormalizeClearsDeliveryStatus(t *testing.T) {
	o := CafeOrder{ID: "o1", OrderNo: 1, OrderType: OrderDelivery, Delivery: &CafeDelivery{Phone: "+998 90 123 45 67", Address: "A"},
		DeliveryStatus: "delivered", DeliveryCourier: "Ali", DeliveryStatusAt: "x", DeliveredAt: "y"}
	if err := o.Normalize("s1", "2026-12-28T10:00:00Z"); err != nil {
		t.Fatal(err)
	}
	if o.DeliveryStatus != "" || o.DeliveryCourier != "" || o.DeliveryStatusAt != "" || o.DeliveredAt != "" {
		t.Fatalf("a sale payload must not set the delivery status: %+v", o)
	}
	if o.EffectiveDeliveryStatus() != DeliveryCooking {
		t.Fatal("no event yet = cooking")
	}
}
