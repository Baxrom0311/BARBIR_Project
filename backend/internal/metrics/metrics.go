// Package metrics renders the server's Prometheus metrics in the text exposition format (version 0.0.4)
// without the client_golang dependency. It holds only what the server needs: request counters, one latency
// histogram family, sync event counters, and gauge or counter families computed at scrape time (database
// pool, WAL archiver, backup status files). The output order is stable, so tests can compare it exactly.
package metrics

import (
	"bufio"
	"io"
	"math"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"
)

// ContentType is the Content-Type of the text exposition format.
const ContentType = "text/plain; version=0.0.4; charset=utf-8"

// BackupStatusSuffix is the suffix of the status files the backup scripts write: <dir>/<kind>.last_success
// holds the Unix time (seconds) of the last successful run of that kind (daily, offsite, basebackup, ...).
const BackupStatusSuffix = ".last_success"

// maxBackupStatusBytes caps the size of one status file (a Unix time is about 10 bytes).
const maxBackupStatusBytes = 64

// LatencyBuckets are the upper bounds, in seconds, of the HTTP latency histogram.
var LatencyBuckets = []float64{0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1, 2.5, 5, 10}

// SyncOutcomes are the outcome label values of baribiz_sync_events_total. They are always rendered, with 0
// before the first push, so rate() works from the start.
var SyncOutcomes = []string{"accepted", "rejected", "failed"}

