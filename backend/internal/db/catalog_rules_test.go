package db

import (
	"context"
	"encoding/json"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func upsertEv(id, pid, name, barcode, sku string, price int, active bool, ts string) models.OutboxEvent {
	act := "false"
	if active {
		act = "true"
	}
	return ev(id, "product_upsert", `{"id":"`+pid+`","name":"`+name+`","barcode":"`+barcode+`","sku":"`+sku+`","pack_qty":1,"sale_price":`+
		itoa(price)+`,"is_active":`+act+`,"created_at":"2026-12-20T00:00:00Z","updated_at":"`+ts+`"}`)
}

func productByID(t *testing.T, ls *LocalStore, id string) (models.Product, bool) {
	t.Helper()
	ls.mu.RLock()
	defer ls.mu.RUnlock()
	p, ok := ls.data.Products[id]
	return p, ok
}

func TestLocalStaleProductEditLoses(t *testing.T) {
	ctx := context.Background()
	ls := openLocalT(t)
	if _, err := ls.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		upsertEv("u1", "p1", "Cola", "111", "", 9000, true, "2026-12-20T11:00:00Z"),
	}); err != nil {
		t.Fatal(err)
	}
	// kassa 2 was offline: its older edit arrives later and must lose, and must not be relayed
	if _, err := ls.ProcessSyncBatch(ctx, "k2", []models.OutboxEvent{
		upsertEv("u2", "p1", "Cola", "111", "", 8000, true, "2026-12-20T10:00:00Z"),
	}); err != nil {
		t.Fatal(err)
	}
	if p, _ := productByID(t, ls, "p1"); p.SalePrice != 9000 {
		t.Fatalf("stale edit overwrote the newer price: %d", p.SalePrice)
	}
	pull, err := ls.PullEvents(ctx, "k3", 0, 100)
	if err != nil || len(pull.Events) != 1 || pull.Events[0].EventID != "u1" {
		t.Fatalf("a lost edit must not be relayed: %+v %v", pull, err)
	}

	// newer deactivation, then a stale is_active:true (phone with an old cache) must not undelete
	if _, err := ls.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		upsertEv("u3", "p1", "Cola", "111", "", 9000, false, "2026-12-20T12:00:00Z"),
		upsertEv("u4", "p1", "Cola", "111", "", 9100, true, "2026-12-20T11:30:00Z"),
	}); err != nil {
		t.Fatal(err)
	}
	if p, _ := productByID(t, ls, "p1"); p.IsActive || p.SalePrice != 9000 {
		t.Fatalf("stale is_active:true undeleted the product: %+v", p)
	}
	// a genuinely newer edit still applies
	if _, err := ls.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		upsertEv("u5", "p1", "Cola", "111", "", 9500, true, "2026-12-20T13:00:00Z"),
	}); err != nil {
		t.Fatal(err)
	}
	if p, _ := productByID(t, ls, "p1"); !p.IsActive || p.SalePrice != 9500 {
		t.Fatalf("newer edit rejected: %+v", p)
	}
}

func TestLocalSKUCollisionGetsSuffixAndIsRelayed(t *testing.T) {
	ctx := context.Background()
	ls := openLocalT(t)
	if _, err := ls.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		upsertEv("a1", "pa", "Olma", "1001", "879", 100, true, "2026-12-20T10:00:00Z"),
	}); err != nil {
		t.Fatal(err)
	}
	if _, err := ls.ProcessSyncBatch(ctx, "k2", []models.OutboxEvent{
		upsertEv("b1", "pb", "Anor", "1002", "879", 100, true, "2026-12-20T10:00:01Z"),
		upsertEv("c1", "pc", "Nok", "1003", "879", 100, true, "2026-12-20T10:00:02Z"),
		upsertEv("d1", "pd", "Uzum", "1004", "A1", 100, true, "2026-12-20T10:00:03Z"),
		upsertEv("e1", "pe", "Behi", "1005", "a1", 100, true, "2026-12-20T10:00:04Z"), // case-insensitive
	}); err != nil {
		t.Fatal(err)
	}
	want := map[string]string{"pa": "879", "pb": "879-2", "pc": "879-3", "pd": "A1", "pe": "a1-2"}
	for id, sku := range want {
		if p, _ := productByID(t, ls, id); p.SKU != sku {
			t.Errorf("%s sku = %q, want %q", id, p.SKU, sku)
		}
	}
	pull, err := ls.PullEvents(ctx, "k3", 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	var seen bool
	for _, e := range pull.Events {
		if e.EventID != "b1" {
			continue
		}
		seen = true
		var m map[string]any
		if err := json.Unmarshal(e.Payload, &m); err != nil {
			t.Fatal(err)
		}
		if m["sku"] != "879-2" || m["sku_requested"] != "879" || m["sku_conflict"] != true {
			t.Fatalf("relayed payload must carry the final sku and the conflict flag: %s", e.Payload)
		}
	}
	if !seen {
		t.Fatal("conflicting upsert was not relayed")
	}

	// the same product resending its own SKU is not a conflict; an inactive product does not hold an SKU
	if _, err := ls.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		upsertEv("a2", "pa", "Olma", "1001", "879", 120, true, "2026-12-20T11:00:00Z"),
		upsertEv("a3", "pa", "Olma", "1001", "879", 120, false, "2026-12-20T12:00:00Z"),
		upsertEv("f1", "pf", "Shaftoli", "1006", "879", 100, true, "2026-12-20T12:30:00Z"),
	}); err != nil {
		t.Fatal(err)
	}
	if p, _ := productByID(t, ls, "pa"); p.SKU != "879" {
		t.Errorf("own SKU must not be renamed: %q", p.SKU)
	}
	if p, _ := productByID(t, ls, "pf"); p.SKU != "879" {
		t.Errorf("SKU of an inactive product must be free: %q", p.SKU)
	}
	// an upsert without a sku field never touches the SKU rule
	if _, err := ls.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		ev("g1", "product_upsert", `{"id":"pg","name":"Gilos","barcode":"1007","pack_qty":1,"sale_price":1,"created_at":"x","updated_at":"x"}`),
	}); err != nil {
		t.Fatal(err)
	}
}

