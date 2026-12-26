package aitext

import (
	"context"
	"encoding/json"
	"fmt"
	"math"
	"regexp"
	"strconv"
	"strings"

	"github.com/Vafoyev/baribr-backend/internal/ai"
	"github.com/Vafoyev/baribr-backend/internal/analytics"
)

// Narrative sources.
const (
	SourceAI       = "ai"
	SourceTemplate = "template"
)

// Limits.
const (
	MaxFactInsights = 15
	MaxActions      = 7
	maxSummaryRunes = 700
	maxActionRunes  = 450
)

// Action is one prioritized recommendation (Priority 1 = most important).
type Action struct {
	Priority    int    `json:"priority"`
	ProductID   string `json:"product_id"`
	ProductName string `json:"product_name"`
	Text        string `json:"text"`
}

// Narrative is the short owner-facing explanation. Source says whether it is AI text that passed the verifier or
// the deterministic template.
type Narrative struct {
	Source   string   `json:"source"`
	AIStatus string   `json:"ai_status"` // ok | disabled | quota_exceeded | failed | verification_failed | plan_required
	Summary  string   `json:"summary"`
	Actions  []Action `json:"actions"`
}

// Facts is what the AI sees: aggregated numbers and short evidence per insight. No receipts, no customers.
type Facts struct {
	WindowDays int            `json:"window_days"`
	Summary    map[string]any `json:"summary"`
	Insights   []FactInsight  `json:"insights"`
}

// FactInsight is one insight with a short reference (p1, p2, ...) the AI must use when it points at a product.
type FactInsight struct {
	Ref        string         `json:"ref"`
	Type       string         `json:"type"`
	Product    string         `json:"product"`
	Severity   string         `json:"severity"`
	Confidence string         `json:"confidence"`
	Evidence   map[string]any `json:"evidence"`
}

// BuildFacts picks the top insights (already ordered by severity and impact) and the portfolio summary.
func BuildFacts(res analytics.Result, limit int) (Facts, map[string]analytics.Insight) {
	if limit <= 0 || limit > MaxFactInsights {
		limit = MaxFactInsights
	}
	f := Facts{WindowDays: res.WindowDays, Summary: map[string]any{
		"products_analysed": res.Summary.Products, "revenue": res.Summary.Revenue, "profit": res.Summary.Profit,
		"dead_and_stagnant_capital_at_cost": res.Summary.DeadCapitalUZ, "products_by_status": res.Summary.ByStatus,
		"insight_counts": res.Summary.InsightCounts,
	}}
	refs := map[string]analytics.Insight{}
	for i, in := range res.Insights {
		if i >= limit {
			break
		}
		ref := "p" + strconv.Itoa(i+1)
		refs[ref] = in
		f.Insights = append(f.Insights, FactInsight{Ref: ref, Type: in.Type, Product: in.ProductName, Severity: in.Severity, Confidence: in.Confidence, Evidence: in.Evidence})
	}
	return f, refs
}

// TemplateNarrative is the deterministic fallback (and the content when AI is off).
func TemplateNarrative(res analytics.Result, limit int) Narrative {
	if limit <= 0 || limit > MaxActions {
		limit = MaxActions
	}
	s := res.Summary
	var parts []string
	parts = append(parts, fmt.Sprintf("Oxirgi %d kunda %d ta mahsulot tahlil qilindi.", res.WindowDays, s.Products))
	if n := s.ByStatus[analytics.StatusDead] + s.ByStatus[analytics.StatusStagnant]; n > 0 {
		parts = append(parts, fmt.Sprintf("%d ta mahsulot sotilmay turibdi, ularda tannarxda %s so'm mablag' band.", n, uzsText(s.DeadCapitalUZ)))
	}
	if n := s.InsightCounts[analytics.InsReorderSoon]; n > 0 {
		parts = append(parts, fmt.Sprintf("%d ta mahsulotni tez orada buyurtma qilish kerak.", n))
	}
	if n := s.ByStatus[analytics.StatusInsufficient]; n > 0 {
		parts = append(parts, fmt.Sprintf("%d ta mahsulotda ma'lumot yetarli emas, ular bo'yicha tavsiya berilmadi.", n))
	}
	n := Narrative{Source: SourceTemplate, Summary: strings.Join(parts, " ")}
	for i, in := range res.Insights {
		if i >= limit {
			break
		}
		n.Actions = append(n.Actions, Action{Priority: i + 1, ProductID: in.ProductID, ProductName: in.ProductName, Text: in.Action})
	}
	return n
}