var (
	labelEscaper = strings.NewReplacer(`\`, `\\`, `"`, `\"`, "\n", `\n`)
	helpEscaper  = strings.NewReplacer(`\`, `\\`, "\n", `\n`)
)

// Label is one name="value" pair.
type Label struct {
	Name  string
	Value string
}

// Sample is one line of a family: its labels (may be empty) and its value.
type Sample struct {
	Labels []Label
	Value  float64
}

// Family is a gauge or counter family. Type is "gauge" or "counter". A family without samples is not
// rendered at all, so a missing source shows up as an absent metric.
type Family struct {
	Name    string
	Help    string
	Type    string
	Samples []Sample
}

type requestKey struct {
	method string
	route  string
	code   int
}

type latencyKey struct {
	method string
	route  string
}

// histogram keeps cumulative bucket counts: buckets[i] counts observations <= LatencyBuckets[i].
type histogram struct {
	buckets []uint64
	sum     float64
	count   uint64
}

// Registry holds the counters updated by the request path. Create it with New. Every method of a nil
// *Registry is a no-op, so code paths without metrics (unit tests that call a handler directly) need no checks.
type Registry struct {
	mu         sync.Mutex
	requests   map[requestKey]uint64
	latency    map[latencyKey]*histogram
	syncEvents map[string]uint64
	started    time.Time
	version    string
}

// New returns an empty registry. version is rendered in baribiz_build_info.
func New(version string) *Registry {
	r := &Registry{
		requests:   map[requestKey]uint64{},
		latency:    map[latencyKey]*histogram{},
		syncEvents: map[string]uint64{},
		started:    time.Now(),
		version:    version,
	}
	for _, o := range SyncOutcomes {
		r.syncEvents[o] = 0
	}
	return r
}

// normalizeMethod keeps the label set bounded: unknown methods (anyone can send any token) become OTHER.
func normalizeMethod(m string) string {
	switch m {
	case "GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS":
		return m
	}
	return "OTHER"
}

// ObserveRequest counts one finished HTTP request. route must come from a bounded set (the registered
// route patterns, or "unmatched"), never from the raw URL path, which would carry ids and shop names.
func (r *Registry) ObserveRequest(method, route string, code int, d time.Duration) {
	if r == nil {
		return
	}
	method = normalizeMethod(method)
	if code < 100 || code > 999 {
		code = 0
	}
	secs := d.Seconds()
	if secs < 0 {
		secs = 0
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	r.requests[requestKey{method: method, route: route, code: code}]++
	lk := latencyKey{method: method, route: route}
	h := r.latency[lk]
	if h == nil {
		h = &histogram{buckets: make([]uint64, len(LatencyBuckets))}
		r.latency[lk] = h
	}
	for i, ub := range LatencyBuckets {
		if secs <= ub {
			h.buckets[i]++
		}
	}
	h.sum += secs
	h.count++
}

// AddSyncEvents adds n events with the given outcome (one of SyncOutcomes) to baribiz_sync_events_total.
func (r *Registry) AddSyncEvents(outcome string, n int) {
	if r == nil || n <= 0 {
		return
	}
	r.mu.Lock()
	r.syncEvents[outcome] += uint64(n)
	r.mu.Unlock()
}

// Write renders every metric of the registry followed by the extra families computed by the caller.
func (r *Registry) Write(w io.Writer, extra ...Family) error {
	bw := bufio.NewWriter(w)
	if r != nil {
		fams, hist := r.snapshot()
		for _, f := range fams[:len(fams)-1] {
			writeFamily(bw, f)
		}
		writeHistogram(bw, hist)
		writeFamily(bw, fams[len(fams)-1])
	}
	for _, f := range extra {
		writeFamily(bw, f)
	}
	return bw.Flush()
}

type histSample struct {
	labels []Label
	h      histogram
}

// snapshot copies the registry under the lock. The last family returned is the sync event counter, which
// Write renders after the histogram.
func (r *Registry) snapshot() ([]Family, []histSample) {
	r.mu.Lock()
	defer r.mu.Unlock()

	info := Family{
		Name:    "baribiz_build_info",
		Help:    "Build information of the running server; the value is always 1.",
		Type:    "gauge",
		Samples: []Sample{{Labels: []Label{{Name: "version", Value: r.version}}, Value: 1}},
	}
	start := Family{
		Name:    "baribiz_process_start_time_seconds",
		Help:    "Unix time at which the server process started.",
		Type:    "gauge",
		Samples: []Sample{{Value: float64(r.started.Unix())}},
	}
	reqs := Family{
		Name: "baribiz_http_requests_total",
		Help: "HTTP requests by method, route pattern and status code.",
		Type: "counter",
	}
	for k, v := range r.requests {
		reqs.Samples = append(reqs.Samples, Sample{
			Labels: []Label{{Name: "method", Value: k.method}, {Name: "route", Value: k.route}, {Name: "code", Value: strconv.Itoa(k.code)}},
			Value:  float64(v),
		})
	}
	events := Family{
		Name: "baribiz_sync_events_total",
		Help: "Events received by POST /api/v1/sync/push by outcome (accepted, rejected, failed = batch error).",
		Type: "counter",
	}
	for o, v := range r.syncEvents {
		events.Samples = append(events.Samples, Sample{Labels: []Label{{Name: "outcome", Value: o}}, Value: float64(v)})
	}

	hist := make([]histSample, 0, len(r.latency))
	for k, h := range r.latency {
		cp := histogram{buckets: append([]uint64(nil), h.buckets...), sum: h.sum, count: h.count}
		hist = append(hist, histSample{labels: []Label{{Name: "method", Value: k.method}, {Name: "route", Value: k.route}}, h: cp})
	}
	sort.Slice(hist, func(i, j int) bool { return renderLabels(hist[i].labels) < renderLabels(hist[j].labels) })
	return []Family{info, start, reqs, events}, hist
}

const latencyName = "baribiz_http_request_duration_seconds"

func writeHistogram(w *bufio.Writer, hist []histSample) {
	if len(hist) == 0 {
		return
	}
	writeHeader(w, latencyName, "HTTP request latency by method and route pattern.", "histogram")
	for _, s := range hist {
		for i, ub := range LatencyBuckets {
			writeLine(w, latencyName+"_bucket", withLabel(s.labels, "le", formatValue(ub)), float64(s.h.buckets[i]))
		}
		writeLine(w, latencyName+"_bucket", withLabel(s.labels, "le", "+Inf"), float64(s.h.count))
		writeLine(w, latencyName+"_sum", s.labels, s.h.sum)
		writeLine(w, latencyName+"_count", s.labels, float64(s.h.count))
	}
}

func withLabel(labels []Label, name, value string) []Label {
	out := make([]Label, 0, len(labels)+1)
	out = append(out, labels...)
	return append(out, Label{Name: name, Value: value})
}

func writeFamily(w *bufio.Writer, f Family) {
	if len(f.Samples) == 0 {
		return
	}
	samples := append([]Sample(nil), f.Samples...)
	sort.SliceStable(samples, func(i, j int) bool {
		return renderLabels(samples[i].Labels) < renderLabels(samples[j].Labels)
	})
	writeHeader(w, f.Name, f.Help, f.Type)
	for _, s := range samples {
		writeLine(w, f.Name, s.Labels, s.Value)
	}
}

func writeHeader(w *bufio.Writer, name, help, typ string) {
	w.WriteString("# HELP " + name + " " + helpEscaper.Replace(help) + "\n")
	w.WriteString("# TYPE " + name + " " + typ + "\n")
}

func writeLine(w *bufio.Writer, name string, labels []Label, v float64) {
	w.WriteString(name + renderLabels(labels) + " " + formatValue(v) + "\n")
}

func renderLabels(labels []Label) string {
	if len(labels) == 0 {
		return ""
	}
	var b strings.Builder
	b.WriteByte('{')
	for i, l := range labels {
		if i > 0 {
			b.WriteByte(',')
		}
		b.WriteString(l.Name)
		b.WriteString(`="`)
		b.WriteString(labelEscaper.Replace(l.Value))
		b.WriteByte('"')
	}
	b.WriteByte('}')
	return b.String()
}

func formatValue(v float64) string {
	switch {
	case math.IsInf(v, 1):
		return "+Inf"
	case math.IsInf(v, -1):
		return "-Inf"
	case math.IsNaN(v):
		return "NaN"
	}
	if v == math.Trunc(v) && math.Abs(v) < 1e15 {
		// Counters and Unix times stay plain integers ("1767225600", not "1.7672256e+09").
		return strconv.FormatFloat(v, 'f', -1, 64)
	}
	return strconv.FormatFloat(v, 'g', -1, 64)
}

func gauge(name, help string, v float64) Family {
	return Family{Name: name, Help: help, Type: "gauge", Samples: []Sample{{Value: v}}}
}

func counter(name, help string, v float64) Family {
	return Family{Name: name, Help: help, Type: "counter", Samples: []Sample{{Value: v}}}
}

// PoolStats is a copy of the database pool statistics (pgxpool.Stat), kept free of the pgx types.
type PoolStats struct {
	TotalConns           int64
	AcquiredConns        int64
	IdleConns            int64
	MaxConns             int64
	ConstructingConns    int64
	AcquireCount         int64
	EmptyAcquireCount    int64
	CanceledAcquireCount int64
	AcquireDuration      time.Duration
}

// PoolFamilies renders the database pool statistics.
func PoolFamilies(s PoolStats) []Family {
	return []Family{
		gauge("baribiz_db_pool_total_conns", "Connections currently in the pool (idle, in use and being opened).", float64(s.TotalConns)),
		gauge("baribiz_db_pool_acquired_conns", "Connections currently in use.", float64(s.AcquiredConns)),
		gauge("baribiz_db_pool_idle_conns", "Idle connections in the pool.", float64(s.IdleConns)),
		gauge("baribiz_db_pool_max_conns", "Maximum size of the pool.", float64(s.MaxConns)),
		gauge("baribiz_db_pool_constructing_conns", "Connections being opened right now.", float64(s.ConstructingConns)),
		counter("baribiz_db_pool_acquire_total", "Successful connection acquires.", float64(s.AcquireCount)),
		counter("baribiz_db_pool_empty_acquire_total", "Acquires that had to wait because no idle connection was free.", float64(s.EmptyAcquireCount)),
		counter("baribiz_db_pool_canceled_acquire_total", "Acquires canceled by their context before a connection was free.", float64(s.CanceledAcquireCount)),
		counter("baribiz_db_pool_acquire_duration_seconds_total", "Total time spent waiting for connections.", s.AcquireDuration.Seconds()),
	}
}

// ArchiverStats is one row of pg_stat_archiver. A zero Unix time means "never".
type ArchiverStats struct {
	ArchivedCount    int64
	FailedCount      int64
	LastArchivedUnix float64
	LastFailedUnix   float64
}

// ArchiverFamilies renders the WAL archiver state (continuous backup). The timestamps are left out while
// PostgreSQL has never archived (or never failed), so absent() and time() alerts stay meaningful.
func ArchiverFamilies(s ArchiverStats) []Family {
	fams := []Family{
		counter("baribiz_pg_wal_archived_total", "WAL segments archived successfully since the statistics were reset.", float64(s.ArchivedCount)),
		counter("baribiz_pg_wal_archive_failed_total", "Failed WAL archive attempts since the statistics were reset.", float64(s.FailedCount)),
	}
	if s.LastArchivedUnix > 0 {
		fams = append(fams, gauge("baribiz_pg_wal_last_archived_timestamp_seconds", "Unix time of the last successfully archived WAL segment.", s.LastArchivedUnix))
	}
	if s.LastFailedUnix > 0 {
		fams = append(fams, gauge("baribiz_pg_wal_last_failed_timestamp_seconds", "Unix time of the last failed WAL archive attempt.", s.LastFailedUnix))
	}
	return fams
}

// validKind accepts short lowercase status kinds such as daily, offsite, basebackup, restore_drill.
func validKind(k string) bool {
	if k == "" || len(k) > 32 {
		return false
	}
	for _, c := range k {
		switch {
		case 'a' <= c && c <= 'z', '0' <= c && c <= '9', c == '_', c == '-':
		default:
			return false
		}
	}
	return true
}

// BackupFamily reads every <kind>.last_success file in dir. Missing, oversized or malformed files are
// skipped; a missing or empty dir gives a family without samples, which is not rendered (alert on absent()).
func BackupFamily(dir string) Family {
	f := Family{
		Name: "baribiz_backup_last_success_timestamp_seconds",
		Help: "Unix time of the last successful backup run by kind, read from the status files of the backup scripts.",
		Type: "gauge",
	}
	if strings.TrimSpace(dir) == "" {
		return f
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		return f
	}
	for _, e := range entries {
		name := e.Name()
		if e.IsDir() || !strings.HasSuffix(name, BackupStatusSuffix) {
			continue
		}
		kind := strings.TrimSuffix(name, BackupStatusSuffix)
		if !validKind(kind) {
			continue
		}
		info, err := e.Info()
		if err != nil || !info.Mode().IsRegular() || info.Size() > maxBackupStatusBytes {
			continue
		}
		data, err := os.ReadFile(filepath.Join(dir, name))
		if err != nil {
			continue
		}
		ts, err := strconv.ParseInt(strings.TrimSpace(string(data)), 10, 64)
		if err != nil || ts <= 0 {
			continue
		}
		f.Samples = append(f.Samples, Sample{Labels: []Label{{Name: "kind", Value: kind}}, Value: float64(ts)})
	}
	return f
}
