package handlers

import (
	"net/http/httptest"
	"regexp"
	"strings"
	"testing"
	"time"
)

// The web hashes staff PINs exactly like desktop/src/db/security.rs (same published PBKDF2-HMAC-SHA256 vectors as
// the desktop's pbkdf2_matches_published_vectors, same stored layout), so every kassa accepts a PIN set on the web.
func TestStaffPINHashMatchesDesktopFormat(t *testing.T) {
	for _, c := range []struct {
		n    int
		want string
	}{
		{1, "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"},
		{2, "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43"},
		{4096, "c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a"},
	} {
		got := pinHashWith("password", []byte("salt"), c.n)
		if want := "pbkdf2-sha256$" + itoa(c.n) + "$73616c74$" + c.want; got != want {
			t.Fatalf("iterations %d: %s, want %s", c.n, got, want)
		}
	}
	h, err := hashStaffPIN("4821")
	if err != nil {
		t.Fatal(err)
	}
	if !regexp.MustCompile(`^pbkdf2-sha256\$100000\$[0-9a-f]{32}\$[0-9a-f]{64}$`).MatchString(h) {
		t.Fatalf("stored form: %s", h)
	}
	if !pinMatchesHash(h, "4821") || pinMatchesHash(h, "4822") {
		t.Fatal("verify")
	}
	h2, _ := hashStaffPIN("4821")
	if h2 == h {
		t.Fatal("hash must be salted")
	}
	for _, bad := range []string{"", "4821", "pbkdf2-sha256$0$00$00", "pbkdf2-sha256$1$zz$00", "pbkdf2-sha256$99999999$00$00", "pbkdf2-sha256$1$00$00$00", "sha1$1$00$00"} {
		if pinMatchesHash(bad, "4821") {
			t.Fatalf("malformed %q matched", bad)
		}
	}
	for pin, ok := range map[string]bool{"0000": true, "4821": true, "482": false, "48210": false, "48a1": false, " 482": false} {
		if validStaffPIN(pin) != ok {
			t.Fatalf("validStaffPIN(%q)", pin)
		}
	}
}

func TestBackofficeIDsAndCodes(t *testing.T) {
	re := regexp.MustCompile(`^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$`)
	a, b := newUUIDv7(), newUUIDv7()
	if !re.MatchString(a) || a == b {
		t.Fatalf("uuid v7: %s %s", a, b)
	}
	if ean13Check("400638133393") != '1' { // 4006381333931 is a valid EAN-13
		t.Fatal("ean13 check digit")
	}
	for i := 0; i < 20; i++ {
		bc := newInStoreBarcode()
		if len(bc) != 13 || !strings.HasPrefix(bc, "200") || ean13Check(bc[:12]) != bc[12] {
			t.Fatalf("barcode %s", bc)
		}
	}
	if !validWebCode("4780000000011") || validWebCode("a b") || validWebCode("") || validWebCode("deleted-x") || validWebCode(strings.Repeat("1", 65)) {
		t.Fatal("validWebCode")
	}
	for in, want := range map[string]string{"901234567": "+998901234567", "+998 90 123 45 67": "+998901234567", "998901234567": "+998901234567", "": ""} {
		if got, ok := normalizeStaffPhone(in); !ok || got != want {
			t.Fatalf("phone %q: %q %v", in, got, ok)
		}
	}
	if _, ok := normalizeStaffPhone("12345"); ok {
		t.Fatal("short phone accepted")
	}
}

func TestWebStampAlwaysNewer(t *testing.T) {
	future := time.Now().UTC().Add(time.Hour).Format(time.RFC3339Nano)
	got := webStamp(future)
	gt, _ := time.Parse(time.RFC3339Nano, got)
	ft, _ := time.Parse(time.RFC3339Nano, future)
	if !gt.After(ft) {
		t.Fatalf("%s not after %s", got, future)
	}
	got = webStamp("2020-01-01T00:00:00Z")
	if gt, _ = time.Parse(time.RFC3339Nano, got); time.Since(gt) > time.Minute {
		t.Fatalf("old stamp not replaced by now: %s", got)
	}
	if webStamp("garbage") == "" {
		t.Fatal("empty stamp")
	}
}

func TestParseWebPeriod(t *testing.T) {
	now := time.Date(2026, 12, 28, 20, 30, 0, 0, time.UTC) // 01:30 on 29 Dec in Tashkent
	get := func(q string) (string, string, bool, bool) {
		from, to, has, ok := parseWebPeriod(httptest.NewRequest("GET", "/x?"+q, nil), now, "today")
		return from.In(webZone).Format("2006-01-02"), to.In(webZone).Format("2006-01-02"), has, ok
	}
	for q, want := range map[string][2]string{
		"":                              {"2026-12-29", "2026-12-30"},
		"period=yesterday":              {"2026-12-28", "2026-12-29"},
		"period=7d":                     {"2026-12-23", "2026-12-30"},
		"period=30d":                    {"2026-11-30", "2026-12-30"},
		"period=month":                  {"2026-12-01", "2026-12-30"},
		"from=2026-12-01&to=2026-12-10": {"2026-12-01", "2026-12-11"},
		"from=2026-12-20":               {"2026-12-20", "2026-12-30"},
		"from=2026-01-01&to=2026-12-31": {"2026-01-01", "2027-01-01"},
		"period=7d&from=2026-12-05&to=": {"2026-12-05", "2026-12-30"},
	} {
		f, to, has, ok := get(q)
		if !ok || !has || f != want[0] || to != want[1] {
			t.Errorf("%q: %s..%s has=%v ok=%v, want %v", q, f, to, has, ok, want)
		}
	}
	for _, q := range []string{"period=week", "from=2026-12-10&to=2026-12-01", "from=2025-01-01&to=2026-12-31", "from=1-2-3", "from=2026-13-01"} {
		if _, _, _, ok := get(q); ok {
			t.Errorf("%q accepted", q)
		}
	}
	if _, _, has, ok := parseWebPeriod(httptest.NewRequest("GET", "/x", nil), now, ""); has || !ok {
		t.Fatal("no default must mean no range")
	}
}

func TestCSVExportFormat(t *testing.T) {
	rec := httptest.NewRecorder()
	writeCSV(rec, "x.csv", []string{"Nomi", "Narx"}, [][]string{{csvText("=HYPERLINK(1)"), csvInt(-5)}, {csvText("Cola; 1,5 l"), "1500"}})
	body := rec.Body.String()
	if !strings.HasPrefix(body, "\xEF\xBB\xBF") {
		t.Fatal("no UTF-8 BOM")
	}
	want := "\xEF\xBB\xBFNomi;Narx\r\n'=HYPERLINK(1);-5\r\n\"Cola; 1,5 l\";1500\r\n"
	if body != want {
		t.Fatalf("csv:\n%q\nwant\n%q", body, want)
	}
	if ct := rec.Header().Get("Content-Type"); ct != "text/csv; charset=utf-8" || !strings.Contains(rec.Header().Get("Content-Disposition"), `filename="x.csv"`) {
		t.Fatalf("headers: %v", rec.Header())
	}
}
