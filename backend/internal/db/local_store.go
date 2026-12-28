package db

import (
	"context"
	"encoding/json"
	"fmt"
	"log"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
)

// Multi-tenancy: shop scoping travels in the context (see WithShop / ShopFrom). The PostgreSQL Store filters and
// keys every row by it. LocalStore (JSON-file mode, used when DATABASE_URL is empty) is a documented SINGLE-SHOP
// mode: it deliberately ignores the shop id, so run it for one shop only.
//
// Repository is satisfied by both PostgreSQL (*Store) and zero-dependency (*LocalStore).
type Repository interface {
	EngineName() string
	Ping(ctx context.Context) error
	ProcessSyncBatch(ctx context.Context, deviceID string, events []models.OutboxEvent) (*SyncEffects, error)
	GetTodaySummary(ctx context.Context) (models.TodaySummary, error)
	SearchStock(ctx context.Context, query string) ([]models.Product, error)
	ListProducts(ctx context.Context, query string, limit int) ([]models.Product, error)
	GetLowStockProducts(ctx context.Context) ([]models.Product, error)
	GetDebtSummary(ctx context.Context) (models.DebtSummary, error)
	GetServerStats(ctx context.Context) (models.ServerStats, error)
	ListMovements(ctx context.Context, limit int) ([]models.WarehouseMovement, error)
	SaveCrashReport(ctx context.Context, report models.CrashReport) (bool, error)
	ListCrashReports(ctx context.Context, limit int) ([]models.CrashReport, error)
	// PullEvents: log entries with seq > cursor, never the caller's own device (protocol v2).
	PullEvents(ctx context.Context, deviceID string, cursor int64, limit int) (*models.PullResponse, error)
	// TouchDevice upserts the device registry; ErrTooManyDevices when a NEW device exceeds MaxDevicesPerShop.
	TouchDevice(ctx context.Context, d models.Device) error
	ListDevices(ctx context.Context) ([]models.Device, error)
	Close()
}

// SelfPuller is the optional extension of Repository.PullEvents that can include the caller's own events
// (GET /sync/pull?include_self=1). Both built-in stores implement it.
type SelfPuller interface {
	PullEventsOpts(ctx context.Context, deviceID string, cursor int64, limit int, includeSelf bool) (*models.PullResponse, error)
}

// ProductPager is the optional keyset-paging extension of Repository.ListProducts (both built-in stores have it).
type ProductPager interface {
	ListProductsPage(ctx context.Context, query string, limit int, afterName, afterID string) ([]models.Product, error)
}

type localSnapshot struct {
	ProcessedEvents map[string]bool                        `json:"processed_events"`
	Products        map[string]models.Product              `json:"products"`
	Sales           map[string]models.SaleRecord           `json:"sales"`
	Intakes         map[string]models.StockIntakeRecord    `json:"intakes"`
	Shifts          map[string]models.Shift                `json:"shifts"`
	Writeoffs       map[string]models.WriteoffRecord       `json:"writeoffs"`
	InventoryAudits map[string]models.InventoryAuditRecord `json:"inventory_audits"`
	StockAdjusts    map[string]models.StockAdjustRecord    `json:"stock_adjusts,omitempty"`
	CrashReports    map[string]models.CrashReport          `json:"crash_reports"`
	// Protocol v2: append-only pull log (single shop) and the device registry.
	SyncLog []models.PullEvent       `json:"sync_log,omitempty"`
	NextSeq int64                    `json:"next_seq,omitempty"`
	Devices map[string]models.Device `json:"devices,omitempty"`
	// ShopFeatures is the feature profile (cafe mode); nil = never set.
	ShopFeatures *models.ShopFeatures `json:"shop_features,omitempty"`
	// ShopModules is the business type + module overrides profile (event business_modules); nil = never set.
	ShopModules *models.BusinessModules `json:"shop_modules,omitempty"`
	// CafeConfig holds the cafe configuration entities (event cafe_config) by kind + "\x00" + key.
	CafeConfig map[string]models.CafeConfig `json:"cafe_config,omitempty"`
	// Loyalty holds the cafe loyalty ledger (event loyalty_entry) by entry id.
	Loyalty map[string]models.LoyaltyEntry `json:"loyalty,omitempty"`
	// PrepTimes holds the kitchen preparation times (event cafe_prep_time) by ticket id.
	PrepTimes map[string]localPrepTime `json:"prep_times,omitempty"`
}

// LocalStore provides an atomic, zero-dependency embedded datastore for All-in-One POS monoblocks
// where PostgreSQL is not installed.
type LocalStore struct {
	mu   sync.RWMutex
	path string
	data localSnapshot

	// Guest calls from table QR cards (qrcall.go): ephemeral, memory only.
	callMu  sync.Mutex
	qrCalls []models.QRCallRow
}

