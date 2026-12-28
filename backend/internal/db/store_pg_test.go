package db

import (
	"context"
	"errors"
	"net/url"
	"os"
	"strconv"
	"testing"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresSyncSemantics(t *testing.T) {
	url := os.Getenv("BARIBR_TEST_DATABASE_URL")
	if url == "" {
		t.Skip("BARIBR_TEST_DATABASE_URL not set")
	}
	ctx := WithShop(context.Background(), DefaultShop)
	st, err := Connect(ctx, url)
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	_, _ = st.pool.Exec(ctx, `TRUNCATE sale_items, sales, products, sync_events, stock_intakes, shifts, stock_writeoffs, inventory_audit_items, inventory_audits, crash_reports, sync_log, devices, stock_adjustments, customers, customer_debt_txs, suppliers, supplier_txs, pending_stock_moves, pending_handover_accepts`)

	eff, err := st.ProcessSyncBatch(ctx, "d", []models.OutboxEvent{
		ev("", "product_upsert", `{"id":"x","name":"n","barcode":"9"}`),
		ev("e1", "product_upsert", `{"id":"p1","name":"Cola","barcode":"111","pack_qty":6,"stock_qty":50,"cost_price":900,"sale_price":1500,"is_active":true,"created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z"}`),
		ev("e1a", "stock_adjust", `{"id":"a1","product_id":"p1","delta_base":50,"reason":"initial"}`),
		ev("bad", "sale", `{oops`),
		// poison: violates NOT NULL / type at the DB level -> must be rejected alone
		ev("poison", "stock_intake", `{"id":"in1","product_id":"p1","total_base_qty":"x"}`),
		// DB-level poison (NUL byte is rejected by PostgreSQL, SQLSTATE 22021): savepoint must isolate it
		ev("dbpoison", "sale", `{"id":"sale-p","customer_name":"a\u0000b","created_at":"2026-01-01T00:00:00Z"}`),
		ev("s1", "sale", `{"id":"sale1","items":[{"id":"i1","product_id":"p1","barcode":"111","base_qty":5}],"created_at":"2026-01-01T00:00:00Z"}`),
		// same sale replayed under a NEW event id: stock must not drop again
		ev("s1b", "sale", `{"id":"sale1","items":[{"id":"i1","product_id":"p1","barcode":"111","base_qty":5}],"created_at":"2026-01-01T00:00:00Z"}`),
		ev("e2", "product_upsert", `{"id":"p1","name":"Cola2","barcode":"111","pack_qty":6,"stock_qty":50,"sale_price":1500}`),
		// malformed created_at row must not break /bugun
		ev("s2", "sale", `{"id":"sale2","total_uzs":10,"created_at":"garbage"}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Logf("accepted=%v rejected=%v", eff.AcceptedIDs, eff.RejectedIDs)
	if len(eff.RejectedIDs) != 3 {
		t.Fatalf("rejected: %v", eff.RejectedIDs)
	}
	var stock, cost int64
	var active bool
	if err := st.pool.QueryRow(ctx, `SELECT stock_qty, cost_price, is_active FROM products WHERE id='p1'`).Scan(&stock, &cost, &active); err != nil {
		t.Fatal(err)
	}
	if stock != 45 || cost != 900 || !active {
		t.Fatalf("stock=%d cost=%d active=%v", stock, cost, active)
	}
	if _, err := st.GetTodaySummary(ctx); err != nil {
		t.Fatalf("today summary broke on malformed created_at: %v", err)
	}
	if _, err := st.ListMovements(ctx, 10); err != nil {
		t.Fatal(err)
	}
}

func pgTestStore(t *testing.T) (*Store, context.Context) {
	t.Helper()
	u := os.Getenv("BARIBR_TEST_DATABASE_URL")
	if u == "" {
		t.Skip("BARIBR_TEST_DATABASE_URL not set")
	}
	ctx := context.Background()
	st, err := Connect(ctx, u)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(st.Close)
	if _, err := st.pool.Exec(ctx, `TRUNCATE sale_items, sales, products, sync_events, stock_intakes, shifts, stock_writeoffs, inventory_audit_items, inventory_audits, crash_reports, sync_log, devices, stock_adjustments, customers, customer_debt_txs, suppliers, supplier_txs, pending_stock_moves, pending_handover_accepts`); err != nil {
		t.Fatal(err)
	}
	// Shop-scoped Store calls fail closed without a shop: tests that do not name one act as the original shop.
	return st, WithShop(ctx, DefaultShop)
}

func shopPush(t *testing.T, st *Store, ctx context.Context, shop, label string, stock int) {
	t.Helper()
	// Both shops use the SAME event ids, product id, barcode, sale id, item id, intake id, audit id.
	eff, err := st.ProcessSyncBatch(WithShop(ctx, shop), "dev-"+label, []models.OutboxEvent{
		ev("e1", "product_upsert", `{"id":"p1","name":"`+label+` Cola","barcode":"111","pack_barcode":"222","pack_qty":6,"stock_qty":`+itoa(stock)+`,"min_stock_qty":5,"cost_price":900,"sale_price":1500,"is_active":true,"created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z"}`),
		ev("e1a", "stock_adjust", `{"id":"a1","product_id":"p1","delta_base":`+itoa(stock)+`,"reason":"initial","created_at":"2026-01-01T00:00:01Z"}`),
		ev("e2", "sale", `{"id":"sale1","total_uzs":3000,"payment_method":"debt","created_at":"`+nowISO()+`","items":[{"id":"i1","product_id":"p1","barcode":"111","base_qty":2}]}`),
		ev("e3", "stock_intake", `{"id":"in1","product_id":"p1","product_name":"Cola","total_base_qty":10,"unit_cost":900,"total_cost":9000,"debt_uzs":4000,"supplier_name":"`+label+`-sup","created_at":"2026-01-02T00:00:00Z"}`),
		ev("e4", "shift_close", `{"id":"sh1","shift_number":1,"cashier_name":"c","opened_at":"2026-01-01T00:00:00Z","status":"closed"}`),
		ev("e5", "writeoff", `{"id":"wo1","product_id":"p1","product_name":"Cola","qty_base":1,"total_loss":900,"reason":"r","created_at":"2026-01-03T00:00:00Z"}`),
		ev("e6", "inventory_audit", `{"id":"au1","title":"`+label+` audit","created_at":"2026-01-04T00:00:00Z","items":[{"product_id":"p1","barcode":"111","expected_qty":0,"counted_qty":0}]}`),
		// the customer's nasiya is on the ledger (debt 3000); a repayment would lower it (GetDebtSummary reads balances)
		ev("e7", "customer_debt_tx", `{"id":"cd1","customer_name":"`+label+`-cust","tx_type":"debt","amount_uzs":3000,"created_at":"2026-01-02T00:00:00Z"}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.AcceptedIDs) != 8 || len(eff.RejectedIDs) != 0 {
		t.Fatalf("shop %s accepted=%v rejected=%v", shop, eff.AcceptedIDs, eff.RejectedIDs)
	}
}

func TestPostgresTenantIsolation(t *testing.T) {
	st, ctx := pgTestStore(t)
	a, b := WithShop(ctx, "shop-a"), WithShop(ctx, "shop-b")
	shopPush(t, st, ctx, "shop-a", "A", 50)
	shopPush(t, st, ctx, "shop-b", "B", 20)
	shopPush(t, st, ctx, "default", "D", 7)

	// Same ids in three shops: three independent rows, stock math per shop (50-2+10-1 = 57 ...).
	for _, c := range []struct {
		shop  string
		label string
		stock int64
	}{{"shop-a", "A", 57}, {"shop-b", "B", 27}, {"default", "D", 14}} {
		ps, err := st.ListProducts(WithShop(ctx, c.shop), "", 100)
		if err != nil {
			t.Fatal(err)
		}
		if len(ps) != 1 || ps[0].Name != c.label+" Cola" || ps[0].StockQty != c.stock {
			t.Fatalf("%s products: %+v", c.shop, ps)
		}
		mv, err := st.ListMovements(WithShop(ctx, c.shop), 50)
		if err != nil {
			t.Fatal(err)
		}
		if len(mv) != 4 {
			t.Fatalf("%s movements: %+v", c.shop, mv)
		}
		for _, m := range mv {
			if m.Kind == "kirim" && m.Note != c.label+"-sup" {
				t.Fatalf("%s sees foreign intake: %+v", c.shop, m)
			}
			if m.Kind == "inventar" && m.ProductName != c.label+" audit" {
				t.Fatalf("%s sees foreign audit: %+v", c.shop, m)
			}
		}
		debts, err := st.GetDebtSummary(WithShop(ctx, c.shop))
		if err != nil || debts.SupplierDebtUZS != 4000 || debts.CustomerDebtUZS != 3000 {
			t.Fatalf("%s debts: %+v %v", c.shop, debts, err)
		}
		stats, err := st.GetServerStats(WithShop(ctx, c.shop))
		if err != nil || stats.ProductsCount != 1 || stats.SalesCount != 1 || stats.SyncedEventsCount != 8 {
			t.Fatalf("%s stats: %+v %v", c.shop, stats, err)
		}
		sum, err := st.GetTodaySummary(WithShop(ctx, c.shop))
		if err != nil || sum.SalesCount != 1 || sum.RevenueUZS != 3000 {
			t.Fatalf("%s today: %+v %v", c.shop, sum, err)
		}
	}
	if db, _ := st.GetDebtSummary(ctx); db.SupplierDebtUZS != 4000 {
		t.Fatalf("explicit default shop: %+v", db)
	}
	// No shop in the context: fail closed, never the default shop.
	if _, err := st.GetDebtSummary(context.Background()); !errors.Is(err, ErrShopContextMissing) {
		t.Fatalf("unscoped ctx must fail with ErrShopContextMissing, got %v", err)
	}

	// Low stock is per shop.
	if _, err := st.ProcessSyncBatch(a, "d", []models.OutboxEvent{ev("e7low", "product_upsert", `{"id":"p2","name":"A Low","barcode":"333","stock_qty":0,"min_stock_qty":5,"is_active":true,"created_at":"x","updated_at":"x"}`)}); err != nil {
		t.Fatal(err)
	}
	if low, err := st.GetLowStockProducts(a); err != nil || len(low) != 1 || low[0].Name != "A Low" {
		t.Fatalf("A low stock: %+v %v", low, err)
	}
	if low, err := st.GetLowStockProducts(b); err != nil || len(low) != 0 {
		t.Fatalf("B low stock: %+v %v", low, err)
	}

	// B pushing A's barcode cannot reach A's row: barcode dedupe and stock deltas stay inside B.
	if _, err := st.ProcessSyncBatch(b, "d", []models.OutboxEvent{
		ev("e8", "product_upsert", `{"id":"other-id","name":"B Hijack","barcode":"333","stock_qty":0,"is_active":true,"created_at":"x","updated_at":"x"}`),
		ev("e9", "sale", `{"id":"sale-x","items":[{"id":"ix","product_id":"p2","barcode":"333","base_qty":4}],"created_at":"2026-01-01T00:00:00Z"}`),
	}); err != nil {
		t.Fatal(err)
	}
	var name string
	var stock int64
	if err := st.pool.QueryRow(ctx, `SELECT name, stock_qty FROM products WHERE shop_id='shop-a' AND id='p2'`).Scan(&name, &stock); err != nil || name != "A Low" || stock != 0 {
		t.Fatalf("A p2 changed by B: %q %d %v", name, stock, err)
	}

	// Crash reports: same id in two shops, each sees its own.
	for _, c := range []struct {
		ctx   context.Context
		title string
	}{{a, "crash-A"}, {b, "crash-B"}} {
		ok, err := st.SaveCrashReport(c.ctx, models.CrashReport{ID: "c1", DeviceID: "d", Title: c.title, Message: "m", Level: "error", OccurredAt: "2026-01-01T00:00:00Z"})
		if err != nil || !ok {
			t.Fatalf("crash %s: %v %v", c.title, ok, err)
		}
	}
	for _, c := range []struct {
		ctx   context.Context
		title string
	}{{a, "crash-A"}, {b, "crash-B"}} {
		l, err := st.ListCrashReports(c.ctx, 10)
		if err != nil || len(l) != 1 || l[0].Title != c.title {
			t.Fatalf("crashes for %s: %+v %v", c.title, l, err)
		}
	}
	if l, _ := st.ListCrashReports(ctx, 10); len(l) != 0 {
		t.Fatalf("default shop sees crashes: %+v", l)
	}

	// Idempotency is per shop: replaying the same event ids changes nothing.
	eff, err := st.ProcessSyncBatch(a, "d", []models.OutboxEvent{ev("e2", "sale", `{"id":"sale1","items":[{"id":"i1","product_id":"p1","barcode":"111","base_qty":2}],"created_at":"2026-01-01T00:00:00Z"}`)})
	if err != nil || len(eff.AcceptedIDs) != 1 {
		t.Fatalf("replay: %+v %v", eff, err)
	}
	if ps, _ := st.ListProducts(a, "Cola", 10); ps[0].StockQty != 57 {
		t.Fatalf("replay changed stock: %+v", ps)
	}

	// Child rows are tied to their own shop's parent (composite FK).
	var n int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM sale_items WHERE sale_id='sale1'`).Scan(&n); err != nil || n != 3 {
		t.Fatalf("sale_items: %d %v", n, err)
	}
	if _, err := st.pool.Exec(ctx, `INSERT INTO sale_items (id, sale_id, shop_id, product_id, product_name, barcode, input_qty, base_qty, unit_price, unit_cost, line_total, line_profit)
		VALUES ('z','sale1','no-such-shop','p','n','b',1,1,1,1,1,1)`); err == nil {
		t.Fatal("composite FK must reject an item whose (shop, sale) parent does not exist")
	}
}

func TestPostgresMigrationUpgradesLegacySchema(t *testing.T) {
	base := os.Getenv("BARIBR_TEST_DATABASE_URL")
	if base == "" {
		t.Skip("BARIBR_TEST_DATABASE_URL not set")
	}
	ctx := context.Background()
	admin, err := pgxpool.New(ctx, base)
	if err != nil {
		t.Fatal(err)
	}
	defer admin.Close()
	if _, err := admin.Exec(ctx, `DROP SCHEMA IF EXISTS mig_test CASCADE; CREATE SCHEMA mig_test`); err != nil {
		t.Fatal(err)
	}
	defer func() { _, _ = admin.Exec(ctx, `DROP SCHEMA IF EXISTS mig_test CASCADE`) }()

	pu, err := url.Parse(base)
	if err != nil {
		t.Fatal(err)
	}
	q := pu.Query()
	q.Set("search_path", "mig_test")
	pu.RawQuery = q.Encode()
	scoped := pu.String()

	legacy, err := pgxpool.New(ctx, scoped)
	if err != nil {
		t.Fatal(err)
	}
	// Pre-multi-tenant database: only 001, with data in it.
	if _, err := legacy.Exec(ctx, initSchemaSQL); err != nil {
		t.Fatal(err)
	}
	if _, err := legacy.Exec(ctx, `INSERT INTO sales (id, device_id, receipt_number, shift_id, cashier_name, payment_method, subtotal_uzs, total_uzs, paid_uzs, created_at)
		VALUES ('s1','d',1,'sh','c','cash',10,10,10,'2026-01-01T00:00:00Z');
		INSERT INTO sale_items (id, sale_id, product_id, product_name, barcode, input_qty, base_qty, unit_price, unit_cost, line_total, line_profit)
		VALUES ('i1','s1','p','n','b',1,1,10,5,10,5)`); err != nil {
		t.Fatal(err)
	}
	legacy.Close()

	// Connect applies 001 + 002; running it again must be a no-op (idempotent).
	for i := 0; i < 2; i++ {
		st, err := Connect(ctx, scoped)
		if err != nil {
			t.Fatalf("connect #%d: %v", i, err)
		}
		var shop string
		var items int
		if err := st.pool.QueryRow(ctx, `SELECT s.shop_id, (SELECT COUNT(*) FROM sale_items i WHERE i.shop_id = s.shop_id AND i.sale_id = s.id) FROM sales s WHERE s.id='s1'`).Scan(&shop, &items); err != nil {
			t.Fatal(err)
		}
		if shop != "default" || items != 1 {
			t.Fatalf("legacy rows must land in shop default: %q %d", shop, items)
		}
		// Same id in another shop is now legal.
		if _, err := st.ProcessSyncBatch(WithShop(ctx, "other"), "d", []models.OutboxEvent{ev("e", "sale", `{"id":"s1","total_uzs":5,"created_at":"2026-01-01T00:00:00Z"}`)}); err != nil {
			t.Fatal(err)
		}
		st.Close()
	}
}

func itoa(n int) string { return strconv.Itoa(n) }

func nowISO() string { return time.Now().UTC().Format(time.RFC3339) }

func TestPostgresPullLogDevicesAndSku(t *testing.T) {
	st, ctx := pgTestStore(t)
	a, b := WithShop(ctx, "shop-a"), WithShop(ctx, "shop-b")

	eff, err := st.ProcessSyncBatch(a, "k1", []models.OutboxEvent{
		ev("p1", "product_upsert", `{"id":"p1","name":"Olma","barcode":"111","sku":"OLMA","is_weighed":true,"pack_qty":1,"stock_qty":10,"is_active":true,"created_at":"x","updated_at":"x"}`),
		ev("a1", "stock_adjust", `{"id":"a1","product_id":"p1","delta_base":10,"reason":"initial"}`),
		ev("d1", "customer_debt_tx", `{"amount":5}`),
		ev("bad", "sale", `{oops`),
		ev("dbpoison", "sale", `{"id":"sale-p","customer_name":"a\u0000b","created_at":"2026-01-01T00:00:00Z"}`),
		ev("unk", "mystery", `{}`),
		ev("s1", "sale", `{"id":"sale1","items":[{"id":"i1","product_id":"p1","barcode":"111","base_qty":3}],"created_at":"2026-01-01T00:00:00Z"}`),
		// same sale under a new event id: accepted, no stock change, NOT logged
		ev("s1b", "sale", `{"id":"sale1","items":[{"id":"i1","product_id":"p1","barcode":"111","base_qty":3}],"created_at":"2026-01-01T00:00:00Z"}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.AcceptedIDs) != 6 || len(eff.RejectedIDs) != 2 {
		t.Fatalf("accepted=%v rejected=%v", eff.AcceptedIDs, eff.RejectedIDs)
	}
	// Replay of the whole batch adds nothing.
	if _, err := st.ProcessSyncBatch(a, "k1", []models.OutboxEvent{ev("p1", "product_upsert", `{"id":"p1","name":"Olma","barcode":"111"}`), ev("d1", "customer_debt_tx", `{}`)}); err != nil {
		t.Fatal(err)
	}
	if _, err := st.ProcessSyncBatch(b, "k9", []models.OutboxEvent{ev("d1", "customer_debt_tx", `{"shop":"b"}`)}); err != nil {
		t.Fatal(err)
	}

	// Pull as a second kassa: bootstrap from 0, ordered, own device excluded, payload is JSON.
	r, err := st.PullEvents(a, "k2", 0, 0)
	if err != nil {
		t.Fatal(err)
	}
	got := ""
	for _, e := range r.Events {
		got += e.EventID + ","
	}
	if got != "p1,a1,d1,unk,s1," || r.More || r.NextCursor != r.Events[4].Seq {
		t.Fatalf("pull: %s more=%v %+v", got, r.More, r)
	}
	if string(r.Events[2].Payload) != `{"amount": 5}` && string(r.Events[2].Payload) != `{"amount":5}` {
		t.Fatalf("payload %s", r.Events[1].Payload)
	}
	if own, _ := st.PullEvents(a, "k1", 0, 10); len(own.Events) != 0 || own.NextCursor != 0 {
		t.Fatalf("own events echoed: %+v", own)
	}
	pg, _ := st.PullEvents(a, "k2", 0, 2)
	if len(pg.Events) != 2 || !pg.More {
		t.Fatalf("paging: %+v", pg)
	}
	pg2, _ := st.PullEvents(a, "k2", pg.NextCursor, 2)
	if len(pg2.Events) != 2 || !pg2.More || pg2.Events[1].EventID != "unk" {
		t.Fatalf("paging 2: %+v", pg2)
	}
	if rb, _ := st.PullEvents(b, "k2", 0, 10); len(rb.Events) != 1 || string(rb.Events[0].Payload) != `{"shop": "b"}` && string(rb.Events[0].Payload) != `{"shop":"b"}` {
		t.Fatalf("shop b: %+v", rb)
	}
	if rd, _ := st.PullEvents(ctx, "k2", 0, 10); len(rd.Events) != 0 {
		t.Fatalf("default shop: %+v", rd)
	}

	// Log rows roll back together with a transient failure: nothing half-written.
	var logged int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM sync_log WHERE shop_id = 'shop-a'`).Scan(&logged); err != nil || logged != 5 {
		t.Fatalf("log rows: %d %v", logged, err)
	}

	// SKU / is_weighed round trip + search, and absent fields keep the stored values.
	ps, err := st.ListProducts(a, "olma", 10)
	if err != nil || len(ps) != 1 || ps[0].SKU != "OLMA" || !ps[0].IsWeighed || ps[0].StockQty != 7 {
		t.Fatalf("products: %+v %v", ps, err)
	}
	if ps, _ := st.ListProducts(a, "OLM", 10); len(ps) != 1 {
		t.Fatalf("sku search: %+v", ps)
	}
	if _, err := st.ProcessSyncBatch(a, "k1", []models.OutboxEvent{ev("p2", "product_upsert", `{"id":"p1","name":"Olma 2","barcode":"111","is_active":true,"created_at":"x","updated_at":"x"}`)}); err != nil {
		t.Fatal(err)
	}
	if ps, _ := st.ListProducts(a, "olma", 10); ps[0].SKU != "OLMA" || !ps[0].IsWeighed || ps[0].Name != "Olma 2" {
		t.Fatalf("absent sku clobbered: %+v", ps)
	}
	// Two products may share a sku on the server (plain index, clients resolve conflicts).
	if _, err := st.ProcessSyncBatch(a, "k1", []models.OutboxEvent{ev("p3", "product_upsert", `{"id":"p9","name":"Other","barcode":"999","sku":"OLMA","is_active":true,"created_at":"x","updated_at":"x"}`)}); err != nil {
		t.Fatalf("duplicate sku must be accepted: %v", err)
	}

	// Device registry + cap.
	if err := st.TouchDevice(a, models.Device{DeviceID: "k1", KassaNo: 3, AppVersion: "1.0"}); err != nil {
		t.Fatal(err)
	}
	if err := st.TouchDevice(a, models.Device{DeviceID: "k1"}); err != nil { // keeps kassa_no / version
		t.Fatal(err)
	}
	ds, err := st.ListDevices(a)
	if err != nil || len(ds) != 1 || ds[0].KassaNo != 3 || ds[0].AppVersion != "1.0" || ds[0].FirstSeen == "" || ds[0].LastSeen == "" {
		t.Fatalf("devices: %+v %v", ds, err)
	}
	for i := 1; i < MaxDevicesPerShop; i++ {
		if err := st.TouchDevice(a, models.Device{DeviceID: "x" + itoa(i)}); err != nil {
			t.Fatal(err)
		}
	}
	if err := st.TouchDevice(a, models.Device{DeviceID: "overflow"}); err != ErrTooManyDevices {
		t.Fatalf("cap: %v", err)
	}
	if err := st.TouchDevice(a, models.Device{DeviceID: "k1"}); err != nil {
		t.Fatalf("known device after cap: %v", err)
	}
	if err := st.TouchDevice(b, models.Device{DeviceID: "overflow"}); err != nil {
		t.Fatalf("cap is per shop: %v", err)
	}
	if ds, _ := st.ListDevices(b); len(ds) != 1 {
		t.Fatalf("shop b devices: %+v", ds)
	}
}

func TestPostgresLatestSeqAndWeighedAlerts(t *testing.T) {
	st, ctx := pgTestStore(t)
	a, b := WithShop(ctx, "shop-a"), WithShop(ctx, "shop-b")
	if r, err := st.PullEvents(a, "k2", 0, 0); err != nil || r.LatestSeq != 0 {
		t.Fatalf("empty: %+v %v", r, err)
	}
	eff, err := st.ProcessSyncBatch(a, "k1", []models.OutboxEvent{
		ev("p1", "product_upsert", `{"id":"p1","name":"Olma","barcode":"111","is_weighed":true,"pack_qty":1,"stock_qty":1000,"min_stock_qty":500,"is_active":true,"created_at":"x","updated_at":"x"}`),
		ev("a1", "stock_adjust", `{"id":"a1","product_id":"p1","delta_base":1000,"reason":"initial"}`),
		ev("in1", "stock_intake", `{"id":"in1","product_id":"p1","product_name":"Olma","total_base_qty":2050,"created_at":"x"}`),
		ev("s1", "sale", `{"id":"sale1","items":[{"id":"i1","product_id":"p1","barcode":"111","base_qty":2600}],"created_at":"2026-01-01T00:00:00Z"}`),
		ev("au1", "inventory_audit", `{"id":"au1","created_at":"x","items":[{"product_id":"p1","barcode":"111","expected_qty":450,"counted_qty":400}]}`),
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(eff.Intakes) != 1 || !eff.Intakes[0].IsWeighed || len(eff.LowStock) != 1 || !eff.LowStock[0].IsWeighed ||
		len(eff.InventoryAudits) != 1 || !eff.InventoryAudits[0].Items[0].IsWeighed {
		t.Fatalf("weighed flag missing: %+v", eff)
	}
	low, err := st.GetLowStockProducts(a)
	if err != nil || len(low) != 1 || !low[0].IsWeighed {
		t.Fatalf("low stock: %+v %v", low, err)
	}
	if _, err := st.ProcessSyncBatch(b, "k9", []models.OutboxEvent{ev("x1", "customer_debt_tx", `{}`), ev("x2", "customer_debt_tx", `{}`), ev("x3", "customer_debt_tx", `{}`), ev("x4", "customer_debt_tx", `{}`), ev("x5", "customer_debt_tx", `{}`)}); err != nil {
		t.Fatal(err)
	}
	ra, err := st.PullEvents(a, "k2", 0, 0)
	if err != nil || len(ra.Events) != 5 || ra.LatestSeq != ra.NextCursor || ra.LatestSeq == 0 {
		t.Fatalf("A: %+v %v", ra, err)
	}
	own, _ := st.PullEvents(a, "k1", 0, 0)
	lim, _ := st.PullEvents(a, "k2", 0, 1)
	rb, _ := st.PullEvents(b, "k2", 0, 0)
	if len(own.Events) != 0 || own.LatestSeq != ra.LatestSeq || !lim.More || lim.LatestSeq != ra.LatestSeq {
		t.Fatalf("own=%+v lim=%+v", own, lim)
	}
	if rb.LatestSeq <= ra.LatestSeq || len(rb.Events) != 5 {
		t.Fatalf("B: %+v", rb)
	}
}
