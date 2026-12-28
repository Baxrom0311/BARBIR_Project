package models

import (
	"encoding/json"
	"strings"
)

type OutboxEvent struct {
	ID        string          `json:"id"`
	EventType string          `json:"event_type"`
	EntityID  string          `json:"entity_id"`
	Payload   json.RawMessage `json:"payload"`
	CreatedAt string          `json:"created_at"`
}

type SyncPushRequest struct {
	DeviceID string        `json:"device_id"`
	Events   []OutboxEvent `json:"events"`
}

type SyncPushResponse struct {
	AcceptedIDs []string `json:"accepted_ids"`
	// RejectedIDs lists permanently malformed events; terminals must park them instead of retrying forever.
	RejectedIDs []string `json:"rejected_ids,omitempty"`
	Processed   int      `json:"processed"`
	// DataEpoch names the server's copy of the data (also in /health and the X-Data-Epoch header). When it
	// changes, the server was restored from a backup and terminals re-send their recent synced events.
	// Omitted by stores without an epoch (the single-shop JSON store).
	DataEpoch string `json:"data_epoch,omitempty"`
}

type Product struct {
	ID          string  `json:"id"`
	Name        string  `json:"name"`
	Barcode     string  `json:"barcode"`
	PackBarcode *string `json:"pack_barcode"`
	Category    string  `json:"category"`
	PackQty     int64   `json:"pack_qty"`
	StockQty    int64   `json:"stock_qty"`
	MinStockQty int64   `json:"min_stock_qty"`
	// MinQty / MaxQty: reorder point and target level in base units (0 = unset). On sync an absent key keeps
	// the stored value.
	MinQty        int64  `json:"min_qty"`
	MaxQty        int64  `json:"max_qty"`
	CostPrice     int64  `json:"cost_price"`
	SalePrice     int64  `json:"sale_price"`
	PackSalePrice *int64 `json:"pack_sale_price"`
	IsMarked      bool   `json:"is_marked"`
	IsActive      bool   `json:"is_active"`
	SKU           string `json:"sku"`
	IsWeighed     bool   `json:"is_weighed"`
	// Unit is dona | kg | litr | metr. Measured units (kg, litr, metr) keep IsWeighed = true: stock and
	// quantities are integer thousandths (g, ml, mm), prices per whole unit. Empty on the wire = derive from
	// IsWeighed (see NormalizeUnit).
	Unit string `json:"unit"`
	// ExpiryDate / ExpiryDays are read-only (GET /products): the expiry of the product's latest dated delivery
	// (YYYY-MM-DD) and the whole days left from today in Tashkent (negative = expired). Never expected on the wire.
	ExpiryDate *string `json:"expiry_date"`
	ExpiryDays *int    `json:"expiry_days"`
	CreatedAt  string  `json:"created_at"`
	UpdatedAt  string  `json:"updated_at"`
	// TrackStock: false = a dish sold without stock (cafe mode). Optional on the wire: absent (nil) means true
	// for a new product and keeps the stored value on an update.
	TrackStock *bool `json:"track_stock,omitempty"`
	// Variants is read-only (GET /products, clothing module): the product's active size / colour variants, sorted
	// by size then colour. Never read from a product_upsert payload (variants travel as product_variant_upsert).
	Variants []ProductVariant `json:"variants,omitempty"`
	// MXIK / PackageCode / VatPercent: optional tax codes for fiscal receipts (kassa table product_tax). On sync an
	// absent key keeps the stored value; an invalid one is dropped (models.SanitizeProductTax). nil = never set.
	MXIK        *string `json:"mxik,omitempty"`
	PackageCode *string `json:"package_code,omitempty"`
	VatPercent  *int64  `json:"vat_percent,omitempty"`
}

// Tax returns the product's tax fields.
func (p Product) Tax() ProductTax {
	return ProductTax{MXIK: p.MXIK, PackageCode: p.PackageCode, VatPercent: p.VatPercent}
}

// TracksStock reports whether sales move this product's stock (nil = true).
func (p Product) TracksStock() bool { return p.TrackStock == nil || *p.TrackStock }

// Product units.
const (
	UnitDona = "dona"
	UnitKg   = "kg"
	UnitLitr = "litr"
	UnitMetr = "metr"
)

