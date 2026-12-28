package tenantbackup

import (
	"bytes"
	"compress/gzip"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"filippo.io/age"
	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5/pgxpool"
)

// testStore opens a store in its own throw-away schema (so it never collides with the db package tests that
// run in parallel against the same database). Skips without BARIBR_TEST_DATABASE_URL.
func testStore(t *testing.T) (*db.Store, context.Context) {
	t.Helper()
	base := os.Getenv("BARIBR_TEST_DATABASE_URL")
	if base == "" {
		t.Skip("BARIBR_TEST_DATABASE_URL not set")
	}
	ctx := context.Background()
	admin, err := pgxpool.New(ctx, base)
	if err != nil {
		t.Fatal(err)
	}
	schema := fmt.Sprintf("tb_%d", time.Now().UnixNano())
	if _, err := admin.Exec(ctx, `CREATE SCHEMA `+schema); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		_, _ = admin.Exec(ctx, `DROP SCHEMA `+schema+` CASCADE`)
		admin.Close()
	})
	u, err := url.Parse(base)
	if err != nil {
		t.Fatal(err)
	}
	q := u.Query()
	q.Set("search_path", schema)
	u.RawQuery = q.Encode()
	st, err := db.Connect(ctx, u.String())
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(st.Close)
	return st, ctx
}

func ev(id, typ, payload string) models.OutboxEvent {
	return models.OutboxEvent{ID: id, EventType: typ, EntityID: id, Payload: json.RawMessage(payload), CreatedAt: "2026-12-01T10:00:00Z"}
}

