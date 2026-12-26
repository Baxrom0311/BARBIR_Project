// Command mockseed fills ONE shop with realistic demo data (13 products, ~90 days of intakes, receipts with split
// payments, a few refunds, daily shifts) through the normal sync path, so the phone catalog, the Tahlil screen and
// the reports have something to show. Every id starts with "mock-" and the device is "mock-seed", so the data is
// recognisable and `-purge` removes it again. Re-running is safe (events are idempotent).
//
//	DATABASE_URL=postgres://... mockseed -shop trial-xxxx            # seed
//	DATABASE_URL=postgres://... mockseed -shop trial-xxxx -purge     # remove
package main

import (
	"context"
	"encoding/json"
	"flag"
	"fmt"
	"log"
	"math"
	"math/rand"
	"os"
	"sort"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

const device = "mock-seed"

var tashkent = time.FixedZone("Asia/Tashkent", 5*3600)

type prod struct {
	id, name, barcode, category string
	pack                        int64
	cost, price                 int64 // per base unit (per kg for weighed)
	weighed                     bool
	lambda                      float64 // mean units/day (grams/day when weighed)
	stopSalesDaysAgo            int     // no sales before this many days ago (0 = never stop)
	startDaysAgo                int     // product exists since (0 = from the start)
	intakeEvery                 int     // restock cadence in days (0 = by reorder point)
	oneShotIntake               int64   // single big intake on the start day, no restocks
	stockoutFrom, stockoutTo    int     // days ago range with no restock (stock-out)
}

var catalog = []prod{
	{id: "mock-p01", name: "Coca-Cola 1.5L", barcode: "4780099900011", category: "Ichimliklar", pack: 6, cost: 9000, price: 12000, lambda: 9},
	{id: "mock-p02", name: "Fanta Apelsin 1L", barcode: "4780099900012", category: "Ichimliklar", pack: 12, cost: 7000, price: 9500, lambda: 3},
	{id: "mock-p03", name: "Pepsi 2L", barcode: "4780099900013", category: "Ichimliklar", pack: 6, cost: 10000, price: 13000, lambda: 4, stockoutFrom: 40, stockoutTo: 31},
	{id: "mock-p04", name: "Chortoq suv 0.5L", barcode: "4780099900014", category: "Ichimliklar", pack: 12, cost: 2500, price: 4000, lambda: 7},
	{id: "mock-p05", name: "Non (tandir)", barcode: "4780099900015", category: "Non mahsulotlari", pack: 1, cost: 2500, price: 4000, lambda: 14, intakeEvery: 1},
	{id: "mock-p06", name: "Sut 1L", barcode: "4780099900016", category: "Sut mahsulotlari", pack: 12, cost: 11000, price: 14000, lambda: 5, intakeEvery: 4},
	{id: "mock-p07", name: "Qatiq 0.5L", barcode: "4780099900017", category: "Sut mahsulotlari", pack: 12, cost: 6000, price: 8000, lambda: 0.6, oneShotIntake: 60, startDaysAgo: 45},
	{id: "mock-p08", name: "Shokolad Alpen Gold", barcode: "4780099900018", category: "Shirinliklar", pack: 20, cost: 8000, price: 11000, lambda: 0.8},
	{id: "mock-p09", name: "Choy Ahmad 100g", barcode: "4780099900019", category: "Choy-qahva", pack: 24, cost: 12000, price: 16000, lambda: 0.5},
	{id: "mock-p10", name: "Mayonez Provansal", barcode: "4780099900020", category: "Yog va souslar", pack: 12, cost: 14000, price: 18000, lambda: 1.2, stopSalesDaysAgo: 70, oneShotIntake: 40},
	{id: "mock-p11", name: "Konserva baliq", barcode: "4780099900021", category: "Konservalar", pack: 24, cost: 9000, price: 12000, lambda: 0.4, startDaysAgo: 10, oneShotIntake: 24},
	{id: "mock-p12", name: "Olma (kg)", barcode: "4780099900022", category: "Mevalar", pack: 1, cost: 9000, price: 14000, weighed: true, lambda: 3500, intakeEvery: 3},
	{id: "mock-p13", name: "Pechenye Oreo", barcode: "4780099900023", category: "Shirinliklar", pack: 24, cost: 5000, price: 5200, lambda: 2},
}

var customers = []string{"Valijon Aliyev", "Dilnoza Karimova", "Sardor Toshmatov", "Madina Yusupova"}

func poisson(r *rand.Rand, l float64) int {
	if l <= 0 {
		return 0
	}
	if l > 30 { // normal approximation for big means (grams/day)
		v := int(math.Round(r.NormFloat64()*math.Sqrt(l) + l))
		if v < 0 {
			return 0
		}
		return v
	}
	L, k, p := math.Exp(-l), 0, 1.0
	for p > L {
		k++
		p *= r.Float64()
	}
	return k - 1
}

func weekdayFactor(w time.Weekday) float64 {
	switch w {
	case time.Friday:
		return 1.25
	case time.Saturday:
		return 1.45
	case time.Sunday:
		return 1.2
	case time.Monday:
		return 0.8
	}
	return 0.95
}

// priceAt returns the sale price on `ago` days before today and the demand multiplier it causes.
func priceAt(p prod, ago int) (int64, float64) {
	if p.id == "mock-p01" { // three price levels for the elasticity estimate
		switch {
		case ago > 45:
			return 12000, 1
		case ago > 23:
			return 11000, 1.3
		default:
			return 12500, 0.88
		}
	}
	return p.price, 1
}

func costAt(p prod, ago int) int64 {
	if p.id == "mock-p01" && ago <= 30 {
		return 9400
	}
	return p.cost
}

type line struct {
	p    prod
	qty  int64
	ago  int
	cost int64
	unit int64
}

func ts(ago int, hour, min int, today time.Time) string {
	d := today.AddDate(0, 0, -ago)
	return time.Date(d.Year(), d.Month(), d.Day(), hour, min, 0, 0, tashkent).UTC().Format(time.RFC3339)
}

func lineTotal(p prod, unit, qty int64) int64 {
	if p.weighed {
		return unit * qty / 1000
	}
	return unit * qty
}

func main() {
	shop := flag.String("shop", "", "shop id to fill (required)")
	days := flag.Int("days", 90, "history length in days")
	purge := flag.Bool("purge", false, "remove the mock data of this shop instead")
	flag.Parse()
	dsn := os.Getenv("DATABASE_URL")
	if *shop == "" || dsn == "" {
		log.Fatal("usage: DATABASE_URL=... mockseed -shop <shop id> [-days 90] [-purge]")
	}
	ctx := context.Background()
	if *purge {
		doPurge(ctx, dsn, *shop)
		return
	}
	st, err := db.Connect(ctx, dsn)
	if err != nil {
		log.Fatal(err)
	}
	defer st.Close()
	sctx := db.WithShop(ctx, *shop)

	now := time.Now().In(tashkent)
	today := time.Date(now.Year(), now.Month(), now.Day(), 0, 0, 0, 0, tashkent)
	r := rand.New(rand.NewSource(20261219))

	var events []models.OutboxEvent
	add := func(id, typ, entity string, payload map[string]any, created string) {
		b, _ := json.Marshal(payload)
		events = append(events, models.OutboxEvent{ID: id, EventType: typ, EntityID: entity, Payload: b, CreatedAt: created})
	}

	// products (stock is NOT in the payload: stock only moves through intakes/sales)
	for _, p := range catalog {
		start := *days
		if p.startDaysAgo > 0 {
			start = p.startDaysAgo
		}
		created := ts(start+1, 9, 0, today)
		add("mock-ev-prod-"+p.id, "product_upsert", p.id, map[string]any{
			"id": p.id, "name": p.name, "barcode": p.barcode, "pack_barcode": nil, "category": p.category,
			"pack_qty": p.pack, "stock_qty": 0, "min_stock_qty": 5, "cost_price": p.cost, "sale_price": p.price,
			"pack_sale_price": nil, "is_marked": false, "is_active": true, "sku": "", "is_weighed": p.weighed,
			"created_at": created, "updated_at": created,
		}, created)
	}

	stock := map[string]int64{}
	var allLines []line
	intakeN, receiptN := 0, 1000
	type dayData struct {
		ago   int
		lines []line
	}
	var perDay []dayData

	for ago := *days; ago >= 0; ago-- {
		date := today.AddDate(0, 0, -ago)
		var dayLines []line
		for _, p := range catalog {
			start := *days
			if p.startDaysAgo > 0 {
				start = p.startDaysAgo
			}
			if ago > start {
				continue
			}
			// --- intake
			doIntake := false
			var qty int64
			switch {
			case p.oneShotIntake > 0:
				if ago == start {
					doIntake, qty = true, p.oneShotIntake*p.pack/p.pack
				}
			case p.intakeEvery > 0:
				if (start-ago)%p.intakeEvery == 0 {
					// top up to a small target: perishables are not stockpiled
					qty = int64(math.Ceil(p.lambda*float64(p.intakeEvery)*1.3)) - stock[p.id]
					if p.pack > 1 && qty > 0 {
						qty = (qty/p.pack + 1) * p.pack
					}
					doIntake = qty > 0
				}
			default:
				reorder := int64(math.Ceil(p.lambda * 6))
				inStockout := p.stockoutFrom > 0 && ago <= p.stockoutFrom && ago >= p.stockoutTo
				if ago == start || (stock[p.id] <= reorder && !inStockout) {
					doIntake = true
					qty = int64(math.Ceil(p.lambda * 21))
					if p.pack > 1 {
						qty = (qty/p.pack + 1) * p.pack
					}
				}
			}
			if doIntake && qty > 0 {
				intakeN++
				created := ts(ago, 8, 0, today)
				unit := costAt(p, ago)
				total := lineTotal(p, unit, qty)
				packs, units := qty/p.pack, qty%p.pack
				if p.weighed || p.pack == 1 {
					packs, units = 0, qty
				}
				paid := total * 7 / 10
				add(fmt.Sprintf("mock-ev-in-%04d", intakeN), "stock_intake", fmt.Sprintf("mock-in-%04d", intakeN), map[string]any{
					"id": fmt.Sprintf("mock-in-%04d", intakeN), "supplier_id": nil, "supplier_name": "Mock Distribyutor",
					"product_id": p.id, "product_name": p.name, "barcode": p.barcode, "packs_qty": packs, "units_qty": units,
					"pack_qty": p.pack, "total_base_qty": qty, "unit_cost": unit, "pack_cost": unit * p.pack,
					"total_cost": total, "paid_uzs": paid, "debt_uzs": total - paid, "notes": "mock",
					"created_by": "Mock", "created_at": created,
				}, created)
				stock[p.id] += qty
			}
			// --- demand (today is only a morning restock: its sales happen live)
			if ago == 0 {
				continue
			}
			if p.stopSalesDaysAgo > 0 && ago < p.stopSalesDaysAgo {
				continue
			}
			price, mult := priceAt(p, ago)
			d := poisson(r, p.lambda*weekdayFactor(date.Weekday())*mult)
			if d == 0 || stock[p.id] <= 0 {
				continue
			}
			// split the day's demand into 1..3 lines (weighed: 300..2500 g each)
			remaining := int64(d)
			for remaining > 0 && stock[p.id] > 0 {
				q := remaining
				if p.weighed {
					q = int64(300 + r.Intn(2200))
				} else if q > 3 {
					q = int64(1 + r.Intn(3))
				}
				if q > remaining {
					q = remaining
				}
				if q > stock[p.id] {
					q = stock[p.id]
				}
				stock[p.id] -= q
				remaining -= q
				dayLines = append(dayLines, line{p: p, qty: q, ago: ago, cost: costAt(p, ago), unit: price})
			}
		}
		if ago > 0 {
			perDay = append(perDay, dayData{ago: ago, lines: dayLines})
			allLines = append(allLines, dayLines...)
		}
	}

	// receipts + shifts
	refundDone := 0
	for _, dd := range perDay {
		r.Shuffle(len(dd.lines), func(i, j int) { dd.lines[i], dd.lines[j] = dd.lines[j], dd.lines[i] })
		var cashS, cardS, debtS, profit, count int64
		shiftID := fmt.Sprintf("mock-shift-%03d", dd.ago)
		for i := 0; i < len(dd.lines); {
			n := 1 + r.Intn(4)
			if i+n > len(dd.lines) {
				n = len(dd.lines) - i
			}
			chunk := dd.lines[i : i+n]
			i += n
			receiptN++
			saleID := fmt.Sprintf("mock-sale-%05d", receiptN)
			created := ts(dd.ago, 9+r.Intn(12), r.Intn(60), today)
			var items []map[string]any
			var subtotal, cost int64
			for k, l := range chunk {
				lt := lineTotal(l.p, l.unit, l.qty)
				lc := lineTotal(l.p, l.cost, l.qty)
				subtotal += lt
				cost += lc
				items = append(items, map[string]any{
					"id": fmt.Sprintf("%s-i%d", saleID, k), "sale_id": saleID, "product_id": l.p.id, "product_name": l.p.name,
					"barcode": l.p.barcode, "sold_as_pack": false, "pack_qty": l.p.pack, "input_qty": l.qty, "base_qty": l.qty,
					"unit_price": l.unit, "unit_cost": l.cost, "line_total": lt, "line_profit": lt - lc, "marking_code": nil,
					"is_weighed": l.p.weighed,
				})
			}
			discount := int64(0)
			if r.Intn(40) == 0 {
				discount = subtotal / 20 / 100 * 100
			}
			total := subtotal - discount
			var cash, card, debt int64
			cust := ""
			switch x := r.Intn(100); {
			case x < 58:
				cash = total
			case x < 85:
				card = total
			case x < 93: // mixed cash + card
				card = total * int64(20+r.Intn(40)) / 100 / 100 * 100
				cash = total - card
			default: // cash + nasiya
				debt = total * int64(30+r.Intn(70)) / 100 / 100 * 100
				cash = total - debt
				cust = customers[r.Intn(len(customers))]
			}
			method := "cash"
			if card > cash && card >= debt {
				method = "card"
			} else if debt > cash && debt > card {
				method = "debt"
			}
			paid := cash + card
			add("mock-ev-"+saleID, "sale", saleID, map[string]any{
				"id": saleID, "receipt_number": receiptN, "shift_id": shiftID, "cashier_name": "Mock kassir",
				"payment_method": method, "customer_name": cust, "subtotal_uzs": subtotal, "discount_uzs": discount,
				"total_uzs": total, "paid_uzs": paid, "change_uzs": 0, "cash_uzs": cash, "card_uzs": card, "debt_uzs": debt,
				"total_cost_uzs": cost, "net_profit_uzs": total - cost, "is_refund": false, "created_at": created,
				"items": items, "kassa_no": 1,
			}, created)
			cashS, cardS, debtS, profit, count = cashS+cash, cardS+card, debtS+debt, profit+total-cost, count+1

			// a couple of refunds (cashier chose how to return the money)
			if refundDone < 3 && dd.ago > 5 && dd.ago < 40 && r.Intn(120) == 0 {
				refundDone++
				rid := fmt.Sprintf("mock-refund-%d", refundDone)
				var ritems []map[string]any
				for k, it := range items {
					c := map[string]any{}
					for kk, vv := range it {
						c[kk] = vv
					}
					c["id"] = fmt.Sprintf("%s-i%d", rid, k)
					c["sale_id"] = rid
					c["line_total"] = -it["line_total"].(int64)
					c["line_profit"] = -it["line_profit"].(int64)
					ritems = append(ritems, c)
				}
				rc := ts(dd.ago, 20, 5, today)
				add("mock-ev-"+rid, "sale", rid, map[string]any{
					"id": rid, "receipt_number": receiptN + 5000 + refundDone, "shift_id": shiftID, "cashier_name": "Mock kassir",
					"payment_method": "cash", "customer_name": "", "subtotal_uzs": -total, "discount_uzs": 0, "total_uzs": -total,
					"paid_uzs": -total, "change_uzs": 0, "cash_uzs": -total, "card_uzs": 0, "debt_uzs": 0,
					"total_cost_uzs": -cost, "net_profit_uzs": -(total - cost), "is_refund": true, "created_at": rc,
					"items": ritems, "kassa_no": 1,
				}, rc)
			}
		}
		if count > 0 {
			closed := ts(dd.ago, 21, 30, today)
			add("mock-ev-"+shiftID, "shift_close", shiftID, map[string]any{
				"id": shiftID, "shift_number": 1000 - dd.ago, "cashier_name": "Mock kassir", "opened_at": ts(dd.ago, 8, 55, today),
				"closed_at": closed, "opening_cash": 0, "expected_cash": cashS, "actual_cash": cashS, "cash_diff": 0,
				"total_cash_sales": cashS, "total_card_sales": cardS, "total_debt_sales": debtS, "total_refunds": 0,
				"total_sales_count": count, "net_profit": profit, "status": "closed", "kassa_no": 1,
			}, closed)
		}
	}

	// intakes must be applied before the sales that consume them: order by created_at (ties: intakes first)
	sort.SliceStable(events, func(i, j int) bool {
		if events[i].CreatedAt != events[j].CreatedAt {
			return events[i].CreatedAt < events[j].CreatedAt
		}
		return events[i].EventType < events[j].EventType // "product_upsert" < "sale" < "shift_close" < "stock_intake" is fine: stock never negative on the server
	})
	// products first, then everything in time order
	sort.SliceStable(events, func(i, j int) bool {
		return (events[i].EventType == "product_upsert") && (events[j].EventType != "product_upsert")
	})

	accepted, rejected := 0, 0
	for i := 0; i < len(events); i += 150 {
		end := i + 150
		if end > len(events) {
			end = len(events)
		}
		eff, err := st.ProcessSyncBatch(sctx, device, events[i:end])
		if err != nil {
			log.Fatalf("batch %d: %v", i/150, err)
		}
		accepted += len(eff.AcceptedIDs)
		rejected += len(eff.RejectedIDs)
	}
	fmt.Printf("shop=%s events=%d accepted=%d rejected=%d products=%d receipts=%d intakes=%d lines=%d\n",
		*shop, len(events), accepted, rejected, len(catalog), receiptN-1000, intakeN, len(allLines))
}

func doPurge(ctx context.Context, dsn, shop string) {
	pool, err := pgxpool.New(ctx, dsn)
	if err != nil {
		log.Fatal(err)
	}
	defer pool.Close()
	stmts := []string{
		`DELETE FROM sale_items WHERE shop_id = $1 AND sale_id LIKE 'mock-%'`,
		`DELETE FROM sales WHERE shop_id = $1 AND id LIKE 'mock-%'`,
		`DELETE FROM shifts WHERE shop_id = $1 AND id LIKE 'mock-%'`,
		`DELETE FROM stock_intakes WHERE shop_id = $1 AND id LIKE 'mock-%'`,
		`DELETE FROM products WHERE shop_id = $1 AND id LIKE 'mock-%'`,
		`DELETE FROM sync_events WHERE shop_id = $1 AND id LIKE 'mock-%'`,
		`DELETE FROM sync_log WHERE shop_id = $1 AND event_id LIKE 'mock-%'`,
	}
	for _, s := range stmts {
		tag, err := pool.Exec(ctx, s, shop)
		if err != nil {
			log.Fatalf("%s: %v", s, err)
		}
		fmt.Printf("%-80s %d\n", s, tag.RowsAffected())
	}
}
