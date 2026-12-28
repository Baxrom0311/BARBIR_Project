// Package tenantbackup writes and restores complete per-shop (tenant) exports of the PostgreSQL store.
//
// File format (NDJSON, one JSON object per line, normally gzip-compressed and optionally age-encrypted):
//
//	{"manifest":{"format":1,"shop_id":"...","created_at":"...","tables":[...]}}
//	{"t":"products","r":{...row as to_jsonb...}}
//	...
//	{"footer":{"counts":{"products":12,...}}}
//
// A file without its footer (or with different counts) is truncated and is refused by Import.
package tenantbackup

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

// FormatVersion is the NDJSON layout version.
const FormatVersion = 1

// Table is one tenant table of the export. Order matters for import (parents before children).
type Table struct {
	Name    string
	OrderBy string
}

// Tables lists everything a shop owns. Not included on purpose: crash_reports (telemetry), accounts /
// account_shops (global, one account can own many shops), licenses (separate JSON registry).
var Tables = []Table{
	{"products", "id"},
	{"product_variants", "id"},
	{"discount_rules", "id"},
	{"customers", "id"},
	{"customer_debt_txs", "id"},
	{"suppliers", "id"},
	{"supplier_txs", "id"},
	{"shifts", "id"},
	{"staff", "id"},
	{"cash_ops", "id"},
	{"sales", "id"},
	{"sale_items", "id"},
	{"cafe_orders", "id"},
	{"cafe_order_lines", "order_id, line_no"},
	{"stock_intakes", "id"},
	{"stock_writeoffs", "id"},
	{"stock_adjustments", "id"},
	{"inventory_audits", "id"},
	{"inventory_audit_items", "id"},
	{"shop_features", "shop_id"},
	{"cafe_config", "kind, key"},
	{"loyalty_entries", "id"},
	{"cart_removals", "id"},
	{"price_lists", "id"},
	{"product_prices", "product_id, price_list_id"},
	{"customer_price_lists", "customer_id"},
	{"shop_settings", "shop_id"},
	{"quick_products", "shop_id"},
	{"devices", "device_id"},
	{"sync_events", "id"},
	{"sync_log", "seq"},
}

func tableByName(name string) (Table, bool) {
	for _, t := range Tables {
		if t.Name == name {
			return t, true
		}
	}
	return Table{}, false
}

// Stats summarizes one export or import (never contains row contents).
type Stats struct {
	ShopID string
	Counts map[string]int64
	Bytes  int64
}

// Rows returns the total number of rows.
func (s Stats) Rows() int64 {
	var n int64
	for _, c := range s.Counts {
		n += c
	}
	return n
}

type manifest struct {
	Format    int      `json:"format"`
	ShopID    string   `json:"shop_id"`
	CreatedAt string   `json:"created_at"`
	Tables    []string `json:"tables"`
}

type footer struct {
	Counts map[string]int64 `json:"counts"`
}

type envelope struct {
	Manifest *manifest       `json:"manifest,omitempty"`
	T        string          `json:"t,omitempty"`
	R        json.RawMessage `json:"r,omitempty"`
	Footer   *footer         `json:"footer,omitempty"`
}

type countingWriter struct {
	w io.Writer
	n int64
}

func (c *countingWriter) Write(p []byte) (int, error) {
	n, err := c.w.Write(p)
	c.n += int64(n)
	return n, err
}

const fetchSize = 1000

// Export streams the complete state of shopID as NDJSON to w. All tables are read in one REPEATABLE READ
// transaction (a consistent snapshot) through server-side cursors, so memory stays bounded by one fetch.
func Export(ctx context.Context, pool *pgxpool.Pool, shopID string, w io.Writer) (Stats, error) {
	st := Stats{ShopID: shopID, Counts: map[string]int64{}}
	tx, err := pool.BeginTx(ctx, pgx.TxOptions{IsoLevel: pgx.RepeatableRead, AccessMode: pgx.ReadOnly})
	if err != nil {
		return st, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	// Row-Level Security (migration 040): read strictly as this one shop, even on the platform pool whose
	// sessions bypass the policies. Transaction-local; on a database without RLS this changes nothing.
	if _, err := tx.Exec(ctx, `SELECT set_config('app.rls_bypass', 'off', true), set_config('app.shop_id', $1, true)`, shopID); err != nil {
		return st, err
	}

	cw := &countingWriter{w: w}
	names := make([]string, len(Tables))
	for i, t := range Tables {
		names[i] = t.Name
	}
	head, _ := json.Marshal(envelope{Manifest: &manifest{Format: FormatVersion, ShopID: shopID, CreatedAt: time.Now().UTC().Format(time.RFC3339), Tables: names}})
	if _, err := cw.Write(append(head, '\n')); err != nil {
		return st, err
	}

	var lit string
	if err := tx.QueryRow(ctx, `SELECT quote_literal($1::text)`, shopID).Scan(&lit); err != nil {
		return st, err
	}
	for i, t := range Tables {
		cur := fmt.Sprintf("tb_%d", i)
		// Table / column names come from the constant list above; the shop id is a server-quoted literal.
		decl := fmt.Sprintf(`DECLARE %s NO SCROLL CURSOR FOR SELECT to_jsonb(x)::text FROM %s x WHERE shop_id = %s ORDER BY %s`, cur, t.Name, lit, t.OrderBy)
		if _, err := tx.Exec(ctx, decl); err != nil {
			return st, fmt.Errorf("export %s: %w", t.Name, err)
		}
		for {
			rows, err := tx.Query(ctx, fmt.Sprintf(`FETCH %d FROM %s`, fetchSize, cur))
			if err != nil {
				return st, fmt.Errorf("export %s: %w", t.Name, err)
			}
			n := 0
			var line []byte
			for rows.Next() {
				var j string
				if err := rows.Scan(&j); err != nil {
					rows.Close()
					return st, err
				}
				line = line[:0]
				line = append(line, `{"t":"`...)
				line = append(line, t.Name...)
				line = append(line, `","r":`...)
				line = append(line, j...)
				line = append(line, '}', '\n')
				if _, err := cw.Write(line); err != nil {
					rows.Close()
					return st, err
				}
				n++
			}
			rows.Close()
			if err := rows.Err(); err != nil {
				return st, err
			}
			st.Counts[t.Name] += int64(n)
			if n < fetchSize {
				break
			}
		}
		if _, err := tx.Exec(ctx, `CLOSE `+cur); err != nil {
			return st, err
		}
	}
	foot, _ := json.Marshal(envelope{Footer: &footer{Counts: st.Counts}})
	if _, err := cw.Write(append(foot, '\n')); err != nil {
		return st, err
	}
	st.Bytes = cw.n
	return st, nil
}

// ListShops returns every shop id that owns any tenant data.
func ListShops(ctx context.Context, pool *pgxpool.Pool) ([]string, error) {
	var parts []string
	for _, t := range Tables {
		parts = append(parts, "SELECT shop_id FROM "+t.Name)
	}
	rows, err := pool.Query(ctx, `SELECT shop_id FROM (`+strings.Join(parts, " UNION ")+`) u ORDER BY shop_id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []string
	for rows.Next() {
		var s string
		if err := rows.Scan(&s); err != nil {
			return nil, err
		}
		out = append(out, s)
	}
	return out, rows.Err()
}

// ErrTargetNotEmpty is returned by Import when the target shop already owns rows and force is false.
var ErrTargetNotEmpty = errors.New("target shop is not empty (use force to merge)")