// IsMeasuredUnit reports whether u is a measured unit (kg, litr, metr).
func IsMeasuredUnit(u string) bool {
	return u == UnitKg || u == UnitLitr || u == UnitMetr
}

// NormalizeUnit returns a valid unit for a stored/received (unit, is_weighed) pair. A known unit wins, except
// that is_weighed = true never stays "dona" (old clients: weighed means kg); anything unknown is derived from
// is_weighed.
func NormalizeUnit(unit string, isWeighed bool) string {
	u := strings.ToLower(strings.TrimSpace(unit))
	switch u {
	case UnitKg, UnitLitr, UnitMetr:
		return u
	case UnitDona:
		if !isWeighed {
			return UnitDona
		}
	}
	if isWeighed {
		return UnitKg
	}
	return UnitDona
}

// PullEvent is one entry of a shop's append-only event log (protocol v2 pull).
type PullEvent struct {
	Seq       int64           `json:"seq"`
	EventID   string          `json:"event_id"`
	DeviceID  string          `json:"device_id"`
	EventType string          `json:"event_type"`
	EntityID  string          `json:"entity_id"`
	Payload   json.RawMessage `json:"payload"`
	CreatedAt string          `json:"created_at"`
}

type PullResponse struct {
	Events     []PullEvent `json:"events"`
	NextCursor int64       `json:"next_cursor"`
	More       bool        `json:"more"`
	// LatestSeq is the highest seq of the caller's shop log (0 when empty). A client cursor above it means
	// the server log was reset and the client must restart from 0.
	LatestSeq int64 `json:"latest_seq"`
}

// Device is a kassa / phone that has talked to the server on behalf of a shop.
type Device struct {
	DeviceID   string `json:"device_id"`
	KassaNo    int    `json:"kassa_no"`
	AppVersion string `json:"app_version"`
	FirstSeen  string `json:"first_seen"`
	LastSeen   string `json:"last_seen"`
	// Heartbeat is the last POST /api/v1/heartbeat of the device (absent until it sent one).
	Heartbeat *DeviceHeartbeat `json:"heartbeat,omitempty"`
}

// DeviceHeartbeat is the body of POST /api/v1/heartbeat and the stored state per device. LastSeen is set by the
// server (a client value is ignored). QuickCheckOK is a pointer so "not reported" differs from false.
type DeviceHeartbeat struct {
	LastSeen     string `json:"last_seen,omitempty"`
	Version      string `json:"version"`
	Pending      int64  `json:"pending"`
	Failed       int64  `json:"failed"`
	LastBackupAt string `json:"last_backup_at"`
	QuickCheckOK *bool  `json:"quick_check_ok"`
	KassaNo      int    `json:"kassa_no"`

	DeviceTelemetry
}

// DeviceTelemetry is the heartbeat v2 part (desktop 1.2+), flattened into the heartbeat JSON. Every field is
// optional and absent from older kassas (pointers: "not reported" differs from 0). ClockSkewSec is computed by the
// server (kassa clock minus server clock when the heartbeat arrived, positive = kassa ahead); a client value is
// ignored. PrinterStatus is ok|offline|paper_out|error|unknown, PrinterTransport spooler|usb, LicenseState
// unregistered|trial|trial_expired|licensed|grace|expired|invalid|clock_tampered. LastError is the newest ERROR log
// line, PII-masked by the kassa (at most 300 characters); IntegrityCheck is "ok" or the first problem of the daily
// PRAGMA integrity_check.
type DeviceTelemetry struct {
	AppVersion          string `json:"app_version,omitempty"`
	OSVersion           string `json:"os_version,omitempty"`
	UptimeSec           *int64 `json:"uptime_sec,omitempty"`
	ClientTime          string `json:"client_time,omitempty"`
	ClockSkewSec        *int64 `json:"clock_skew_sec,omitempty"`
	OutboxPending       *int64 `json:"outbox_pending,omitempty"`
	OutboxFailed        *int64 `json:"outbox_failed,omitempty"`
	OldestPendingAgeSec *int64 `json:"oldest_pending_age_sec,omitempty"`
	LastSyncOKAt        string `json:"last_sync_ok_at,omitempty"`
	LastError           string `json:"last_error,omitempty"`
	DBSizeBytes         *int64 `json:"db_size_bytes,omitempty"`
	FreeDiskBytes       *int64 `json:"free_disk_bytes,omitempty"`
	IntegrityCheck      string `json:"integrity_check,omitempty"`
	PrinterStatus       string `json:"printer_status,omitempty"`
	PrinterTransport    string `json:"printer_transport,omitempty"`
	ScannerConnected    *bool  `json:"scanner_connected,omitempty"`
	LicenseState        string `json:"license_state,omitempty"`
	LicenseDaysLeft     *int64 `json:"license_days_left,omitempty"`
	CrashCount24h       *int64 `json:"crash_count_24h,omitempty"`
}

