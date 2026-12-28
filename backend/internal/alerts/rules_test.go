package alerts

import (
	"strings"
	"testing"
	"time"
)

// 2026-12-28 10:00 Tashkent (a Monday, inside working hours).
var testNow = time.Date(2026, 12, 28, 5, 0, 0, 0, time.UTC)

func i64(v int64) *int64 { return &v }
func bptr(v bool) *bool  { return &v }
func iptr(v int) *int    { return &v }

func kassa(shop, id string, age time.Duration) Device {
	seen := testNow.Add(-age)
	return Device{ShopID: shop, DeviceID: id, KassaNo: 1, LastSeen: seen, HasHeartbeat: true, HeartbeatAt: seen, FirstSeen: testNow.Add(-90 * 24 * time.Hour)}
}

func findings(t *testing.T, s *Snapshot, rule string) []Finding {
	t.Helper()
	all, _ := Evaluate(s)
	var out []Finding
	for _, f := range all {
		if f.Rule == rule {
			out = append(out, f)
		}
	}
	return out
}

func TestDeviceSilentStages(t *testing.T) {
	s := &Snapshot{Now: testNow, Devices: []Device{
		kassa("s1", "fresh", 10*time.Minute),
		kassa("s1", "k4h", 5*time.Hour),
		kassa("s1", "k24h", 30*time.Hour),
		kassa("s1", "k14d", 20*24*time.Hour),
		kassa("s1", "forgotten", 90*24*time.Hour),
		{ShopID: "s1", DeviceID: "phone", LastSeen: testNow.Add(-30 * time.Hour)}, // not a kassa
	}}
	rev := kassa("s1", "revoked", 30*time.Hour)
	rev.Revoked = true
	s.Devices = append(s.Devices, rev)

	check := func(rule, want string) {
		t.Helper()
		got := findings(t, s, rule)
		if len(got) != 1 || got[0].DeviceID != want {
			t.Fatalf("%s: got %+v, want only %s", rule, got, want)
		}
	}
	check(RuleDeviceSilent4h, "k4h")
	check(RuleDeviceSilent24h, "k24h")
	check(RuleDeviceSilent14d, "k14d")
	if got := findings(t, s, RuleDeviceSilent24h)[0]; got.Severity != SevCritical || got.Details["silent_hours"] != int64(30) {
		t.Fatalf("24h details: %+v", got)
	}

	// Outside working hours the 4h rule is inactive (its alerts are kept, not resolved).
	night := *s
	night.Now = time.Date(2026, 12, 28, 18, 0, 0, 0, time.UTC) // 23:00 Tashkent
	_, active := Evaluate(&night)
	if active[RuleDeviceSilent4h] || !active[RuleDeviceSilent24h] {
		t.Fatalf("active at night: %v", active)
	}
}

func TestChurnedShopsAreNotPagedForSilence(t *testing.T) {
	s := &Snapshot{Now: testNow, Devices: []Device{kassa("gone", "k1", 30*time.Hour), kassa("live", "k1", 30*time.Hour)},
		Licenses: map[string]LicenseState{"gone": {State: "expired", Plan: "trial"}, "live": {State: "active", Plan: "license"}}}
	got := findings(t, s, RuleDeviceSilent24h)
	if len(got) != 1 || got[0].ShopID != "live" {
		t.Fatalf("got %+v", got)
	}
}

func TestShopSilent72h(t *testing.T) {
	s := &Snapshot{Now: testNow, Devices: []Device{
		kassa("dead", "k1", 80*time.Hour), {ShopID: "dead", DeviceID: "phone", LastSeen: testNow.Add(-75 * time.Hour)},
		kassa("half", "k1", 80*time.Hour), {ShopID: "half", DeviceID: "phone", LastSeen: testNow.Add(-time.Hour)},
		kassa("ancient", "k1", 40*24*time.Hour),
	}}
	got := findings(t, s, RuleShopSilent72h)
	if len(got) != 1 || got[0].ShopID != "dead" || got[0].DeviceID != "" || got[0].Details["devices"] != 2 || got[0].Details["silent_hours"] != int64(75) {
		t.Fatalf("got %+v", got)
	}
}

