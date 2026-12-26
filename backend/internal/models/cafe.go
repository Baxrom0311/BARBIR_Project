package models

import (
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"
)

// Cafe order types.
const (
	OrderDineIn   = "dine_in"
	OrderTakeaway = "takeaway"
	OrderDelivery = "delivery"
)

// Business types of the shop feature profile.
const (
	BusinessShop     = "shop"
	BusinessFastfood = "fastfood"
	BusinessCafe     = "cafe"
)

// CafeOrderLine mirrors the desktop CafeOrderLine (serde snake_case).
type CafeOrderLine struct {
	ProductID string `json:"product_id"`
	Name      string `json:"name"`
	Qty       int64  `json:"qty"`
	Note      string `json:"note"`
	ToKitchen bool   `json:"to_kitchen"`
}

// CafeOrder mirrors the desktop CafeOrderRecord. It travels as the optional "cafe" object of a sale event
// payload; a plain shop sale never carries it.
type CafeOrder struct {
	ID               string          `json:"id"`
	SaleID           string          `json:"sale_id"`
	OrderNo          int64           `json:"order_no"`
	OrderDay         string          `json:"order_day"`
	OrderType        string          `json:"order_type"`
	TableLabel       string          `json:"table_label"`
	Note             string          `json:"note"`
	ServiceChargeUZS int64           `json:"service_charge_uzs"`
	KitchenStatus    string          `json:"kitchen_status"`
	CreatedAt        string          `json:"created_at"`
	Lines            []CafeOrderLine `json:"lines"`
}

// Limits of the free-text fields of a cafe order (PostgreSQL TEXT is unbounded; these keep a payload sane).
const (
	maxCafeText  = 500
	maxCafeLines = 500
)

// Normalize fills what the server can derive and checks the rest against the sale it belongs to. An empty
// sale_id becomes saleID, an empty order_day is taken from created_at (or saleCreatedAt) in Tashkent time.
// Errors are permanent: the sale event carrying this order is rejected.
func (c *CafeOrder) Normalize(saleID, saleCreatedAt string) error {
	c.ID = strings.TrimSpace(c.ID)
	if c.ID == "" {
		return errors.New("cafe order without id")
	}
	c.SaleID = strings.TrimSpace(c.SaleID)
	if c.SaleID == "" {
		c.SaleID = saleID
	}
	if c.SaleID != saleID {
		return fmt.Errorf("cafe order sale_id %q does not match sale %q", c.SaleID, saleID)
	}
	if c.OrderNo <= 0 {
		return fmt.Errorf("cafe order_no must be > 0 (got %d)", c.OrderNo)
	}
	c.OrderType = strings.TrimSpace(c.OrderType)
	switch c.OrderType {
	case OrderDineIn, OrderTakeaway, OrderDelivery:
	default:
		return fmt.Errorf("cafe order_type %q is not dine_in|takeaway|delivery", c.OrderType)
	}
	if c.ServiceChargeUZS < 0 {
		return fmt.Errorf("cafe service_charge_uzs must be >= 0 (got %d)", c.ServiceChargeUZS)
	}
	if len(c.TableLabel) > maxCafeText || len(c.Note) > maxCafeText || len(c.KitchenStatus) > maxCafeText {
		return errors.New("cafe order text field too long")
	}
	if len(c.Lines) > maxCafeLines {
		return fmt.Errorf("cafe order has too many lines (%d)", len(c.Lines))
	}
	for i, ln := range c.Lines {
		if len(ln.Note) > maxCafeText || len(ln.Name) > maxCafeText {
			return fmt.Errorf("cafe order line %d text too long", i)
		}
	}
	if strings.TrimSpace(c.CreatedAt) == "" {
		c.CreatedAt = saleCreatedAt
	}
	c.OrderDay = strings.TrimSpace(c.OrderDay)
	if c.OrderDay == "" {
		c.OrderDay = TashkentDay(c.CreatedAt)
	} else if _, err := time.Parse("2006-01-02", c.OrderDay); err != nil {
		return fmt.Errorf("cafe order_day %q is not YYYY-MM-DD", c.OrderDay)
	}
	return nil
}

