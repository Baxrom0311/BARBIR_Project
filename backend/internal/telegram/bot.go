package telegram

import (
	"context"
	"errors"
	"fmt"
	"log"
	"strconv"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/license"
	"github.com/Vafoyev/baribr-backend/internal/models"
	tele "gopkg.in/telebot.v3"
)

type Bot struct {
	bot         *tele.Bot
	store       db.Repository
	ownerChatID int64
	licenses    *license.Service

	// shop is the one shop this owner bot reports on (TELEGRAM_SHOP_ID, default "default" = the original
	// shop). Every command, alert and digest query runs scoped to it explicitly.
	shop string
}

// SetShop points the bot at another shop (TELEGRAM_SHOP_ID). An empty id keeps the current one.
func (b *Bot) SetShop(id string) {
	if b != nil && strings.TrimSpace(id) != "" {
		b.shop = strings.TrimSpace(id)
	}
}

// Shop is the shop the bot reports on ("" for a nil bot, which matches no shop).
func (b *Bot) Shop() string {
	if b == nil {
		return ""
	}
	return b.shop
}

// shopCtx is the bounded, explicitly shop-scoped context of one bot query.
func (b *Bot) shopCtx(d time.Duration) (context.Context, context.CancelFunc) {
	return context.WithTimeout(db.WithShop(context.Background(), b.Shop()), d)
}

// SetLicense enables the /litsenziya owner commands.
func (b *Bot) SetLicense(svc *license.Service) {
	if b != nil {
		b.licenses = svc
	}
}

// Alert sends a short operational message to the owner (safe to call on a nil/disabled bot).
func (b *Bot) Alert(text string) {
	if b != nil {
		b.sendAlert(text)
	}
}

// ErrNoBot: the bot has no token (disabled mode), so nothing can be sent.
var ErrNoBot = errors.New("telegram bot disabled")

// Enabled reports whether the bot has a token (it can send messages).
func (b *Bot) Enabled() bool { return b != nil && b.bot != nil }

// SendTo sends text to an arbitrary chat (the vendor alert chat, never a shop owner's) and reports delivery, so
// the caller can retry later. Safe on a nil/disabled bot.
func (b *Bot) SendTo(chatID int64, text string) error {
	if b == nil || b.bot == nil || chatID == 0 {
		return ErrNoBot
	}
	_, err := b.bot.Send(&tele.Chat{ID: chatID}, truncateRunes(text, maxAlertRunes))
	return err
}

func New(token string, ownerChatID int64, store db.Repository) (*Bot, error) {
	if strings.TrimSpace(token) == "" {
		return &Bot{store: store, ownerChatID: ownerChatID, shop: db.DefaultShop}, nil
	}

	b, err := tele.NewBot(tele.Settings{
		Token:  token,
		Poller: &tele.LongPoller{Timeout: 10 * time.Second},
	})
	if err != nil {
		return nil, err
	}

	wrapper := &Bot{bot: b, store: store, ownerChatID: ownerChatID, shop: db.DefaultShop}
	wrapper.registerHandlers()
	return wrapper, nil
}

func (b *Bot) Start() {
	if b.bot == nil {
		log.Println("Telegram bot token berilmagan — bot o'chirilgan rejimda")
		return
	}
	go b.bot.Start()
	log.Println("Bari Biz! Telegram Bot ishga tushdi")
}

func (b *Bot) Stop() {
	if b.bot != nil {
		b.bot.Stop()
	}
}

func (b *Bot) isAuthorized(c tele.Context) bool {
	// Fail closed: without a configured owner chat nobody is authorized (the denial message shows the
	// caller's chat ID so the owner can put it into TELEGRAM_OWNER_CHAT_ID).
	if b.ownerChatID == 0 {
		return false
	}
	return c.Chat() != nil && c.Chat().ID == b.ownerChatID
}

func (b *Bot) ownerOnly(next tele.HandlerFunc) tele.HandlerFunc {
	return func(c tele.Context) error {
		if !b.isAuthorized(c) {
			var chatID int64
			if c.Chat() != nil {
				chatID = c.Chat().ID
			}
			return c.Send(fmt.Sprintf(
				"Kechirasiz, ushbu bot faqat do'kon egasi uchun himoyalangan.\nSizning Chat ID: %d",
				chatID,
			))
		}
		return next(c)
	}
}