func uzsText(v int64) string {
	s := strconv.FormatInt(v, 10)
	var b strings.Builder
	for i, r := range s {
		if i > 0 && (len(s)-i)%3 == 0 {
			b.WriteByte(' ')
		}
		b.WriteRune(r)
	}
	return b.String()
}

const narrativeSystem = `Siz do'kon egasiga yordam beruvchi tahlilchisiz. Sizga hisoblab bo'lingan FAKTLAR (JSON) beriladi.
QOIDALAR:
- Faqat berilgan faktlardan foydalaning. Hech qanday yangi raqam, foiz, narx yoki sana o'ylab topmang.
- Raqamlarni faktlardagidek AYNAN yozing (yaxlitlamang, "ming"/"mln" qisqartmalarini ishlatmang, hisob-kitob qilmang).
- Matn qisqa, oddiy o'zbek tilida (lotin yozuvi). Ro'yxat raqamlari (1., 2.) yozmang.
- Muddat xavfi taxmin ekanini unutmang; kafolat va'da qilmang.
- Har bir tavsiya faktlardagi bitta "ref" ga (masalan "p3") tegishli bo'lsin.
Javob FAQAT JSON: {"summary":"2-3 gap umumiy xulosa","actions":[{"ref":"p1","text":"1-2 gaplik aniq tavsiya"}]}. actions ko'pi bilan 7 ta, eng muhimi birinchi.`

// GenerateNarrative asks the model for a summary + actions over the facts, then verifies it in code. On ANY
// failure (provider error, bad JSON, a number that is not in the facts, unknown ref) it returns the template
// narrative with ai_status explaining why; the error is returned only to let the caller log it.
func GenerateNarrative(ctx context.Context, c Completer, res analytics.Result, limit int) (Narrative, ai.Usage, error) {
	tmpl := TemplateNarrative(res, limit)
	facts, refs := BuildFacts(res, MaxFactInsights)
	if len(refs) == 0 {
		tmpl.AIStatus = "ok"
		return tmpl, ai.Usage{}, nil
	}
	fb, _ := json.Marshal(facts)
	text, u, err := c.Complete(ctx, narrativeSystem, string(fb), ai.CompleteOpts{MaxTokens: 1800, Temperature: 0.2, JSON: true})
	if err != nil {
		tmpl.AIStatus = "failed"
		return tmpl, u, err
	}
	n, verr := ParseAndVerify(text, facts, refs, limit)
	if verr != nil {
		tmpl.AIStatus = "verification_failed"
		return tmpl, u, verr
	}
	n.AIStatus = "ok"
	return n, u, nil
}

