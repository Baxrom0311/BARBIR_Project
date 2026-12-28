package db

import (
	"context"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// alertSale is a sale payload for the nazorat tests: cashier, shift, receipt, discount, refund link and created_at.
func alertSale(id, shift, cashier string, receipt int, subtotal, discount, total int64, refundOf string, created time.Time, cafe string) string {
	i64 := func(n int64) string { return strconv.FormatInt(n, 10) }
	qty := "1"
	s := `{"id":"` + id + `","shift_id":"` + shift + `","cashier_name":"` + cashier + `","receipt_number":` + itoa(receipt) +
		`,"subtotal_uzs":` + i64(subtotal) + `,"discount_uzs":` + i64(discount) + `,"total_uzs":` + i64(total) +
		`,"is_refund":` + strconv.FormatBool(total < 0) + `,"created_at":"` + created.UTC().Format(time.RFC3339) + `"` +
		`,"items":[{"id":"it-` + id + `","product_id":"dish","barcode":"","base_qty":` + qty + `,"line_total":` + i64(total) + `}]`
	if refundOf != "" {
		s += `,"refund_of_sale_id":"` + refundOf + `"`
	}
	if cafe != "" {
		s += `,"cafe":` + cafe
	}
	return s + "}"
}

func alertOrder(saleID string, no int, typ, kitchen string, created time.Time, delivery string) string {
	s := `{"id":"o-` + saleID + `","sale_id":"` + saleID + `","order_no":` + itoa(no) + `,"order_day":"` + created.In(tashkentLoc()).Format("2006-01-02") +
		`","order_type":"` + typ + `","table_label":"Stol 4","note":"","service_charge_uzs":0,"kitchen_status":"` + kitchen +
		`","created_at":"` + created.UTC().Format(time.RFC3339) + `","lines":[]`
	if delivery != "" {
		s += `,"delivery":{"phone":"+998 90 123 45 67","address":"Chilonzor 9","landmark":"","note":"","fee_uzs":10000,"payment":"` + delivery + `"}`
	}
	return s + "}"
}

func tashkentLoc() *time.Location { return time.FixedZone("Asia/Tashkent", 5*60*60) }

func pgAlertStore(t *testing.T) (*Store, context.Context) {
	t.Helper()
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE cafe_orders, cafe_order_lines, cafe_config, shop_features, loyalty_entries, qr_calls,
		cafe_prep_times, cafe_alert_settings, cafe_alerts_sent`); err != nil {
		t.Fatal(err)
	}
	return st, ctx
}

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresCafeAlertSettings(t *testing.T) {
	st, ctx := pgAlertStore(t)
	s, err := st.GetCafeAlertSettings(ctx)
	if err != nil || s.Enabled || s != models.DefaultCafeAlertSettings() {
		t.Fatalf("default = %+v %v", s, err)
	}
	t0 := time.Date(2026, 12, 28, 10, 0, 0, 0, time.UTC)
	s.Enabled, s.RefundMinUZS = true, 80000
	got, err := st.SetCafeAlertSettings(ctx, s, t0)
	if err != nil || !got.Enabled || !got.EnabledAt.Equal(t0) || got.RefundMinUZS != 80000 || got.CallAckMin != models.DefaultAlertCallAckMin {
		t.Fatalf("on = %+v %v", got, err)
	}
	// still on: enabled_at is kept, thresholds change
	got.CODMinutes = 0
	got, err = st.SetCafeAlertSettings(ctx, got, t0.Add(time.Hour))
	if err != nil || !got.EnabledAt.Equal(t0) || got.CODMinutes != 0 {
		t.Fatalf("still on = %+v %v", got, err)
	}
	// other shop untouched
	if o, err := st.GetCafeAlertSettings(WithShop(ctx, "shop-b")); err != nil || o.Enabled {
		t.Fatalf("shop-b = %+v %v", o, err)
	}
	got.Enabled = false
	got, err = st.SetCafeAlertSettings(ctx, got, t0.Add(2*time.Hour))
	if err != nil || got.Enabled || !got.EnabledAt.IsZero() || got.RefundMinUZS != 80000 {
		t.Fatalf("off = %+v %v", got, err)
	}
	got.Enabled = true
	got, err = st.SetCafeAlertSettings(ctx, got, t0.Add(3*time.Hour))
	if err != nil || !got.EnabledAt.Equal(t0.Add(3*time.Hour)) {
		t.Fatalf("on again = %+v %v", got, err)
	}
	// a stored key missing from the JSON keeps its default
	if _, err := st.pool.Exec(ctx, `UPDATE cafe_alert_settings SET config = '{"refund_min_uzs":1000}' WHERE shop_id = 'default'`); err != nil {
		t.Fatal(err)
	}
	if got, err = st.GetCafeAlertSettings(ctx); err != nil || got.RefundMinUZS != 1000 || got.DiscountMinUZS != models.DefaultAlertDiscountMinUZS {
		t.Fatalf("partial json = %+v %v", got, err)
	}
}

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresCafeAlertClaims(t *testing.T) {
	st, ctx := pgAlertStore(t)
	now := time.Now().UTC()
	got, err := st.ClaimCafeAlerts(ctx, []string{"refund:a", "call:b"}, now)
	if err != nil || len(got) != 2 {
		t.Fatalf("claim = %v %v", got, err)
	}
	got, err = st.ClaimCafeAlerts(ctx, []string{"refund:a", "cod:c"}, now)
	if err != nil || strings.Join(got, ",") != "cod:c" {
		t.Fatalf("second claim = %v %v", got, err)
	}
	// per shop
	if got, err = st.ClaimCafeAlerts(WithShop(ctx, "shop-b"), []string{"refund:a"}, now); err != nil || len(got) != 1 {
		t.Fatalf("shop-b claim = %v %v", got, err)
	}
	sent, err := st.CafeAlertsSent(ctx, []string{"refund:a", "x", "cod:c"})
	if err != nil || len(sent) != 2 || !sent["refund:a"] || !sent["cod:c"] {
		t.Fatalf("sent = %v %v", sent, err)
	}
	if err := st.PruneCafeAlerts(ctx, now.Add(time.Second)); err != nil {
		t.Fatal(err)
	}
	if sent, err = st.CafeAlertsSent(ctx, []string{"refund:a"}); err != nil || len(sent) != 0 {
		t.Fatalf("after prune = %v %v", sent, err)
	}
}

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresCafeAlertFacts(t *testing.T) {
	st, ctx := pgAlertStore(t)
	now := time.Now().UTC().Truncate(time.Second)
	ago := func(m int) time.Time { return now.Add(-time.Duration(m) * time.Minute) }
	push(t, st, ctx, "k1",
		ev("f1", "cafe_features", `{"business_type":"cafe","kds":true}`),
		ev("p1", "product_upsert", dishUpsert),
		// o1: printed, fully refunded by r1 (85 000) -> kitchen sent + cancelled
		ev("s1", "sale", alertSale("o1", "sh1", "Aziz", 11, 85000, 0, 85000, "", ago(40), alertOrder("o1", 12, "dine_in", "printed", ago(40), ""))),
		ev("s2", "sale", alertSale("r1", "sh1", "Aziz", 12, -85000, 0, -85000, "o1", ago(10), "")),
		// o2: no kitchen ticket (drinks), partly refunded 5 000
		ev("s3", "sale", alertSale("o2", "sh1", "Aziz", 13, 20000, 0, 20000, "", ago(40), alertOrder("o2", 13, "takeaway", "skipped", ago(40), ""))),
		ev("s4", "sale", alertSale("r2", "sh1", "Aziz", 14, -5000, 0, -5000, "o2", ago(9), "")),
		// o3: ticket print pending, but the kitchen screen made it -> kitchen sent
		ev("s5", "sale", alertSale("o3", "sh1", "Aziz", 15, 10000, 0, 10000, "", ago(40), alertOrder("o3", 14, "dine_in", "pending", ago(40), ""))),
		ev("s6", "sale", alertSale("r3", "sh1", "Aziz", 16, -10000, 0, -10000, "o3", ago(8), "")),
		ev("pt3", "cafe_prep_time", `{"ticket_id":"tk3","order_ref":"o-o3","sale_id":"o3","order_no":14,"order_type":"dine_in","station":"Gril","items":1,`+
			`"sent_at":"`+ago(40).Format(time.RFC3339)+`","ready_at":"`+ago(5).Format(time.RFC3339)+`","prep_sec":2100,"late_after_sec":900}`),
		// unlinked refund in another shift by another cashier; an old refund before since
		ev("s7", "sale", alertSale("r4", "sh2", "Bekzod", 3, -7000, 0, -7000, "", ago(7), "")),
		ev("s8", "sale", alertSale("r0", "sh0", "Aziz", 1, -99000, 0, -99000, "", ago(180), "")),
		// discounts: d1 60 000 (20 000 bonus), d2 10 000
		ev("s9", "sale", alertSale("d1", "sh1", "Aziz", 17, 200000, 60000, 140000, "", ago(20), "")),
		ev("s10", "sale", alertSale("d2", "sh1", "Aziz", 18, 50000, 10000, 40000, "", ago(20), "")),
		ev("l1", "loyalty_entry", `{"id":"le1","phone":"+998 90 123 45 67","delta":-20000,"sale_id":"d1","kind":"spend","created_at":"`+ago(20).Format(time.RFC3339)+`"}`),
		// prep tickets: pk1 late (2000 > 2*900), pk2 not, pk3 no threshold, pk4 before since
		ev("pt1", "cafe_prep_time", `{"ticket_id":"pk1","order_ref":"x","sale_id":"","order_no":21,"order_type":"dine_in","station":"Gril","items":2,`+
			`"sent_at":"`+ago(40).Format(time.RFC3339)+`","ready_at":"`+ago(6).Format(time.RFC3339)+`","prep_sec":2000,"late_after_sec":900}`),
		ev("pt2", "cafe_prep_time", `{"ticket_id":"pk2","order_ref":"x","sale_id":"","order_no":22,"order_type":"dine_in","station":"","items":2,`+
			`"sent_at":"`+ago(40).Format(time.RFC3339)+`","ready_at":"`+ago(6).Format(time.RFC3339)+`","prep_sec":1700,"late_after_sec":900}`),
		ev("pt4", "cafe_prep_time", `{"ticket_id":"pk4","order_ref":"x","sale_id":"","order_no":24,"order_type":"dine_in","station":"","items":2,`+
			`"sent_at":"`+ago(300).Format(time.RFC3339)+`","ready_at":"`+ago(200).Format(time.RFC3339)+`","prep_sec":5000,"late_after_sec":900}`),
		// deliveries
		ev("s11", "sale", alertSale("dl1", "sh1", "Aziz", 19, 120000, 0, 120000, "", ago(200), alertOrder("dl1", 30, "delivery", "printed", ago(200), "cod"))),
		ev("s12", "sale", alertSale("dl2", "sh1", "Aziz", 20, 50000, 0, 50000, "", ago(60), alertOrder("dl2", 31, "delivery", "printed", ago(60), "cod"))),
		ev("s13", "sale", alertSale("dl3", "sh1", "Aziz", 21, 50000, 0, 50000, "", ago(200), alertOrder("dl3", 32, "delivery", "printed", ago(200), "paid"))),
		ev("s14", "sale", alertSale("dl4", "sh1", "Aziz", 22, 50000, 0, 50000, "", ago(200), alertOrder("dl4", 33, "delivery", "printed", ago(200), "cod"))),
	)
	// a refund in another shop never shows
	push(t, st, WithShop(ctx, "shop-b"), "k9",
		ev("b1", "sale", alertSale("rb", "shb", "X", 1, -70000, 0, -70000, "", ago(5), "")))
	// pk3: no late threshold (inserted directly: the event requires late_after_sec >= 0 only)
	if _, err := st.pool.Exec(ctx, `INSERT INTO cafe_prep_times (shop_id, id, ready_at, prep_sec, late_after_sec) VALUES ('default', 'pk3', $1, 9000, 0)`, ago(6)); err != nil {
		t.Fatal(err)
	}
	// delivery statuses straight in the table (the merge rule is tested elsewhere)
	if _, err := st.pool.Exec(ctx, `UPDATE cafe_orders SET delivery_status = 'on_way', delivery_courier = 'Ali', delivery_status_at = $1
		WHERE shop_id = 'default' AND sale_id IN ('dl1', 'dl3')`, ago(150)); err != nil {
		t.Fatal(err)
	}
	if _, err := st.pool.Exec(ctx, `UPDATE cafe_orders SET delivery_status = 'on_way', delivery_courier = 'Vali', delivery_status_at = $1
		WHERE shop_id = 'default' AND sale_id = 'dl2'`, ago(30)); err != nil {
		t.Fatal(err)
	}
	if _, err := st.pool.Exec(ctx, `UPDATE cafe_orders SET delivery_status = 'delivered', delivery_status_at = $1
		WHERE shop_id = 'default' AND sale_id = 'dl4'`, ago(150)); err != nil {
		t.Fatal(err)
	}
	if _, err := st.pool.Exec(ctx, `INSERT INTO qr_calls (id, shop_id, table_ref, table_label, kind, created_at, acked_at) VALUES
		('c1', 'default', 'r', 'Stol 5', 'waiter', $1, NULL), ('c2', 'default', 'r', 'Stol 6', 'bill', $1, $3),
		('c3', 'default', 'r', 'Stol 7', 'waiter', $2, NULL), ('c4', 'default', 'r', 'Stol 8', 'waiter', $4, NULL),
		('c5', 'shop-b', 'r', 'Stol 1', 'waiter', $1, NULL)`, ago(7), ago(2), ago(6), ago(120)); err != nil {
		t.Fatal(err)
	}

	f, err := st.CafeAlertFacts(ctx, models.CafeAlertQuery{
		Since: ago(60), Refunds: true, Shifts: true, LateFactor: 2,
		Calls: true, CallsSince: ago(60), CallsBefore: ago(5),
		COD: true, CODSince: ago(24 * 60), CODBefore: ago(120),
		DiscountMinUZS: 50000,
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(f.Refunds) != 4 {
		t.Fatalf("refunds = %+v", f.Refunds)
	}
	r1, r2, r3, r4 := f.Refunds[0], f.Refunds[1], f.Refunds[2], f.Refunds[3]
	if r1.SaleID != "r1" || !r1.HasOrder || r1.OrderNo != 12 || !r1.KitchenSent || r1.AmountUZS != 85000 || !r1.Cancelled() ||
		r1.Cashier != "Aziz" || r1.ShiftID != "sh1" || r1.ReceiptNo != 12 || r1.TableLabel != "Stol 4" || !r1.CreatedAt.Equal(ago(10)) {
		t.Fatalf("r1 = %+v", r1)
	}
	if r2.SaleID != "r2" || r2.KitchenSent || r2.Cancelled() || r2.OrderNo != 13 || r2.AmountUZS != 5000 || r2.RefundedUZS != 5000 {
		t.Fatalf("r2 = %+v", r2)
	}
	if r3.SaleID != "r3" || !r3.KitchenSent {
		t.Fatalf("r3 = %+v", r3)
	}
	if r4.SaleID != "r4" || r4.HasOrder || r4.KitchenSent || r4.Cashier != "Bekzod" {
		t.Fatalf("r4 = %+v", r4)
	}
	if len(f.Shifts) != 2 || f.Shifts[0].ShiftID != "sh1" || f.Shifts[0].Refunds != 3 || f.Shifts[0].Sales != 9 ||
		f.Shifts[0].RefundsUZS != 100000 || f.Shifts[1].ShiftID != "sh2" || f.Shifts[1].Refunds != 1 {
		t.Fatalf("shifts = %+v", f.Shifts)
	}
	var late []string
	for _, l := range f.Late {
		late = append(late, l.ID)
	}
	if strings.Join(late, ",") != "pk1,tk3" || f.Late[0].OrderNo != 21 || f.Late[0].Station != "Gril" || f.Late[0].PrepSec != 2000 {
		t.Fatalf("late = %+v", f.Late)
	}
	if len(f.Calls) != 1 || f.Calls[0].ID != "c1" || f.Calls[0].TableLabel != "Stol 5" || f.Calls[0].Kind != "waiter" {
		t.Fatalf("calls = %+v", f.Calls)
	}
	if len(f.COD) != 1 || f.COD[0].OrderNo != 30 || f.COD[0].Courier != "Ali" || f.COD[0].TotalUZS != 120000 || !f.COD[0].Since.Equal(ago(150)) {
		t.Fatalf("cod = %+v", f.COD)
	}
	if len(f.Discounts) != 1 || f.Discounts[0].SaleID != "d1" || f.Discounts[0].DiscountUZS != 60000 || f.Discounts[0].BonusUZS != 20000 ||
		f.Discounts[0].SubtotalUZS != 200000 || f.Discounts[0].ReceiptNo != 17 {
		t.Fatalf("discounts = %+v", f.Discounts)
	}

	// switches off: nothing queried
	empty, err := st.CafeAlertFacts(ctx, models.CafeAlertQuery{Since: ago(60)})
	if err != nil || len(empty.Refunds)+len(empty.Shifts)+len(empty.Late)+len(empty.Calls)+len(empty.COD)+len(empty.Discounts) != 0 {
		t.Fatalf("empty = %+v %v", empty, err)
	}
	// shop-b sees its own refund only
	b, err := st.CafeAlertFacts(WithShop(ctx, "shop-b"), models.CafeAlertQuery{Since: ago(60), Refunds: true, Calls: true, CallsSince: ago(60), CallsBefore: ago(5)})
	if err != nil || len(b.Refunds) != 1 || b.Refunds[0].SaleID != "rb" || len(b.Calls) != 1 || b.Calls[0].ID != "c5" {
		t.Fatalf("shop-b = %+v %v", b, err)
	}
}