func (b *Bot) registerHandlers() {
	b.bot.Handle("/start", b.ownerOnly(func(c tele.Context) error {
		ctx, cancel := b.shopCtx(5 * time.Second)
		defer cancel()
		return c.Send(b.startText(ctx))
	}))

	b.bot.Handle("/kafe", b.ownerOnly(func(c tele.Context) error {
		ctx, cancel := b.shopCtx(10 * time.Second)
		defer cancel()
		return c.Send(b.kafeText(ctx, c.Message().Payload, time.Now()), tele.ModeHTML)
	}))

	b.bot.Handle("/kuryer", b.ownerOnly(func(c tele.Context) error {
		ctx, cancel := b.shopCtx(10 * time.Second)
		defer cancel()
		return c.Send(b.kuryerText(ctx, time.Now()), tele.ModeHTML)
	}))

	b.bot.Handle("/nazorat", b.ownerOnly(func(c tele.Context) error {
		ctx, cancel := b.shopCtx(10 * time.Second)
		defer cancel()
		return c.Send(b.nazoratText(ctx, c.Message().Payload, time.Now()), tele.ModeHTML)
	}))

	b.bot.Handle("/taom", b.ownerOnly(func(c tele.Context) error {
		ctx, cancel := b.shopCtx(10 * time.Second)
		defer cancel()
		return c.Send(b.taomText(ctx, c.Message().Payload, time.Now()), tele.ModeHTML)
	}))

	b.bot.Handle("/xatolar", b.ownerOnly(func(c tele.Context) error {
		ctx, cancel := b.shopCtx(5 * time.Second)
		defer cancel()
		items, err := b.store.ListCrashReports(ctx, 5)
		if err != nil {
			return c.Send("Xatolik: crash hisobotlarni olib bo'lmadi.")
		}
		if len(items) == 0 {
			return c.Send("Ajoyib! POS terminallarda crash yoki jiddiy xatolik qayd etilmagan.")
		}
		var sb strings.Builder
		sb.WriteString("OXIRGI POS XATOLIK / CRASH LOGLARI\n")
		for _, r := range items {
			sb.WriteString(fmt.Sprintf("\n[%s] v%s (%s)\n%s: %s\nVaqt: %s\n",
				strings.ToUpper(r.Level), r.AppVersion, r.DeviceID, r.Title, r.Message, r.OccurredAt))
		}
		return c.Send(sb.String())
	}))

	b.bot.Handle("/bugun", b.ownerOnly(func(c tele.Context) error {
		ctx, cancel := b.shopCtx(5 * time.Second)
		defer cancel()
		sum, err := b.store.GetTodaySummary(ctx)
		if err != nil {
			return c.Send("Xatolik: bugungi hisobotni olib bo'lmadi.")
		}
		msg := fmt.Sprintf(
			"BUGUNGI SAVDO HISOBOTI\n\n"+
				"Cheklar soni: %d ta\n"+
				"Naqd: %s so'm\n"+
				"Karta/QR: %s so'm\n"+
				"Nasiya: %s so'm\n"+
				"-----------------\n"+
				"Jami tushum: %s so'm\n"+
				"Sof foyda: %s so'm",
			sum.SalesCount,
			formatUZS(sum.CashUZS),
			formatUZS(sum.CardUZS),
			formatUZS(sum.DebtUZS),
			formatUZS(sum.RevenueUZS),
			formatUZS(sum.ProfitUZS),
		)
		msg += b.cafeLines(ctx, "")
		return c.Send(msg)
	}))

	b.bot.Handle("/qoldiq", b.ownerOnly(func(c tele.Context) error {
		query := strings.TrimSpace(c.Message().Payload)
		ctx, cancel := b.shopCtx(5 * time.Second)
		defer cancel()
		items, err := b.store.SearchStock(ctx, query)
		if err != nil {
			return c.Send("Xatolik: qoldiqni olib bo'lmadi.")
		}
		if len(items) == 0 {
			return c.Send("Hech qanday tovar topilmadi.")
		}
		var sb strings.Builder
		sb.WriteString("OMBOR QOLDIG'I:\n\n")
		for _, p := range items {
			sb.WriteString(fmt.Sprintf("• %s — %s | Sotuv: %s so'm%s\n",
				p.Name, formatStock(p), formatUZS(p.SalePrice), perKgSuffix(p)))
		}
		return c.Send(sb.String())
	}))

	b.bot.Handle("/kam", b.ownerOnly(func(c tele.Context) error {
		ctx, cancel := b.shopCtx(5 * time.Second)
		defer cancel()
		items, err := b.store.GetLowStockProducts(ctx)
		if err != nil {
			return c.Send("Xatolik: kam qoldiq ro'yxatini olib bo'lmadi.")
		}
		if len(items) == 0 {
			return c.Send("Ajoyib! Kam qolgan tovarlar yo'q.")
		}
		var sb strings.Builder
		sb.WriteString("KAM QOLGAN / TUGAGAN TOVARLAR:\n\n")
		for _, p := range items {
			sb.WriteString(fmt.Sprintf("• %s — %s\n", p.Name, formatStock(p)))
		}
		// Reorder suggestions for products with a min_qty (PostgreSQL only; silently skipped otherwise).
		if rs, ok := b.store.(db.ReorderStore); ok {
			if re, rerr := rs.ReorderCandidates(ctx); rerr == nil {
				sb.WriteString(formatReorderLines(re, 10))
			}
		}
		return c.Send(sb.String())
	}))

	b.bot.Handle("/kunlik", b.ownerOnly(func(c tele.Context) error {
		ctx, cancel := b.shopCtx(10 * time.Second)
		defer cancel()
		return c.Send(b.BuildDailyDigest(ctx))
	}))

	b.bot.Handle("/qarz", b.ownerOnly(func(c tele.Context) error {
		ctx, cancel := b.shopCtx(5 * time.Second)
		defer cancel()
		debts, err := b.store.GetDebtSummary(ctx)
		if err != nil {
			return c.Send("Xatolik: qarzlarni olib bo'lmadi.")
		}
		msg := fmt.Sprintf(
			"QARZLAR HISOBOTI\n\n"+
				"Ta'minotchilarga qarz: %s so'm\n"+
				"Mijozlar nasiyasi: %s so'm",
			formatUZS(debts.SupplierDebtUZS),
			formatUZS(debts.CustomerDebtUZS),
		)
		return c.Send(msg)
	}))

	b.bot.Handle("/bonus", b.ownerOnly(func(c tele.Context) error {
		ctx, cancel := b.shopCtx(5 * time.Second)
		defer cancel()
		return c.Send(b.bonusText(ctx, c.Message().Payload))
	}))

	b.bot.Handle("/holat", b.ownerOnly(func(c tele.Context) error {
		ctx, cancel := b.shopCtx(5 * time.Second)
		defer cancel()
		st, err := b.store.GetServerStats(ctx)
		if err != nil {
			return c.Send("Xatolik: server holatini olib bo'lmadi.")
		}
		msg := fmt.Sprintf(
			"BARI BIZ! SERVER HOLATI\n\n"+
				"Baza dvigateli: %s\n"+
				"Faol tovarlar: %d ta\n"+
				"Jami cheklar: %d ta\n"+
				"Sinxronlangan hodisalar: %d ta",
			st.Engine, st.ProductsCount, st.SalesCount, st.SyncedEventsCount,
		)
		return c.Send(msg)
	}))

	// /litsenziya yarat <kun> [qurilma] <do'kon nomi>  |  royxat  |  bekor <kalit>  |  uzaytir <kalit> <kun>  |  bosh <kalit>
	b.bot.Handle("/litsenziya", b.ownerOnly(func(c tele.Context) error {
		if b.licenses == nil {
			return c.Send("Litsenziya tizimi sozlanmagan (LICENSE_SIGNING_KEY).")
		}
		args := c.Args()
		if len(args) == 0 {
			return c.Send("/litsenziya yarat <kun> <qurilma> <do'kon nomi>\n/litsenziya royxat\n/litsenziya uzaytir <kalit> <kun>\n/litsenziya bekor <kalit>\n/litsenziya bosh <kalit> (qurilmalarni bo'shatish)")
		}
		switch strings.ToLower(args[0]) {
		case "yarat":
			if len(args) < 4 {
				return c.Send("Format: /litsenziya yarat <kun> <qurilma soni> <do'kon nomi>")
			}
			days, err1 := strconv.Atoi(args[1])
			devs, err2 := strconv.Atoi(args[2])
			if err1 != nil || err2 != nil {
				return c.Send("Kun va qurilma soni raqam bo'lishi kerak.")
			}
			lic, err := b.licenses.CreateLicense(strings.Join(args[3:], " "), days, devs)
			if err != nil {
				return c.Send("Xato: " + err.Error())
			}
			return c.Send(fmt.Sprintf("Yangi litsenziya\nKalit: %s\nDo'kon: %s\nMuddat: %d kun (birinchi faollashtirishdan)\nQurilma: %d", lic.Key, lic.Customer, lic.DurationDays, lic.MaxDevices))
		case "royxat":
			list := b.licenses.ListLicenses()
			if len(list) == 0 {
				return c.Send("Litsenziyalar yo'q.")
			}
			var sb strings.Builder
			for i, l := range list {
				if i >= 15 {
					break
				}
				until := "faollashtirilmagan"
				if !l.ValidUntil.IsZero() {
					until = l.ValidUntil.Format("2006-01-02")
				}
				sb.WriteString(fmt.Sprintf("%s | %s | %s | %s | %d/%d\n", l.Key, l.Customer, l.Status, until, len(l.Activations), l.MaxDevices))
			}
			return c.Send(sb.String())
		case "profil":
			// /litsenziya profil <kalit> <provayder: off|mock> [INN] [markirovka: ha|yoq]
			if len(args) < 3 {
				return c.Send("Format: /litsenziya profil <kalit> <off|mock> [INN] [ha|yoq (markirovka)]")
			}
			p := license.Profile{EnforceMarking: true, Fiscal: license.FiscalProfile{Provider: strings.ToLower(args[2])}}
			if len(args) > 3 && args[3] != "-" {
				p.Fiscal.TIN = args[3]
			}
			if len(args) > 4 {
				p.EnforceMarking = strings.ToLower(args[4]) != "yoq"
			}
			if err := b.licenses.SetProfile(args[1], p); err != nil {
				return c.Send("Xato: " + err.Error())
			}
			return c.Send("Profil saqlandi. Do'kon keyingi yangilanishda (12 soat ichida) oladi.")
		case "bekor", "uzaytir", "bosh":
			if len(args) < 2 {
				return c.Send("Kalitni kiriting.")
			}
			var err error
			switch strings.ToLower(args[0]) {
			case "bekor":
				err = b.licenses.Revoke(args[1])
			case "bosh":
				err = b.licenses.ReleaseDevices(args[1])
			default:
				if len(args) < 3 {
					return c.Send("Format: /litsenziya uzaytir <kalit> <kun>")
				}
				days, convErr := strconv.Atoi(args[2])
				if convErr != nil {
					return c.Send("Kun raqam bo'lishi kerak.")
				}
				err = b.licenses.Extend(args[1], days)
			}
			if err != nil {
				return c.Send("Xato: " + err.Error())
			}
			return c.Send("Bajarildi.")
		}
		return c.Send("Noma'lum buyruq. /litsenziya")
	}))
}

