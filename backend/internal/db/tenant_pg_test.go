package db

import (
	"context"
	"encoding/json"
	"fmt"
	"sort"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// tenantTestStore is pgTestStore plus a clean slate for the structured tenant tables.
func tenantTestStore(t *testing.T) (*Store, context.Context) {
	t.Helper()
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE customers, customer_debt_txs, suppliers, supplier_txs`); err != nil {
		t.Fatal(err)
	}
	return st, ctx
}

func custEv(id, txID, typ string, amount int64, extra string) models.OutboxEvent {
	return ev(id, "customer_debt_tx", fmt.Sprintf(`{"id":%q,"tx_type":%q,"amount_uzs":%d,"payment_method":"cash","created_at":"2026-12-01T10:00:00Z"%s}`, txID, typ, amount, extra))
}

func balance(t *testing.T, st *Store, ctx context.Context, table, shop, id string) int64 {
	t.Helper()
	var b int64
	if err := st.pool.QueryRow(ctx, `SELECT balance_uzs FROM `+table+` WHERE shop_id = $1 AND id = $2`, shop, id).Scan(&b); err != nil {
		t.Fatalf("balance %s/%s: %v", table, id, err)
	}
	return b
}

func count(t *testing.T, st *Store, ctx context.Context, q string, args ...any) int {
	t.Helper()
	var n int
	if err := st.pool.QueryRow(ctx, q, args...).Scan(&n); err != nil {
		t.Fatal(err)
	}
	return n
}

func TestPostgresCustomerAndSupplierLedgerProjection(t *testing.T) {
	st, ctx := tenantTestStore(t)
	shop := "ledger-shop"
	sctx := WithShop(ctx, shop)

	// Out of order: the payment (second in time) arrives first, from another kassa that knows the customer
	// only by phone and under a different customer id. No clamp: the balance goes negative until the debt lands.
	eff, err := st.ProcessSyncBatch(sctx, "kassa-b", []models.OutboxEvent{
		custEv("e-pay", "tx-pay", "payment", 30, `,"customer_id":"b-local","customer_name":"Aziz","customer_phone":"+998901112233","kassa_no":2`),
	})
	if err != nil || len(eff.AcceptedIDs) != 1 {
		t.Fatalf("push: %v %+v", err, eff)
	}
	// First kassa: same phone, own customer id; plus a name-only customer.
	eff, err = st.ProcessSyncBatch(sctx, "kassa-a", []models.OutboxEvent{
		custEv("e-debt", "tx-debt", "debt", 100, `,"customer_id":"a-local","customer_name":"Aziz","customer_phone":"+998901112233","sale_id":"sale-1","receipt_number":7,"kassa_no":1`),
		custEv("e-name", "tx-name", "debt", 50, `,"customer_id":"n1","customer_name":"Bobur"`),
		custEv("e-name2", "tx-name2", "payment", 20, `,"customer_id":"n2","customer_name":"bobur"`),
		custEv("e-bad", "tx-bad", "refund", 5, ``),
		custEv("e-zero", "tx-zero", "debt", 0, ``),
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.AcceptedIDs) != 5 || len(eff.RejectedIDs) != 0 {
		t.Fatalf("accepted=%v rejected=%v", eff.AcceptedIDs, eff.RejectedIDs)
	}
	if n := count(t, st, ctx, `SELECT COUNT(*) FROM customers WHERE shop_id = $1`, shop); n != 2 {
		t.Fatalf("customers by phone/name must merge: got %d", n)
	}
	var aziz string
	if err := st.pool.QueryRow(ctx, `SELECT id FROM customers WHERE shop_id = $1 AND phone <> ''`, shop).Scan(&aziz); err != nil {
		t.Fatal(err)
	}
	if aziz != "b-local" { // the first event created the row under its own id
		t.Fatalf("aziz id %q", aziz)
	}
	if b := balance(t, st, ctx, "customers", shop, aziz); b != 70 {
		t.Fatalf("aziz balance %d, want 70", b)
	}
	if b := balance(t, st, ctx, "customers", shop, "n1"); b != 30 {
		t.Fatalf("bobur balance %d, want 30", b)
	}
	var sale string
	var rcpt int64
	var kassa int
	if err := st.pool.QueryRow(ctx, `SELECT sale_id, receipt_number, kassa_no FROM customer_debt_txs WHERE shop_id = $1 AND id = 'tx-debt'`, shop).Scan(&sale, &rcpt, &kassa); err != nil || sale != "sale-1" || rcpt != 7 || kassa != 1 {
		t.Fatalf("tx fields: %v %q %d %d", err, sale, rcpt, kassa)
	}

	// Replays: same event id, and the same ledger line under a NEW event id: balances must not move, and
	// the second shape must not enter the pull log again.
	logBefore := count(t, st, ctx, `SELECT COUNT(*) FROM sync_log WHERE shop_id = $1`, shop)
	for _, e := range []models.OutboxEvent{
		custEv("e-debt", "tx-debt", "debt", 100, `,"customer_id":"a-local","customer_phone":"+998901112233"`),
		custEv("e-debt-again", "tx-debt", "debt", 100, `,"customer_id":"a-local","customer_phone":"+998901112233"`),
	} {
		eff, err := st.ProcessSyncBatch(sctx, "kassa-a", []models.OutboxEvent{e})
		if err != nil || len(eff.AcceptedIDs) != 1 {
			t.Fatalf("replay: %v %+v", err, eff)
		}
	}
	if b := balance(t, st, ctx, "customers", shop, aziz); b != 70 {
		t.Fatalf("balance moved on replay: %d", b)
	}
	if n := count(t, st, ctx, `SELECT COUNT(*) FROM sync_log WHERE shop_id = $1`, shop); n != logBefore {
		t.Fatalf("replay grew the pull log: %d -> %d", logBefore, n)
	}
	if n := count(t, st, ctx, `SELECT COUNT(*) FROM customer_debt_txs WHERE shop_id = $1`, shop); n != 4 {
		t.Fatalf("ledger lines: %d", n)
	}

	// Overpayment is kept exactly (no clamp).
	if _, err := st.ProcessSyncBatch(sctx, "kassa-a", []models.OutboxEvent{custEv("e-over", "tx-over", "payment", 500, `,"customer_id":"n1"`)}); err != nil {
		t.Fatal(err)
	}
	if b := balance(t, st, ctx, "customers", shop, "n1"); b != -470 {
		t.Fatalf("unclamped balance %d, want -470", b)
	}

	// Another shop with the same ids is independent.
	if _, err := st.ProcessSyncBatch(WithShop(ctx, "ledger-other"), "k", []models.OutboxEvent{custEv("e-debt", "tx-debt", "debt", 9, `,"customer_id":"a-local","customer_name":"Aziz"`)}); err != nil {
		t.Fatal(err)
	}
	if b := balance(t, st, ctx, "customers", "ledger-other", "a-local"); b != 9 {
		t.Fatalf("other shop balance %d", b)
	}

	// Suppliers: delta_uzs wins (a fully paid line is delta 0); without it the type decides.
	_, err = st.ProcessSyncBatch(sctx, "kassa-a", []models.OutboxEvent{
		ev("s1", "supplier_tx", `{"id":"st1","supplier_id":"sup1","supplier_name":"Coca","supplier_phone":"+998711234567","tx_type":"intake","amount_uzs":1000,"delta_uzs":400,"created_at":"2026-12-01T10:00:00Z"}`),
		ev("s2", "supplier_tx", `{"id":"st2","supplier_id":"sup1","supplier_name":"Coca","tx_type":"intake","amount_uzs":500,"delta_uzs":0,"created_at":"2026-12-01T11:00:00Z"}`),
		ev("s3", "supplier_tx", `{"id":"st3","supplier_id":"sup-x","supplier_name":"Coca","supplier_phone":"+998711234567","tx_type":"payment","amount_uzs":900,"created_at":"2026-12-01T12:00:00Z"}`),
		ev("s4", "supplier_tx", `{"id":"st4","supplier_id":"sup1","supplier_name":"Coca","tx_type":"debt","amount_uzs":"oops"}`), // accepted, not projected
	})
	if err != nil {
		t.Fatal(err)
	}
	if n := count(t, st, ctx, `SELECT COUNT(*) FROM suppliers WHERE shop_id = $1`, shop); n != 1 {
		t.Fatalf("suppliers must merge by phone: %d", n)
	}
	if b := balance(t, st, ctx, "suppliers", shop, "sup1"); b != 400-900 {
		t.Fatalf("supplier balance %d, want -500 (advance)", b)
	}

	// An intake from a sender that did not emit supplier_tx books its unpaid part, once.
	intake := ev("i1", "stock_intake", `{"id":"in1","supplier_id":"sup1","supplier_name":"Coca","product_id":"p","product_name":"Cola","total_base_qty":10,"unit_cost":100,"total_cost":1000,"paid_uzs":200,"debt_uzs":800,"created_by":"x","created_at":"2026-12-02T00:00:00Z"}`)
	if _, err := st.ProcessSyncBatch(sctx, "phone", []models.OutboxEvent{intake}); err != nil {
		t.Fatal(err)
	}
	intake.ID = "i1-again"
	if _, err := st.ProcessSyncBatch(sctx, "phone", []models.OutboxEvent{intake}); err != nil {
		t.Fatal(err)
	}
	if b := balance(t, st, ctx, "suppliers", shop, "sup1"); b != 300 {
		t.Fatalf("supplier balance after intake %d, want 300", b)
	}
	// ... but not when the sender emits the ledger line itself.
	emitted := ev("i2", "stock_intake", `{"id":"in2","supplier_id":"sup1","supplier_name":"Coca","product_id":"p","product_name":"Cola","total_base_qty":10,"unit_cost":100,"total_cost":1000,"paid_uzs":0,"debt_uzs":1000,"created_by":"x","created_at":"2026-12-02T00:00:00Z","supplier_tx_emitted":true}`)
	if _, err := st.ProcessSyncBatch(sctx, "kassa-a", []models.OutboxEvent{emitted}); err != nil {
		t.Fatal(err)
	}
	if b := balance(t, st, ctx, "suppliers", shop, "sup1"); b != 300 {
		t.Fatalf("emitted intake must not book twice: %d", b)
	}
}

func TestPostgresBackfillRebuildsLedgersFromSyncLog(t *testing.T) {
	st, ctx := tenantTestStore(t)
	shop := "backfill-shop"
	sctx := WithShop(ctx, shop)
	if _, err := st.ProcessSyncBatch(sctx, "k1", []models.OutboxEvent{
		custEv("c1", "t1", "debt", 100, `,"customer_id":"x1","customer_name":"Ali","customer_phone":"+998900000001"`),
		custEv("c2", "t2", "payment", 40, `,"customer_id":"x2","customer_name":"Ali","customer_phone":"+998900000001"`),
		ev("s1", "supplier_tx", `{"id":"u1","supplier_id":"y1","supplier_name":"S","tx_type":"debt","amount_uzs":70,"created_at":"2026-12-01T00:00:00Z"}`),
	}); err != nil {
		t.Fatal(err)
	}
	// Simulate a database from before migration 007: no structured rows, no marker.
	for _, q := range []string{
		`DELETE FROM customers WHERE shop_id = $1`, `DELETE FROM customer_debt_txs WHERE shop_id = $1`,
		`DELETE FROM suppliers WHERE shop_id = $1`, `DELETE FROM supplier_txs WHERE shop_id = $1`,
	} {
		if _, err := st.pool.Exec(ctx, q, shop); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := st.pool.Exec(ctx, `DELETE FROM tenant_state_backfill`); err != nil {
		t.Fatal(err)
	}
	for i := 0; i < 2; i++ { // second run: marker set, must be a no-op
		if err := st.BackfillTenantState(ctx); err != nil {
			t.Fatal(err)
		}
	}
	if b := balance(t, st, ctx, "customers", shop, "x1"); b != 60 {
		t.Fatalf("backfilled customer balance %d, want 60", b)
	}
	if b := balance(t, st, ctx, "suppliers", shop, "y1"); b != 70 {
		t.Fatalf("backfilled supplier balance %d, want 70", b)
	}
	if n := count(t, st, ctx, `SELECT COUNT(*) FROM customer_debt_txs WHERE shop_id = $1`, shop); n != 2 {
		t.Fatalf("ledger lines %d", n)
	}
}

func TestPostgresSnapshotPaginationAndKassaFilter(t *testing.T) {
	st, ctx := tenantTestStore(t)
	shop := "snap-shop"
	sctx := WithShop(ctx, shop)

	var evs []models.OutboxEvent
	for i := 0; i < 7; i++ {
		k := 1 + i%2
		evs = append(evs, ev(fmt.Sprintf("se%d", i), "sale", fmt.Sprintf(
			`{"id":"sale-%02d","receipt_number":%d,"shift_id":"sh-%d","total_uzs":%d,"is_refund":%v,"kassa_no":%d,"created_at":"2026-12-01T10:00:00Z","items":[{"id":"it-%02d","product_id":"p1","barcode":"1","base_qty":2,"unit_price":10}]}`,
			i, i, k, 100+i, i == 6, k, i)))
	}
	// A sale without kassa_no falls back to the pushing device's kassa (registered via TouchDevice).
	if err := st.TouchDevice(sctx, models.Device{DeviceID: "kassa-3", KassaNo: 3}); err != nil {
		t.Fatal(err)
	}
	evs = append(evs, ev("se-legacy", "sale", `{"id":"sale-legacy","receipt_number":1,"shift_id":"sh-3","total_uzs":5,"created_at":"2026-12-01T10:00:00Z","items":[]}`))
	evs = append(evs,
		ev("sh1", "shift_close", `{"id":"sh-1","shift_number":1,"cashier_name":"A","opened_at":"x","closed_at":"y","status":"closed","net_profit":9}`),
		ev("sh2", "shift_close", `{"id":"sh-2","shift_number":2,"cashier_name":"B","opened_at":"x","status":"closed"}`),
		ev("sh3", "shift_close", `{"id":"sh-3","shift_number":1,"cashier_name":"C","opened_at":"x","status":"closed"}`),
		ev("sh9", "shift_close", `{"id":"sh-9","shift_number":9,"cashier_name":"D","opened_at":"x","status":"closed","kassa_no":9}`),
	)
	if eff, err := st.ProcessSyncBatch(sctx, "kassa-x", evs[:7]); err != nil || len(eff.RejectedIDs) != 0 {
		t.Fatalf("%v %+v", err, eff)
	}
	if eff, err := st.ProcessSyncBatch(sctx, "kassa-3", evs[7:]); err != nil || len(eff.RejectedIDs) != 0 {
		t.Fatalf("%v %+v", err, eff)
	}

	collect := func(section string, kassa, limit int) (ids []string, pages int) {
		cursor := ""
		for {
			page, err := st.Snapshot(sctx, section, kassa, cursor, limit)
			if err != nil {
				t.Fatalf("%s: %v", section, err)
			}
			pages++
			if len(page.Items) > limit {
				t.Fatalf("page larger than limit")
			}
			for _, raw := range page.Items {
				var m map[string]any
				if err := json.Unmarshal(raw, &m); err != nil {
					t.Fatal(err)
				}
				ids = append(ids, fmt.Sprint(m["id"]))
			}
			if !page.More {
				if page.NextCursor != "" {
					t.Fatalf("last page has a cursor")
				}
				return
			}
			if page.NextCursor == "" || page.NextCursor == cursor {
				t.Fatalf("cursor does not advance")
			}
			cursor = page.NextCursor
		}
	}

	ids, pages := collect(SectionSales, 1, 2)
	want := []string{"sale-00", "sale-02", "sale-04", "sale-06"}
	if fmt.Sprint(ids) != fmt.Sprint(want) || pages != 2 {
		t.Fatalf("kassa 1 sales %v pages %d", ids, pages)
	}
	ids, _ = collect(SectionSales, 2, 500)
	if fmt.Sprint(ids) != "[sale-01 sale-03 sale-05]" {
		t.Fatalf("kassa 2 sales %v", ids)
	}
	ids, _ = collect(SectionSales, 3, 500)
	if fmt.Sprint(ids) != "[sale-legacy]" {
		t.Fatalf("device-derived kassa 3 sales %v", ids)
	}
	if ids, _ = collect(SectionSales, 4, 10); len(ids) != 0 {
		t.Fatalf("kassa 4: %v", ids)
	}

	// Sale payload shape (what the desktop parsers expect), items nested.
	page, err := st.Snapshot(sctx, SectionSales, 1, "", 1)
	if err != nil {
		t.Fatal(err)
	}
	var sale models.SaleRecord
	if err := json.Unmarshal(page.Items[0], &sale); err != nil || sale.ID != "sale-00" || sale.KassaNo != 1 || len(sale.Items) != 1 || sale.Items[0].BaseQty != 2 || sale.Items[0].SaleID != "sale-00" {
		t.Fatalf("sale shape: %v %+v", err, sale)
	}

	// Shifts: kassa from the sales of the shift, else the pushing device, else the payload.
	ids, _ = collect(SectionShifts, 1, 1)
	if fmt.Sprint(ids) != "[sh-1]" {
		t.Fatalf("kassa 1 shifts %v", ids)
	}
	ids, _ = collect(SectionShifts, 2, 1)
	if fmt.Sprint(ids) != "[sh-2]" {
		t.Fatalf("kassa 2 shifts %v", ids)
	}
	ids, _ = collect(SectionShifts, 3, 1)
	if fmt.Sprint(ids) != "[sh-3 sh-9]" && fmt.Sprint(ids) != "[sh-3]" {
		t.Fatalf("kassa 3 shifts %v", ids)
	}
	if ids, _ = collect(SectionShifts, 9, 5); fmt.Sprint(ids) != "[sh-9]" {
		t.Fatalf("payload kassa 9 shifts %v", ids)
	}

	// Customers: parties first, then ledger lines, across pages of 2.
	if _, err := st.ProcessSyncBatch(sctx, "kassa-x", []models.OutboxEvent{
		custEv("c1", "t1", "debt", 100, `,"customer_id":"c-a","customer_name":"Ali"`),
		custEv("c2", "t2", "debt", 10, `,"customer_id":"c-b","customer_name":"Vali"`),
		custEv("c3", "t3", "payment", 5, `,"customer_id":"c-a"`),
		ev("pu", "product_upsert", `{"id":"p1","name":"Cola","barcode":"1","pack_qty":6,"sale_price":10,"is_active":true,"created_at":"x","updated_at":"x"}`),
	}); err != nil {
		t.Fatal(err)
	}
	var kinds []string
	cursor := ""
	for {
		pg, err := st.Snapshot(sctx, SectionCustomers, 0, cursor, 2)
		if err != nil {
			t.Fatal(err)
		}
		for _, raw := range pg.Items {
			var m map[string]any
			_ = json.Unmarshal(raw, &m)
			kinds = append(kinds, fmt.Sprint(m["record"]))
			if m["record"] == "customer" && m["id"] == "c-a" && m["debt_uzs"].(float64) != 95 {
				t.Fatalf("customer c-a debt %v", m["debt_uzs"])
			}
		}
		if !pg.More {
			break
		}
		cursor = pg.NextCursor
	}
	if !sort.StringsAreSorted(kinds) || len(kinds) != 5 || kinds[0] != "customer" || kinds[4] != "customer_debt_tx" {
		t.Fatalf("customers stream %v", kinds)
	}
	if pg, err := st.Snapshot(sctx, SectionProducts, 0, "", 10); err != nil || len(pg.Items) != 1 {
		t.Fatalf("products: %v %+v", err, pg)
	}
	if _, err := st.Snapshot(sctx, SectionSales, 1, "%%%", 10); err != ErrInvalidCursor {
		t.Fatalf("bad cursor: %v", err)
	}
	if _, err := st.Snapshot(sctx, "nope", 1, "", 10); err != ErrInvalidSection {
		t.Fatalf("bad section: %v", err)
	}
	// Tenant isolation.
	if pg, err := st.Snapshot(WithShop(ctx, "someone-else"), SectionSales, 1, "", 10); err != nil || len(pg.Items) != 0 {
		t.Fatalf("leak: %v %+v", err, pg)
	}
}
