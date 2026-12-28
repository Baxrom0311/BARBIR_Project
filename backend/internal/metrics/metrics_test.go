package metrics

import (
	"bytes"
	"math"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
	"time"
)

func render(t *testing.T, r *Registry, extra ...Family) string {
	t.Helper()
	var buf bytes.Buffer
	if err := r.Write(&buf, extra...); err != nil {
		t.Fatalf("Write: %v", err)
	}
	return buf.String()
}

func TestFamilyExactFormat(t *testing.T) {
	got := render(t, nil, Family{
		Name:    "demo_total",
		Help:    "Line one\nback\\slash",
		Type:    "counter",
		Samples: []Sample{
			{Labels: []Label{{Name: "k", Value: "b"}}, Value: 2},
			{Labels: []Label{{Name: "k", Value: "a \"q\" \\ \n"}}, Value: 0.5},
		},
	}, Family{Name: "empty", Help: "never rendered", Type: "gauge"}, gauge("plain", "no labels", math.Inf(1)))

	want := "# HELP demo_total Line one\\nback\\\\slash\n" +
		"# TYPE demo_total counter\n" +
		"demo_total{k=\"a \\\"q\\\" \\\\ \\n\"} 0.5\n" +
		"demo_total{k=\"b\"} 2\n" +
		"# HELP plain no labels\n" +
		"# TYPE plain gauge\n" +
		"plain +Inf\n"
	if got != want {
		t.Fatalf("output mismatch\n--- got ---\n%s\n--- want ---\n%s", got, want)
	}
}

func TestFormatValue(t *testing.T) {
	for v, want := range map[float64]string{
		0:          "0",
		2:          "2",
		1767225600: "1767225600",
		0.75:       "0.75",
		0.005:      "0.005",
		2.5:        "2.5",
		math.NaN(): "NaN",
	} {
		if got := formatValue(v); got != want {
			t.Errorf("formatValue(%v) = %q, want %q", v, got, want)
		}
	}
	if got := formatValue(math.Inf(-1)); got != "-Inf" {
		t.Errorf("formatValue(-Inf) = %q", got)
	}
}

func TestRegistryCountersAndHistogram(t *testing.T) {
	r := New("1.2.3")
	r.ObserveRequest("GET", "/health", 200, 250*time.Millisecond)
	r.ObserveRequest("GET", "/health", 200, 500*time.Millisecond)
	r.ObserveRequest("BREW", "unmatched", 404, 0)
	r.AddSyncEvents("accepted", 3)
	r.AddSyncEvents("rejected", 1)
	r.AddSyncEvents("accepted", 0)

	out := render(t, r)
	for _, line := range []string{
		`baribiz_build_info{version="1.2.3"} 1`,
		`baribiz_http_requests_total{method="GET",route="/health",code="200"} 2`,
		`baribiz_http_requests_total{method="OTHER",route="unmatched",code="404"} 1`,
		`baribiz_http_request_duration_seconds_bucket{method="GET",route="/health",le="0.1"} 0`,
		`baribiz_http_request_duration_seconds_bucket{method="GET",route="/health",le="0.25"} 1`,
		`baribiz_http_request_duration_seconds_bucket{method="GET",route="/health",le="0.5"} 2`,
		`baribiz_http_request_duration_seconds_bucket{method="GET",route="/health",le="10"} 2`,
		`baribiz_http_request_duration_seconds_bucket{method="GET",route="/health",le="+Inf"} 2`,
		`baribiz_http_request_duration_seconds_sum{method="GET",route="/health"} 0.75`,
		`baribiz_http_request_duration_seconds_count{method="GET",route="/health"} 2`,
		`baribiz_http_request_duration_seconds_bucket{method="OTHER",route="unmatched",le="0.005"} 1`,
		`baribiz_sync_events_total{outcome="accepted"} 3`,
		`baribiz_sync_events_total{outcome="failed"} 0`,
		`baribiz_sync_events_total{outcome="rejected"} 1`,
		"# TYPE baribiz_http_request_duration_seconds histogram",
		"# TYPE baribiz_http_requests_total counter",
	} {
		if !strings.Contains(out, line+"\n") {
			t.Errorf("missing line %q in\n%s", line, out)
		}
	}
	checkExposition(t, out)
}

func TestNilRegistryIsNoop(t *testing.T) {
	var r *Registry
	r.ObserveRequest("GET", "/x", 200, time.Second)
	r.AddSyncEvents("accepted", 5)
	if out := render(t, r); out != "" {
		t.Fatalf("nil registry rendered %q", out)
	}
}

