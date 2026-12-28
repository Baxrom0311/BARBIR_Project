package db

import (
	"context"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"strings"

	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5"
)

// Clothing modules (docs/design/business-types.md, docs/SYNC_PROTOCOL.md "Clothing modules"): product variants,
// exchange links and seasonal discount rules. Every statement is shop-scoped.

//go:embed migrations/038_clothing_modules.sql
var clothingModulesSQL string

// putProductVariant applies a product_variant_upsert: last writer wins by updated_at (same rule as products), a
// stale edit changes nothing (won = false). stock_qty is never taken from the payload: a new variant starts at 0,
// an existing one keeps its stock. product_id is fixed at creation (the product keeps the aggregate stock).
//
// Barcode rule: a barcode already used by ANOTHER variant of the shop is not an error (the event is still
// applied, so the kassa stops resending it): this variant is stored without a barcode and conflict = true.
func putProductVariant(ctx context.Context, tx pgx.Tx, shop string, v models.ProductVariant) (won, conflict bool, err error) {
	barcode := v.Barcode
	if barcode != "" {
		var other string
		qerr := tx.QueryRow(ctx, `SELECT id FROM product_variants WHERE shop_id = $1 AND barcode = $2 AND id <> $3 LIMIT 1`,
			shop, barcode, v.ID).Scan(&other)
		switch {
		case qerr == nil:
			barcode, conflict = "", true
		case !errors.Is(qerr, pgx.ErrNoRows):
			return false, false, qerr
		}
	}
	tag, err := tx.Exec(ctx, `
		INSERT INTO product_variants (shop_id, id, product_id, size, color, sku, barcode, sale_price, stock_qty, is_active, created_at, updated_at)
		VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 0, $9, $10, $11)
		ON CONFLICT (shop_id, id) DO UPDATE SET
			size       = EXCLUDED.size,
			color      = EXCLUDED.color,
			sku        = EXCLUDED.sku,
			barcode    = EXCLUDED.barcode,
			sale_price = EXCLUDED.sale_price,
			is_active  = EXCLUDED.is_active,
			updated_at = EXCLUDED.updated_at
		WHERE COALESCE(baribiz_safe_ts(EXCLUDED.updated_at), '-infinity'::timestamptz)
		   >= COALESCE(baribiz_safe_ts(product_variants.updated_at), '-infinity'::timestamptz)
	`, shop, v.ID, v.ProductID, v.Size, v.Color, v.SKU, barcode, v.SalePrice, v.IsActive, v.CreatedAt, v.UpdatedAt)
	if err != nil {
		return false, false, err
	}
	return tag.RowsAffected() == 1, conflict, nil
}

// withVariantBarcodeConflict rewrites a product_variant_upsert payload for the pull log after a barcode conflict:
// "barcode" becomes "", "barcode_requested" keeps what the sender asked for and "barcode_conflict" is true (same
// shape as the product SKU conflict), so every kassa stores the same variant.
func withVariantBarcodeConflict(raw []byte, requested string) ([]byte, bool) {
	var m map[string]json.RawMessage
	if err := json.Unmarshal(raw, &m); err != nil || m == nil {
		return nil, false
	}
	for k, v := range map[string]string{"barcode": "", "barcode_requested": requested} {
		b, err := json.Marshal(v)
		if err != nil {
			return nil, false
		}
		m[k] = b
	}
	m["barcode_conflict"] = json.RawMessage("true")
	out, err := json.Marshal(m)
	if err != nil {
		return nil, false
	}
	return out, true
}

// moveVariantStock adds delta to a variant's stock. An empty or unknown variant id changes nothing (the product
// stock, which is the aggregate, has already moved).
func moveVariantStock(ctx context.Context, tx pgx.Tx, shop, variantID string, delta int64) error {
	variantID = strings.TrimSpace(variantID)
	if variantID == "" || delta == 0 {
		return nil
	}
	if _, err := tx.Exec(ctx, `UPDATE product_variants SET stock_qty = stock_qty + $1 WHERE shop_id = $2 AND id = $3`,
		delta, shop, variantID); err != nil {
		return fmt.Errorf("variant stock update %s: %w", variantID, err)
	}
	return nil
}

// putDiscountRule applies a discount_rule_upsert: last writer wins by updated_at; a stale rule changes nothing.
func putDiscountRule(ctx context.Context, tx pgx.Tx, shop string, r models.DiscountRule) (bool, error) {
	cats, err := json.Marshal(r.Categories)
	if err != nil {
		return false, err
	}
	ids, err := json.Marshal(r.ProductIDs)
	if err != nil {
		return false, err
	}
	tag, err := tx.Exec(ctx, `
		INSERT INTO discount_rules (shop_id, id, name, percent, starts_on, ends_on, scope, categories, product_ids, is_active, created_at, updated_at)
		VALUES ($1, $2, $3, $4, $5, $6, $7, $8::jsonb, $9::jsonb, $10, $11, $12)
		ON CONFLICT (shop_id, id) DO UPDATE SET
			name        = EXCLUDED.name,
			percent     = EXCLUDED.percent,
			starts_on   = EXCLUDED.starts_on,
			ends_on     = EXCLUDED.ends_on,
			scope       = EXCLUDED.scope,
			categories  = EXCLUDED.categories,
			product_ids = EXCLUDED.product_ids,
			is_active   = EXCLUDED.is_active,
			updated_at  = EXCLUDED.updated_at
		WHERE COALESCE(baribiz_safe_ts(EXCLUDED.updated_at), '-infinity'::timestamptz)
		   >= COALESCE(baribiz_safe_ts(discount_rules.updated_at), '-infinity'::timestamptz)
	`, shop, r.ID, r.Name, r.Percent, r.StartsOn, r.EndsOn, r.Scope, string(cats), string(ids), r.IsActive, r.CreatedAt, r.UpdatedAt)
	if err != nil {
		return false, err
	}
	return tag.RowsAffected() == 1, nil
}

// VariantLister is the optional extension of Repository that loads product variants for GET /products. Only
// the PostgreSQL store has it (the zero-dependency store relays variant events without projecting them).
type VariantLister interface {
	ListProductVariants(ctx context.Context, productIDs []string) (map[string][]models.ProductVariant, error)
}

// ListProductVariants returns the ACTIVE variants of the given products of the shop, grouped by product id and
// sorted by size then colour. One query for the whole page.
func (s *Store) ListProductVariants(ctx context.Context, productIDs []string) (map[string][]models.ProductVariant, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	out := map[string][]models.ProductVariant{}
	if len(productIDs) == 0 {
		return out, nil
	}
	rows, err := s.pool.Query(ctx, `
		SELECT id, product_id, size, color, sku, barcode, sale_price, stock_qty, is_active, created_at, updated_at
		FROM product_variants
		WHERE shop_id = $1 AND product_id = ANY($2::text[]) AND is_active = TRUE
		ORDER BY product_id, size, color, id
	`, ShopFrom(ctx), productIDs)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	for rows.Next() {
		var v models.ProductVariant
		if err := rows.Scan(&v.ID, &v.ProductID, &v.Size, &v.Color, &v.SKU, &v.Barcode, &v.SalePrice,
			&v.StockQty, &v.IsActive, &v.CreatedAt, &v.UpdatedAt); err != nil {
			return nil, err
		}
		out[v.ProductID] = append(out[v.ProductID], v)
	}
	return out, rows.Err()
}
