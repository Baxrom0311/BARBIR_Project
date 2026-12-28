// Package alerts is the vendor alert engine: every few minutes it takes a snapshot of the fleet (devices,
// heartbeats, telemetry, sales counts, licenses), evaluates the rules below as pure functions over that snapshot,
// and keeps the alerts table in sync (open / refresh / resolve by fingerprint). New and escalating alerts go to
// the vendor Telegram chat (never to shop owners), plus a daily summary. Messages carry shop names, ids and
// numbers only: never customer names, phones or receipt contents.
package alerts

import (
	"sort"
	"strconv"
	"strings"
	"time"
)

// Severity levels (alerts.severity).
const (
	SevInfo     = "info"
	SevWarn     = "warn"
	SevCritical = "critical"
)

// Rule codes (alerts.rule). The names follow docs/research/vendor-admin-billing.md section 7 where one exists.
const (
	RuleDeviceSilent4h  = "device_silent_4h"
	RuleDeviceSilent24h = "device_silent_24h"
	RuleDeviceSilent14d = "device_silent_14d"
	RuleShopSilent72h   = "shop_silent_72h"
	RuleSyncBacklog     = "sync_backlog"
	RuleSyncFailed      = "sync_failed"
	RuleSyncRejected    = "sync_rejected_spike"
	RuleDBCheckFailed   = "db_quick_check_failed"
	RuleBackupStale     = "backup_stale"
	RuleServerBackup    = "server_backup_stale"
	RuleSalesDropDay    = "sales_drop_day"
	RuleUsageDrop       = "usage_drop"
	RuleOrphanShop      = "orphan_shop"
	RuleTrialEnding     = "trial_ending"
	RuleLicenseExpiring = "license_expiring"
	RulePrinterError    = "printer_error"
	RuleDiskLow         = "disk_low"
	RuleClockSkew       = "clock_skew"
	RuleCrashLoop       = "crash_loop"
)

// Thresholds.
const (
	silent4h          = 4 * time.Hour
	silent24h         = 24 * time.Hour
	silent14d         = 14 * 24 * time.Hour
	silentForget      = 60 * 24 * time.Hour // devices silent longer than this are not reported any more
	shopSilent        = 72 * time.Hour
	shopSilentForget  = 30 * 24 * time.Hour
	activeWindow      = 30 * 24 * time.Hour // a shop counts as "active" when any device was seen in this window
	freshHeartbeat    = time.Hour           // backlog numbers older than this are stale
	recentDevice      = 24 * time.Hour      // failed / integrity / backup are only judged on recent reports
	backlogPending    = 500
	backlogOldestSec  = 2 * 60 * 60
	kassaBackupMaxAge = 48 * time.Hour
	serverBackupMax   = 26 * time.Hour
	rejectSpike       = 20 // rejected events per shop in the last hour
	crashesPerHour    = 3
	crashes24h        = 10
	diskLowBytes      = 1 << 30
	clockSkewMaxSec   = 5 * 60
	printerGrace      = 30 * time.Minute
	dropRatio         = 0.4
	dropMinDayAvg     = 10 // same-weekday average below this is too small to judge
	dropMinWeekAvg    = 50
	trialWarnDays     = 3
	licenseWarnDays   = 7
	workStartHour     = 8
	workEndHour       = 22
)

// tashkent is UTC+5 without DST (Uzbekistan has none), so a fixed zone is exact.
var tashkent = time.FixedZone("Asia/Tashkent", 5*60*60)

// InWorkingHours reports whether t falls into the Tashkent working hours (08:00-22:00).
func InWorkingHours(t time.Time) bool {
	h := t.In(tashkent).Hour()
	return h >= workStartHour && h < workEndHour
}

// Device is one registered device of a shop with its latest heartbeat (if it ever sent one).
type Device struct {
	ShopID       string
	DeviceID     string
	KassaNo      int
	Version      string
	FirstSeen    time.Time // zero when unknown
	LastSeen     time.Time // newest of devices.last_seen and the heartbeat; zero when never seen
	HasHeartbeat bool
	HeartbeatAt  time.Time
	Pending      int64
	Failed       int64
	LastBackupAt string
	QuickCheckOK *bool
	// Revoked: the device had sessions and all of them are revoked (the owner removed it).
	Revoked bool
}

// IsKassa: desktop kassas send heartbeats / have a kassa number; phones have neither.
func (d Device) IsKassa() bool { return d.HasHeartbeat || d.KassaNo > 0 }

