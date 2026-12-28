package models

import (
	"encoding/json"
	"errors"
	"fmt"
	"sort"
	"strings"
	"unicode/utf8"
)

// Wholesale price lists (module "wholesale", docs/design/business-types.md). Same rules as the kassa
// (desktop/src/wholesale.rs):
//   - "Chakana" (retail) is the default and is not stored: a product's sale_price.
//   - Named lists ("Ulgurji", "Usta" ...) travel as price_list_upsert {id, name, sort_order, deleted, updated_at}.
//   - A product's price in a list travels as product_price_upsert {product_id, price_list_id, price, tiers,
//     updated_at}; price null = the product's sale_price. Tiers: from min_qty BASE units (dona, or thousandths of
//     kg / litr / metr) the price per base unit is price. The reserved list id "chakana" carries tiers only.
//   - A customer's list travels as customer_price_list {customer_id, customer_name, phone, price_list_id, updated_at}.
// Every row is last writer wins by updated_at (FeaturesNewer).

// RetailPriceListID is the reserved id of the default list (tiers only, never a price_lists row).
const RetailPriceListID = "chakana"

// Limits of the wholesale payloads.
const (
	MaxPriceListName  = 40
	MaxPriceTiers     = 5
	MaxPriceUZS       = int64(1_000_000_000_000)
	maxPriceListIDLen = 64
	maxCustomerText   = 120
)

// PriceList is one named price list.
type PriceList struct {
	ID        string `json:"id"`
	Name      string `json:"name"`
	SortOrder int    `json:"sort_order"`
	Deleted   bool   `json:"deleted"`
	UpdatedAt string `json:"updated_at"`
}

// PriceTier: from MinQty base units the price per base unit is Price.
type PriceTier struct {
	MinQty int64 `json:"min_qty"`
	Price  int64 `json:"price"`
}

// ProductPrice is one product's price in one list (Price nil = sale_price).
type ProductPrice struct {
	ProductID   string      `json:"product_id"`
	PriceListID string      `json:"price_list_id"`
	Price       *int64      `json:"price"`
	Tiers       []PriceTier `json:"tiers"`
	UpdatedAt   string      `json:"updated_at"`
}

// Removed reports whether the row carries nothing (a removal).
func (p ProductPrice) Removed() bool { return p.Price == nil && len(p.Tiers) == 0 }

// CustomerPriceList assigns a list to a customer ("" = Chakana).
type CustomerPriceList struct {
	CustomerID   string `json:"customer_id"`
	CustomerName string `json:"customer_name"`
	Phone        string `json:"phone"`
	PriceListID  string `json:"price_list_id"`
	UpdatedAt    string `json:"updated_at"`
}

func cleanID(raw, what string) (string, error) {
	id := strings.TrimSpace(raw)
	if id == "" || len(id) > maxPriceListIDLen {
		return "", fmt.Errorf("bad %s %q", what, raw)
	}
	return id, nil
}

// ParsePriceList validates a price_list_upsert payload.
func ParsePriceList(raw []byte) (PriceList, error) {
	var p PriceList
	if err := json.Unmarshal(raw, &p); err != nil {
		return PriceList{}, fmt.Errorf("price list: %v", err)
	}
	id, err := cleanID(p.ID, "price list id")
	if err != nil {
		return PriceList{}, err
	}
	if strings.EqualFold(id, RetailPriceListID) {
		return PriceList{}, errors.New("price list id \"chakana\" is reserved")
	}
	p.ID = id
	p.Name = strings.TrimSpace(p.Name)
	if !p.Deleted && p.Name == "" {
		return PriceList{}, errors.New("price list without name")
	}
	if utf8.RuneCountInString(p.Name) > MaxPriceListName {
		return PriceList{}, fmt.Errorf("price list name longer than %d characters", MaxPriceListName)
	}
	if p.SortOrder < 0 || p.SortOrder > 10_000 {
		return PriceList{}, errors.New("bad sort_order")
	}
	p.UpdatedAt = strings.TrimSpace(p.UpdatedAt)
	return p, nil
}

// NormalizeTiers sorts tiers by MinQty and refuses bad ones (min_qty > 0, 0 <= price <= MaxPriceUZS, distinct
// min_qty, at most MaxPriceTiers).
func NormalizeTiers(in []PriceTier) ([]PriceTier, error) {
	if len(in) > MaxPriceTiers {
		return nil, fmt.Errorf("at most %d quantity tiers", MaxPriceTiers)
	}
	out := append([]PriceTier{}, in...)
	sort.Slice(out, func(i, j int) bool { return out[i].MinQty < out[j].MinQty })
	for i, t := range out {
		if t.MinQty <= 0 {
			return nil, errors.New("tier min_qty must be positive")
		}
		if t.Price < 0 || t.Price > MaxPriceUZS {
			return nil, errors.New("tier price out of range")
		}
		if i > 0 && out[i-1].MinQty == t.MinQty {
			return nil, errors.New("duplicate tier min_qty")
		}
	}
	return out, nil
}

