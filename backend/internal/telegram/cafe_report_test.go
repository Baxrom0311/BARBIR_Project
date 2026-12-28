package telegram

import (
	"context"
	"encoding/json"
	"html"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
	"time"
	"unicode/utf8"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

var preRe = regexp.MustCompile(`(?s)<pre>(.*?)</pre>`)

// checkPreAligned: every line of every <pre> block (unescaped) has the same rune width within its block.
func checkPreAligned(t *testing.T, msg string) {
	t.Helper()
	blocks := preRe.FindAllStringSubmatch(msg, -1)
	if len(blocks) == 0 {
		t.Fatalf("no <pre> block in %s", msg)
	}
	for _, b := range blocks {
		lines := strings.Split(strings.TrimRight(html.UnescapeString(b[1]), "\n"), "\n")
		w := utf8.RuneCountInString(lines[0])
		for _, ln := range lines {
			// the hourly chart ends with a free-width count; compare up to it
			if strings.Contains(ln, "█") || strings.HasSuffix(strings.TrimRight(ln, "0123456789"), "  ") {
				continue
			}
			if utf8.RuneCountInString(ln) != w {
				t.Errorf("misaligned line %q (want %d runes) in\n%s", ln, w, b[1])
			}
		}
	}
}

func TestCafePeriod(t *testing.T) {
	// 2025-01-15 20:30 UTC = 2025-01-16 01:30 in Tashkent
	now := time.Date(2025, 1, 15, 20, 30, 0, 0, time.UTC)
	cases := map[string][3]string{
		"":      {"Bugun (16.01.2025)", "2025-01-16", "2025-01-16"},
		"BUGUN": {"Bugun (16.01.2025)", "2025-01-16", "2025-01-16"},
		"kecha": {"Kecha (15.01.2025)", "2025-01-15", "2025-01-15"},
		"hafta": {"Oxirgi 7 kun (10.01–16.01.2025)", "2025-01-10", "2025-01-16"},
	}
	for arg, want := range cases {
		label, from, to, ok := cafePeriod(arg, now)
		if !ok || label != want[0] || from != want[1] || to != want[2] {
			t.Errorf("%q: %q %s..%s %v", arg, label, from, to, ok)
		}
	}
	if _, _, _, ok := cafePeriod("oy", now); ok {
		t.Fatal("unknown period accepted")
	}
}

func TestHourlyChart(t *testing.T) {
	h := make([]int64, 24)
	if hourlyChart(h) != "" {
		t.Fatal("empty chart must be empty")
	}
	h[11], h[12], h[14] = 1, 12, 6
	got := hourlyChart(h)
	want := "<pre>11:00 █            1\n12:00 ████████████ 12\n13:00              0\n14:00 ██████       6\n</pre>"
	if got != want {
		t.Fatalf("chart:\n%s\nwant:\n%s", got, want)
	}
}

func sampleReport() models.CafeReport {
	r := models.CafeReport{CafePeriodStats: models.NewCafePeriodStats("2025-01-15", "2025-01-15")}
	r.Orders, r.RevenueUZS, r.DineIn, r.Takeaway, r.Delivery = 42, 1234000, 20, 15, 7
	r.ServiceChargeUZS = 30000
	r.Hourly[12], r.Hourly[13] = 30, 12
	r.CancelledOrders, r.Refunds, r.RefundsUZS = 1, 2, 56000
	r.BonusEarned, r.BonusSpent = 12000, 5000
	r.WaiterCalls, r.BillCalls = 4, 2
	r.KitchenFailed = 1
	r.FinishCafeReport([]models.CafeTopDish{
		{ProductID: "1", Name: "Lavash <katta> & pishloqli", Qty: 34, RevenueUZS: 952000},
		{ProductID: "2", Name: "Choy", Qty: 50, RevenueUZS: 100000},
		{ProductID: "3", Name: "Kombo O'g'lon", Qty: 3, RevenueUZS: 135000},
	}, map[string]bool{"3": true})
	return r
}

func TestFormatCafeReport(t *testing.T) {
	r := sampleReport()
	got := formatCafeReport("Bugun (15.01.2025)", r, true)
	for _, want := range []string{
		"<b>KAFE HISOBOTI</b> — Bugun (15.01.2025)",
		"Sof tushum: <b>1 234 000 so'm</b>",
		"Buyurtmalar: 42 ta • O'rtacha chek: 29 380 so'm",
		"Zalda: 20 • Olib ketish: 15 • Yetkazib berish: 7",
		"Xizmat haqi: 30 000 so'm",
		"Bekor qilingan: 1 ta • Vozvrat: 2 ta (56 000 so'm)",
		"Oshxona cheki chiqmagan: 1 ta",
		"Bonus: +12 000 yig'ildi • 5 000 sarflandi",
		"Mehmon chaqiruvlari: 6 (ofitsiant 4, hisob 2)",
		" 1 Choy              50     100 000",
		" 1 Lavash &lt;katta…    34     952 000",
		"<b>Kombolar</b>",
		"Eng band soat: 12:00–13:00",
	} {
		if !strings.Contains(got, want) {
			t.Errorf("missing %q in\n%s", want, got)
		}
	}
	if strings.Contains(got, "<katta>") {
		t.Fatal("dish name not escaped")
	}
	checkPreAligned(t, got)
	if n := utf8.RuneCountInString(got); n > maxAlertRunes {
		t.Fatalf("too long: %d", n)
	}
	// a week hides guest calls (kept 48 h only); zero bonus / no failed tickets add no lines
	r.BonusEarned, r.BonusSpent, r.KitchenFailed, r.ServiceChargeUZS = 0, 0, 0, 0
	week := formatCafeReport("Oxirgi 7 kun", r, false)
	for _, no := range []string{"Mehmon", "Bonus", "Oshxona", "Xizmat"} {
		if strings.Contains(week, no) {
			t.Errorf("week shows %q", no)
		}
	}
	empty := formatCafeReport("Kecha", models.CafeReport{CafePeriodStats: models.NewCafePeriodStats("", "")}, true)
	if !strings.Contains(empty, "buyurtmalar yo'q") || strings.Contains(empty, "<pre>") {
		t.Fatalf("empty: %s", empty)
	}
}

func TestFormatDishReports(t *testing.T) {
	reps := []models.CafeDishReport{
		{Name: "Lavash", SalePrice: 28000, Unit: "dona", Stopped: true, Days: []models.CafeDishDay{
			{Day: "2025-01-14", Qty: 12, RevenueUZS: 336000}, {Day: "2025-01-15", Qty: 0}}},
		{Name: "Shashlik & co", SalePrice: 120000, Unit: "kg", Days: []models.CafeDishDay{{Day: "2025-01-15", Qty: 1500, RevenueUZS: 180000}}},
	}
	got := formatDishReports(reps)
	for _, want := range []string{
		"<b>Lavash</b> — 28 000 so'm\nHolati: STOP (bugun tugagan)",
		"14.01      12      336 000",
		"Jami       12      336 000",
		"<b>Shashlik &amp; co</b> — 120 000 so'm / kg\nHolati: sotuvda",
	} {
		if !strings.Contains(got, want) {
			t.Errorf("missing %q in\n%s", want, got)
		}
	}
	checkPreAligned(t, got)
}

func TestFormatCafeDigest(t *testing.T) {
	st := models.NewCafePeriodStats("", "")
	if got := formatCafeDigest(st); !strings.Contains(got, "Buyurtmalar yo'q") {
		t.Fatalf("empty digest: %q", got)
	}
	st.AddOrder(models.OrderDineIn, 0, 50000, 0, "", 13)
	st.AddOrder(models.OrderTakeaway, 0, 30000, 0, "", 13)
	st.Finish([]models.CafeTopDish{{ProductID: "a", Name: "Osh", Qty: 5}, {ProductID: "b", Name: "Choy", Qty: 9},
		{ProductID: "c", Name: "Non", Qty: 2}, {ProductID: "d", Name: "Somsa", Qty: 1}})
	got := formatCafeDigest(st)
	want := "\nKAFE (bugun)\nBuyurtmalar: 2 ta • O'rtacha chek: 40 000 so'm\nEng band soat: 13:00–14:00\n1. Choy — 9 ta\n2. Osh — 5 ta\n3. Non — 2 ta\n"
	if got != want {
		t.Fatalf("digest:\n%q\nwant\n%q", got, want)
	}
}

func TestCafeCommandsInertForShops(t *testing.T) {
	store, err := db.OpenLocal(filepath.Join(t.TempDir(), "b.json"))
	if err != nil {
		t.Fatal(err)
	}
	b := &Bot{store: store}
	ctx := context.Background()
	now := time.Now()
	shopDigest := b.BuildDailyDigest(ctx)
	if shopDigest != FormatDigest(nil, 0, -1) {
		t.Fatalf("shop digest changed: %q", shopDigest)
	}

	if got := b.kafeText(ctx, "", now); got != cafeOnlyHint {
		t.Fatalf("shop /kafe: %q", got)
	}
	if got := b.taomText(ctx, "lavash", now); got != cafeOnlyHint {
		t.Fatalf("shop /taom: %q", got)
	}
	if got := b.startText(ctx); got != startHelp || strings.Contains(got, "/kafe") {
		t.Fatalf("shop /start: %q", got)
	}
	if strings.Contains(shopDigest, "KAFE") {
		t.Fatalf("shop digest: %q", shopDigest)
	}
	if got := b.kafeText(ctx, "yil", now); !strings.HasPrefix(got, "Format:") {
		t.Fatalf("bad arg: %q", got)
	}

	eff, err := store.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		{ID: "f1", EventType: "cafe_features", Payload: json.RawMessage(`{"business_type":"fastfood"}`)},
		{ID: "p1", EventType: "product_upsert", Payload: json.RawMessage(`{"id":"dish","name":"Lavash","barcode":"","sale_price":28000,"track_stock":false}`)},
	})
	if err != nil || len(eff.RejectedIDs) != 0 {
		t.Fatalf("push: %+v %v", eff, err)
	}
	day := now.In(tashkent).Format("2006-01-02")
	created := now.UTC().Format(time.RFC3339)
	eff, err = store.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{{ID: "s1", EventType: "sale", Payload: json.RawMessage(
		`{"id":"c1","shift_id":"sh","total_uzs":56000,"created_at":"` + created + `","items":[{"id":"i1","product_id":"dish","product_name":"Lavash","barcode":"","base_qty":2,"line_total":56000,"line_profit":20000}],` +
			`"cafe":{"id":"o1","order_no":1,"order_day":"` + day + `","order_type":"takeaway","lines":[]}}`)}})
	if err != nil || len(eff.RejectedIDs) != 0 {
		t.Fatalf("push sale: %+v %v", eff, err)
	}
	if got := b.kafeText(ctx, "bugun", now); !strings.Contains(got, "Buyurtmalar: 1 ta • O'rtacha chek: 56 000 so'm") || !strings.Contains(got, "Lavash") {
		t.Fatalf("cafe /kafe: %s", got)
	}
	if got := b.taomText(ctx, "lavash", now); !strings.Contains(got, "<b>Lavash</b> — 28 000 so'm") || !strings.Contains(got, "Jami        2       56 000") {
		t.Fatalf("cafe /taom: %s", got)
	}
	if got := b.taomText(ctx, "yo'q taom", now); !strings.Contains(got, "topilmadi") {
		t.Fatalf("unknown dish: %s", got)
	}
	if got := b.startText(ctx); !strings.Contains(got, "/kafe") || !strings.Contains(got, "/taom") {
		t.Fatalf("cafe /start: %q", got)
	}
	digest := b.BuildDailyDigest(ctx)
	if !strings.HasPrefix(digest, "KUNLIK XULOSA") || !strings.Contains(digest, "KAFE (bugun)") || !strings.Contains(digest, "1. Lavash — 2 ta") {
		t.Fatalf("cafe digest: %q", digest)
	}
}

