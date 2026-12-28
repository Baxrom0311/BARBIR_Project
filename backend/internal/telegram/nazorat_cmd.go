package telegram

import (
	"context"
	"fmt"
	"log"
	"strconv"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/models"
)

// The /nazorat owner command: switch the cafe alerts on/off and change their thresholds (Telegram HTML replies).

const nazoratNeedsPG = "Nazorat faqat PostgreSQL bazali serverda ishlaydi."

const nazoratHelp = "<b>Buyruqlar</b>\n" +
	"/nazorat on — yoqish • /nazorat off — o'chirish\n" +
	"/nazorat vozvrat 80000 — shu summadan katta vozvrat (oshxonaga yuborilgan buyurtma vozvrati doim xabar qilinadi)\n" +
	"/nazorat smena 3 20 — bitta kassir smenada 3 ta vozvrat yoki sotuvlarining 20% i (kamida 10 ta sotuv)\n" +
	"/nazorat oshxona 2 — tayyorlash vaqti kechikish chegarasidan necha marta oshsa\n" +
	"/nazorat chaqiruv 5 — mehmon chaqiruviga necha daqiqa javob berilmasa (1–15)\n" +
	"/nazorat kuryer 2 — kuryer naqd pul bilan necha soat qaytmasa (1–24)\n" +
	"/nazorat chegirma 50000 — bitta chekda chegirma + bonus shu summadan katta\n" +
	"/nazorat standart — standart qiymatlar\n" +
	"Qiymat 0 — shu qoidani o'chiradi."

// nazoratText is the /nazorat reply. now is injected for tests.
func (b *Bot) nazoratText(ctx context.Context, payload string, now time.Time) string {
	as, ok := b.store.(db.CafeAlertStore)
	if !ok {
		return nazoratNeedsPG
	}
	if !b.isCafeShop(ctx) {
		return cafeOnlyHint
	}
	cur, err := as.GetCafeAlertSettings(ctx)
	if err != nil {
		log.Printf("Telegram: /nazorat sozlamasi olinmadi: %v", err)
		return "Xatolik: nazorat sozlamasini olib bo'lmadi."
	}
	args := strings.Fields(strings.ToLower(payload))
	if len(args) == 0 || args[0] == "holat" {
		return formatNazoratStatus(cur) + "\n\n" + nazoratHelp
	}
	if args[0] == "yordam" || args[0] == "help" {
		return nazoratHelp
	}
	next, errMsg := applyNazoratArgs(cur, args)
	if errMsg != "" {
		return errMsg + "\n\n" + nazoratHelp
	}
	saved, err := as.SetCafeAlertSettings(ctx, next, now)
	if err != nil {
		log.Printf("Telegram: /nazorat saqlanmadi: %v", err)
		return "Xatolik: nazorat sozlamasini saqlab bo'lmadi."
	}
	prefix := "Saqlandi."
	switch {
	case saved.Enabled && !cur.Enabled:
		prefix = "Nazorat yoqildi. Bundan keyingi hodisalar haqida xabar beriladi (har daqiqada tekshiriladi)."
	case !saved.Enabled && cur.Enabled:
		prefix = "Nazorat o'chirildi."
	}
	return prefix + "\n\n" + formatNazoratStatus(saved)
}

// parseAmount reads "80000", "80 000", "80_000" or "80.000" (the remaining args joined).
func parseAmount(args []string) (int64, bool) {
	s := strings.Join(args, "")
	s = strings.NewReplacer("_", "", ".", "", ",", "", "'", "").Replace(s)
	s = strings.TrimSuffix(s, "so'm")
	s = strings.TrimSuffix(s, "som")
	v, err := strconv.ParseInt(s, 10, 64)
	return v, err == nil
}

func parseSmall(arg string) (int64, bool) {
	v, err := strconv.ParseInt(strings.TrimSuffix(arg, "%"), 10, 64)
	return v, err == nil
}