// Telegram rejects messages over 4096 characters; stay safely below.
const maxAlertRunes = 3900

// truncateRunes cuts s to at most n runes (never in the middle of a UTF-8 sequence), appending an ellipsis
// when something was removed.
func truncateRunes(s string, n int) string {
	if n <= 0 {
		return ""
	}
	r := []rune(s)
	if len(r) <= n {
		return s
	}
	if n == 1 {
		return string(r[:1])
	}
	return string(r[:n-1]) + "…"
}

func (b *Bot) sendAlert(text string) {
	if b.bot == nil || b.ownerChatID == 0 {
		return
	}
	text = truncateRunes(text, maxAlertRunes)
	if _, err := b.bot.Send(&tele.Chat{ID: b.ownerChatID}, text); err != nil {
		log.Printf("Telegram alert yuborilmadi: %v", err)
	}
}

func (b *Bot) NotifyIntake(rec models.StockIntakeRecord) {
	msg := fmt.Sprintf(
		"YANGI KIRIM (OMBOR)\n"+
			"Tovar: %s\n"+
			"Miqdor: %s\n"+
			"Ta'minotchi: %s\n"+
			"Jami summa: %s so'm | Qarz: %s so'm",
		rec.ProductName, formatIntakeQty(rec),
		rec.SupplierName, formatUZS(rec.TotalCost), formatUZS(rec.DebtUZS),
	)
	b.sendAlert(msg)
}

