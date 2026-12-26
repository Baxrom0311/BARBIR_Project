package handlers

import (
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/ai"
)

func asstEnv(t *testing.T, enabled bool) *aiEnv {
	t.Helper()
	e := newAIEnv(t)
	e.a.AssistantEnabled = enabled
	e.a.AssistantDailyLimit = 3
	return e
}

func asstBody(mod func(m map[string]any)) []byte {
	m := map[string]any{
		"consent":  "ai-v1",
		"messages": []map[string]string{{"role": "user", "content": "Cola narxini 6000 qil"}},
		"context": map[string]any{
			"now": "2026-12-20T10:00:00+05:00", "shop_name": "Test",
			"today": map[string]any{"sales_total": 1000},
			"products": []map[string]any{
				{"id": "p1", "name": "Cola 1.5L", "barcode": "1", "stock_text": "3 blok", "sale_price": 5000, "cost_price": 4000, "status": "normal"},
			},
		},
	}
	if mod != nil {
		mod(m)
	}
	b, _ := json.Marshal(m)
	return b
}

func asstPost(e *aiEnv, tok string, body []byte) (int, map[string]any) {
	rec := authedReq(e.h, http.MethodPost, "/api/v1/ai/assistant", tok, body)
	var out map[string]any
	_ = json.Unmarshal(rec.Body.Bytes(), &out)
	return rec.Code, out
}

func TestAssistantDisabledAndStatus(t *testing.T) {
	e := asstEnv(t, false)
	code, out := asstPost(e, e.tokA, asstBody(nil))
	if code != 503 || out["error"] != "assistant_disabled" {
		t.Fatal(code, out)
	}
	rec := authedReq(e.h, http.MethodGet, "/api/v1/ai/assistant/status", e.tokA, nil)
	if rec.Code != 200 || !strings.Contains(rec.Body.String(), `"enabled":false`) {
		t.Fatal(rec.Body.String())
	}
	// enabled flag without a provider key is still disabled
	e.a.AssistantEnabled = true
	e.a.AI = nil
	rec = authedReq(e.h, http.MethodGet, "/api/v1/ai/assistant/status", e.tokA, nil)
	if !strings.Contains(rec.Body.String(), `"enabled":false`) {
		t.Fatal(rec.Body.String())
	}
	if rec := authedReq(e.h, http.MethodGet, "/api/v1/ai/assistant/status", "", nil); rec.Code != 401 {
		t.Fatal(rec.Code)
	}
	if rec := authedReq(e.h, http.MethodPost, "/api/v1/ai/assistant", "", asstBody(nil)); rec.Code != 401 {
		t.Fatal(rec.Code)
	}
}

func TestAssistantValidation(t *testing.T) {
	e := asstEnv(t, true)
	e.prov.textFn = func(_, _ string) (string, ai.Usage, error) { return `{"reply":"ok","actions":[]}`, ai.Usage{}, nil }
	many := make([]map[string]string, 21)
	for i := range many {
		many[i] = map[string]string{"role": "user", "content": "x"}
	}
	prods := make([]map[string]any, 81)
	for i := range prods {
		prods[i] = map[string]any{"id": string(rune('a'+i%26)) + strings.Repeat("z", i/26), "name": "n"}
	}
	cases := map[string]func(m map[string]any){
		"ai_consent_required": func(m map[string]any) { delete(m, "consent") },
		"too_many_messages":   func(m map[string]any) { m["messages"] = many },
		"message_too_long": func(m map[string]any) {
			m["messages"] = []map[string]string{{"role": "user", "content": strings.Repeat("я", 2001)}}
		},
		"invalid_messages": func(m map[string]any) { m["messages"] = []map[string]string{{"role": "system", "content": "x"}} },
		"too_many_products": func(m map[string]any) {
			m["context"] = map[string]any{"products": prods}
		},
		"invalid_context": func(m map[string]any) { m["context"] = map[string]any{"now": "yesterday"} },
	}
	for want, mod := range cases {
		if code, out := asstPost(e, e.tokA, asstBody(mod)); code != 400 || out["error"] != want {
			t.Errorf("%s: %d %v", want, code, out)
		}
	}
	// last message must be from the user
	if code, _ := asstPost(e, e.tokA, asstBody(func(m map[string]any) {
		m["messages"] = []map[string]string{{"role": "user", "content": "a"}, {"role": "assistant", "content": "b"}}
	})); code != 400 {
		t.Errorf("assistant last: %d", code)
	}
	if e.prov.textCalls != 0 {
		t.Fatalf("provider called for invalid input: %d", e.prov.textCalls)
	}
	if code, _ := asstPost(e, e.tokA, asstBody(nil)); code != 200 {
		t.Fatal(code)
	}
}

