package db

import (
	"context"
	"encoding/json"
	"os"
	"sync"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database (see pgTestStore).

func pgTestURL(t *testing.T) string {
	t.Helper()
	u := os.Getenv("BARIBR_TEST_DATABASE_URL")
	if u == "" {
		t.Skip("BARIBR_TEST_DATABASE_URL not set")
	}
	return u
}

func TestPostgresProductUpsertLastWriterWins(t *testing.T) {
	st, ctx := pgTestStore(t)
	a := WithShop(ctx, "shop-lww")
	price := func() int64 {
		var p int64
		if err := st.pool.QueryRow(ctx, `SELECT sale_price FROM products WHERE shop_id='shop-lww' AND id='p1'`).Scan(&p); err != nil {
			t.Fatal(err)
		}
		return p
	}
	up := func(id string, price int, ts string) models.OutboxEvent {
		return ev(id, "product_upsert", `{"id":"p1","name":"Cola","barcode":"111","pack_qty":1,"sale_price":`+itoa(price)+`,"is_active":true,"created_at":"2026-12-20T00:00:00Z","updated_at":"`+ts+`"}`)
	}
	push(t, st, a, "k1", up("u1", 9000, "2026-12-20T11:00:00Z"))
	// kassa 2 was offline: its older edit (10:00) arrives after the newer one (11:00) and must lose
	push(t, st, a, "k2", up("u2", 8000, "2026-12-20T10:00:00Z"))
	if got := price(); got != 9000 {
		t.Fatalf("stale edit overwrote the newer price: %d", got)
	}
	var n int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM sync_log WHERE shop_id='shop-lww' AND event_id='u2'`).Scan(&n); err != nil || n != 0 {
		t.Fatalf("a lost edit must not be relayed to other kassas: n=%d err=%v", n, err)
	}
	// a sale moves stock but is not an edit of the master data: it must not make a later-arriving older edit lose
	push(t, st, a, "k1", ev("s1", "sale", `{"id":"sale1","created_at":"2026-12-20T13:00:00Z","items":[{"id":"i1","product_id":"p1","barcode":"111","base_qty":1}]}`))
	push(t, st, a, "k2", up("u3", 9700, "2026-12-20T12:00:00Z"))
	if got := price(); got != 9700 {
		t.Fatalf("a sale blocked a newer-than-stored edit: %d", got)
	}
}

func TestPostgresPendingStockMovesAppliedWhenProductArrives(t *testing.T) {
	st, ctx := pgTestStore(t)
	a := WithShop(ctx, "shop-pend")
	push(t, st, a, "k1",
		// the product is still unknown to the server: sale -3, intake +10, writeoff -1, audit +2 (by barcode)
		ev("s1", "sale", `{"id":"sale1","created_at":"2026-12-20T09:00:00Z","items":[{"id":"i1","product_id":"p9","barcode":"999","base_qty":3}]}`),
		ev("in1", "stock_intake", `{"id":"in1","product_id":"p9","barcode":"999","total_base_qty":10,"created_at":"2026-12-20T09:05:00Z"}`),
		ev("w1", "writeoff", `{"id":"w1","product_id":"p9","barcode":"999","qty_base":1,"created_at":"2026-12-20T09:06:00Z"}`),
		ev("au1", "inventory_audit", `{"id":"au1","created_at":"2026-12-20T09:07:00Z","items":[{"product_id":"p9","barcode":"999","expected_qty":5,"counted_qty":7}]}`),
	)
	var n int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM pending_stock_moves WHERE shop_id='shop-pend'`).Scan(&n); err != nil || n != 4 {
		t.Fatalf("parked moves: %d %v", n, err)
	}
	push(t, st, a, "k2", ev("p9", "product_upsert", `{"id":"p9","name":"Fanta","barcode":"999","pack_qty":1,"sale_price":5000,"is_active":true,"created_at":"x","updated_at":"x"}`))
	var stock int64
	if err := st.pool.QueryRow(ctx, `SELECT stock_qty FROM products WHERE shop_id='shop-pend' AND id='p9'`).Scan(&stock); err != nil || stock != -3+10-1+2 {
		t.Fatalf("stock after reconcile: %d %v", stock, err)
	}
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM pending_stock_moves WHERE shop_id='shop-pend'`).Scan(&n); err != nil || n != 0 {
		t.Fatalf("parked moves left behind: %d %v", n, err)
	}
	// applied once only: the same product edited again changes nothing
	push(t, st, a, "k2", ev("p9b", "product_upsert", `{"id":"p9","name":"Fanta 2","barcode":"999","pack_qty":1,"sale_price":5000,"is_active":true,"created_at":"x","updated_at":"y"}`))
	if err := st.pool.QueryRow(ctx, `SELECT stock_qty FROM products WHERE shop_id='shop-pend' AND id='p9'`).Scan(&stock); err != nil || stock != 8 {
		t.Fatalf("stock changed on a second upsert: %d %v", stock, err)
	}
}

func TestPostgresHandoverAcceptBeforeCloseIsKept(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE staff, cash_ops`); err != nil {
		t.Fatal(err)
	}
	a := WithShop(ctx, "shop-ho")
	// the accepting kassa pushes first
	push(t, st, a, "k2", ev("h1", "handover_accept", `{"shift_id":"shx","received_cash":3450000,"accepted_by":"baxrom","accepted_at":"2026-12-20T11:00:00Z","source":"desktop"}`))
	// then the closing kassa
	push(t, st, a, "k1", ev("c1", "shift_close", shiftJSON("shx", 1, "closed", `"handover_status":"pending","handover_cash":null`)))
	var hs, by string
	var cash int64
	if err := st.pool.QueryRow(ctx, `SELECT handover_status, handover_by, COALESCE(handover_cash, 0) FROM shifts WHERE shop_id='shop-ho' AND id='shx'`).Scan(&hs, &by, &cash); err != nil {
		t.Fatal(err)
	}
	if hs != "accepted" || by != "baxrom" || cash != 3450000 {
		t.Fatalf("stashed accept not applied: %s %s %d", hs, by, cash)
	}
	var n int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM pending_handover_accepts WHERE shop_id='shop-ho'`).Scan(&n); err != nil || n != 0 {
		t.Fatalf("stash left behind: %d %v", n, err)
	}
}

func TestPostgresDebtSummaryNetsRepayments(t *testing.T) {
	st, ctx := pgTestStore(t)
	a := WithShop(ctx, "shop-debt")
	push(t, st, a, "k1",
		ev("d1", "customer_debt_tx", `{"id":"c1","customer_id":"cu1","customer_name":"Ali","tx_type":"debt","amount_uzs":500000,"created_at":"2026-12-20T09:00:00Z"}`),
		ev("d2", "customer_debt_tx", `{"id":"c2","customer_id":"cu1","customer_name":"Ali","tx_type":"payment","amount_uzs":200000,"created_at":"2026-12-21T09:00:00Z"}`),
		ev("d3", "supplier_tx", `{"id":"t1","supplier_id":"su1","supplier_name":"Opt","tx_type":"debt","amount_uzs":900000,"created_at":"2026-12-20T09:00:00Z"}`),
		ev("d4", "supplier_tx", `{"id":"t2","supplier_id":"su1","supplier_name":"Opt","tx_type":"payment","amount_uzs":900000,"created_at":"2026-12-21T09:00:00Z"}`),
	)
	got, err := st.GetDebtSummary(a)
	if err != nil {
		t.Fatal(err)
	}
	if got.CustomerDebtUZS != 300000 || got.SupplierDebtUZS != 0 {
		t.Fatalf("debts must net repayments: %+v", got)
	}
}

func TestPostgresUnknownEventTypeIsStoredNotRejected(t *testing.T) {
	st, ctx := pgTestStore(t)
	a := WithShop(ctx, "shop-unk")
	eff, err := st.ProcessSyncBatch(a, "k1", []models.OutboxEvent{
		ev("n1", "loyalty_points", `{"id":"x","points":5}`),
		ev("bad", "sale", `{oops`), // known type, malformed: rejected alone
		ev("n2", "loyalty_points", `{not json`),
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.AcceptedIDs) != 1 || eff.AcceptedIDs[0] != "n1" || len(eff.RejectedIDs) != 2 {
		t.Fatalf("accepted=%v rejected=%v", eff.AcceptedIDs, eff.RejectedIDs)
	}
	r, err := st.PullEvents(a, "k2", 0, 50)
	if err != nil || len(r.Events) != 1 || r.Events[0].EventType != "loyalty_points" {
		t.Fatalf("unknown event must be relayed verbatim: %+v %v", r, err)
	}
}

func TestPostgresRESTProductUpsertRelaysCostAndActive(t *testing.T) {
	st, ctx := pgTestStore(t)
	a := WithShop(ctx, "shop-rest")
	push(t, st, a, "k1", ev("u1", "product_upsert", `{"id":"p1","name":"Cola","barcode":"111","pack_qty":1,"cost_price":700,"sale_price":1500,"is_active":true,"created_at":"x","updated_at":"2026-12-20T10:00:00Z"}`))
	// a REST/web edit leaves cost_price and is_active out
	push(t, st, a, "api", ev("u2", "product_upsert", `{"id":"p1","name":"Cola 2","barcode":"111","pack_qty":1,"sale_price":1600,"created_at":"x","updated_at":"2026-12-20T11:00:00Z"}`))
	r, err := st.PullEvents(a, "k2", 0, 50)
	if err != nil {
		t.Fatal(err)
	}
	var raw string
	for _, e := range r.Events {
		if e.EventID == "u2" {
			raw = string(e.Payload)
		}
	}
	var m map[string]any
	if raw == "" || json.Unmarshal([]byte(raw), &m) != nil || m["cost_price"] != float64(700) || m["is_active"] != true || m["name"] != "Cola 2" {
		t.Fatalf("relayed payload must carry the stored cost_price/is_active: %s", raw)
	}
}

func TestPostgresMigrationsRecordedAndSafeToRaceAndRerun(t *testing.T) {
	st, ctx := pgTestStore(t)
	var n int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM schema_migrations`).Scan(&n); err != nil || n != len(schemaMigrations) {
		t.Fatalf("schema_migrations rows=%d want %d (%v)", n, len(schemaMigrations), err)
	}
	// several instances start at once: no error, no duplicate rows
	url := pgTestURL(t)
	var wg sync.WaitGroup
	errs := make(chan error, 4)
	for i := 0; i < 4; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			s, err := Connect(context.Background(), url)
			if err != nil {
				errs <- err
				return
			}
			s.Close()
		}()
	}
	wg.Wait()
	close(errs)
	for err := range errs {
		t.Fatalf("concurrent Connect: %v", err)
	}
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM schema_migrations`).Scan(&n); err != nil || n != len(schemaMigrations) {
		t.Fatalf("schema_migrations rows after race=%d want %d (%v)", n, len(schemaMigrations), err)
	}
	// a database that predates the version table (all objects exist) is brought under it without errors
	if _, err := st.pool.Exec(ctx, `DROP TABLE schema_migrations`); err != nil {
		t.Fatal(err)
	}
	s2, err := Connect(ctx, url)
	if err != nil {
		t.Fatalf("upgrade of a pre-schema_migrations database: %v", err)
	}
	s2.Close()
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM schema_migrations`).Scan(&n); err != nil || n != len(schemaMigrations) {
		t.Fatalf("schema_migrations rows after upgrade=%d (%v)", n, err)
	}
}