func (b *Bot) NotifyLowStock(p models.Product) {
	msg := fmt.Sprintf(
		"OGOHLANTIRISH: KAM QOLDIQ!\n"+
			"Tovar: %s\n"+
			"Qolgan: %s",
		p.Name, formatStock(p),
	)
	b.sendAlert(msg)
}

func (b *Bot) NotifyShiftClosed(sh models.Shift) {
	total := sh.TotalCashSales + sh.TotalCardSales + sh.TotalDebtSales
	msg := fmt.Sprintf(
		"Z-HISOBOT (SMENA #%d YOPILDI)\n"+
			"Kassir: %s\n"+
			"Cheklar: %d ta\n"+
			"Naqd: %s so'm\n"+
			"Karta/QR: %s so'm\n"+
			"Nasiya: %s so'm\n"+
			"Jami tushum: %s so'm\n"+
			"SOF FOYDA: %s so'm",
		sh.ShiftNumber, sh.CashierName, sh.TotalSalesCount,
		formatUZS(sh.TotalCashSales), formatUZS(sh.TotalCardSales),
		formatUZS(sh.TotalDebtSales), formatUZS(total), formatUZS(sh.NetProfit),
	)
	if b.bot != nil && b.store != nil && sh.ID != "" {
		ctx, cancel := b.shopCtx(5 * time.Second)
		msg += b.cafeLines(ctx, sh.ID)
		cancel()
	}
	b.sendAlert(msg)
}