// DeviceCommand is a remote command queued for one device (currently only "send_diagnostics"). The kassa receives
// the undone ones in the heartbeat reply and answers through POST /api/v1/devices/diagnostics; Result holds the
// uploaded diagnostics bundle.
type DeviceCommand struct {
	ID          string          `json:"id"`
	DeviceID    string          `json:"device_id,omitempty"`
	Kind        string          `json:"kind"`
	CreatedAt   string          `json:"created_at,omitempty"`
	DeliveredAt string          `json:"delivered_at,omitempty"`
	DoneAt      string          `json:"done_at,omitempty"`
	Result      json.RawMessage `json:"result,omitempty"`
}

// KassaAssign is the answer of POST /api/v1/devices/kassa-no. Suggested (the lowest free number) is only set
// when Conflict is true: another device of the shop already uses KassaNo.
type KassaAssign struct {
	KassaNo   int  `json:"kassa_no"`
	Conflict  bool `json:"conflict"`
	Suggested int  `json:"suggested,omitempty"`
}

// KassaDayReport is one kassa's slice of TodayReport (KassaNo 0 = sales whose kassa is unknown).
type KassaDayReport struct {
	KassaNo     int   `json:"kassa_no"`
	Receipts    int64 `json:"receipts"`
	SalesTotal  int64 `json:"sales_total"`
	Refunds     int64 `json:"refunds"`
	Profit      int64 `json:"profit"`
	CashTotal   int64 `json:"cash_total"`
	CardTotal   int64 `json:"card_total"`
	NasiyaTotal int64 `json:"nasiya_total"`
}

// TodayReport is GET /api/v1/reports/today: exact figures of one Tashkent calendar day. SalesTotal and Refunds
// are both positive; the net day is SalesTotal - Refunds, and Cash + Card + Nasiya add up to that net figure.
type TodayReport struct {
	Date             string           `json:"date"`
	Timezone         string           `json:"timezone"`
	SalesTotal       int64            `json:"sales_total"`
	Receipts         int64            `json:"receipts"`
	Refunds          int64            `json:"refunds"`
	RefundCount      int64            `json:"refund_count"`
	NetTotal         int64            `json:"net_total"`
	Profit           int64            `json:"profit"`
	CostMissingLines int64            `json:"cost_missing_lines"`
	CashTotal        int64            `json:"cash_total"`
	CardTotal        int64            `json:"card_total"`
	NasiyaTotal      int64            `json:"nasiya_total"`
	ByKassa          []KassaDayReport `json:"by_kassa"`
}

type SaleItemRecord struct {
	ID          string  `json:"id"`
	SaleID      string  `json:"sale_id"`
	ProductID   string  `json:"product_id"`
	ProductName string  `json:"product_name"`
	Barcode     string  `json:"barcode"`
	SoldAsPack  bool    `json:"sold_as_pack"`
	PackQty     int64   `json:"pack_qty"`
	InputQty    int64   `json:"input_qty"`
	BaseQty     int64   `json:"base_qty"`
	UnitPrice   int64   `json:"unit_price"`
	UnitCost    int64   `json:"unit_cost"`
	LineTotal   int64   `json:"line_total"`
	LineProfit  int64   `json:"line_profit"`
	MarkingCode *string `json:"marking_code"`
	// Clothing modules (optional, omitted by older senders): the variant sold, its printable label
	// ("Ko'ylak · M · Qora"), and the seasonal discount already subtracted from LineTotal with the rule's name.
	VariantID    string `json:"variant_id,omitempty"`
	VariantLabel string `json:"variant_label,omitempty"`
	DiscountUZS  int64  `json:"discount_uzs,omitempty"`
	DiscountName string `json:"discount_name,omitempty"`
}

