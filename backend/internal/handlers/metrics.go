package handlers

import (
	"bytes"
	"context"
	"crypto/subtle"
	"net/http"
	"strings"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"

	"github.com/Vafoyev/baribr-backend/internal/metrics"
	"github.com/Vafoyev/baribr-backend/internal/version"
)

// MinMetricsTokenLen is the shortest accepted METRICS_TOKEN. A shorter token keeps /metrics closed to
// everyone (fail closed), the same way LICENSE_ADMIN_TOKEN works.
const MinMetricsTokenLen = 24

// archiverQueryTimeout bounds the pg_stat_archiver read of one scrape.
const archiverQueryTimeout = 2 * time.Second

// unmatchedRoute is the route label of requests that matched no registered pattern (404/405 from the mux).
const unmatchedRoute = "unmatched"

// archiverSQL reads the WAL archiver state: the continuous backup (archive_command) is healthy while
// last_archived_time keeps moving and failed_count stays flat. The view is readable by every role.
const archiverSQL = `SELECT archived_count, failed_count,
	COALESCE(EXTRACT(EPOCH FROM last_archived_time), 0)::float8,
	COALESCE(EXTRACT(EPOCH FROM last_failed_time), 0)::float8
FROM pg_stat_archiver`

type routeCtxKey struct{}

// routeHolder carries the matched route pattern from the per-route wrapper back to metricsMiddleware.
type routeHolder struct{ route string }

// metricsRegistry returns the registry, creating it on first use (tests build API values without one).
func (a *API) metricsRegistry() *metrics.Registry {
	a.metricsInit.Do(func() {
		if a.Metrics == nil {
			a.Metrics = metrics.New(version.Version)
		}
	})
	return a.Metrics
}

// routeLabel turns a mux pattern ("GET /api/v1/shifts/{id}") into the route label ("/api/v1/shifts/{id}").
// The label is the pattern, never the request path, so ids and shop names never become label values.
func routeLabel(pattern string) string {
	if _, path, ok := strings.Cut(pattern, " "); ok {
		pattern = path
	}
	if pattern == "/{$}" {
		return "/"
	}
	return pattern
}

// withRoute records the route pattern of the matched handler for metricsMiddleware.
func withRoute(pattern string, h func(http.ResponseWriter, *http.Request)) func(http.ResponseWriter, *http.Request) {
	route := routeLabel(pattern)
	return func(w http.ResponseWriter, r *http.Request) {
		if rh, ok := r.Context().Value(routeCtxKey{}).(*routeHolder); ok {
			rh.route = route
		}
		h(w, r)
	}
}

// statusRecorder remembers the status code written by the handler chain.
type statusRecorder struct {
	http.ResponseWriter
	status int
}

func (s *statusRecorder) WriteHeader(code int) {
	if s.status == 0 && code >= 200 {
		s.status = code
	}
	s.ResponseWriter.WriteHeader(code)
}

func (s *statusRecorder) Write(b []byte) (int, error) {
	if s.status == 0 {
		s.status = http.StatusOK
	}
	return s.ResponseWriter.Write(b)
}

// Unwrap lets http.NewResponseController reach the real connection (per-request deadlines).
func (s *statusRecorder) Unwrap() http.ResponseWriter { return s.ResponseWriter }

func (s *statusRecorder) code() int {
	if s.status == 0 {
		return http.StatusOK
	}
	return s.status
}

// metricsMiddleware is the outermost layer: it counts every request (including panics turned into 500 by
// recoverMiddleware and requests no route matched) by method, route pattern and status, with its latency.
func (a *API) metricsMiddleware(next http.Handler) http.Handler {
	reg := a.metricsRegistry()
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		start := time.Now()
		rh := &routeHolder{}
		rec := &statusRecorder{ResponseWriter: w}
		next.ServeHTTP(rec, r.WithContext(context.WithValue(r.Context(), routeCtxKey{}, rh)))
		route := rh.route
		if route == "" {
			route = unmatchedRoute
		}
		reg.ObserveRequest(r.Method, route, rec.code(), time.Since(start))
	})
}