func (b *Bot) NotifyInventoryAudit(audit models.InventoryAuditRecord) {
	var sb strings.Builder
	sb.WriteString(fmt.Sprintf(
		"OMBOR INVENTARIZATSIYASI YAKUNLANDI\n"+
			"Nomi: %s\n"+
			"Mas'ul: %s\n"+
			"Sanaldi: %d / %d ta tovar\n"+
			"Tafovutli tovarlar: %d ta\n"+
			"Moliyaviy farq: %s so'm",
		audit.Title, audit.AuditorName, audit.CountedProducts, audit.TotalProducts,
		audit.DiscrepancyCount, formatUZS(audit.TotalDiffValueUZS),
	))
	if len(audit.Items) > 0 {
		sb.WriteString("\n\nAsosiy tafovutlar:")
		shown := 0
		for _, item := range audit.Items {
			if item.DiffQty == 0 {
				continue
			}
			sign := ""
			if item.DiffQty > 0 {
				sign = "+"
			}
			if item.IsWeighed {
				sb.WriteString(fmt.Sprintf("\n• %s: %s -> %s (%s%s | %s so'm)",
					item.ProductName, formatKg(item.ExpectedQty), formatKg(item.CountedQty), sign, formatKg(item.DiffQty), formatUZS(item.DiffValueUZS)))
			} else {
				sb.WriteString(fmt.Sprintf("\n• %s: %d -> %d (%s%d dona | %s so'm)",
					item.ProductName, item.ExpectedQty, item.CountedQty, sign, item.DiffQty, formatUZS(item.DiffValueUZS)))
			}
			shown++
			if shown >= 10 {
				break
			}
		}
	}
	b.sendAlert(sb.String())
}