type SaleRecord struct {
	ID            string `json:"id"`
	ReceiptNumber int64  `json:"receipt_number"`
	ShiftID       string `json:"shift_id"`
	CashierName   string `json:"cashier_name"`
	PaymentMethod string `json:"payment_method"`
	CustomerName  string `json:"customer_name"`
	SubtotalUZS   int64  `json:"subtotal_uzs"`
	DiscountUZS   int64  `json:"discount_uzs"`
	TotalUZS      int64  `json:"total_uzs"`
	PaidUZS       int64  `json:"paid_uzs"`
	ChangeUZS     int64  `json:"change_uzs"`
	// CashUZS/CardUZS/DebtUZS: how the receipt settled (split payment). They add up to TotalUZS, all negative on a
	// refund. Senders that predate split payments omit them: use Split().
	CashUZS      int64            `json:"cash_uzs"`
	CardUZS      int64            `json:"card_uzs"`
	DebtUZS      int64            `json:"debt_uzs"`
	TotalCostUZS int64            `json:"total_cost_uzs"`
	NetProfitUZS int64            `json:"net_profit_uzs"`
	IsRefund     bool             `json:"is_refund"`
	CreatedAt    string           `json:"created_at"`
	Items        []SaleItemRecord `json:"items"`
	// KassaNo is the kassa the receipt was issued under (0 = unknown / old sender).
	KassaNo int `json:"kassa_no,omitempty"`
	// Cafe is the order of a cafe / fast-food sale (absent on plain shop sales).
	Cafe *CafeOrder `json:"cafe,omitempty"`
	// RefundOfSaleID is the sale a refund reverses (desktop sales.refund_of_sale_id). Optional: kassas older than
	// this field and plain sales leave it out; the server keeps it only on refunds (migration 019).
	RefundOfSaleID string `json:"refund_of_sale_id,omitempty"`
	// ExchangeID links the refund record and the new sale of one exchange (clothing module "exchange"): both
	// carry the same value. The refund may cover only some lines of the original sale. Optional.
	ExchangeID string `json:"exchange_id,omitempty"`
	// PriceListID / PriceListName: the wholesale price list the sale was rung up at (module wholesale; absent =
	// Chakana, every other sale). Snapshot: renaming the list later does not change old receipts.
	PriceListID   string `json:"price_list_id,omitempty"`
	PriceListName string `json:"price_list_name,omitempty"`
}

// NormalizeRefundLink trims RefundOfSaleID and drops it on a non-refund sale or when it points at the sale itself.
func (s *SaleRecord) NormalizeRefundLink() {
	s.RefundOfSaleID = strings.TrimSpace(s.RefundOfSaleID)
	if !s.IsRefund || s.RefundOfSaleID == s.ID || len(s.RefundOfSaleID) > 100 {
		s.RefundOfSaleID = ""
	}
}

// Split returns (cash, card, debt). Old senders (no split fields) are read from the single payment_method.
func (s SaleRecord) Split() (cash, card, debt int64) {
	if s.CashUZS != 0 || s.CardUZS != 0 || s.DebtUZS != 0 {
		return s.CashUZS, s.CardUZS, s.DebtUZS
	}
	switch s.PaymentMethod {
	case "cash":
		return s.TotalUZS, 0, 0
	case "card":
		return 0, s.TotalUZS, 0
	case "debt":
		return 0, 0, s.TotalUZS
	}
	return 0, 0, 0
}

