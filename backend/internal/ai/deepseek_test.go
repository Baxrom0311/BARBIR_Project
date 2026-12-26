package ai

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

const okContent = "```json\n{\"doc_type\":\"chek\",\"supplier\":\"X\",\"date\":\"2026-12-18\",\"currency\":\"UZS\",\"items\":[{\"name\":\"Cola\",\"qty\":\"2,5\",\"unit\":\"kg\",\"unit_price\":\"12 000\",\"total\":30000}],\"discount\":0,\"total\":30000,\"unclear\":[]}\n```"

func okBody(content string) string {
	b, _ := jsonMarshal(map[string]any{
		"choices": []any{map[string]any{"message": map[string]any{"content": content}}},
		"usage":   map[string]any{"prompt_tokens": 1000, "completion_tokens": 200},
	})
	return string(b)
}

func newTestDS(url string) *DeepSeek {
	d := NewDeepSeek(Settings{APIKey: "sk-secret", BaseURL: url})
	d.backoff = func() time.Duration { return time.Millisecond }
	return d
}

var oneImage = []Image{{Mime: "image/png", Data: []byte("\x89PNG\r\n\x1a\nxxxx")}}

func TestDeepSeekSuccess(t *testing.T) {
	var gotAuth, gotPath, gotBody string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		gotAuth, gotPath = r.Header.Get("Authorization"), r.URL.Path
		b := make([]byte, 1<<20)
		n, _ := r.Body.Read(b)
		gotBody = string(b[:n])
		_, _ = w.Write([]byte(okBody(okContent)))
	}))
	defer srv.Close()
	rec, u, err := newTestDS(srv.URL).ExtractReceipt(context.Background(), oneImage)
	if err != nil {
		t.Fatal(err)
	}
	if gotAuth != "Bearer sk-secret" || gotPath != "/chat/completions" {
		t.Errorf("auth=%q path=%q", gotAuth, gotPath)
	}
	if !strings.Contains(gotBody, `"temperature":0`) || !strings.Contains(gotBody, "data:image/png;base64,") {
		t.Errorf("request shape: %.200s", gotBody)
	}
	if u.PromptTokens != 1000 || u.CompletionTokens != 200 {
		t.Errorf("usage %+v", u)
	}
	if len(rec.Items) != 1 || *rec.Items[0].Qty != 2.5 || *rec.Items[0].UnitPrice != 12000 || *rec.Total != 30000 {
		t.Errorf("parsed %+v", rec)
	}
}

func TestDeepSeekRetryOn5xx(t *testing.T) {
	var calls atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if calls.Add(1) == 1 {
			http.Error(w, "boom secret-body", 500)
			return
		}
		_, _ = w.Write([]byte(okBody(okContent)))
	}))
	defer srv.Close()
	if _, _, err := newTestDS(srv.URL).ExtractReceipt(context.Background(), oneImage); err != nil || calls.Load() != 2 {
		t.Fatalf("err=%v calls=%d", err, calls.Load())
	}
}

func TestDeepSeekErrors(t *testing.T) {
	run := func(h http.HandlerFunc) (error, int32) {
		var calls atomic.Int32
		srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { calls.Add(1); h(w, r) }))
		defer srv.Close()
		_, _, err := newTestDS(srv.URL).ExtractReceipt(context.Background(), oneImage)
		return err, calls.Load()
	}
	if err, n := run(func(w http.ResponseWriter, r *http.Request) { http.Error(w, "x", 500) }); !errors.Is(err, ErrProviderFailed) || n != 2 {
		t.Errorf("persistent 500: %v calls=%d", err, n)
	}
	if err, n := run(func(w http.ResponseWriter, r *http.Request) { http.Error(w, "x", 429) }); !errors.Is(err, ErrRateLimited) || n != 1 {
		t.Errorf("429: %v calls=%d", err, n)
	}
	if err, n := run(func(w http.ResponseWriter, r *http.Request) { http.Error(w, "bad key sk-secret", 401) }); !errors.Is(err, ErrProviderFailed) || n != 1 || strings.Contains(err.Error(), "sk-secret") {
		t.Errorf("401: %v calls=%d", err, n)
	}
	if err, n := run(func(w http.ResponseWriter, r *http.Request) { http.Error(w, "no money sk-secret", 402) }); !errors.Is(err, ErrBalanceEmpty) || !errors.Is(err, ErrProviderFailed) || n != 1 || strings.Contains(err.Error(), "sk-secret") {
		t.Errorf("402: %v calls=%d", err, n)
	}
	for _, code := range []int{401, 403} {
		if err, n := run(func(w http.ResponseWriter, r *http.Request) { http.Error(w, "x", code) }); !errors.Is(err, ErrKeyInvalid) || !errors.Is(err, ErrProviderFailed) || n != 1 {
			t.Errorf("%d: %v calls=%d", code, err, n)
		}
	}
	if err, _ := run(func(w http.ResponseWriter, r *http.Request) { _, _ = w.Write([]byte(okBody("sorry, cannot read"))) }); !errors.Is(err, ErrBadOutput) {
		t.Errorf("garbage: %v", err)
	}
	if err, _ := run(func(w http.ResponseWriter, r *http.Request) { _, _ = w.Write([]byte("not json")) }); !errors.Is(err, ErrBadOutput) {
		t.Errorf("bad envelope: %v", err)
	}
	if err, _ := run(func(w http.ResponseWriter, r *http.Request) {
		_, _ = w.Write([]byte(strings.Repeat("x", maxResponseBytes+10)))
	}); !errors.Is(err, ErrBadOutput) {
		t.Errorf("oversize: %v", err)
	}
}

