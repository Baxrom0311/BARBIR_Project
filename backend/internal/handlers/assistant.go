package handlers

import (
	"context"
	"crypto/rand"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"strings"
	"sync"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/ai"
	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/entitlements"
)

const (
	assistantMaxBody       = 256 << 10
	assistantPerMinute     = 12
	assistantTimeout       = 70 * time.Second
	assistantDefaultDaily  = 60
	assistantUsageKeepDays = 3
)

// assistantCounter is the per-shop daily request counter (Asia/Tashkent day). It lives in memory: a restart
// resets the day, which only ever errs towards allowing a few more requests.
type assistantCounter struct {
	mu   sync.Mutex
	days map[string]map[string]int // day -> shop -> count
}

func (c *assistantCounter) used(day, shop string) int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.days[day][shop]
}

// reserve adds one request unless the limit is reached.
func (c *assistantCounter) reserve(day, shop string, limit int) (int, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.days == nil {
		c.days = map[string]map[string]int{}
	}
	for d := range c.days {
		if d < day && len(c.days) > assistantUsageKeepDays {
			delete(c.days, d)
		}
	}
	m := c.days[day]
	if m == nil {
		m = map[string]int{}
		c.days[day] = m
	}
	if m[shop] >= limit {
		return m[shop], false
	}
	m[shop]++
	return m[shop], true
}

func (c *assistantCounter) release(day, shop string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if m := c.days[day]; m != nil && m[shop] > 0 {
		m[shop]--
	}
}

func (a *API) assistantDaily() int {
	if a.AssistantDailyLimit > 0 {
		return a.AssistantDailyLimit
	}
	return assistantDefaultDaily
}

func (a *API) assistantEnabled() bool { return a.AssistantEnabled && a.AI != nil }

func assistantDay(t time.Time) string { return t.In(assistantZone()).Format("2006-01-02") }

func assistantZone() *time.Location {
	if z, err := time.LoadLocation("Asia/Tashkent"); err == nil {
		return z
	}
	return time.FixedZone("UZT", 5*3600)
}

func newActionID() string {
	var b [16]byte
	if _, err := rand.Read(b[:]); err != nil {
		return fmt.Sprintf("%d", time.Now().UnixNano())
	}
	b[6] = b[6]&0x0f | 0x40
	b[8] = b[8]&0x3f | 0x80
	return fmt.Sprintf("%x-%x-%x-%x-%x", b[0:4], b[4:6], b[6:8], b[8:10], b[10:])
}

type assistantUsageOut struct {
	UsedToday  int `json:"used_today"`
	DailyLimit int `json:"daily_limit"`
}

// handleAssistantStatus: GET /api/v1/ai/assistant/status.
func (a *API) handleAssistantStatus(w http.ResponseWriter, r *http.Request) {
	shop := db.ShopFrom(r.Context())
	writeJSON(w, http.StatusOK, map[string]any{
		"enabled": a.assistantEnabled(), "daily_limit": a.assistantDaily(),
		"used_today": a.assistantUse.used(assistantDay(time.Now()), shop),
	})
}

type assistantIn struct {
	Messages []ai.AssistantMessage `json:"messages"`
	Context  *ai.AssistantContext  `json:"context"`
	Consent  string                `json:"consent"`
}

func assistantBad(w http.ResponseWriter, code string) {
	writeJSON(w, http.StatusBadRequest, map[string]string{"error": code})
}