type StockIntakeRecord struct {
	ID           string  `json:"id"`
	SupplierID   *string `json:"supplier_id"`
	SupplierName string  `json:"supplier_name"`
	ProductID    string  `json:"product_id"`
	ProductName  string  `json:"product_name"`
	Barcode      string  `json:"barcode,omitempty"`
	PacksQty     int64   `json:"packs_qty"`
	UnitsQty     int64   `json:"units_qty"`
	PackQty      int64   `json:"pack_qty"`
	TotalBaseQty int64   `json:"total_base_qty"`
	// IsWeighed is filled by the server from the product (never on the wire) so alerts can show kilograms.
	IsWeighed bool   `json:"-"`
	UnitCost  int64  `json:"unit_cost"`
	PackCost  int64  `json:"pack_cost"`
	TotalCost int64  `json:"total_cost"`
	PaidUZS   int64  `json:"paid_uzs"`
	DebtUZS   int64  `json:"debt_uzs"`
	Notes     string `json:"notes"`
	CreatedBy string `json:"created_by"`
	CreatedAt string `json:"created_at"`
	// ExpiryDate is the optional expiry of this delivery (YYYY-MM-DD); absent or empty = none.
	ExpiryDate string `json:"expiry_date,omitempty"`
	// VariantID is the variant this delivery is for (clothing module "variants"); absent or empty = the product.
	VariantID string `json:"variant_id,omitempty"`
}

// StockAdjustRecord is the payload of a stock_adjust event: a signed correction in base units (grams for
// weighed products). DeltaBase is a plain int64, so a non-integer value fails to decode and the event is rejected.
type StockAdjustRecord struct {
	ID        string `json:"id"`
	ProductID string `json:"product_id"`
	Barcode   string `json:"barcode,omitempty"`
	DeltaBase int64  `json:"delta_base"`
	Reason    string `json:"reason"`
	CreatedBy string `json:"created_by"`
	CreatedAt string `json:"created_at"`
	// ProductName is filled by the server from the product (never expected on the wire).
	ProductName string `json:"product_name,omitempty"`
}

type Shift struct {
	ID              string  `json:"id"`
	ShiftNumber     int64   `json:"shift_number"`
	CashierName     string  `json:"cashier_name"`
	OpenedAt        string  `json:"opened_at"`
	ClosedAt        *string `json:"closed_at"`
	OpeningCash     int64   `json:"opening_cash"`
	ExpectedCash    int64   `json:"expected_cash"`
	ActualCash      *int64  `json:"actual_cash"`
	CashDiff        *int64  `json:"cash_diff"`
	TotalCashSales  int64   `json:"total_cash_sales"`
	TotalCardSales  int64   `json:"total_card_sales"`
	TotalDebtSales  int64   `json:"total_debt_sales"`
	TotalRefunds    int64   `json:"total_refunds"`
	TotalSalesCount int64   `json:"total_sales_count"`
	NetProfit       int64   `json:"net_profit"`
	Status          string  `json:"status"`
	// KassaNo is optional on the wire; the server derives it from the shift's sales / the pushing device.
	KassaNo int `json:"kassa_no,omitempty"`
	// CashDiffReason is why the counted cash differs from the expected cash (optional, empty = none).
	CashDiffReason string `json:"cash_diff_reason,omitempty"`

	// Cashier shifts (docs/superpowers/specs/2026-12-20-cashier-shifts-design.md). Old kassas omit these:
	// UnmarshalJSON applies the documented defaults (close_kind normal, counted true, handover none).
	StaffID        string `json:"staff_id"`
	ClosedBy       string `json:"closed_by"`
	CloseKind      string `json:"close_kind"`
	Counted        bool   `json:"counted"`
	HandoverStatus string `json:"handover_status"`
	HandoverCash   *int64 `json:"handover_cash"`
}

// UnmarshalJSON fills the defaults for fields an old kassa does not send.
func (s *Shift) UnmarshalJSON(b []byte) error {
	type plain Shift
	p := plain{CloseKind: "normal", Counted: true, HandoverStatus: "none"}
	if err := json.Unmarshal(b, &p); err != nil {
		return err
	}
	if p.CloseKind == "" {
		p.CloseKind = "normal"
	}
	if p.HandoverStatus == "" {
		p.HandoverStatus = "none"
	}
	*s = Shift(p)
	return nil
}

