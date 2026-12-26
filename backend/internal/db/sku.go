package db

import (
	"context"
	"encoding/json"
	"strconv"
	"strings"

	"github.com/jackc/pgx/v5"
)

// SKU uniqueness (docs/SYNC_PROTOCOL.md "SKU rule"): per shop, an ACTIVE product owns its SKU
// (case-insensitive). The server is the only arbiter and processes events one at a time, so "the later event
// loses" is deterministic: a product_upsert whose SKU is already owned by ANOTHER active product is stored (and
// relayed) with the first free suffix: "879" -> "879-2" -> "879-3" ... The relayed payload carries
// sku (final), sku_requested (what the sender wanted) and sku_conflict=true so a kassa that applies it can
// adopt the final SKU and show the owner a notice. Unknown fields are ignored by older clients.

const maxSKUSuffixTries = 50

// uniqueSKU returns the first free variant of sku (sku, sku-2, sku-3, ...) and whether it differs from sku.
// taken reports whether a candidate is owned by another active product. After maxSKUSuffixTries the product id
// is the suffix, which is unique by construction.
func uniqueSKU(sku, productID string, taken func(candidate string) (bool, error)) (string, bool, error) {
	for n := 1; n <= maxSKUSuffixTries; n++ {
		cand := sku
		if n > 1 {
			cand = sku + "-" + strconv.Itoa(n)
		}
		t, err := taken(cand)
		if err != nil {
			return "", false, err
		}
		if !t {
			return cand, n > 1, nil
		}
	}
	return sku + "-" + productID, true, nil
}

// skuNeedsCheck: only an incoming SKU of a product that stays/becomes active can collide.
func skuNeedsCheck(flags productUpsertFlags, sku string, active bool) bool {
	return flags.skuSet && strings.TrimSpace(sku) != "" && (!flags.activeSet || active)
}

// resolveProductSKU applies the rule against PostgreSQL inside the event's transaction.
func resolveProductSKU(ctx context.Context, tx pgx.Tx, shop, productID, sku string) (string, bool, error) {
	return uniqueSKU(strings.TrimSpace(sku), productID, func(cand string) (bool, error) {
		var taken bool
		err := tx.QueryRow(ctx, `
			SELECT EXISTS (
				SELECT 1 FROM products
				WHERE shop_id = $1 AND is_active AND id <> $2 AND lower(sku) = lower($3)
			)`, shop, productID, cand).Scan(&taken)
		return taken, err
	})
}

// withSKUConflict rewrites the relayed payload of a product_upsert: final sku, the requested one and the flag.
func withSKUConflict(raw []byte, finalSKU, requested string) ([]byte, bool) {
	var m map[string]json.RawMessage
	if err := json.Unmarshal(raw, &m); err != nil || m == nil {
		return nil, false
	}
	for k, v := range map[string]string{"sku": finalSKU, "sku_requested": requested} {
		b, err := json.Marshal(v)
		if err != nil {
			return nil, false
		}
		m[k] = b
	}
	m["sku_conflict"] = json.RawMessage("true")
	out, err := json.Marshal(m)
	if err != nil {
		return nil, false
	}
	return out, true
}

func (l *LocalStore) skuTakenLocked(productID, cand string) bool {
	for k, o := range l.data.Products {
		if o.IsActive && k != productID && strings.EqualFold(o.SKU, cand) {
			return true
		}
	}
	return false
}
