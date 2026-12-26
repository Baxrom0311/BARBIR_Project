package db

import (
	"context"
	"path/filepath"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Stockless rule (same as the desktop's cafe_stockless_enabled): a track_stock = false product skips stock only when
// the shop's profile is fastfood|cafe AND sell_without_stock. A shop (no profile, or one that went back to shop)
// moves stock for every product, so the server never drifts from its kassas.
type stocklessCase struct {
	name      string
	features  string // "" = no profile pushed
	stockless bool
}

var stocklessCases = []stocklessCase{
	{"no profile", "", false},
	{"shop after cafe trial", `{"business_type":"shop","sell_without_stock":true}`, false},
	{"cafe without sell_without_stock", `{"business_type":"cafe","sell_without_stock":false}`, false},
	{"fastfood without the switch", `{"business_type":"fastfood"}`, false},
	{"cafe with sell_without_stock", `{"business_type":"cafe","sell_without_stock":true}`, true},
	{"fastfood with sell_without_stock", `{"business_type":"fastfood","sell_without_stock":true}`, true},
}

// stocklessEvents: dish (track_stock=false) +5 then sold twice and refunded once; "late" is sold before its
// product_upsert (parked move); "dish0" is a track_stock=false product at 0 stock (low stock in a shop).
func stocklessEvents(c stocklessCase) []models.OutboxEvent {
	evs := []models.OutboxEvent{}
	if c.features != "" {
		evs = append(evs, ev("f", "cafe_features", c.features))
	}
	return append(evs,
		ev("sl-late-sale", "sale", cafeSale("sl-s0", "sh", 1, `{"id":"sl-i0","product_id":"late","barcode":"","base_qty":3}`, "")),
		ev("sl-p1", "product_upsert", `{"id":"dish","name":"Lavash","barcode":"","sale_price":30000,"min_stock_qty":1,"track_stock":false}`),
		ev("sl-p2", "product_upsert", `{"id":"dish0","name":"Somsa","barcode":"","sale_price":9000,"track_stock":false}`),
		ev("sl-p3", "product_upsert", `{"id":"late","name":"Shashlik","barcode":"","sale_price":20000,"track_stock":false}`),
		ev("sl-a1", "stock_adjust", `{"id":"sl-adj1","product_id":"dish","delta_base":5,"reason":"initial"}`),
		ev("sl-s1", "sale", cafeSale("sl-s1", "sh", 1, `{"id":"sl-i1","product_id":"dish","base_qty":2}`, "")),
		ev("sl-s2", "sale", cafeSale("sl-s2", "sh", 1, `{"id":"sl-i2","product_id":"dish","base_qty":3}`, "")),
		ev("sl-r1", "sale", `{"id":"sl-r1","shift_id":"sh","total_uzs":-1,"is_refund":true,"created_at":"`+nowISO()+
			`","items":[{"id":"sl-ri1","product_id":"dish","base_qty":1}]}`),
	)
}

type stocklessWant struct{ dish, late int64 }

func wantStockless(c stocklessCase) stocklessWant {
	if c.stockless {
		return stocklessWant{dish: 5, late: 0}
	}
	return stocklessWant{dish: 5 - 2 - 3 + 1, late: -3}
}

func checkStocklessLow(t *testing.T, c stocklessCase, eff *SyncEffects, low []models.Product) {
	t.Helper()
	dishAlert := false
	for _, p := range eff.LowStock {
		if p.ID == "dish" {
			dishAlert = true
		}
	}
	if dishAlert == c.stockless {
		t.Fatalf("dish low-stock alert = %v (stockless=%v)", dishAlert, c.stockless)
	}
	listed := false
	for _, p := range low {
		if p.ID == "dish0" {
			listed = true
		}
	}
	if listed == c.stockless {
		t.Fatalf("dish0 in /kam = %v (stockless=%v)", listed, c.stockless)
	}
}

func TestLocalStocklessFollowsShopFeatures(t *testing.T) {
	for _, c := range stocklessCases {
		t.Run(c.name, func(t *testing.T) {
			st, err := OpenLocal(filepath.Join(t.TempDir(), "s.json"))
			if err != nil {
				t.Fatal(err)
			}
			ctx := context.Background()
			eff, err := st.ProcessSyncBatch(ctx, "k1", stocklessEvents(c))
			if err != nil || len(eff.RejectedIDs) != 0 {
				t.Fatalf("push: %+v %v", eff, err)
			}
			want := wantStockless(c)
			if got := st.data.Products["dish"].StockQty; got != want.dish {
				t.Fatalf("dish stock = %d, want %d", got, want.dish)
			}
			// The file store has no parked moves (an unknown product's sale is dropped): late stays 0.
			if got := st.data.Products["late"].StockQty; got != 0 {
				t.Fatalf("late stock = %d", got)
			}
			low, err := st.GetLowStockProducts(ctx)
			if err != nil {
				t.Fatal(err)
			}
			checkStocklessLow(t, c, eff, low)
		})
	}
}

// Runs only when BARIBR_TEST_DATABASE_URL points at a disposable PostgreSQL database.
func TestPostgresStocklessFollowsShopFeatures(t *testing.T) {
	for _, c := range stocklessCases {
		t.Run(c.name, func(t *testing.T) {
			st, ctx := pgTestStore(t)
			if _, err := st.pool.Exec(ctx, `TRUNCATE shop_features`); err != nil {
				t.Fatal(err)
			}
			eff := push(t, st, ctx, "k1", stocklessEvents(c)...)
			want := wantStockless(c)
			var dish, late int64
			if err := st.pool.QueryRow(ctx, `SELECT stock_qty FROM products WHERE shop_id='default' AND id='dish'`).Scan(&dish); err != nil {
				t.Fatal(err)
			}
			if err := st.pool.QueryRow(ctx, `SELECT stock_qty FROM products WHERE shop_id='default' AND id='late'`).Scan(&late); err != nil {
				t.Fatal(err)
			}
			if dish != want.dish || late != want.late {
				t.Fatalf("dish=%d late=%d, want %+v", dish, late, want)
			}
			var parked int
			if err := st.pool.QueryRow(ctx, `SELECT COUNT(*) FROM pending_stock_moves`).Scan(&parked); err != nil || parked != 0 {
				t.Fatalf("parked moves left: %d %v", parked, err)
			}
			low, err := st.GetLowStockProducts(ctx)
			if err != nil {
				t.Fatal(err)
			}
			checkStocklessLow(t, c, eff, low)
		})
	}
}

func TestStocklessEnabledProfile(t *testing.T) {
	for _, c := range stocklessCases {
		if got := models.StocklessEnabled([]byte(c.features)); got != c.stockless {
			t.Errorf("%s: StocklessEnabled = %v", c.name, got)
		}
	}
	if models.StocklessEnabled([]byte(`{"business_type":"cafe","sell_without_stock":"true"}`)) {
		t.Error("a non-bool sell_without_stock must not enable stockless (the kassa cannot read it either)")
	}
}
