package handlers

import (
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/version"
)

// securityHeaders adds the response hardening headers. Cache-Control: no-store applies to the API (never the
// public docs page under /api/docs, which sets its own caching).
func securityHeaders(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		h := w.Header()
		h.Set("X-Content-Type-Options", "nosniff")
		h.Set("Referrer-Policy", "no-referrer")
		h.Set("X-Server-Version", version.Version)
		if strings.HasPrefix(r.URL.Path, "/api/v1/") {
			h.Set("Cache-Control", "no-store")
		}
		next.ServeHTTP(w, r)
	})
}

// logPath redacts license keys: /api/v1/admin/licenses/<key>/revoke is logged as /api/v1/admin/licenses/{key}/revoke.
func logPath(p string) string {
	const prefix = "/api/v1/admin/licenses/"
	if !strings.HasPrefix(p, prefix) {
		return p
	}
	rest := p[len(prefix):]
	if rest == "" {
		return p
	}
	if i := strings.IndexByte(rest, '/'); i >= 0 {
		return prefix + "{key}" + rest[i:]
	}
	return prefix + "{key}"
}

func tooManyRequests(w http.ResponseWriter, wait time.Duration) {
	w.Header().Set("Retry-After", strconv.Itoa(int(wait.Seconds())+1))
	writeJSON(w, http.StatusTooManyRequests, map[string]string{"error": "rate_limited"})
}