func TestSyncHealthRulesFromHeartbeat(t *testing.T) {
	backlog := kassa("s", "backlog", 5*time.Minute)
	backlog.Pending = 501
	staleBacklog := kassa("s", "stale", 2*time.Hour)
	staleBacklog.Pending = 9000
	failed := kassa("s", "failed", 5*time.Minute)
	failed.Failed = 2
	broken := kassa("s", "broken", 5*time.Minute)
	broken.QuickCheckOK = bptr(false)
	healthy := kassa("s", "ok", 5*time.Minute)
	healthy.QuickCheckOK = bptr(true)
	healthy.Pending = 500
	oldBackup := kassa("s", "oldbackup", 5*time.Minute)
	oldBackup.LastBackupAt = testNow.Add(-50 * time.Hour).Format(time.RFC3339)
	newBackup := kassa("s", "newbackup", 5*time.Minute)
	newBackup.LastBackupAt = testNow.Add(-2 * time.Hour).In(tashkent).Format("2006-01-02 15:04:05")
	s := &Snapshot{Now: testNow, Devices: []Device{backlog, staleBacklog, failed, broken, healthy, oldBackup, newBackup}}

	one := func(rule, dev string) Finding {
		t.Helper()
		got := findings(t, s, rule)
		if len(got) != 1 || got[0].DeviceID != dev {
			t.Fatalf("%s: got %+v want %s", rule, got, dev)
		}
		return got[0]
	}
	one(RuleSyncBacklog, "backlog")
	if f := one(RuleSyncFailed, "failed"); f.Severity != SevCritical || f.Details["failed"] != int64(2) {
		t.Fatalf("failed: %+v", f)
	}
	one(RuleDBCheckFailed, "broken")
	if f := one(RuleBackupStale, "oldbackup"); f.Details["age_hours"] != int64(50) {
		t.Fatalf("backup: %+v", f)
	}
}

func TestTelemetryRules(t *testing.T) {
	tel := func(id string) Telemetry {
		return Telemetry{ShopID: "s", DeviceID: id, At: testNow.Add(-5 * time.Minute)}
	}
	printer := tel("printer")
	printer.PrinterStatus = "Paper_Out"
	disk := tel("disk")
	disk.FreeDiskBytes = i64(500 << 20)
	bigDisk := tel("bigdisk")
	bigDisk.FreeDiskBytes = i64(5 << 30)
	skew := tel("skew")
	skew.ClockSkewSec = i64(-400)
	smallSkew := tel("smallskew")
	smallSkew.ClockSkewSec = i64(120)
	integ := tel("integ")
	integ.IntegrityOK = bptr(false)
	crash := tel("crash")
	crash.CrashCount24h = i64(12)
	outbox := tel("outbox")
	outbox.OutboxFailed = i64(1)
	oldest := tel("oldest")
	oldest.OldestPendingAgeSec = i64(3 * 3600)
	stale := Telemetry{ShopID: "s", DeviceID: "stale", At: testNow.Add(-3 * 24 * time.Hour), FreeDiskBytes: i64(1)}

	s := &Snapshot{Now: testNow, TelemetryOK: true, Telemetry: []Telemetry{printer, disk, bigDisk, skew, smallSkew, integ, crash, outbox, oldest, stale}}
	want := map[string]string{
		RulePrinterError: "printer", RuleDiskLow: "disk", RuleClockSkew: "skew", RuleDBCheckFailed: "integ",
		RuleCrashLoop: "crash", RuleSyncFailed: "outbox", RuleSyncBacklog: "oldest",
	}
	for rule, dev := range want {
		got := findings(t, s, rule)
		if len(got) != 1 || got[0].DeviceID != dev {
			t.Fatalf("%s: got %+v want %s", rule, got, dev)
		}
	}
	if f := findings(t, s, RulePrinterError)[0]; f.NotifyAfter != printerGrace || f.Details["printer_status"] != "paper_out" {
		t.Fatalf("printer: %+v", f)
	}

	// Without the telemetry table those rules are inactive.
	_, active := Evaluate(&Snapshot{Now: testNow})
	for _, r := range []string{RulePrinterError, RuleDiskLow, RuleClockSkew} {
		if active[r] {
			t.Fatalf("%s active without telemetry", r)
		}
	}
}