// populate fills a shop with every kind of data the exporter covers.
func populate(t *testing.T, st *db.Store, ctx context.Context, shop string) {
	t.Helper()
	sctx := db.WithShop(ctx, shop)
	if err := st.TouchDevice(sctx, models.Device{DeviceID: "kassa-1", KassaNo: 1}); err != nil {
		t.Fatal(err)
	}
	evs := []models.OutboxEvent{
		ev("p1", "product_upsert", `{"id":"p1","name":"Cola","barcode":"111","pack_qty":6,"cost_price":900,"sale_price":1500,"is_active":true,"created_at":"x","updated_at":"x"}`),
		ev("p2", "product_upsert", `{"id":"p2","name":"Fanta","barcode":"222","pack_qty":12,"sale_price":1400,"is_active":true,"created_at":"x","updated_at":"x"}`),
		ev("in1", "stock_intake", `{"id":"in1","supplier_id":"sup1","supplier_name":"Coca","product_id":"p1","product_name":"Cola","total_base_qty":60,"unit_cost":900,"total_cost":54000,"paid_uzs":4000,"debt_uzs":50000,"supplier_tx_emitted":true,"created_by":"o","created_at":"2026-12-01T09:00:00Z"}`),
		ev("st1", "supplier_tx", `{"id":"stx1","supplier_id":"sup1","supplier_name":"Coca","supplier_phone":"+998711111111","tx_type":"intake","amount_uzs":54000,"delta_uzs":50000,"created_at":"2026-12-01T09:00:00Z","kassa_no":1}`),
		ev("sh1", "shift_close", `{"id":"sh1","shift_number":1,"cashier_name":"A","opened_at":"x","closed_at":"y","status":"closed","net_profit":300}`),
		ev("stf1", "staff_upsert", `{"id":"st1","full_name":"Dilnoza","role":"kassir","pin_hash":"pbkdf2-sha256$1$a$b","active":true,"updated_at":"2026-12-01T00:00:00Z"}`),
		ev("co1", "cash_op", `{"id":"co1","shift_id":"sh1","kind":"out","amount_uzs":25000,"reason":"Inkassatsiya","created_by":"A","created_at":"2026-12-01T10:30:00Z"}`),
		ev("s1", "sale", `{"id":"sale1","receipt_number":1,"shift_id":"sh1","total_uzs":3000,"kassa_no":1,"created_at":"2026-12-01T10:00:00Z","items":[{"id":"it1","product_id":"p1","barcode":"111","base_qty":2,"unit_price":1500,"unit_cost":900,"line_total":3000,"line_profit":1200,"input_qty":2}]}`),
		ev("s2", "sale", `{"id":"sale2","receipt_number":2,"shift_id":"sh1","total_uzs":1500,"payment_method":"debt","kassa_no":1,"created_at":"2026-12-01T10:05:00Z","items":[{"id":"it2","product_id":"p1","barcode":"111","base_qty":1,"unit_price":1500,"unit_cost":900,"line_total":1500,"line_profit":600,"input_qty":1}]}`),
		ev("cd1", "customer_debt_tx", `{"id":"cdx1","customer_id":"c1","customer_name":"Ali","customer_phone":"+998900000001","sale_id":"sale2","receipt_number":2,"tx_type":"debt","payment_method":"debt","amount_uzs":1500,"balance_after_uzs":1500,"created_at":"2026-12-01T10:05:00Z","kassa_no":1}`),
		ev("cd2", "customer_debt_tx", `{"id":"cdx2","customer_id":"c1","customer_name":"Ali","tx_type":"payment","payment_method":"cash","amount_uzs":500,"balance_after_uzs":1000,"created_at":"2026-12-02T10:05:00Z","kassa_no":1}`),
		ev("w1", "writeoff", `{"id":"w1","product_id":"p2","product_name":"Fanta","qty_base":1,"unit_cost":800,"total_loss":800,"reason":"singan","created_by":"o","created_at":"2026-12-01T11:00:00Z"}`),
		ev("a1", "stock_adjust", `{"id":"a1","product_id":"p2","delta_base":24,"reason":"initial","created_by":"o","created_at":"2026-12-01T08:00:00Z"}`),
		ev("cu1", "customer_upsert", `{"id":"c1","full_name":"Ali","notes":"Doimiy","updated_at":"2026-12-02T10:06:00Z"}`),
		ev("ss1", "shop_settings", `{"settings":{"store_name":"Baraka","receipt_footer":"Rahmat"},"updated_at":"2026-12-01T00:00:00Z"}`),
		ev("qp1", "quick_products", `{"groups":[{"id":"g1","name":"Ichimlik","items":["p1"]}],"updated_at":"2026-12-01T00:00:00Z"}`),
		ev("cr1", "cart_removal", `{"id":"cr1","shift_id":"sh1","staff_id":"st1","cashier_name":"Dilnoza","product_id":"p1","product_name":"Cola","qty_base":1,"unit":"dona","amount":1500,"action":"remove","created_at":"2026-12-01T10:01:00Z"}`),
		ev("au1", "inventory_audit", `{"id":"au1","title":"Dekabr","auditor_name":"X","total_products":2,"counted_products":1,"discrepancy_count":1,"total_diff_value_uzs":-900,"created_at":"2026-12-03T00:00:00Z","items":[{"product_id":"p1","product_name":"Cola","barcode":"111","pack_qty":6,"expected_qty":57,"counted_qty":56,"diff_qty":-1,"unit_cost":900,"diff_value_uzs":-900}]}`),
	}
	eff, err := st.ProcessSyncBatch(sctx, "kassa-1", evs)
	if err != nil || len(eff.RejectedIDs) != 0 {
		t.Fatalf("populate: %v %+v", err, eff)
	}
}

func pgCounts(t *testing.T, st *db.Store, ctx context.Context, shop string) map[string]int64 {
	t.Helper()
	out := map[string]int64{}
	for _, tb := range Tables {
		var n int64
		if err := st.Pool().QueryRow(ctx, `SELECT COUNT(*) FROM `+tb.Name+` WHERE shop_id = $1`, shop).Scan(&n); err != nil {
			t.Fatal(err)
		}
		out[tb.Name] = n
	}
	return out
}

