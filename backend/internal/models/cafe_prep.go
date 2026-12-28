package models

import (
	"encoding/json"
	"errors"
	"fmt"
	"sort"
	"strings"
	"time"
	"unicode/utf8"
)

// Kitchen preparation times (event cafe_prep_time, docs/superpowers/specs/2026-12-28-cafe-kitchen-times.md): the
// kassa queues one when a kitchen-screen ticket is marked "Tayyor" while the KDS module is on.

const (
	// DefaultPrepLateSec is the late threshold used when an event carries none (15 minutes).
	DefaultPrepLateSec = 15 * 60
	// MaxPrepSec caps an absurd preparation time (a forgotten ticket); the kassa closes tickets after 12 hours.
	MaxPrepSec = 24 * 60 * 60
	// MaxPrepStationChars cuts long station names.
	MaxPrepStationChars = 64
)

// CafePrepTime is one validated cafe_prep_time payload. TicketID is the key.
type CafePrepTime struct {
	TicketID     string
	OrderRef     string
	SaleID       string
	OrderNo      int64
	OrderType    string
	Station      string
	Items        int64
	SentAt       *time.Time
	ReadyAt      time.Time
	PrepSec      int64
	LateAfterSec int64
}

// ParseCafePrepTime validates a cafe_prep_time payload. Only a missing ticket_id or an unreadable ready_at is an
// error; everything else is normalized (prep_sec clamped to 0..MaxPrepSec, a missing late threshold = 15 min,
// unknown fields ignored) so a newer kassa never gets its events refused.
func ParseCafePrepTime(raw []byte) (CafePrepTime, error) {
	var p struct {
		TicketID     string `json:"ticket_id"`
		OrderRef     string `json:"order_ref"`
		SaleID       string `json:"sale_id"`
		OrderNo      int64  `json:"order_no"`
		OrderType    string `json:"order_type"`
		Station      string `json:"station"`
		Items        int64  `json:"items"`
		SentAt       string `json:"sent_at"`
		ReadyAt      string `json:"ready_at"`
		PrepSec      int64  `json:"prep_sec"`
		LateAfterSec int64  `json:"late_after_sec"`
	}
	if err := json.Unmarshal(raw, &p); err != nil {
		return CafePrepTime{}, fmt.Errorf("cafe_prep_time: %w", err)
	}
	out := CafePrepTime{
		TicketID:     strings.TrimSpace(p.TicketID),
		OrderRef:     cutRunes(strings.TrimSpace(p.OrderRef), MaxCafeConfigKeyChars),
		SaleID:       cutRunes(strings.TrimSpace(p.SaleID), MaxCafeConfigKeyChars),
		OrderNo:      max(p.OrderNo, 0),
		OrderType:    cutRunes(strings.TrimSpace(p.OrderType), 32),
		Station:      cutRunes(strings.TrimSpace(p.Station), MaxPrepStationChars),
		Items:        max(p.Items, 0),
		PrepSec:      min(max(p.PrepSec, 0), MaxPrepSec),
		LateAfterSec: p.LateAfterSec,
	}
	if out.TicketID == "" || len(out.TicketID) > MaxCafeConfigKeyChars {
		return CafePrepTime{}, errors.New("cafe_prep_time ticket_id must be 1..100 characters")
	}
	ready, err := time.Parse(time.RFC3339Nano, strings.TrimSpace(p.ReadyAt))
	if err != nil {
		return CafePrepTime{}, errors.New("cafe_prep_time ready_at must be RFC 3339")
	}
	out.ReadyAt = ready.UTC()
	if sent, err := time.Parse(time.RFC3339Nano, strings.TrimSpace(p.SentAt)); err == nil {
		s := sent.UTC()
		out.SentAt = &s
	}
	if out.LateAfterSec <= 0 || out.LateAfterSec > MaxPrepSec {
		out.LateAfterSec = DefaultPrepLateSec
	}
	return out, nil
}

func cutRunes(s string, n int) string {
	if utf8.RuneCountInString(s) <= n {
		return s
	}
	return string([]rune(s)[:n])
}

// CafePrepSample is what the reports need of one stored preparation time.
type CafePrepSample struct {
	Station      string
	PrepSec      int64
	LateAfterSec int64
}

// CafePrepStats summarizes the kitchen preparation times of a window (zero Count = no data: the report hides it).
type CafePrepStats struct {
	Count  int64 `json:"count"`
	AvgSec int64 `json:"avg_sec"`
	// P90Sec: 90th percentile, nearest rank.
	P90Sec int64 `json:"p90_sec"`
	// Late: tickets that took at least their kassa's late threshold (the red cards of the kitchen screen).
	Late int64 `json:"late"`
	// SlowestStation / SlowestStationAvgSec: the named station with the highest average ("" without stations).
	SlowestStation       string `json:"slowest_station,omitempty"`
	SlowestStationAvgSec int64  `json:"slowest_station_avg_sec,omitempty"`
}

// SummarizePrep computes CafePrepStats (pure; same rounding and percentile rule as the kassa).
func SummarizePrep(samples []CafePrepSample) CafePrepStats {
	var out CafePrepStats
	if len(samples) == 0 {
		return out
	}
	secs := make([]int64, 0, len(samples))
	type acc struct{ sum, n int64 }
	stations := map[string]*acc{}
	var total int64
	for _, s := range samples {
		secs = append(secs, s.PrepSec)
		total += s.PrepSec
		late := s.LateAfterSec
		if late <= 0 {
			late = DefaultPrepLateSec
		}
		if s.PrepSec >= late {
			out.Late++
		}
		if name := strings.TrimSpace(s.Station); name != "" {
			a := stations[name]
			if a == nil {
				a = &acc{}
				stations[name] = a
			}
			a.sum += s.PrepSec
			a.n++
		}
	}
	sort.Slice(secs, func(i, j int) bool { return secs[i] < secs[j] })
	n := int64(len(secs))
	out.Count = n
	out.AvgSec = (total + n/2) / n
	rank := (len(secs)*9 + 9) / 10
	if rank < 1 {
		rank = 1
	}
	out.P90Sec = secs[rank-1]
	names := make([]string, 0, len(stations))
	for name := range stations {
		names = append(names, name)
	}
	sort.Strings(names)
	for _, name := range names {
		a := stations[name]
		avg := (a.sum + a.n/2) / a.n
		if out.SlowestStation == "" || avg > out.SlowestStationAvgSec {
			out.SlowestStation, out.SlowestStationAvgSec = name, avg
		}
	}
	return out
}

// FormatPrepDuration renders seconds as "8 daq 05 s" (or "45 s" under a minute).
func FormatPrepDuration(sec int64) string {
	if sec < 0 {
		sec = 0
	}
	if sec < 60 {
		return fmt.Sprintf("%d s", sec)
	}
	return fmt.Sprintf("%d daq %02d s", sec/60, sec%60)
}
