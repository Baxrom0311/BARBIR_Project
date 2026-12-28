package telegram

import (
	"context"
	"encoding/json"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

// fakeAlertStore is the JSON store (for the shop profile) plus an in-memory CafeAlertStore with injected facts.
type fakeAlertStore struct {
	*db.LocalStore
	settings models.CafeAlertSettings
	facts    models.CafeAlertFacts
	sent     map[string]time.Time
	lastQ    models.CafeAlertQuery
}

func (f *fakeAlertStore) GetCafeAlertSettings(context.Context) (models.CafeAlertSettings, error) {
	return f.settings, nil
}

func (f *fakeAlertStore) SetCafeAlertSettings(_ context.Context, s models.CafeAlertSettings, now time.Time) (models.CafeAlertSettings, error) {
	s = s.Clamped()
	switch {
	case !s.Enabled:
		s.EnabledAt = time.Time{}
	case !f.settings.Enabled:
		s.EnabledAt = now.UTC()
	default:
		s.EnabledAt = f.settings.EnabledAt
	}
	f.settings = s
	return s, nil
}

func (f *fakeAlertStore) CafeAlertFacts(_ context.Context, q models.CafeAlertQuery) (models.CafeAlertFacts, error) {
	f.lastQ = q
	return f.facts, nil
}

func (f *fakeAlertStore) CafeAlertsSent(_ context.Context, keys []string) (map[string]bool, error) {
	out := map[string]bool{}
	for _, k := range keys {
		if _, ok := f.sent[k]; ok {
			out[k] = true
		}
	}
	return out, nil
}

func (f *fakeAlertStore) ClaimCafeAlerts(_ context.Context, keys []string, now time.Time) ([]string, error) {
	var out []string
	for _, k := range keys {
		if _, ok := f.sent[k]; !ok {
			f.sent[k] = now
			out = append(out, k)
		}
	}
	return out, nil
}

func (f *fakeAlertStore) PruneCafeAlerts(_ context.Context, cutoff time.Time) error {
	for k, t := range f.sent {
		if t.Before(cutoff) {
			delete(f.sent, k)
		}
	}
	return nil
}

var _ db.CafeAlertStore = (*fakeAlertStore)(nil)

func newFakeAlertStore(t *testing.T, businessType string) *fakeAlertStore {
	t.Helper()
	ls, err := db.OpenLocal(filepath.Join(t.TempDir(), "a.json"))
	if err != nil {
		t.Fatal(err)
	}
	if businessType != "" {
		eff, err := ls.ProcessSyncBatch(context.Background(), "k1", []models.OutboxEvent{
			{ID: "f1", EventType: "cafe_features", Payload: json.RawMessage(`{"business_type":"` + businessType + `"}`)},
		})
		if err != nil || len(eff.RejectedIDs) != 0 {
			t.Fatalf("features: %+v %v", eff, err)
		}
	}
	s := models.DefaultCafeAlertSettings()
	return &fakeAlertStore{LocalStore: ls, settings: s, sent: map[string]time.Time{}}
}

var alertNow = time.Date(2026, 12, 28, 9, 0, 30, 0, time.UTC)

func lines(items []alertItem) string {
	var out []string
	for _, it := range items {
		out = append(out, it.line)
	}
	return strings.Join(out, "\n")
}

func TestRefundAlertRule(t *testing.T) {
	s := models.DefaultCafeAlertSettings()
	refunds := []models.AlertRefund{
		// the spec example: kitchen sent, fully refunded
		{SaleID: "r1", Cashier: "Aziz", ReceiptNo: 40, AmountUZS: 85000, HasOrder: true, OrderNo: 12, KitchenSent: true, OrderUZS: 85000, RefundedUZS: 85000},
		// small, kitchen sent (screen): alerts
		{SaleID: "r2", Cashier: "Aziz", AmountUZS: 5000, HasOrder: true, OrderNo: 13, TableLabel: "Stol <4>", KitchenSent: true, OrderUZS: 20000, RefundedUZS: 5000},
		// small, not sent: silent
		{SaleID: "r3", Cashier: "Aziz", AmountUZS: 5000, HasOrder: true, OrderNo: 14},
		// big, unlinked: alerts with the receipt number, escaped cashier
		{SaleID: "r4", Cashier: "<b>Ali</b>", ReceiptNo: 7, AmountUZS: 50000},
	}
	got := refundAlerts(s, refunds)
	want := "⚠️ Vozvrat: #12, 85 000 so'm, kassir Aziz, oshxonaga yuborilgan edi — buyurtma to'liq bekor qilindi\n" +
		"⚠️ Vozvrat: #13 (Stol &lt;4&gt;), 5 000 so'm, kassir Aziz, oshxonaga yuborilgan edi\n" +
		"⚠️ Vozvrat: chek #7, 50 000 so'm, kassir &lt;b&gt;Ali&lt;/b&gt;"
	if lines(got) != want {
		t.Fatalf("got:\n%s\nwant:\n%s", lines(got), want)
	}
	if got[0].key != "refund:r1" || got[2].key != "refund:r4" {
		t.Fatalf("keys = %+v", got)
	}
	// sum threshold off: only kitchen-sent refunds
	s.RefundMinUZS = 0
	if got := refundAlerts(s, refunds); len(got) != 2 {
		t.Fatalf("threshold off = %+v", got)
	}
}

func TestShiftRefundsAlertRule(t *testing.T) {
	s := models.DefaultCafeAlertSettings() // 3 refunds or 20% (min 10 sales, 2 refunds)
	cases := []struct {
		r    models.AlertShiftRefunds
		want bool
	}{
		{models.AlertShiftRefunds{Refunds: 3, Sales: 100}, true},
		{models.AlertShiftRefunds{Refunds: 2, Sales: 100}, false},
		{models.AlertShiftRefunds{Refunds: 2, Sales: 10}, true},  // 20%
		{models.AlertShiftRefunds{Refunds: 2, Sales: 11}, false}, // 18%
		{models.AlertShiftRefunds{Refunds: 2, Sales: 5}, false},  // too few sales for the share rule
		{models.AlertShiftRefunds{Refunds: 1, Sales: 1}, false},
	}
	for i, c := range cases {
		if got := shiftRefundsAlert(s, c.r); got != c.want {
			t.Errorf("case %d %+v: %v", i, c.r, got)
		}
	}
	s.ShiftRefunds, s.ShiftRefundPct = 0, 0
	if shiftRefundsAlert(s, models.AlertShiftRefunds{Refunds: 50, Sales: 50}) {
		t.Fatal("rule off still alerts")
	}
	got := shiftAlerts(models.DefaultCafeAlertSettings(), []models.AlertShiftRefunds{
		{ShiftID: "sh1", Cashier: "Aziz", Refunds: 3, Sales: 9, RefundsUZS: 100000},
		{ShiftID: "sh2", Cashier: "Bek", Refunds: 1, Sales: 9},
	})
	if len(got) != 1 || got[0].key != "shift:sh1:Aziz" ||
		got[0].line != "🔁 Ko'p vozvrat: kassir Aziz — smenada 3 ta vozvrat (100 000 so'm), 9 ta sotuvga" {
		t.Fatalf("got %+v", got)
	}
}

func TestLateCallCODDiscountLines(t *testing.T) {
	late := lateAlerts([]models.AlertLateTicket{{ID: "t1", OrderNo: 21, Station: "Gril", PrepSec: 2000, LateAfterSec: 900}, {ID: "t2", PrepSec: 1900, LateAfterSec: 900}})
	if lines(late) != "#21 Gril — 33 daq 20 s (chegara 15 daq 00 s)\nchipta — 31 daq 40 s (chegara 15 daq 00 s)" || late[0].key != "late:t1" {
		t.Fatalf("late = %q", lines(late))
	}
	calls := callAlerts([]models.AlertCall{
		{ID: "c1", TableLabel: "Stol 5", Kind: "waiter", CreatedAt: alertNow.Add(-7 * time.Minute)},
		{ID: "c2", TableLabel: "", Kind: "bill", CreatedAt: alertNow.Add(-6 * time.Minute)},
	}, alertNow)
	if lines(calls) != "🔔 Javobsiz chaqiruv: Stol 5 — ofitsiant chaqirdi, 7 daqiqa oldin\n🔔 Javobsiz chaqiruv: Stol — hisob so'radi, 6 daqiqa oldin" || calls[1].key != "call:c2" {
		t.Fatalf("calls = %q", lines(calls))
	}
	cod := codAlerts([]models.AlertCOD{{OrderID: "o1", OrderNo: 30, Courier: "Ali", TotalUZS: 120000, Since: alertNow.Add(-150 * time.Minute)}}, alertNow)
	if lines(cod) != "🛵 Kuryerda naqd: #30, 120 000 so'm, kuryer Ali, 2 soat 30 daqiqa dan beri qaytmadi" || cod[0].key != "cod:o1" {
		t.Fatalf("cod = %q", lines(cod))
	}
	s := models.DefaultCafeAlertSettings()
	disc := discountAlerts(s, []models.AlertDiscount{
		{SaleID: "d1", Cashier: "Aziz", ReceiptNo: 17, SubtotalUZS: 200000, DiscountUZS: 60000, BonusUZS: 20000},
		{SaleID: "d2", Cashier: "Aziz", ReceiptNo: 18, OrderNo: 5, SubtotalUZS: 100000, DiscountUZS: 50000},
		{SaleID: "d3", ReceiptNo: 19, SubtotalUZS: 100000, DiscountUZS: 49999},
	})
	if lines(disc) != "💸 Katta chegirma: chek #17, 60 000 so'm (qo'lda 40 000 + bonus 20 000), 30%, kassir Aziz\n💸 Katta chegirma: #5, 50 000 so'm, 50%, kassir Aziz" ||
		disc[0].key != "discount:d1" {
		t.Fatalf("discounts = %q", lines(disc))
	}
	s.DiscountMinUZS = 0
	if discountAlerts(s, []models.AlertDiscount{{SaleID: "d1", DiscountUZS: 1e6}}) != nil {
		t.Fatal("discount rule off still alerts")
	}
}

func TestFmtSpan(t *testing.T) {
	for d, want := range map[time.Duration]string{
		-time.Minute: "0 daqiqa", 7 * time.Minute: "7 daqiqa", 2 * time.Hour: "2 soat", 130 * time.Minute: "2 soat 10 daqiqa",
	} {
		if got := fmtSpan(d); got != want {
			t.Errorf("%v: %q want %q", d, got, want)
		}
	}
}

func TestCafeAlertQuery(t *testing.T) {
	s := models.DefaultCafeAlertSettings()
	s.Enabled = true
	s.EnabledAt = alertNow.Add(-30 * time.Minute)
	q := cafeAlertQuery(s, alertNow)
	if !q.Since.Equal(s.EnabledAt) || !q.Refunds || !q.Shifts || q.LateFactor != 2 || q.DiscountMinUZS != 50000 {
		t.Fatalf("q = %+v", q)
	}
	if !q.Calls || !q.CallsSince.Equal(s.EnabledAt) || !q.CallsBefore.Equal(alertNow.Add(-5*time.Minute)) {
		t.Fatalf("calls q = %+v", q)
	}
	// COD ignores enabled_at: couriers already out count
	if !q.COD || !q.CODSince.Equal(alertNow.Add(-24*time.Hour)) || !q.CODBefore.Equal(alertNow.Add(-2*time.Hour)) {
		t.Fatalf("cod q = %+v", q)
	}
	// long enabled: the lookback bounds it
	s.EnabledAt = alertNow.Add(-72 * time.Hour)
	q = cafeAlertQuery(s, alertNow)
	if !q.Since.Equal(alertNow.Add(-models.AlertEventLookback)) || !q.CallsSince.Equal(alertNow.Add(-models.AlertCallLookback)) {
		t.Fatalf("lookback q = %+v", q)
	}
	s.ShiftRefunds, s.ShiftRefundPct, s.CallAckMin, s.CODMinutes, s.LateFactor, s.DiscountMinUZS = 0, 0, 0, 0, 0, 0
	q = cafeAlertQuery(s, alertNow)
	if q.Shifts || q.Calls || q.COD || q.LateFactor != 0 || q.DiscountMinUZS != 0 || !q.Refunds {
		t.Fatalf("rules off q = %+v", q)
	}
}

func sampleFacts() models.CafeAlertFacts {
	return models.CafeAlertFacts{
		Refunds: []models.AlertRefund{{SaleID: "r1", Cashier: "Aziz", AmountUZS: 85000, HasOrder: true, OrderNo: 12, KitchenSent: true}},
		Calls:   []models.AlertCall{{ID: "c1", TableLabel: "Stol 5", Kind: "waiter", CreatedAt: alertNow.Add(-7 * time.Minute)}},
		Late:    []models.AlertLateTicket{{ID: "t1", OrderNo: 21, PrepSec: 2000, LateAfterSec: 900}},
	}
}

func TestCafeAlertCheckDedupe(t *testing.T) {
	fs := newFakeAlertStore(t, "cafe")
	b := &Bot{store: fs}
	ctx := context.Background()

	// off by default: nothing, no query
	fs.facts = sampleFacts()
	if msg, err := b.cafeAlertCheck(ctx, fs, alertNow, nil); err != nil || msg != "" {
		t.Fatalf("off: %q %v", msg, err)
	}
	if _, err := fs.SetCafeAlertSettings(ctx, models.CafeAlertSettings{Enabled: true, RefundMinUZS: 50000, LateFactor: 2, CallAckMin: 5}, alertNow.Add(-time.Hour)); err != nil {
		t.Fatal(err)
	}
	msg, err := b.cafeAlertCheck(ctx, fs, alertNow, nil)
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{"<b>NAZORAT</b>", "⚠️ Vozvrat: #12, 85 000 so'm, kassir Aziz, oshxonaga yuborilgan edi",
		"🔔 Javobsiz chaqiruv: Stol 5", "🍳 Oshxona juda kechikdi: 1 ta chipta", "• #21 — 33 daq 20 s"} {
		if !strings.Contains(msg, want) {
			t.Errorf("missing %q in\n%s", want, msg)
		}
	}
	// same facts again: deduplicated
	if msg, err := b.cafeAlertCheck(ctx, fs, alertNow.Add(time.Minute), nil); err != nil || msg != "" {
		t.Fatalf("repeat: %q %v", msg, err)
	}
	// a new refund appears: only it is sent
	fs.facts.Refunds = append(fs.facts.Refunds, models.AlertRefund{SaleID: "r2", ReceiptNo: 9, AmountUZS: 70000})
	msg, err = b.cafeAlertCheck(ctx, fs, alertNow.Add(2*time.Minute), nil)
	if err != nil || !strings.Contains(msg, "chek #9, 70 000 so'm") || strings.Contains(msg, "#12") || strings.Contains(msg, "Stol 5") {
		t.Fatalf("new refund: %q %v", msg, err)
	}
}

func TestCafeAlertLateBatchCooldown(t *testing.T) {
	fs := newFakeAlertStore(t, "fastfood")
	b := &Bot{store: fs}
	ctx := context.Background()
	fs.settings.Enabled, fs.settings.EnabledAt = true, alertNow.Add(-time.Hour)
	fs.facts.Late = []models.AlertLateTicket{{ID: "t1", OrderNo: 1, PrepSec: 2000, LateAfterSec: 900}}
	start := time.Date(2026, 12, 28, 9, 0, 0, 0, time.UTC) // a window boundary
	if msg, _ := b.cafeAlertCheck(ctx, fs, start, nil); !strings.Contains(msg, "1 ta chipta") {
		t.Fatalf("first summary: %q", msg)
	}
	// two more late tickets in the same 15-minute window: they wait
	fs.facts.Late = append(fs.facts.Late, models.AlertLateTicket{ID: "t2", OrderNo: 2, PrepSec: 2000, LateAfterSec: 900},
		models.AlertLateTicket{ID: "t3", OrderNo: 3, PrepSec: 2000, LateAfterSec: 900})
	if msg, _ := b.cafeAlertCheck(ctx, fs, start.Add(5*time.Minute), nil); msg != "" {
		t.Fatalf("inside the window: %q", msg)
	}
	if _, ok := fs.sent["late:t2"]; ok {
		t.Fatal("waiting ticket was claimed")
	}
	// next window: one summary with both
	msg, _ := b.cafeAlertCheck(ctx, fs, start.Add(15*time.Minute), nil)
	if !strings.Contains(msg, "2 ta chipta") || !strings.Contains(msg, "#2") || !strings.Contains(msg, "#3") || strings.Contains(msg, "#1 ") {
		t.Fatalf("next window: %q", msg)
	}
	// other rules are not held back by the kitchen cooldown
	fs.facts.Late = append(fs.facts.Late, models.AlertLateTicket{ID: "t4", OrderNo: 4, PrepSec: 2000, LateAfterSec: 900})
	fs.facts.Calls = []models.AlertCall{{ID: "c9", TableLabel: "Stol 1", CreatedAt: start}}
	msg, _ = b.cafeAlertCheck(ctx, fs, start.Add(16*time.Minute), nil)
	if !strings.Contains(msg, "Stol 1") || strings.Contains(msg, "chipta") {
		t.Fatalf("call during kitchen cooldown: %q", msg)
	}
}

func TestCafeAlertSummaryCapsLines(t *testing.T) {
	var late []alertItem
	for i := 0; i < 8; i++ {
		late = append(late, alertItem{key: "late:" + string(rune('a'+i)), line: "x"})
	}
	msg := formatCafeAlerts([]alertSection{{rule: 3, items: late}})
	if strings.Count(msg, "• x") != cafeAlertMaxLines || !strings.Contains(msg, "8 ta chipta") || !strings.Contains(msg, "… yana 3 ta") {
		t.Fatalf("msg = %q", msg)
	}
}

func TestCafeAlertHourlyCap(t *testing.T) {
	fs := newFakeAlertStore(t, "cafe")
	b := &Bot{store: fs}
	ctx := context.Background()
	fs.settings.Enabled, fs.settings.EnabledAt = true, alertNow.Add(-time.Hour)
	lim := &alertLimiter{max: 1}
	fs.facts.Refunds = []models.AlertRefund{{SaleID: "r1", AmountUZS: 90000}}
	if msg, _ := b.cafeAlertCheck(ctx, fs, alertNow, lim); msg == "" {
		t.Fatal("first message blocked")
	}
	fs.facts.Refunds = append(fs.facts.Refunds, models.AlertRefund{SaleID: "r2", AmountUZS: 90000})
	if msg, _ := b.cafeAlertCheck(ctx, fs, alertNow.Add(10*time.Minute), lim); msg != "" {
		t.Fatalf("over the cap: %q", msg)
	}
	if _, ok := fs.sent["refund:r2"]; ok {
		t.Fatal("capped item was claimed")
	}
	if msg, _ := b.cafeAlertCheck(ctx, fs, alertNow.Add(61*time.Minute), lim); msg == "" {
		t.Fatal("not sent after the hour")
	}
}

func TestCafeAlertPlainShopSilent(t *testing.T) {
	fs := newFakeAlertStore(t, "")
	b := &Bot{store: fs}
	fs.settings.Enabled = true
	fs.facts = sampleFacts()
	if msg, err := b.cafeAlertCheck(context.Background(), fs, alertNow, nil); err != nil || msg != "" {
		t.Fatalf("plain shop: %q %v", msg, err)
	}
	if got := b.nazoratText(context.Background(), "on", alertNow); got != cafeOnlyHint {
		t.Fatalf("plain shop /nazorat: %q", got)
	}
}

func TestNazoratCommand(t *testing.T) {
	fs := newFakeAlertStore(t, "cafe")
	b := &Bot{store: fs}
	ctx := context.Background()

	got := b.nazoratText(ctx, "", alertNow)
	if !strings.Contains(got, "<b>O'CHIQ</b>") || !strings.Contains(got, "/nazorat on") || !strings.Contains(got, "50 000 so'm dan katta") {
		t.Fatalf("status: %q", got)
	}
	got = b.nazoratText(ctx, "ON", alertNow)
	if !strings.Contains(got, "Nazorat yoqildi") || !fs.settings.Enabled || !fs.settings.EnabledAt.Equal(alertNow) {
		t.Fatalf("on: %q %+v", got, fs.settings)
	}
	if got = b.nazoratText(ctx, "vozvrat 80 000", alertNow); !strings.Contains(got, "Saqlandi.") || fs.settings.RefundMinUZS != 80000 {
		t.Fatalf("vozvrat: %q %+v", got, fs.settings)
	}
	if b.nazoratText(ctx, "smena 4 25", alertNow); fs.settings.ShiftRefunds != 4 || fs.settings.ShiftRefundPct != 25 {
		t.Fatalf("smena: %+v", fs.settings)
	}
	if b.nazoratText(ctx, "kuryer 3", alertNow); fs.settings.CODMinutes != 180 {
		t.Fatalf("kuryer: %+v", fs.settings)
	}
	if b.nazoratText(ctx, "chaqiruv 0", alertNow); fs.settings.CallAckMin != 0 {
		t.Fatalf("chaqiruv: %+v", fs.settings)
	}
	if got = b.nazoratText(ctx, "", alertNow); !strings.Contains(got, "4. Mehmon chaqiruvi (QR): o'chiq") || !strings.Contains(got, "3 soat dan ko'p") {
		t.Fatalf("status after changes: %q", got)
	}
	for _, bad := range []string{"chaqiruv 30", "oshxona x", "smena", "kuryer 25", "chegirma -5", "nimadir"} {
		before := fs.settings
		if got := b.nazoratText(ctx, bad, alertNow); !strings.Contains(got, "<b>Buyruqlar</b>") || fs.settings != before {
			t.Errorf("%q accepted: %q", bad, got)
		}
	}
	if b.nazoratText(ctx, "standart", alertNow); fs.settings.RefundMinUZS != 50000 || fs.settings.CallAckMin != 5 || !fs.settings.Enabled {
		t.Fatalf("standart: %+v", fs.settings)
	}
	if got = b.nazoratText(ctx, "off", alertNow); !strings.Contains(got, "Nazorat o'chirildi") || fs.settings.Enabled {
		t.Fatalf("off: %q", got)
	}
}

func TestNazoratNeedsPostgres(t *testing.T) {
	ls, err := db.OpenLocal(filepath.Join(t.TempDir(), "n.json"))
	if err != nil {
		t.Fatal(err)
	}
	b := &Bot{store: ls}
	if got := b.nazoratText(context.Background(), "on", alertNow); got != nazoratNeedsPG {
		t.Fatalf("got %q", got)
	}
}