func TestDeepSeekTimeout(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		select {
		case <-r.Context().Done():
		case <-time.After(2 * time.Second):
		}
	}))
	defer srv.Close()
	d := newTestDS(srv.URL)
	d.timeout = 50 * time.Millisecond
	_, _, err := d.ExtractReceipt(context.Background(), oneImage)
	if !errors.Is(err, ErrTimeout) {
		t.Fatalf("err=%v", err)
	}
}

func TestParseReceiptJSON(t *testing.T) {
	for _, in := range []string{
		`{"items":[]}`, "```\n{\"items\":[]}\n```", "```json\n{\"items\":[]}```", "Mana natija:\n{\"items\":[]}\nTayyor.",
	} {
		if _, err := ParseReceiptJSON(in); err != nil {
			t.Errorf("%q: %v", in, err)
		}
	}
	for _, in := range []string{"", "yo'q", "{broken"} {
		if _, err := ParseReceiptJSON(in); !errors.Is(err, ErrBadOutput) {
			t.Errorf("%q: %v", in, err)
		}
	}
}

func TestRegistry(t *testing.T) {
	if _, err := NewProvider(Settings{}); !errors.Is(err, ErrNotConfigured) {
		t.Errorf("no key: %v", err)
	}
	if p, err := NewProvider(Settings{Provider: "DeepSeek", APIKey: "k"}); err != nil || p.Name() != "deepseek" {
		t.Errorf("%v %v", p, err)
	}
	if _, err := NewProvider(Settings{Provider: "nope", APIKey: "k"}); err == nil || errors.Is(err, ErrNotConfigured) {
		t.Errorf("unknown: %v", err)
	}
}

func jsonMarshal(v any) ([]byte, error) { return json.Marshal(v) }

func TestDeepSeekComplete(t *testing.T) {
	var gotBody string
	var calls atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		b := make([]byte, 1<<20)
		n, _ := r.Body.Read(b)
		gotBody = string(b[:n])
		if calls.Add(1) == 1 {
			w.WriteHeader(http.StatusBadGateway) // retried once like ExtractReceipt
			return
		}
		_, _ = w.Write([]byte(okBody(`{"ok":true}`)))
	}))
	defer srv.Close()
	text, u, err := newTestDS(srv.URL).Complete(context.Background(), "sys", "user text", CompleteOpts{JSON: true, MaxTokens: 100})
	if err != nil || text != `{"ok":true}` || u.PromptTokens != 1000 {
		t.Fatalf("%q %+v %v", text, u, err)
	}
	if calls.Load() != 2 {
		t.Fatalf("calls %d", calls.Load())
	}
	for _, want := range []string{`"role":"system"`, `"response_format":{"type":"json_object"}`, `"max_tokens":100`, "user text"} {
		if !strings.Contains(gotBody, want) {
			t.Errorf("request lacks %s: %s", want, gotBody)
		}
	}
	if _, _, err := newTestDS(srv.URL).Complete(context.Background(), "", "  ", CompleteOpts{}); !errors.Is(err, ErrBadOutput) {
		t.Fatalf("empty prompt: %v", err)
	}
}
