package analytics

import (
	"fmt"
	"sort"
	"strings"
	"unicode"
)

// ShelfLifeDays is the expected shelf life used per class (days). The classes are ranges (e.g. fresh 4-7 days);
// the value is deliberately near the middle-to-upper end so that a doubtful estimate does not create false alarms.
var ShelfLifeDays = map[string]float64{
	ShelfFresh13d:   3,
	ShelfFresh47d:   6,
	ShelfChilled14w: 21,
	ShelfAmbient16m: 105,
	ShelfLong6mPlus: 365,
}

// ExpiryRisk is the FIFO-age based estimate. There is no manual expiry date anywhere: it is an ESTIMATE from the
// intake dates of the remaining units and a shelf-life class prior, and says so in Assumptions.
type ExpiryRisk struct {
	Risk              string   `json:"risk"` // none | watch | high
	Class             string   `json:"class"`
	ClassSource       string   `json:"class_source"` // ai | keyword
	ShelfLifeDays     float64  `json:"shelf_life_days"`
	OldestAgeDays     int      `json:"oldest_age_days"`
	Stock             float64  `json:"stock"`
	UnitsAtRisk       float64  `json:"units_at_risk"`
	AtRiskPct         float64  `json:"at_risk_pct"`
	UnattributedUnits float64  `json:"unattributed_units"` // stock older than the known intakes: age unknown, NOT counted
	Assumptions       []string `json:"assumptions"`
}

type batch struct {
	age int
	qty int64
}

// ExpiryEstimate returns nil when there is no basis for an expiry claim (no stock, or no known class).
func ExpiryEstimate(s Series, p Params, a *ProductAnalysis) *ExpiryRisk {
	class, src := s.ShelfClass, s.ClassSource
	if !ValidShelfClass(class) {
		class, src = KeywordShelfClass(s.Name, s.Category), "keyword"
	}
	if class == "" || s.Stock <= 0 {
		return nil
	}
	disp := func(q float64) float64 {
		if s.IsWeighed {
			return round1(q / 1000)
		}
		return round1(q)
	}
	er := &ExpiryRisk{Risk: RiskNone, Class: class, ClassSource: src, Stock: disp(float64(s.Stock))}
	L, ok := ShelfLifeDays[class]
	if !ok { // nonperishable
		er.Assumptions = []string{"Mahsulot tez buzilmaydigan sinfga kiritilgan: muddat xavfi hisoblanmaydi."}
		return er
	}
	er.ShelfLifeDays = L

	// FIFO: the units still on the shelf are the newest intakes (the oldest were sold first).
	ins := append([]Intake(nil), s.Intakes...)
	sort.Slice(ins, func(i, j int) bool { return ins[i].Day > ins[j].Day })
	var newestFirst []batch
	rem := s.Stock
	for _, in := range ins {
		if rem <= 0 || in.Qty <= 0 {
			continue
		}
		q := in.Qty
		if q > rem {
			q = rem
		}
		age := p.Today - in.Day
		if age < 0 {
			age = 0
		}
		newestFirst = append(newestFirst, batch{age: age, qty: q})
		rem -= q
	}
	if rem > 0 {
		er.UnattributedUnits = disp(float64(rem))
	}
	if len(newestFirst) == 0 {
		er.Assumptions = append(er.Assumptions, "Kirim tarixi topilmadi: qoldiq yoshi noma'lum, muddat da'vosi qilinmaydi.")
		return er
	}
	oldestFirst := make([]batch, len(newestFirst))
	for i, b := range newestFirst {
		oldestFirst[len(newestFirst)-1-i] = b
	}
	er.OldestAgeDays = oldestFirst[0].age

	velKnown := a != nil && a.Status != StatusInsufficient
	v := 0.0
	if velKnown {
		v = a.velBase
	}
	var atRisk, attributed float64
	cum := 0.0
	for _, b := range oldestFirst {
		q := float64(b.qty)
		cum += q
		attributed += q
		R := L - float64(b.age)
		if R < 0 {
			R = 0
		}
		var risk float64
		if velKnown {
			risk = cum - v*R // units still unsold when this batch's life ends (FIFO sells oldest first)
		} else if R <= 0 {
			risk = q
		}
		if risk < 0 {
			risk = 0
		}
		if risk > q {
			risk = q
		}
		atRisk += risk
	}
	er.UnitsAtRisk = disp(atRisk)
	if attributed > 0 {
		er.AtRiskPct = round1(atRisk / attributed * 100)
	}
	frac := 0.0
	if attributed > 0 {
		frac = atRisk / attributed
	}
	switch {
	case atRisk > 0 && (frac >= 0.3 || float64(er.OldestAgeDays) >= L):
		er.Risk = RiskHigh
	case atRisk > 0 || float64(er.OldestAgeDays) >= 0.7*L:
		er.Risk = RiskWatch
	}
	er.Assumptions = []string{
		fmt.Sprintf("Yaroqlilik sanasi kiritilmagan: muddat sinfi '%s' (manba: %s), taxminiy saqlash muddati %.0f kun.", class, src, L),
		"Qoldiq FIFO tartibida sotiladi (eng eski kirim birinchi) va kirim sanasi partiya yoshi deb olindi.",
	}
	if velKnown {
		er.Assumptions = append(er.Assumptions, "Sotuv sur'ati hozirgi o'rtacha tezlikda davom etadi.")
	} else {
		er.Assumptions = append(er.Assumptions, "Sotuv sur'ati ma'lum emas (ma'lumot kam): faqat partiya yoshi hisobga olindi.")
	}
	if rem > 0 {
		er.Assumptions = append(er.Assumptions, "Qoldiqning bir qismi ma'lum kirimlardan eski: uning yoshi noma'lum va xavf hisobiga kiritilmadi.")
	}
	return er
}

