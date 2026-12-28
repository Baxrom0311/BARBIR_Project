package alerts

import (
	"fmt"
	"sort"
	"strings"
	"time"
)

// criticalRenotify: an unacknowledged critical alert is repeated this often until it is acked or resolved.
const criticalRenotify = 6 * time.Hour

// maxMessageRunes keeps one Telegram message under the 4096 character limit.
const maxMessageRunes = 3500

// Alert is one row of the alerts table plus its notification history.
type Alert struct {
	ID           int64          `json:"id"`
	Rule         string         `json:"rule"`
	Severity     string         `json:"severity"`
	ShopID       string         `json:"shop_id"`
	ShopName     string         `json:"shop_name,omitempty"`
	DeviceID     string         `json:"device_id,omitempty"`
	Fingerprint  string         `json:"fingerprint"`
	FirstSeen    time.Time      `json:"first_seen"`
	LastSeen     time.Time      `json:"last_seen"`
	ResolvedAt   *time.Time     `json:"resolved_at"`
	Details      map[string]any `json:"details"`
	AckedBy      string         `json:"acked_by,omitempty"`
	AckedAt      *time.Time     `json:"acked_at"`
	LastNotified *time.Time     `json:"last_notified_at"`
	Notified     int            `json:"notifications"`
}

// ShouldNotify is the re-notify policy:
//   - nothing before notifyAfter has passed since the alert opened (flapping printers);
//   - info alerts never page (they only appear in the daily summary);
//   - the first message goes out once;
//   - an acknowledged alert is quiet;
//   - a critical one repeats every criticalRenotify until acked; a warning is sent once.
func ShouldNotify(severity string, firstSeen time.Time, lastNotified, ackedAt *time.Time, notifyAfter time.Duration, now time.Time) bool {
	if severity == SevInfo || ackedAt != nil {
		return false
	}
	if now.Sub(firstSeen) < notifyAfter {
		return false
	}
	if lastNotified == nil {
		return true
	}
	return severity == SevCritical && now.Sub(*lastNotified) >= criticalRenotify
}

// ruleTitles are the Uzbek one-line explanations shown in vendor messages.
var ruleTitles = map[string]string{
	RuleDeviceSilent4h:  "Kassa ish vaqtida 4 soatdan ko'p aloqaga chiqmadi",
	RuleDeviceSilent24h: "Kassa 24 soatdan ko'p jim",
	RuleDeviceSilent14d: "Kassa 14 kundan ko'p jim (yo'qolgan bo'lishi mumkin)",
	RuleShopSilent72h:   "Do'konning hech bir qurilmasi 72 soat jim (churn xavfi)",
	RuleSyncBacklog:     "Sinxron navbati to'planib qolgan",
	RuleSyncFailed:      "Serverga yuborilmagan (xato) hodisalar bor",
	RuleSyncRejected:    "Server rad etgan hodisalar ko'paydi (oxirgi 1 soat)",
	RuleDBCheckFailed:   "Kassa bazasi tekshiruvi (quick_check / integrity) xato",
	RuleBackupStale:     "Kassa zaxira nusxasi 48 soatdan eski",
	RuleServerBackup:    "Server zaxira nusxasi eski yoki topilmadi",
	RuleSalesDropDay:    "Kechagi cheklar soni o'tgan 4 haftaning shu kunidagi o'rtachasidan 40% dan kam",
	RuleUsageDrop:       "Oxirgi 7 kun cheklari 4 haftalik o'rtachadan 40% dan kam",
	RuleOrphanShop:      "Do'kon hech bir tenant (mijoz) yozuviga bog'lanmagan",
	RuleTrialEnding:     "Sinov muddati tugayapti",
	RuleLicenseExpiring: "Litsenziya muddati tugayapti",
	RulePrinterError:    "Printer 30 daqiqadan ko'p ishlamayapti",
	RuleDiskLow:         "Kassa diskida 1 GB dan kam joy qoldi",
	RuleClockSkew:       "Kassa soati serverdan 5 daqiqadan ko'p farq qiladi",
	RuleCrashLoop:       "Kassa ilovasi qayta-qayta yiqilmoqda",
}

// RuleTitle returns the Uzbek title of a rule (the code itself when unknown).
func RuleTitle(rule string) string {
	if t, ok := ruleTitles[rule]; ok {
		return t
	}
	return rule
}

func severityLabel(sev string) string {
	switch sev {
	case SevCritical:
		return "KRITIK"
	case SevWarn:
		return "OGOHLANTIRISH"
	}
	return "MA'LUMOT"
}

// detailDenylist: keys that may exist in details (for the admin API) but never go to Telegram.
var detailDenylist = map[string]bool{"last_error": true}

// shopLabel renders "Name (shop_id)", or the id alone; server-level alerts have no shop.
func shopLabel(shopID, name string) string {
	if shopID == "" {
		return "server"
	}
	if name = clip(name, 60); name != "" {
		return name + " (" + shopID + ")"
	}
	return shopID
}