func TestBackupFamily(t *testing.T) {
	dir := t.TempDir()
	write := func(name, body string) {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	write("daily.last_success", "1767225600\n")
	write("restore_drill.last_success", " 1767000000 ")
	write("offsite.last_success", "yesterday")
	write("BAD.last_success", "1767225600")
	write("notes.txt", "1767225600")
	write("huge.last_success", strings.Repeat("1", 200))
	if err := os.Mkdir(filepath.Join(dir, "dir.last_success"), 0o700); err != nil {
		t.Fatal(err)
	}

	out := render(t, nil, BackupFamily(dir))
	want := "# HELP baribiz_backup_last_success_timestamp_seconds Unix time of the last successful backup run by kind, read from the status files of the backup scripts.\n" +
		"# TYPE baribiz_backup_last_success_timestamp_seconds gauge\n" +
		"baribiz_backup_last_success_timestamp_seconds{kind=\"daily\"} 1767225600\n" +
		"baribiz_backup_last_success_timestamp_seconds{kind=\"restore_drill\"} 1767000000\n"
	if out != want {
		t.Fatalf("got\n%s\nwant\n%s", out, want)
	}

	if f := BackupFamily(filepath.Join(dir, "missing")); len(f.Samples) != 0 {
		t.Fatalf("missing dir gave samples: %+v", f.Samples)
	}
	if f := BackupFamily(""); len(f.Samples) != 0 {
		t.Fatalf("empty dir setting gave samples: %+v", f.Samples)
	}
}

func TestPoolAndArchiverFamilies(t *testing.T) {
	out := render(t, nil, PoolFamilies(PoolStats{TotalConns: 4, AcquiredConns: 1, IdleConns: 3, MaxConns: 10, AcquireCount: 42, AcquireDuration: 1500 * time.Millisecond})...)
	for _, line := range []string{
		"baribiz_db_pool_total_conns 4",
		"baribiz_db_pool_acquired_conns 1",
		"baribiz_db_pool_idle_conns 3",
		"baribiz_db_pool_max_conns 10",
		"baribiz_db_pool_acquire_total 42",
		"baribiz_db_pool_acquire_duration_seconds_total 1.5",
		"# TYPE baribiz_db_pool_acquire_total counter",
		"# TYPE baribiz_db_pool_idle_conns gauge",
	} {
		if !strings.Contains(out, line+"\n") {
			t.Errorf("missing %q in\n%s", line, out)
		}
	}
	checkExposition(t, out)

	never := render(t, nil, ArchiverFamilies(ArchiverStats{})...)
	if strings.Contains(never, "timestamp") {
		t.Errorf("archiver without history must not render timestamps:\n%s", never)
	}
	full := render(t, nil, ArchiverFamilies(ArchiverStats{ArchivedCount: 7, FailedCount: 1, LastArchivedUnix: 1767225600, LastFailedUnix: 1767000000})...)
	for _, line := range []string{
		"baribiz_pg_wal_archived_total 7",
		"baribiz_pg_wal_archive_failed_total 1",
		"baribiz_pg_wal_last_archived_timestamp_seconds 1767225600",
		"baribiz_pg_wal_last_failed_timestamp_seconds 1767000000",
	} {
		if !strings.Contains(full, line+"\n") {
			t.Errorf("missing %q in\n%s", line, full)
		}
	}
	checkExposition(t, full)
}

var (
	sampleLine = regexp.MustCompile(`^([a-zA-Z_:][a-zA-Z0-9_:]*)(\{[a-zA-Z_][a-zA-Z0-9_]*="(?:[^"\\]|\\.)*"(?:,[a-zA-Z_][a-zA-Z0-9_]*="(?:[^"\\]|\\.)*")*\})? (\S+)$`)
	typeLine   = regexp.MustCompile(`^# TYPE ([a-zA-Z_:][a-zA-Z0-9_:]*) (counter|gauge|histogram)$`)
)

// checkExposition is a small structural parser of the text format: every sample belongs to the family whose
// TYPE line came just before it, every family has HELP then TYPE, and no family is declared twice.
func checkExposition(t *testing.T, out string) {
	t.Helper()
	if !strings.HasSuffix(out, "\n") {
		t.Fatalf("output must end with a newline")
	}
	declared := map[string]bool{}
	current, currentType, lastHelp := "", "", ""
	for i, line := range strings.Split(strings.TrimSuffix(out, "\n"), "\n") {
		switch {
		case strings.HasPrefix(line, "# HELP "):
			lastHelp = strings.SplitN(strings.TrimPrefix(line, "# HELP "), " ", 2)[0]
		case strings.HasPrefix(line, "# TYPE "):
			m := typeLine.FindStringSubmatch(line)
			if m == nil {
				t.Fatalf("line %d: bad TYPE line %q", i+1, line)
			}
			if m[1] != lastHelp {
				t.Fatalf("line %d: TYPE %s without HELP just before it", i+1, m[1])
			}
			if declared[m[1]] {
				t.Fatalf("line %d: family %s declared twice", i+1, m[1])
			}
			declared[m[1]] = true
			current, currentType = m[1], m[2]
		default:
			m := sampleLine.FindStringSubmatch(line)
			if m == nil {
				t.Fatalf("line %d: bad sample line %q", i+1, line)
			}
			name := m[1]
			ok := name == current
			if currentType == "histogram" {
				ok = name == current+"_bucket" || name == current+"_sum" || name == current+"_count"
			}
			if !ok {
				t.Fatalf("line %d: sample %s outside its family (current %s)", i+1, name, current)
			}
		}
	}
}