// Telemetry is the newest device_telemetry report of a device, decoded tolerantly (see telemetry.go). Pointer
// fields are nil when the report did not carry the value.
type Telemetry struct {
	ShopID              string
	DeviceID            string
	At                  time.Time // zero when the table has no usable timestamp
	AppVersion          string
	OutboxPending       *int64
	OutboxFailed        *int64
	OldestPendingAgeSec *int64
	FreeDiskBytes       *int64
	PrinterStatus       string
	ClockSkewSec        *int64
	IntegrityOK         *bool
	LastBackupAt        time.Time
	CrashCount24h       *int64
}

// LicenseState is the licensing view of one shop (license.Service.ShopInfo).
type LicenseState struct {
	State    string // trial | active | expired | revoked | unknown
	Plan     string // trial | license | unknown
	EndsAt   *time.Time
	DaysLeft *int
}

// DeviceKey identifies a device across shops.
type DeviceKey struct{ ShopID, DeviceID string }

// Snapshot is everything the rules look at. A nil map / false flag means "this source is not available", which
// makes the rules depending on it inactive (their open alerts are kept untouched, never resolved).
type Snapshot struct {
	Now       time.Time
	Devices   []Device
	ShopNames map[string]string
	// Licenses per shop; nil when the license registry is not configured.
	Licenses map[string]LicenseState
	// SalesByDay: shop -> Tashkent date "2006-01-02" -> receipts (refunds excluded); nil when not fetched.
	SalesByDay map[string]map[string]int64
	// Rejections: shop -> rejected sync events in the last hour; nil when unavailable.
	Rejections map[string]int64
	// Crashes: device -> crash reports received in the last hour; nil when unavailable.
	Crashes     map[DeviceKey]int64
	Telemetry   []Telemetry
	TelemetryOK bool
	// TenantShops: shop ids present in the tenants table; TenantsOK false when that table does not exist yet.
	TenantShops map[string]bool
	TenantsOK   bool
	// ServerBackupConfigured: BACKUP_STAMP_FILE is set. ServerBackupAt is its mtime (zero when missing).
	ServerBackupConfigured bool
	ServerBackupAt         time.Time
}

// Finding is one rule hit. Several hits with the same fingerprint in one evaluation are merged (first wins).
type Finding struct {
	Rule     string
	Severity string
	ShopID   string
	DeviceID string
	// Key distinguishes stages of the same rule (e.g. trial_ending "3d" / "1d"), so each stage notifies once.
	Key     string
	Details map[string]any
	// NotifyAfter delays the first message until the alert has been open this long (printer flaps).
	NotifyAfter time.Duration
}

// Fingerprint is the dedupe key of the open alert: rule|shop|device[|key].
func (f Finding) Fingerprint() string {
	fp := f.Rule + "|" + f.ShopID + "|" + f.DeviceID
	if f.Key != "" {
		fp += "|" + f.Key
	}
	return fp
}

// Rule is one alert rule. Active reports whether the snapshot carries the data the rule needs (and, for
// working-hours rules, whether it is working time); Eval returns the current hits.
type Rule struct {
	Code   string
	Active func(s *Snapshot) bool
	Eval   func(s *Snapshot) []Finding
}

func always(*Snapshot) bool { return true }

// Rules is the registry, in evaluation order.
var Rules = []Rule{
	{RuleDeviceSilent4h, func(s *Snapshot) bool { return InWorkingHours(s.Now) }, evalDeviceSilent4h},
	{RuleDeviceSilent24h, always, evalDeviceSilent24h},
	{RuleDeviceSilent14d, always, evalDeviceSilent14d},
	{RuleShopSilent72h, always, evalShopSilent},
	{RuleSyncBacklog, always, evalSyncBacklog},
	{RuleSyncFailed, always, evalSyncFailed},
	{RuleDBCheckFailed, always, evalDBCheck},
	{RuleBackupStale, always, evalBackupStale},
	{RuleSyncRejected, func(s *Snapshot) bool { return s.Rejections != nil }, evalRejected},
	{RuleCrashLoop, func(s *Snapshot) bool { return s.Crashes != nil || s.TelemetryOK }, evalCrashLoop},
	{RuleServerBackup, func(s *Snapshot) bool { return s.ServerBackupConfigured }, evalServerBackup},
	{RuleSalesDropDay, func(s *Snapshot) bool { return s.SalesByDay != nil }, evalSalesDropDay},
	{RuleUsageDrop, func(s *Snapshot) bool { return s.SalesByDay != nil }, evalUsageDrop},
	{RuleOrphanShop, func(s *Snapshot) bool { return s.TenantsOK }, evalOrphanShop},
	{RuleTrialEnding, func(s *Snapshot) bool { return s.Licenses != nil }, evalTrialEnding},
	{RuleLicenseExpiring, func(s *Snapshot) bool { return s.Licenses != nil }, evalLicenseExpiring},
	{RulePrinterError, func(s *Snapshot) bool { return s.TelemetryOK && InWorkingHours(s.Now) }, evalPrinter},
	{RuleDiskLow, func(s *Snapshot) bool { return s.TelemetryOK }, evalDiskLow},
	{RuleClockSkew, func(s *Snapshot) bool { return s.TelemetryOK }, evalClockSkew},
}

