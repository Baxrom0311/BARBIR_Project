package db

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

// ledgerKind selects the party table pair a ledger line belongs to.
type ledgerKind int

const (
	kindCustomer ledgerKind = iota
	kindSupplier
)

// ledgerPayload is the union of the customer_debt_tx and supplier_tx payloads (desktop: customers.rs,
// intake.rs enqueue_*). Unknown fields are ignored.
type ledgerPayload struct {
	ID              string  `json:"id"`
	CustomerID      string  `json:"customer_id"`
	CustomerName    string  `json:"customer_name"`
	CustomerPhone   string  `json:"customer_phone"`
	Phone           string  `json:"phone"`
	SupplierID      string  `json:"supplier_id"`
	SupplierName    string  `json:"supplier_name"`
	SupplierPhone   string  `json:"supplier_phone"`
	SaleID          *string `json:"sale_id"`
	ReceiptNumber   *int64  `json:"receipt_number"`
	TxType          string  `json:"tx_type"`
	PaymentMethod   string  `json:"payment_method"`
	AmountUZS       int64   `json:"amount_uzs"`
	DeltaUZS        *int64  `json:"delta_uzs"`
	BalanceAfterUZS int64   `json:"balance_after_uzs"`
	Note            string  `json:"note"`
	CreatedBy       string  `json:"created_by"`
	CreatedAt       string  `json:"created_at"`
	KassaNo         int     `json:"kassa_no"`
}

func utcNowISO() string { return time.Now().UTC().Format(time.RFC3339) }

// ledgerTables names the SQL objects of one party kind (constants only, never user input).
type ledgerTables struct{ party, tx, fk string }

func tablesFor(k ledgerKind) ledgerTables {
	if k == kindSupplier {
		return ledgerTables{party: "suppliers", tx: "supplier_txs", fk: "supplier_id"}
	}
	return ledgerTables{party: "customers", tx: "customer_debt_txs", fk: "customer_id"}
}

// resolveParty finds the customer / supplier a ledger line belongs to with the same rules as the desktop
// (remote.rs apply_customer_tx): id, then phone, then a bare name only when no phone is known on either side.
// A party that does not exist yet is created with the id the event carries. Returns the party id.
func resolveParty(ctx context.Context, tx pgx.Tx, shop string, k ledgerKind, id, name, phone, createdAt string) (string, error) {
	t := tablesFor(k)
	found := ""
	if id != "" {
		err := tx.QueryRow(ctx, fmt.Sprintf(`SELECT id FROM %s WHERE shop_id = $1 AND id = $2`, t.party), shop, id).Scan(&found)
		if err != nil && !errors.Is(err, pgx.ErrNoRows) {
			return "", err
		}
	}
	if found == "" && phone != "" {
		err := tx.QueryRow(ctx, fmt.Sprintf(`SELECT id FROM %s WHERE shop_id = $1 AND phone = $2 ORDER BY created_at, id LIMIT 1`, t.party), shop, phone).Scan(&found)
		if err != nil && !errors.Is(err, pgx.ErrNoRows) {
			return "", err
		}
	}
	if found == "" && phone == "" && name != "" {
		err := tx.QueryRow(ctx, fmt.Sprintf(`SELECT id FROM %s WHERE shop_id = $1 AND lower(name) = lower($2) AND phone = '' ORDER BY created_at, id LIMIT 1`, t.party), shop, name).Scan(&found)
		if err != nil && !errors.Is(err, pgx.ErrNoRows) {
			return "", err
		}
	}
	if found != "" {
		// Learn missing identity details, never overwrite what is known.
		_, err := tx.Exec(ctx, fmt.Sprintf(`
			UPDATE %s SET
				name = CASE WHEN name = '' THEN $3 ELSE name END,
				phone = CASE WHEN phone = '' THEN $4 ELSE phone END
			WHERE shop_id = $1 AND id = $2 AND (name = '' OR phone = '')`, t.party), shop, found, name, phone)
		return found, err
	}
	newID := id
	if newID == "" {
		if err := tx.QueryRow(ctx, `SELECT gen_random_uuid()::text`).Scan(&newID); err != nil {
			return "", err
		}
	}
	if name == "" {
		name = map[ledgerKind]string{kindCustomer: "Mijoz", kindSupplier: "Ta'minotchi"}[k]
	}
	_, err := tx.Exec(ctx, fmt.Sprintf(`
		INSERT INTO %s (shop_id, id, name, phone, balance_uzs, created_at, updated_at)
		VALUES ($1, $2, $3, $4, 0, $5, $5)`, t.party), shop, newID, name, phone, createdAt)
	return newID, err
}