func TestFormatCafeReportPrepTimes(t *testing.T) {
	r := sampleReport()
	r.Prep = models.CafePrepStats{Count: 31, AvgSec: 485, P90Sec: 1140, Late: 4, SlowestStation: "Gril <1>", SlowestStationAvgSec: 750}
	got := formatCafeReport("Bugun", r, true)
	for _, want := range []string{
		"<b>Oshxona vaqti</b> (31 ta chipta)",
		"O'rtacha: 8 daq 05 s • 90%: 19 daq 00 s",
		"Kechikkan (ekranda qizil): 4 ta",
		"Eng sekin bo'lim: Gril &lt;1&gt; (o'rtacha 12 daq 30 s)",
	} {
		if !strings.Contains(got, want) {
			t.Errorf("missing %q in\n%s", want, got)
		}
	}
	checkPreAligned(t, got)
	r.Prep = models.CafePrepStats{Count: 2, AvgSec: 300, P90Sec: 400}
	got = formatCafeReport("Bugun", r, true)
	if strings.Contains(got, "Kechikkan") || strings.Contains(got, "Eng sekin") || !strings.Contains(got, "(2 ta chipta)") {
		t.Fatalf("no late / no stations:\n%s", got)
	}
	r.Prep = models.CafePrepStats{}
	if got := formatCafeReport("Bugun", r, true); strings.Contains(got, "Oshxona vaqti") {
		t.Fatal("no data must hide the block")
	}
}