var tashkent = time.FixedZone("Asia/Tashkent", 5*60*60)

// TashkentDay returns the YYYY-MM-DD day of an RFC 3339 timestamp in Tashkent time ("" when unparsable).
func TashkentDay(ts string) string {
	ts = strings.TrimSpace(ts)
	for _, layout := range []string{time.RFC3339Nano, time.RFC3339} {
		if t, err := time.Parse(layout, ts); err == nil {
			return t.In(tashkent).Format("2006-01-02")
		}
	}
	if len(ts) >= 10 {
		if _, err := time.Parse("2006-01-02", ts[:10]); err == nil {
			return ts[:10]
		}
	}
	return ""
}

// CafeStats summarizes cafe orders (today, or one shift) for the owner's Telegram reports.
type CafeStats struct {
	Orders           int64 `json:"orders"`
	DineIn           int64 `json:"dine_in"`
	Takeaway         int64 `json:"takeaway"`
	Delivery         int64 `json:"delivery"`
	ServiceChargeUZS int64 `json:"service_charge_uzs"`
	// RevenueUZS is the sum of the order sales' total_uzs (service charge included).
	RevenueUZS int64 `json:"revenue_uzs"`
}

// AvgCheckUZS is the average sale total per order (0 without orders).
func (s CafeStats) AvgCheckUZS() int64 {
	if s.Orders <= 0 {
		return 0
	}
	return s.RevenueUZS / s.Orders
}

// Add counts one order of the given type.
func (s *CafeStats) Add(orderType string, serviceCharge, total int64) {
	s.Orders++
	switch orderType {
	case OrderDineIn:
		s.DineIn++
	case OrderTakeaway:
		s.Takeaway++
	case OrderDelivery:
		s.Delivery++
	}
	s.ServiceChargeUZS += serviceCharge
	s.RevenueUZS += total
}

// ShopFeatures is the stored per-shop feature profile. Features is the desktop CafeFeatures JSON object as
// sent (unknown keys are kept so newer clients round-trip).
type ShopFeatures struct {
	Features  json.RawMessage `json:"features"`
	UpdatedAt string          `json:"updated_at"`
}

// MaxShopFeaturesBytes caps a stored feature profile.
const MaxShopFeaturesBytes = 16 << 10

// ValidateShopFeatures checks a feature profile: a JSON object (at most MaxShopFeaturesBytes) whose optional
// business_type is shop|fastfood|cafe. It returns the compacted object.
func ValidateShopFeatures(raw []byte) (json.RawMessage, error) {
	if len(raw) > MaxShopFeaturesBytes {
		return nil, errors.New("features too large")
	}
	var obj map[string]json.RawMessage
	if err := json.Unmarshal(raw, &obj); err != nil || obj == nil {
		return nil, errors.New("features must be a JSON object")
	}
	if bt, ok := obj["business_type"]; ok {
		var s string
		if err := json.Unmarshal(bt, &s); err != nil {
			return nil, errors.New("business_type must be a string")
		}
		switch s {
		case BusinessShop, BusinessFastfood, BusinessCafe:
		default:
			return nil, fmt.Errorf("business_type %q is not shop|fastfood|cafe", s)
		}
	}
	out, err := json.Marshal(obj)
	if err != nil {
		return nil, err
	}
	return out, nil
}

// BusinessType returns the business_type of a stored profile ("shop" when absent or unreadable).
func BusinessType(features json.RawMessage) string {
	var probe struct {
		BusinessType string `json:"business_type"`
	}
	if len(features) == 0 || json.Unmarshal(features, &probe) != nil || probe.BusinessType == "" {
		return BusinessShop
	}
	return probe.BusinessType
}
