package ai

import (
	"fmt"
	"math"
	"strings"
	"time"
	"unicode/utf8"
)

// Line flags. The review UI highlights flagged lines.
const (
	FlagLineMath      = "line_math"
	FlagQtyMissing    = "qty_missing"
	FlagPriceMissing  = "price_missing"
	FlagUnitUnknown   = "unit_unknown"
	FlagLowConfidence = "low_confidence"
	FlagNameMissing   = "name_missing"
	FlagNegative      = "negative_value"
	FlagAbsurd        = "absurd_value"
)

const (
	maxQty        = 1_000_000
	maxMoney      = 100_000_000_000 // 100 mlrd so'm: nothing on a shop receipt is larger
	maxNameRunes  = 200
	lowConfidence = 0.5
)

// Item is one validated receipt line. Money is integer so'm; qty may be fractional (kg).
type Item struct {
	Idx       int      `json:"idx"`
	Name      string   `json:"name"`
	Qty       float64  `json:"qty"`
	Unit      string   `json:"unit"`
	UnitPrice int64    `json:"unit_price"`
	Total     int64    `json:"total"`
	Flags     []string `json:"flags"`
	Matches   []Match  `json:"matches"`
}

// Checks are the receipt-level verdicts computed by us (never by the model).
type Checks struct {
	SumOK      bool `json:"sum_ok"`
	LineMathOK bool `json:"line_math_ok"`
	DateOK     bool `json:"date_ok"`
}

// Receipt is the validated draft returned to the client.
type Receipt struct {
	DocType  string   `json:"doc_type"`
	Supplier string   `json:"supplier"`
	Date     string   `json:"date"`
	Currency string   `json:"currency"`
	Items    []Item   `json:"items"`
	Discount int64    `json:"discount"`
	Total    int64    `json:"total"`
	Checks   Checks   `json:"checks"`
	Warnings []string `json:"warnings"`
}

// roundHalfAway rounds half away from zero (so'm rounding on receipts).
func roundHalfAway(f float64) int64 { return int64(math.Round(f)) }

func tolerance(total int64) int64 {
	t := total / 100
	if t < 1 {
		t = 1
	}
	return t
}

func absInt(v int64) int64 {
	if v < 0 {
		return -v
	}
	return v
}

var unitWords = map[string]string{
	"dona": "dona", "ta": "dona", "sht": "dona", "shtuk": "dona", "pcs": "dona", "pc": "dona", "piece": "dona",
	"шт": "dona", "штука": "dona", "штук": "dona", "дона": "dona", "та": "dona",
	"kg": "kg", "kilo": "kg", "kilogramm": "kg", "kilogram": "kg", "кг": "kg", "килограмм": "kg", "кило": "kg", "килограм": "kg",
	"litr": "litr", "l": "litr", "lt": "litr", "liter": "litr", "litre": "litr", "л": "litr", "литр": "litr", "лт": "litr",
	"blok": "blok", "korobka": "blok", "yashik": "blok", "upakovka": "blok", "pack": "blok",
	"блок": "blok", "коробка": "blok", "ящик": "blok", "упаковка": "blok", "упак": "blok", "уп": "blok", "короб": "blok",
	"boshqa": "boshqa",
}

// NormalizeUnit maps free-text units (Latin/Cyrillic/Russian) to dona|kg|litr|blok|boshqa; ok=false when unknown.
func NormalizeUnit(s string) (string, bool) {
	k := strings.ToLower(strings.TrimSpace(s))
	k = strings.Trim(k, ".,;: ")
	if u, ok := unitWords[k]; ok {
		return u, u != "boshqa"
	}
	return "boshqa", false
}

func normalizeDocType(s string) string {
	k := strings.ToLower(strings.TrimSpace(s))
	switch {
	case strings.Contains(k, "nakl") || strings.Contains(k, "накл"):
		return "nakladnoy"
	case strings.Contains(k, "chek") || strings.Contains(k, "чек"):
		return "chek"
	}
	return "boshqa"
}

var dateLayouts = []string{"2006-01-02", "2006/01/02", "02.01.2006", "2.1.2006", "02/01/2006", "2/1/2006", "02-01-2006", "02.01.06", "2006.01.02"}

