package telegram

import (
	"context"
	"fmt"
	"html"
	"log"
	"strconv"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
	tele "gopkg.in/telebot.v3"
)

// Owner "nazorat" alerts of a cafe / fast-food shop (docs/superpowers/specs/2026-12-28-cafe-alerts.md). A checker
// (RunCafeAlerts) looks at the server data once a minute and pushes one combined message with whatever is new:
//
//  1. refund of a cafe order that was already sent to the kitchen, or of at least RefundMinUZS;
//  2. many refunds by one cashier in one shift;
//  3. kitchen screen tickets made far too slowly (one summary at most every lateBatchWindow);
//  4. a QR guest call not acknowledged within CallAckMin minutes;
//  5. a courier on the way with cash (COD) for more than CODMinutes;
//  6. a big discount (manual + bonus) on one receipt.
//
// Every item has a dedupe key claimed in cafe_alerts_sent before the message goes out, so each event alerts once even
// across restarts. Off unless the owner sends /nazorat on (cafe_alert_settings). PostgreSQL only.

const (
	cafeAlertTick      = time.Minute
	cafeAlertPruneAge  = 7 * 24 * time.Hour
	cafeAlertPruneTick = time.Hour
	// lateBatchWindow: at most one kitchen delay summary per window.
	lateBatchWindow = 15 * time.Minute
	// cafeAlertMaxPerHour caps the messages of the checker (on top of the one-per-tick limit).
	cafeAlertMaxPerHour = 12
	// cafeAlertMaxLines: items shown per section ("... yana N ta" after).
	cafeAlertMaxLines = 5
	// cafeAlertNameRunes bounds every kassa-supplied name in a line.
	cafeAlertNameRunes = 40
)

// alertItem is one alerting event: its dedupe key and its line (HTML, escaped).
type alertItem struct {
	key  string
	line string
}

// alertSection is one rule's part of the message.
type alertSection struct {
	rule  int
	title string // HTML; "" = the lines speak for themselves
	items []alertItem
}

// cafeAlertSince: events since the owner switched alerts on, at most models.AlertEventLookback back.
func cafeAlertSince(s models.CafeAlertSettings, now time.Time, lookback time.Duration) time.Time {
	since := now.Add(-lookback)
	if s.EnabledAt.After(since) {
		since = s.EnabledAt
	}
	return since
}

// cafeAlertQuery turns the settings into the candidate query of one check.
func cafeAlertQuery(s models.CafeAlertSettings, now time.Time) models.CafeAlertQuery {
	q := models.CafeAlertQuery{
		Since:          cafeAlertSince(s, now, models.AlertEventLookback),
		Refunds:        true, // kitchen-sent refunds alert whatever the sum threshold
		Shifts:         s.ShiftRefunds > 0 || s.ShiftRefundPct > 0,
		LateFactor:     s.LateFactor,
		DiscountMinUZS: s.DiscountMinUZS,
	}
	if s.CallAckMin > 0 {
		q.Calls = true
		q.CallsSince = cafeAlertSince(s, now, models.AlertCallLookback)
		q.CallsBefore = now.Add(-time.Duration(s.CallAckMin) * time.Minute)
	}
	if s.CODMinutes > 0 {
		// Couriers already out when alerts were switched on still count: the cash is with them now.
		q.COD = true
		q.CODSince = now.Add(-models.AlertCODLookback)
		q.CODBefore = now.Add(-time.Duration(s.CODMinutes) * time.Minute)
	}
	return q
}

// esc trims, bounds and HTML-escapes a kassa-supplied name.
func esc(s string) string {
	return html.EscapeString(truncateRunes(strings.TrimSpace(s), cafeAlertNameRunes))
}

// cashierPart is ", kassir X" ("" without a name).
func cashierPart(name string) string {
	if strings.TrimSpace(name) == "" {
		return ""
	}
	return ", kassir " + esc(name)
}

// fmtSpan renders a duration as "7 daqiqa" / "2 soat 10 daqiqa".
func fmtSpan(d time.Duration) string {
	if d < 0 {
		d = 0
	}
	m := int64(d / time.Minute)
	if m < 60 {
		return fmt.Sprintf("%d daqiqa", m)
	}
	if m%60 == 0 {
		return fmt.Sprintf("%d soat", m/60)
	}
	return fmt.Sprintf("%d soat %d daqiqa", m/60, m%60)
}