func TestKuryerReportFromSyncedStatuses(t *testing.T) {
	store, err := db.OpenLocal(filepath.Join(t.TempDir(), "k.json"))
	if err != nil {
		t.Fatal(err)
	}
	b := &Bot{store: store}
	ctx := context.Background()
	now := time.Now()
	if got := b.kuryerText(ctx, now); got != cafeOnlyHint {
		t.Fatalf("shop /kuryer: %q", got)
	}
	day := now.In(tashkent).Format("2006-01-02")
	created := now.UTC().Format(time.RFC3339)
	sale := func(id string, total int64, fee int, payment string) models.OutboxEvent {
		return models.OutboxEvent{ID: "e" + id, EventType: "sale", Payload: json.RawMessage(
			`{"id":"` + id + `","shift_id":"sh","total_uzs":` + formatInt(total) + `,"created_at":"` + created + `","items":[],` +
				`"cafe":{"id":"o` + id + `","order_no":1,"order_day":"` + day + `","order_type":"delivery","lines":[],` +
				`"delivery":{"phone":"+998 90 123 45 67","address":"Chilonzor","fee_uzs":` + formatInt(int64(fee)) + `,"payment":"` + payment + `"}}}`)}
	}
	status := func(id, saleID, st, courier string) models.OutboxEvent {
		return models.OutboxEvent{ID: id, EventType: "cafe_delivery_status", Payload: json.RawMessage(
			`{"sale_id":"` + saleID + `","status":"` + st + `","courier":"` + courier + `","updated_at":"` + created + `"}`)}
	}
	eff, err := store.ProcessSyncBatch(ctx, "k1", []models.OutboxEvent{
		{ID: "f1", EventType: "cafe_features", Payload: json.RawMessage(`{"business_type":"fastfood","delivery":true}`)},
		sale("d1", 60000, 10000, "cod"),
		sale("d2", 40000, 5000, "cod"),
		sale("d3", 30000, 5000, "paid"),
		status("x1", "d1", "on_way", "Ali <b>"),
		status("x2", "d1", "delivered", ""),
		status("x3", "d2", "on_way", "Ali <b>"),
	})
	if err != nil || len(eff.RejectedIDs) != 0 {
		t.Fatalf("push: %+v %v", eff, err)
	}
	got := b.kuryerText(ctx, now)
	for _, want := range []string{
		"<b>KURYERLAR</b> — Bugun",
		"<b>Kuryersiz (hali yuborilmagan)</b>: 0 ta yetkazdi • 1 ta yo'lda / tayyorlanmoqda",
		"<b>Ali &lt;b&gt;</b>: 1 ta yetkazdi • 1 ta yo'lda / tayyorlanmoqda",
		"  Yetkazish haqi: 15 000 so'm",
		"  Naqd topshirdi: 60 000 so'm",
		"  Topshirishi kerak: 40 000 so'm",
		"Jami: 1 ta yetkazildi • 2 ta ochiq",
		"Naqd (kuryer oladi): 60 000 so'm topshirildi • 40 000 so'm kuryerlarda",
	} {
		if !strings.Contains(got, want) {
			t.Errorf("missing %q in:\n%s", want, got)
		}
	}
	kafe := b.kafeText(ctx, "bugun", now)
	if !strings.Contains(kafe, "Yetkazib berish: 3\nKuryerlar: 1 ta yetkazildi • 2 ta ochiq • kuryerlarda naqd: 40 000 so'm (/kuryer)") {
		t.Fatalf("/kafe courier line:\n%s", kafe)
	}
	if empty := formatCourierReport("Bugun", models.CourierReport{}); !strings.Contains(empty, "yetkazmalar yo'q") {
		t.Fatalf("empty: %q", empty)
	}
	if formatCourierLine(models.CourierReport{}) != "" {
		t.Fatal("no deliveries = no /kafe line")
	}
	if got := b.startText(ctx); !strings.Contains(got, "/kuryer") {
		t.Fatalf("cafe /start: %q", got)
	}
}

func formatInt(n int64) string { return strings.ReplaceAll(formatUZS(n), " ", "") }