// StaffRecord is the payload of a staff_upsert event. PinHash never leaves the sync channel (no HTTP API view).
type StaffRecord struct {
	ID        string `json:"id"`
	FullName  string `json:"full_name"`
	Role      string `json:"role"`
	PinHash   string `json:"pin_hash"`
	Active    bool   `json:"active"`
	UpdatedAt string `json:"updated_at"`
	// Phone and MaxDiscountPct (0..100) are optional: old kassas omit them (empty / 0).
	Phone          string `json:"phone,omitempty"`
	MaxDiscountPct int    `json:"max_discount_pct,omitempty"`
}

// CashOp is the payload of a cash_op event and the API view of one cash operation.
type CashOp struct {
	ID                 string  `json:"id"`
	ShiftID            string  `json:"shift_id"`
	Kind               string  `json:"kind"`
	AmountUZS          int64   `json:"amount_uzs"`
	Reason             string  `json:"reason"`
	Note               string  `json:"note"`
	CounterpartShiftID *string `json:"counterpart_shift_id"`
	CreatedBy          string  `json:"created_by"`
	CreatedAt          string  `json:"created_at"`
}

// HandoverAccept is the payload of a handover_accept event.
type HandoverAccept struct {
	ShiftID      string `json:"shift_id"`
	ReceivedCash int64  `json:"received_cash"`
	AcceptedBy   string `json:"accepted_by"`
	AcceptedAt   string `json:"accepted_at"`
	Source       string `json:"source"`
}

type WriteoffRecord struct {
	ID          string `json:"id"`
	ProductID   string `json:"product_id"`
	ProductName string `json:"product_name"`
	Barcode     string `json:"barcode,omitempty"`
	QtyBase     int64  `json:"qty_base"`
	UnitCost    int64  `json:"unit_cost"`
	TotalLoss   int64  `json:"total_loss"`
	Reason      string `json:"reason"`
	CreatedBy   string `json:"created_by"`
	CreatedAt   string `json:"created_at"`
}

type TodaySummary struct {
	RevenueUZS int64 `json:"revenue_uzs"`
	ProfitUZS  int64 `json:"profit_uzs"`
	CashUZS    int64 `json:"cash_uzs"`
	CardUZS    int64 `json:"card_uzs"`
	DebtUZS    int64 `json:"debt_uzs"`
	SalesCount int64 `json:"sales_count"`
}

type DebtSummary struct {
	SupplierDebtUZS int64 `json:"supplier_debt_uzs"`
	CustomerDebtUZS int64 `json:"customer_debt_uzs"`
}

type ServerStats struct {
	Engine            string `json:"engine"`
	ProductsCount     int64  `json:"products_count"`
	SalesCount        int64  `json:"sales_count"`
	SyncedEventsCount int64  `json:"synced_events_count"`
}

type InventoryAuditItem struct {
	ProductID    string `json:"product_id"`
	ProductName  string `json:"product_name"`
	Barcode      string `json:"barcode"`
	PackQty      int64  `json:"pack_qty"`
	ExpectedQty  int64  `json:"expected_qty"`
	CountedQty   int64  `json:"counted_qty"`
	DiffQty      int64  `json:"diff_qty"`
	UnitCost     int64  `json:"unit_cost"`
	DiffValueUZS int64  `json:"diff_value_uzs"`
	// IsWeighed is filled by the server from the product (never on the wire) so alerts can show kilograms.
	IsWeighed bool `json:"-"`
}

type InventoryAuditRecord struct {
	ID                string               `json:"id"`
	Title             string               `json:"title"`
	AuditorName       string               `json:"auditor_name"`
	TotalProducts     int64                `json:"total_products"`
	CountedProducts   int64                `json:"counted_products"`
	DiscrepancyCount  int64                `json:"discrepancy_count"`
	TotalDiffValueUZS int64                `json:"total_diff_value_uzs"`
	Notes             string               `json:"notes"`
	CreatedAt         string               `json:"created_at"`
	Items             []InventoryAuditItem `json:"items"`
}

// CrashReport represents an offline-captured panic, crash, or critical operational error
// shipped automatically by a POS terminal as soon as connectivity returns.
type CrashReport struct {
	ID         string `json:"id"`
	DeviceID   string `json:"device_id"`
	StoreName  string `json:"store_name"`
	AppVersion string `json:"app_version"`
	OSInfo     string `json:"os_info"`
	Level      string `json:"level"` // "crash" | "error" | "warn"
	Title      string `json:"title"`
	Message    string `json:"message"`
	StackTrace string `json:"stack_trace"`
	Context    string `json:"context"`
	OccurredAt string `json:"occurred_at"`
	ReceivedAt string `json:"received_at,omitempty"`
}