func (b *Bot) NotifyCrashReport(rep models.CrashReport) {
	// Every client-supplied field is bounded (on rune boundaries) so the whole alert stays far below
	// Telegram's 4096 character limit.
	trace := truncateRunes(strings.TrimSpace(rep.StackTrace), 600)
	rep.Level = truncateRunes(rep.Level, 20)
	rep.StoreName = truncateRunes(rep.StoreName, 100)
	rep.DeviceID = truncateRunes(rep.DeviceID, 100)
	rep.AppVersion = truncateRunes(rep.AppVersion, 40)
	rep.OSInfo = truncateRunes(rep.OSInfo, 100)
	rep.Title = truncateRunes(rep.Title, 200)
	rep.Message = truncateRunes(rep.Message, 800)
	rep.OccurredAt = truncateRunes(rep.OccurredAt, 40)
	rep.Context = truncateRunes(rep.Context, 600)
	var sb strings.Builder
	sb.WriteString(fmt.Sprintf(
		"POS %s XABARI\n"+
			"Do'kon: %s\n"+
			"Qurilma: %s (v%s | %s)\n"+
			"Sarlavha: %s\n"+
			"Xato: %s\n"+
			"Vaqt: %s",
		strings.ToUpper(rep.Level),
		rep.StoreName,
		rep.DeviceID,
		rep.AppVersion,
		rep.OSInfo,
		rep.Title,
		rep.Message,
		rep.OccurredAt,
	))
	if rep.Context != "" {
		sb.WriteString("\nKontekst: " + rep.Context)
	}
	if trace != "" {
		sb.WriteString("\n\nStack:\n" + trace)
	}
	b.sendAlert(sb.String())
}

func formatUZS(v int64) string {
	neg := v < 0
	if neg {
		v = -v
	}
	s := fmt.Sprintf("%d", v)
	n := len(s)
	var sb strings.Builder
	if neg {
		sb.WriteByte('-')
	}
	for i := 0; i < n; i++ {
		if i > 0 && (n-i)%3 == 0 {
			sb.WriteByte(' ')
		}
		sb.WriteByte(s[i])
	}
	return sb.String()
}

func formatPacks(stockQty, packQty int64) string {
	if packQty <= 1 || stockQty <= 0 {
		return fmt.Sprintf("%d dona", stockQty)
	}
	packs := stockQty / packQty
	rem := stockQty % packQty
	if packs == 0 {
		return fmt.Sprintf("%d dona", rem)
	}
	if rem == 0 {
		return fmt.Sprintf("%d blok", packs)
	}
	return fmt.Sprintf("%d blok + %d dona", packs, rem)
}

// formatKg renders grams as kilograms with up to 3 decimals and an Uzbek decimal comma ("12,5 kg").
func formatKg(grams int64) string {
	sign := ""
	if grams < 0 {
		sign = "-"
		grams = -grams
	}
	whole, frac := grams/1000, grams%1000
	out := fmt.Sprintf("%s%d", sign, whole)
	if frac != 0 {
		out += "," + strings.TrimRight(fmt.Sprintf("%03d", frac), "0")
	}
	return out + " kg"
}

// formatStock shows a product's stock: kilograms for weighed products, blok/dona (with the total) otherwise.
func formatStock(p models.Product) string {
	if p.IsWeighed {
		return formatKg(p.StockQty)
	}
	return fmt.Sprintf("%s (Jami: %d dona)", formatPacks(p.StockQty, p.PackQty), p.StockQty)
}

func perKgSuffix(p models.Product) string {
	if p.IsWeighed {
		return " (1 kg uchun)"
	}
	return ""
}

func formatIntakeQty(rec models.StockIntakeRecord) string {
	if rec.IsWeighed {
		return formatKg(rec.TotalBaseQty)
	}
	return fmt.Sprintf("%d blok + %d dona (Jami: %d dona)", rec.PacksQty, rec.UnitsQty, rec.TotalBaseQty)
}

