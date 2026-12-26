package handlers

import (
	"strings"
	"testing"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

func TestPullIncludeSelfLocalStore(t *testing.T) {
	_, h := pullAPI(t)
	tok := "secret-token"
	pushEvents(t, h, tok, "kassa-a", debtEv("e1"), debtEv("e2"))
	pushEvents(t, h, tok, "kassa-b", debtEv("e3"))

	if got := pull(t, h, tok, "kassa-a", "?cursor=0"); len(got.Events) != 1 {
		t.Fatalf("default pull must exclude own events: %d", len(got.Events))
	}
	if got := pull(t, h, tok, "kassa-a", "?cursor=0&include_self=0"); len(got.Events) != 1 {
		t.Fatalf("include_self=0 must exclude own events: %d", len(got.Events))
	}
	for _, q := range []string{"?cursor=0&include_self=1", "?cursor=0&include_self=true"} {
		if got := pull(t, h, tok, "kassa-a", q); len(got.Events) != 3 {
			t.Fatalf("%s: want all 3 events, got %d", q, len(got.Events))
		}
	}
}

func TestHeartbeatKassaNoReportNeedPostgres(t *testing.T) {
	_, h := pullAPI(t)
	rec := devReq(h, "POST", "/api/v1/heartbeat", "secret-token", "kassa-a", []byte(`{"version":"1.0"}`), nil)
	if rec.Code != 501 {
		t.Fatalf("heartbeat on local store: %d %s", rec.Code, rec.Body)
	}
	rec = devReq(h, "POST", "/api/v1/devices/kassa-no", "secret-token", "kassa-a", nil, nil)
	if rec.Code != 501 {
		t.Fatalf("kassa-no on local store: %d %s", rec.Code, rec.Body)
	}
	rec = devReq(h, "GET", "/api/v1/reports/today", "secret-token", "", nil, nil)
	if rec.Code != 501 {
		t.Fatalf("report on local store: %d %s", rec.Code, rec.Body)
	}
	for _, p := range []string{"/api/v1/heartbeat", "/api/v1/devices/kassa-no"} {
		if rec := devReq(h, "POST", p, "wrong", "kassa-a", []byte(`{}`), nil); rec.Code != 401 {
			t.Fatalf("%s without a valid token: %d", p, rec.Code)
		}
	}
	if rec := devReq(h, "GET", "/api/v1/reports/today", "", "", nil, nil); rec.Code != 401 {
		t.Fatalf("report without token: %d", rec.Code)
	}
}

func TestSanitizeHeartbeat(t *testing.T) {
	notOK := false
	hb := sanitizeHeartbeat(models.DeviceHeartbeat{
		LastSeen: "client", Version: " 1.2.3\x00 ", Pending: -4, Failed: -1, KassaNo: 5000,
		LastBackupAt: strings.Repeat("x", 100), QuickCheckOK: &notOK,
	})
	if hb.LastSeen != "" || hb.Version != "1.2.3" || hb.Pending != 0 || hb.Failed != 0 || hb.KassaNo != 0 ||
		len(hb.LastBackupAt) != 40 || hb.QuickCheckOK == nil || *hb.QuickCheckOK {
		t.Fatalf("sanitize: %+v", hb)
	}
}

// 2026-12-26 08:00 UTC = 13:00 Tashkent (working hours); 20:00 UTC = 01:00 Tashkent next day (night).
var (
	hbDay   = time.Date(2026, 12, 26, 8, 0, 0, 0, time.UTC)
	hbNight = time.Date(2026, 12, 26, 20, 0, 0, 0, time.UTC)
)

func hbAt(t time.Time, mod func(*models.DeviceHeartbeat)) models.DeviceHeartbeat {
	hb := models.DeviceHeartbeat{LastSeen: t.UTC().Format(time.RFC3339), KassaNo: 2}
	if mod != nil {
		mod(&hb)
	}
	return hb
}

func TestHeartbeatProblems(t *testing.T) {
	bad := false
	good := true
	cases := []struct {
		name string
		now  time.Time
		hb   models.DeviceHeartbeat
		want int
	}{
		{"healthy", hbDay, hbAt(hbDay.Add(-5*time.Minute), nil), 0},
		{"silent 31 min in working hours", hbDay, hbAt(hbDay.Add(-31*time.Minute), nil), 1},
		{"silent 29 min", hbDay, hbAt(hbDay.Add(-29*time.Minute), nil), 0},
		{"silent at night is fine", hbNight, hbAt(hbNight.Add(-3*time.Hour), nil), 0},
		{"switched off for days is not reported", hbDay, hbAt(hbDay.Add(-48*time.Hour), nil), 0},
		{"failed events", hbDay, hbAt(hbDay, func(h *models.DeviceHeartbeat) { h.Failed = 3 }), 1},
		{"quick_check false", hbDay, hbAt(hbDay, func(h *models.DeviceHeartbeat) { h.QuickCheckOK = &bad }), 1},
		{"quick_check true", hbDay, hbAt(hbDay, func(h *models.DeviceHeartbeat) { h.QuickCheckOK = &good }), 0},
		{"everything wrong", hbDay, hbAt(hbDay.Add(-2*time.Hour), func(h *models.DeviceHeartbeat) { h.Failed = 1; h.QuickCheckOK = &bad }), 3},
	}
	for _, c := range cases {
		if got := heartbeatProblems("dev", c.hb, c.now); len(got) != c.want {
			t.Errorf("%s: want %d problems, got %v", c.name, c.want, got)
		}
	}
}

func TestHeartbeatAlertTickThrottlesPerDevice(t *testing.T) {
	// "a" always reports failed events, "b" is healthy; both heartbeats are fresh at every tick.
	fleet := func(now time.Time, failed int64) map[string]models.DeviceHeartbeat {
		return map[string]models.DeviceHeartbeat{
			"a": hbAt(now, func(h *models.DeviceHeartbeat) { h.Failed = failed }),
			"b": hbAt(now, nil),
		}
	}
	sent := map[string]time.Time{}
	var msgs []string
	send := func(s string) { msgs = append(msgs, s) }

	heartbeatAlertTick(hbDay, fleet(hbDay, 2), sent, send)
	if len(msgs) != 1 || !strings.Contains(msgs[0], "Kassa 2") {
		t.Fatalf("first tick: %v", msgs)
	}
	t30 := hbDay.Add(30 * time.Minute)
	heartbeatAlertTick(t30, fleet(t30, 2), sent, send)
	if len(msgs) != 1 {
		t.Fatalf("must be throttled within an hour: %v", msgs)
	}
	t61 := hbDay.Add(61 * time.Minute)
	heartbeatAlertTick(t61, fleet(t61, 2), sent, send)
	if len(msgs) != 2 {
		t.Fatalf("must repeat after an hour: %v", msgs)
	}
	// recovery clears the throttle: a new problem is reported at once
	t62 := hbDay.Add(62 * time.Minute)
	heartbeatAlertTick(t62, fleet(t62, 0), sent, send)
	t63 := hbDay.Add(63 * time.Minute)
	heartbeatAlertTick(t63, fleet(t63, 1), sent, send)
	if len(msgs) != 3 {
		t.Fatalf("new problem after recovery: %v", msgs)
	}
}

func TestReorderForecastReportsNeedPostgresAndAuth(t *testing.T) {
	_, h := pullAPI(t)
	for _, p := range []string{"/api/v1/reports/reorder", "/api/v1/reports/forecast?days=7"} {
		if rec := devReq(h, "GET", p, "secret-token", "", nil, nil); rec.Code != 501 {
			t.Fatalf("%s on local store: %d %s", p, rec.Code, rec.Body)
		}
		if rec := devReq(h, "GET", p, "", "", nil, nil); rec.Code != 401 {
			t.Fatalf("%s without token: %d", p, rec.Code)
		}
	}
}