// Evaluate runs every rule. It returns the merged findings (one per fingerprint) and the set of rule codes that
// were active on this snapshot.
func Evaluate(s *Snapshot) ([]Finding, map[string]bool) {
	active := map[string]bool{}
	seen := map[string]bool{}
	var out []Finding
	for _, r := range Rules {
		if !r.Active(s) {
			continue
		}
		active[r.Code] = true
		for _, f := range r.Eval(s) {
			fp := f.Fingerprint()
			if seen[fp] {
				continue
			}
			seen[fp] = true
			if f.Details == nil {
				f.Details = map[string]any{}
			}
			out = append(out, f)
		}
	}
	return out, active
}

// ---- helpers ----

// churned: the shop's trial/license is over; its silence is a sales matter, not an incident.
func churned(s *Snapshot, shop string) bool {
	if s.Licenses == nil {
		return false
	}
	st := s.Licenses[shop].State
	return st == "expired" || st == "revoked"
}

// activeShops returns the shops with a non-revoked device seen within activeWindow, sorted.
func activeShops(s *Snapshot) []string {
	set := map[string]bool{}
	for _, d := range s.Devices {
		if !d.Revoked && !d.LastSeen.IsZero() && s.Now.Sub(d.LastSeen) < activeWindow {
			set[d.ShopID] = true
		}
	}
	out := make([]string, 0, len(set))
	for k := range set {
		out = append(out, k)
	}
	sort.Strings(out)
	return out
}

func hours(d time.Duration) int64 { return int64(d / time.Hour) }

func ts(t time.Time) string { return t.UTC().Format(time.RFC3339) }

func telemetryFresh(s *Snapshot, t Telemetry, maxAge time.Duration) bool {
	return t.At.IsZero() || s.Now.Sub(t.At) < maxAge
}

func silentDevices(s *Snapshot, lo, hi time.Duration, rule, sev string) []Finding {
	var out []Finding
	for _, d := range s.Devices {
		if d.Revoked || !d.IsKassa() || d.LastSeen.IsZero() || churned(s, d.ShopID) {
			continue
		}
		age := s.Now.Sub(d.LastSeen)
		if age < lo || age >= hi {
			continue
		}
		out = append(out, Finding{Rule: rule, Severity: sev, ShopID: d.ShopID, DeviceID: d.DeviceID, Details: map[string]any{
			"kassa_no": d.KassaNo, "last_seen": ts(d.LastSeen), "silent_hours": hours(age), "version": d.Version,
		}})
	}
	return out
}

// ---- rules ----

func evalDeviceSilent4h(s *Snapshot) []Finding {
	return silentDevices(s, silent4h, silent24h, RuleDeviceSilent4h, SevWarn)
}

func evalDeviceSilent24h(s *Snapshot) []Finding {
	return silentDevices(s, silent24h, silent14d, RuleDeviceSilent24h, SevCritical)
}

func evalDeviceSilent14d(s *Snapshot) []Finding {
	return silentDevices(s, silent14d, silentForget, RuleDeviceSilent14d, SevCritical)
}

// evalShopSilent: no device of the shop (kassa or phone) was seen for 72h.
func evalShopSilent(s *Snapshot) []Finding {
	last := map[string]time.Time{}
	count := map[string]int{}
	for _, d := range s.Devices {
		if d.Revoked || d.LastSeen.IsZero() {
			continue
		}
		count[d.ShopID]++
		if d.LastSeen.After(last[d.ShopID]) {
			last[d.ShopID] = d.LastSeen
		}
	}
	shops := make([]string, 0, len(last))
	for k := range last {
		shops = append(shops, k)
	}
	sort.Strings(shops)
	var out []Finding
	for _, shop := range shops {
		age := s.Now.Sub(last[shop])
		if age < shopSilent || age >= shopSilentForget || churned(s, shop) {
			continue
		}
		out = append(out, Finding{Rule: RuleShopSilent72h, Severity: SevCritical, ShopID: shop, Details: map[string]any{
			"last_seen": ts(last[shop]), "silent_hours": hours(age), "devices": count[shop],
		}})
	}
	return out
}

