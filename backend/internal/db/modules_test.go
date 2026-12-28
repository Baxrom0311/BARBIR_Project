package db

import (
	"context"
	"path/filepath"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func modEv(id, payload string) models.OutboxEvent {
	return models.OutboxEvent{ID: id, EventType: "business_modules", EntityID: "business_modules", Payload: []byte(payload)}
}

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresShopModules(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE shop_modules, shop_features`); err != nil {
		t.Fatal(err)
	}
	bm, features, err := st.GetShopModules(ctx)
	if err != nil || bm != nil || features != nil {
		t.Fatalf("never configured = %+v %s %v", bm, features, err)
	}
	if got := strings.Join(models.EffectiveModules(bm, features), " "); got != "expiry marking nasiya pack_units price_tags reorder suppliers_debt weighed" {
		t.Fatalf("legacy effective = %s", got)
	}
	push(t, st, ctx, "k1",
		modEv("m1", `{"business_type":"shop","modules":{"nasiya":false},"updated_at":"2026-12-28T10:00:00Z"}`),
		ev("f1", "cafe_features", `{"business_type":"shop"}`),
	)
	bm, _, err = st.GetShopModules(ctx)
	if err != nil || bm == nil || bm.BusinessType != "grocery" || bm.Modules["nasiya"] || bm.UpdatedAt != "2026-12-28T10:00:00Z" {
		t.Fatalf("stored = %+v %v", bm, err)
	}
	// an older profile changes nothing and is not relayed
	push(t, st, ctx, "k2", modEv("m0", `{"business_type":"clothing","modules":{},"updated_at":"2026-12-27T10:00:00Z"}`))
	if bm, _, _ = st.GetShopModules(ctx); bm.BusinessType != "grocery" {
		t.Fatalf("stale profile applied: %+v", bm)
	}
	var relayed int
	if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM sync_log WHERE shop_id = $1 AND event_id = 'm0'`, DefaultShop).Scan(&relayed); err != nil || relayed != 0 {
		t.Fatalf("stale profile relayed: %d %v", relayed, err)
	}
	// a newer one wins; a newer kassa's unknown module is kept
	push(t, st, ctx, "k2", modEv("m2", `{"business_type":"building","modules":{"wholesale":false,"teleport":true},"updated_at":"2026-12-28T11:00:00Z"}`))
	bm, features, _ = st.GetShopModules(ctx)
	if bm.BusinessType != "building" || !bm.Modules["teleport"] {
		t.Fatalf("newer profile = %+v", bm)
	}
	if got := strings.Join(models.EffectiveModules(bm, features), " "); got != "delivery nasiya reorder suppliers_debt weighed" {
		t.Fatalf("building effective = %s", got)
	}
	// other shops are untouched
	if other, _, err := st.GetShopModules(WithShop(ctx, "shop-b")); err != nil || other != nil {
		t.Fatalf("shop-b = %+v %v", other, err)
	}
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{modEv("m3", `{"business_type":"bar"}`)})
	if err != nil || len(eff.RejectedIDs) != 1 {
		t.Fatalf("bad profile: %+v %v", eff, err)
	}
}

func TestLocalShopModules(t *testing.T) {
	st, err := OpenLocal(filepath.Join(t.TempDir(), "s.json"))
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	if bm, _, err := st.GetShopModules(ctx); err != nil || bm != nil {
		t.Fatalf("never configured = %+v %v", bm, err)
	}
	eff, err := st.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		modEv("m1", `{"business_type":"clothing","modules":{"nasiya":false},"updated_at":"2026-12-28T10:00:00Z"}`),
		modEv("m0", `{"business_type":"building","updated_at":"2026-12-27T10:00:00Z"}`),
		modEv("bad", `{"business_type":"bar"}`),
	})
	if err != nil || len(eff.RejectedIDs) != 1 || len(eff.AcceptedIDs) != 2 {
		t.Fatalf("push: %+v %v", eff, err)
	}
	bm, _, err := st.GetShopModules(ctx)
	if err != nil || bm == nil || bm.BusinessType != "clothing" || bm.Modules["nasiya"] {
		t.Fatalf("stored = %+v %v", bm, err)
	}
	reopened, err := OpenLocal(st.path)
	if err != nil {
		t.Fatal(err)
	}
	if bm, _, _ := reopened.GetShopModules(ctx); bm == nil || bm.BusinessType != "clothing" {
		t.Fatalf("after reopen = %+v", bm)
	}
	if got := strings.Join(models.EffectiveModules(bm, nil), " "); got != "exchange price_tags seasonal_discounts variants" {
		t.Fatalf("clothing effective = %s", got)
	}
}