// metricsAllowed: with METRICS_TOKEN set, only "Authorization: Bearer <token>" gets in (from anywhere).
// Without it, only a direct loopback request does (see isLoopbackRequest: never behind a trusted proxy,
// never with forwarding headers, Host must be localhost).
func (a *API) metricsAllowed(r *http.Request) bool {
	if want := strings.TrimSpace(a.MetricsToken); want != "" {
		if len(want) < MinMetricsTokenLen {
			return false
		}
		got, ok := strings.CutPrefix(r.Header.Get("Authorization"), "Bearer ")
		return ok && subtle.ConstantTimeCompare([]byte(strings.TrimSpace(got)), []byte(want)) == 1
	}
	return a.isLoopbackRequest(r)
}

// handleMetrics serves GET /metrics in the Prometheus text format. A caller that is not allowed gets 401
// when a token is configured and 404 otherwise (the endpoint stays invisible from the internet).
func (a *API) handleMetrics(w http.ResponseWriter, r *http.Request) {
	if !a.metricsAllowed(r) {
		if strings.TrimSpace(a.MetricsToken) != "" {
			w.Header().Set("WWW-Authenticate", `Bearer realm="metrics"`)
			writeJSON(w, http.StatusUnauthorized, map[string]string{"error": "unauthorized"})
			return
		}
		http.NotFound(w, r)
		return
	}
	extra := a.poolFamilies()
	extra = append(extra, a.archiverFamilies(r.Context())...)
	extra = append(extra, metrics.BackupFamily(a.BackupStatusDir))

	var buf bytes.Buffer
	if err := a.metricsRegistry().Write(&buf, extra...); err != nil {
		writeJSON(w, http.StatusInternalServerError, map[string]string{"error": "metrics_failed"})
		return
	}
	w.Header().Set("Content-Type", metrics.ContentType)
	w.Header().Set("Cache-Control", "no-store")
	_, _ = w.Write(buf.Bytes())
}

// poolProvider is implemented by the PostgreSQL store (db.Store); the JSON-file store has no pool.
type poolProvider interface{ Pool() *pgxpool.Pool }

func (a *API) pgPool() *pgxpool.Pool {
	pp, ok := a.Store.(poolProvider)
	if !ok {
		return nil
	}
	return pp.Pool()
}

// appPoolProvider exposes the request pool (db.Store.AppPool); Pool() is the small platform pool.
type appPoolProvider interface{ AppPool() *pgxpool.Pool }

func (a *API) poolFamilies() []metrics.Family {
	var p *pgxpool.Pool
	if ap, ok := a.Store.(appPoolProvider); ok {
		p = ap.AppPool()
	} else {
		p = a.pgPool()
	}
	if p == nil {
		return nil
	}
	st := p.Stat()
	return metrics.PoolFamilies(metrics.PoolStats{
		TotalConns:           int64(st.TotalConns()),
		AcquiredConns:        int64(st.AcquiredConns()),
		IdleConns:            int64(st.IdleConns()),
		MaxConns:             int64(st.MaxConns()),
		ConstructingConns:    int64(st.ConstructingConns()),
		AcquireCount:         st.AcquireCount(),
		EmptyAcquireCount:    st.EmptyAcquireCount(),
		CanceledAcquireCount: st.CanceledAcquireCount(),
		AcquireDuration:      st.AcquireDuration(),
	})
}

// archiverFamilies reads pg_stat_archiver. Any error (no PostgreSQL, timeout) leaves the families out, so
// an alert on absent(baribiz_pg_wal_archived_total) also catches a broken scrape of this part.
func (a *API) archiverFamilies(ctx context.Context) []metrics.Family {
	p := a.pgPool()
	if p == nil {
		return nil
	}
	ctx, cancel := context.WithTimeout(ctx, archiverQueryTimeout)
	defer cancel()
	var s metrics.ArchiverStats
	if err := p.QueryRow(ctx, archiverSQL).Scan(&s.ArchivedCount, &s.FailedCount, &s.LastArchivedUnix, &s.LastFailedUnix); err != nil {
		return nil
	}
	return metrics.ArchiverFamilies(s)
}
