package models

import (
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"
	"unicode/utf8"
)

// Clothing modules (docs/design/business-types.md: variants, exchange, seasonal_discounts). Wire contract:
// docs/SYNC_PROTOCOL.md "Clothing modules". The kassa is the producer; the phone / web may produce later.

// ProductVariant is one size / colour of a product (event product_variant_upsert, GET /products "variants").
// SalePrice nil = the product's sale_price. StockQty is the variant's share of the product stock: it only moves
// through sale / stock_intake events, the value in an upsert payload is ignored.
type ProductVariant struct {
	ID        string `json:"id"`
	ProductID string `json:"product_id"`
	Size      string `json:"size"`
	Color     string `json:"color"`
	SKU       string `json:"sku"`
	Barcode   string `json:"barcode"`
	SalePrice *int64 `json:"sale_price"`
	StockQty  int64  `json:"stock_qty"`
	IsActive  bool   `json:"is_active"`
	CreatedAt string `json:"created_at,omitempty"`
	UpdatedAt string `json:"updated_at"`
}

// Variant limits.
const (
	maxClothingIDLen    = 100
	maxVariantAttrRunes = 40
	maxVariantCodeLen   = 64
)

// ParseProductVariant decodes and validates a product_variant_upsert payload. Text fields are trimmed; an absent
// is_active means true. Missing id / product_id, a negative price or oversized fields are refused.
func ParseProductVariant(raw []byte) (ProductVariant, error) {
	var v ProductVariant
	if err := json.Unmarshal(raw, &v); err != nil {
		return ProductVariant{}, err
	}
	var probe struct {
		IsActive *bool `json:"is_active"`
	}
	if err := json.Unmarshal(raw, &probe); err != nil {
		return ProductVariant{}, err
	}
	v.IsActive = probe.IsActive == nil || *probe.IsActive
	v.ID = strings.TrimSpace(v.ID)
	v.ProductID = strings.TrimSpace(v.ProductID)
	v.Size = strings.TrimSpace(v.Size)
	v.Color = strings.TrimSpace(v.Color)
	v.SKU = strings.TrimSpace(v.SKU)
	v.Barcode = strings.TrimSpace(v.Barcode)
	v.CreatedAt = strings.TrimSpace(v.CreatedAt)
	v.UpdatedAt = strings.TrimSpace(v.UpdatedAt)
	switch {
	case v.ID == "" || len(v.ID) > maxClothingIDLen:
		return ProductVariant{}, errors.New("variant id missing or too long")
	case v.ProductID == "" || len(v.ProductID) > maxClothingIDLen:
		return ProductVariant{}, errors.New("variant product_id missing or too long")
	case utf8.RuneCountInString(v.Size) > maxVariantAttrRunes || utf8.RuneCountInString(v.Color) > maxVariantAttrRunes:
		return ProductVariant{}, errors.New("variant size / color too long")
	case len(v.SKU) > maxVariantCodeLen || len(v.Barcode) > maxVariantCodeLen:
		return ProductVariant{}, errors.New("variant sku / barcode too long")
	case v.SalePrice != nil && *v.SalePrice < 0:
		return ProductVariant{}, errors.New("variant sale_price must not be negative")
	}
	v.StockQty = 0 // never taken from the wire
	return v, nil
}

// Discount rule scopes.
const (
	DiscountScopeAll      = "all"
	DiscountScopeCategory = "category"
	DiscountScopeProducts = "products"
)

// Discount rule limits.
const (
	DiscountMinPercent        = 1
	DiscountMaxPercent        = 90
	maxDiscountNameRunes      = 80
	maxDiscountProductIDs     = 500
	maxDiscountCategories     = 50
	maxDiscountCategoryRunes  = 80
	discountDateLayout        = "2006-01-02"
	maxDiscountRulePayloadLen = 64 << 10
)

// DiscountRule is a seasonal / collection discount (event discount_rule_upsert). The kassa applies it to the
// lines it matches; the server keeps and relays the rule. Deleting a rule is IsActive = false.
type DiscountRule struct {
	ID         string   `json:"id"`
	Name       string   `json:"name"`
	Percent    int      `json:"percent"`
	StartsOn   string   `json:"starts_on"`
	EndsOn     string   `json:"ends_on"`
	Scope      string   `json:"scope"`
	Categories []string `json:"categories"`
	ProductIDs []string `json:"product_ids"`
	IsActive   bool     `json:"is_active"`
	CreatedAt  string   `json:"created_at,omitempty"`
	UpdatedAt  string   `json:"updated_at"`
}