func sums(t *testing.T, st *db.Store, ctx context.Context, shop string) string {
	t.Helper()
	var s string
	err := st.Pool().QueryRow(ctx, `
		SELECT concat_ws('|',
			(SELECT COALESCE(string_agg(id || '=' || balance_uzs, ',' ORDER BY id), '') FROM customers WHERE shop_id = $1),
			(SELECT COALESCE(string_agg(id || '=' || balance_uzs, ',' ORDER BY id), '') FROM suppliers WHERE shop_id = $1),
			(SELECT COALESCE(string_agg(id || '=' || stock_qty, ',' ORDER BY id), '') FROM products WHERE shop_id = $1),
			(SELECT COALESCE(SUM(total_uzs), 0) FROM sales WHERE shop_id = $1),
			(SELECT COALESCE(string_agg(id || ':' || kassa_no, ',' ORDER BY id), '') FROM sales WHERE shop_id = $1),
			(SELECT COALESCE(string_agg(id || ':' || kassa_no, ',' ORDER BY id), '') FROM shifts WHERE shop_id = $1))`, shop).Scan(&s)
	if err != nil {
		t.Fatal(err)
	}
	return s
}

func TestExportRestoreRoundTrip(t *testing.T) {
	st, ctx := testStore(t)
	populate(t, st, ctx, "src-shop")
	populate(t, st, ctx, "bystander") // must not leak into the export

	var buf bytes.Buffer
	gz := gzip.NewWriter(&buf)
	stats, err := Export(ctx, st.Pool(), "src-shop", gz)
	if err != nil {
		t.Fatal(err)
	}
	if err := gz.Close(); err != nil {
		t.Fatal(err)
	}
	if stats.Counts["sales"] != 2 || stats.Counts["sale_items"] != 2 || stats.Counts["customer_debt_txs"] != 2 || stats.Counts["sync_log"] == 0 {
		t.Fatalf("export counts %v", stats.Counts)
	}
	if stats.Counts["staff"] != 1 || stats.Counts["cash_ops"] != 1 {
		t.Fatalf("staff / cash_ops missing from the export: %v", stats.Counts)
	}
	raw := buf.Bytes()

	open := func() io.Reader {
		r, err := gzip.NewReader(bytes.NewReader(raw))
		if err != nil {
			t.Fatal(err)
		}
		return r
	}
	read, inserted, err := Import(ctx, st.Pool(), open(), "new-shop", false)
	if err != nil {
		t.Fatal(err)
	}
	if read.Rows() != stats.Rows() || inserted.Rows() != stats.Rows() {
		t.Fatalf("read %d inserted %d exported %d", read.Rows(), inserted.Rows(), stats.Rows())
	}
	src, dst := pgCounts(t, st, ctx, "src-shop"), pgCounts(t, st, ctx, "new-shop")
	for k, v := range src {
		if dst[k] != v {
			t.Fatalf("table %s: src %d, restored %d", k, v, dst[k])
		}
	}
	if a, b := sums(t, st, ctx, "src-shop"), sums(t, st, ctx, "new-shop"); a != b || !strings.Contains(a, "c1=1000") || !strings.Contains(a, "sup1=50000") {
		t.Fatalf("balances differ:\n src %s\n dst %s", a, b)
	}

	var pin string
	if err := st.Pool().QueryRow(ctx, `SELECT pin_hash FROM staff WHERE shop_id = 'new-shop' AND id = 'st1'`).Scan(&pin); err != nil || pin != "pbkdf2-sha256$1$a$b" {
		t.Fatalf("staff not restored: %q %v", pin, err)
	}

	// Idempotent re-run (needs --force because the target is no longer empty) adds nothing.
	if _, _, err := Import(ctx, st.Pool(), open(), "new-shop", false); err == nil || !strings.Contains(err.Error(), "not empty") {
		t.Fatalf("non-empty target must be refused: %v", err)
	}
	_, again, err := Import(ctx, st.Pool(), open(), "new-shop", true)
	if err != nil || again.Rows() != 0 {
		t.Fatalf("re-run: %v inserted %d", err, again.Rows())
	}
	if a, b := sums(t, st, ctx, "src-shop"), sums(t, st, ctx, "new-shop"); a != b {
		t.Fatalf("re-run changed data")
	}

	// New events after a restore must sort after the restored log (sequence advanced).
	var maxSeq, next int64
	_ = st.Pool().QueryRow(ctx, `SELECT MAX(seq) FROM sync_log WHERE shop_id = 'new-shop'`).Scan(&maxSeq)
	if _, err := st.ProcessSyncBatch(db.WithShop(ctx, "new-shop"), "kassa-1", []models.OutboxEvent{ev("later", "stock_adjust", `{"id":"a-later","product_id":"p2","delta_base":1}`)}); err != nil {
		t.Fatal(err)
	}
	_ = st.Pool().QueryRow(ctx, `SELECT MAX(seq) FROM sync_log WHERE shop_id = 'new-shop'`).Scan(&next)
	if next <= maxSeq {
		t.Fatalf("seq did not advance: %d <= %d", next, maxSeq)
	}

	// The restored shop serves its history through the snapshot API.
	pg, err := st.Snapshot(db.WithShop(ctx, "new-shop"), db.SectionSales, 1, "", 10)
	if err != nil || len(pg.Items) != 2 {
		t.Fatalf("snapshot of restored shop: %v %+v", err, pg)
	}

	// A truncated file (footer missing) and a tampered count are refused, and roll back completely.
	lines := strings.Split(strings.TrimRight(string(mustGunzip(t, raw)), "\n"), "\n")
	truncated := strings.Join(lines[:len(lines)-1], "\n") + "\n"
	if _, _, err := Import(ctx, st.Pool(), strings.NewReader(truncated), "trunc-shop", false); err == nil || !strings.Contains(err.Error(), "truncated") {
		t.Fatalf("truncated: %v", err)
	}
	dropped := append(append([]string{}, lines[:2]...), lines[3:]...)
	if _, _, err := Import(ctx, st.Pool(), strings.NewReader(strings.Join(dropped, "\n")+"\n"), "trunc-shop", false); err == nil || !strings.Contains(err.Error(), "footer") {
		t.Fatalf("count mismatch: %v", err)
	}
	if n := pgCounts(t, st, ctx, "trunc-shop"); n["products"] != 0 || n["sync_log"] != 0 {
		t.Fatalf("failed import left rows: %v", n)
	}
}

