package ai

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math/rand/v2"
	"net"
	"net/http"
	"strings"
	"time"
)

func init() {
	Register("deepseek", func(s Settings) (Provider, error) {
		if strings.TrimSpace(s.APIKey) == "" {
			return nil, ErrNotConfigured
		}
		return NewDeepSeek(s), nil
	})
}

const (
	attemptTimeout   = 30 * time.Second
	maxResponseBytes = 1 << 20 // provider answers are small JSON; anything larger is garbage
	maxOutputTokens  = 4000
)

// DeepSeek talks to an OpenAI-compatible POST {base}/chat/completions endpoint with image_url data URLs.
type DeepSeek struct {
	key     string
	model   string
	base    string
	client  *http.Client
	timeout time.Duration // per attempt
	backoff func() time.Duration
}

// NewDeepSeek builds the adapter; the key is held in memory only and is never part of an error or log line.
func NewDeepSeek(s Settings) *DeepSeek {
	base := strings.TrimRight(strings.TrimSpace(s.BaseURL), "/")
	if base == "" {
		base = "https://api.deepseek.com"
	}
	model := strings.TrimSpace(s.Model)
	if model == "" {
		model = "deepseek-flash"
	}
	return &DeepSeek{
		key: strings.TrimSpace(s.APIKey), model: model, base: base,
		client:  &http.Client{},
		timeout: attemptTimeout,
		backoff: func() time.Duration {
			return 300*time.Millisecond + time.Duration(rand.Int64N(int64(500*time.Millisecond)))
		},
	}
}

func (d *DeepSeek) Name() string { return "deepseek" }

type chatContent struct {
	Type     string         `json:"type"`
	Text     string         `json:"text,omitempty"`
	ImageURL map[string]any `json:"image_url,omitempty"`
}

func (d *DeepSeek) ExtractReceipt(ctx context.Context, images []Image) (RawReceipt, Usage, error) {
	if len(images) == 0 {
		return RawReceipt{}, Usage{}, fmt.Errorf("%w: no images", ErrBadOutput)
	}
	parts := []chatContent{{Type: "text", Text: receiptPrompt}}
	for _, im := range images {
		parts = append(parts, chatContent{Type: "image_url", ImageURL: map[string]any{
			"url": "data:" + im.Mime + ";base64," + base64.StdEncoding.EncodeToString(im.Data),
		}})
	}
	body, err := json.Marshal(map[string]any{
		"model": d.model, "temperature": 0, "max_tokens": maxOutputTokens,
		// no thinking phase: it used the whole budget and the receipt JSON came back empty (bad_output)
		"thinking": map[string]string{"type": "disabled"},
		"messages": []map[string]any{{"role": "user", "content": parts}},
	})
	if err != nil {
		return RawReceipt{}, Usage{}, fmt.Errorf("%w: encode request", ErrProviderFailed)
	}

	content, u, err := d.chat(ctx, body)
	if err != nil {
		return RawReceipt{}, Usage{}, err
	}
	rec, err := ParseReceiptJSON(content)
	if err != nil {
		return RawReceipt{}, Usage{}, err
	}
	return rec, u, nil
}

// chat posts one chat/completions body with the shared retry policy (one retry on 5xx / timeout / reset) and
// returns the first choice's text.
func (d *DeepSeek) chat(ctx context.Context, body []byte) (string, Usage, error) {
	var lastErr error
	for attempt := 0; attempt < 2; attempt++ {
		if attempt > 0 {
			select {
			case <-ctx.Done():
				return "", Usage{}, ctxErr(ctx.Err())
			case <-time.After(d.backoff()):
			}
		}
		text, u, retry, err := d.once(ctx, body)
		if err == nil {
			return text, u, nil
		}
		lastErr = err
		if !retry {
			break
		}
	}
	return "", Usage{}, lastErr
}

// Complete is the plain text completion used by the analytics helpers (classifier, narrative). The caller owns
// the prompts; the provider only transports them.
func (d *DeepSeek) Complete(ctx context.Context, system, user string, opts CompleteOpts) (string, Usage, error) {
	if strings.TrimSpace(user) == "" {
		return "", Usage{}, fmt.Errorf("%w: empty prompt", ErrBadOutput)
	}
	max := opts.MaxTokens
	if max <= 0 || max > maxOutputTokens {
		max = maxOutputTokens
	}
	msgs := []map[string]any{}
	if strings.TrimSpace(system) != "" {
		msgs = append(msgs, map[string]any{"role": "system", "content": system})
	}
	msgs = append(msgs, map[string]any{"role": "user", "content": user})
	req := map[string]any{"model": d.model, "temperature": opts.Temperature, "max_tokens": max, "messages": msgs}
	// The newer DeepSeek models "think" first and the thinking eats the max_tokens budget: a short answer could come
	// back with empty content. These helpers want the answer only, so thinking is switched off.
	req["thinking"] = map[string]string{"type": "disabled"}
	if opts.JSON {
		req["response_format"] = map[string]string{"type": "json_object"}
	}
	body, err := json.Marshal(req)
	if err != nil {
		return "", Usage{}, fmt.Errorf("%w: encode request", ErrProviderFailed)
	}
	return d.chat(ctx, body)
}

