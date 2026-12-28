package db

import (
	"context"
	"crypto/rand"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

const (
	// BigDiffThreshold: a closed shift whose |cash_diff| reaches this (so'm) needs the owner's attention.
	BigDiffThreshold = 10000
	// ForgottenAfter: an open shift older than this (or opened on an earlier Tashkent day) is "forgotten".
	ForgottenAfter = 14 * time.Hour
	bigDiffDays    = 14
)

var (
	ErrShiftNotFound   = errors.New("shift_not_found")
	ErrShiftNotPending = errors.New("shift_not_pending")
	ErrInvalidAmount   = errors.New("invalid_amount")
)

// ShiftFilter is the query of GET /api/v1/shifts. Status: "", open, closed, pending, forgotten, attention.
type ShiftFilter struct {
	Status  string
	Cashier string
	KassaNo int // 0 = any
	From    *time.Time
	To      *time.Time
	Limit   int
	Cursor  string
	Now     time.Time
}

// ShiftStore serves the owner's shift screens. Only PostgreSQL implements it (the handlers answer 501 otherwise).
// Every method is scoped to the shop carried by ctx.
type ShiftStore interface {
	ListShifts(ctx context.Context, f ShiftFilter) ([]models.ShiftView, string, error)
	ShiftSummary(ctx context.Context, now time.Time) (models.ShiftSummary, error)
	GetShift(ctx context.Context, id string, now time.Time) (*models.ShiftView, []models.CashOp, error)
	// AcceptShift takes the cash over (closed + pending only: ErrShiftNotPending) and appends a handover_accept
	// event (source "mobile") to the shop's sync_log so every kassa pulls it.
	AcceptShift(ctx context.Context, id string, receivedCash int64, acceptedBy string, now time.Time) (*models.ShiftView, error)
}

const shiftCols = `id, shift_number, cashier_name, opened_at, closed_at, opening_cash, expected_cash, actual_cash, cash_diff,
	total_cash_sales, total_card_sales, total_debt_sales, total_refunds, total_sales_count, net_profit, status, kassa_no,
	cash_diff_reason, staff_id, closed_by, close_kind, counted, handover_status, handover_cash, handover_at, handover_by`

// Attention conditions, $1 = now (timestamptz). Mirrored in Go by viewFlags.
const (
	sqlForgotten = `(status = 'open' AND (baribiz_safe_ts(opened_at) <= $1::timestamptz - interval '14 hours'
		OR (baribiz_safe_ts(opened_at) AT TIME ZONE 'Asia/Tashkent')::date < ($1::timestamptz AT TIME ZONE 'Asia/Tashkent')::date))`
	sqlPending   = `(status = 'closed' AND handover_status = 'pending')`
	sqlBigDiff   = `(status = 'closed' AND baribiz_safe_ts(closed_at) >= $1::timestamptz - interval '14 days' AND ABS(COALESCE(cash_diff, 0)) >= 10000)`
	sqlUncounted = `(status = 'closed' AND NOT counted AND handover_status <> 'accepted')`
)

func scanShiftView(row pgx.Row, now time.Time) (models.ShiftView, error) {
	var v models.ShiftView
	err := row.Scan(&v.ID, &v.ShiftNumber, &v.CashierName, &v.OpenedAt, &v.ClosedAt, &v.OpeningCash, &v.ExpectedCash,
		&v.ActualCash, &v.CashDiff, &v.TotalCashSales, &v.TotalCardSales, &v.TotalDebtSales, &v.TotalRefunds,
		&v.TotalSalesCount, &v.NetProfit, &v.Status, &v.KassaNo, &v.CashDiffReason, &v.StaffID, &v.ClosedBy, &v.CloseKind, &v.Counted,
		&v.HandoverStatus, &v.HandoverCash, &v.HandoverAt, &v.HandoverBy)
	if err != nil {
		return v, err
	}
	viewFlags(&v, now)
	return v, nil
}

func parseTS(s string) (time.Time, bool) {
	for _, layout := range []string{time.RFC3339Nano, time.RFC3339} {
		if t, err := time.Parse(layout, s); err == nil {
			return t, true
		}
	}
	return time.Time{}, false
}

// viewFlags fills IsForgotten and Attention (never nil, so the JSON is [] and not null).
func viewFlags(v *models.ShiftView, now time.Time) {
	att := []string{}
	switch v.Status {
	case "open":
		if t, ok := parseTS(v.OpenedAt); ok {
			a, b := t.In(tashkentZone), now.In(tashkentZone)
			ya, ma, da := a.Date()
			yb, mb, dd := b.Date()
			earlierDay := time.Date(ya, ma, da, 0, 0, 0, 0, time.UTC).Before(time.Date(yb, mb, dd, 0, 0, 0, 0, time.UTC))
			v.IsForgotten = now.Sub(t) >= ForgottenAfter || earlierDay
		}
		if v.IsForgotten {
			att = append(att, "forgotten")
		}
	case "closed":
		if v.HandoverStatus == "pending" {
			att = append(att, "pending_handover")
		}
		if v.CashDiff != nil && v.ClosedAt != nil && (*v.CashDiff >= BigDiffThreshold || -*v.CashDiff >= BigDiffThreshold) {
			if t, ok := parseTS(*v.ClosedAt); ok && !t.Before(now.AddDate(0, 0, -bigDiffDays)) {
				att = append(att, "big_diff")
			}
		}
		if !v.Counted && v.HandoverStatus != "accepted" {
			att = append(att, "uncounted")
		}
	}
	v.Attention = att
}

type shiftCursor struct {
	N  int64  `json:"n"`
	O  string `json:"o"`
	ID string `json:"id"`
}

// cursorNoTime marks a cursor whose last row has no parseable opened time (sorted last).
const cursorNoTime = "-"

// ErrInvalidShiftCursor is returned for a cursor that did not come from this API.
var ErrInvalidShiftCursor = errors.New("invalid_cursor")

func (s *Store) ListShifts(ctx context.Context, f ShiftFilter) ([]models.ShiftView, string, error) {
	if err := requireShop(ctx); err != nil {
		return nil, "", err
	}
	if f.Limit < 1 {
		f.Limit = 50
	}
	if f.Now.IsZero() {
		f.Now = time.Now()
	}
	args := []any{f.Now.UTC(), ShopFrom(ctx)}
	where := []string{"shop_id = $2", "$1::timestamptz IS NOT NULL"}
	add := func(cond string, v any) {
		args = append(args, v)
		where = append(where, strings.ReplaceAll(cond, "?", fmt.Sprintf("$%d", len(args))))
	}
	switch f.Status {
	case "":
	case "open", "closed":
		add("status = ?", f.Status)
	case "pending":
		where = append(where, sqlPending)
	case "forgotten":
		where = append(where, sqlForgotten)
	case "attention":
		where = append(where, "("+sqlForgotten+" OR "+sqlPending+" OR "+sqlBigDiff+" OR "+sqlUncounted+")")
	default:
		return nil, "", fmt.Errorf("invalid status %q", f.Status)
	}
	if f.Cashier != "" {
		add("lower(cashier_name) = lower(?)", f.Cashier)
	}
	if f.KassaNo > 0 {
		add("kassa_no = ?", f.KassaNo)
	}
	if f.From != nil {
		add("opened_ts >= ?::timestamptz", f.From.UTC())
	}
	if f.To != nil {
		add("opened_ts < ?::timestamptz", f.To.UTC())
	}
	if f.Cursor != "" {
		raw, err := base64.RawURLEncoding.DecodeString(f.Cursor)
		var c shiftCursor
		if err != nil || json.Unmarshal(raw, &c) != nil || c.ID == "" {
			return nil, "", ErrInvalidShiftCursor
		}
		// Order is (opened time, id) newest first, NOT the per-kassa shift_number (two kassas count separately).
		// c.O is the opened time of the last row (an old cursor carries the raw opened_at text; both parse).
		if c.O == cursorNoTime {
			args = append(args, c.ID)
			where = append(where, fmt.Sprintf("(opened_ts IS NULL AND id < $%d::text)", len(args)))
		} else {
			if _, ok := parseTS(c.O); !ok {
				return nil, "", ErrInvalidShiftCursor
			}
			args = append(args, c.O, c.ID)
			n := len(args)
			where = append(where, fmt.Sprintf("(opened_ts IS NULL OR opened_ts < ($%d::text)::timestamptz OR (opened_ts = ($%d::text)::timestamptz AND id < $%d::text))", n-1, n-1, n))
		}
	}
	args = append(args, f.Limit+1)
	q := `SELECT ` + shiftCols + ` FROM shifts WHERE ` + strings.Join(where, " AND ") +
		fmt.Sprintf(` ORDER BY opened_ts DESC NULLS LAST, id DESC LIMIT $%d`, len(args))
	rows, err := s.pool.Query(ctx, q, args...)
	if err != nil {
		return nil, "", err
	}
	defer rows.Close()
	out := make([]models.ShiftView, 0, f.Limit)
	next := ""
	for rows.Next() {
		v, err := scanShiftView(rows, f.Now)
		if err != nil {
			return nil, "", err
		}
		if len(out) == f.Limit {
			last := out[len(out)-1]
			o := cursorNoTime
			if t, ok := parseTS(last.OpenedAt); ok {
				o = t.UTC().Format(time.RFC3339Nano)
			}
			b, _ := json.Marshal(shiftCursor{N: last.ShiftNumber, O: o, ID: last.ID})
			next = base64.RawURLEncoding.EncodeToString(b)
			break
		}
		out = append(out, v)
	}
	return out, next, rows.Err()
}

func (s *Store) ShiftSummary(ctx context.Context, now time.Time) (models.ShiftSummary, error) {
	if err := requireShop(ctx); err != nil {
		return models.ShiftSummary{}, err
	}
	out := models.ShiftSummary{BigDiffThreshold: BigDiffThreshold}
	err := s.pool.QueryRow(ctx, `
		SELECT
			COUNT(*) FILTER (WHERE `+sqlPending+`),
			COUNT(*) FILTER (WHERE `+sqlForgotten+`),
			COUNT(*) FILTER (WHERE `+sqlBigDiff+`),
			COUNT(*) FILTER (WHERE `+sqlUncounted+`)
		FROM shifts WHERE shop_id = $2
	`, now.UTC(), ShopFrom(ctx)).Scan(&out.PendingHandover, &out.ForgottenOpen, &out.BigDiff, &out.Uncounted)
	return out, err
}

func (s *Store) GetShift(ctx context.Context, id string, now time.Time) (*models.ShiftView, []models.CashOp, error) {
	if err := requireShop(ctx); err != nil {
		return nil, nil, err
	}
	shop := ShopFrom(ctx)
	v, err := scanShiftView(s.pool.QueryRow(ctx, `SELECT `+shiftCols+` FROM shifts WHERE shop_id = $1 AND id = $2`, shop, id), now)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, nil, ErrShiftNotFound
	}
	if err != nil {
		return nil, nil, err
	}
	rows, err := s.pool.Query(ctx, `
		SELECT id, shift_id, kind, amount_uzs, reason, note, counterpart_shift_id, created_by, created_at
		FROM cash_ops WHERE shop_id = $1 AND shift_id = $2 ORDER BY created_at, id
	`, shop, id)
	if err != nil {
		return nil, nil, err
	}
	defer rows.Close()
	ops := []models.CashOp{}
	for rows.Next() {
		var o models.CashOp
		if err := rows.Scan(&o.ID, &o.ShiftID, &o.Kind, &o.AmountUZS, &o.Reason, &o.Note, &o.CounterpartShiftID, &o.CreatedBy, &o.CreatedAt); err != nil {
			return nil, nil, err
		}
		ops = append(ops, o)
	}
	return &v, ops, rows.Err()
}