func TestCrashLoopFromCrashReports(t *testing.T) {
	s := &Snapshot{Now: testNow, Crashes: map[DeviceKey]int64{{"s", "a"}: 3, {"s", "b"}: 2}}
	got := findings(t, s, RuleCrashLoop)
	if len(got) != 1 || got[0].DeviceID != "a" || got[0].Details["crashes_last_hour"] != int64(3) {
		t.Fatalf("got %+v", got)
	}
}

func TestRejectedSpike(t *testing.T) {
	s := &Snapshot{Now: testNow, Rejections: map[string]int64{"a": 25, "b": 3}}
	got := findings(t, s, RuleSyncRejected)
	if len(got) != 1 || got[0].ShopID != "a" {
		t.Fatalf("got %+v", got)
	}
	if _, active := Evaluate(&Snapshot{Now: testNow}); active[RuleSyncRejected] {
		t.Fatal("rejections rule must be inactive without data")
	}
}

func TestServerBackup(t *testing.T) {
	s := &Snapshot{Now: testNow}
	if _, active := Evaluate(s); active[RuleServerBackup] {
		t.Fatal("inactive without BACKUP_STAMP_FILE")
	}
	s.ServerBackupConfigured = true
	if got := findings(t, s, RuleServerBackup); len(got) != 1 || got[0].Details["stamp"] != "missing" || got[0].ShopID != "" {
		t.Fatalf("missing stamp: %+v", got)
	}
	s.ServerBackupAt = testNow.Add(-27 * time.Hour)
	if got := findings(t, s, RuleServerBackup); len(got) != 1 || got[0].Severity != SevCritical {
		t.Fatalf("old stamp: %+v", got)
	}
	s.ServerBackupAt = testNow.Add(-3 * time.Hour)
	if got := findings(t, s, RuleServerBackup); len(got) != 0 {
		t.Fatalf("fresh stamp: %+v", got)
	}
}

func TestSalesDrop(t *testing.T) {
	days := map[string]int64{}
	// 4 previous Sundays (yesterday = Sunday 2026-12-27): 100 receipts each; every other day 100 too.
	for d := 1; d <= 35; d++ {
		days[tashkentDay(testNow, -d)] = 100
	}
	days[tashkentDay(testNow, -1)] = 30 // yesterday collapsed
	s := &Snapshot{Now: testNow, Devices: []Device{kassa("s", "k", time.Minute)}, SalesByDay: map[string]map[string]int64{"s": days}}
	got := findings(t, s, RuleSalesDropDay)
	if len(got) != 1 || got[0].Details["receipts"] != int64(30) || got[0].Details["same_weekday_avg"] != int64(100) || got[0].Details["day"] != "2026-12-27" {
		t.Fatalf("day drop: %+v", got)
	}
	if got := findings(t, s, RuleUsageDrop); len(got) != 0 {
		t.Fatalf("one bad day is not a 7-day drop: %+v", got)
	}
	for d := 1; d <= 7; d++ {
		days[tashkentDay(testNow, -d)] = 20
	}
	if got := findings(t, s, RuleUsageDrop); len(got) != 1 || got[0].Details["receipts_7d"] != int64(140) || got[0].Details["weekly_avg_4w"] != int64(700) {
		t.Fatalf("7d drop: %+v", got)
	}
	// Tiny shops are never judged.
	small := map[string]int64{tashkentDay(testNow, -8): 5}
	s.SalesByDay = map[string]map[string]int64{"s": small}
	if got := findings(t, s, RuleSalesDropDay); len(got) != 0 {
		t.Fatalf("small shop: %+v", got)
	}
}