func ctxErr(err error) error {
	if errors.Is(err, context.DeadlineExceeded) {
		return ErrTimeout
	}
	return fmt.Errorf("%w: canceled", ErrProviderFailed)
}

// once performs one HTTP attempt. retry reports whether a second attempt makes sense (5xx / timeout / reset).
func (d *DeepSeek) once(ctx context.Context, body []byte) (string, Usage, bool, error) {
	actx, cancel := context.WithTimeout(ctx, d.timeout)
	defer cancel()
	req, err := http.NewRequestWithContext(actx, http.MethodPost, d.base+"/chat/completions", bytes.NewReader(body))
	if err != nil {
		return "", Usage{}, false, fmt.Errorf("%w: build request", ErrProviderFailed)
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Authorization", "Bearer "+d.key)
	resp, err := d.client.Do(req)
	if err != nil {
		if ctx.Err() != nil { // the caller's deadline/cancel: no point retrying
			return "", Usage{}, false, ctxErr(ctx.Err())
		}
		var ne net.Error
		if errors.Is(err, context.DeadlineExceeded) || (errors.As(err, &ne) && ne.Timeout()) {
			return "", Usage{}, true, ErrTimeout
		}
		// Network error text may contain the URL but never the key; still, do not wrap it.
		return "", Usage{}, true, fmt.Errorf("%w: transport error", ErrProviderFailed)
	}
	defer resp.Body.Close()
	raw, err := io.ReadAll(io.LimitReader(resp.Body, maxResponseBytes+1))
	if err != nil {
		if errors.Is(err, context.DeadlineExceeded) {
			return "", Usage{}, true, ErrTimeout
		}
		return "", Usage{}, true, fmt.Errorf("%w: read response", ErrProviderFailed)
	}
	switch {
	case resp.StatusCode == http.StatusTooManyRequests:
		return "", Usage{}, false, ErrRateLimited
	case resp.StatusCode == http.StatusPaymentRequired:
		return "", Usage{}, false, fmt.Errorf("%w: %w: status %d", ErrProviderFailed, ErrBalanceEmpty, resp.StatusCode)
	case resp.StatusCode == http.StatusUnauthorized || resp.StatusCode == http.StatusForbidden:
		return "", Usage{}, false, fmt.Errorf("%w: %w: status %d", ErrProviderFailed, ErrKeyInvalid, resp.StatusCode)
	case resp.StatusCode >= 500:
		return "", Usage{}, true, fmt.Errorf("%w: status %d", ErrProviderFailed, resp.StatusCode)
	case resp.StatusCode != http.StatusOK:
		return "", Usage{}, false, fmt.Errorf("%w: status %d", ErrProviderFailed, resp.StatusCode)
	}
	if len(raw) > maxResponseBytes {
		return "", Usage{}, false, fmt.Errorf("%w: response too large", ErrBadOutput)
	}
	var env struct {
		Choices []struct {
			Message struct {
				Content string `json:"content"`
			} `json:"message"`
		} `json:"choices"`
		Usage struct {
			Prompt     int64 `json:"prompt_tokens"`
			Completion int64 `json:"completion_tokens"`
		} `json:"usage"`
	}
	if err := json.Unmarshal(raw, &env); err != nil || len(env.Choices) == 0 {
		return "", Usage{}, false, fmt.Errorf("%w: bad envelope", ErrBadOutput)
	}
	return env.Choices[0].Message.Content, Usage{PromptTokens: env.Usage.Prompt, CompletionTokens: env.Usage.Completion}, false, nil
}

// ParseReceiptJSON tolerantly parses model text: strips ``` fences and any prose around the outermost JSON
// object, accepts numbers given as strings ("12 500", "2,5").
func ParseReceiptJSON(text string) (RawReceipt, error) {
	t := strings.TrimSpace(text)
	if strings.HasPrefix(t, "```") {
		t = strings.TrimPrefix(t, "```")
		if i := strings.IndexByte(t, '\n'); i >= 0 && !strings.HasPrefix(strings.TrimSpace(t[:i]), "{") {
			t = t[i+1:]
		}
		if j := strings.LastIndex(t, "```"); j >= 0 {
			t = t[:j]
		}
	}
	i, j := strings.IndexByte(t, '{'), strings.LastIndexByte(t, '}')
	if i < 0 || j <= i {
		return RawReceipt{}, fmt.Errorf("%w: no JSON object", ErrBadOutput)
	}
	var w wireReceipt
	if err := json.Unmarshal([]byte(t[i:j+1]), &w); err != nil {
		return RawReceipt{}, fmt.Errorf("%w: invalid JSON", ErrBadOutput)
	}
	return w.toRaw(), nil
}