// refundAlerts is rule 1.
func refundAlerts(s models.CafeAlertSettings, refunds []models.AlertRefund) []alertItem {
	var out []alertItem
	for _, r := range refunds {
		big := s.RefundMinUZS > 0 && r.AmountUZS >= s.RefundMinUZS
		if !r.KitchenSent && !big {
			continue
		}
		ref := fmt.Sprintf("chek #%d", r.ReceiptNo)
		if r.HasOrder && r.OrderNo > 0 {
			ref = fmt.Sprintf("#%d", r.OrderNo)
			if strings.TrimSpace(r.TableLabel) != "" {
				ref += " (" + esc(r.TableLabel) + ")"
			}
		}
		line := fmt.Sprintf("⚠️ Vozvrat: %s, %s so'm%s", ref, formatUZS(r.AmountUZS), cashierPart(r.Cashier))
		if r.KitchenSent {
			line += ", oshxonaga yuborilgan edi"
		}
		if r.Cancelled() {
			line += " — buyurtma to'liq bekor qilindi"
		}
		out = append(out, alertItem{key: "refund:" + r.SaleID, line: line})
	}
	return out
}

// shiftRefundsAlert reports whether one cashier's shift counts trip rule 2.
func shiftRefundsAlert(s models.CafeAlertSettings, r models.AlertShiftRefunds) bool {
	if s.ShiftRefunds > 0 && r.Refunds >= s.ShiftRefunds {
		return true
	}
	return s.ShiftRefundPct > 0 && r.Refunds >= models.AlertMinShiftRefundsForPct && r.Sales >= models.AlertMinShiftSalesForPct &&
		r.Refunds*100 >= s.ShiftRefundPct*r.Sales
}

// shiftAlerts is rule 2 (once per shift and cashier).
func shiftAlerts(s models.CafeAlertSettings, shifts []models.AlertShiftRefunds) []alertItem {
	var out []alertItem
	for _, r := range shifts {
		if !shiftRefundsAlert(s, r) {
			continue
		}
		who := "kassir " + esc(r.Cashier)
		if strings.TrimSpace(r.Cashier) == "" {
			who = "kassir (nomsiz)"
		}
		line := fmt.Sprintf("🔁 Ko'p vozvrat: %s — smenada %d ta vozvrat (%s so'm), %d ta sotuvga",
			who, r.Refunds, formatUZS(r.RefundsUZS), r.Sales)
		out = append(out, alertItem{key: "shift:" + r.ShiftID + ":" + r.Cashier, line: line})
	}
	return out
}

// lateAlerts is rule 3: one line per ticket, sent as a single summary section.
func lateAlerts(late []models.AlertLateTicket) []alertItem {
	var out []alertItem
	for _, t := range late {
		ref := "chipta"
		if t.OrderNo > 0 {
			ref = fmt.Sprintf("#%d", t.OrderNo)
		}
		if strings.TrimSpace(t.Station) != "" {
			ref += " " + esc(t.Station)
		}
		line := fmt.Sprintf("%s — %s (chegara %s)", ref, models.FormatPrepDuration(t.PrepSec), models.FormatPrepDuration(t.LateAfterSec))
		out = append(out, alertItem{key: "late:" + t.ID, line: line})
	}
	return out
}

// callAlerts is rule 4.
func callAlerts(calls []models.AlertCall, now time.Time) []alertItem {
	var out []alertItem
	for _, c := range calls {
		table := esc(c.TableLabel)
		if table == "" {
			table = "Stol"
		}
		what := "ofitsiant chaqirdi"
		if c.Kind == "bill" {
			what = "hisob so'radi"
		}
		line := fmt.Sprintf("🔔 Javobsiz chaqiruv: %s — %s, %s oldin", table, what, fmtSpan(now.Sub(c.CreatedAt)))
		out = append(out, alertItem{key: "call:" + c.ID, line: line})
	}
	return out
}

// codAlerts is rule 5.
func codAlerts(cod []models.AlertCOD, now time.Time) []alertItem {
	var out []alertItem
	for _, c := range cod {
		courier := ""
		if strings.TrimSpace(c.Courier) != "" {
			courier = ", kuryer " + esc(c.Courier)
		}
		line := fmt.Sprintf("🛵 Kuryerda naqd: #%d, %s so'm%s, %s dan beri qaytmadi", c.OrderNo, formatUZS(c.TotalUZS), courier, fmtSpan(now.Sub(c.Since)))
		out = append(out, alertItem{key: "cod:" + c.OrderID, line: line})
	}
	return out
}