// FormatAlert renders one vendor message block. kind is "open", "renotify" or "resolved".
func FormatAlert(a Alert, kind string, now time.Time) string {
	var b strings.Builder
	switch kind {
	case "resolved":
		b.WriteString("HAL QILINDI: " + RuleTitle(a.Rule) + "\n")
	case "renotify":
		fmt.Fprintf(&b, "[%s] TAKROR (tasdiqlanmagan, %d soatdan beri): %s\n", severityLabel(a.Severity), int(now.Sub(a.FirstSeen).Hours()), RuleTitle(a.Rule))
	default:
		fmt.Fprintf(&b, "[%s] %s\n", severityLabel(a.Severity), RuleTitle(a.Rule))
	}
	b.WriteString("Do'kon: " + shopLabel(a.ShopID, a.ShopName) + "\n")
	if a.DeviceID != "" {
		dev := clip(a.DeviceID, 64)
		if k, ok := a.Details["kassa_no"]; ok && fmt.Sprint(k) != "0" {
			dev = "Kassa " + fmt.Sprint(k) + " (" + dev + ")"
		}
		b.WriteString("Qurilma: " + dev + "\n")
	}
	b.WriteString("Qoida: " + a.Rule)
	if d := formatDetails(a.Details); d != "" {
		b.WriteString("\nTafsilot: " + d)
	}
	if kind != "resolved" {
		fmt.Fprintf(&b, "\nAlert #%d", a.ID)
	}
	return b.String()
}

func formatDetails(d map[string]any) string {
	keys := make([]string, 0, len(d))
	for k := range d {
		if !detailDenylist[k] && k != "kassa_no" {
			keys = append(keys, k)
		}
	}
	sort.Strings(keys)
	parts := make([]string, 0, len(keys))
	for _, k := range keys {
		parts = append(parts, k+"="+clip(fmt.Sprint(formatDetailValue(d[k])), 60))
	}
	return strings.Join(parts, ", ")
}

// Chunk is one Telegram message and the indexes of the blocks it carries, so the caller records notifications
// only for delivered blocks.
type Chunk struct {
	Text    string
	Indexes []int
}

// ChunkBlocks packs message blocks into as few messages of at most limit runes as possible (header first, a
// blank line between blocks). A block longer than a whole message is truncated.
func ChunkBlocks(header string, blocks []string, limit int) []Chunk {
	var out []Chunk
	var cur Chunk
	size := 0
	flush := func() {
		if len(cur.Indexes) > 0 {
			out = append(out, cur)
		}
		cur, size = Chunk{}, 0
	}
	for i, blk := range blocks {
		blk = truncateRunes(blk, limit-len([]rune(header))-2)
		n := len([]rune(blk)) + 2
		if len(cur.Indexes) > 0 && size+n > limit {
			flush()
		}
		if len(cur.Indexes) == 0 {
			cur.Text = header
			size = len([]rune(header))
		}
		cur.Text += "\n\n" + blk
		size += n
		cur.Indexes = append(cur.Indexes, i)
	}
	flush()
	return out
}

func truncateRunes(s string, n int) string {
	if n <= 0 {
		return ""
	}
	r := []rune(s)
	if len(r) <= n {
		return s
	}
	return string(r[:n])
}

// NewShop is a shop that appeared in the last 24 hours (first device or account link).
type NewShop struct {
	ShopID string
	Name   string
	At     time.Time
}

// FormatSummary renders the daily 09:00 vendor summary.
func FormatSummary(now time.Time, open []Alert, newShops []NewShop) string {
	var b strings.Builder
	fmt.Fprintf(&b, "VENDOR KUNLIK XULOSA (%s)\n", now.In(tashkent).Format("2006-01-02"))
	counts := map[string]int{}
	var silent, critical []Alert
	for _, a := range open {
		counts[a.Severity]++
		if a.Rule == RuleShopSilent72h {
			silent = append(silent, a)
		}
		if a.Severity == SevCritical && a.AckedAt == nil {
			critical = append(critical, a)
		}
	}
	fmt.Fprintf(&b, "\nOchiq alertlar: %d kritik, %d ogohlantirish, %d ma'lumot\n", counts[SevCritical], counts[SevWarn], counts[SevInfo])
	if len(critical) > 0 {
		b.WriteString("\nTasdiqlanmagan kritik:\n")
		for i, a := range critical {
			if i == 15 {
				fmt.Fprintf(&b, "... va yana %d ta\n", len(critical)-15)
				break
			}
			fmt.Fprintf(&b, "- #%d %s: %s\n", a.ID, shopLabel(a.ShopID, a.ShopName), a.Rule)
		}
	}
	fmt.Fprintf(&b, "\nJim do'konlar (72 soat+): %d\n", len(silent))
	for i, a := range silent {
		if i == 15 {
			fmt.Fprintf(&b, "... va yana %d ta\n", len(silent)-15)
			break
		}
		fmt.Fprintf(&b, "- %s, %v soat\n", shopLabel(a.ShopID, a.ShopName), formatDetailValue(a.Details["silent_hours"]))
	}
	fmt.Fprintf(&b, "\nYangi do'konlar (24 soat): %d\n", len(newShops))
	for i, s := range newShops {
		if i == 15 {
			fmt.Fprintf(&b, "... va yana %d ta\n", len(newShops)-15)
			break
		}
		fmt.Fprintf(&b, "- %s\n", shopLabel(s.ShopID, s.Name))
	}
	return truncateRunes(b.String(), maxMessageRunes)
}

// formatDetailValue prints whole JSON numbers (float64 after a database round trip) without a fraction.
func formatDetailValue(v any) any {
	if f, ok := v.(float64); ok && f == float64(int64(f)) {
		return int64(f)
	}
	if v == nil {
		return "?"
	}
	return v
}

// NextSummary returns the next moment strictly after now at which Tashkent time shows hour:00.
func NextSummary(now time.Time, hour int) time.Time {
	l := now.In(tashkent)
	next := time.Date(l.Year(), l.Month(), l.Day(), hour, 0, 0, 0, tashkent)
	if !next.After(l) {
		next = next.AddDate(0, 0, 1)
	}
	return next
}