func TestOrphanShopNeedsTenantsTable(t *testing.T) {
	s := &Snapshot{Now: testNow, Devices: []Device{kassa("a", "k", time.Minute), kassa("b", "k", time.Minute)}}
	if _, active := Evaluate(s); active[RuleOrphanShop] {
		t.Fatal("orphan rule must wait for the tenants table")
	}
	s.TenantsOK, s.TenantShops = true, map[string]bool{"a": true}
	got := findings(t, s, RuleOrphanShop)
	if len(got) != 1 || got[0].ShopID != "b" {
		t.Fatalf("got %+v", got)
	}
}

func TestTrialAndLicenseStages(t *testing.T) {
	end := testNow.Add(48 * time.Hour)
	s := &Snapshot{Now: testNow, Devices: []Device{kassa("t3", "k", time.Minute), kassa("t1", "k", time.Minute), kassa("t9", "k", time.Minute), kassa("l5", "k", time.Minute)},
		Licenses: map[string]LicenseState{
			"t3": {State: "trial", Plan: "trial", DaysLeft: iptr(3), EndsAt: &end},
			"t1": {State: "trial", Plan: "trial", DaysLeft: iptr(1)},
			"t9": {State: "trial", Plan: "trial", DaysLeft: iptr(9)},
			"l5": {State: "active", Plan: "license", DaysLeft: iptr(5), EndsAt: &end},
		}}
	got := findings(t, s, RuleTrialEnding)
	if len(got) != 2 {
		t.Fatalf("trial: %+v", got)
	}
	keys := map[string]string{}
	for _, f := range got {
		keys[f.ShopID] = f.Key
	}
	if keys["t3"] != "3d" || keys["t1"] != "1d" {
		t.Fatalf("trial stages: %v", keys)
	}
	lic := findings(t, s, RuleLicenseExpiring)
	if len(lic) != 1 || lic[0].Key != "7d" || lic[0].Fingerprint() != "license_expiring|l5||7d" {
		t.Fatalf("license: %+v", lic)
	}
}

func TestPlanReconcileKeepsAlertsOfInactiveRules(t *testing.T) {
	f := Finding{Rule: RuleSyncFailed, ShopID: "s", DeviceID: "k"}
	open := map[string]Alert{
		f.Fingerprint():                 {ID: 1, Rule: RuleSyncFailed, Fingerprint: f.Fingerprint()},
		"sync_failed|s|gone":            {ID: 2, Rule: RuleSyncFailed, Fingerprint: "sync_failed|s|gone"},
		"printer_error|s|k":             {ID: 3, Rule: RulePrinterError, Fingerprint: "printer_error|s|k"},
		"some_retired_rule|s|":          {ID: 4, Rule: "some_retired_rule", Fingerprint: "some_retired_rule|s|"},
		"device_silent_4h|s|k":          {ID: 5, Rule: RuleDeviceSilent4h, Fingerprint: "device_silent_4h|s|k"},
		"device_silent_24h|s|recovered": {ID: 6, Rule: RuleDeviceSilent24h, Fingerprint: "device_silent_24h|s|recovered"},
	}
	active := map[string]bool{RuleSyncFailed: true, RuleDeviceSilent24h: true}
	p := PlanReconcile([]Finding{f}, active, open)
	if len(p.Upserts) != 1 {
		t.Fatalf("upserts: %+v", p.Upserts)
	}
	var ids []int64
	for _, a := range p.Resolve {
		ids = append(ids, a.ID)
	}
	if len(ids) != 2 || ids[0] != 6 || ids[1] != 2 { // sorted by fingerprint
		t.Fatalf("resolve: %v", ids)
	}
}