// handleAssistant: POST /api/v1/ai/assistant. Stateless; the server never executes the proposed actions.
func (a *API) handleAssistant(w http.ResponseWriter, r *http.Request) {
	start := time.Now()
	shop := db.ShopFrom(r.Context())
	if !a.assistantEnabled() {
		writeJSON(w, http.StatusServiceUnavailable, map[string]string{"error": "assistant_disabled"})
		return
	}
	if !a.requireCloud(w, r) {
		return
	}
	if !entitlements.Has(shop, entitlements.FeatureAssistant) {
		writeJSON(w, http.StatusForbidden, map[string]string{"error": "plan_required", "feature": entitlements.FeatureAssistant})
		return
	}
	if ok, wait := a.signup().push.take("assistant:"+shop, assistantPerMinute); !ok {
		aiLog(shop, start, ai.Usage{}, "assistant_rate_limited")
		tooManyRequests(w, wait)
		return
	}

	r.Body = http.MaxBytesReader(w, r.Body, assistantMaxBody)
	var in assistantIn
	if err := json.NewDecoder(r.Body).Decode(&in); err != nil {
		assistantBad(w, "invalid_request")
		return
	}
	if !strings.HasPrefix(strings.TrimSpace(in.Consent), "ai-v") {
		assistantBad(w, "ai_consent_required")
		return
	}
	switch {
	case len(in.Messages) == 0:
		assistantBad(w, "invalid_messages")
		return
	case len(in.Messages) > ai.AssistantMaxMessages:
		assistantBad(w, "too_many_messages")
		return
	case in.Context == nil:
		assistantBad(w, "invalid_context")
		return
	case len(in.Context.Products) > ai.AssistantMaxProducts:
		assistantBad(w, "too_many_products")
		return
	}
	if in.Context.Now != "" {
		if _, err := time.Parse(time.RFC3339, in.Context.Now); err != nil {
			assistantBad(w, "invalid_context")
			return
		}
	}
	msgs := make([]ai.AssistantMessage, 0, len(in.Messages))
	for _, m := range in.Messages {
		if m.Role != "user" && m.Role != "assistant" {
			assistantBad(w, "invalid_messages")
			return
		}
		if len([]rune(m.Content)) > ai.AssistantMaxMsgChars {
			assistantBad(w, "message_too_long")
			return
		}
		c := ai.SanitizeText(m.Content, ai.AssistantMaxMsgChars)
		if c == "" {
			assistantBad(w, "invalid_messages")
			return
		}
		msgs = append(msgs, ai.AssistantMessage{Role: m.Role, Content: c})
	}
	if msgs[len(msgs)-1].Role != "user" {
		assistantBad(w, "invalid_messages")
		return
	}
	cctx := ai.SanitizeContext(*in.Context)
	seen := map[string]bool{}
	for _, p := range cctx.Products {
		if p.ID == "" || seen[p.ID] {
			assistantBad(w, "invalid_context")
			return
		}
		seen[p.ID] = true
	}

	now := time.Now()
	day := assistantDay(now)
	limit := a.assistantDaily()
	if _, ok := a.assistantUse.reserve(day, shop, limit); !ok {
		aiLog(shop, start, ai.Usage{}, "assistant_daily_limit")
		writeJSON(w, http.StatusTooManyRequests, map[string]any{"error": "assistant_daily_limit",
			"usage": assistantUsageOut{UsedToday: limit, DailyLimit: limit}})
		return
	}

	rc := http.NewResponseController(w)
	_ = rc.SetWriteDeadline(time.Now().Add(assistantTimeout + 20*time.Second))
	ctx, cancel := context.WithTimeout(r.Context(), assistantTimeout)
	defer cancel()
	reply, actions, usage, err := ai.AssistantComplete(ctx, a.AI, cctx, msgs, newActionID)
	if err != nil {
		a.assistantUse.release(day, shop) // only answered requests count
		switch {
		case errors.Is(err, ai.ErrNotConfigured):
			aiLog(shop, start, usage, "assistant_not_configured")
			writeJSON(w, http.StatusServiceUnavailable, map[string]string{"error": "assistant_disabled"})
		case errors.Is(err, ai.ErrBalanceEmpty):
			aiLog(shop, start, usage, "assistant_balance_empty")
			writeJSON(w, http.StatusPaymentRequired, map[string]string{"error": "ai_balance_empty", "message": "AI hisobida mablag' yo'q"})
		case errors.Is(err, ai.ErrKeyInvalid):
			aiLog(shop, start, usage, "assistant_key_invalid")
			writeJSON(w, http.StatusBadGateway, map[string]string{"error": "ai_key_invalid"})
		case errors.Is(err, ai.ErrRateLimited):
			aiLog(shop, start, usage, "assistant_provider_rate_limited")
			w.Header().Set("Retry-After", "30")
			writeJSON(w, http.StatusTooManyRequests, map[string]string{"error": "ai_rate_limited"})
		case errors.Is(err, ai.ErrTimeout):
			aiLog(shop, start, usage, "assistant_timeout")
			writeJSON(w, http.StatusGatewayTimeout, map[string]string{"error": "ai_timeout"})
		default:
			aiLog(shop, start, usage, "assistant_provider_failed")
			writeJSON(w, http.StatusBadGateway, map[string]string{"error": "ai_provider_failed"})
		}
		return
	}
	aiLog(shop, start, usage, "assistant_ok")
	writeJSON(w, http.StatusOK, map[string]any{
		"reply": reply, "actions": actions,
		"usage": assistantUsageOut{UsedToday: a.assistantUse.used(day, shop), DailyLimit: limit},
	})
}
