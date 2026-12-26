package aitext

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/Vafoyev/baribr-backend/internal/ai"
	"github.com/Vafoyev/baribr-backend/internal/analytics"
)

type fake struct {
	reply string
	err   error
	calls int
	gotU  string
	gotS  string
}

func (f *fake) Complete(_ context.Context, sys, user string, _ ai.CompleteOpts) (string, ai.Usage, error) {
	f.calls++
	f.gotU, f.gotS = user, sys
	return f.reply, ai.Usage{PromptTokens: 10, CompletionTokens: 5}, f.err
}

func sampleResult() analytics.Result {
	return analytics.Result{
		WindowDays: 90,
		Summary: analytics.Summary{Products: 120, Revenue: 50000000, Profit: 9000000, DeadCapitalUZ: 1850000,
			ByStatus:      map[string]int{"dead": 3, "normal": 100, "insufficient_data": 17},
			InsightCounts: map[string]int{"dead_stock": 3, "reorder_soon": 2}},
		Insights: []analytics.Insight{
			{Type: "dead_stock", ProductID: "uuid-1", ProductName: "Cola 1.5L", Severity: "critical", Confidence: "high", Action: "Aksiya qiling.",
				Evidence: map[string]any{"days_since_last_sale": 62, "capital_at_cost": 1200000, "stock": 14.5}},
			{Type: "reorder_soon", ProductID: "uuid-2", ProductName: "Non", Severity: "warning", Confidence: "medium", Action: "Buyurtma bering.",
				Evidence: map[string]any{"days_of_cover": 1.5, "suggested_qty": 40}},
		},
	}
}

func TestClassifyBatchSendsNamesOnlyAndValidates(t *testing.T) {
	f := &fake{reply: "```json\n{\"items\":[{\"i\":1,\"category\":\"Sut mahsulotlari\",\"shelf_life_class\":\"chilled_1_4w\"},{\"i\":2,\"category\":\"X\",\"shelf_life_class\":\"forever\"},{\"i\":9,\"category\":\"Y\",\"shelf_life_class\":\"fresh_1_3d\"},{\"i\":1,\"category\":\"dup\",\"shelf_life_class\":\"fresh_1_3d\"}]}\n```"}
	items := []ClassItem{{"secret-id-1", "Sut 1L"}, {"secret-id-2", "Qora quti"}}
	got, u, err := ClassifyBatch(context.Background(), f, items)
	if err != nil || u.PromptTokens != 10 {
		t.Fatal(err, u)
	}
	if len(got) != 1 || got[0].ProductID != "secret-id-1" || got[0].Class != "chilled_1_4w" || got[0].Category != "Sut mahsulotlari" {
		t.Fatalf("%+v", got)
	}
	if strings.Contains(f.gotU, "secret-id") || !strings.Contains(f.gotU, "Sut 1L") {
		t.Fatalf("request must carry names only: %s", f.gotU)
	}
	big := make([]ClassItem, MaxClassifyBatch+1)
	if _, _, err := ClassifyBatch(context.Background(), f, big); err == nil {
		t.Fatal("batch over 40 must be refused")
	}
	if _, _, err := ClassifyBatch(context.Background(), &fake{reply: "no json"}, items); !errors.Is(err, ai.ErrBadOutput) {
		t.Fatalf("garbage: %v", err)
	}
	if _, _, err := ClassifyBatch(context.Background(), &fake{err: ai.ErrTimeout}, items); !errors.Is(err, ai.ErrTimeout) {
		t.Fatal("provider error must pass through")
	}
}

