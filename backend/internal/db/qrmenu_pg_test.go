package db

import (
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresQRMenu(t *testing.T) {
	st, ctx := pgTestStore(t)
	if _, err := st.pool.Exec(ctx, `TRUNCATE cafe_config, shop_features`); err != nil {
		t.Fatal(err)
	}
	tok := strings.Repeat("P", 32)
	qr := func(id, token, ts string) models.OutboxEvent {
		return ev(id, "cafe_config", `{"kind":"qr_menu","key":"menu","data":{"token":"`+token+`","title":"Kafe"},"updated_at":"`+ts+`"}`)
	}
	shopA, shopB := WithShop(ctx, "qr-a"), WithShop(ctx, "qr-b")
	eff, err := st.ProcessSyncBatch(shopA, "k1", []models.OutboxEvent{
		ev("f1", "cafe_features", `{"business_type":"cafe","qr_menu":true,"stop_list":true}`),
		ev("p1", "product_upsert", `{"id":"qr-p1","name":"Lavash","category":"Fast-fud","sale_price":28000,"cost_price":17000,"is_active":true}`),
		qr("q1", tok, "2026-12-27T08:00:00Z"),
	})
	if err != nil || len(eff.RejectedIDs) != 0 {
		t.Fatalf("shop A: %v %+v", err, eff)
	}
	// another shop can not take the same token
	eff, err = st.ProcessSyncBatch(shopB, "k2", []models.OutboxEvent{qr("q2", tok, "2026-12-27T09:00:00Z")})
	if err != nil || strings.Join(eff.RejectedIDs, ",") != "q2" {
		t.Fatalf("shop B hijack: %v %+v", err, eff)
	}
	// the same shop re-sends its token (replay / title change): fine
	eff, err = st.ProcessSyncBatch(shopA, "k1", []models.OutboxEvent{qr("q3", tok, "2026-12-27T10:00:00Z")})
	if err != nil || len(eff.RejectedIDs) != 0 {
		t.Fatalf("shop A resend: %v %+v", err, eff)
	}

	src, found, err := st.QRMenuByToken(ctx, tok)
	if err != nil || !found || src.ShopID != "qr-a" || len(src.Products) != 1 || src.Products[0].SalePrice != 28000 {
		t.Fatalf("lookup: %v %v %+v", err, found, src)
	}
	if _, found, err := st.QRMenuByToken(ctx, strings.Repeat("x", 32)); err != nil || found {
		t.Fatalf("unknown token: %v %v", found, err)
	}
}
