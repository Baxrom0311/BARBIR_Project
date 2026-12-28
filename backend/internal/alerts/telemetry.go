package alerts

import (
	"encoding/json"
	"math"
	"strconv"
	"strings"
	"time"
)

// The device_telemetry table (migration 032) keeps a few typed columns (received_at, clock_skew_sec, pending,
// failed) and the kassa's whole heartbeat v2 part in the JSONB column `telemetry`. Rows are read as
// to_jsonb(row); the nested `telemetry` object is flattened under the top-level keys (a typed column wins), and
// every value is looked up under a few plausible names: a missing one simply stays nil (the rule using it then
// finds nothing).

var (
	telTimeKeys      = []string{"received_at", "reported_at", "updated_at", "created_at", "last_seen", "at"}
	telVersionKeys   = []string{"app_version", "version"}
	telPendingKeys   = []string{"outbox_pending", "pending"}
	telFailedKeys    = []string{"outbox_failed", "failed"}
	telOldestKeys    = []string{"oldest_pending_age_sec", "oldest_pending_age_s", "oldest_pending_sec"}
	telDiskKeys      = []string{"free_disk_bytes", "disk_free_bytes"}
	telPrinterKeys   = []string{"printer_status", "printer"}
	telSkewSecKeys   = []string{"clock_skew_sec", "clock_skew_seconds", "clock_skew_s", "clock_skew"}
	telSkewMsKeys    = []string{"clock_skew_ms"}
	telIntegrityKeys = []string{"integrity_ok", "quick_check_ok", "integrity_check", "integrity", "integrity_status", "db_integrity"}
	telBackupKeys    = []string{"last_backup_at", "backup_at"}
	telCrashKeys     = []string{"crash_count_24h", "crashes_24h"}
)

// TelemetryTimeColumns are the timestamp columns the store may filter / order device_telemetry by, in order of
// preference.
var TelemetryTimeColumns = telTimeKeys

// DecodeTelemetry turns one to_jsonb(device_telemetry row) into a Telemetry. ok is false when the row has no
// shop_id / device_id.
func DecodeTelemetry(raw []byte) (Telemetry, bool) {
	var m map[string]any
	if err := json.Unmarshal(raw, &m); err != nil {
		return Telemetry{}, false
	}
	if nested, ok := m["telemetry"].(map[string]any); ok {
		for k, v := range nested {
			if _, taken := m[k]; !taken {
				m[k] = v
			}
		}
	}
	t := Telemetry{ShopID: jsonStr(m, "shop_id"), DeviceID: jsonStr(m, "device_id")}
	if t.ShopID == "" || t.DeviceID == "" {
		return Telemetry{}, false
	}
	if s := jsonStr(m, telTimeKeys...); s != "" {
		if at, ok := ParseClientTime(s); ok {
			t.At = at
		}
	}
	t.AppVersion = clip(jsonStr(m, telVersionKeys...), 32)
	t.OutboxPending = jsonInt(m, telPendingKeys...)
	t.OutboxFailed = jsonInt(m, telFailedKeys...)
	t.OldestPendingAgeSec = jsonInt(m, telOldestKeys...)
	t.FreeDiskBytes = jsonInt(m, telDiskKeys...)
	t.PrinterStatus = clip(jsonStr(m, telPrinterKeys...), 32)
	t.ClockSkewSec = jsonInt(m, telSkewSecKeys...)
	if t.ClockSkewSec == nil {
		if ms := jsonInt(m, telSkewMsKeys...); ms != nil {
			v := *ms / 1000
			t.ClockSkewSec = &v
		}
	}
	t.IntegrityOK = jsonOK(m, telIntegrityKeys...)
	if s := jsonStr(m, telBackupKeys...); s != "" {
		if at, ok := ParseClientTime(s); ok {
			t.LastBackupAt = at
		}
	}
	t.CrashCount24h = jsonInt(m, telCrashKeys...)
	return t, true
}

// jsonStr returns the first non-empty string value among keys.
func jsonStr(m map[string]any, keys ...string) string {
	for _, k := range keys {
		if s, ok := m[k].(string); ok && strings.TrimSpace(s) != "" {
			return strings.TrimSpace(s)
		}
	}
	return ""
}

// jsonInt returns the first numeric (or numeric-string) value among keys, truncated to an integer.
func jsonInt(m map[string]any, keys ...string) *int64 {
	for _, k := range keys {
		switch v := m[k].(type) {
		case float64:
			if math.IsNaN(v) || math.IsInf(v, 0) || v > math.MaxInt64/2 || v < math.MinInt64/2 {
				continue
			}
			n := int64(v)
			return &n
		case string:
			if n, err := strconv.ParseInt(strings.TrimSpace(v), 10, 64); err == nil {
				return &n
			}
		}
	}
	return nil
}

// jsonOK reads an integrity flag: a boolean, or a status string where "ok" (any case) means healthy.
func jsonOK(m map[string]any, keys ...string) *bool {
	for _, k := range keys {
		switch v := m[k].(type) {
		case bool:
			b := v
			return &b
		case string:
			s := strings.ToLower(strings.TrimSpace(v))
			if s == "" {
				continue
			}
			b := s == "ok" || s == "true"
			return &b
		}
	}
	return nil
}

// ParseClientTime parses the timestamps kassas and PostgreSQL produce: RFC 3339 (with or without fraction,
// "Z" or an offset), the to_jsonb form "2006-01-02T15:04:05.999999+00:00", and zone-less local forms (taken
// as Tashkent time).
func ParseClientTime(s string) (time.Time, bool) {
	s = strings.TrimSpace(s)
	if s == "" {
		return time.Time{}, false
	}
	if t, err := time.Parse(time.RFC3339Nano, s); err == nil {
		return t, true
	}
	for _, layout := range []string{"2006-01-02T15:04:05.999999999", "2006-01-02 15:04:05.999999999", "2006-01-02 15:04:05"} {
		if t, err := time.ParseInLocation(layout, s, tashkent); err == nil {
			return t, true
		}
	}
	if t, err := time.Parse("2006-01-02 15:04:05.999999999-07:00", s); err == nil {
		return t, true
	}
	return time.Time{}, false
}

// clip trims s and cuts it to n runes, dropping control characters.
func clip(s string, n int) string {
	var b strings.Builder
	count := 0
	for _, c := range strings.TrimSpace(s) {
		if c < 0x20 || c == 0x7f {
			continue
		}
		if count == n {
			break
		}
		b.WriteRune(c)
		count++
	}
	return b.String()
}