func evalSyncBacklog(s *Snapshot) []Finding {
	var out []Finding
	for _, d := range s.Devices {
		if d.Revoked || !d.HasHeartbeat || s.Now.Sub(d.HeartbeatAt) >= freshHeartbeat || d.Pending <= backlogPending {
			continue
		}
		out = append(out, Finding{Rule: RuleSyncBacklog, Severity: SevWarn, ShopID: d.ShopID, DeviceID: d.DeviceID,
			Details: map[string]any{"pending": d.Pending, "kassa_no": d.KassaNo}})
	}
	for _, t := range s.Telemetry {
		if !telemetryFresh(s, t, freshHeartbeat) {
			continue
		}
		big := t.OutboxPending != nil && *t.OutboxPending > backlogPending
		old := t.OldestPendingAgeSec != nil && *t.OldestPendingAgeSec > backlogOldestSec
		if !big && !old {
			continue
		}
		det := map[string]any{}
		if t.OutboxPending != nil {
			det["pending"] = *t.OutboxPending
		}
		if t.OldestPendingAgeSec != nil {
			det["oldest_pending_min"] = *t.OldestPendingAgeSec / 60
		}
		out = append(out, Finding{Rule: RuleSyncBacklog, Severity: SevWarn, ShopID: t.ShopID, DeviceID: t.DeviceID, Details: det})
	}
	return out
}

func evalSyncFailed(s *Snapshot) []Finding {
	var out []Finding
	for _, d := range s.Devices {
		if d.Revoked || !d.HasHeartbeat || s.Now.Sub(d.HeartbeatAt) >= recentDevice || d.Failed <= 0 {
			continue
		}
		out = append(out, Finding{Rule: RuleSyncFailed, Severity: SevCritical, ShopID: d.ShopID, DeviceID: d.DeviceID,
			Details: map[string]any{"failed": d.Failed, "kassa_no": d.KassaNo}})
	}
	for _, t := range s.Telemetry {
		if !telemetryFresh(s, t, recentDevice) || t.OutboxFailed == nil || *t.OutboxFailed <= 0 {
			continue
		}
		out = append(out, Finding{Rule: RuleSyncFailed, Severity: SevCritical, ShopID: t.ShopID, DeviceID: t.DeviceID,
			Details: map[string]any{"failed": *t.OutboxFailed}})
	}
	return out
}

func evalDBCheck(s *Snapshot) []Finding {
	var out []Finding
	for _, d := range s.Devices {
		if d.Revoked || !d.HasHeartbeat || s.Now.Sub(d.HeartbeatAt) >= recentDevice || d.QuickCheckOK == nil || *d.QuickCheckOK {
			continue
		}
		out = append(out, Finding{Rule: RuleDBCheckFailed, Severity: SevCritical, ShopID: d.ShopID, DeviceID: d.DeviceID,
			Details: map[string]any{"source": "heartbeat", "kassa_no": d.KassaNo}})
	}
	for _, t := range s.Telemetry {
		if !telemetryFresh(s, t, recentDevice) || t.IntegrityOK == nil || *t.IntegrityOK {
			continue
		}
		out = append(out, Finding{Rule: RuleDBCheckFailed, Severity: SevCritical, ShopID: t.ShopID, DeviceID: t.DeviceID,
			Details: map[string]any{"source": "telemetry"}})
	}
	return out
}

func evalBackupStale(s *Snapshot) []Finding {
	var out []Finding
	for _, d := range s.Devices {
		if d.Revoked || !d.HasHeartbeat || s.Now.Sub(d.HeartbeatAt) >= recentDevice {
			continue
		}
		at, ok := ParseClientTime(d.LastBackupAt)
		if !ok || s.Now.Sub(at) <= kassaBackupMaxAge {
			continue
		}
		out = append(out, Finding{Rule: RuleBackupStale, Severity: SevWarn, ShopID: d.ShopID, DeviceID: d.DeviceID,
			Details: map[string]any{"last_backup_at": ts(at), "age_hours": hours(s.Now.Sub(at)), "kassa_no": d.KassaNo}})
	}
	for _, t := range s.Telemetry {
		if !telemetryFresh(s, t, recentDevice) || t.LastBackupAt.IsZero() || s.Now.Sub(t.LastBackupAt) <= kassaBackupMaxAge {
			continue
		}
		out = append(out, Finding{Rule: RuleBackupStale, Severity: SevWarn, ShopID: t.ShopID, DeviceID: t.DeviceID,
			Details: map[string]any{"last_backup_at": ts(t.LastBackupAt), "age_hours": hours(s.Now.Sub(t.LastBackupAt))}})
	}
	return out
}