// cafeLines returns the cafe block of /bugun (shiftID "") or of a shift's Z-report. Empty for a plain shop: no
// cafe orders in the period and business_type shop (or no profile). Errors also yield "" (the report still goes).
func (b *Bot) cafeLines(ctx context.Context, shiftID string) string {
	cs, ok := b.store.(db.CafeStore)
	if !ok {
		return ""
	}
	var st models.CafeStats
	var err error
	if shiftID == "" {
		st, err = cs.CafeStatsToday(ctx)
	} else {
		st, err = cs.CafeStatsForShift(ctx, shiftID)
	}
	if err != nil {
		log.Printf("Telegram: kafe statistikasi olinmadi: %v", err)
		return ""
	}
	if st.Orders == 0 {
		f, ferr := cs.GetShopFeatures(ctx)
		if ferr != nil || models.BusinessType(f.Features) == models.BusinessShop {
			return ""
		}
	}
	return formatCafeLines(st)
}

// formatCafeLines renders the cafe block appended to /bugun and the Z-report. The delivery fee line appears only
// when there were delivery fees (own couriers), so the block of other cafes is unchanged.
func formatCafeLines(st models.CafeStats) string {
	out := fmt.Sprintf(
		"\n-----------------\n"+
			"Buyurtmalar: %d ta • O'rtacha chek: %s so'm\n"+
			"Shu yerda: %d • Olib ketish: %d • Yetkazish: %d\n"+
			"Xizmat haqi: %s so'm",
		st.Orders, formatUZS(st.AvgCheckUZS()),
		st.DineIn, st.Takeaway, st.Delivery,
		formatUZS(st.ServiceChargeUZS),
	)
	if st.DeliveryFeeUZS > 0 {
		out += fmt.Sprintf("\nYetkazish haqi: %s so'm", formatUZS(st.DeliveryFeeUZS))
	}
	return out
}

// bonusText is the /bonus <telefon> reply: the cafe loyalty balance of a phone and its last few entries.
func (b *Bot) bonusText(ctx context.Context, rawPhone string) string {
	if strings.TrimSpace(rawPhone) == "" {
		return "Telefon raqamini yozing: /bonus 90 123 45 67"
	}
	phone, err := models.NormalizeUzPhone(rawPhone)
	if err != nil {
		return "Telefon raqami noto'g'ri. Namuna: /bonus 90 123 45 67"
	}
	ls, ok := b.store.(db.LoyaltyStore)
	if !ok {
		return "Bonus tizimi bu serverda yo'q."
	}
	bal, err := ls.LoyaltyBalance(ctx, phone, 5)
	if err != nil {
		return "Xatolik: bonus qoldig'ini olib bo'lmadi."
	}
	var sb strings.Builder
	sb.WriteString(fmt.Sprintf("BONUS: %s\nQoldiq: %s so'm\n", phone, formatUZS(bal.Balance)))
	if len(bal.Entries) == 0 {
		sb.WriteString("Hali bonus yozuvlari yo'q.")
		return sb.String()
	}
	sb.WriteString("\nOxirgi yozuvlar:\n")
	for _, e := range bal.Entries {
		label := "yig'ildi"
		switch e.Kind {
		case models.LoyaltyKindSpend:
			label = "sarflandi"
		case models.LoyaltyKindRefund:
			label = "vozvrat"
		}
		sign := ""
		if e.Delta > 0 {
			sign = "+"
		}
		day := e.CreatedAt
		if len(day) > 10 {
			day = day[:10]
		}
		sb.WriteString(fmt.Sprintf("• %s %s%s so'm (%s)\n", day, sign, formatUZS(e.Delta), label))
	}
	return sb.String()
}

// digestTopN is how many low-stock names the daily digest lists.
const digestTopN = 10

// deadStockDays is the no-sale window after which stock on hand counts as dead.
const deadStockDays = 60