// discountAlerts is rule 6 (the query already filtered by the threshold; checked again for safety).
func discountAlerts(s models.CafeAlertSettings, ds []models.AlertDiscount) []alertItem {
	var out []alertItem
	if s.DiscountMinUZS <= 0 {
		return nil
	}
	for _, d := range ds {
		if d.DiscountUZS < s.DiscountMinUZS {
			continue
		}
		ref := fmt.Sprintf("chek #%d", d.ReceiptNo)
		if d.OrderNo > 0 {
			ref = fmt.Sprintf("#%d", d.OrderNo)
		}
		detail := ""
		if d.BonusUZS > 0 {
			manual := d.DiscountUZS - d.BonusUZS
			if manual < 0 {
				manual = 0
			}
			detail = fmt.Sprintf(" (qo'lda %s + bonus %s)", formatUZS(manual), formatUZS(d.BonusUZS))
		}
		pct := ""
		if d.SubtotalUZS > 0 {
			pct = fmt.Sprintf(", %d%%", d.DiscountUZS*100/d.SubtotalUZS)
		}
		line := fmt.Sprintf("💸 Katta chegirma: %s, %s so'm%s%s%s", ref, formatUZS(d.DiscountUZS), detail, pct, cashierPart(d.Cashier))
		out = append(out, alertItem{key: "discount:" + d.SaleID, line: line})
	}
	return out
}

// cafeAlertSections applies the six rules to the facts (pure; dedupe and rate limits come after).
func cafeAlertSections(s models.CafeAlertSettings, f models.CafeAlertFacts, now time.Time) []alertSection {
	secs := []alertSection{
		{rule: 1, items: refundAlerts(s, f.Refunds)},
		{rule: 2, items: shiftAlerts(s, f.Shifts)},
		{rule: 6, items: discountAlerts(s, f.Discounts)},
		{rule: 5, items: codAlerts(f.COD, now)},
		{rule: 4, items: callAlerts(f.Calls, now)},
	}
	if s.LateFactor > 0 {
		secs = append(secs, alertSection{rule: 3, items: lateAlerts(f.Late)})
	}
	out := secs[:0]
	for _, sec := range secs {
		if len(sec.items) > 0 {
			out = append(out, sec)
		}
	}
	return out
}

// lateBatchKey is the cooldown key of the kitchen delay summary for the window containing now.
func lateBatchKey(now time.Time) string {
	return "late-batch:" + strconv.FormatInt(now.Unix()/int64(lateBatchWindow/time.Second), 10)
}

// formatCafeAlerts renders the combined message (Telegram HTML).
func formatCafeAlerts(secs []alertSection) string {
	var sb strings.Builder
	sb.WriteString("<b>NAZORAT</b>")
	for _, sec := range secs {
		sb.WriteString("\n")
		if sec.rule == 3 {
			sb.WriteString(fmt.Sprintf("\n🍳 Oshxona juda kechikdi: %d ta chipta", len(sec.items)))
		}
		for i, it := range sec.items {
			if i >= cafeAlertMaxLines {
				sb.WriteString(fmt.Sprintf("\n… yana %d ta", len(sec.items)-cafeAlertMaxLines))
				break
			}
			if sec.rule == 3 {
				sb.WriteString("\n• " + it.line)
			} else {
				sb.WriteString("\n" + it.line)
			}
		}
	}
	sb.WriteString("\n\n/nazorat — sozlamalar")
	return sb.String()
}

// alertLimiter caps the messages per hour (sliding window).
type alertLimiter struct {
	sent []time.Time
	max  int
}

func (l *alertLimiter) allow(now time.Time) bool {
	cut := now.Add(-time.Hour)
	kept := l.sent[:0]
	for _, t := range l.sent {
		if t.After(cut) {
			kept = append(kept, t)
		}
	}
	l.sent = kept
	return len(l.sent) < l.max
}

func (l *alertLimiter) record(now time.Time) { l.sent = append(l.sent, now) }