func TestNarrativeAcceptsFactsNumbers(t *testing.T) {
	f := &fake{reply: `{"summary":"120 ta mahsulot tahlil qilindi; 3 tasi sotilmayapti va 1 850 000 so'm band qilgan.","actions":[{"ref":"p1","text":"Cola 1.5L 62 kundan beri sotilmayapti, 1200000 so'mlik qoldiq: aksiya qiling."},{"ref":"p2","text":"Non taxminan 1.5 kunga yetadi, 40 dona buyurtma bering."}]}`}
	n, u, err := GenerateNarrative(context.Background(), f, sampleResult(), 7)
	if err != nil || n.Source != SourceAI || n.AIStatus != "ok" || len(n.Actions) != 2 || u.CompletionTokens != 5 {
		t.Fatalf("%+v %v", n, err)
	}
	if n.Actions[0].ProductID != "uuid-1" || n.Actions[0].Priority != 1 {
		t.Fatalf("%+v", n.Actions[0])
	}
	if strings.Contains(f.gotU, "uuid-") {
		t.Fatalf("real product ids must not be sent: %s", f.gotU)
	}
}

func TestNarrativeRejectsInventedNumber(t *testing.T) {
	cases := map[string]string{
		"invented money":   `{"summary":"Foyda 7 777 777 so'm.","actions":[{"ref":"p1","text":"Aksiya qiling."}]}`,
		"invented in act":  `{"summary":"Yaxshi.","actions":[{"ref":"p1","text":"Narxni 35% ga tushiring."}]}`,
		"unknown ref":      `{"summary":"Yaxshi.","actions":[{"ref":"p99","text":"Aksiya qiling."}]}`,
		"rounded k":        `{"summary":"Yaxshi.","actions":[{"ref":"p1","text":"Taxminan 1,2 mln so'm band."}]}`,
		"link":             `{"summary":"Yaxshi.","actions":[{"ref":"p1","text":"Qarang http://x.y"}]}`,
		"no actions":       `{"summary":"Yaxshi.","actions":[]}`,
		"not json":         `salom`,
		"too many actions": `{"summary":"a","actions":[{"ref":"p1","text":"a"},{"ref":"p1","text":"a"},{"ref":"p1","text":"a"},{"ref":"p1","text":"a"},{"ref":"p1","text":"a"},{"ref":"p1","text":"a"},{"ref":"p1","text":"a"},{"ref":"p1","text":"a"}]}`,
	}
	for name, reply := range cases {
		n, _, err := GenerateNarrative(context.Background(), &fake{reply: reply}, sampleResult(), 7)
		if err == nil || n.Source != SourceTemplate || n.AIStatus != "verification_failed" {
			t.Errorf("%s: err=%v narrative=%+v", name, err, n)
			continue
		}
		if n.Summary == "" || len(n.Actions) != 2 || n.Actions[0].Text != "Aksiya qiling." {
			t.Errorf("%s: template fallback broken: %+v", name, n)
		}
	}
}

func TestNarrativeProviderFailureDegrades(t *testing.T) {
	n, _, err := GenerateNarrative(context.Background(), &fake{err: ai.ErrProviderFailed}, sampleResult(), 7)
	if err == nil || n.Source != SourceTemplate || n.AIStatus != "failed" || len(n.Actions) != 2 {
		t.Fatalf("%+v %v", n, err)
	}
}

func TestNumberRounding(t *testing.T) {
	allowed := []float64{14.46, 1850000, 1.5}
	for _, ok := range []string{"14,5 kg", "14 kg", "1 850 000 so'm", "1850000", "1.5 kun", "1,5"} {
		if err := VerifyNumbers(ok, allowed); err != nil {
			t.Errorf("%q: %v", ok, err)
		}
	}
	for _, bad := range []string{"15 kg", "16 kg", "1 850 001 so'm", "3 kun"} {
		if err := VerifyNumbers(bad, allowed); err == nil {
			t.Errorf("%q must fail", bad)
		}
	}
}

func TestTemplateNarrativeIsPlain(t *testing.T) {
	n := TemplateNarrative(sampleResult(), 7)
	if n.Source != SourceTemplate || !strings.Contains(n.Summary, "1 850 000") || len(n.Actions) != 2 {
		t.Fatalf("%+v", n)
	}
}