// projectLedger books one ledger line: idempotent by (shop, tx id) - a second delivery under any event id is
// a no-op (applied=false). The balance moves by a signed delta (a commutative sum, so out-of-order delivery
// converges) and is NOT clamped: it is the exact sum of what the kassas reported.
func projectLedger(ctx context.Context, tx pgx.Tx, shop, deviceID string, k ledgerKind, p ledgerPayload) (bool, error) {
	t := tablesFor(k)
	if strings.TrimSpace(p.ID) == "" {
		return false, reject("%s ledger line without id", t.tx)
	}
	if p.AmountUZS <= 0 {
		return false, reject("%s ledger line %s: bad amount", t.tx, p.ID)
	}
	var delta int64
	switch k {
	case kindCustomer:
		switch p.TxType {
		case "debt":
			delta = p.AmountUZS
		case "payment":
			delta = -p.AmountUZS
		default:
			return false, reject("customer_debt_tx %s: bad type %q", p.ID, p.TxType)
		}
	default:
		switch p.TxType {
		case "debt", "payment", "advance", "intake":
		default:
			return false, reject("supplier_tx %s: bad type %q", p.ID, p.TxType)
		}
		switch {
		case p.DeltaUZS != nil: // a fully paid intake line is a ledger entry with delta 0
			delta = *p.DeltaUZS
		case p.TxType == "debt" || p.TxType == "intake":
			delta = p.AmountUZS
		default:
			delta = -p.AmountUZS
		}
	}

	var seen bool
	if err := tx.QueryRow(ctx, fmt.Sprintf(`SELECT EXISTS (SELECT 1 FROM %s WHERE shop_id = $1 AND id = $2)`, t.tx), shop, p.ID).Scan(&seen); err != nil {
		return false, err
	}
	if seen {
		return false, nil
	}

	createdAt := p.CreatedAt
	if createdAt == "" {
		createdAt = utcNowISO()
	}
	kassa := p.KassaNo
	if kassa <= 0 {
		if err := tx.QueryRow(ctx, `SELECT COALESCE((SELECT kassa_no FROM devices WHERE shop_id = $1 AND device_id = $2), 0)`, shop, deviceID).Scan(&kassa); err != nil {
			return false, err
		}
	}

	var partyID string
	var err error
	if k == kindCustomer {
		phone := p.CustomerPhone
		if phone == "" {
			phone = p.Phone
		}
		partyID, err = resolveParty(ctx, tx, shop, k, p.CustomerID, p.CustomerName, phone, createdAt)
		if err != nil {
			return false, err
		}
		sale, rcpt := "", int64(0)
		if p.SaleID != nil {
			sale = *p.SaleID
		}
		if p.ReceiptNumber != nil {
			rcpt = *p.ReceiptNumber
		}
		_, err = tx.Exec(ctx, `
			INSERT INTO customer_debt_txs (shop_id, id, customer_id, customer_name, customer_phone, sale_id, receipt_number,
				tx_type, payment_method, amount_uzs, delta_uzs, balance_after_uzs, note, created_by, created_at, kassa_no, device_id)
			VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17)`,
			shop, p.ID, partyID, p.CustomerName, phone, sale, rcpt, p.TxType, p.PaymentMethod, p.AmountUZS, delta,
			p.BalanceAfterUZS, p.Note, p.CreatedBy, createdAt, kassa, deviceID)
	} else {
		partyID, err = resolveParty(ctx, tx, shop, k, p.SupplierID, p.SupplierName, p.SupplierPhone, createdAt)
		if err != nil {
			return false, err
		}
		_, err = tx.Exec(ctx, `
			INSERT INTO supplier_txs (shop_id, id, supplier_id, supplier_name, supplier_phone, tx_type, amount_uzs, delta_uzs,
				balance_after_uzs, note, created_by, created_at, kassa_no, device_id)
			VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)`,
			shop, p.ID, partyID, p.SupplierName, p.SupplierPhone, p.TxType, p.AmountUZS, delta,
			p.BalanceAfterUZS, p.Note, p.CreatedBy, createdAt, kassa, deviceID)
	}
	if err != nil {
		return false, err
	}
	_, err = tx.Exec(ctx, fmt.Sprintf(`
		UPDATE %s SET balance_uzs = balance_uzs + $3, updated_at = GREATEST(updated_at, $4)
		WHERE shop_id = $1 AND id = $2`, t.party), shop, partyID, delta, createdAt)
	return true, err
}