// FormatDigest renders the daily digest. It carries product names and counts only: never customer names or
// phone numbers. deadCount < 0 means "unknown" and omits that line.
func FormatDigest(lowNames []string, lowCount, deadCount int) string {
	var sb strings.Builder
	sb.WriteString("KUNLIK XULOSA\n\n")
	if lowCount == 0 {
		sb.WriteString("Kam qolgan tovar yo'q.\n")
	} else {
		sb.WriteString(fmt.Sprintf("Kam qolgan tovarlar: %d ta\n", lowCount))
		for i, n := range lowNames {
			if i >= digestTopN {
				break
			}
			sb.WriteString("• " + truncateRunes(n, 60) + "\n")
		}
		if lowCount > digestTopN {
			sb.WriteString(fmt.Sprintf("... va yana %d ta\n", lowCount-digestTopN))
		}
	}
	if deadCount >= 0 {
		sb.WriteString(fmt.Sprintf("\nHarakatsiz tovar (%d kun sotilmagan): %d ta\n", deadStockDays, deadCount))
	}
	return sb.String()
}

// formatReorderLines renders up to limit reorder suggestions ("" when there are none).
func formatReorderLines(items []db.ReorderItem, limit int) string {
	var sb strings.Builder
	n := 0
	for _, it := range items {
		if it.SuggestedQty <= 0 {
			continue
		}
		if n == 0 {
			sb.WriteString("\nBUYURTMA TAVSIYASI:\n")
		}
		if n >= limit {
			break
		}
		n++
		sb.WriteString(fmt.Sprintf("• %s — %s kerak\n", it.Name, formatStock(models.Product{
			StockQty: it.SuggestedQty, PackQty: it.PackQty,
		})))
	}
	return sb.String()
}

// BuildDailyDigest gathers the digest figures for the bot's shop. Failures degrade to a shorter digest.
func (b *Bot) BuildDailyDigest(ctx context.Context) string {
	var names []string
	count := 0
	if items, err := b.store.GetLowStockProducts(ctx); err == nil {
		count = len(items)
		for _, p := range items {
			names = append(names, p.Name)
		}
	}
	dead := -1
	if rs, ok := b.store.(db.ReorderStore); ok {
		if n, err := rs.DeadStockCount(ctx, deadStockDays, time.Now()); err == nil {
			dead = n
		}
	}
	return FormatDigest(names, count, dead) + b.cafeDigestSection(ctx, time.Now())
}

// startHelp is the /start command list of every shop; cafeStartHelp is added for fast-food / cafe shops only.
const startHelp = "Assalomu alaykum! Bari Biz! — Do'kon egasi nazorat boti.\n\n" +
	"Buyruqlar:\n" +
	"/bugun — Bugungi savdo va sof foyda\n" +
	"/qoldiq <nomi> — Ombor qoldig'ini tekshirish\n" +
	"/kam — Kam qolgan va tugagan tovarlar\n" +
	"/kunlik — Kunlik xulosa (kam qolgan, harakatsiz tovar)\n" +
	"/qarz — Ta'minotchi va nasiya qarzlari\n" +
	"/bonus <telefon> — Mijozning bonus (keshbek) qoldig'i\n" +
	"/holat — Server va sinxronizatsiya holati\n" +
	"/xatolar — POS terminallardagi oxirgi crash/loglar"

const cafeStartHelp = "\n/kafe [bugun|kecha|hafta] — Kafe hisoboti (TOP taomlar, soatlar)\n" +
	"/taom <nomi> — Taomning 7 kunlik savdosi va stop holati\n" +
	"/kuryer — Bugungi yetkazmalar kuryerlar bo'yicha (naqd topshirildi / kuryerlarda)\n" +
	"/nazorat [on|off] — Nazorat: vozvrat, oshxona kechikishi, javobsiz chaqiruv, kuryerda naqd, katta chegirma"

func (b *Bot) startText(ctx context.Context) string {
	if b.isCafeShop(ctx) {
		return startHelp + cafeStartHelp
	}
	return startHelp
}

// SendDailyDigest pushes the digest to the owner. Scheduled by RunDailyDigest when DAILY_DIGEST=true.
func (b *Bot) SendDailyDigest() {
	if b == nil {
		return
	}
	ctx, cancel := b.shopCtx(10 * time.Second)
	defer cancel()
	b.sendAlert(b.BuildDailyDigest(ctx))
}
