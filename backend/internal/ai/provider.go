// Package ai is the receipt-reading gateway: provider adapters (one file each), the prompt, validation of the
// model's output in OUR code (never trust model arithmetic) and product matching suggestions.
package ai

import (
	"context"
	"errors"
	"fmt"
	"sort"
	"strings"
)

// Typed provider errors. Callers map them to HTTP; none of them ever carries a provider response body or a key.
var (
	ErrNotConfigured  = errors.New("ai: provider is not configured")
	ErrRateLimited    = errors.New("ai: provider rate limited")
	ErrProviderFailed = errors.New("ai: provider failed")
	ErrBadOutput      = errors.New("ai: provider returned unusable output")
	ErrTimeout        = errors.New("ai: provider timed out")
	// ErrBalanceEmpty (provider HTTP 402) and ErrKeyInvalid (401/403) are always returned together with
	// ErrProviderFailed, so callers that only know the generic error keep working.
	ErrBalanceEmpty = errors.New("ai: provider balance is empty")
	ErrKeyInvalid   = errors.New("ai: provider rejected the key")
)

// Image is one receipt photo (already magic-byte checked by the caller).
type Image struct {
	Mime string
	Data []byte
}

// RawItem is one line exactly as the model returned it. Pointers distinguish "null / unreadable" from zero.
type RawItem struct {
	Name           string   `json:"name"`
	Qty            *float64 `json:"qty"`
	Unit           string   `json:"unit"`
	UnitPrice      *float64 `json:"unit_price"`
	Total          *float64 `json:"total"`
	UnitConfidence *float64 `json:"unit_confidence,omitempty"`
}

// RawReceipt is the unvalidated model output.
type RawReceipt struct {
	DocType    string    `json:"doc_type"`
	Supplier   string    `json:"supplier"`
	Date       string    `json:"date"`
	Currency   string    `json:"currency"`
	Items      []RawItem `json:"items"`
	Discount   *float64  `json:"discount"`
	Total      *float64  `json:"total"`
	Confidence *float64  `json:"confidence,omitempty"`
	Unclear    []string  `json:"unclear"`
}

// Usage is the token usage reported by the provider for one call (summed over retries is NOT done: only the
// successful attempt counts).
type Usage struct {
	PromptTokens     int64
	CompletionTokens int64
}

// CompleteOpts tunes a text completion. JSON asks the provider for a JSON object (response_format) where supported.
type CompleteOpts struct {
	MaxTokens   int
	Temperature float64
	JSON        bool
}

// Provider reads receipt photos and completes short texts. Implementations must be safe for concurrent use.
type Provider interface {
	Name() string
	ExtractReceipt(ctx context.Context, images []Image) (RawReceipt, Usage, error)
	// Complete is the text-only call used for the analytics helpers (names classification, narrative). No images.
	Complete(ctx context.Context, system, user string, opts CompleteOpts) (string, Usage, error)
}

// Settings is the provider configuration (from env, see config.Config).
type Settings struct {
	Provider string // registry name, default "deepseek"
	APIKey   string // never logged
	Model    string
	BaseURL  string
}

// Factory builds a provider from settings; it returns ErrNotConfigured when mandatory settings (key) are missing.
type Factory func(Settings) (Provider, error)

var registry = map[string]Factory{}

// Register adds a provider factory; adding a provider is one new file calling Register from init().
func Register(name string, f Factory) { registry[strings.ToLower(name)] = f }

// Providers lists registered provider names (sorted).
func Providers() []string {
	names := make([]string, 0, len(registry))
	for n := range registry {
		names = append(names, n)
	}
	sort.Strings(names)
	return names
}

// NewProvider builds the configured provider. An unknown name is reported as an error that is NOT ErrNotConfigured
// (a typo must be visible), a missing key as ErrNotConfigured.
func NewProvider(s Settings) (Provider, error) {
	name := strings.ToLower(strings.TrimSpace(s.Provider))
	if name == "" {
		name = "deepseek"
	}
	f, ok := registry[name]
	if !ok {
		return nil, fmt.Errorf("ai: unknown provider %q (known: %s)", name, strings.Join(Providers(), ", "))
	}
	return f(s)
}
