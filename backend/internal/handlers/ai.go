package handlers

import (
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"log"
	"net/http"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/ai"
	"github.com/Vafoyev/baribr-backend/internal/db"
	"github.com/Vafoyev/baribr-backend/internal/entitlements"
)

const (
	aiMaxImages      = 3
	aiMaxBodyBytes   = 20 << 20
	aiPerMinute      = 6
	aiDefaultMaxImg  = 8 << 20
	aiRequestTimeout = 80 * time.Second // two provider attempts (30 s each) plus backoff
	aiCatalogLimit   = 2000
)

type aiImageIn struct {
	Mime       string `json:"mime"`
	DataBase64 string `json:"data_base64"`
}

type aiUsageOut struct {
	ScansUsed  int    `json:"scans_used"`
	ScansLimit int    `json:"scans_limit"`
	Resets     string `json:"resets"`
}

type aiReceiptOut struct {
	ai.Receipt
	Usage aiUsageOut `json:"usage"`
}

func (a *API) aiMaxImage() int {
	if a.AIMaxImageBytes > 0 {
		return a.AIMaxImageBytes
	}
	return aiDefaultMaxImg
}

func aiUsageBlock(shop string, used int, now time.Time) aiUsageOut {
	return aiUsageOut{ScansUsed: used, ScansLimit: entitlements.AIScansLimit(shop), Resets: db.AIMonth(now).AddDate(0, 1, 0).Format("2006-01-02")}
}

// aiShopTag is the only shop identifier that reaches the log: a short hash.
func aiShopTag(shop string) string {
	h := sha256.Sum256([]byte(shop))
	return hex.EncodeToString(h[:4])
}

// aiLog never receives image or receipt content, only counters and the outcome.
func aiLog(shop string, start time.Time, u ai.Usage, outcome string) {
	log.Printf("[ai] shop=%s ms=%d prompt_tokens=%d completion_tokens=%d outcome=%s",
		aiShopTag(shop), time.Since(start).Milliseconds(), u.PromptTokens, u.CompletionTokens, outcome)
}

func (a *API) aiUsageStore(w http.ResponseWriter) (db.AIUsageStore, bool) {
	if us, ok := a.Store.(db.AIUsageStore); ok && a.multiShop() {
		return us, true
	}
	writeJSON(w, http.StatusNotImplemented, map[string]string{"error": "ai_requires_postgresql"})
	return nil, false
}

// handleAIUsage: GET /api/v1/ai/usage.
func (a *API) handleAIUsage(w http.ResponseWriter, r *http.Request) {
	us, ok := a.aiUsageStore(w)
	if !ok {
		return
	}
	now := time.Now()
	used, err := us.AIScansUsed(r.Context(), now)
	if err != nil {
		log.Printf("[ai] usage read failed")
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	writeJSON(w, http.StatusOK, struct {
		aiUsageOut
		Configured bool `json:"configured"`
	}{aiUsageBlock(db.ShopFrom(r.Context()), used, now), a.AI != nil})
}

func sniffImage(b []byte) string {
	switch {
	case len(b) >= 3 && b[0] == 0xFF && b[1] == 0xD8 && b[2] == 0xFF:
		return "image/jpeg"
	case len(b) >= 8 && string(b[:8]) == "\x89PNG\r\n\x1a\n":
		return "image/png"
	case len(b) >= 12 && string(b[:4]) == "RIFF" && string(b[8:12]) == "WEBP":
		return "image/webp"
	}
	return ""
}

func decodeB64(s string) ([]byte, error) {
	if strings.HasPrefix(s, "data:") {
		if i := strings.IndexByte(s, ','); i >= 0 {
			s = s[i+1:]
		}
	}
	s = strings.TrimSpace(s)
	if b, err := base64.StdEncoding.DecodeString(s); err == nil {
		return b, nil
	}
	return base64.RawStdEncoding.DecodeString(strings.TrimRight(s, "="))
}

// handleAIReceipt: POST /api/v1/ai/receipt. Stateless: images live only in this request's memory.
func (a *API) handleAIReceipt(w http.ResponseWriter, r *http.Request) {
	start := time.Now()
	shop := db.ShopFrom(r.Context())
	if a.AI == nil {
		writeJSON(w, http.StatusServiceUnavailable, map[string]string{"error": "ai_not_configured"})
		return
	}
	if !a.requireCloud(w, r) { // suspended / canceled subscription: 402 (the kassa keeps selling)
		aiLog(shop, start, ai.Usage{}, "subscription_required")
		return
	}
	us, ok := a.aiUsageStore(w)
	if !ok {
		return
	}
	if ok, wait := a.signup().push.take("ai:"+shop, aiPerMinute); !ok {
		aiLog(shop, start, ai.Usage{}, "rate_limited")
		tooManyRequests(w, wait)
		return
	}
	now := time.Now()
	used, err := us.AIScansUsed(r.Context(), now)
	if err != nil {
		aiLog(shop, start, ai.Usage{}, "usage_error")
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "internal server error"})
		return
	}
	if blk := aiUsageBlock(shop, used, now); used >= blk.ScansLimit {
		aiLog(shop, start, ai.Usage{}, "quota_exceeded")
		writeJSON(w, http.StatusTooManyRequests, map[string]any{"error": "ai_quota_exceeded", "usage": blk})
		return
	}

	// A photo upload over a mobile link outlives the server-wide 15 s read/write timeouts.
	rc := http.NewResponseController(w)
	_ = rc.SetReadDeadline(time.Now().Add(60 * time.Second))
	_ = rc.SetWriteDeadline(time.Now().Add(aiRequestTimeout + 20*time.Second))

	images, code, status := a.readAIImages(w, r)
	if images == nil {
		aiLog(shop, start, ai.Usage{}, code)
		writeJSON(w, status, map[string]string{"error": code})
		return
	}

	ctx, cancel := context.WithTimeout(r.Context(), aiRequestTimeout)
	defer cancel()
	raw, usage, err := a.AI.ExtractReceipt(ctx, images)
	images = nil // release the photos before post-processing
	if err != nil {
		switch {
		case errors.Is(err, ai.ErrNotConfigured):
			aiLog(shop, start, usage, "not_configured")
			writeJSON(w, http.StatusServiceUnavailable, map[string]string{"error": "ai_not_configured"})
		case errors.Is(err, ai.ErrRateLimited):
			aiLog(shop, start, usage, "provider_rate_limited")
			w.Header().Set("Retry-After", "30")
			writeJSON(w, http.StatusServiceUnavailable, map[string]string{"error": "ai_busy"})
		case errors.Is(err, ai.ErrTimeout):
			aiLog(shop, start, usage, "timeout")
			writeJSON(w, http.StatusGatewayTimeout, map[string]string{"error": "ai_timeout"})
		case errors.Is(err, ai.ErrBadOutput):
			aiLog(shop, start, usage, "bad_output")
			writeJSON(w, http.StatusBadGateway, map[string]string{"error": "ai_provider_failed"})
		default:
			aiLog(shop, start, usage, "provider_failed")
			writeJSON(w, http.StatusBadGateway, map[string]string{"error": "ai_provider_failed"})
		}
		return
	}

	// The provider call succeeded: this is a scan, whatever the receipt looks like.
	scans, err := us.AIRecordScan(db.WithShop(context.Background(), shop), now, usage.PromptTokens, usage.CompletionTokens)
	if err != nil {
		log.Printf("[ai] usage write failed shop=%s", aiShopTag(shop))
		scans = used + 1
	}

	rec := ai.Validate(raw, now)
	a.attachMatches(r.Context(), &rec)
	aiLog(shop, start, usage, "ok")
	writeJSON(w, http.StatusOK, aiReceiptOut{Receipt: rec, Usage: aiUsageBlock(shop, scans, now)})
}

