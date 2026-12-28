package handlers

import (
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/binary"
	"encoding/csv"
	"encoding/hex"
	"fmt"
	"math/big"
	"net/http"
	"strconv"
	"strings"
	"time"

	"golang.org/x/crypto/pbkdf2"
)

// --- staff PIN hashing ---------------------------------------------------------------------------------------
// Mirrors desktop/src/db/security.rs exactly: `pbkdf2-sha256$<iterations>$<salt hex>$<hash hex>`, PBKDF2-HMAC-SHA256,
// 100 000 iterations, a 16-byte random salt and one 32-byte output block. A kassa verifies such a hash with
// pin_matches_hash; the PIN itself is never stored or sent anywhere.

const (
	pinHashScheme        = "pbkdf2-sha256"
	pinHashIterations    = 100_000
	pinHashMaxIterations = 5_000_000
)

func pinHashWith(pin string, salt []byte, iterations int) string {
	key := pbkdf2.Key([]byte(pin), salt, iterations, 32, sha256.New)
	return fmt.Sprintf("%s$%d$%s$%s", pinHashScheme, iterations, hex.EncodeToString(salt), hex.EncodeToString(key))
}

// hashStaffPIN hashes a 4-digit PIN in the desktop's stored format.
func hashStaffPIN(pin string) (string, error) {
	salt := make([]byte, 16)
	if _, err := rand.Read(salt); err != nil {
		return "", err
	}
	return pinHashWith(pin, salt, pinHashIterations), nil
}

// pinMatchesHash is the desktop's pin_matches_hash: false for an empty, malformed or non-PBKDF2 value.
func pinMatchesHash(stored, pin string) bool {
	parts := strings.Split(stored, "$")
	if len(parts) != 4 || parts[0] != pinHashScheme {
		return false
	}
	it, err := strconv.Atoi(parts[1])
	if err != nil || it < 1 || it > pinHashMaxIterations {
		return false
	}
	salt, err1 := hex.DecodeString(parts[2])
	want, err2 := hex.DecodeString(parts[3])
	if err1 != nil || err2 != nil || len(salt) == 0 || len(want) == 0 {
		return false
	}
	got := pbkdf2.Key([]byte(pin), salt, it, 32, sha256.New)
	return subtle.ConstantTimeCompare(got, want) == 1
}

// validStaffPIN: exactly four ASCII digits (desktop validation::validate_pin).
func validStaffPIN(pin string) bool {
	if len(pin) != 4 {
		return false
	}
	for _, c := range pin {
		if c < '0' || c > '9' {
			return false
		}
	}
	return true
}

// --- ids -----------------------------------------------------------------------------------------------------

// newUUIDv7 returns a time-ordered UUID v7 string (the id format of every offline record on the kassas).
func newUUIDv7() string {
	var b [16]byte
	ms := uint64(time.Now().UnixMilli())
	var ts [8]byte
	binary.BigEndian.PutUint64(ts[:], ms)
	copy(b[0:6], ts[2:8])
	if _, err := rand.Read(b[6:]); err != nil {
		binary.BigEndian.PutUint64(b[8:], uint64(time.Now().UnixNano()))
	}
	b[6] = (b[6] & 0x0f) | 0x70
	b[8] = (b[8] & 0x3f) | 0x80
	h := hex.EncodeToString(b[:])
	return h[0:8] + "-" + h[8:12] + "-" + h[12:16] + "-" + h[16:20] + "-" + h[20:32]
}

// ean13Check returns the EAN-13 check digit of 12 digits.
func ean13Check(d12 string) byte {
	sum := 0
	for i := 0; i < 12; i++ {
		n := int(d12[i] - '0')
		if i%2 == 1 {
			n *= 3
		}
		sum += n
	}
	return byte('0' + (10-sum%10)%10)
}

// newInStoreBarcode returns a random EAN-13 in the in-store range (prefix 200), for products without a maker code.
func newInStoreBarcode() string {
	digits := make([]byte, 12)
	copy(digits, "200")
	for i := 3; i < 12; i++ {
		n, err := rand.Int(rand.Reader, big.NewInt(10))
		if err != nil {
			n = big.NewInt(time.Now().UnixNano() % 10)
		}
		digits[i] = byte('0' + n.Int64())
	}
	return string(digits) + string(ean13Check(string(digits)))
}

// --- CSV export ----------------------------------------------------------------------------------------------

// csvText neutralizes spreadsheet formulas in a text cell (a value starting with = + - @ would run in Excel).
func csvText(s string) string {
	if s != "" && strings.ContainsRune("=+-@\t\r", rune(s[0])) {
		return "'" + s
	}
	return s
}

func csvInt(n int64) string { return strconv.FormatInt(n, 10) }

// writeCSV answers an Excel-compatible CSV download: UTF-8 with BOM, ';' separated (the list separator of the
// uz / ru Windows locales), CRLF line ends.
func writeCSV(w http.ResponseWriter, filename string, header []string, rows [][]string) {
	w.Header().Set("Content-Type", "text/csv; charset=utf-8")
	w.Header().Set("Content-Disposition", `attachment; filename="`+filename+`"`)
	w.WriteHeader(http.StatusOK)
	_, _ = w.Write([]byte("\xEF\xBB\xBF"))
	cw := csv.NewWriter(w)
	cw.Comma = ';'
	cw.UseCRLF = true
	_ = cw.Write(header)
	for _, r := range rows {
		_ = cw.Write(r)
	}
	cw.Flush()
}