// ParseAndVerify parses the model's JSON and enforces: every number in summary/actions exists in the facts
// (within rounding), every ref is a known insight, sizes are bounded. Any violation discards the whole text.
func ParseAndVerify(text string, facts Facts, refs map[string]analytics.Insight, limit int) (Narrative, error) {
	raw, ok := ExtractJSONObject(text)
	if !ok {
		return Narrative{}, fmt.Errorf("%w: no JSON", ai.ErrBadOutput)
	}
	var out struct {
		Summary string `json:"summary"`
		Actions []struct {
			Ref  string `json:"ref"`
			Text string `json:"text"`
		} `json:"actions"`
	}
	if err := json.Unmarshal([]byte(raw), &out); err != nil {
		return Narrative{}, fmt.Errorf("%w: invalid JSON", ai.ErrBadOutput)
	}
	out.Summary = strings.TrimSpace(out.Summary)
	if out.Summary == "" || len([]rune(out.Summary)) > maxSummaryRunes {
		return Narrative{}, fmt.Errorf("%w: summary size", ai.ErrBadOutput)
	}
	if len(out.Actions) == 0 || len(out.Actions) > MaxActions {
		return Narrative{}, fmt.Errorf("%w: actions count", ai.ErrBadOutput)
	}
	allowed := FactNumbers(facts)
	if err := VerifyNumbers(out.Summary, allowed); err != nil {
		return Narrative{}, err
	}
	if limit <= 0 || limit > MaxActions {
		limit = MaxActions
	}
	n := Narrative{Source: SourceAI, Summary: out.Summary}
	for i, a := range out.Actions {
		in, ok := refs[strings.TrimSpace(a.Ref)]
		t := strings.TrimSpace(a.Text)
		if !ok || t == "" || len([]rune(t)) > maxActionRunes {
			return Narrative{}, fmt.Errorf("%w: bad action", ai.ErrBadOutput)
		}
		if strings.Contains(strings.ToLower(t), "http") {
			return Narrative{}, fmt.Errorf("%w: link in text", ai.ErrBadOutput)
		}
		if err := VerifyNumbers(t, allowed); err != nil {
			return Narrative{}, err
		}
		if i < limit {
			n.Actions = append(n.Actions, Action{Priority: i + 1, ProductID: in.ProductID, ProductName: in.ProductName, Text: t})
		}
	}
	return n, nil
}

// ---- number verification ------------------------------------------------------------------------------

var (
	groupedNum = `\d{1,3}(?:[ \x{00a0}]\d{3})+(?:[.,]\d+)?`
	plainNum   = `\d+(?:[.,]\d+)?`
	numRe      = regexp.MustCompile(groupedNum + `|` + plainNum)
)

func parseNum(s string) (float64, bool) {
	s = strings.NewReplacer(" ", "", " ", "", ",", ".").Replace(s)
	v, err := strconv.ParseFloat(s, 64)
	return v, err == nil
}

// FactNumbers collects every number in the facts: numeric values anywhere, plus digits inside product names
// (e.g. "Cola 1.5L"). Type/class strings do not contribute.
func FactNumbers(f Facts) []float64 {
	b, _ := json.Marshal(f)
	var v any
	_ = json.Unmarshal(b, &v)
	var out []float64
	var walk func(key string, x any)
	walk = func(key string, x any) {
		switch t := x.(type) {
		case float64:
			out = append(out, t)
		case string:
			if key == "product" {
				for _, m := range numRe.FindAllString(t, -1) {
					if n, ok := parseNum(m); ok {
						out = append(out, n)
					}
				}
			}
		case map[string]any:
			for k, vv := range t {
				walk(k, vv)
			}
		case []any:
			for _, vv := range t {
				walk(key, vv)
			}
		}
	}
	walk("", v)
	return out
}

func matches(x, f float64) bool {
	return x == f || math.Round(f) == x || math.Round(f*10)/10 == x || math.Round(f*100)/100 == x
}

func inFacts(x float64, allowed []float64) bool {
	for _, f := range allowed {
		if matches(x, f) || matches(x, -f) {
			return true
		}
	}
	return false
}

// VerifyNumbers fails when text contains a number that is not among allowed (within rounding). A grouped number
// ("12 500") also passes when each part is present individually (the text may list two small numbers).
func VerifyNumbers(text string, allowed []float64) error {
	for _, m := range numRe.FindAllString(text, -1) {
		v, ok := parseNum(m)
		if ok && inFacts(v, allowed) {
			continue
		}
		parts := strings.Fields(strings.ReplaceAll(m, " ", " "))
		if len(parts) > 1 {
			all := true
			for _, p := range parts {
				pv, ok := parseNum(p)
				if !ok || !inFacts(pv, allowed) {
					all = false
					break
				}
			}
			if all {
				continue
			}
		}
		return fmt.Errorf("%w: number %q is not in the facts", ai.ErrBadOutput, m)
	}
	return nil
}