// ---- keyword fallback ---------------------------------------------------------------------------------

// The table is intentionally small and conservative: a wrong class only matters when it is SHORTER than reality,
// so ambiguous names resolve to the LONGEST matching class and unknown names yield no claim at all.
var keywordClasses = map[string][]string{
	ShelfNonperishable: {"tuz", "shakar", "salt", "sugar", "соль", "сахар", "sovun", "soap", "мыло", "salfetka", "салфетка", "gugurt", "спички", "batareya", "батарейка", "paket", "пакет", "qog'oz", "бумага"},
	ShelfLong6mPlus:    {"suv", "water", "вода", "cola", "kola", "кола", "fanta", "фанта", "pepsi", "пепси", "sprite", "спрайт", "gazli", "limonad", "лимонад", "konserva", "консерва", "yog'", "масло", "makaron", "макарон", "guruch", "рис", "un", "мука", "choy", "чай", "kofe", "кофе", "energetik", "energy", "энергетик", "sok", "сок", "sharbat", "juice", "soda", "mayonez", "майонез", "ketchup", "кетчуп"},
	ShelfAmbient16m:    {"pechenye", "печенье", "cookie", "vafli", "вафли", "chips", "чипсы", "chipsi", "kraker", "крекер", "konfet", "конфет", "candy", "shokolad", "шоколад", "marmelad", "murabbo", "asal", "мед", "holva"},
	ShelfChilled14w:    {"sut", "молоко", "milk", "moloko", "qatiq", "катык", "kefir", "кефир", "yogurt", "йогурт", "yogurt", "smetana", "сметана", "qaymoq", "сливки", "tuxum", "яйцо", "яйца", "pishloq", "сыр", "sariyog'", "сливочное", "kolbasa", "колбаса", "sosiska", "сосиска", "suzma", "tvorog", "творог", "ayron", "айран", "paneer"},
	ShelfFresh47d:      {"meva", "фрукт", "fruit", "sabzavot", "овощ", "vegetable", "olma", "яблоко", "banan", "банан", "pomidor", "помидор", "bodring", "огурец", "salat", "салат", "ko'kat", "зелень", "limon", "лимон", "uzum", "виноград", "qulupnay", "клубника"},
	ShelfFresh13d:      {"non", "хлеб", "bread", "lavash", "лаваш", "samsa", "самса", "go'sht", "gosht", "мясо", "meat", "baliq", "рыба", "fish", "tovuq", "курица", "chicken", "farsh", "фарш", "tort", "торт", "bulochka", "булочка", "pirojniy", "пирожное"},
}

var classOrder = []string{ShelfNonperishable, ShelfLong6mPlus, ShelfAmbient16m, ShelfChilled14w, ShelfFresh47d, ShelfFresh13d}

var kwIndex = func() map[string]string {
	m := map[string]string{}
	for _, class := range classOrder { // longest-life classes first: they win on duplicates
		for _, w := range keywordClasses[class] {
			if _, dup := m[w]; !dup {
				m[w] = class
			}
		}
	}
	return m
}()

// longerThan orders classes by shelf life (longer = larger).
func classRank(c string) int {
	for i, x := range classOrder {
		if x == c {
			return len(classOrder) - i
		}
	}
	return 0
}

func tokens(s string) []string {
	s = strings.NewReplacer("’", "'", "‘", "'", "ʻ", "'", "ʼ", "'", "`", "'").Replace(strings.ToLower(s))
	return strings.FieldsFunc(s, func(r rune) bool { return !unicode.IsLetter(r) && r != '\'' })
}

// KeywordShelfClass is the conservative name-based fallback (Uzbek / Russian / English words) used until the AI
// classifier has cached a class. Words of up to 3 letters must match whole tokens ("non", "suv", "sut", "un");
// longer keywords match as token prefixes ("sabzavotlar", "konservalangan"). "" = unknown: no expiry claim.
func KeywordShelfClass(name, category string) string {
	best := ""
	for _, tok := range tokens(name + " " + category) {
		for kw, class := range kwIndex {
			match := false
			if len([]rune(kw)) <= 3 {
				match = tok == kw
			} else {
				match = strings.HasPrefix(tok, kw)
			}
			if match && classRank(class) > classRank(best) {
				best = class
			}
		}
	}
	return best
}