// applyNazoratArgs applies one /nazorat subcommand. errMsg != "" when the arguments are invalid.
func applyNazoratArgs(s models.CafeAlertSettings, args []string) (models.CafeAlertSettings, string) {
	rest := args[1:]
	switch args[0] {
	case "on", "yoq", "yoqish":
		s.Enabled = true
		return s, ""
	case "off", "o'chir", "ochir", "o'chirish":
		s.Enabled = false
		return s, ""
	case "standart", "default":
		d := models.DefaultCafeAlertSettings()
		d.Enabled, d.EnabledAt = s.Enabled, s.EnabledAt
		return d, ""
	case "vozvrat", "chegirma":
		v, ok := parseAmount(rest)
		if !ok || v < 0 || v > models.AlertMaxUZS {
			return s, "Summani raqam bilan yozing: /nazorat " + args[0] + " 50000"
		}
		if args[0] == "vozvrat" {
			s.RefundMinUZS = v
		} else {
			s.DiscountMinUZS = v
		}
		return s, ""
	case "smena":
		if len(rest) < 1 || len(rest) > 2 {
			return s, "Format: /nazorat smena 3 20 (vozvratlar soni va foiz)"
		}
		n, ok := parseSmall(rest[0])
		if !ok || n < 0 || n > models.AlertMaxShiftCount {
			return s, fmt.Sprintf("Vozvratlar soni 0–%d bo'lsin.", models.AlertMaxShiftCount)
		}
		s.ShiftRefunds = n
		if len(rest) == 2 {
			p, ok := parseSmall(rest[1])
			if !ok || p < 0 || p > models.AlertMaxPct {
				return s, "Foiz 0–100 bo'lsin."
			}
			s.ShiftRefundPct = p
		}
		return s, ""
	case "oshxona":
		v, ok := oneSmall(rest)
		if !ok || v < 0 || v > models.AlertMaxLateFactor {
			return s, fmt.Sprintf("Oshxona koeffitsienti 0–%d bo'lsin (masalan 2).", models.AlertMaxLateFactor)
		}
		s.LateFactor = v
		return s, ""
	case "chaqiruv":
		v, ok := oneSmall(rest)
		if !ok || v < 0 || v > models.AlertMaxCallMin {
			return s, fmt.Sprintf("Daqiqa 0–%d bo'lsin (chaqiruv %d daqiqa faol turadi).", models.AlertMaxCallMin, models.AlertMaxCallMin)
		}
		s.CallAckMin = v
		return s, ""
	case "kuryer":
		v, ok := oneSmall(rest)
		if !ok || v < 0 || v*60 > models.AlertMaxCODMinutes {
			return s, "Soat 0–24 bo'lsin."
		}
		s.CODMinutes = v * 60
		return s, ""
	}
	return s, "Noma'lum buyruq."
}

func oneSmall(rest []string) (int64, bool) {
	if len(rest) != 1 {
		return 0, false
	}
	return parseSmall(rest[0])
}

// formatNazoratStatus lists the switch and every rule with its threshold.
func formatNazoratStatus(s models.CafeAlertSettings) string {
	var sb strings.Builder
	state := "O'CHIQ"
	if s.Enabled {
		state = "YOQILGAN"
	}
	sb.WriteString("<b>NAZORAT</b> (kafe ogohlantirishlari): <b>" + state + "</b>\n")
	off := "o'chiq"
	refund := "oshxonaga yuborilgan buyurtma"
	if s.RefundMinUZS > 0 {
		refund += " yoki " + formatUZS(s.RefundMinUZS) + " so'm dan katta"
	}
	sb.WriteString("1. Vozvrat: " + refund + "\n")
	shift := off
	switch {
	case s.ShiftRefunds > 0 && s.ShiftRefundPct > 0:
		shift = fmt.Sprintf("smenada %d ta yoki sotuvlarning %d%% i", s.ShiftRefunds, s.ShiftRefundPct)
	case s.ShiftRefunds > 0:
		shift = fmt.Sprintf("smenada %d ta", s.ShiftRefunds)
	case s.ShiftRefundPct > 0:
		shift = fmt.Sprintf("sotuvlarning %d%% i", s.ShiftRefundPct)
	}
	sb.WriteString("2. Bitta kassirning ko'p vozvrati: " + shift + "\n")
	late := off
	if s.LateFactor > 0 {
		late = fmt.Sprintf("tayyorlash > %d × kechikish chegarasi (15 daqiqada bitta xulosa)", s.LateFactor)
	}
	sb.WriteString("3. Oshxona kechikishi: " + late + "\n")
	call := off
	if s.CallAckMin > 0 {
		call = fmt.Sprintf("%d daqiqa javobsiz", s.CallAckMin)
	}
	sb.WriteString("4. Mehmon chaqiruvi (QR): " + call + "\n")
	cod := off
	if s.CODMinutes > 0 {
		cod = fmtSpan(time.Duration(s.CODMinutes)*time.Minute) + " dan ko'p"
	}
	sb.WriteString("5. Kuryerda naqd pul: " + cod + "\n")
	disc := off
	if s.DiscountMinUZS > 0 {
		disc = formatUZS(s.DiscountMinUZS) + " so'm dan katta"
	}
	sb.WriteString("6. Chegirma + bonus (bitta chek): " + disc)
	return sb.String()
}
