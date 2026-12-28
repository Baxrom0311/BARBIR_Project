package models

import (
	"strings"
	"testing"
)

func TestParseCafePrepTime(t *testing.T) {
	p, err := ParseCafePrepTime([]byte(`{"ticket_id":" t1 ","order_ref":"o1","sale_id":"s1","order_no":7,"order_type":"takeaway",
		"station":" Gril ","items":3,"sent_at":"2026-12-28T07:00:00Z","ready_at":"2026-12-28T07:08:20+00:00",
		"prep_sec":500,"late_after_sec":900,"future_field":true}`))
	if err != nil {
		t.Fatal(err)
	}
	if p.TicketID != "t1" || p.Station != "Gril" || p.OrderNo != 7 || p.Items != 3 || p.PrepSec != 500 || p.LateAfterSec != 900 {
		t.Fatalf("parsed = %+v", p)
	}
	if p.SentAt == nil || p.ReadyAt.Format("15:04:05") != "07:08:20" {
		t.Fatalf("times = %v %v", p.SentAt, p.ReadyAt)
	}
	// lenient: negative / huge values clamped, missing threshold = 15 min, missing sent_at ok
	p, err = ParseCafePrepTime([]byte(`{"ticket_id":"t2","ready_at":"2026-12-28T07:00:00Z","prep_sec":-5,"items":-1}`))
	if err != nil || p.PrepSec != 0 || p.Items != 0 || p.LateAfterSec != DefaultPrepLateSec || p.SentAt != nil {
		t.Fatalf("lenient = %+v %v", p, err)
	}
	p, _ = ParseCafePrepTime([]byte(`{"ticket_id":"t3","ready_at":"2026-12-28T07:00:00Z","prep_sec":999999,"station":"` + strings.Repeat("x", 100) + `"}`))
	if p.PrepSec != MaxPrepSec || len(p.Station) != MaxPrepStationChars {
		t.Fatalf("clamped = %+v", p)
	}
	for _, bad := range []string{`{"ready_at":"2026-12-28T07:00:00Z"}`, `{"ticket_id":"t","ready_at":"kecha"}`, `[1]`, `nope`} {
		if _, err := ParseCafePrepTime([]byte(bad)); err == nil {
			t.Errorf("accepted %s", bad)
		}
	}
}

func TestSummarizePrep(t *testing.T) {
	if got := SummarizePrep(nil); got != (CafePrepStats{}) {
		t.Fatalf("empty = %+v", got)
	}
	secs := []int64{600, 60, 120, 1200, 300, 180, 240, 420, 480, 960}
	var samples []CafePrepSample
	for i, s := range secs {
		st := ""
		switch {
		case i%3 == 0:
			st = "Gril"
		case i%3 == 1:
			st = "Bar"
		}
		samples = append(samples, CafePrepSample{Station: st, PrepSec: s, LateAfterSec: 900})
	}
	got := SummarizePrep(samples)
	// Gril: 600, 1200, 240, 960 -> 750; Bar: 60, 300, 420 -> 260
	want := CafePrepStats{Count: 10, AvgSec: 456, P90Sec: 960, Late: 2, SlowestStation: "Gril", SlowestStationAvgSec: 750}
	if got != want {
		t.Fatalf("got %+v want %+v", got, want)
	}
	// per-row thresholds; a missing one means 15 min
	got = SummarizePrep([]CafePrepSample{{PrepSec: 700, LateAfterSec: 600}, {PrepSec: 700}, {PrepSec: 900}})
	if got.Late != 2 || got.SlowestStation != "" || got.P90Sec != 900 {
		t.Fatalf("thresholds = %+v", got)
	}
}

func TestFormatPrepDuration(t *testing.T) {
	for sec, want := range map[int64]string{-1: "0 s", 45: "45 s", 60: "1 daq 00 s", 485: "8 daq 05 s", 3725: "62 daq 05 s"} {
		if got := FormatPrepDuration(sec); got != want {
			t.Errorf("%d: %q want %q", sec, got, want)
		}
	}
}
