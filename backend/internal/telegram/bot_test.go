package telegram

import (
	"github.com/Vafoyev/baribr-backend/internal/models"
	"strings"
	"testing"
	"unicode/utf8"
)

func TestTruncateRunesKeepsValidUTF8(t *testing.T) {
	in := strings.Repeat("ў", 1000) // 2 bytes per rune
	out := truncateRunes(in, 601)
	if !utf8.ValidString(out) {
		t.Fatal("truncation produced invalid UTF-8")
	}
	if n := utf8.RuneCountInString(out); n != 601 {
		t.Fatalf("want 601 runes, got %d", n)
	}
	if got := truncateRunes("short", 10); got != "short" {
		t.Fatalf("short string changed: %q", got)
	}
}

func TestFormatKg(t *testing.T) {
	cases := map[int64]string{
		0: "0 kg", 12500: "12,5 kg", 1250: "1,25 kg", 1: "0,001 kg", 999: "0,999 kg",
		12000: "12 kg", 1005: "1,005 kg", -1500: "-1,5 kg", -250: "-0,25 kg",
	}
	for in, want := range cases {
		if got := formatKg(in); got != want {
			t.Errorf("formatKg(%d)=%q want %q", in, got, want)
		}
	}
}

func TestFormatStockWeighedVsPacked(t *testing.T) {
	w := models.Product{IsWeighed: true, StockQty: 12500, PackQty: 1}
	if got := formatStock(w); got != "12,5 kg" || strings.Contains(got, "dona") {
		t.Fatalf("weighed: %q", got)
	}
	n := models.Product{StockQty: 38, PackQty: 6}
	if got := formatStock(n); got != "6 blok + 2 dona (Jami: 38 dona)" {
		t.Fatalf("packed: %q", got)
	}
	if got := formatIntakeQty(models.StockIntakeRecord{IsWeighed: true, TotalBaseQty: 2050}); got != "2,05 kg" {
		t.Fatalf("intake weighed: %q", got)
	}
	if got := formatIntakeQty(models.StockIntakeRecord{PacksQty: 1, UnitsQty: 2, TotalBaseQty: 8}); got != "1 blok + 2 dona (Jami: 8 dona)" {
		t.Fatalf("intake packed: %q", got)
	}
}

func TestNegativeStockFormatsForWeighedAndPacked(t *testing.T) {
	// stock may go negative now (no clamping): alerts must stay readable
	w := models.Product{IsWeighed: true, StockQty: -1250, PackQty: 1}
	if got := formatStock(w); got != "-1,25 kg" || strings.Contains(got, "dona") {
		t.Fatalf("weighed negative: %q", got)
	}
	n := models.Product{StockQty: -4, PackQty: 6}
	if got := formatStock(n); got != "-4 dona (Jami: -4 dona)" {
		t.Fatalf("packed negative: %q", got)
	}
	if got := perKgSuffix(w); got != " (1 kg uchun)" {
		t.Fatalf("suffix: %q", got)
	}
}

func TestFormatDigestNoPersonalData(t *testing.T) {
	names := make([]string, 0, 12)
	for i := 0; i < 12; i++ {
		names = append(names, "Cola "+strings.Repeat("x", i))
	}
	out := FormatDigest(names, 12, 3)
	if !strings.Contains(out, "12 ta") || !strings.Contains(out, "yana 2 ta") || !strings.Contains(out, "60 kun sotilmagan): 3 ta") {
		t.Fatalf("digest: %q", out)
	}
	if strings.Count(out, "• ") != digestTopN {
		t.Fatalf("want %d names: %q", digestTopN, out)
	}
	if got := FormatDigest(nil, 0, -1); !strings.Contains(got, "yo'q") || strings.Contains(got, "Harakatsiz") {
		t.Fatalf("empty digest: %q", got)
	}
}