func TestUniqueSKUFallsBackToProductID(t *testing.T) {
	always := func(string) (bool, error) { return true, nil }
	got, changed, err := uniqueSKU("7", "pid1", always)
	if err != nil || !changed || got != "7-pid1" {
		t.Fatalf("got %q %v %v", got, changed, err)
	}
	taken := func(c string) (bool, error) { return c == "7" || c == "7-2", nil }
	got, changed, _ = uniqueSKU("7", "pid1", taken)
	if got != "7-3" || !changed {
		t.Fatalf("got %q %v", got, changed)
	}
	got, changed, _ = uniqueSKU("8", "pid1", taken)
	if got != "8" || changed {
		t.Fatalf("a free SKU must stay: %q %v", got, changed)
	}
}

func TestSkuNeedsCheck(t *testing.T) {
	set := productUpsertFlags{skuSet: true}
	if !skuNeedsCheck(set, "879", true) || skuNeedsCheck(set, "  ", true) || skuNeedsCheck(productUpsertFlags{}, "879", true) {
		t.Fatal("check only for a non-empty sku that was sent")
	}
	if skuNeedsCheck(productUpsertFlags{skuSet: true, activeSet: true}, "879", false) {
		t.Fatal("an explicit deactivation never collides")
	}
}

func TestWithSKUConflict(t *testing.T) {
	out, ok := withSKUConflict([]byte(`{"id":"p1","sku":"879"}`), "879-2", "879")
	if !ok {
		t.Fatal("not ok")
	}
	var m map[string]any
	_ = json.Unmarshal(out, &m)
	if m["sku"] != "879-2" || m["sku_requested"] != "879" || m["sku_conflict"] != true || m["id"] != "p1" {
		t.Fatalf("payload: %s", out)
	}
	if _, ok := withSKUConflict([]byte(`[1]`), "a", "b"); ok {
		t.Fatal("non-object payload must be refused")
	}
}

func TestLocalListProductsPageKeyset(t *testing.T) {
	ctx := context.Background()
	ls := openLocalT(t)
	var evs []models.OutboxEvent
	for i, n := range []string{"Banan", "Anor", "Cola", "Anor", "Dulona"} { // two products share a name
		id := "p" + itoa(i)
		evs = append(evs, upsertEv("e"+id, id, n, "20"+itoa(i), "", 100, true, "2026-12-20T10:00:00Z"))
	}
	if _, err := ls.ProcessSyncBatch(ctx, "k1", evs); err != nil {
		t.Fatal(err)
	}
	var names []string
	afterName, afterID := "", ""
	for page := 0; page < 10; page++ {
		items, err := ls.ListProductsPage(ctx, "", 2, afterName, afterID)
		if err != nil {
			t.Fatal(err)
		}
		if len(items) == 0 {
			break
		}
		for _, p := range items {
			names = append(names, p.Name+":"+p.ID)
		}
		last := items[len(items)-1]
		afterName, afterID = last.Name, last.ID
	}
	if got := strings.Join(names, ","); got != "Anor:p1,Anor:p3,Banan:p0,Cola:p2,Dulona:p4" {
		t.Fatalf("paged order/coverage: %s", got)
	}
	if !ProductAfter("B", "1", "A", "9") || ProductAfter("A", "1", "A", "1") || !ProductAfter("A", "2", "A", "1") {
		t.Fatal("ProductAfter")
	}
}
