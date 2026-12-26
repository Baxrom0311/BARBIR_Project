// Package aitext holds the two AI helpers of the analytics engine and the code that keeps them honest:
//   - the product classifier (names only -> category + shelf-life class, cached by the caller), and
//   - the narrative generator (computed insight FACTS -> short Uzbek summary + action list) followed by a strict
//     verifier: every number in the AI text must exist in the facts, otherwise the AI text is discarded.
//
// The AI never computes numbers and never changes data.
package aitext

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"
	"unicode"

	"github.com/Vafoyev/baribr-backend/internal/ai"
	"github.com/Vafoyev/baribr-backend/internal/analytics"
)

// Completer is the text-completion part of ai.Provider (so a fake is trivial in tests).
type Completer interface {
	Complete(ctx context.Context, system, user string, opts ai.CompleteOpts) (string, ai.Usage, error)
}

// MaxClassifyBatch is the largest number of names sent in one call.
const MaxClassifyBatch = 40

// ClassItem is one product to classify. Only Name is ever sent to the provider.
type ClassItem struct {
	ProductID string
	Name      string
}

// Classified is a validated classification result.
type Classified struct {
	ProductID string
	Class     string
	Category  string
}

const classifySystem = `You classify grocery and beverage shop product names (Uzbek, Russian or English).
For every item return its general category and a shelf-life class.
shelf_life_class must be exactly one of: fresh_1_3d, fresh_4_7d, chilled_1_4w, ambient_1_6m, long_6m_plus, nonperishable.
 fresh_1_3d: bread, fresh meat/fish, cakes. fresh_4_7d: fresh fruit, vegetables, greens.
 chilled_1_4w: milk, yogurt, kefir, cheese, sausages, eggs. ambient_1_6m: biscuits, sweets, chocolate, snacks, honey.
 long_6m_plus: water, soft drinks, juice, canned food, pasta, rice, flour, oil, tea, coffee.
 nonperishable: salt, sugar, soap, paper, batteries, household goods.
If unsure choose the LONGER class. category is a short Uzbek (Latin) word, e.g. "Ichimliklar", "Sut mahsulotlari", "Non", "Go'sht", "Meva-sabzavot", "Shirinlik", "Maishiy".
Answer ONLY a JSON object: {"items":[{"i":<number>,"category":"...","shelf_life_class":"..."}]} with the same "i" values you were given.`

func cleanName(s string) string {
	s = strings.Map(func(r rune) rune {
		if unicode.IsControl(r) {
			return ' '
		}
		return r
	}, s)
	s = strings.Join(strings.Fields(s), " ")
	if r := []rune(s); len(r) > 80 {
		s = string(r[:80])
	}
	return s
}

func cleanCategory(s string) string {
	s = cleanName(s)
	if r := []rune(s); len(r) > 40 {
		s = string(r[:40])
	}
	return s
}

// ExtractJSONObject returns the outermost {...} of model text (tolerates ``` fences and prose).
func ExtractJSONObject(text string) (string, bool) {
	i, j := strings.IndexByte(text, '{'), strings.LastIndexByte(text, '}')
	if i < 0 || j <= i {
		return "", false
	}
	return text[i : j+1], true
}

// ClassifyBatch classifies up to MaxClassifyBatch product NAMES (nothing else leaves the server). Items the model
// answers with an unknown class, or does not answer, are simply absent from the result.
func ClassifyBatch(ctx context.Context, c Completer, items []ClassItem) ([]Classified, ai.Usage, error) {
	if len(items) == 0 {
		return nil, ai.Usage{}, nil
	}
	if len(items) > MaxClassifyBatch {
		return nil, ai.Usage{}, fmt.Errorf("aitext: batch of %d exceeds %d", len(items), MaxClassifyBatch)
	}
	type in struct {
		I    int    `json:"i"`
		Name string `json:"name"`
	}
	payload := make([]in, len(items))
	for i, it := range items {
		payload[i] = in{I: i + 1, Name: cleanName(it.Name)}
	}
	b, _ := json.Marshal(map[string]any{"items": payload})
	text, u, err := c.Complete(ctx, classifySystem, string(b), ai.CompleteOpts{MaxTokens: 2500, Temperature: 0, JSON: true})
	if err != nil {
		return nil, u, err
	}
	raw, ok := ExtractJSONObject(text)
	if !ok {
		return nil, u, fmt.Errorf("%w: no JSON", ai.ErrBadOutput)
	}
	var out struct {
		Items []struct {
			I        int    `json:"i"`
			Category string `json:"category"`
			Class    string `json:"shelf_life_class"`
		} `json:"items"`
	}
	if err := json.Unmarshal([]byte(raw), &out); err != nil {
		return nil, u, fmt.Errorf("%w: invalid JSON", ai.ErrBadOutput)
	}
	seen := map[int]bool{}
	var res []Classified
	for _, o := range out.Items {
		if o.I < 1 || o.I > len(items) || seen[o.I] {
			continue
		}
		cl := strings.ToLower(strings.TrimSpace(o.Class))
		if !analytics.ValidShelfClass(cl) {
			continue
		}
		seen[o.I] = true
		res = append(res, Classified{ProductID: items[o.I-1].ProductID, Class: cl, Category: cleanCategory(o.Category)})
	}
	return res, u, nil
}