// UpdateManifest describes the latest remote OTA binary available for Bari Biz! POS terminals.
type UpdateManifest struct {
	Version     string `json:"version"`
	DownloadURL string `json:"download_url"`
	SHA256      string `json:"sha256,omitempty"`
	Signature   string `json:"signature,omitempty"`
	Changelog   string `json:"changelog,omitempty"`
	Mandatory   bool   `json:"mandatory"`
	PublishedAt string `json:"published_at,omitempty"`
}

// WarehouseMovement represents a unified chronological warehouse ledger entry
// (Kirim, Spisaniye, Inventarizatsiya) shared across Mobile and Desktop POS.
type WarehouseMovement struct {
	ID          string `json:"id"`
	Kind        string `json:"kind"` // "kirim" | "spisaniye" | "inventar" | "tuzatish" (stock_adjust)
	ProductID   string `json:"product_id"`
	ProductName string `json:"product_name"`
	Barcode     string `json:"barcode,omitempty"`
	QtyDelta    int64  `json:"qty_delta"`
	TotalUZS    int64  `json:"total_uzs"`
	Note        string `json:"note"`
	Actor       string `json:"actor"`
	CreatedAt   string `json:"created_at"`
	// IsWeighed tells clients to render QtyDelta as grams/kg; looked up from the product (false for inventar rows).
	IsWeighed bool `json:"is_weighed"`
}

// WeighedLineTotal is the line total of a weighed item: unitPricePerKg * grams / 1000, rounded half away from zero.
func WeighedLineTotal(unitPricePerKg, grams int64) int64 {
	p := unitPricePerKg * grams
	if p >= 0 {
		return (p + 500) / 1000
	}
	return -((-p + 500) / 1000)
}

// ShiftView is the owner-facing (mobile) view of a shift: the Shift JSON plus handover details and attention
// flags. Flat on purpose (no embedded Shift, whose UnmarshalJSON would be promoted).
type ShiftView struct {
	ID              string   `json:"id"`
	ShiftNumber     int64    `json:"shift_number"`
	CashierName     string   `json:"cashier_name"`
	OpenedAt        string   `json:"opened_at"`
	ClosedAt        *string  `json:"closed_at"`
	OpeningCash     int64    `json:"opening_cash"`
	ExpectedCash    int64    `json:"expected_cash"`
	ActualCash      *int64   `json:"actual_cash"`
	CashDiff        *int64   `json:"cash_diff"`
	TotalCashSales  int64    `json:"total_cash_sales"`
	TotalCardSales  int64    `json:"total_card_sales"`
	TotalDebtSales  int64    `json:"total_debt_sales"`
	TotalRefunds    int64    `json:"total_refunds"`
	TotalSalesCount int64    `json:"total_sales_count"`
	NetProfit       int64    `json:"net_profit"`
	Status          string   `json:"status"`
	KassaNo         int      `json:"kassa_no"`
	CashDiffReason  string   `json:"cash_diff_reason"`
	StaffID         string   `json:"staff_id"`
	ClosedBy        string   `json:"closed_by"`
	CloseKind       string   `json:"close_kind"`
	Counted         bool     `json:"counted"`
	HandoverStatus  string   `json:"handover_status"`
	HandoverCash    *int64   `json:"handover_cash"`
	HandoverAt      *string  `json:"handover_at"`
	HandoverBy      string   `json:"handover_by"`
	IsForgotten     bool     `json:"is_forgotten"`
	Attention       []string `json:"attention"`
}

// ShiftSummary is the badge counters of the owner's shift screen.
type ShiftSummary struct {
	PendingHandover  int   `json:"pending_handover"`
	ForgottenOpen    int   `json:"forgotten_open"`
	BigDiff          int   `json:"big_diff"`
	Uncounted        int   `json:"uncounted"`
	BigDiffThreshold int64 `json:"big_diff_threshold"`
}