// ParseProductPrice validates a product_price_upsert payload.
func ParseProductPrice(raw []byte) (ProductPrice, error) {
	var p ProductPrice
	if err := json.Unmarshal(raw, &p); err != nil {
		return ProductPrice{}, fmt.Errorf("product price: %v", err)
	}
	var err error
	if p.ProductID, err = cleanID(p.ProductID, "product id"); err != nil {
		return ProductPrice{}, err
	}
	if p.PriceListID, err = cleanID(p.PriceListID, "price list id"); err != nil {
		return ProductPrice{}, err
	}
	if strings.EqualFold(p.PriceListID, RetailPriceListID) {
		p.PriceListID = RetailPriceListID
		if p.Price != nil {
			return ProductPrice{}, errors.New("the retail list takes tiers only (its price is sale_price)")
		}
	}
	if p.Price != nil && (*p.Price < 0 || *p.Price > MaxPriceUZS) {
		return ProductPrice{}, errors.New("price out of range")
	}
	if p.Tiers, err = NormalizeTiers(p.Tiers); err != nil {
		return ProductPrice{}, err
	}
	p.UpdatedAt = strings.TrimSpace(p.UpdatedAt)
	return p, nil
}

// ParseCustomerPriceList validates a customer_price_list payload.
func ParseCustomerPriceList(raw []byte) (CustomerPriceList, error) {
	var c CustomerPriceList
	if err := json.Unmarshal(raw, &c); err != nil {
		return CustomerPriceList{}, fmt.Errorf("customer price list: %v", err)
	}
	var err error
	if c.CustomerID, err = cleanID(c.CustomerID, "customer id"); err != nil {
		return CustomerPriceList{}, err
	}
	c.PriceListID = strings.TrimSpace(c.PriceListID)
	if strings.EqualFold(c.PriceListID, RetailPriceListID) {
		c.PriceListID = ""
	}
	if len(c.PriceListID) > maxPriceListIDLen {
		return CustomerPriceList{}, errors.New("bad price list id")
	}
	c.CustomerName = strings.TrimSpace(c.CustomerName)
	c.Phone = strings.TrimSpace(c.Phone)
	if utf8.RuneCountInString(c.CustomerName) > maxCustomerText || utf8.RuneCountInString(c.Phone) > 40 {
		return CustomerPriceList{}, errors.New("customer name / phone too long")
	}
	c.UpdatedAt = strings.TrimSpace(c.UpdatedAt)
	return c, nil
}

// PriceListView is one list of GET /api/v1/price-lists.
type PriceListView struct {
	ID        string `json:"id"`
	Name      string `json:"name"`
	SortOrder int    `json:"sort_order"`
	// Products is the number of products with an own price or tiers in this list.
	Products  int    `json:"products"`
	UpdatedAt string `json:"updated_at"`
}

// PriceListsView is the GET /api/v1/price-lists answer: the named lists (Chakana is implicit) and the customers
// assigned to one.
type PriceListsView struct {
	Lists     []PriceListView     `json:"lists"`
	Customers []CustomerPriceList `json:"customers"`
}

// ProductPriceView is one row of GET /api/v1/price-lists/{id}/prices.
type ProductPriceView struct {
	ProductID   string      `json:"product_id"`
	ProductName string      `json:"product_name"`
	Barcode     string      `json:"barcode"`
	Unit        string      `json:"unit"`
	SalePrice   int64       `json:"sale_price"`
	Price       *int64      `json:"price"`
	Tiers       []PriceTier `json:"tiers"`
	UpdatedAt   string      `json:"updated_at"`
}

// UnitPrice is the per-base-unit price of qty base units of a product: the best tier reached (largest min_qty <=
// qty), else the list price, else salePrice. The kassa's checkout uses the same rule.
func UnitPrice(salePrice int64, p *ProductPrice, qty int64) int64 {
	if p == nil {
		return salePrice
	}
	price := salePrice
	if p.Price != nil {
		price = *p.Price
	}
	for _, t := range p.Tiers {
		if qty >= t.MinQty {
			price = t.Price
		}
	}
	return price
}