func (s *Store) AcceptShift(ctx context.Context, id string, receivedCash int64, acceptedBy string, now time.Time) (*models.ShiftView, error) {
	v, err := s.acceptShift(ctx, id, receivedCash, acceptedBy, now)
	return v, mapBusy(err)
}

func (s *Store) acceptShift(ctx context.Context, id string, receivedCash int64, acceptedBy string, now time.Time) (*models.ShiftView, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	if receivedCash < 0 {
		return nil, ErrInvalidAmount
	}
	shop := ShopFrom(ctx)
	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return nil, err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	// Same per-shop lock as the push path: the appended log row gets its seq in commit order.
	if err := setLockTimeout(ctx, tx); err != nil {
		return nil, err
	}
	if _, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock(hashtext('sync_log:' || $1))`, shop); err != nil {
		return nil, err
	}
	at := now.UTC().Format(time.RFC3339)
	h := models.HandoverAccept{ShiftID: id, ReceivedCash: receivedCash, AcceptedBy: acceptedBy, AcceptedAt: at, Source: "mobile"}
	applied, known, err := acceptHandover(ctx, tx, shop, h)
	if err != nil {
		return nil, err
	}
	if !known {
		return nil, ErrShiftNotFound
	}
	if !applied {
		return nil, ErrShiftNotPending
	}
	var rnd [8]byte
	if _, err := rand.Read(rnd[:]); err != nil {
		return nil, err
	}
	payload, _ := json.Marshal(h)
	evID := "srv-handover-" + hex.EncodeToString(rnd[:])
	if _, err := tx.Exec(ctx, `
		INSERT INTO sync_events (id, device_id, event_type, entity_id, shop_id) VALUES ($1, $2, 'handover_accept', $3, $4)
		ON CONFLICT (shop_id, id) DO NOTHING
	`, evID, "mobile-api", id, shop); err != nil {
		return nil, err
	}
	if err := appendSyncLog(ctx, tx, "mobile-api", models.OutboxEvent{
		ID: evID, EventType: "handover_accept", EntityID: id, Payload: payload, CreatedAt: at,
	}); err != nil {
		return nil, err
	}
	v, err := scanShiftView(tx.QueryRow(ctx, `SELECT `+shiftCols+` FROM shifts WHERE shop_id = $1 AND id = $2`, shop, id), now)
	if err != nil {
		return nil, err
	}
	if err := tx.Commit(ctx); err != nil {
		return nil, err
	}
	return &v, nil
}