func OpenLocal(path string) (*LocalStore, error) {
	if dir := filepath.Dir(path); dir != "" && dir != "." {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			return nil, err
		}
	}
	ls := &LocalStore{
		path: path,
		data: localSnapshot{
			ProcessedEvents: make(map[string]bool),
			Products:        make(map[string]models.Product),
			Sales:           make(map[string]models.SaleRecord),
			Intakes:         make(map[string]models.StockIntakeRecord),
			Shifts:          make(map[string]models.Shift),
			Writeoffs:       make(map[string]models.WriteoffRecord),
			InventoryAudits: make(map[string]models.InventoryAuditRecord),
			CrashReports:    make(map[string]models.CrashReport),
			StockAdjusts:    make(map[string]models.StockAdjustRecord),
			Devices:         make(map[string]models.Device),
		},
	}
	if raw, err := os.ReadFile(path); err == nil && len(raw) > 0 {
		if err := json.Unmarshal(raw, &ls.data); err != nil {
			// Never start with an empty state and overwrite a damaged file: keep it for manual recovery.
			backup := fmt.Sprintf("%s.corrupt-%d", path, time.Now().Unix())
			if renameErr := os.Rename(path, backup); renameErr != nil {
				return nil, fmt.Errorf("local store %s is corrupt (%v) and could not be preserved: %w", path, err, renameErr)
			}
			return nil, fmt.Errorf("local store %s is corrupt (%v); preserved as %s", path, err, backup)
		}
		if ls.data.ProcessedEvents == nil {
			ls.data.ProcessedEvents = make(map[string]bool)
		}
		if ls.data.Products == nil {
			ls.data.Products = make(map[string]models.Product)
		}
		if ls.data.Sales == nil {
			ls.data.Sales = make(map[string]models.SaleRecord)
		}
		if ls.data.Intakes == nil {
			ls.data.Intakes = make(map[string]models.StockIntakeRecord)
		}
		if ls.data.Shifts == nil {
			ls.data.Shifts = make(map[string]models.Shift)
		}
		if ls.data.Writeoffs == nil {
			ls.data.Writeoffs = make(map[string]models.WriteoffRecord)
		}
		if ls.data.InventoryAudits == nil {
			ls.data.InventoryAudits = make(map[string]models.InventoryAuditRecord)
		}
		if ls.data.CrashReports == nil {
			ls.data.CrashReports = make(map[string]models.CrashReport)
		}
		if ls.data.StockAdjusts == nil {
			ls.data.StockAdjusts = make(map[string]models.StockAdjustRecord)
		}
		if ls.data.Devices == nil {
			ls.data.Devices = make(map[string]models.Device)
		}
	}
	return ls, nil
}

func (l *LocalStore) Close() {}

// SingleShop marks LocalStore as the single-shop JSON mode: it ignores the shop id, so the HTTP layer must only
// let the legacy SYNC_TOKEN reach it (per-shop tokens would all land in the same data).
func (l *LocalStore) SingleShop() bool { return true }

func (l *LocalStore) EngineName() string {
	return "local-json"
}

func (l *LocalStore) Ping(_ context.Context) error {
	return nil
}

func (l *LocalStore) persistLocked() error {
	raw, err := json.Marshal(l.data)
	if err != nil {
		return err
	}
	tmp := l.path + ".tmp"
	f, err := os.OpenFile(tmp, os.O_WRONLY|os.O_CREATE|os.O_TRUNC, 0o644)
	if err != nil {
		return err
	}
	if _, err := f.Write(raw); err != nil {
		_ = f.Close()
		_ = os.Remove(tmp)
		return err
	}
	if err := f.Sync(); err != nil {
		_ = f.Close()
		_ = os.Remove(tmp)
		return err
	}
	if err := f.Close(); err != nil {
		_ = os.Remove(tmp)
		return err
	}
	return os.Rename(tmp, l.path)
}

type parsedLocalEvent struct {
	ev             models.OutboxEvent
	product        *models.Product
	productFlags   productUpsertFlags
	sale           *models.SaleRecord
	intake         *models.StockIntakeRecord
	shift          *models.Shift
	handover       *models.HandoverAccept
	writeoff       *models.WriteoffRecord
	inventoryAudit *models.InventoryAuditRecord
	stockAdjust    *models.StockAdjustRecord
	features       json.RawMessage
	modules        *models.BusinessModules
	cafeConfig     *models.CafeConfig
	kitchenStatus  *models.CafeKitchenStatus
	deliveryStatus *models.CafeDeliveryStatus
	loyalty        *models.LoyaltyEntry
	prepTime       *models.CafePrepTime
}

// productUpsertFlags records which optional fields the payload explicitly carried.
type productUpsertFlags struct {
	costSet    bool
	activeSet  bool
	skuSet     bool
	weighedSet bool
	// unitSet: the payload carried a unit (or is_weighed, which implies one); otherwise the stored unit is kept.
	unitSet bool
	// trackSet: the payload carried track_stock; otherwise a new product tracks stock and an existing one keeps its value.
	trackSet bool
	// minQtySet / maxQtySet: the payload carried min_qty / max_qty; otherwise the stored value is kept.
	minQtySet bool
	maxQtySet bool
}

// ClampDiscountPct limits a staff member's maximum discount to 0..100 (percent).
func ClampDiscountPct(v int) int {
	if v < 0 {
		return 0
	}
	if v > 100 {
		return 100
	}
	return v
}

// parseProductUpsert decodes a product payload and remembers whether cost_price / is_active were present.
// A product that omits is_active is treated as active when it is new.
func parseProductUpsert(raw []byte) (models.Product, productUpsertFlags, error) {
	var p models.Product
	if err := json.Unmarshal(raw, &p); err != nil {
		return p, productUpsertFlags{}, err
	}
	p.Variants = nil // read-only (GET /products): variants travel as product_variant_upsert events
	var probe struct {
		CostPrice *int64  `json:"cost_price"`
		IsActive  *bool   `json:"is_active"`
		SKU       *string `json:"sku"`
		IsWeighed *bool   `json:"is_weighed"`
		Unit      *string `json:"unit"`
		MinQty    *int64  `json:"min_qty"`
		MaxQty    *int64  `json:"max_qty"`
	}
	if err := json.Unmarshal(raw, &probe); err != nil {
		return p, productUpsertFlags{}, err
	}
	flags := productUpsertFlags{costSet: probe.CostPrice != nil, activeSet: probe.IsActive != nil, skuSet: probe.SKU != nil, weighedSet: probe.IsWeighed != nil, trackSet: p.TrackStock != nil}
	flags.minQtySet, flags.maxQtySet = probe.MinQty != nil, probe.MaxQty != nil
	flags.unitSet = flags.weighedSet || (probe.Unit != nil && strings.TrimSpace(*probe.Unit) != "")
	// A known unit decides (measured units always mean is_weighed); an old client sends only is_weighed.
	p.Unit = models.NormalizeUnit(p.Unit, p.IsWeighed)
	if flags.unitSet {
		p.IsWeighed = models.IsMeasuredUnit(p.Unit)
		flags.weighedSet = true
	}
	if !flags.activeSet {
		p.IsActive = true
	}
	return p, flags, nil
}

