package analytics

import (
	"fmt"
	"math"
	"strconv"
	"strings"
)

// uzs formats whole so'm with a space as thousands separator ("1 250 000").
func uzs(v int64) string {
	neg := v < 0
	if neg {
		v = -v
	}
	s := strconv.FormatInt(v, 10)
	var b strings.Builder
	for i, r := range s {
		if i > 0 && (len(s)-i)%3 == 0 {
			b.WriteByte(' ')
		}
		b.WriteRune(r)
	}
	if neg {
		return "-" + b.String()
	}
	return b.String()
}

// num prints a float with at most one decimal and no trailing ",0" (Uzbek decimal comma is NOT used here so that
// every printed number can be parsed back by the verifier).
func num(v float64) string {
	v = round1(v)
	if v == math.Trunc(v) {
		return strconv.FormatInt(int64(v), 10)
	}
	return strconv.FormatFloat(v, 'f', 1, 64)
}

func qtyText(a *ProductAnalysis, display float64) string {
	return num(display) + " " + a.Unit
}

func pctText(v float64) string { return fmt.Sprintf("%s%%", num(v)) }