func TestShouldNotifyPolicy(t *testing.T) {
	opened := testNow.Add(-time.Hour)
	sent := testNow.Add(-2 * time.Hour)
	longAgo := testNow.Add(-7 * time.Hour)
	acked := testNow.Add(-time.Minute)
	cases := []struct {
		name   string
		sev    string
		last   *time.Time
		ack    *time.Time
		after  time.Duration
		expect bool
	}{
		{"first critical", SevCritical, nil, nil, 0, true},
		{"first warn", SevWarn, nil, nil, 0, true},
		{"info never pages", SevInfo, nil, nil, 0, false},
		{"critical repeat too soon", SevCritical, &sent, nil, 0, false},
		{"critical repeat after 6h", SevCritical, &longAgo, nil, 0, true},
		{"warn only once", SevWarn, &longAgo, nil, 0, false},
		{"acked critical is quiet", SevCritical, &longAgo, &acked, 0, false},
		{"grace not over", SevWarn, nil, nil, 2 * time.Hour, false},
		{"grace over", SevWarn, nil, nil, 30 * time.Minute, true},
	}
	for _, c := range cases {
		if got := ShouldNotify(c.sev, opened, c.last, c.ack, c.after, testNow); got != c.expect {
			t.Errorf("%s: got %v", c.name, got)
		}
	}
}

func TestFormatAlertAndChunks(t *testing.T) {
	a := Alert{ID: 42, Rule: RuleDeviceSilent24h, Severity: SevCritical, ShopID: "lic-abc", ShopName: "Baraka Market", DeviceID: "dev-1",
		FirstSeen: testNow.Add(-7 * time.Hour), Details: map[string]any{"kassa_no": float64(2), "silent_hours": float64(31), "last_error": "C:\\Users\\Ali\\x"}}
	msg := FormatAlert(a, "open", testNow)
	for _, want := range []string{"[KRITIK]", "Baraka Market (lic-abc)", "Kassa 2 (dev-1)", "silent_hours=31", "Alert #42", "device_silent_24h"} {
		if !strings.Contains(msg, want) {
			t.Fatalf("message lacks %q:\n%s", want, msg)
		}
	}
	if strings.Contains(msg, "Ali") || strings.Contains(msg, "last_error") {
		t.Fatalf("denylisted detail leaked:\n%s", msg)
	}
	if re := FormatAlert(a, "renotify", testNow); !strings.Contains(re, "TAKROR") || !strings.Contains(re, "7 soatdan") {
		t.Fatalf("renotify: %s", re)
	}
	if res := FormatAlert(a, "resolved", testNow); !strings.HasPrefix(res, "HAL QILINDI") || strings.Contains(res, "Alert #") {
		t.Fatalf("resolved: %s", res)
	}
	if srv := FormatAlert(Alert{Rule: RuleServerBackup, Severity: SevCritical}, "open", testNow); !strings.Contains(srv, "Do'kon: server") {
		t.Fatalf("server alert: %s", srv)
	}

	blocks := []string{strings.Repeat("a", 40), strings.Repeat("b", 40), strings.Repeat("c", 40)}
	chunks := ChunkBlocks("H", blocks, 90)
	if len(chunks) != 2 || len(chunks[0].Indexes) != 2 || chunks[1].Indexes[0] != 2 || !strings.HasPrefix(chunks[1].Text, "H\n\n") {
		t.Fatalf("chunks: %+v", chunks)
	}
	for _, c := range chunks {
		if n := len([]rune(c.Text)); n > 90 {
			t.Fatalf("chunk too long: %d", n)
		}
	}
	if huge := ChunkBlocks("H", []string{strings.Repeat("x", 500)}, 90); len(huge) != 1 || len([]rune(huge[0].Text)) > 90 {
		t.Fatalf("huge block: %+v", huge)
	}
}