// readAIImages decodes and validates the request. On failure images is nil and (code, status) say why.
func (a *API) readAIImages(w http.ResponseWriter, r *http.Request) (images []ai.Image, code string, status int) {
	r.Body = http.MaxBytesReader(w, r.Body, aiMaxBodyBytes)
	var in struct {
		Images  []aiImageIn `json:"images"`
		Consent string      `json:"consent"`
	}
	if err := json.NewDecoder(r.Body).Decode(&in); err != nil {
		var mbe *http.MaxBytesError
		if errors.As(err, &mbe) {
			return nil, "image_too_large", http.StatusBadRequest
		}
		return nil, "invalid_image", http.StatusBadRequest
	}
	// The photo goes to an external AI provider: the client must have recorded the user's informed consent (versioned, "ai-v1", ...).
	if !strings.HasPrefix(strings.TrimSpace(in.Consent), "ai-v") {
		return nil, "ai_consent_required", http.StatusBadRequest
	}
	switch {
	case len(in.Images) == 0:
		return nil, "invalid_image", http.StatusBadRequest
	case len(in.Images) > aiMaxImages:
		return nil, "too_many_images", http.StatusBadRequest
	}
	maxImg := a.aiMaxImage()
	out := make([]ai.Image, 0, len(in.Images))
	for _, im := range in.Images {
		if len(im.DataBase64) > base64.StdEncoding.EncodedLen(maxImg)+8 {
			return nil, "image_too_large", http.StatusBadRequest
		}
		data, err := decodeB64(im.DataBase64)
		if err != nil || len(data) == 0 {
			return nil, "invalid_image", http.StatusBadRequest
		}
		if len(data) > maxImg {
			return nil, "image_too_large", http.StatusBadRequest
		}
		mime := sniffImage(data)
		if mime == "" {
			return nil, "invalid_image", http.StatusBadRequest
		}
		out = append(out, ai.Image{Mime: mime, Data: data})
	}
	return out, "", 0
}

// attachMatches suggests this shop's products for every line. A catalog failure only drops the suggestions.
func (a *API) attachMatches(ctx context.Context, rec *ai.Receipt) {
	if len(rec.Items) == 0 {
		return
	}
	prods, err := a.Store.ListProducts(ctx, "", aiCatalogLimit) // shop-scoped by ctx
	if err != nil {
		log.Printf("[ai] catalog read failed shop=%s", aiShopTag(db.ShopFrom(ctx)))
		return
	}
	cands := make([]ai.Candidate, 0, len(prods))
	for _, p := range prods {
		pb := ""
		if p.PackBarcode != nil {
			pb = *p.PackBarcode
		}
		cands = append(cands, ai.Candidate{ID: p.ID, Name: p.Name, Barcode: p.Barcode, PackBarcode: pb, IsWeighed: p.IsWeighed})
	}
	ix := ai.NewIndex(cands)
	for i := range rec.Items {
		rec.Items[i].Matches = ix.Match(rec.Items[i].Name)
	}
}
