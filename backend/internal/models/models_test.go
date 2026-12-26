package models

import "testing"

func TestWeighedLineTotalRoundsHalfAwayFromZero(t *testing.T) {
	cases := []struct{ price, grams, want int64 }{
		{12000, 1000, 12000}, {12000, 1250, 15000}, {10001, 500, 5001}, // 5000.5 -> 5001
		{10001, 499, 4990}, {1, 499, 0}, {1, 500, 1}, {0, 5000, 0}, {9999, 1, 10},
		{10001, -500, -5001}, {1, -500, -1}, {1, -499, 0},
	}
	for _, c := range cases {
		if got := WeighedLineTotal(c.price, c.grams); got != c.want {
			t.Errorf("WeighedLineTotal(%d,%d)=%d want %d", c.price, c.grams, got, c.want)
		}
	}
}