func evalRejected(s *Snapshot) []Finding {
	shops := make([]string, 0, len(s.Rejections))
	for k := range s.Rejections {
		shops = append(shops, k)
	}
	sort.Strings(shops)
	var out []Finding
	for _, shop := range shops {
		if n := s.Rejections[shop]; n >= rejectSpike {
			out = append(out, Finding{Rule: RuleSyncRejected, Severity: SevWarn, ShopID: shop,
				Details: map[string]any{"rejected_last_hour": n}})
		}
	}
	return out
}

func evalCrashLoop(s *Snapshot) []Finding {
	var out []Finding
	keys := make([]DeviceKey, 0, len(s.Crashes))
	for k := range s.Crashes {
		keys = append(keys, k)
	}
	sort.Slice(keys, func(i, j int) bool {
		if keys[i].ShopID != keys[j].ShopID {
			return keys[i].ShopID < keys[j].ShopID
		}
		return keys[i].DeviceID < keys[j].DeviceID
	})
	for _, k := range keys {
		if n := s.Crashes[k]; n >= crashesPerHour {
			out = append(out, Finding{Rule: RuleCrashLoop, Severity: SevCritical, ShopID: k.ShopID, DeviceID: k.DeviceID,
				Details: map[string]any{"crashes_last_hour": n}})
		}
	}
	for _, t := range s.Telemetry {
		if !telemetryFresh(s, t, recentDevice) || t.CrashCount24h == nil || *t.CrashCount24h < crashes24h {
			continue
		}
		out = append(out, Finding{Rule: RuleCrashLoop, Severity: SevCritical, ShopID: t.ShopID, DeviceID: t.DeviceID,
			Details: map[string]any{"crashes_24h": *t.CrashCount24h, "version": t.AppVersion}})
	}
	return out
}

func evalServerBackup(s *Snapshot) []Finding {
	if s.ServerBackupAt.IsZero() {
		return []Finding{{Rule: RuleServerBackup, Severity: SevCritical, Details: map[string]any{"stamp": "missing"}}}
	}
	age := s.Now.Sub(s.ServerBackupAt)
	if age <= serverBackupMax {
		return nil
	}
	return []Finding{{Rule: RuleServerBackup, Severity: SevCritical, Details: map[string]any{
		"last_backup_at": ts(s.ServerBackupAt), "age_hours": hours(age),
	}}}
}

// tashkentDay returns the Tashkent calendar date of t shifted by days, as "2006-01-02".
func tashkentDay(t time.Time, days int) string {
	l := t.In(tashkent)
	return time.Date(l.Year(), l.Month(), l.Day()+days, 12, 0, 0, 0, tashkent).Format("2006-01-02")
}

// evalSalesDropDay: yesterday's receipts < 40% of the average of the same weekday in the 4 weeks before.
func evalSalesDropDay(s *Snapshot) []Finding {
	var out []Finding
	for _, shop := range activeShops(s) {
		days := s.SalesByDay[shop]
		if churned(s, shop) {
			continue
		}
		var sum int64
		for w := 1; w <= 4; w++ {
			sum += days[tashkentDay(s.Now, -1-7*w)]
		}
		avg := float64(sum) / 4
		y := days[tashkentDay(s.Now, -1)]
		if avg < dropMinDayAvg || float64(y) >= dropRatio*avg {
			continue
		}
		out = append(out, Finding{Rule: RuleSalesDropDay, Severity: SevWarn, ShopID: shop, Details: map[string]any{
			"day": tashkentDay(s.Now, -1), "receipts": y, "same_weekday_avg": int64(avg + 0.5),
		}})
	}
	return out
}

