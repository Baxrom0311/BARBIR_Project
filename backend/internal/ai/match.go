package ai

import (
	"regexp"
	"sort"
	"strconv"
	"strings"
	"unicode"
)

// Candidate is one product of the calling shop (the caller loads only that shop's products).
type Candidate struct {
	ID          string
	Name        string
	Barcode     string
	PackBarcode string
	IsWeighed   bool
}

// Match is a suggestion for a receipt line.
type Match struct {
	ProductID string  `json:"product_id"`
	Name      string  `json:"name"`
	Barcode   string  `json:"barcode"`
	IsWeighed bool    `json:"is_weighed"`
	Score     float64 `json:"score"`
}

const (
	maxMatches     = 3
	minMatchScore  = 0.35
	sizeBonus      = 0.05
	sizePenalty    = 0.15
	tokenWeight    = 0.5
	trigramWeight  = 0.5
	minBarcodeLen  = 8
	maxBarcodeLen  = 14
	maxCatalogSize = 5000
)

var digitRun = regexp.MustCompile(`\d{8,14}`)

var translit = map[rune]string{
	'а': "a", 'б': "b", 'в': "v", 'г': "g", 'д': "d", 'е': "e", 'ё': "e", 'ж': "j", 'з': "z", 'и': "i", 'й': "y",
	'к': "k", 'л': "l", 'м': "m", 'н': "n", 'о': "o", 'п': "p", 'р': "r", 'с': "s", 'т': "t", 'у': "u", 'ф': "f",
	'х': "x", 'ц': "s", 'ч': "ch", 'ш': "sh", 'щ': "sh", 'ъ': "", 'ы': "i", 'ь': "", 'э': "e", 'ю': "yu", 'я': "ya",
	'ў': "o", 'қ': "k", 'ғ': "g", 'ҳ': "x", 'є': "e", 'і': "i",
}

// stop tokens (units, pack words) that carry no product identity.
var stopTokens = map[string]bool{
	"dona": true, "ta": true, "sht": true, "shtuk": true, "pcs": true, "blok": true, "korobka": true, "upakovka": true,
	"yashik": true, "pack": true, "kg": true, "g": true, "gr": true, "l": true, "lt": true, "litr": true, "ml": true,
	"x": true, "uzs": true, "som": true, "sum": true,
}

var sizeUnits = map[string]float64{ // to ml or g
	"ml": 1, "мл": 1, "l": 1000, "л": 1000, "lt": 1000, "litr": 1000, "литр": 1000,
	"g": 1, "gr": 1, "г": 1, "гр": 1, "kg": 1000, "кг": 1000,
}

// fold maps a lowercase string to a phonetic Latin form so "Кола", "Kola" and "Cola" compare equal.
func fold(s string) string {
	var b strings.Builder
	for _, r := range s {
		if t, ok := translit[r]; ok {
			b.WriteString(t)
			continue
		}
		if r == '\'' || r == '’' || r == 'ʼ' || r == '`' || r == 'ʻ' {
			continue // o' / g' (Uzbek Latin)
		}
		b.WriteRune(r)
	}
	f := b.String()
	f = strings.NewReplacer("ch", "\x01", "sh", "\x02", "kh", "x", "ts", "s", "ph", "f", "ck", "k",
		"c", "k", "q", "k", "w", "v").Replace(f)
	f = strings.NewReplacer("\x01", "ch", "\x02", "sh").Replace(f)
	// collapse doubled letters (coca/koka, ss/s)
	var out []rune
	for _, r := range f {
		if n := len(out); n > 0 && out[n-1] == r && unicode.IsLetter(r) {
			continue
		}
		out = append(out, r)
	}
	return string(out)
}

type prepared struct {
	tokens  map[string]bool
	grams   map[string]bool
	sizes   map[int64]bool // ml/g
	nTokens int
}

