package db

import (
	"context"
	"encoding/json"
	"strings"

	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5"
)

// Out-of-order sync reconciliation (migration 015). Two devices push independently and offline, so an event can
// reach the server before the event it depends on. Instead of dropping the effect, it is parked here and applied
// when the missing piece arrives. Everything runs inside the event's own transaction/savepoint.

// recordPendingStockMove parks a stock delta for a product the server does not know yet (neither by id nor by
// barcode). It is applied by applyPendingStockMoves when the product_upsert arrives. A move without any key or
// with a zero delta has nothing to reconcile and is skipped.
func recordPendingStockMove(ctx context.Context, tx pgx.Tx, shop, productID, barcode string, delta int64, source, eventRef string) error {
	productID = strings.TrimSpace(productID)
	barcode = strings.TrimSpace(barcode)
	if delta == 0 || (productID == "" && barcode == "") {
		return nil
	}
	_, err := tx.Exec(ctx, `
		INSERT INTO pending_stock_moves (shop_id, product_id, barcode, delta_base, source, event_ref)
		VALUES ($1, $2, $3, $4, $5, $6)
	`, shop, productID, barcode, delta, source, eventRef)
	return err
}

// applyPendingStockMoves adds every parked delta that belongs to this product (same id, or same non-empty
// barcode) to its stock and removes the parked rows. No-op when nothing is parked. A stockless dish
// (track_stock = false while the shop's profile enables selling without stock, see stocklessEnabled) never gets
// stock: its parked rows are removed without effect (a data-modifying CTE always runs, even when the UPDATE matches
// nothing). In a shop every product takes its parked moves, whatever its track_stock.
func applyPendingStockMoves(ctx context.Context, tx pgx.Tx, shop, productID, barcode string) error {
	stockless, err := stocklessEnabled(ctx, tx, shop)
	if err != nil {
		return err
	}
	_, err = tx.Exec(ctx, `
		WITH taken AS (
			DELETE FROM pending_stock_moves
			WHERE shop_id = $1 AND ((product_id <> '' AND product_id = $2) OR (barcode <> '' AND barcode = $3))
			RETURNING delta_base
		)
		UPDATE products SET stock_qty = stock_qty + (SELECT COALESCE(SUM(delta_base), 0)::bigint FROM taken)
		WHERE shop_id = $1 AND id = $2 AND (track_stock OR NOT $4::boolean) AND EXISTS (SELECT 1 FROM taken)
	`, shop, productID, strings.TrimSpace(barcode), stockless)
	return err
}

// stashHandover keeps a handover_accept whose shift the server has not seen yet. The first accept wins.
func stashHandover(ctx context.Context, tx pgx.Tx, shop string, h models.HandoverAccept) error {
	_, err := tx.Exec(ctx, `
		INSERT INTO pending_handover_accepts (shop_id, shift_id, received_cash, accepted_by, accepted_at)
		VALUES ($1, $2, $3, $4, $5)
		ON CONFLICT (shop_id, shift_id) DO NOTHING
	`, shop, h.ShiftID, h.ReceivedCash, h.AcceptedBy, h.AcceptedAt)
	return err
}

// applyPendingHandover applies a stashed accept to the shift that was just closed (only a closed shift that is
// still pending takes it) and always removes the stash row.
func applyPendingHandover(ctx context.Context, tx pgx.Tx, shop, shiftID string) error {
	_, err := tx.Exec(ctx, `
		WITH taken AS (
			DELETE FROM pending_handover_accepts WHERE shop_id = $1 AND shift_id = $2
			RETURNING received_cash, accepted_by, accepted_at
		)
		UPDATE shifts SET handover_status = 'accepted', handover_cash = t.received_cash,
		       handover_at = t.accepted_at, handover_by = t.accepted_by
		FROM taken t
		WHERE shifts.shop_id = $1 AND shifts.id = $2 AND shifts.status = 'closed' AND shifts.handover_status = 'pending'
	`, shop, shiftID)
	return err
}

// fillProductWireFields adds cost_price / is_active to a product_upsert payload that omitted them, so the event
// relayed to the other kassas always satisfies their (strict) Product struct. Fields the sender did send are
// never touched. ok=false when the payload is not a JSON object.
func fillProductWireFields(raw []byte, costPrice int64, isActive, needCost, needActive bool) ([]byte, bool) {
	var m map[string]json.RawMessage
	if err := json.Unmarshal(raw, &m); err != nil || m == nil {
		return nil, false
	}
	if needCost {
		b, err := json.Marshal(costPrice)
		if err != nil {
			return nil, false
		}
		m["cost_price"] = b
	}
	if needActive {
		b, err := json.Marshal(isActive)
		if err != nil {
			return nil, false
		}
		m["is_active"] = b
	}
	out, err := json.Marshal(m)
	if err != nil {
		return nil, false
	}
	return out, true
}