func mustGunzip(t *testing.T, b []byte) []byte {
	t.Helper()
	r, err := gzip.NewReader(bytes.NewReader(b))
	if err != nil {
		t.Fatal(err)
	}
	out, err := io.ReadAll(r)
	if err != nil {
		t.Fatal(err)
	}
	return out
}

func TestBackupAllWritesFilesPrunesAndEncrypts(t *testing.T) {
	st, ctx := testStore(t)
	populate(t, st, ctx, "shop-one")
	populate(t, st, ctx, "weird/shop id")

	dir := filepath.Join(t.TempDir(), "backups")
	cfg := Config{Dir: dir, Hour: 3, Minute: 40, Location: time.UTC, Keep: 3}
	day := func(d int) time.Time { return time.Date(2026, 12, d, 3, 40, 0, 0, time.UTC) }
	for d := 1; d <= 5; d++ {
		if failed := BackupAll(ctx, st.Pool(), cfg, day(d)); failed != 0 {
			t.Fatalf("day %d: %d failures", d, failed)
		}
	}
	shopDir := filepath.Join(dir, "shop-one")
	entries, err := os.ReadDir(shopDir)
	if err != nil {
		t.Fatal(err)
	}
	var names []string
	for _, e := range entries {
		names = append(names, e.Name())
	}
	if fmt.Sprint(names) != "[2026-12-03.ndjson.gz 2026-12-04.ndjson.gz 2026-12-05.ndjson.gz]" {
		t.Fatalf("retention kept %v", names)
	}
	if fi, _ := os.Stat(shopDir); fi.Mode().Perm() != 0o700 {
		t.Fatalf("dir mode %v", fi.Mode().Perm())
	}
	if fi, _ := os.Stat(filepath.Join(shopDir, "2026-12-05.ndjson.gz")); fi.Mode().Perm() != 0o600 {
		t.Fatalf("file mode %v", fi.Mode().Perm())
	}
	if _, err := os.Stat(filepath.Join(dir, ShopDirName("weird/shop id"))); err != nil || strings.Contains(ShopDirName("weird/shop id"), "/") {
		t.Fatalf("unsafe shop dir: %v", err)
	}
	// The newest file restores into a fresh shop.
	f, err := os.Open(filepath.Join(shopDir, "2026-12-05.ndjson.gz"))
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	gz, err := gzip.NewReader(f)
	if err != nil {
		t.Fatal(err)
	}
	if _, _, err := Import(ctx, st.Pool(), gz, "from-file", false); err != nil {
		t.Fatal(err)
	}
	if a, b := sums(t, st, ctx, "shop-one"), sums(t, st, ctx, "from-file"); a != b {
		t.Fatalf("file restore differs:\n%s\n%s", a, b)
	}

	// age-encrypted variant.
	id, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	cfg.AgeRecipient = id.Recipient().String()
	path, _, err := WriteShop(ctx, st.Pool(), cfg, "shop-one", day(6))
	if err != nil || !strings.HasSuffix(path, ".ndjson.gz.age") {
		t.Fatalf("age write: %v %s", err, path)
	}
	enc, err := os.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer enc.Close()
	plain, err := age.Decrypt(enc, id)
	if err != nil {
		t.Fatal(err)
	}
	gz2, err := gzip.NewReader(plain)
	if err != nil {
		t.Fatal(err)
	}
	if _, _, err := Import(ctx, st.Pool(), gz2, "from-age", false); err != nil {
		t.Fatal(err)
	}
	if a, b := sums(t, st, ctx, "shop-one"), sums(t, st, ctx, "from-age"); a != b {
		t.Fatalf("age restore differs")
	}
	if left, _ := filepath.Glob(filepath.Join(shopDir, ".tmp-*")); len(left) != 0 {
		t.Fatalf("temp files left: %v", left)
	}
}

