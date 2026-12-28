package telegram

import (
	"context"
	"fmt"
	"html"
	"log"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Owner reports for cafe / fast-food shops: /kafe [bugun|kecha|hafta], /taom <nomi> and the cafe part of the daily
// digest. A shop whose profile is business_type shop gets a one-line hint instead (and no digest section), so a
// plain shop sees nothing new.

// tashkent is the shop's time zone (no DST; same as the db package).
var tashkent = time.FixedZone("Asia/Tashkent", 5*60*60)

const (
	cafeNameWidth = 14 // dish name column of the <pre> tables
	cafeBarWidth  = 12 // longest bar of the hourly chart
	dishDays      = 7  // /taom window
)

// cafeOnlyHint is the reply of the cafe commands for a plain shop.
const cafeOnlyHint = "Bu buyruq faqat kafe / fast-food rejimi uchun (kassada: Ombor → Sozlamalar → Biznes turi va modullar)."

// cafePeriod resolves the /kafe argument into a label and an order-day window (Tashkent). ok = false for an
// unknown argument.
func cafePeriod(arg string, now time.Time) (label, from, to string, ok bool) {
	day := now.In(tashkent)
	d := func(t time.Time) string { return t.Format("2006-01-02") }
	switch strings.ToLower(strings.TrimSpace(arg)) {
	case "", "bugun":
		return "Bugun (" + day.Format("02.01.2006") + ")", d(day), d(day), true
	case "kecha":
		y := day.AddDate(0, 0, -1)
		return "Kecha (" + y.Format("02.01.2006") + ")", d(y), d(y), true
	case "hafta":
		start := day.AddDate(0, 0, -6)
		return "Oxirgi 7 kun (" + start.Format("02.01") + "–" + day.Format("02.01.2006") + ")", d(start), d(day), true
	}
	return "", "", "", false
}

// isCafeShop reports whether the shop's profile is fast-food or cafe (false on any error: stay inert).
func (b *Bot) isCafeShop(ctx context.Context) bool {
	cs, ok := b.store.(db.CafeStore)
	if !ok {
		return false
	}
	f, err := cs.GetShopFeatures(ctx)
	if err != nil {
		log.Printf("Telegram: biznes turi olinmadi: %v", err)
		return false
	}
	return models.BusinessType(f.Features) != models.BusinessShop
}

// kafeText is the /kafe reply (HTML). now is injected for tests.
func (b *Bot) kafeText(ctx context.Context, arg string, now time.Time) string {
	label, from, to, ok := cafePeriod(arg, now)
	if !ok {
		return "Format: /kafe [bugun|kecha|hafta]"
	}
	rs, isRS := b.store.(db.CafeReportStore)
	if !isRS || !b.isCafeShop(ctx) {
		return cafeOnlyHint
	}
	rep, err := rs.CafeReport(ctx, from, to)
	if err != nil {
		log.Printf("Telegram: /kafe hisoboti olinmadi: %v", err)
		return "Xatolik: kafe hisobotini olib bo'lmadi."
	}
	// Guest calls are kept for 48 hours only: a week's count would be wrong.
	showCalls := from == to
	out := formatCafeReport(label, rep, showCalls)
	// Own couriers: one summary line after the order counts (none without delivery orders).
	if line := b.courierLine(ctx, from, to); line != "" {
		out = insertAfterLine(out, "Zalda:", line)
	}
	return out
}

// courierLine is the /kafe courier summary ("" without delivery orders, on error or without the store).
func (b *Bot) courierLine(ctx context.Context, from, to string) string {
	cs, ok := b.store.(db.CafeCourierStore)
	if !ok {
		return ""
	}
	rep, err := cs.CafeCourierReport(ctx, from, to)
	if err != nil {
		log.Printf("Telegram: kuryer hisoboti olinmadi: %v", err)
		return ""
	}
	return formatCourierLine(rep)
}

// formatCourierLine: "Kuryerlar: 5 ta yetkazildi • 2 ta ochiq • kuryerlarda naqd: 60 000 so'm (/kuryer)".
func formatCourierLine(rep models.CourierReport) string {
	if rep.Delivered == 0 && rep.Open == 0 {
		return ""
	}
	line := fmt.Sprintf("Kuryerlar: %d ta yetkazildi • %d ta ochiq", rep.Delivered, rep.Open)
	if rep.CODOutstandingUZS > 0 {
		line += fmt.Sprintf(" • kuryerlarda naqd: %s so'm", formatUZS(rep.CODOutstandingUZS))
	}
	return line + " (/kuryer)"
}

// insertAfterLine puts line after the first line of text that starts with prefix (at the end when there is none).
func insertAfterLine(text, prefix, line string) string {
	lines := strings.Split(text, "\n")
	for i, l := range lines {
		if strings.HasPrefix(l, prefix) {
			out := append([]string{}, lines[:i+1]...)
			out = append(out, line)
			return strings.Join(append(out, lines[i+1:]...), "\n")
		}
	}
	return text + "\n" + line
}

// kuryerText is the /kuryer reply (HTML): today's deliveries per courier — delivered count, fees, cash on delivery
// handed over vs still with the courier. Couriers and statuses come from the kassas (cafe_delivery_status events).
func (b *Bot) kuryerText(ctx context.Context, now time.Time) string {
	cs, ok := b.store.(db.CafeCourierStore)
	if !ok || !b.isCafeShop(ctx) {
		return cafeOnlyHint
	}
	label, from, to, _ := cafePeriod("bugun", now)
	rep, err := cs.CafeCourierReport(ctx, from, to)
	if err != nil {
		log.Printf("Telegram: /kuryer olinmadi: %v", err)
		return "Xatolik: kuryer hisobotini olib bo'lmadi."
	}
	return formatCourierReport(label, rep)
}

// formatCourierReport renders /kuryer (Telegram HTML).
func formatCourierReport(label string, rep models.CourierReport) string {
	var sb strings.Builder
	sb.WriteString("<b>KURYERLAR</b> — " + html.EscapeString(label) + "\n")
	if len(rep.Couriers) == 0 {
		sb.WriteString("\nBu davrda yetkazmalar yo'q.")
		return sb.String()
	}
	for _, c := range rep.Couriers {
		name := "Kuryersiz (hali yuborilmagan)"
		if strings.TrimSpace(c.Courier) != "" {
			name = truncateRunes(strings.TrimSpace(c.Courier), 40)
		}
		sb.WriteString(fmt.Sprintf("\n<b>%s</b>: %d ta yetkazdi", html.EscapeString(name), c.Delivered))
		if c.Open > 0 {
			sb.WriteString(fmt.Sprintf(" • %d ta yo'lda / tayyorlanmoqda", c.Open))
		}
		sb.WriteString("\n")
		if c.FeesUZS > 0 {
			sb.WriteString(fmt.Sprintf("  Yetkazish haqi: %s so'm\n", formatUZS(c.FeesUZS)))
		}
		if c.CODCollectedUZS > 0 {
			sb.WriteString(fmt.Sprintf("  Naqd topshirdi: %s so'm\n", formatUZS(c.CODCollectedUZS)))
		}
		if c.CODOutstandingUZS > 0 {
			sb.WriteString(fmt.Sprintf("  Topshirishi kerak: %s so'm\n", formatUZS(c.CODOutstandingUZS)))
		}
	}
	sb.WriteString(fmt.Sprintf("\nJami: %d ta yetkazildi • %d ta ochiq", rep.Delivered, rep.Open))
	if rep.FeesUZS > 0 {
		sb.WriteString(fmt.Sprintf("\nYetkazish haqi: %s so'm", formatUZS(rep.FeesUZS)))
	}
	if rep.CODCollectedUZS > 0 || rep.CODOutstandingUZS > 0 {
		sb.WriteString(fmt.Sprintf("\nNaqd (kuryer oladi): %s so'm topshirildi • %s so'm kuryerlarda",
			formatUZS(rep.CODCollectedUZS), formatUZS(rep.CODOutstandingUZS)))
	}
	return sb.String()
}

// taomText is the /taom reply (HTML).
func (b *Bot) taomText(ctx context.Context, query string, now time.Time) string {
	query = strings.TrimSpace(query)
	if query == "" {
		return "Taom nomini yozing: /taom lavash"
	}
	rs, isRS := b.store.(db.CafeReportStore)
	if !isRS || !b.isCafeShop(ctx) {
		return cafeOnlyHint
	}
	day := now.In(tashkent)
	today := day.Format("2006-01-02")
	from := day.AddDate(0, 0, -(dishDays - 1)).Format("2006-01-02")
	reps, err := rs.CafeDishReport(ctx, truncateRunes(query, 100), from, today, today)
	if err != nil {
		log.Printf("Telegram: /taom olinmadi: %v", err)
		return "Xatolik: taom statistikasini olib bo'lmadi."
	}
	if len(reps) == 0 {
		return "Taom topilmadi: " + html.EscapeString(truncateRunes(query, 60))
	}
	return formatDishReports(reps)
}

// padRunes pads (or cuts, with an ellipsis) s to exactly n runes on the right.
func padRunes(s string, n int) string {
	s = truncateRunes(strings.TrimSpace(s), n)
	if k := utf8.RuneCountInString(s); k < n {
		s += strings.Repeat(" ", n-k)
	}
	return s
}

// dishTable renders ranked dishes as a <pre> table: "N name qty revenue". Names are HTML-escaped after padding
// (escaping first would break the alignment).
func dishTable(rows []models.CafeTopDish) string {
	var sb strings.Builder
	sb.WriteString("<pre>")
	for i, d := range rows {
		sb.WriteString(fmt.Sprintf("%2d %s %5d %11s\n", i+1, html.EscapeString(padRunes(d.Name, cafeNameWidth)), d.Qty, formatUZS(d.RevenueUZS)))
	}
	sb.WriteString("</pre>")
	return sb.String()
}

// hourlyChart renders the orders per hour from the first to the last busy hour as a text bar chart ("" without
// orders). Every busy hour gets at least one block.
func hourlyChart(hourly []int64) string {
	first, last := -1, -1
	var max int64
	for h, n := range hourly {
		if n <= 0 {
			continue
		}
		if first < 0 {
			first = h
		}
		last = h
		if n > max {
			max = n
		}
	}
	if first < 0 {
		return ""
	}
	var sb strings.Builder
	sb.WriteString("<pre>")
	for h := first; h <= last; h++ {
		n := hourly[h]
		w := 0
		if n > 0 {
			w = int((n*cafeBarWidth + max - 1) / max) // ceil
		}
		sb.WriteString(fmt.Sprintf("%02d:00 %s%s %d\n", h, strings.Repeat("█", w), strings.Repeat(" ", cafeBarWidth-w), n))
	}
	sb.WriteString("</pre>")
	return sb.String()
}

// hourSpan is "12:00–13:00".
func hourSpan(h int) string {
	return fmt.Sprintf("%02d:00–%02d:00", h, (h+1)%24)
}

// formatCafeReport renders the /kafe report (Telegram HTML).
func formatCafeReport(label string, r models.CafeReport, showCalls bool) string {
	var sb strings.Builder
	sb.WriteString("<b>KAFE HISOBOTI</b> — " + html.EscapeString(label) + "\n\n")
	if r.Orders == 0 && r.Refunds == 0 {
		sb.WriteString("Bu davrda buyurtmalar yo'q.")
		return sb.String()
	}
	sb.WriteString(fmt.Sprintf("Sof tushum: <b>%s so'm</b>\n", formatUZS(r.RevenueUZS)))
	sb.WriteString(fmt.Sprintf("Buyurtmalar: %d ta • O'rtacha chek: %s so'm\n", r.Orders, formatUZS(r.AvgCheckUZS)))
	sb.WriteString(fmt.Sprintf("Zalda: %d • Olib ketish: %d • Yetkazib berish: %d\n", r.DineIn, r.Takeaway, r.Delivery))
	if r.ServiceChargeUZS != 0 {
		sb.WriteString(fmt.Sprintf("Xizmat haqi: %s so'm\n", formatUZS(r.ServiceChargeUZS)))
	}
	sb.WriteString(fmt.Sprintf("Bekor qilingan: %d ta • Vozvrat: %d ta (%s so'm)\n", r.CancelledOrders, r.Refunds, formatUZS(r.RefundsUZS)))
	if r.KitchenFailed > 0 {
		sb.WriteString(fmt.Sprintf("Oshxona cheki chiqmagan: %d ta\n", r.KitchenFailed))
	}
	if r.BonusEarned != 0 || r.BonusSpent != 0 {
		sb.WriteString(fmt.Sprintf("Bonus: +%s yig'ildi • %s sarflandi\n", formatUZS(r.BonusEarned), formatUZS(r.BonusSpent)))
	}
	if showCalls && (r.WaiterCalls != 0 || r.BillCalls != 0) {
		sb.WriteString(fmt.Sprintf("Mehmon chaqiruvlari: %d (ofitsiant %d, hisob %d)\n", r.WaiterCalls+r.BillCalls, r.WaiterCalls, r.BillCalls))
	}
	sb.WriteString(prepSection(r.Prep))
	if len(r.TopDishes) > 0 {
		sb.WriteString("\n<b>TOP taomlar (soni bo'yicha)</b>\n" + dishTable(r.TopDishes) + "\n")
	}
	if len(r.TopByRevenue) > 0 {
		sb.WriteString("\n<b>TOP taomlar (tushum bo'yicha)</b>\n" + dishTable(r.TopByRevenue) + "\n")
	}
	if len(r.TopCombos) > 0 {
		sb.WriteString("\n<b>Kombolar</b>\n" + dishTable(r.TopCombos) + "\n")
	}
	if chart := hourlyChart(r.Hourly); chart != "" {
		sb.WriteString("\n<b>Soatlar bo'yicha buyurtmalar</b>\n" + chart + "\n")
		if h := r.PeakHour(); h >= 0 {
			sb.WriteString("Eng band soat: " + hourSpan(h) + "\n")
		}
	}
	return strings.TrimRight(sb.String(), "\n")
}

// prepSection is the kitchen preparation time block of /kafe ("" without data: kitchen screen module off, or no
// ticket marked ready in the window).
func prepSection(p models.CafePrepStats) string {
	if p.Count <= 0 {
		return ""
	}
	var sb strings.Builder
	sb.WriteString(fmt.Sprintf("\n<b>Oshxona vaqti</b> (%d ta chipta)\n", p.Count))
	sb.WriteString(fmt.Sprintf("O'rtacha: %s • 90%%: %s\n", models.FormatPrepDuration(p.AvgSec), models.FormatPrepDuration(p.P90Sec)))
	if p.Late > 0 {
		sb.WriteString(fmt.Sprintf("Kechikkan (ekranda qizil): %d ta\n", p.Late))
	}
	if p.SlowestStation != "" {
		sb.WriteString(fmt.Sprintf("Eng sekin bo'lim: %s (o'rtacha %s)\n",
			html.EscapeString(truncateRunes(p.SlowestStation, 40)), models.FormatPrepDuration(p.SlowestStationAvgSec)))
	}
	return sb.String()
}

// formatDishReports renders the /taom reply (Telegram HTML): one block per matched product.
func formatDishReports(reps []models.CafeDishReport) string {
	var sb strings.Builder
	for i, r := range reps {
		if i > 0 {
			sb.WriteString("\n\n")
		}
		price := formatUZS(r.SalePrice) + " so'm"
		if models.IsMeasuredUnit(r.Unit) {
			price += " / " + r.Unit
		}
		sb.WriteString("<b>" + html.EscapeString(truncateRunes(strings.TrimSpace(r.Name), 60)) + "</b> — " + price + "\n")
		if r.Stopped {
			sb.WriteString("Holati: STOP (bugun tugagan)\n")
		} else {
			sb.WriteString("Holati: sotuvda\n")
		}
		sb.WriteString("<pre>")
		sb.WriteString(fmt.Sprintf("%-6s %6s %12s\n", "Sana", "Soni", "Tushum"))
		var qty, rev int64
		for _, d := range r.Days {
			label := d.Day
			if t, err := time.Parse("2006-01-02", d.Day); err == nil {
				label = t.Format("02.01")
			}
			sb.WriteString(fmt.Sprintf("%-6s %6d %12s\n", label, d.Qty, formatUZS(d.RevenueUZS)))
			qty += d.Qty
			rev += d.RevenueUZS
		}
		sb.WriteString(fmt.Sprintf("%-6s %6d %12s\n", "Jami", qty, formatUZS(rev)))
		sb.WriteString("</pre>")
	}
	return sb.String()
}

// formatCafeDigest is the short cafe part of the daily digest (plain text): average check, peak hour, TOP-3.
func formatCafeDigest(st models.CafePeriodStats) string {
	var sb strings.Builder
	sb.WriteString("\nKAFE (bugun)\n")
	if st.Orders == 0 {
		sb.WriteString("Buyurtmalar yo'q.\n")
		return sb.String()
	}
	sb.WriteString(fmt.Sprintf("Buyurtmalar: %d ta • O'rtacha chek: %s so'm\n", st.Orders, formatUZS(st.AvgCheckUZS)))
	if h := st.PeakHour(); h >= 0 {
		sb.WriteString("Eng band soat: " + hourSpan(h) + "\n")
	}
	for i, d := range st.TopDishes {
		if i >= 3 {
			break
		}
		sb.WriteString(fmt.Sprintf("%d. %s — %d ta\n", i+1, truncateRunes(strings.TrimSpace(d.Name), 40), d.Qty))
	}
	return sb.String()
}

// cafeDigestSection is formatCafeDigest for today, "" for a plain shop or on any error.
func (b *Bot) cafeDigestSection(ctx context.Context, now time.Time) string {
	cs, ok := b.store.(db.CafeStore)
	if !ok || !b.isCafeShop(ctx) {
		return ""
	}
	today := now.In(tashkent).Format("2006-01-02")
	st, err := cs.CafeStatsRange(ctx, today, today)
	if err != nil {
		log.Printf("Telegram: kunlik kafe qismi olinmadi: %v", err)
		return ""
	}
	return formatCafeDigest(st)
}