// cafeAlertCheck runs one check for the shop of ctx and returns the message to send ("" = nothing new). Items are
// claimed (dedupe) before returning: a claimed item never alerts again, even if sending then fails.
func (b *Bot) cafeAlertCheck(ctx context.Context, as db.CafeAlertStore, now time.Time, lim *alertLimiter) (string, error) {
	s, err := as.GetCafeAlertSettings(ctx)
	if err != nil || !s.Enabled {
		return "", err
	}
	if !b.isCafeShop(ctx) {
		return "", nil
	}
	f, err := as.CafeAlertFacts(ctx, cafeAlertQuery(s, now))
	if err != nil {
		return "", err
	}
	secs := cafeAlertSections(s, f, now)
	if len(secs) == 0 {
		return "", nil
	}
	var keys []string
	for _, sec := range secs {
		for _, it := range sec.items {
			keys = append(keys, it.key)
		}
	}
	sent, err := as.CafeAlertsSent(ctx, keys)
	if err != nil {
		return "", err
	}
	fresh := secs[:0]
	for _, sec := range secs {
		items := sec.items[:0]
		for _, it := range sec.items {
			if !sent[it.key] {
				items = append(items, it)
			}
		}
		if len(items) > 0 {
			sec.items = items
			fresh = append(fresh, sec)
		}
	}
	if len(fresh) == 0 {
		return "", nil
	}
	if lim != nil && !lim.allow(now) {
		log.Printf("[nazorat] hourly message cap reached, %d section(s) wait", len(fresh))
		return "", nil
	}
	// Kitchen delays: one summary per window; the tickets wait for the next window otherwise.
	out := fresh[:0]
	for _, sec := range fresh {
		if sec.rule == 3 {
			got, err := as.ClaimCafeAlerts(ctx, []string{lateBatchKey(now)}, now)
			if err != nil {
				return "", err
			}
			if len(got) == 0 {
				continue
			}
		}
		out = append(out, sec)
	}
	keys = keys[:0]
	for _, sec := range out {
		for _, it := range sec.items {
			keys = append(keys, it.key)
		}
	}
	claimed, err := as.ClaimCafeAlerts(ctx, keys, now)
	if err != nil {
		return "", err
	}
	mine := map[string]bool{}
	for _, k := range claimed {
		mine[k] = true
	}
	final := out[:0]
	for _, sec := range out {
		items := sec.items[:0]
		for _, it := range sec.items {
			if mine[it.key] {
				items = append(items, it)
			}
		}
		if len(items) > 0 {
			sec.items = items
			final = append(final, sec)
		}
	}
	if len(final) == 0 {
		return "", nil
	}
	if lim != nil {
		lim.record(now)
	}
	return formatCafeAlerts(final), nil
}

// sendAlertHTML sends an HTML message to the owner (false when the bot is off or sending failed).
func (b *Bot) sendAlertHTML(text string) bool {
	if b.bot == nil || b.ownerChatID == 0 {
		return false
	}
	if _, err := b.bot.Send(&tele.Chat{ID: b.ownerChatID}, truncateRunes(text, maxAlertRunes), tele.ModeHTML); err != nil {
		log.Printf("Telegram nazorat xabari yuborilmadi: %v", err)
		return false
	}
	return true
}

// RunCafeAlerts runs the nazorat checker for the bot's (default) shop until ctx ends. It does nothing without the
// Telegram bot or on the JSON-file store; each tick is one settings query while the owner has not opted in.
func (b *Bot) RunCafeAlerts(ctx context.Context) {
	if b == nil || b.bot == nil || b.ownerChatID == 0 {
		log.Printf("[nazorat] not started (no Telegram bot / owner chat)")
		return
	}
	as, ok := b.store.(db.CafeAlertStore)
	if !ok {
		log.Printf("[nazorat] not started (needs PostgreSQL)")
		return
	}
	lim := &alertLimiter{max: cafeAlertMaxPerHour}
	t := time.NewTicker(cafeAlertTick)
	defer t.Stop()
	var lastPrune time.Time
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
		}
		now := time.Now().UTC()
		b.cafeAlertTickSafe(ctx, as, now, lim)
		if now.Sub(lastPrune) >= cafeAlertPruneTick {
			lastPrune = now
			pctx, cancel := context.WithTimeout(ctx, 10*time.Second)
			if err := as.PruneCafeAlerts(pctx, now.Add(-cafeAlertPruneAge)); err != nil {
				log.Printf("[nazorat] prune failed: %v", err)
			}
			cancel()
		}
	}
}

// cafeAlertTickSafe runs one check and sends its message; a panic becomes a log line so the loop survives.
func (b *Bot) cafeAlertTickSafe(ctx context.Context, as db.CafeAlertStore, now time.Time, lim *alertLimiter) {
	defer func() {
		if r := recover(); r != nil {
			log.Printf("[nazorat] panic: %v", r)
		}
	}()
	cctx, cancel := context.WithTimeout(db.WithShop(ctx, db.DefaultShop), 20*time.Second)
	defer cancel()
	msg, err := b.cafeAlertCheck(cctx, as, now, lim)
	if err != nil {
		log.Printf("[nazorat] check failed: %v", err)
		return
	}
	if msg != "" {
		b.sendAlertHTML(msg)
	}
}