func TestPruneKeepsNewest(t *testing.T) {
	dir := t.TempDir()
	for d := 1; d <= 20; d++ {
		if err := os.WriteFile(filepath.Join(dir, fmt.Sprintf("2026-12-%02d.ndjson.gz", d)), []byte("x"), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	other := filepath.Join(dir, "notes.txt")
	_ = os.WriteFile(other, []byte("keep me"), 0o600)
	if err := Prune(dir, DefaultKeep); err != nil {
		t.Fatal(err)
	}
	entries, _ := os.ReadDir(dir)
	if len(entries) != DefaultKeep+1 {
		t.Fatalf("kept %d entries", len(entries))
	}
	if _, err := os.Stat(filepath.Join(dir, "2026-12-06.ndjson.gz")); !os.IsNotExist(err) {
		t.Fatalf("oldest survivor should be 12-07")
	}
	if _, err := os.Stat(filepath.Join(dir, "2026-12-07.ndjson.gz")); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(other); err != nil {
		t.Fatal("foreign file must survive")
	}
}

func TestNextRunAndConfig(t *testing.T) {
	loc := time.FixedZone("T", 5*3600)
	now := time.Date(2026, 12, 18, 3, 39, 59, 0, loc)
	if got := NextRun(now, 3, 40, loc); !got.Equal(time.Date(2026, 12, 18, 3, 40, 0, 0, loc)) {
		t.Fatalf("same day: %v", got)
	}
	now = time.Date(2026, 12, 18, 3, 40, 0, 0, loc)
	if got := NextRun(now, 3, 40, loc); !got.Equal(time.Date(2026, 12, 19, 3, 40, 0, 0, loc)) {
		t.Fatalf("next day: %v", got)
	}
	env := map[string]string{}
	get := func(k string) string { return env[k] }
	if _, on, err := ConfigFromEnv(get); on || err != nil {
		t.Fatalf("disabled by default: %v %v", on, err)
	}
	env["TENANT_BACKUP_DIR"] = "/x"
	cfg, on, err := ConfigFromEnv(get)
	if !on || err != nil || cfg.Hour != 3 || cfg.Minute != 40 || cfg.Keep != 14 {
		t.Fatalf("defaults: %+v %v %v", cfg, on, err)
	}
	env["TENANT_BACKUP_AT"] = "25:00"
	if _, _, err := ConfigFromEnv(get); err == nil {
		t.Fatal("bad time accepted")
	}
	env["TENANT_BACKUP_AT"] = "01:05"
	env["TENANT_BACKUP_AGE_RECIPIENT"] = "nope"
	if _, _, err := ConfigFromEnv(get); err == nil {
		t.Fatal("bad recipient accepted")
	}
}