// ParseDiscountRule decodes and validates a discount_rule_upsert payload: percent 1..90, starts_on <= ends_on
// (YYYY-MM-DD), scope all|category|products, name 1..80 characters, at most 500 product ids and 50 categories.
// An absent is_active means true; absent lists become empty.
func ParseDiscountRule(raw []byte) (DiscountRule, error) {
	if len(raw) > maxDiscountRulePayloadLen {
		return DiscountRule{}, errors.New("discount rule too large")
	}
	var r DiscountRule
	if err := json.Unmarshal(raw, &r); err != nil {
		return DiscountRule{}, err
	}
	var probe struct {
		IsActive *bool `json:"is_active"`
	}
	if err := json.Unmarshal(raw, &probe); err != nil {
		return DiscountRule{}, err
	}
	r.IsActive = probe.IsActive == nil || *probe.IsActive
	r.ID = strings.TrimSpace(r.ID)
	r.Name = strings.TrimSpace(r.Name)
	r.StartsOn = strings.TrimSpace(r.StartsOn)
	r.EndsOn = strings.TrimSpace(r.EndsOn)
	r.Scope = strings.TrimSpace(strings.ToLower(r.Scope))
	r.CreatedAt = strings.TrimSpace(r.CreatedAt)
	r.UpdatedAt = strings.TrimSpace(r.UpdatedAt)
	if r.ID == "" || len(r.ID) > maxClothingIDLen {
		return DiscountRule{}, errors.New("discount rule id missing or too long")
	}
	if r.Name == "" || utf8.RuneCountInString(r.Name) > maxDiscountNameRunes {
		return DiscountRule{}, fmt.Errorf("discount rule name must be 1..%d characters", maxDiscountNameRunes)
	}
	if r.Percent < DiscountMinPercent || r.Percent > DiscountMaxPercent {
		return DiscountRule{}, fmt.Errorf("discount percent must be %d..%d", DiscountMinPercent, DiscountMaxPercent)
	}
	starts, err := time.Parse(discountDateLayout, r.StartsOn)
	if err != nil {
		return DiscountRule{}, errors.New("starts_on must be YYYY-MM-DD")
	}
	ends, err := time.Parse(discountDateLayout, r.EndsOn)
	if err != nil {
		return DiscountRule{}, errors.New("ends_on must be YYYY-MM-DD")
	}
	if ends.Before(starts) {
		return DiscountRule{}, errors.New("ends_on is before starts_on")
	}
	switch r.Scope {
	case DiscountScopeAll, DiscountScopeCategory, DiscountScopeProducts:
	default:
		return DiscountRule{}, fmt.Errorf("scope %q is not all|category|products", r.Scope)
	}
	if len(r.Categories) > maxDiscountCategories {
		return DiscountRule{}, fmt.Errorf("at most %d categories", maxDiscountCategories)
	}
	if len(r.ProductIDs) > maxDiscountProductIDs {
		return DiscountRule{}, fmt.Errorf("at most %d product ids", maxDiscountProductIDs)
	}
	cats := make([]string, 0, len(r.Categories))
	for _, c := range r.Categories {
		c = strings.TrimSpace(c)
		if c == "" {
			continue
		}
		if utf8.RuneCountInString(c) > maxDiscountCategoryRunes {
			return DiscountRule{}, errors.New("category name too long")
		}
		cats = append(cats, c)
	}
	ids := make([]string, 0, len(r.ProductIDs))
	for _, id := range r.ProductIDs {
		id = strings.TrimSpace(id)
		if id == "" {
			continue
		}
		if len(id) > maxClothingIDLen {
			return DiscountRule{}, errors.New("product id too long")
		}
		ids = append(ids, id)
	}
	r.Categories, r.ProductIDs = cats, ids
	return r, nil
}

// Sale line / sale limits of the clothing fields. A paid sale is never refused for them: oversized values are
// cut (labels) or dropped (ids).
const (
	maxVariantLabelRunes = 200
)

// NormalizeClothing trims the optional clothing fields of a sale (exchange_id, item variant / discount fields):
// an oversized id is dropped, an oversized label or discount name is cut. Never fails.
func (s *SaleRecord) NormalizeClothing() {
	s.ExchangeID = clampID(s.ExchangeID)
	for i := range s.Items {
		it := &s.Items[i]
		it.VariantID = clampID(it.VariantID)
		it.VariantLabel = cutRunes(strings.TrimSpace(it.VariantLabel), maxVariantLabelRunes)
		it.DiscountName = cutRunes(strings.TrimSpace(it.DiscountName), maxDiscountNameRunes)
	}
}

// NormalizeVariant trims the optional variant_id of an intake (an oversized id is dropped).
func (r *StockIntakeRecord) NormalizeVariant() {
	r.VariantID = clampID(r.VariantID)
}

func clampID(id string) string {
	id = strings.TrimSpace(id)
	if len(id) > maxClothingIDLen {
		return ""
	}
	return id
}
