// Package entitlements resolves what a shop may use. Today every shop gets the env default; dynamic tariffs plug
// in by replacing the resolver (SetAIScansResolver) without touching the handlers.
package entitlements

import "sync"

// DefaultAIFreeMonthlyLimit is used when AI_FREE_MONTHLY_LIMIT is unset.
const DefaultAIFreeMonthlyLimit = 10

var (
	mu       sync.RWMutex
	aiLimit  = DefaultAIFreeMonthlyLimit
	resolver func(shopID string) (int, bool)
)

// SetAIFreeMonthlyLimit sets the default monthly scan limit (called once at startup from config).
func SetAIFreeMonthlyLimit(n int) {
	mu.Lock()
	defer mu.Unlock()
	if n < 0 {
		n = 0
	}
	aiLimit = n
}

// SetAIScansResolver installs a per-shop override (tariffs); return ok=false to fall back to the default. nil clears it.
func SetAIScansResolver(f func(shopID string) (limit int, ok bool)) {
	mu.Lock()
	defer mu.Unlock()
	resolver = f
}

// AIScansLimit is the number of AI receipt scans a shop may use per calendar month.
func AIScansLimit(shopID string) int {
	mu.RLock()
	defer mu.RUnlock()
	if resolver != nil {
		if n, ok := resolver(shopID); ok {
			return n
		}
	}
	return aiLimit
}

// Feature names gated by plan.
const (
	FeatureAnalyticsBasic = "analytics_basic"
	FeatureAnalyticsAI    = "analytics_ai"
	FeatureAssistant      = "assistant"
)

// DefaultAITextCallsLimit is the monthly number of AI text calls (analytics classifier + narrative) per shop.
const DefaultAITextCallsLimit = 100

var (
	featureResolver func(shopID, feature string) (allowed, ok bool)
	textLimit       = DefaultAITextCallsLimit
)

// SetFeatureResolver installs the tariff hook for plan-gated features; return ok=false to fall back to the default
// (allowed). nil clears it.
func SetFeatureResolver(f func(shopID, feature string) (allowed, ok bool)) {
	mu.Lock()
	defer mu.Unlock()
	featureResolver = f
}

// Has reports whether the shop's plan includes feature. Until tariffs exist everything defaults to allowed.
func Has(shopID, feature string) bool {
	mu.RLock()
	defer mu.RUnlock()
	if featureResolver != nil {
		if allowed, ok := featureResolver(shopID, feature); ok {
			return allowed
		}
	}
	return true
}

var cloudResolver func(shopID string) bool

// SetCloudResolver installs the subscription check (billing.Service.CloudAllowed). nil clears it: every shop is
// then allowed. The resolver must fail open (a lookup error is "allowed").
func SetCloudResolver(f func(shopID string) bool) {
	mu.Lock()
	defer mu.Unlock()
	cloudResolver = f
}

// CloudAllowed reports whether the shop's subscription allows cloud features (AI, phone / web edits). A
// suspended or canceled subscription answers false. It is NEVER consulted for /sync/push or anything a kassa
// needs to sell: an unpaid shop keeps selling.
func CloudAllowed(shopID string) bool {
	mu.RLock()
	f := cloudResolver
	mu.RUnlock()
	if f == nil {
		return true
	}
	return f(shopID)
}

// SetAITextCallsLimit sets the default monthly AI text-call limit (analytics helpers).
func SetAITextCallsLimit(n int) {
	mu.Lock()
	defer mu.Unlock()
	if n < 0 {
		n = 0
	}
	textLimit = n
}

// AITextCallsLimit is the number of AI text calls (classifier + narrative) a shop may use per calendar month.
func AITextCallsLimit(shopID string) int {
	_ = shopID
	mu.RLock()
	defer mu.RUnlock()
	return textLimit
}