// evalUsageDrop: receipts of the last 7 days < 40% of the weekly average of the 4 weeks before.
func evalUsageDrop(s *Snapshot) []Finding {
	var out []Finding
	for _, shop := range activeShops(s) {
		days := s.SalesByDay[shop]
		if churned(s, shop) {
			continue
		}
		var last7, base int64
		for d := 1; d <= 7; d++ {
			last7 += days[tashkentDay(s.Now, -d)]
		}
		for d := 8; d <= 35; d++ {
			base += days[tashkentDay(s.Now, -d)]
		}
		avg := float64(base) / 4
		if avg < dropMinWeekAvg || float64(last7) >= dropRatio*avg {
			continue
		}
		out = append(out, Finding{Rule: RuleUsageDrop, Severity: SevWarn, ShopID: shop, Details: map[string]any{
			"receipts_7d": last7, "weekly_avg_4w": int64(avg + 0.5),
		}})
	}
	return out
}

func evalOrphanShop(s *Snapshot) []Finding {
	var out []Finding
	for _, shop := range activeShops(s) {
		if !s.TenantShops[shop] {
			out = append(out, Finding{Rule: RuleOrphanShop, Severity: SevWarn, ShopID: shop})
		}
	}
	return out
}

func stage(days int, steps ...int) string {
	key := ""
	for _, st := range steps { // steps descending, e.g. 7, 3, 1
		if days <= st {
			key = strconv.Itoa(st) + "d"
		}
	}
	return key
}

func evalTrialEnding(s *Snapshot) []Finding {
	var out []Finding
	for _, shop := range activeShops(s) {
		l, ok := s.Licenses[shop]
		if !ok || l.Plan != "trial" || l.State != "trial" || l.DaysLeft == nil || *l.DaysLeft > trialWarnDays {
			continue
		}
		det := map[string]any{"days_left": *l.DaysLeft}
		if l.EndsAt != nil {
			det["ends_at"] = ts(*l.EndsAt)
		}
		out = append(out, Finding{Rule: RuleTrialEnding, Severity: SevWarn, ShopID: shop, Key: stage(*l.DaysLeft, 3, 1), Details: det})
	}
	return out
}

func evalLicenseExpiring(s *Snapshot) []Finding {
	var out []Finding
	for _, shop := range activeShops(s) {
		l, ok := s.Licenses[shop]
		if !ok || l.Plan != "license" || l.State != "active" || l.EndsAt == nil || l.DaysLeft == nil || *l.DaysLeft > licenseWarnDays {
			continue
		}
		out = append(out, Finding{Rule: RuleLicenseExpiring, Severity: SevWarn, ShopID: shop, Key: stage(*l.DaysLeft, 7, 3, 1),
			Details: map[string]any{"days_left": *l.DaysLeft, "ends_at": ts(*l.EndsAt)}})
	}
	return out
}

var printerBad = map[string]bool{
	"offline": true, "paper_out": true, "no_paper": true, "error": true, "not_found": true, "disconnected": true,
}

func evalPrinter(s *Snapshot) []Finding {
	var out []Finding
	for _, t := range s.Telemetry {
		st := strings.ToLower(strings.TrimSpace(t.PrinterStatus))
		if !printerBad[st] || !telemetryFresh(s, t, freshHeartbeat) {
			continue
		}
		out = append(out, Finding{Rule: RulePrinterError, Severity: SevWarn, ShopID: t.ShopID, DeviceID: t.DeviceID,
			Details: map[string]any{"printer_status": st}, NotifyAfter: printerGrace})
	}
	return out
}

func evalDiskLow(s *Snapshot) []Finding {
	var out []Finding
	for _, t := range s.Telemetry {
		if t.FreeDiskBytes == nil || *t.FreeDiskBytes < 0 || *t.FreeDiskBytes >= diskLowBytes || !telemetryFresh(s, t, recentDevice) {
			continue
		}
		out = append(out, Finding{Rule: RuleDiskLow, Severity: SevWarn, ShopID: t.ShopID, DeviceID: t.DeviceID,
			Details: map[string]any{"free_disk_mb": *t.FreeDiskBytes >> 20}})
	}
	return out
}

func evalClockSkew(s *Snapshot) []Finding {
	var out []Finding
	for _, t := range s.Telemetry {
		if t.ClockSkewSec == nil || !telemetryFresh(s, t, recentDevice) {
			continue
		}
		skew := *t.ClockSkewSec
		if skew < 0 {
			skew = -skew
		}
		if skew <= clockSkewMaxSec {
			continue
		}
		out = append(out, Finding{Rule: RuleClockSkew, Severity: SevWarn, ShopID: t.ShopID, DeviceID: t.DeviceID,
			Details: map[string]any{"clock_skew_sec": *t.ClockSkewSec}})
	}
	return out
}