func TestFormatSummary(t *testing.T) {
	open := []Alert{
		{ID: 1, Rule: RuleShopSilent72h, Severity: SevCritical, ShopID: "s1", ShopName: "Do'kon 1", Details: map[string]any{"silent_hours": float64(80)}},
		{ID: 2, Rule: RuleSyncBacklog, Severity: SevWarn, ShopID: "s2"},
	}
	msg := FormatSummary(testNow, open, []NewShop{{ShopID: "trial-x", Name: "Yangi"}})
	for _, want := range []string{"2026-12-28", "1 kritik, 1 ogohlantirish", "#1 Do'kon 1 (s1)", "Jim do'konlar (72 soat+): 1", "80 soat", "Yangi do'konlar (24 soat): 1", "Yangi (trial-x)"} {
		if !strings.Contains(msg, want) {
			t.Fatalf("summary lacks %q:\n%s", want, msg)
		}
	}
}

func TestNextSummary(t *testing.T) {
	// 10:00 Tashkent -> tomorrow 09:00 Tashkent (04:00 UTC).
	if got := NextSummary(testNow, 9); !got.Equal(time.Date(2026, 12, 29, 4, 0, 0, 0, time.UTC)) {
		t.Fatalf("got %s", got)
	}
	// 08:00 Tashkent -> today 09:00.
	early := time.Date(2026, 12, 28, 3, 0, 0, 0, time.UTC)
	if got := NextSummary(early, 9); !got.Equal(time.Date(2026, 12, 28, 4, 0, 0, 0, time.UTC)) {
		t.Fatalf("got %s", got)
	}
	// Exactly 09:00 -> tomorrow (strictly after).
	at := time.Date(2026, 12, 28, 4, 0, 0, 0, time.UTC)
	if got := NextSummary(at, 9); !got.Equal(at.Add(24 * time.Hour)) {
		t.Fatalf("got %s", got)
	}
}

func TestConfigFromEnv(t *testing.T) {
	env := map[string]string{"VENDOR_TELEGRAM_CHAT_ID": "-1001234567890", "ALERTS_INTERVAL_MIN": "10", "ALERTS_SUMMARY_HOUR": "99", "BACKUP_STAMP_FILE": " /var/x "}
	cfg, err := ConfigFromEnv(func(k string) string { return env[k] })
	if err != nil || cfg.ChatID != -1001234567890 || cfg.Interval != 10*time.Minute || cfg.SummaryHour != 9 || cfg.BackupStampFile != "/var/x" {
		t.Fatalf("cfg=%+v err=%v", cfg, err)
	}
	env["VENDOR_TELEGRAM_CHAT_ID"] = "abc"
	if _, err := ConfigFromEnv(func(k string) string { return env[k] }); err == nil {
		t.Fatal("bad chat id must be an error")
	}
	cfg, err = ConfigFromEnv(func(string) string { return "" })
	if err != nil || cfg.ChatID != 0 || cfg.Interval != defaultInterval || cfg.SummaryHour != defaultSummaryHour {
		t.Fatalf("defaults: %+v %v", cfg, err)
	}
}

func TestEvaluateDedupesFingerprints(t *testing.T) {
	// The same device failing in both the heartbeat and the telemetry yields one sync_failed finding.
	d := kassa("s", "k", time.Minute)
	d.Failed = 1
	s := &Snapshot{Now: testNow, Devices: []Device{d}, TelemetryOK: true,
		Telemetry: []Telemetry{{ShopID: "s", DeviceID: "k", At: testNow, OutboxFailed: i64(4)}}}
	got := findings(t, s, RuleSyncFailed)
	if len(got) != 1 || got[0].Details["failed"] != int64(1) {
		t.Fatalf("got %+v", got)
	}
}
