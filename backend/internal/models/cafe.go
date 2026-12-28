package models

import (
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"
	"unicode/utf8"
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
	// KitchenStatusAt is when KitchenStatus was last changed by a cafe_kitchen_status event (RFC 3339, UTC).
	// Server side only (the JSON store keeps it here); kassas never send it.
	KitchenStatusAt string `json:"kitchen_status_at,omitempty"`
	// Delivery is the optional "delivery" object of a delivery order (own couriers: customer phone, address, fee,
	// payment). Absent on every other order and from older kassas. The fee is already inside the sale's total_uzs.
	Delivery *CafeDelivery `json:"delivery,omitempty"`
	// DeliveryStatus / DeliveryCourier / DeliveryStatusAt / DeliveredAt: the last cafe_delivery_status of a delivery
	// order (RFC 3339, UTC). Server side only (the JSON store keeps them here); Normalize clears what a kassa sends.
	DeliveryStatus   string `json:"delivery_status,omitempty"`
	DeliveryCourier  string `json:"delivery_courier,omitempty"`
	DeliveryStatusAt string `json:"delivery_status_at,omitempty"`
	DeliveredAt      string `json:"delivered_at,omitempty"`
}

// Payment of a delivery order: paid at the kassa, or cash collected by the courier on delivery.
const (
	DeliveryPaid = "paid"
	DeliveryCOD  = "cod"
)

// CafeDelivery mirrors the desktop DeliveryInfo (desktop/src/cafe/delivery.rs).
type CafeDelivery struct {
	Phone    string `json:"phone"`
	Address  string `json:"address"`
	Landmark string `json:"landmark"`
	Note     string `json:"note"`
	FeeUZS   int64  `json:"fee_uzs"`
	Payment  string `json:"payment"`
}

