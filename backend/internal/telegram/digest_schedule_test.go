package telegram

import (
	"testing"
	"time"
)

func TestNextDigestRun(t *testing.T) {
	loc := time.FixedZone("Asia/Tashkent", 5*60*60)
	at := func(d, h, m int) time.Time { return time.Date(2026, 12, d, h, m, 0, 0, loc) }
	cases := []struct {
		name string
		now  time.Time
		hour int
		want time.Time
	}{
		{"before the hour", at(10, 8, 30), 21, at(10, 21, 0)},
		{"exactly at the hour goes to tomorrow", at(10, 21, 0), 21, at(11, 21, 0)},
		{"after the hour", at(10, 22, 15), 21, at(11, 21, 0)},
		{"hour zero rolls over midnight", at(10, 23, 59), 0, at(11, 0, 0)},
		{"month end", at(31, 22, 0), 21, time.Date(2027, 1, 1, 21, 0, 0, 0, loc)},
	}
	for _, c := range cases {
		if got := NextDigestRun(c.now, c.hour, loc); !got.Equal(c.want) {
			t.Errorf("%s: got %s, want %s", c.name, got, c.want)
		}
	}
}

func TestNextDigestRunConvertsZones(t *testing.T) {
	loc := time.FixedZone("Asia/Tashkent", 5*60*60)
	// 17:00 UTC is 22:00 in Tashkent, already past 21:00, so the next run is tomorrow 21:00 local.
	now := time.Date(2026, 12, 10, 17, 0, 0, 0, time.UTC)
	want := time.Date(2026, 12, 11, 21, 0, 0, 0, loc)
	if got := NextDigestRun(now, 21, loc); !got.Equal(want) {
		t.Fatalf("got %s, want %s", got, want)
	}
}

func TestDigestHourFromEnv(t *testing.T) {
	cases := map[string]int{"": 21, "abc": 21, "-1": 21, "24": 21, "0": 0, " 8 ": 8, "23": 23}
	for in, want := range cases {
		if got := DigestHourFromEnv(in); got != want {
			t.Errorf("DigestHourFromEnv(%q) = %d, want %d", in, got, want)
		}
	}
}