// tokenize lowercases, splits letters/digits, extracts sizes (1.5l, 500 ml, 0,5 л) and drops unit/pack tokens.
func prepare(s string) prepared {
	s = strings.ToLower(s)
	var b strings.Builder
	runes := []rune(s)
	for i, r := range runes {
		switch {
		case unicode.IsLetter(r) || unicode.IsDigit(r):
			b.WriteRune(r)
		case (r == '.' || r == ',') && i > 0 && i+1 < len(runes) && unicode.IsDigit(runes[i-1]) && unicode.IsDigit(runes[i+1]):
			b.WriteRune('.')
		case r == '\'' || r == '’' || r == 'ʼ' || r == 'ʻ' || r == '`':
			b.WriteRune(r)
		default:
			b.WriteRune(' ')
		}
	}
	// split digit<->letter boundaries: "1.5l" -> "1.5 l", "x6" -> "x 6"
	class := func(r rune) int {
		if unicode.IsDigit(r) || r == '.' {
			return 1
		}
		return 0
	}
	var sp []rune
	prev := ' '
	for _, r := range b.String() {
		if prev != ' ' && r != ' ' && class(prev) != class(r) {
			sp = append(sp, ' ')
		}
		sp = append(sp, r)
		prev = r
	}
	fields := strings.Fields(string(sp))
	p := prepared{tokens: map[string]bool{}, grams: map[string]bool{}, sizes: map[int64]bool{}}
	var kept []string
	for i := 0; i < len(fields); i++ {
		f := fields[i]
		if num, err := strconv.ParseFloat(f, 64); err == nil {
			if i+1 < len(fields) {
				if mult, ok := sizeUnits[fields[i+1]]; ok {
					p.sizes[int64(num*mult+0.5)] = true
					i++
					continue
				}
				if fields[i+1] == "x" || fields[i+1] == "х" { // "6 x"
					i++
					continue
				}
			}
			if i > 0 && (fields[i-1] == "x" || fields[i-1] == "х") { // "x 6"
				continue
			}
			kept = append(kept, f)
			continue
		}
		g := fold(f)
		if stopTokens[g] || stopTokens[f] || g == "" {
			continue
		}
		kept = append(kept, g)
	}
	for _, t := range kept {
		p.tokens[t] = true
	}
	p.nTokens = len(p.tokens)
	joined := strings.Join(sortedKeys(p.tokens), " ")
	padded := "  " + joined + " "
	r := []rune(padded)
	for i := 0; i+3 <= len(r); i++ {
		p.grams[string(r[i:i+3])] = true
	}
	return p
}

func sortedKeys(m map[string]bool) []string {
	k := make([]string, 0, len(m))
	for s := range m {
		k = append(k, s)
	}
	sort.Strings(k)
	return k
}

func dice(a, b map[string]bool) float64 {
	if len(a) == 0 || len(b) == 0 {
		return 0
	}
	inter := 0
	for k := range a {
		if b[k] {
			inter++
		}
	}
	return 2 * float64(inter) / float64(len(a)+len(b))
}

func similarity(a, b prepared) float64 {
	if a.nTokens == 0 || b.nTokens == 0 {
		return 0
	}
	s := tokenWeight*dice(a.tokens, b.tokens) + trigramWeight*dice(a.grams, b.grams)
	if len(a.sizes) > 0 && len(b.sizes) > 0 {
		same := false
		for k := range a.sizes {
			if b.sizes[k] {
				same = true
			}
		}
		if same {
			s += sizeBonus
		} else {
			s -= sizePenalty
		}
	}
	if s < 0 {
		s = 0
	}
	if s > 1 {
		s = 1
	}
	return s
}

// Index matches receipt lines against ONE shop's catalog. Build it per request from that shop's products.
type Index struct {
	cands []Candidate
	prep  []prepared
	byBC  map[string][]int
}

func NewIndex(cands []Candidate) *Index {
	if len(cands) > maxCatalogSize {
		cands = cands[:maxCatalogSize]
	}
	ix := &Index{cands: cands, prep: make([]prepared, len(cands)), byBC: map[string][]int{}}
	for i, c := range cands {
		ix.prep[i] = prepare(c.Name)
		for _, bc := range []string{c.Barcode, c.PackBarcode} {
			if bc = strings.TrimSpace(bc); bc != "" {
				ix.byBC[bc] = append(ix.byBC[bc], i)
			}
		}
	}
	return ix
}

func (c Candidate) match(score float64) Match {
	return Match{ProductID: c.ID, Name: c.Name, Barcode: c.Barcode, IsWeighed: c.IsWeighed, Score: roundScore(score)}
}

func roundScore(s float64) float64 { return float64(int64(s*1000+0.5)) / 1000 }

// Match returns up to 3 suggestions ordered by score (ties: name, id) so results are deterministic.
// An exact barcode found among the digits of the line text wins with score 1.
func (ix *Index) Match(line string) []Match {
	out := []Match{}
	seen := map[string]bool{}
	for _, d := range digitRun.FindAllString(line, -1) {
		if len(d) < minBarcodeLen || len(d) > maxBarcodeLen {
			continue
		}
		for _, i := range ix.byBC[d] {
			if !seen[ix.cands[i].ID] {
				seen[ix.cands[i].ID] = true
				out = append(out, ix.cands[i].match(1))
			}
		}
	}
	if len(out) >= maxMatches {
		return out[:maxMatches]
	}
	lp := prepare(line)
	type scored struct {
		i int
		s float64
	}
	var sc []scored
	for i := range ix.cands {
		if seen[ix.cands[i].ID] {
			continue
		}
		if s := similarity(lp, ix.prep[i]); s >= minMatchScore {
			sc = append(sc, scored{i, s})
		}
	}
	sort.Slice(sc, func(a, b int) bool {
		if sc[a].s != sc[b].s {
			return sc[a].s > sc[b].s
		}
		ca, cb := ix.cands[sc[a].i], ix.cands[sc[b].i]
		if ca.Name != cb.Name {
			return ca.Name < cb.Name
		}
		return ca.ID < cb.ID
	})
	for _, s := range sc {
		if len(out) >= maxMatches {
			break
		}
		out = append(out, ix.cands[s.i].match(s.s))
	}
	return out
}
