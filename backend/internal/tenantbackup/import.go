package tenantbackup

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

const (
	importBatch = 500
	maxLineSize = 64 << 20
)

// Import re-imports one export into targetShop in a single transaction. Every row gets shop_id = targetShop.
// It is idempotent: rows already present (same primary key) are left untouched (ON CONFLICT DO NOTHING), so a
// re-run adds nothing. A non-empty target is refused unless force (which then merges, never overwrites).
// The returned stats count the rows read from the file; inserted counts the rows that were really new.
func Import(ctx context.Context, pool *pgxpool.Pool, r io.Reader, targetShop string, force bool) (read Stats, inserted Stats, err error) {
	read = Stats{ShopID: targetShop, Counts: map[string]int64{}}
	inserted = Stats{ShopID: targetShop, Counts: map[string]int64{}}
	if targetShop == "" {
		return read, inserted, errors.New("target shop id is empty")
	}
	tx, err := pool.Begin(ctx)
	if err != nil {
		return read, inserted, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	// A restore is one long transaction of big batches: lift the pool's session timeouts for it only.
	if _, err := tx.Exec(ctx, `SELECT set_config('statement_timeout', '0', true), set_config('idle_in_transaction_session_timeout', '0', true)`); err != nil {
		return read, inserted, err
	}
	if _, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock(hashtext('sync_log:' || $1))`, targetShop); err != nil {
		return read, inserted, err
	}
	if !force {
		for _, t := range Tables {
			var any bool
			if err := tx.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM `+t.Name+` WHERE shop_id = $1)`, targetShop).Scan(&any); err != nil {
				return read, inserted, err
			}
			if any {
				return read, inserted, fmt.Errorf("%w: %s has rows", ErrTargetNotEmpty, t.Name)
			}
		}
	}

	br := bufio.NewReaderSize(r, 1<<20)
	var batch pgx.Batch
	var batchTables []string
	flush := func() error {
		if batch.Len() == 0 {
			return nil
		}
		res := tx.SendBatch(ctx, &batch)
		for _, name := range batchTables {
			tag, err := res.Exec()
			if err != nil {
				_ = res.Close()
				return fmt.Errorf("import %s: %w", name, err)
			}
			inserted.Counts[name] += tag.RowsAffected()
		}
		batch = pgx.Batch{}
		batchTables = batchTables[:0]
		return res.Close()
	}

	sawManifest, sawFooter := false, false
	var want map[string]int64
	for {
		line, rerr := readLine(br)
		if len(line) > 0 {
			var env envelope
			if err := json.Unmarshal(line, &env); err != nil {
				return read, inserted, fmt.Errorf("import: bad line: %w", err)
			}
			switch {
			case env.Manifest != nil:
				if sawManifest || env.Manifest.Format != FormatVersion {
					return read, inserted, fmt.Errorf("import: unsupported or duplicate manifest (format %d)", env.Manifest.Format)
				}
				sawManifest = true
			case env.Footer != nil:
				sawFooter = true
				want = env.Footer.Counts
			case env.T != "":
				if !sawManifest || sawFooter {
					return read, inserted, errors.New("import: row outside manifest/footer")
				}
				t, ok := tableByName(env.T)
				if !ok {
					return read, inserted, fmt.Errorf("import: unknown table %q", env.T)
				}
				// Table name is from the allow-list; the row is bound as data.
				batch.Queue(`INSERT INTO `+t.Name+` SELECT * FROM jsonb_populate_record(NULL::`+t.Name+`, $1::jsonb || jsonb_build_object('shop_id', $2::text)) ON CONFLICT DO NOTHING`,
					string(withImportDefaults(t.Name, env.R)), targetShop)
				batchTables = append(batchTables, t.Name)
				read.Counts[t.Name]++
				if batch.Len() >= importBatch {
					if err := flush(); err != nil {
						return read, inserted, err
					}
				}
			default:
				return read, inserted, errors.New("import: empty envelope")
			}
		}
		if rerr != nil {
			if errors.Is(rerr, io.EOF) {
				break
			}
			return read, inserted, rerr
		}
	}
	if err := flush(); err != nil {
		return read, inserted, err
	}
	if !sawManifest || !sawFooter {
		return read, inserted, errors.New("import: file is truncated (missing manifest or footer)")
	}
	for name, n := range want {
		if read.Counts[name] != n {
			return read, inserted, fmt.Errorf("import: table %s has %d rows, footer says %d (corrupt file)", name, read.Counts[name], n)
		}
	}
	for name, n := range read.Counts {
		if want[name] != n {
			return read, inserted, fmt.Errorf("import: table %s has %d rows, footer says %d (corrupt file)", name, n, want[name])
		}
	}
	// Restored sync_log rows keep their seq: move the shared sequence past them so new events sort after.
	var seqName string
	if err := tx.QueryRow(ctx, `SELECT pg_get_serial_sequence('sync_log', 'seq')`).Scan(&seqName); err != nil {
		return read, inserted, fmt.Errorf("import: find sync_log sequence: %w", err)
	}
	// seqName comes from the catalog (already schema-qualified and quoted).
	if _, err := tx.Exec(ctx, fmt.Sprintf(
		`SELECT setval($1::regclass, GREATEST((SELECT COALESCE(MAX(seq), 1) FROM sync_log), (SELECT last_value FROM %s)))`, seqName), seqName); err != nil {
		return read, inserted, fmt.Errorf("import: advance sync_log sequence: %w", err)
	}
	if err := tx.Commit(ctx); err != nil {
		return read, inserted, err
	}
	return read, inserted, nil
}

// readLine reads one line of any length up to maxLineSize (without the newline). At EOF it returns the final
// partial line together with io.EOF.
func readLine(br *bufio.Reader) ([]byte, error) {
	var out []byte
	for {
		chunk, isPrefix, err := br.ReadLine()
		if err != nil {
			return out, err
		}
		out = append(out, chunk...)
		if len(out) > maxLineSize {
			return nil, errors.New("import: line too long")
		}
		if !isPrefix {
			return out, nil
		}
	}
}
