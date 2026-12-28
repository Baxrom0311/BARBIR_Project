package tenantbackup

import (
	"archive/zip"
	"bufio"
	"bytes"
	"context"
	"encoding/csv"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"sort"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"
)

// Owner self-service export (data portability, POST /api/v1/web/shops/{shop_id}/export). The ZIP holds:
//
//	README.txt                 what is inside (Uzbek)
//	<shop>.ndjson              the complete tenantbackup export (restorable with cmd/tenantrestore)
//	json/<table>.json          every table as a JSON array of row objects
//	csv/<table>.csv            every table as CSV (header = column names; nested values as JSON text)
//
// The NDJSON is first written to a temporary file (one consistent snapshot), then read three times, so memory
// stays bounded whatever the shop size.

const zipReadme = `Bari Biz! - do'kon ma'lumotlari eksporti
========================================

Do'kon: %s
Yaratilgan: %s (UTC)

Tarkibi:
- %s.ndjson  - to'liq eksport (har qatorda bitta JSON yozuv). Bari Biz! serverida qayta tiklash uchun.
- json/       - har bir jadval alohida JSON fayl (yozuvlar ro'yxati).
- csv/        - har bir jadval alohida CSV fayl (Excel / Google Sheets da ochiladi).

Pul summalari so'mda butun son, miqdorlar eng kichik birlikda (dona).
`

// WriteExportZip writes the owner export ZIP of shopID to w. tmpDir receives the temporary NDJSON (removed
// before returning). Returns the export stats (row counts per table).
func WriteExportZip(ctx context.Context, pool *pgxpool.Pool, shopID, tmpDir string, w io.Writer) (Stats, error) {
	tmp, err := os.CreateTemp(tmpDir, ".export-*.ndjson")
	if err != nil {
		return Stats{}, err
	}
	defer func() { _ = tmp.Close(); _ = os.Remove(tmp.Name()) }()
	bw := bufio.NewWriterSize(tmp, 1<<16)
	st, err := Export(ctx, pool, shopID, bw)
	if err != nil {
		return st, err
	}
	if err := bw.Flush(); err != nil {
		return st, err
	}

	zw := zip.NewWriter(w)
	now := time.Now().UTC()
	base := ShopDirName(shopID)
	add := func(name string) (io.Writer, error) {
		return zw.CreateHeader(&zip.FileHeader{Name: name, Method: zip.Deflate, Modified: now})
	}
	rd, err := add("README.txt")
	if err != nil {
		return st, err
	}
	if _, err := fmt.Fprintf(rd, zipReadme, shopID, now.Format(time.RFC3339), base); err != nil {
		return st, err
	}

	// 1. the raw NDJSON
	nd, err := add(base + ".ndjson")
	if err != nil {
		return st, err
	}
	if _, err := tmp.Seek(0, io.SeekStart); err != nil {
		return st, err
	}
	if _, err := io.Copy(nd, tmp); err != nil {
		return st, err
	}

	// 2. json/<table>.json
	var jw io.Writer
	if err := eachTableRow(tmp, func(table string, first bool, row json.RawMessage) error {
		if first {
			if jw != nil {
				if _, err := io.WriteString(jw, "\n]\n"); err != nil {
					return err
				}
			}
			var err error
			if jw, err = add("json/" + table + ".json"); err != nil {
				return err
			}
			if _, err := io.WriteString(jw, "[\n"); err != nil {
				return err
			}
		} else if _, err := io.WriteString(jw, ",\n"); err != nil {
			return err
		}
		_, err := jw.Write(row)
		return err
	}); err != nil {
		return st, err
	}
	if jw != nil {
		if _, err := io.WriteString(jw, "\n]\n"); err != nil {
			return st, err
		}
	}

	// 3. csv/<table>.csv
	var cw *csv.Writer
	var cols []string
	flush := func() error {
		if cw == nil {
			return nil
		}
		cw.Flush()
		return cw.Error()
	}
	if err := eachTableRow(tmp, func(table string, first bool, row json.RawMessage) error {
		var m map[string]json.RawMessage
		if err := json.Unmarshal(row, &m); err != nil {
			return err
		}
		if first {
			if err := flush(); err != nil {
				return err
			}
			f, err := add("csv/" + table + ".csv")
			if err != nil {
				return err
			}
			cw = csv.NewWriter(f)
			cols = cols[:0]
			for k := range m {
				cols = append(cols, k)
			}
			sort.Strings(cols)
			if err := cw.Write(cols); err != nil {
				return err
			}
		}
		rec := make([]string, len(cols))
		for i, c := range cols {
			rec[i] = csvValue(m[c])
		}
		return cw.Write(rec)
	}); err != nil {
		return st, err
	}
	if err := flush(); err != nil {
		return st, err
	}
	if err := zw.Close(); err != nil {
		return st, err
	}
	return st, nil
}

// csvValue renders one JSON value as a CSV cell: strings unquoted, null empty, everything else as JSON text.
func csvValue(v json.RawMessage) string {
	v = bytes.TrimSpace(v)
	if len(v) == 0 || bytes.Equal(v, []byte("null")) {
		return ""
	}
	if v[0] == '"' {
		var s string
		if err := json.Unmarshal(v, &s); err == nil {
			return s
		}
	}
	return string(v)
}

// eachTableRow reads the NDJSON export from the start and calls fn for every row line; first is true for the
// first row of each table.
func eachTableRow(f *os.File, fn func(table string, first bool, row json.RawMessage) error) error {
	if _, err := f.Seek(0, io.SeekStart); err != nil {
		return err
	}
	r := bufio.NewReaderSize(f, 1<<16)
	cur := ""
	for {
		line, err := r.ReadBytes('\n')
		if len(bytes.TrimSpace(line)) > 0 {
			var env envelope
			if jerr := json.Unmarshal(line, &env); jerr != nil {
				return fmt.Errorf("export zip: %w", jerr)
			}
			if env.T != "" && len(env.R) > 0 {
				first := env.T != cur
				cur = env.T
				if ferr := fn(env.T, first, env.R); ferr != nil {
					return ferr
				}
			}
		}
		if errors.Is(err, io.EOF) {
			return nil
		}
		if err != nil {
			return err
		}
	}
}