func TestAssistantActionsFilteredAndSuccess(t *testing.T) {
	e := asstEnv(t, true)
	e.prov.textFn = func(sys, user string) (string, ai.Usage, error) {
		if !strings.Contains(sys, "o'zbek") || !strings.Contains(user, "Cola 1.5L") {
			t.Errorf("prompt: %q", user)
		}
		return "```json\n" + `{"reply":"Narx 6000 bo'lsin","actions":[
		 {"tool":"set_sale_price","args":{"product_id":"p1","new_price_uzs":6000,"evil":"x"}},
		 {"tool":"set_sale_price","args":{"product_id":"p1","new_price_uzs":60000}},
		 {"tool":"set_sale_price","args":{"product_id":"p1","new_price_uzs":0}},
		 {"tool":"set_sale_price","args":{"product_id":"nope","new_price_uzs":6000}},
		 {"tool":"delete_product","args":{"product_id":"p1"}},
		 {"tool":"record_intake","args":{"product_id":"p1","units":12.5,"unit_cost_uzs":4000}},
		 {"tool":"record_intake","args":{"product_id":"p1","units":12,"unit_cost_uzs":4100,"supplier_name":"Ali\u0007 LLC"}},
		 {"tool":"record_writeoff","args":{"product_id":"p1","units":2,"reason":""}},
		 {"tool":"record_writeoff","args":{"product_id":"p1","units":2,"reason":"singan"}}
		]}` + "\n```", ai.Usage{PromptTokens: 5}, nil
	}
	code, out := asstPost(e, e.tokA, asstBody(nil))
	if code != 200 || out["reply"] != "Narx 6000 bo'lsin" {
		t.Fatal(code, out)
	}
	acts := out["actions"].([]any)
	if len(acts) != 3 {
		t.Fatalf("want 3 valid actions, got %v", acts)
	}
	first := acts[0].(map[string]any)
	if first["tool"] != "set_sale_price" || len(first["id"].(string)) != 36 || first["summary"] == "" {
		t.Fatalf("%v", first)
	}
	if _, bad := first["args"].(map[string]any)["evil"]; bad {
		t.Fatal("unknown arg survived")
	}
	if s := acts[1].(map[string]any)["args"].(map[string]any)["supplier_name"]; s != "Ali LLC" {
		t.Fatalf("supplier %q", s)
	}
	if u := out["usage"].(map[string]any); u["used_today"] != float64(1) || u["daily_limit"] != float64(3) {
		t.Fatal(u)
	}
}

func TestAssistantDailyLimitAndProviderFailure(t *testing.T) {
	e := asstEnv(t, true)
	e.prov.textFn = func(_, _ string) (string, ai.Usage, error) { return "oddiy matn", ai.Usage{}, nil }
	for i := 0; i < 3; i++ {
		code, out := asstPost(e, e.tokA, asstBody(nil))
		if code != 200 || out["reply"] != "oddiy matn" {
			t.Fatal(i, code, out)
		}
	}
	code, out := asstPost(e, e.tokA, asstBody(nil))
	if code != 429 || out["error"] != "assistant_daily_limit" {
		t.Fatal(code, out)
	}
	// another shop is unaffected
	if code, _ := asstPost(e, e.tokB, asstBody(nil)); code != 200 {
		t.Fatal(code)
	}
	rec := authedReq(e.h, http.MethodGet, "/api/v1/ai/assistant/status", e.tokA, nil)
	if !strings.Contains(rec.Body.String(), `"used_today":3`) {
		t.Fatal(rec.Body.String())
	}
	// provider failure is not counted
	e2 := asstEnv(t, true)
	e2.prov.textFn = func(_, _ string) (string, ai.Usage, error) { return "", ai.Usage{}, ai.ErrProviderFailed }
	if code, out := asstPost(e2, e2.tokA, asstBody(nil)); code != 502 || out["error"] != "ai_provider_failed" {
		t.Fatal(code, out)
	}
	if e2.a.assistantUse.used(assistantDay(time.Now()), "x") != 0 {
		t.Fatal("counter")
	}
}

func TestAssistantSanitize(t *testing.T) {
	if got := ai.SanitizeText("a\x00b‮\nc\t d", 100); got != "a b c d" {
		t.Fatalf("%q", got)
	}
	if got := ai.SanitizeText("абвгд", 3); got != "абв" {
		t.Fatalf("%q", got)
	}
}

func TestAssistantProviderErrorMapping(t *testing.T) {
	cases := []struct {
		err    error
		status int
		code   string
	}{
		{fmt.Errorf("%w: %w: status 402", ai.ErrProviderFailed, ai.ErrBalanceEmpty), 402, "ai_balance_empty"},
		{fmt.Errorf("%w: %w: status 401", ai.ErrProviderFailed, ai.ErrKeyInvalid), 502, "ai_key_invalid"},
		{ai.ErrRateLimited, 429, "ai_rate_limited"},
		{ai.ErrTimeout, 504, "ai_timeout"},
		{ai.ErrProviderFailed, 502, "ai_provider_failed"},
		{errors.New("raw provider text with sk-LEAK"), 502, "ai_provider_failed"},
	}
	for _, c := range cases {
		e := asstEnv(t, true)
		err := c.err
		e.prov.textFn = func(_, _ string) (string, ai.Usage, error) { return "", ai.Usage{}, err }
		rec := authedReq(e.h, http.MethodPost, "/api/v1/ai/assistant", e.tokA, asstBody(nil))
		var out map[string]any
		_ = json.Unmarshal(rec.Body.Bytes(), &out)
		if rec.Code != c.status || out["error"] != c.code || strings.Contains(rec.Body.String(), "LEAK") {
			t.Errorf("%v: %d %s", c.err, rec.Code, rec.Body)
		}
		if c.status == 402 && out["message"] != "AI hisobida mablag' yo'q" {
			t.Errorf("message: %v", out["message"])
		}
		if e.a.assistantUse.used(assistantDay(time.Now()), "x") != 0 {
			t.Error("failed request must not count")
		}
	}
}