// DeliveryFee is the delivery fee of the order (0 for every non-delivery order).
func (c *CafeOrder) DeliveryFee() int64 {
	if c == nil || c.Delivery == nil {
		return 0
	}
	return c.Delivery.FeeUZS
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
	// Delivery status is set by cafe_delivery_status events only, never by the sale payload.
	c.DeliveryStatus, c.DeliveryCourier, c.DeliveryStatusAt, c.DeliveredAt = "", "", "", ""
	// Over-long free text is clipped, never a reason to lose the whole sale (the desktop limits notes by
	// characters, so a Cyrillic note can be far over 500 bytes).
	c.TableLabel = clipRunes(c.TableLabel, maxCafeText)
	c.Note = clipRunes(c.Note, maxCafeText)
	c.KitchenStatus = clipRunes(c.KitchenStatus, maxCafeText)
	if len(c.Lines) > maxCafeLines {
		return fmt.Errorf("cafe order has too many lines (%d)", len(c.Lines))
	}
	for i := range c.Lines {
		c.Lines[i].Note = clipRunes(c.Lines[i].Note, maxCafeText)
		c.Lines[i].Name = clipRunes(c.Lines[i].Name, maxCafeText)
	}
	if c.Delivery != nil {
		if c.OrderType != OrderDelivery {
			c.Delivery = nil // only a delivery order carries delivery details
		} else {
			d := *c.Delivery
			if d.FeeUZS < 0 {
				return fmt.Errorf("cafe delivery fee_uzs must be >= 0 (got %d)", d.FeeUZS)
			}
			d.Phone = clipRunes(strings.TrimSpace(d.Phone), maxCafeText)
			d.Address = clipRunes(d.Address, maxCafeText)
			d.Landmark = clipRunes(d.Landmark, maxCafeText)
			d.Note = clipRunes(d.Note, maxCafeText)
			if d.Payment != DeliveryCOD {
				d.Payment = DeliveryPaid
			}
			c.Delivery = &d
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

// clipRunes keeps at most n characters (runes) of s; shorter strings are returned unchanged.
func clipRunes(s string, n int) string {
	if utf8.RuneCountInString(s) <= n {
		return s
	}
	count := 0
	for i := range s {
		if count == n {
			return s[:i]
		}
		count++
	}
	return s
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
	// DeliveryFeeUZS is the sum of the delivery orders' fees (already inside RevenueUZS).
	DeliveryFeeUZS int64 `json:"delivery_fee_uzs,omitempty"`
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

// StocklessEnabled mirrors the desktop rule (cafe_stockless_enabled): products with track_stock = false are sold
// without stock only when the profile's business_type is fastfood|cafe AND sell_without_stock is true. Absent,
// unreadable or shop profiles = false, so every product moves stock whatever its track_stock (a shop that tried cafe
// mode and went back keeps decrementing its former dishes, exactly like its kassas).
func StocklessEnabled(features json.RawMessage) bool {
	var probe struct {
		BusinessType     string `json:"business_type"`
		SellWithoutStock bool   `json:"sell_without_stock"`
	}
	if len(features) == 0 || json.Unmarshal(features, &probe) != nil {
		return false
	}
	return (probe.BusinessType == BusinessFastfood || probe.BusinessType == BusinessCafe) && probe.SellWithoutStock
}

// FeaturesUpdatedAt returns the profile's own "updated_at" (RFC3339, set by the kassa that saved it). "" when the
// profile has none (older clients) or it is unreadable.
func FeaturesUpdatedAt(features json.RawMessage) string {
	var probe struct {
		UpdatedAt string `json:"updated_at"`
	}
	if len(features) == 0 || json.Unmarshal(features, &probe) != nil {
		return ""
	}
	return strings.TrimSpace(probe.UpdatedAt)
}

// FeaturesNewer reports whether a pushed profile stamped incoming should replace the stored one stamped stored
// (both from FeaturesUpdatedAt). Last writer wins by updated_at: an unstamped profile (older client) or an
// unstamped stored one always applies; equal or older timestamps do not.
func FeaturesNewer(incoming, stored string) bool {
	if incoming == "" || stored == "" {
		return true
	}
	in, errIn := time.Parse(time.RFC3339Nano, incoming)
	st, errSt := time.Parse(time.RFC3339Nano, stored)
	if errIn == nil && errSt == nil {
		return in.After(st)
	}
	return incoming > stored
}

// StampFeatures sets "updated_at" on a validated profile object when it has none (a direct PUT from the admin
// panel), so it takes part in last-writer-wins like the kassas' own saves.
func StampFeatures(features json.RawMessage, now string) (json.RawMessage, error) {
	if FeaturesUpdatedAt(features) != "" {
		return features, nil
	}
	var obj map[string]json.RawMessage
	if err := json.Unmarshal(features, &obj); err != nil || obj == nil {
		return nil, errors.New("features must be a JSON object")
	}
	ts, err := json.Marshal(now)
	if err != nil {
		return nil, err
	}
	obj["updated_at"] = ts
	return json.Marshal(obj)
}

// Cafe configuration kinds (event cafe_config, migration 018). Desktop: desktop/src/cafe/config_sync.rs.
const (
	CafeConfigMenuItem      = "menu_item"
	CafeConfigModifierGroup = "modifier_group"
	CafeConfigDishModifiers = "dish_modifiers"
	CafeConfigRecipe        = "recipe"
	CafeConfigTable         = "table"
	// CafeConfigStop is a dish's stop-list entry ("tugadi"): key = product id, data null = not stopped.
	CafeConfigStop = "stop"
	// CafeConfigCombo is a combo set definition (key = combo product id): {product_id, slots: [{name, qty,
	// default_product_id, swaps: [{product_id, surcharge}]}]}.
	CafeConfigCombo = "combo"
	// CafeConfigQRMenu ("qr_menu", key "menu"): the public QR menu settings {token, title}, see qrmenu.go.
	// CafeConfigCourier is one delivery courier of the shop (key = lowercased name, data {name, sort_order}, null =
	// removed). Desktop: desktop/src/cafe/delivery.rs. Couriers do not log in; the name is only a label.
	CafeConfigCourier = "courier"
)

// Limits of one cafe_config entity.
const (
	MaxCafeConfigKeyChars  = 100
	MaxCafeConfigDataBytes = 64 << 10
)

// CafeConfig is one cafe configuration entity (menu tile, modifier group, dish <-> group links, recipe, table) as the
// kassas send it: the full current state of the entity, Data nil = deleted. Last writer wins per (shop, kind, key)
// by UpdatedAt.
type CafeConfig struct {
	Kind      string          `json:"kind"`
	Key       string          `json:"key"`
	Data      json.RawMessage `json:"data"`
	UpdatedAt time.Time       `json:"updated_at"`
}

// Deleted reports whether the entity is a deletion (data null). A row read back from JSON holds "null", not nil.
func (c CafeConfig) Deleted() bool {
	return len(c.Data) == 0 || strings.TrimSpace(string(c.Data)) == "null"
}

// IsCafeConfigKind reports whether kind is one of the known cafe_config kinds.
func IsCafeConfigKind(kind string) bool {
	switch kind {
	case CafeConfigMenuItem, CafeConfigModifierGroup, CafeConfigDishModifiers, CafeConfigRecipe, CafeConfigTable,
		CafeConfigStop, CafeConfigCombo, CafeConfigQRMenu, CafeConfigCourier:
		return true
	}
	return false
}

// ParseCafeConfig validates a cafe_config payload: a known kind, a key of 1..100 characters, an RFC 3339 updated_at
// and a "data" member that is a JSON object of at most 64 KiB or null (deleted). The returned Data is compacted
// (nil when deleted).
func ParseCafeConfig(raw []byte) (CafeConfig, error) {
	var probe struct {
		Kind      string `json:"kind"`
		Key       string `json:"key"`
		UpdatedAt string `json:"updated_at"`
	}
	var members map[string]json.RawMessage
	if err := json.Unmarshal(raw, &members); err != nil || members == nil {
		return CafeConfig{}, errors.New("cafe_config must be a JSON object")
	}
	if err := json.Unmarshal(raw, &probe); err != nil {
		return CafeConfig{}, fmt.Errorf("cafe_config: %w", err)
	}
	out := CafeConfig{Kind: strings.TrimSpace(probe.Kind), Key: strings.TrimSpace(probe.Key)}
	if !IsCafeConfigKind(out.Kind) {
		return CafeConfig{}, fmt.Errorf("cafe_config kind %q is unknown", probe.Kind)
	}
	if out.Key == "" || len([]rune(out.Key)) > MaxCafeConfigKeyChars {
		return CafeConfig{}, errors.New("cafe_config key must be 1..100 characters")
	}
	if out.Kind == CafeConfigQRMenu && out.Key != QRMenuKey {
		return CafeConfig{}, fmt.Errorf("cafe_config qr_menu key must be %q", QRMenuKey)
	}
	ts, err := time.Parse(time.RFC3339Nano, strings.TrimSpace(probe.UpdatedAt))
	if err != nil {
		return CafeConfig{}, errors.New("cafe_config updated_at must be RFC 3339")
	}
	out.UpdatedAt = ts.UTC()
	data, ok := members["data"]
	if !ok {
		return CafeConfig{}, errors.New("cafe_config data is required (null = deleted)")
	}
	trimmed := strings.TrimSpace(string(data))
	if trimmed == "null" {
		return out, nil
	}
	if len(data) > MaxCafeConfigDataBytes {
		return CafeConfig{}, errors.New("cafe_config data too large")
	}
	var obj map[string]json.RawMessage
	if err := json.Unmarshal(data, &obj); err != nil || obj == nil {
		return CafeConfig{}, errors.New("cafe_config data must be a JSON object or null")
	}
	if out.Kind == CafeConfigQRMenu {
		if _, err := ParseQRMenuSettings(data); err != nil {
			return CafeConfig{}, err
		}
	}
	if out.Kind == CafeConfigCourier {
		var c struct {
			Name string `json:"name"`
		}
		_ = json.Unmarshal(data, &c)
		if strings.TrimSpace(c.Name) == "" || utf8.RuneCountInString(c.Name) > maxCafeText {
			return CafeConfig{}, errors.New("cafe_config courier name must be 1..500 characters")
		}
	}
	compact, err := json.Marshal(obj)
	if err != nil {
		return CafeConfig{}, err
	}
	out.Data = compact
	return out, nil
}

// Kitchen ticket statuses of a cafe order (desktop KITCHEN_STATUSES).
var cafeKitchenStatuses = map[string]bool{"pending": true, "printed": true, "failed": true, "skipped": true}

// CafeKitchenStatus is the payload of the cafe_kitchen_status event: the kassa prints the kitchen ticket AFTER the
// sale (and its "cafe" object, kitchen_status "pending") is already queued, so the print result follows as its
// own event. Later reprints send it again. Last writer wins per order by UpdatedAt.
type CafeKitchenStatus struct {
	OrderID       string    `json:"order_id"`
	SaleID        string    `json:"sale_id"`
	KitchenStatus string    `json:"kitchen_status"`
	UpdatedAt     time.Time `json:"-"`
}

// ParseCafeKitchenStatus validates a cafe_kitchen_status payload: order_id required, a known kitchen_status and an
// RFC 3339 updated_at (returned in UTC). sale_id is optional (the JSON store uses it to find the sale fast).
func ParseCafeKitchenStatus(raw []byte) (CafeKitchenStatus, error) {
	var probe struct {
		OrderID       string `json:"order_id"`
		SaleID        string `json:"sale_id"`
		KitchenStatus string `json:"kitchen_status"`
		UpdatedAt     string `json:"updated_at"`
	}
	if err := json.Unmarshal(raw, &probe); err != nil {
		return CafeKitchenStatus{}, fmt.Errorf("cafe_kitchen_status: %w", err)
	}
	out := CafeKitchenStatus{
		OrderID:       strings.TrimSpace(probe.OrderID),
		SaleID:        strings.TrimSpace(probe.SaleID),
		KitchenStatus: strings.TrimSpace(probe.KitchenStatus),
	}
	if out.OrderID == "" || len(out.OrderID) > MaxCafeConfigKeyChars {
		return CafeKitchenStatus{}, errors.New("cafe_kitchen_status order_id must be 1..100 characters")
	}
	if len(out.SaleID) > MaxCafeConfigKeyChars {
		return CafeKitchenStatus{}, errors.New("cafe_kitchen_status sale_id too long")
	}
	if !cafeKitchenStatuses[out.KitchenStatus] {
		return CafeKitchenStatus{}, fmt.Errorf("cafe_kitchen_status %q is not pending|printed|failed|skipped", probe.KitchenStatus)
	}
	ts, err := time.Parse(time.RFC3339Nano, strings.TrimSpace(probe.UpdatedAt))
	if err != nil {
		return CafeKitchenStatus{}, errors.New("cafe_kitchen_status updated_at must be RFC 3339")
	}
	out.UpdatedAt = ts.UTC()
	return out, nil
}

// Delivery statuses (desktop delivery.rs ST_*). A sale arrives as cooking (no event); cafe_delivery_status carries
// the later ones.
const (
	DeliveryCooking   = "cooking"
	DeliveryOnWay     = "on_way"
	DeliveryDelivered = "delivered"
	DeliveryCancelled = "cancelled"
)

// CafeDeliveryStatus is the payload of the cafe_delivery_status event: a kassa sent the courier ("on_way" + courier),
// the courier came back ("delivered"), or the order was refunded ("cancelled"). Merge rule: DeliveryStatusWins.
type CafeDeliveryStatus struct {
	SaleID    string    `json:"sale_id"`
	OrderID   string    `json:"order_id"`
	Status    string    `json:"status"`
	Courier   string    `json:"courier"`
	UpdatedAt time.Time `json:"-"`
}

// ParseCafeDeliveryStatus validates a cafe_delivery_status payload: sale_id (1..100), status on_way|delivered|
// cancelled, an RFC 3339 updated_at (returned in UTC). order_id is optional, courier is clipped.
func ParseCafeDeliveryStatus(raw []byte) (CafeDeliveryStatus, error) {
	var probe struct {
		SaleID    string `json:"sale_id"`
		OrderID   string `json:"order_id"`
		Status    string `json:"status"`
		Courier   string `json:"courier"`
		UpdatedAt string `json:"updated_at"`
	}
	if err := json.Unmarshal(raw, &probe); err != nil {
		return CafeDeliveryStatus{}, fmt.Errorf("cafe_delivery_status: %w", err)
	}
	out := CafeDeliveryStatus{
		SaleID:  strings.TrimSpace(probe.SaleID),
		OrderID: strings.TrimSpace(probe.OrderID),
		Status:  strings.TrimSpace(probe.Status),
		Courier: clipRunes(strings.TrimSpace(probe.Courier), maxCafeText),
	}
	if out.SaleID == "" || len([]rune(out.SaleID)) > MaxCafeConfigKeyChars {
		return CafeDeliveryStatus{}, errors.New("cafe_delivery_status sale_id must be 1..100 characters")
	}
	if len([]rune(out.OrderID)) > MaxCafeConfigKeyChars {
		return CafeDeliveryStatus{}, errors.New("cafe_delivery_status order_id too long")
	}
	switch out.Status {
	case DeliveryOnWay, DeliveryDelivered, DeliveryCancelled:
	default:
		return CafeDeliveryStatus{}, fmt.Errorf("cafe_delivery_status %q is not on_way|delivered|cancelled", probe.Status)
	}
	ts, err := time.Parse(time.RFC3339Nano, strings.TrimSpace(probe.UpdatedAt))
	if err != nil {
		return CafeDeliveryStatus{}, errors.New("cafe_delivery_status updated_at must be RFC 3339")
	}
	out.UpdatedAt = ts.UTC()
	return out, nil
}

// deliveryStatusRank orders statuses for the merge: "" / cooking (no event yet) < on_way < delivered < cancelled.
func deliveryStatusRank(s string) int {
	switch s {
	case DeliveryCancelled:
		return 3
	case DeliveryDelivered:
		return 2
	case DeliveryOnWay:
		return 1
	}
	return 0
}

// DeliveryStatusWins is the merge rule of delivery statuses, the same on every kassa (desktop delivery::status_wins)
// and both stores, and independent of arrival order: a higher rank wins regardless of the stamps ("cancelled" beats
// everything and is final, "delivered" beats every open status, "on_way" beats cooking); within the same rank the
// newer updated_at wins, an equal stamp is broken by the greater courier string, and a fully equal version applies
// again (replays are harmless). cur == "" or a nil curAt means no status event yet: the incoming one applies.
func DeliveryStatusWins(cur, curCourier string, curAt *time.Time, next, nextCourier string, nextAt time.Time) bool {
	cr, nr := deliveryStatusRank(cur), deliveryStatusRank(next)
	if cr != nr {
		return nr > cr
	}
	if curAt == nil {
		return true
	}
	if !nextAt.Equal(*curAt) {
		return nextAt.After(*curAt)
	}
	return nextCourier >= curCourier
}

// EffectiveDeliveryStatus is the status shown in reports: "" (no event yet) counts as cooking.
func (c *CafeOrder) EffectiveDeliveryStatus() string {
	if c == nil || c.DeliveryStatus == "" {
		return DeliveryCooking
	}
	return c.DeliveryStatus
}