// projectIntakeLedger mirrors the desktop for an intake that did NOT emit its own supplier_tx
// (supplier_tx_emitted absent: phone / older senders): the unpaid part books on the supplier ledger under the
// deterministic id "si-<intake id>".
func projectIntakeLedger(ctx context.Context, tx pgx.Tx, shop, deviceID string, raw json.RawMessage) error {
	var in struct {
		ID           string `json:"id"`
		SupplierID   string `json:"supplier_id"`
		SupplierName string `json:"supplier_name"`
		ProductName  string `json:"product_name"`
		TotalCost    int64  `json:"total_cost"`
		DebtUZS      int64  `json:"debt_uzs"`
		CreatedBy    string `json:"created_by"`
		CreatedAt    string `json:"created_at"`
		Emitted      bool   `json:"supplier_tx_emitted"`
	}
	if err := json.Unmarshal(raw, &in); err != nil {
		return nil // the stock_intake case already validated the payload
	}
	if in.Emitted || in.TotalCost <= 0 || (in.SupplierID == "" && strings.TrimSpace(in.SupplierName) == "") {
		return nil
	}
	delta := in.DebtUZS
	_, err := projectLedger(ctx, tx, shop, deviceID, kindSupplier, ledgerPayload{
		ID: "si-" + in.ID, SupplierID: in.SupplierID, SupplierName: in.SupplierName, TxType: "intake",
		AmountUZS: in.TotalCost, DeltaUZS: &delta, Note: in.ProductName, CreatedBy: in.CreatedBy, CreatedAt: in.CreatedAt,
	})
	return err
}

// --- one-shot backfill of events accepted before migration 007 -------------------------------------------

// BackfillTenantState projects the customer_debt_tx / supplier_tx / stock_intake events already in sync_log
// into the structured tables, once (marker row in tenant_state_backfill). Safe to call on every start.
func (s *Store) BackfillTenantState(ctx context.Context) error {
	return backfillTenantState(ctx, s.pool.Pool)
}

func backfillTenantState(ctx context.Context, pool *pgxpool.Pool) error {
	var cursor int64
	for {
		done, next, err := backfillBatch(ctx, pool, cursor, 500)
		if err != nil {
			return err
		}
		if done {
			return nil
		}
		cursor = next
	}
}

func backfillBatch(ctx context.Context, pool *pgxpool.Pool, cursor int64, limit int) (done bool, next int64, err error) {
	tx, err := pool.Begin(ctx)
	if err != nil {
		return false, 0, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	if _, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock(hashtext('tenant_state_backfill'))`); err != nil {
		return false, 0, err
	}
	var marked bool
	if err := tx.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM tenant_state_backfill WHERE id = 1)`).Scan(&marked); err != nil {
		return false, 0, err
	}
	if marked {
		return true, 0, nil
	}
	type row struct {
		seq             int64
		shop, dev, kind string
		payload         []byte
	}
	rows, err := tx.Query(ctx, `
		SELECT seq, shop_id, device_id, event_type, payload::text
		FROM sync_log
		WHERE seq > $1 AND event_type IN ('customer_debt_tx', 'supplier_tx', 'stock_intake')
		ORDER BY seq LIMIT $2`, cursor, limit)
	if err != nil {
		return false, 0, err
	}
	var batch []row
	for rows.Next() {
		var r row
		var p string
		if err := rows.Scan(&r.seq, &r.shop, &r.dev, &r.kind, &p); err != nil {
			rows.Close()
			return false, 0, err
		}
		r.payload = []byte(p)
		batch = append(batch, r)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return false, 0, err
	}
	for _, r := range batch {
		sp, err := tx.Begin(ctx)
		if err != nil {
			return false, 0, err
		}
		var perr error
		switch r.kind {
		case "customer_debt_tx", "supplier_tx":
			var lp ledgerPayload
			if perr = json.Unmarshal(r.payload, &lp); perr == nil {
				k := kindCustomer
				if r.kind == "supplier_tx" {
					k = kindSupplier
				}
				_, perr = projectLedger(ctx, sp, r.shop, r.dev, k, lp)
			}
		default:
			perr = projectIntakeLedger(ctx, sp, r.shop, r.dev, r.payload)
		}
		if perr != nil {
			_ = sp.Rollback(ctx)
			var rej *errRejected
			var syn *json.SyntaxError
			var ute *json.UnmarshalTypeError
			if errors.As(perr, &rej) || errors.As(perr, &syn) || errors.As(perr, &ute) || isDataError(perr) {
				log.Printf("[backfill] seq %d (%s) skipped: %v", r.seq, r.kind, perr)
				continue
			}
			return false, 0, perr
		}
		if err := sp.Commit(ctx); err != nil {
			return false, 0, err
		}
		next = r.seq
	}
	if len(batch) < limit {
		if _, err := tx.Exec(ctx, `INSERT INTO tenant_state_backfill (id) VALUES (1) ON CONFLICT DO NOTHING`); err != nil {
			return false, 0, err
		}
		if err := tx.Commit(ctx); err != nil {
			return false, 0, err
		}
		return true, 0, nil
	}
	next = batch[len(batch)-1].seq
	if err := tx.Commit(ctx); err != nil {
		return false, 0, err
	}
	return false, next, nil
}