func (l *LocalStore) findProductKeyLocked(productID, barcode string) (string, bool) {
	if productID != "" {
		if _, ok := l.data.Products[productID]; ok {
			return productID, true
		}
	}
	bc := strings.TrimSpace(barcode)
	if bc != "" {
		best := ""
		for k, existing := range l.data.Products {
			if existing.Barcode == bc && (best == "" || k < best) {
				best = k // deterministic when several rows share a barcode
			}
		}
		if best != "" {
			return best, true
		}
	}
	return "", false
}

func (l *LocalStore) ProcessSyncBatch(_ context.Context, deviceID string, events []models.OutboxEvent) (*SyncEffects, error) {
	effects := &SyncEffects{
		AcceptedIDs: make([]string, 0, len(events)),
	}
	if len(events) == 0 {
		return effects, nil
	}

	// Phase 1: Validate & unmarshal all payloads BEFORE mutating in-memory state (atomic batch)
	parsed := make([]parsedLocalEvent, 0, len(events))
	for _, ev := range events {
		item := parsedLocalEvent{ev: ev}
		if strings.TrimSpace(ev.ID) == "" {
			log.Printf("[sync] event without id rejected (type=%s)", ev.EventType)
			continue // the terminal cannot match an empty id; never reported as accepted
		}
		switch ev.EventType {
		case "product_upsert":
			p, flags, err := parseProductUpsert(ev.Payload)
			if err != nil {
				log.Printf("[sync] malformed %s event %s rejected: %v", ev.EventType, ev.ID, err)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
			item.product = &p
			item.productFlags = flags
		case "sale":
			var sale models.SaleRecord
			if err := json.Unmarshal(ev.Payload, &sale); err != nil {
				log.Printf("[sync] malformed %s event %s rejected: %v", ev.EventType, ev.ID, err)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
			if sale.Cafe != nil {
				if err := sale.Cafe.Normalize(sale.ID, sale.CreatedAt); err != nil {
					log.Printf("[sync] %s event %s rejected: %v", ev.EventType, ev.ID, err)
					effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
					continue
				}
			}
			sale.NormalizeRefundLink()
			item.sale = &sale
		case "stock_intake":
			var rec models.StockIntakeRecord
			if err := json.Unmarshal(ev.Payload, &rec); err != nil {
				log.Printf("[sync] malformed %s event %s rejected: %v", ev.EventType, ev.ID, err)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
			item.intake = &rec
		case "shift_close", "shift_open":
			var sh models.Shift
			if err := json.Unmarshal(ev.Payload, &sh); err != nil || strings.TrimSpace(sh.ID) == "" {
				log.Printf("[sync] malformed %s event %s rejected: %v", ev.EventType, ev.ID, err)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
			item.shift = &sh
		case "staff_upsert":
			var st models.StaffRecord
			if err := json.Unmarshal(ev.Payload, &st); err != nil || strings.TrimSpace(st.ID) == "" {
				log.Printf("[sync] malformed %s event %s rejected: %v", ev.EventType, ev.ID, err)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
		case "cash_op":
			var op models.CashOp
			if err := json.Unmarshal(ev.Payload, &op); err != nil || strings.TrimSpace(op.ID) == "" || strings.TrimSpace(op.ShiftID) == "" {
				log.Printf("[sync] malformed %s event %s rejected: %v", ev.EventType, ev.ID, err)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
		case "handover_accept":
			var h models.HandoverAccept
			if err := json.Unmarshal(ev.Payload, &h); err != nil || h.ReceivedCash < 0 {
				log.Printf("[sync] malformed %s event %s rejected: %v", ev.EventType, ev.ID, err)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
			if strings.TrimSpace(h.ShiftID) == "" {
				h.ShiftID = ev.EntityID
			}
			if strings.TrimSpace(h.ShiftID) == "" {
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
			item.handover = &h
		case "writeoff":
			var w models.WriteoffRecord
			if err := json.Unmarshal(ev.Payload, &w); err != nil {
				log.Printf("[sync] malformed %s event %s rejected: %v", ev.EventType, ev.ID, err)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
			item.writeoff = &w
		case "inventory_audit":
			var audit models.InventoryAuditRecord
			if err := json.Unmarshal(ev.Payload, &audit); err != nil {
				log.Printf("[sync] malformed %s event %s rejected: %v", ev.EventType, ev.ID, err)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
			item.inventoryAudit = &audit
		case "stock_adjust":
			adj, err := parseStockAdjust(ev)
			if err != nil {
				log.Printf("[sync] malformed %s event %s rejected: %v", ev.EventType, ev.ID, err)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
			item.stockAdjust = &adj
		case "cafe_features":
			features, err := models.ValidateShopFeatures(ev.Payload)
			if err != nil {
				log.Printf("[sync] malformed %s event %s rejected: %v", ev.EventType, ev.ID, err)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
			item.features = features
		case "business_modules":
			bm, err := models.ParseBusinessModules(ev.Payload, false)
			if err != nil {
				log.Printf("[sync] malformed %s event %s rejected: %v", ev.EventType, ev.ID, err)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
			item.modules = &bm
		case "cafe_config":
			cfg, err := models.ParseCafeConfig(ev.Payload)
			if err != nil {
				log.Printf("[sync] malformed %s event %s rejected: %v", ev.EventType, ev.ID, err)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
			item.cafeConfig = &cfg
		case "cafe_kitchen_status":
			ks, err := models.ParseCafeKitchenStatus(ev.Payload)
			if err != nil {
				log.Printf("[sync] malformed %s event %s rejected: %v", ev.EventType, ev.ID, err)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
			item.kitchenStatus = &ks
		case "cafe_delivery_status":
			ds, err := models.ParseCafeDeliveryStatus(ev.Payload)
			if err != nil {
				log.Printf("[sync] malformed %s event %s rejected: %v", ev.EventType, ev.ID, err)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
			item.deliveryStatus = &ds
		case "loyalty_entry":
			le, err := models.ParseLoyaltyEntry(ev.Payload)
			if err != nil {
				log.Printf("[sync] malformed %s event %s rejected: %v", ev.EventType, ev.ID, err)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
			item.loyalty = &le
		case "cafe_prep_time":
			pt, err := models.ParseCafePrepTime(ev.Payload)
			if err != nil {
				log.Printf("[sync] malformed %s event %s rejected: %v", ev.EventType, ev.ID, err)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
			item.prepTime = &pt
		case "customer_debt_tx", "supplier_tx":
			// POS-local ledgers: accepted (recorded as processed) so terminals stop retrying them.
		default:
			// Forward compatibility (same rule as the PostgreSQL store): a type this server does not know is
			// accepted and relayed verbatim without projection. Only an empty type / non-JSON payload is refused.
			if strings.TrimSpace(ev.EventType) == "" || (len(ev.Payload) > 0 && !json.Valid(ev.Payload)) {
				log.Printf("[sync] unknown event type %q (event %s) with a bad type or payload rejected", ev.EventType, ev.ID)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
		}
		parsed = append(parsed, item)
	}

	l.mu.Lock()
	defer l.mu.Unlock()

	dirty := false
	for _, item := range parsed {
		ev := item.ev
		if l.data.ProcessedEvents[ev.ID] {
			effects.AcceptedIDs = append(effects.AcceptedIDs, ev.ID)
			continue
		}

		logIt := true
		switch ev.EventType {
		case "product_upsert":
			p := *item.product
			// Deduplicate by barcode so POS and Mobile never create duplicate rows for the same item
			if key, ok := l.findProductKeyLocked(p.ID, p.Barcode); ok && key != p.ID {
				p.ID = key
			}
			// SKU rule (sku.go): same first-free-suffix resolution as PostgreSQL, relayed with the conflict flag.
			skuRequested, skuChanged := "", false
			if skuNeedsCheck(item.productFlags, p.SKU, p.IsActive) {
				final, changed, _ := uniqueSKU(strings.TrimSpace(p.SKU), p.ID, func(cand string) (bool, error) {
					return l.skuTakenLocked(p.ID, cand), nil
				})
				if changed {
					skuRequested, skuChanged = strings.TrimSpace(p.SKU), true
					p.SKU = final
				}
			}
			// Stock only moves through events: stock_qty from the payload is ignored (a new product starts at 0,
			// an existing one keeps its stock). cost_price / is_active change only when the payload carries them.
			p.StockQty = 0
			if old, exists := l.data.Products[p.ID]; exists {
				// Same rule as PostgreSQL and the kassas: the newer updated_at wins; a stale edit (also a stale
				// is_active:true after a newer deactivation) changes nothing and is not relayed.
				if productEditIsStale(p.UpdatedAt, old.UpdatedAt) {
					logIt = false
					break
				}
				p.StockQty = old.StockQty
				if !(item.productFlags.costSet && p.CostPrice > 0) {
					p.CostPrice = old.CostPrice
				}
				if !item.productFlags.activeSet {
					p.IsActive = old.IsActive
				}
				if !item.productFlags.skuSet {
					p.SKU = old.SKU
				}
				if !item.productFlags.weighedSet {
					p.IsWeighed = old.IsWeighed
				}
				if !item.productFlags.minQtySet {
					p.MinQty = old.MinQty
				}
				if !item.productFlags.maxQtySet {
					p.MaxQty = old.MaxQty
				}
				if !item.productFlags.unitSet {
					p.Unit = models.NormalizeUnit(old.Unit, old.IsWeighed)
				}
				if !item.productFlags.trackSet {
					p.TrackStock = old.TrackStock
				}
			}
			l.data.Products[p.ID] = p
			// Relay the stored cost_price / is_active when the sender left them out (kassas need both).
			if !item.productFlags.costSet || !item.productFlags.activeSet {
				if filled, ok := fillProductWireFields(ev.Payload, p.CostPrice, p.IsActive, !item.productFlags.costSet, !item.productFlags.activeSet); ok {
					ev.Payload = filled
				}
			}
			if skuChanged {
				if out, ok := withSKUConflict(ev.Payload, p.SKU, skuRequested); ok {
					ev.Payload = out
				}
			}

		case "sale":
			sale := *item.sale
			logIt = false
			if _, exists := l.data.Sales[sale.ID]; !exists {
				logIt = true
				l.data.Sales[sale.ID] = sale
				stockless := l.stocklessEnabledLocked()
				for _, si := range sale.Items {
					if key, ok := l.findProductKeyLocked(si.ProductID, si.Barcode); ok && (!stockless || l.data.Products[key].TracksStock()) {
						p := l.data.Products[key]
						if sale.IsRefund {
							p.StockQty += si.BaseQty
						} else {
							p.StockQty -= si.BaseQty
						}
						p.UpdatedAt = sale.CreatedAt
						l.data.Products[key] = p
						if p.StockQty <= p.MinStockQty {
							effects.LowStock = append(effects.LowStock, p)
						}
					}
				}
			}

		case "stock_intake":
			rec := *item.intake
			logIt = false
			if _, exists := l.data.Intakes[rec.ID]; !exists {
				logIt = true
				l.data.Intakes[rec.ID] = rec
				if key, ok := l.findProductKeyLocked(rec.ProductID, rec.Barcode); ok {
					p := l.data.Products[key]
					p.StockQty += rec.TotalBaseQty
					if rec.UnitCost > 0 {
						p.CostPrice = rec.UnitCost
					}
					p.UpdatedAt = rec.CreatedAt
					l.data.Products[key] = p
				}
				if key, ok := l.findProductKeyLocked(rec.ProductID, rec.Barcode); ok {
					rec.IsWeighed = l.data.Products[key].IsWeighed
				}
				effects.Intakes = append(effects.Intakes, rec)
			}

		case "shift_open":
			sh := *item.shift
			logIt = false
			if _, exists := l.data.Shifts[sh.ID]; !exists {
				logIt = true
				sh.Status = "open"
				sh.ClosedAt = nil
				l.data.Shifts[sh.ID] = sh
			}

		case "shift_close":
			sh := *item.shift
			logIt = false
			if old, exists := l.data.Shifts[sh.ID]; !exists || (old.Status == "open" && sh.Status != "open") {
				logIt = true
				l.data.Shifts[sh.ID] = sh
				effects.ClosedShift = append(effects.ClosedShift, sh)
			}

		case "handover_accept":
			h := *item.handover
			if sh, exists := l.data.Shifts[h.ShiftID]; exists {
				logIt = false
				if sh.Status == "closed" && sh.HandoverStatus == "pending" {
					logIt = true
					sh.HandoverStatus = "accepted"
					cash := h.ReceivedCash
					sh.HandoverCash = &cash
					l.data.Shifts[sh.ID] = sh
				}
			}

		case "writeoff":
			w := *item.writeoff
			logIt = false
			if _, exists := l.data.Writeoffs[w.ID]; !exists {
				logIt = true
				l.data.Writeoffs[w.ID] = w
				if key, ok := l.findProductKeyLocked(w.ProductID, w.Barcode); ok {
					p := l.data.Products[key]
					p.StockQty -= w.QtyBase
					p.UpdatedAt = w.CreatedAt
					l.data.Products[key] = p
				}
			}

		case "inventory_audit":
			audit := *item.inventoryAudit
			logIt = false
			if _, exists := l.data.InventoryAudits[audit.ID]; !exists {
				logIt = true
				l.data.InventoryAudits[audit.ID] = audit
				fx := audit
				fx.Items = append([]models.InventoryAuditItem(nil), audit.Items...)
				for i, ai := range audit.Items {
					if key, ok := l.findProductKeyLocked(ai.ProductID, ai.Barcode); ok {
						p := l.data.Products[key]
						// Delta (counted - expected at count time) so concurrent sales are not overwritten
						p.StockQty += ai.CountedQty - ai.ExpectedQty
						fx.Items[i].IsWeighed = p.IsWeighed
						p.UpdatedAt = audit.CreatedAt
						l.data.Products[key] = p
					}
				}
				effects.InventoryAudits = append(effects.InventoryAudits, fx)
			}
		}

		if item.features != nil {
			// Last writer wins by the profile's own updated_at (see putShopFeatures); a stale one is not relayed.
			incoming := models.FeaturesUpdatedAt(item.features)
			prev := ""
			if l.data.ShopFeatures != nil {
				prev = models.FeaturesUpdatedAt(l.data.ShopFeatures.Features)
			}
			if l.data.ShopFeatures == nil || models.FeaturesNewer(incoming, prev) {
				at := incoming
				if at == "" {
					at = ev.CreatedAt
				}
				l.data.ShopFeatures = &models.ShopFeatures{Features: item.features, UpdatedAt: at}
			} else {
				logIt = false
			}
		}

		if item.modules != nil {
			// Last writer wins by the profile's updated_at (see putShopModules); a stale one is not relayed.
			prev := ""
			if l.data.ShopModules != nil {
				prev = l.data.ShopModules.UpdatedAt
			}
			if l.data.ShopModules == nil || models.FeaturesNewer(item.modules.UpdatedAt, prev) {
				bm := *item.modules
				if bm.UpdatedAt == "" {
					bm.UpdatedAt = ev.CreatedAt
				}
				l.data.ShopModules = &bm
			} else {
				logIt = false
			}
		}

		if item.cafeConfig != nil && !l.putCafeConfigLocked(*item.cafeConfig) {
			logIt = false // a newer version is stored: not relayed
		}

		if item.kitchenStatus != nil && !l.setCafeKitchenStatusLocked(*item.kitchenStatus) {
			logIt = false // unknown order or a newer status is stored: not relayed
		}

		if item.deliveryStatus != nil && !l.setCafeDeliveryStatusLocked(*item.deliveryStatus) {
			logIt = false // unknown delivery order or the stored status wins: not relayed
		}

		if item.loyalty != nil && !l.putLoyaltyLocked(*item.loyalty, ev.CreatedAt) {
			logIt = false // the same ledger line is already stored: not relayed again
		}

		if item.prepTime != nil {
			l.putCafePrepTimeLocked(*item.prepTime, time.Now())
			logIt = false // only the owner's reports read it: never relayed
		}

		if item.stockAdjust != nil {
			adj := *item.stockAdjust
			logIt = false
			if _, exists := l.data.StockAdjusts[adj.ID]; !exists {
				logIt = true
				key, found := l.findProductKeyLocked(adj.ProductID, adj.Barcode)
				if found {
					p := l.data.Products[key]
					adj.ProductID = key
					adj.ProductName = p.Name
					// No clamp and no updated_at bump (master-data timestamp only).
					p.StockQty += adj.DeltaBase
					l.data.Products[key] = p
					if adj.DeltaBase < 0 && p.StockQty <= p.MinStockQty {
						effects.LowStock = append(effects.LowStock, p)
					}
				} else {
					log.Printf("[sync] stock_adjust %s: product %q / barcode %q unknown, movement recorded without stock change", ev.ID, adj.ProductID, adj.Barcode)
				}
				if l.data.StockAdjusts == nil {
					l.data.StockAdjusts = make(map[string]models.StockAdjustRecord)
				}
				l.data.StockAdjusts[adj.ID] = adj
			}
		}

		if logIt {
			payload := ev.Payload
			if len(payload) == 0 {
				payload = json.RawMessage("null")
			}
			l.data.NextSeq++
			l.data.SyncLog = append(l.data.SyncLog, models.PullEvent{
				Seq: l.data.NextSeq, EventID: ev.ID, DeviceID: deviceID, EventType: ev.EventType,
				EntityID: ev.EntityID, Payload: payload, CreatedAt: ev.CreatedAt,
			})
		}
		l.data.ProcessedEvents[ev.ID] = true
		effects.AcceptedIDs = append(effects.AcceptedIDs, ev.ID)
		dirty = true
	}

	if dirty {
		if err := l.persistLocked(); err != nil {
			return nil, err
		}
	}
	return effects, nil
}

func isCreatedTodayTashkent(createdAt string, now time.Time) bool {
	todayPrefix := now.In(tashkentZone).Format("2006-01-02")
	if ts, err := time.Parse(time.RFC3339Nano, createdAt); err == nil {
		return ts.In(tashkentZone).Format("2006-01-02") == todayPrefix
	}
	if ts, err := time.Parse(time.RFC3339, createdAt); err == nil {
		return ts.In(tashkentZone).Format("2006-01-02") == todayPrefix
	}
	startISO, endISO := todayRangeISO()
	return createdAt >= startISO && createdAt < endISO
}

func (l *LocalStore) GetTodaySummary(_ context.Context) (models.TodaySummary, error) {
	l.mu.RLock()
	defer l.mu.RUnlock()

	now := time.Now()
	var out models.TodaySummary
	for _, s := range l.data.Sales {
		if isCreatedTodayTashkent(s.CreatedAt, now) {
			out.RevenueUZS += s.TotalUZS
			out.ProfitUZS += s.NetProfitUZS
			out.SalesCount++
			cash, card, debt := s.Split()
			out.CashUZS += cash
			out.CardUZS += card
			out.DebtUZS += debt
		}
	}
	return out, nil
}

func (l *LocalStore) SearchStock(ctx context.Context, query string) ([]models.Product, error) {
	return l.ListProducts(ctx, query, 20)
}

func (l *LocalStore) ListProducts(ctx context.Context, query string, limit int) ([]models.Product, error) {
	return l.ListProductsPage(ctx, query, limit, "", "")
}

// ListProductsPage: see Store.ListProductsPage (ordered by name then id, keyset cursor).
func (l *LocalStore) ListProductsPage(_ context.Context, query string, limit int, afterName, afterID string) ([]models.Product, error) {
	l.mu.RLock()
	defer l.mu.RUnlock()

	if limit <= 0 {
		limit = 500
	}
	if limit > 2000 {
		limit = 2000
	}

	q := strings.ToLower(strings.TrimSpace(query))
	out := make([]models.Product, 0, 32)
	latest := l.latestExpiryLocked()
	now := time.Now()
	for _, p := range l.data.Products {
		if !p.IsActive {
			continue
		}
		if afterID != "" && !ProductAfter(p.Name, p.ID, afterName, afterID) {
			continue
		}
		p.Unit = models.NormalizeUnit(p.Unit, p.IsWeighed)
		setProductExpiry(&p, latest[p.ID], now)
		packMatches := p.PackBarcode != nil && strings.Contains(strings.ToLower(*p.PackBarcode), q)
		if q == "" || strings.Contains(strings.ToLower(p.Name), q) || strings.Contains(strings.ToLower(p.Barcode), q) || strings.Contains(strings.ToLower(p.SKU), q) || packMatches {
			out = append(out, p)
		}
	}
	sort.Slice(out, func(i, j int) bool {
		if out[i].Name != out[j].Name {
			return out[i].Name < out[j].Name
		}
		return out[i].ID < out[j].ID
	})
	if len(out) > limit {
		out = out[:limit]
	}
	return out, nil
}

// productEditIsStale reports an incoming product edit that is strictly older than the stored row (both
// timestamps must parse; an unparseable one never blocks an edit).
func productEditIsStale(incoming, stored string) bool {
	in, ok1 := parseTS(incoming)
	st, ok2 := parseTS(stored)
	return ok1 && ok2 && in.Before(st)
}

// ProductAfter reports whether (name, id) sorts strictly after the cursor (afterName, afterID) in the catalog
// order (name, then id; byte-wise). The PostgreSQL store does the same comparison in SQL with its collation.
func ProductAfter(name, id, afterName, afterID string) bool {
	if name != afterName {
		return name > afterName
	}
	return id > afterID
}

// stocklessEnabledLocked is the file-store twin of stocklessEnabled (caller holds l.mu): track_stock = false only
// skips stock when the stored profile is fastfood|cafe with sell_without_stock.
func (l *LocalStore) stocklessEnabledLocked() bool {
	return l.data.ShopFeatures != nil && models.StocklessEnabled(l.data.ShopFeatures.Features)
}

func (l *LocalStore) GetLowStockProducts(_ context.Context) ([]models.Product, error) {
	l.mu.RLock()
	defer l.mu.RUnlock()

	stockless := l.stocklessEnabledLocked()
	out := make([]models.Product, 0, 25)
	for _, p := range l.data.Products {
		if p.IsActive && (!stockless || p.TracksStock()) && p.StockQty <= p.MinStockQty {
			out = append(out, p)
		}
	}
	sort.Slice(out, func(i, j int) bool { return out[i].StockQty < out[j].StockQty })
	if len(out) > 25 {
		out = out[:25]
	}
	return out, nil
}

func (l *LocalStore) GetDebtSummary(_ context.Context) (models.DebtSummary, error) {
	l.mu.RLock()
	defer l.mu.RUnlock()

	var out models.DebtSummary
	for _, rec := range l.data.Intakes {
		out.SupplierDebtUZS += rec.DebtUZS
	}
	for _, s := range l.data.Sales {
		if _, _, debt := s.Split(); debt > 0 && !s.IsRefund {
			out.CustomerDebtUZS += debt
		}
	}
	return out, nil
}

func (l *LocalStore) GetServerStats(_ context.Context) (models.ServerStats, error) {
	l.mu.RLock()
	defer l.mu.RUnlock()

	activeProducts := int64(0)
	for _, p := range l.data.Products {
		if p.IsActive {
			activeProducts++
		}
	}
	return models.ServerStats{
		Engine:            "local-json",
		ProductsCount:     activeProducts,
		SalesCount:        int64(len(l.data.Sales)),
		SyncedEventsCount: int64(len(l.data.ProcessedEvents)),
	}, nil
}

func (l *LocalStore) ListMovements(_ context.Context, limit int) ([]models.WarehouseMovement, error) {
	l.mu.RLock()
	defer l.mu.RUnlock()

	if limit <= 0 {
		limit = 50
	}
	if limit > 200 {
		limit = 200
	}

	out := make([]models.WarehouseMovement, 0, len(l.data.Intakes)+len(l.data.Writeoffs)+len(l.data.InventoryAudits)+len(l.data.StockAdjusts))
	weighed := func(productID, barcode string) bool {
		if key, ok := l.findProductKeyLocked(productID, barcode); ok {
			return l.data.Products[key].IsWeighed
		}
		return false
	}
	for _, rec := range l.data.Intakes {
		note := rec.SupplierName
		if strings.TrimSpace(rec.Notes) != "" {
			note = note + " • " + rec.Notes
		}
		out = append(out, models.WarehouseMovement{
			ID:          "in-" + rec.ID,
			Kind:        "kirim",
			ProductID:   rec.ProductID,
			ProductName: rec.ProductName,
			Barcode:     rec.Barcode,
			QtyDelta:    rec.TotalBaseQty,
			TotalUZS:    rec.TotalCost,
			Note:        note,
			Actor:       rec.CreatedBy,
			CreatedAt:   rec.CreatedAt,
			IsWeighed:   weighed(rec.ProductID, rec.Barcode),
		})
	}
	for _, w := range l.data.Writeoffs {
		out = append(out, models.WarehouseMovement{
			ID:          "wo-" + w.ID,
			Kind:        "spisaniye",
			ProductID:   w.ProductID,
			ProductName: w.ProductName,
			Barcode:     w.Barcode,
			QtyDelta:    -w.QtyBase,
			TotalUZS:    -w.TotalLoss,
			Note:        w.Reason,
			Actor:       w.CreatedBy,
			CreatedAt:   w.CreatedAt,
			IsWeighed:   weighed(w.ProductID, w.Barcode),
		})
	}
	for _, a := range l.data.InventoryAudits {
		out = append(out, models.WarehouseMovement{
			ID:          "au-" + a.ID,
			Kind:        "inventar",
			ProductID:   a.ID,
			ProductName: a.Title,
			QtyDelta:    a.CountedProducts,
			TotalUZS:    a.TotalDiffValueUZS,
			Note:        a.Notes,
			Actor:       a.AuditorName,
			CreatedAt:   a.CreatedAt,
		})
	}
	for _, a := range l.data.StockAdjusts {
		out = append(out, models.WarehouseMovement{
			ID:          "ad-" + a.ID,
			Kind:        "tuzatish",
			ProductID:   a.ProductID,
			ProductName: a.ProductName,
			Barcode:     a.Barcode,
			QtyDelta:    a.DeltaBase,
			Note:        a.Reason,
			Actor:       a.CreatedBy,
			CreatedAt:   a.CreatedAt,
			IsWeighed:   weighed(a.ProductID, a.Barcode),
		})
	}
	sort.Slice(out, func(i, j int) bool { return out[i].CreatedAt > out[j].CreatedAt })
	if len(out) > limit {
		out = out[:limit]
	}
	return out, nil
}

func (l *LocalStore) SaveCrashReport(_ context.Context, report models.CrashReport) (bool, error) {
	l.mu.Lock()
	defer l.mu.Unlock()

	if l.data.CrashReports == nil {
		l.data.CrashReports = make(map[string]models.CrashReport)
	}
	if _, exists := l.data.CrashReports[report.ID]; exists {
		return false, nil
	}
	if report.ReceivedAt == "" {
		report.ReceivedAt = time.Now().UTC().Format(time.RFC3339)
	}
	l.data.CrashReports[report.ID] = report

	// Cap stored crash reports to the most recent 500 entries so local JSON stays compact
	if len(l.data.CrashReports) > 500 {
		all := make([]models.CrashReport, 0, len(l.data.CrashReports))
		for _, r := range l.data.CrashReports {
			all = append(all, r)
		}
		sort.Slice(all, func(i, j int) bool { return all[i].OccurredAt > all[j].OccurredAt })
		trimmed := make(map[string]models.CrashReport, 500)
		for _, r := range all[:500] {
			trimmed[r.ID] = r
		}
		l.data.CrashReports = trimmed
	}

	if err := l.persistLocked(); err != nil {
		return false, err
	}
	return true, nil
}

func (l *LocalStore) ListCrashReports(_ context.Context, limit int) ([]models.CrashReport, error) {
	l.mu.RLock()
	defer l.mu.RUnlock()

	if limit <= 0 {
		limit = 50
	}
	if limit > 200 {
		limit = 200
	}
	out := make([]models.CrashReport, 0, len(l.data.CrashReports))
	for _, r := range l.data.CrashReports {
		out = append(out, r)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].OccurredAt > out[j].OccurredAt })
	if len(out) > limit {
		out = out[:limit]
	}
	return out, nil
}

// PullEvents returns log entries after cursor, excluding the caller's own device (see docs/SYNC_PROTOCOL.md).
func (l *LocalStore) PullEvents(ctx context.Context, deviceID string, cursor int64, limit int) (*models.PullResponse, error) {
	return l.PullEventsOpts(ctx, deviceID, cursor, limit, false)
}

// PullEventsOpts is PullEvents; includeSelf=true also returns the caller's own device events.
func (l *LocalStore) PullEventsOpts(_ context.Context, deviceID string, cursor int64, limit int, includeSelf bool) (*models.PullResponse, error) {
	limit = clampPullLimit(limit)
	l.mu.RLock()
	defer l.mu.RUnlock()
	out := &models.PullResponse{Events: make([]models.PullEvent, 0, 32), NextCursor: cursor}
	if n := len(l.data.SyncLog); n > 0 {
		out.LatestSeq = l.data.SyncLog[n-1].Seq
	}
	start := sort.Search(len(l.data.SyncLog), func(i int) bool { return l.data.SyncLog[i].Seq > cursor })
	size := 0
	for _, e := range l.data.SyncLog[start:] {
		if e.DeviceID == deviceID && !includeSelf {
			continue
		}
		n := pullEventSize(e)
		if len(out.Events) == limit || (len(out.Events) > 0 && size+n > maxPullBytes) {
			out.More = true
			break
		}
		size += n
		out.Events = append(out.Events, e)
		out.NextCursor = e.Seq
	}
	return out, nil
}

// TouchDevice upserts the device registry entry; a new device beyond MaxDevicesPerShop is refused after devices
// unseen for DeviceStaleAfter were pruned. A known device is written at most once per DeviceTouchEvery.
func (l *LocalStore) TouchDevice(_ context.Context, d models.Device) error {
	l.mu.Lock()
	defer l.mu.Unlock()
	nowT := time.Now().UTC()
	now := nowT.Format(time.RFC3339)
	cur, known := l.data.Devices[d.DeviceID]
	if !known {
		if len(l.data.Devices) >= MaxDevicesPerShop {
			for id, o := range l.data.Devices {
				seen, err := time.Parse(time.RFC3339, o.LastSeen)
				if err != nil {
					seen, _ = time.Parse(time.RFC3339, o.FirstSeen)
				}
				if nowT.Sub(seen) > DeviceStaleAfter {
					delete(l.data.Devices, id)
				}
			}
		}
		if len(l.data.Devices) >= MaxDevicesPerShop {
			return ErrTooManyDevices
		}
		cur = models.Device{DeviceID: d.DeviceID, FirstSeen: now}
	}
	changed := !known
	if d.KassaNo > 0 && d.KassaNo != cur.KassaNo {
		cur.KassaNo = d.KassaNo
		changed = true
	}
	if d.AppVersion != "" && d.AppVersion != cur.AppVersion {
		cur.AppVersion = d.AppVersion
		changed = true
	}
	if seen, err := time.Parse(time.RFC3339, cur.LastSeen); err != nil || nowT.Sub(seen) >= DeviceTouchEvery {
		changed = true
	}
	if !changed {
		return nil
	}
	cur.LastSeen = now
	l.data.Devices[d.DeviceID] = cur
	return l.persistLocked()
}

func (l *LocalStore) ListDevices(_ context.Context) ([]models.Device, error) {
	l.mu.RLock()
	defer l.mu.RUnlock()
	out := make([]models.Device, 0, len(l.data.Devices))
	for _, d := range l.data.Devices {
		out = append(out, d)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].DeviceID < out[j].DeviceID })
	return out, nil
}