// parseDate returns the ISO date, or "" when unparseable.
func parseDate(s string) (time.Time, bool) {
	s = strings.TrimSpace(s)
	if i := strings.IndexAny(s, "T "); i > 0 {
		s = s[:i]
	}
	for _, l := range dateLayouts {
		if t, err := time.Parse(l, s); err == nil {
			return t, true
		}
	}
	return time.Time{}, false
}

func dateOK(t time.Time, now time.Time) bool {
	// Receipt dates are calendar dates (Tashkent); allow one day of slack for time zones.
	if t.After(now.Add(24 * time.Hour)) {
		return false
	}
	return !t.Before(now.AddDate(-2, 0, 0))
}

func cleanName(s string) string {
	s = strings.Join(strings.Fields(s), " ")
	if utf8.RuneCountInString(s) > maxNameRunes {
		s = string([]rune(s)[:maxNameRunes])
	}
	return s
}

func addFlag(f []string, flag string) []string {
	for _, x := range f {
		if x == flag {
			return f
		}
	}
	return append(f, flag)
}

// Validate post-processes the model output: normalization, line math, sum check, date plausibility. now is
// injected for tests. It never fails; problems become flags/warnings for the human reviewer.
func Validate(raw RawReceipt, now time.Time) Receipt {
	out := Receipt{
		DocType:  normalizeDocType(raw.DocType),
		Supplier: cleanName(raw.Supplier),
		Currency: "UZS",
		Items:    []Item{},
		Warnings: []string{},
	}
	if c := strings.ToUpper(strings.TrimSpace(raw.Currency)); c != "" && c != "UZS" && c != "СУМ" && c != "SUM" && c != "SO'M" && c != "СЎМ" {
		out.Currency = c
		out.Warnings = append(out.Warnings, "Valyuta so'm emas: "+c+". Summalarni tekshiring.")
	}

	lineMathOK := true
	var sum int64
	anyBad := false
	for i, ri := range raw.Items {
		it := Item{Idx: i, Name: cleanName(ri.Name), Flags: []string{}, Matches: []Match{}}
		if it.Name == "" {
			it.Flags = addFlag(it.Flags, FlagNameMissing)
		}
		unit, known := NormalizeUnit(ri.Unit)
		it.Unit = unit
		if !known {
			it.Flags = addFlag(it.Flags, FlagUnitUnknown)
		}

		var qty float64
		var price, total int64
		haveQty, havePrice, haveTotal := false, false, false
		if ri.Qty != nil && !math.IsNaN(*ri.Qty) && !math.IsInf(*ri.Qty, 0) {
			switch q := *ri.Qty; {
			case q < 0:
				it.Flags = addFlag(it.Flags, FlagNegative)
			case q == 0:
				// zero quantity is as good as missing
			case q > maxQty:
				it.Flags = addFlag(it.Flags, FlagAbsurd)
			default:
				qty, haveQty = math.Round(q*1000)/1000, true
			}
		}
		if ri.UnitPrice != nil && !math.IsNaN(*ri.UnitPrice) && !math.IsInf(*ri.UnitPrice, 0) {
			switch p := *ri.UnitPrice; {
			case p < 0:
				it.Flags = addFlag(it.Flags, FlagNegative)
			case p == 0:
			case p > maxMoney:
				it.Flags = addFlag(it.Flags, FlagAbsurd)
			default:
				price, havePrice = roundHalfAway(p), true
			}
		}
		if ri.Total != nil && !math.IsNaN(*ri.Total) && !math.IsInf(*ri.Total, 0) {
			switch t := *ri.Total; {
			case t < 0:
				it.Flags = addFlag(it.Flags, FlagNegative)
			case t == 0:
			case t > maxMoney:
				it.Flags = addFlag(it.Flags, FlagAbsurd)
			default:
				total, haveTotal = roundHalfAway(t), true
			}
		}

		// Fill what can be derived (and keep the flag so the human confirms it).
		switch {
		case haveQty && havePrice && haveTotal:
			exp := roundHalfAway(float64(price) * qty)
			if absInt(exp-total) > tolerance(total) {
				it.Flags = addFlag(it.Flags, FlagLineMath)
				lineMathOK = false
			}
		case haveQty && havePrice && !haveTotal:
			total = roundHalfAway(float64(price) * qty)
		case haveQty && !havePrice && haveTotal:
			price = roundHalfAway(float64(total) / qty)
			it.Flags = addFlag(it.Flags, FlagPriceMissing)
		case !haveQty && havePrice && haveTotal:
			qty = math.Round(float64(total)/float64(price)*1000) / 1000
			it.Flags = addFlag(it.Flags, FlagQtyMissing)
		}
		if !haveQty && !hasFlag(it.Flags, FlagQtyMissing) {
			it.Flags = addFlag(it.Flags, FlagQtyMissing)
		}
		if price == 0 && !hasFlag(it.Flags, FlagPriceMissing) {
			it.Flags = addFlag(it.Flags, FlagPriceMissing)
		}
		if ri.UnitConfidence != nil && *ri.UnitConfidence < lowConfidence {
			it.Flags = addFlag(it.Flags, FlagLowConfidence)
		}
		if hasFlag(it.Flags, FlagLineMath) {
			// shown as-is: the reviewer decides which of the three numbers is right
		}
		it.Qty, it.UnitPrice, it.Total = qty, price, total
		if len(it.Flags) > 0 {
			anyBad = true
		}
		sum += total
		out.Items = append(out.Items, it)
	}
	if len(out.Items) == 0 {
		out.Warnings = append(out.Warnings, "Hujjatdan birorta tovar qatori o'qilmadi. Rasmni aniqroq qilib qayta oling.")
	}

	if raw.Discount != nil && !math.IsNaN(*raw.Discount) && !math.IsInf(*raw.Discount, 0) {
		d := roundHalfAway(math.Abs(*raw.Discount))
		if d <= maxMoney {
			out.Discount = d
		}
	}
	haveTotal := raw.Total != nil && !math.IsNaN(*raw.Total) && *raw.Total > 0 && *raw.Total <= maxMoney
	if haveTotal {
		out.Total = roundHalfAway(*raw.Total)
		expected := sum - out.Discount
		out.Checks.SumOK = len(out.Items) > 0 && absInt(expected-out.Total) <= tolerance(out.Total)
		if !out.Checks.SumOK && len(out.Items) > 0 {
			out.Warnings = append(out.Warnings, fmt.Sprintf("Qatorlar yig'indisi (%d so'm, chegirma %d) hujjatdagi jami summaga (%d so'm) mos kelmayapti.", sum, out.Discount, out.Total))
		}
	} else {
		out.Total = sum - out.Discount
		if out.Total < 0 {
			out.Total = 0
		}
		out.Warnings = append(out.Warnings, "Hujjatdagi jami summa o'qilmadi; qatorlar yig'indisi ko'rsatildi.")
	}
	out.Checks.LineMathOK = lineMathOK
	if !lineMathOK {
		out.Warnings = append(out.Warnings, "Ba'zi qatorlarda miqdor x narx jamiga teng emas (sariq qatorlarni tekshiring).")
	}
	if anyBad && lineMathOK {
		out.Warnings = append(out.Warnings, "Ba'zi qatorlarda ma'lumot yetishmaydi yoki noaniq (sariq qatorlarni tekshiring).")
	}

	if t, ok := parseDate(raw.Date); ok {
		out.Date = t.Format("2006-01-02")
		out.Checks.DateOK = dateOK(t, now)
		if !out.Checks.DateOK {
			out.Warnings = append(out.Warnings, "Hujjat sanasi ishonchsiz ko'rinadi (kelajakda yoki 2 yildan eski). Sanani tekshiring.")
		}
	} else {
		out.Warnings = append(out.Warnings, "Hujjat sanasi o'qilmadi.")
	}
	if raw.Confidence != nil && *raw.Confidence < lowConfidence {
		out.Warnings = append(out.Warnings, "Rasm sifati past, o'qish ishonchsiz bo'lishi mumkin. Hamma qatorlarni tekshiring.")
	}
	if n := len(raw.Unclear); n > 0 {
		out.Warnings = append(out.Warnings, fmt.Sprintf("Hujjatning %d ta joyi o'qilmadi.", n))
	}
	return out
}

func hasFlag(f []string, flag string) bool {
	for _, x := range f {
		if x == flag {
			return true
		}
	}
	return false
}
