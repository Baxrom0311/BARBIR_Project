package db

import (
	"context"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"strings"
	"time"

	"github.com/Vafoyev/baribr-backend/internal/models"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgxpool"
)

//go:embed migrations/001_init.sql
var initSchemaSQL string

//go:embed migrations/002_shop_scope.sql
var shopScopeSQL string

//go:embed migrations/003_sync_log.sql
var syncLogSQL string

//go:embed migrations/004_stock_adjust.sql
var stockAdjustSQL string

//go:embed migrations/005_accounts.sql
var accountsSQL string

//go:embed migrations/006_reserved.sql
var reservedSQL string

//go:embed migrations/007_tenant_state.sql
var tenantStateSQL string

//go:embed migrations/008_device_sessions.sql
var deviceSessionsSQL string

//go:embed migrations/009_ai_usage.sql
var aiUsageSQL string

//go:embed migrations/010_web_sessions.sql
var webSessionsSQL string

//go:embed migrations/011_analytics.sql
var analyticsSQL string

//go:embed migrations/012_split_payment.sql
var splitPaymentSQL string

//go:embed migrations/013_cashier_shifts.sql
var cashierShiftsSQL string

//go:embed migrations/014_units_expiry.sql
var unitsExpirySQL string

//go:embed migrations/015_pending_sync.sql
var pendingSyncSQL string

//go:embed migrations/016_sku_unique_typed_ts.sql
var skuTypedTsSQL string

//go:embed migrations/017_heartbeat_kassa.sql
var heartbeatKassaSQL string

//go:embed migrations/018_min_max_qty.sql
var minMaxQtySQL string

//go:embed migrations/019_cafe.sql
var cafeSQL string

//go:embed migrations/020_cafe_config.sql
var cafeConfigSQL string

//go:embed migrations/021_cafe_stats_links.sql
var cafeStatsLinksSQL string

//go:embed migrations/022_loyalty.sql
var loyaltySQL string

//go:embed migrations/023_qr_menu.sql
var qrMenuSQL string

//go:embed migrations/024_qr_calls.sql
var qrCallsSQL string

//go:embed migrations/025_cafe_delivery.sql
var cafeDeliverySQL string

//go:embed migrations/026_cafe_prep_times.sql
var cafePrepTimesSQL string

//go:embed migrations/027_cafe_delivery_status.sql
var cafeDeliveryStatusSQL string

//go:embed migrations/029_tenants_licenses.sql
var tenantsLicensesSQL string

//go:embed migrations/030_server_epoch.sql
var serverEpochSQL string

//go:embed migrations/031_cart_removals.sql
var cartRemovalsSQL string

//go:embed migrations/032_device_telemetry.sql
var deviceTelemetrySQL string

//go:embed migrations/033_alerts.sql
var alertsSQL string

//go:embed migrations/034_business_modules.sql
var businessModulesSQL string

//go:embed migrations/035_device_codes.sql
var deviceCodesSQL string

//go:embed migrations/036_admin_users.sql
var adminUsersSQL string

//go:embed migrations/037_billing.sql
var billingSQL string

//go:embed migrations/039_wholesale.sql
var wholesaleSQL string

//go:embed migrations/040_rls_lifecycle.sql
var rlsLifecycleSQL string

// Uzbekistan standard timezone (UTC+5) so daily summaries match shop working hours.
var tashkentZone = time.FixedZone("Asia/Tashkent", 5*60*60)

func todayRangeISO() (string, string) {
	now := time.Now().In(tashkentZone)
	start := time.Date(now.Year(), now.Month(), now.Day(), 0, 0, 0, 0, tashkentZone)
	end := start.Add(24 * time.Hour)
	return start.UTC().Format(time.RFC3339), end.UTC().Format(time.RFC3339)
}

type Store struct {
	pool *timedPool
	// platform is the cross-shop pool (Pool()): every connection runs with app.rls_bypass = 'on' at session
	// level. Only platform code uses it (tenant backup / export / purge, vendor alerts, metrics, janitors).
	platform *pgxpool.Pool
}

type SyncEffects struct {
	AcceptedIDs []string
	// RejectedIDs are permanently malformed events (bad JSON payload). They are reported back to the
	// terminal so a single poison event can never block the whole outbox queue.
	RejectedIDs     []string
	Intakes         []models.StockIntakeRecord
	ClosedShift     []models.Shift
	LowStock        []models.Product
	InventoryAudits []models.InventoryAuditRecord

	// skipLog is set by the store when an accepted event had no effect because its entity already existed
	// (replay under a new event id): such an event must not reach other kassas through pull.
	skipLog bool
	// logPayload, when set, replaces the event payload in sync_log (a product_upsert that omitted cost_price /
	// is_active is logged with the stored values so every kassa can parse it).
	logPayload []byte
}

// Connect opens a production-tuned PostgreSQL connection pool (default PoolOptions) and applies idempotent
// migrations.
func Connect(ctx context.Context, databaseURL string) (*Store, error) {
	return ConnectOpts(ctx, databaseURL, PoolOptions{})
}

// ConnectOpts is Connect with explicit pool limits and query / statement timeouts.
func ConnectOpts(ctx context.Context, databaseURL string, opts PoolOptions) (*Store, error) {
	cfg, err := pgxpool.ParseConfig(databaseURL)
	if err != nil {
		return nil, fmt.Errorf("pgxpool.ParseConfig: %w", err)
	}
	applyPoolOptions(cfg, opts)

	pool, err := pgxpool.NewWithConfig(ctx, cfg)
	if err != nil {
		return nil, fmt.Errorf("pgxpool.NewWithConfig: %w", err)
	}
	pingCtx, cancel := context.WithTimeout(ctx, 5*time.Second)
	defer cancel()
	if err := pool.Ping(pingCtx); err != nil {
		pool.Close()
		return nil, fmt.Errorf("pgxpool.Ping: %w", err)
	}
	if !opts.SkipMigrations {
		if err := applyMigrations(ctx, pool); err != nil {
			pool.Close()
			return nil, err
		}
		rep, err := ApplyRLSMode(ctx, pool, opts.SetRLSForce, opts.RLSForce)
		if err != nil {
			pool.Close()
			return nil, err
		}
		logRLSReport(rep)
	}
	// Set app.shop_id per call when asked to, or whenever the database enforces the policies on this role
	// (FORCEd tables, or tables this role does not own): a tool connecting to a FORCEd database keeps working.
	rlsOn := opts.rlsContext()
	if !rlsOn {
		applies, err := rlsApplies(ctx, pool)
		if err != nil {
			pool.Close()
			return nil, fmt.Errorf("rls: %w", err)
		}
		rlsOn = applies
	}
	platform, err := newPlatformPool(ctx, databaseURL, opts)
	if err != nil {
		pool.Close()
		return nil, err
	}
	if !opts.SkipMigrations {
		if err := backfillTenantState(ctx, platform); err != nil {
			platform.Close()
			pool.Close()
			return nil, fmt.Errorf("backfill tenant state: %w", err)
		}
	}
	return &Store{pool: &timedPool{Pool: pool, timeout: opts.queryTimeout(), rls: rlsOn}, platform: platform}, nil
}

// platformMaxConns caps the cross-shop pool (background jobs and admin views only).
const platformMaxConns = 5

// newPlatformPool opens the small cross-shop pool: every session sets app.rls_bypass = 'on' once, right after
// connecting, so platform code (which filters by shop itself, or deliberately reads all shops) keeps working
// when RLS is enforced. PoolOptions.PlatformURL may point at a separate (e.g. BYPASSRLS) role.
func newPlatformPool(ctx context.Context, databaseURL string, opts PoolOptions) (*pgxpool.Pool, error) {
	u := databaseURL
	if strings.TrimSpace(opts.PlatformURL) != "" {
		u = opts.PlatformURL
	}
	cfg, err := pgxpool.ParseConfig(u)
	if err != nil {
		return nil, fmt.Errorf("platform pool: %w", err)
	}
	applyPoolOptions(cfg, PoolOptions{QueryTimeout: opts.QueryTimeout, StatementTimeout: opts.StatementTimeout, MaxConns: platformMaxConns})
	cfg.MinConns = 0
	cfg.AfterConnect = func(ctx context.Context, c *pgx.Conn) error {
		_, err := c.Exec(ctx, `SELECT set_config('app.rls_bypass', 'on', false)`)
		return err
	}
	p, err := pgxpool.NewWithConfig(ctx, cfg)
	if err != nil {
		return nil, fmt.Errorf("platform pool: %w", err)
	}
	return p, nil
}

func (s *Store) Close() {
	if s.platform != nil {
		s.platform.Close()
	}
	if s.pool != nil {
		s.pool.Close()
	}
}

func (s *Store) EngineName() string {
	return "postgresql"
}

func (s *Store) Ping(ctx context.Context) error {
	return s.pool.Ping(ctx)
}

// errRejected marks a permanently unprocessable event (malformed payload, empty id, constraint/data error).
type errRejected struct{ cause error }

func (e *errRejected) Error() string { return e.cause.Error() }
func (e *errRejected) Unwrap() error { return e.cause }

func reject(format string, args ...any) error {
	return &errRejected{cause: fmt.Errorf(format, args...)}
}

// isDataError reports whether a PostgreSQL error is deterministic for this payload (retrying can never
// succeed) as opposed to transient (connection loss, deadlock, serialization, resource exhaustion).
func isDataError(err error) bool {
	var pgErr *pgconn.PgError
	if !errors.As(err, &pgErr) {
		return false
	}
	switch {
	case strings.HasPrefix(pgErr.Code, "22"), // data exception
		strings.HasPrefix(pgErr.Code, "23"): // integrity constraint violation
		return true
	}
	return false
}

// resolveProductID picks the product row deterministically: an exact id match always wins, the barcode is
// only a fallback (lowest id first) so one stock change can never hit two rows.
func resolveProductID(ctx context.Context, tx pgx.Tx, id, barcode string) (string, error) {
	shop := ShopFrom(ctx)
	if id != "" {
		var found string
		err := tx.QueryRow(ctx, `SELECT id FROM products WHERE shop_id = $2 AND id = $1`, id, shop).Scan(&found)
		if err == nil {
			return found, nil
		}
		if !errors.Is(err, pgx.ErrNoRows) {
			return "", err
		}
	}
	if bc := strings.TrimSpace(barcode); bc != "" {
		var found string
		err := tx.QueryRow(ctx, `SELECT id FROM products WHERE shop_id = $2 AND barcode = $1 ORDER BY id LIMIT 1`, bc, shop).Scan(&found)
		if err == nil {
			return found, nil
		}
		if !errors.Is(err, pgx.ErrNoRows) {
			return "", err
		}
	}
	return "", nil
}

// ProcessSyncBatch applies offline events idempotently. Every event runs in its own savepoint inside one
// transaction: a poison event is rolled back alone and reported in RejectedIDs, the rest of the batch still
// commits. Transient errors (connection, deadlock...) abort the whole batch so the client retries it.
// AcceptedIDs / RejectedIDs are exact: an id appears in at most one of them.
func (s *Store) ProcessSyncBatch(ctx context.Context, deviceID string, events []models.OutboxEvent) (*SyncEffects, error) {
	eff, err := s.processSyncBatch(ctx, deviceID, events)
	return eff, mapBusy(err)
}

func (s *Store) processSyncBatch(ctx context.Context, deviceID string, events []models.OutboxEvent) (*SyncEffects, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	effects := &SyncEffects{
		AcceptedIDs: make([]string, 0, len(events)),
	}
	if len(events) == 0 {
		return effects, nil
	}

	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return nil, err
	}
	defer func() { _ = tx.Rollback(ctx) }()

	// Serialize writers per shop until commit: sync_log.seq is then handed out in commit order, so a puller's
	// cursor can never skip a row that commits later with a lower seq.
	// The wait is bounded (lock_timeout, SQLSTATE 55P03 -> ErrBusy): a stuck push must not pin every pooled
	// connection behind its shop lock.
	if err := setLockTimeout(ctx, tx); err != nil {
		return nil, err
	}
	if _, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock(hashtext('sync_log:' || $1))`, ShopFrom(ctx)); err != nil {
		return nil, err
	}

	for _, ev := range events {
		if strings.TrimSpace(ev.ID) == "" {
			log.Printf("[sync] event without id rejected (type=%s)", ev.EventType)
			continue // nothing the terminal could match; it never marks an empty id as synced
		}
		sp, err := tx.Begin(ctx)
		if err != nil {
			return nil, err
		}
		local := &SyncEffects{}
		perr := s.processEvent(ctx, sp, deviceID, ev, local)
		if perr != nil {
			_ = sp.Rollback(ctx)
			var rej *errRejected
			if errors.As(perr, &rej) || isDataError(perr) {
				log.Printf("[sync] %s event %s rejected: %v", ev.EventType, ev.ID, perr)
				effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
				continue
			}
			return nil, perr
		}
		if !local.skipLog {
			logEv := ev
			if local.logPayload != nil {
				logEv.Payload = local.logPayload
			}
			if lerr := appendSyncLog(ctx, sp, deviceID, logEv); lerr != nil {
				_ = sp.Rollback(ctx)
				if isDataError(lerr) {
					log.Printf("[sync] %s event %s rejected (log): %v", ev.EventType, ev.ID, lerr)
					effects.RejectedIDs = append(effects.RejectedIDs, ev.ID)
					continue
				}
				return nil, lerr
			}
		}
		if err := sp.Commit(ctx); err != nil {
			return nil, err
		}
		effects.AcceptedIDs = append(effects.AcceptedIDs, ev.ID)
		effects.Intakes = append(effects.Intakes, local.Intakes...)
		effects.ClosedShift = append(effects.ClosedShift, local.ClosedShift...)
		effects.LowStock = append(effects.LowStock, local.LowStock...)
		effects.InventoryAudits = append(effects.InventoryAudits, local.InventoryAudits...)
	}

	if err := tx.Commit(ctx); err != nil {
		return nil, err
	}
	return effects, nil
}

// appendSyncLog records an accepted event in the shop's pull log. Replays of an already logged event id are no-ops.
func appendSyncLog(ctx context.Context, tx pgx.Tx, deviceID string, ev models.OutboxEvent) error {
	payload := []byte(ev.Payload)
	if len(payload) == 0 {
		payload = []byte("null")
	}
	_, err := tx.Exec(ctx, `
		INSERT INTO sync_log (shop_id, device_id, event_id, event_type, entity_id, payload, created_at)
		VALUES ($1, $2, $3, $4, $5, $6::jsonb, $7)
		ON CONFLICT (shop_id, event_id) DO NOTHING
	`, ShopFrom(ctx), deviceID, ev.ID, ev.EventType, ev.EntityID, string(payload), ev.CreatedAt)
	return err
}

func (s *Store) processEvent(ctx context.Context, tx pgx.Tx, deviceID string, ev models.OutboxEvent, effects *SyncEffects) error {
	shop := ShopFrom(ctx)
	tag, err := tx.Exec(ctx, `
		INSERT INTO sync_events (id, device_id, event_type, entity_id, shop_id)
		VALUES ($1, $2, $3, $4, $5)
		ON CONFLICT (shop_id, id) DO NOTHING
	`, ev.ID, deviceID, ev.EventType, ev.EntityID, shop)
	if err != nil {
		return fmt.Errorf("insert sync_event %s: %w", ev.ID, err)
	}
	// Already processed previously: still accepted so the terminal marks it synced.
	if tag.RowsAffected() == 0 {
		effects.skipLog = true
		return nil
	}

	if handled, err := processProfileEvent(ctx, tx, shop, deviceID, ev, effects); handled {
		return err
	}

	switch ev.EventType {
	case "product_upsert":
		p, flags, err := parseProductUpsert(ev.Payload)
		if err != nil {
			return reject("malformed payload: %v", err)
		}
		// Deduplicate by barcode so Mobile and POS never create duplicate PostgreSQL rows for the same SKU
		if strings.TrimSpace(p.Barcode) != "" {
			var existingID string
			if err := tx.QueryRow(ctx, `
				SELECT id FROM products
				WHERE shop_id = $3 AND (id = $1 OR barcode = $2)
ORDER BY (id = $1) DESC, id
LIMIT 1
`, p.ID, strings.TrimSpace(p.Barcode), shop).Scan(&existingID); err == nil && existingID != "" {
				p.ID = existingID
			} else if err != nil && !errors.Is(err, pgx.ErrNoRows) {
				return err
			}
		}
		// SKU rule (sku.go): an SKU owned by another active product of the shop gets the first free suffix.
		skuRequested, skuChanged := "", false
		if skuNeedsCheck(flags, p.SKU, p.IsActive) {
			final, changed, err := resolveProductSKU(ctx, tx, shop, p.ID, p.SKU)
			if err != nil {
				return err
			}
			if changed {
				skuRequested, skuChanged = strings.TrimSpace(p.SKU), true
				p.SKU = final
			}
		}
		// Stock only moves through events (docs/SYNC_PROTOCOL.md "Stock rules"): stock_qty in the payload is
		// IGNORED (a new product starts at 0, an existing row keeps its stock). cost_price / is_active only
		// change when the payload really carries them.
		upTag, err := tx.Exec(ctx, `
			INSERT INTO products (
				id, name, barcode, pack_barcode, category, pack_qty, stock_qty,
				min_stock_qty, cost_price, sale_price, pack_sale_price,
				is_marked, is_active, created_at, updated_at, shop_id, sku, is_weighed, unit, track_stock, min_qty, max_qty
) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$18,$19,$20,$23,$25,$27,$28)
ON CONFLICT (shop_id, id) DO UPDATE SET
				name = EXCLUDED.name,
				barcode = EXCLUDED.barcode,
				pack_barcode = EXCLUDED.pack_barcode,
				category = EXCLUDED.category,
				pack_qty = EXCLUDED.pack_qty,
				min_stock_qty = EXCLUDED.min_stock_qty,
				cost_price = CASE WHEN $16 AND EXCLUDED.cost_price > 0 THEN EXCLUDED.cost_price ELSE products.cost_price END,
				sale_price = EXCLUDED.sale_price,
				pack_sale_price = EXCLUDED.pack_sale_price,
				is_marked = EXCLUDED.is_marked,
				is_active = CASE WHEN $17 THEN EXCLUDED.is_active ELSE products.is_active END,
				sku = CASE WHEN $21 THEN EXCLUDED.sku ELSE products.sku END,
				is_weighed = CASE WHEN $22 THEN EXCLUDED.is_weighed ELSE products.is_weighed END,
				unit = CASE WHEN $24 THEN EXCLUDED.unit ELSE products.unit END,
				track_stock = CASE WHEN $26 THEN EXCLUDED.track_stock ELSE products.track_stock END,
				min_qty = CASE WHEN $29 THEN EXCLUDED.min_qty ELSE products.min_qty END,
				max_qty = CASE WHEN $30 THEN EXCLUDED.max_qty ELSE products.max_qty END,
				updated_at = EXCLUDED.updated_at
			WHERE COALESCE(baribiz_safe_ts(EXCLUDED.updated_at), '-infinity'::timestamptz)
			   >= COALESCE(baribiz_safe_ts(products.updated_at), '-infinity'::timestamptz)
		`, p.ID, p.Name, p.Barcode, p.PackBarcode, p.Category, p.PackQty, int64(0),
			p.MinStockQty, p.CostPrice, p.SalePrice, p.PackSalePrice,
			p.IsMarked, p.IsActive, p.CreatedAt, p.UpdatedAt, flags.costSet, flags.activeSet, shop,
			p.SKU, p.IsWeighed, flags.skuSet, flags.weighedSet, p.Unit, flags.unitSet,
			p.TracksStock(), flags.trackSet,
			p.MinQty, p.MaxQty, flags.minQtySet, flags.maxQtySet)
		if err != nil {
			return err
		}
		// Stock effects parked while this product was unknown are applied now (whether or not the edit won).
		if err := applyPendingStockMoves(ctx, tx, shop, p.ID, p.Barcode); err != nil {
			return err
		}
		if upTag.RowsAffected() == 0 {
			// Last writer wins by updated_at (same rule as the kassas): a stale offline edit changes nothing and
			// is not relayed to the other kassas either.
			effects.skipLog = true
			return nil
		}
		// Tax codes (MXIK, package code, VAT %): only the fields the payload carries, invalid ones dropped.
		if err := applyProductTax(ctx, tx, shop, p.ID, p.Tax()); err != nil {
			return err
		}
		// The pull log must carry what every kassa requires (cost_price, is_active) even when the sender
		// (REST / web edit) left them out: the stored values fill the gap.
		if !flags.costSet || !flags.activeSet {
			var storedCost int64
			var storedActive bool
			qerr := tx.QueryRow(ctx, `SELECT cost_price, is_active FROM products WHERE shop_id = $1 AND id = $2`, shop, p.ID).Scan(&storedCost, &storedActive)
			if qerr != nil && !errors.Is(qerr, pgx.ErrNoRows) {
				return qerr
			}
			if qerr == nil {
				if filled, ok := fillProductWireFields(ev.Payload, storedCost, storedActive, !flags.costSet, !flags.activeSet); ok {
					effects.logPayload = filled
				}
			}
		}
		if skuChanged {
			base := effects.logPayload
			if len(base) == 0 {
				base = ev.Payload
			}
			if out, ok := withSKUConflict(base, p.SKU, skuRequested); ok {
				effects.logPayload = out
			}
		}
		return nil

	case "sale":
		var sale models.SaleRecord
		if err := json.Unmarshal(ev.Payload, &sale); err != nil {
			return reject("malformed payload: %v", err)
		}
		if strings.TrimSpace(sale.ID) == "" {
			return reject("sale without id")
		}
		if sale.Cafe != nil {
			if err := sale.Cafe.Normalize(sale.ID, sale.CreatedAt); err != nil {
				return reject("%v", err)
			}
		}
		sale.NormalizeRefundLink()
		sale.NormalizeClothing()
		saleCash, saleCard, saleDebt := sale.Split()
		saleTag, err := tx.Exec(ctx, `
			INSERT INTO sales (
				id, device_id, receipt_number, shift_id, cashier_name, payment_method,
				customer_name, subtotal_uzs, discount_uzs, total_uzs, paid_uzs,
				change_uzs, total_cost_uzs, net_profit_uzs, is_refund, created_at, shop_id, kassa_no,
				cash_uzs, card_uzs, debt_uzs, refund_of_sale_id, exchange_id, price_list_id, price_list_name
) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,
	COALESCE(NULLIF($18::int, 0), (SELECT kassa_no FROM devices WHERE shop_id = $17 AND device_id = $2), 0),
	$19, $20, $21, $22, $23, $24, $25)
ON CONFLICT (shop_id, id) DO NOTHING
		`, sale.ID, deviceID, sale.ReceiptNumber, sale.ShiftID, sale.CashierName,
			sale.PaymentMethod, sale.CustomerName, sale.SubtotalUZS, sale.DiscountUZS,
			sale.TotalUZS, sale.PaidUZS, sale.ChangeUZS, sale.TotalCostUZS,
			sale.NetProfitUZS, sale.IsRefund, sale.CreatedAt, shop, sale.KassaNo,
			saleCash, saleCard, saleDebt, sale.RefundOfSaleID, sale.ExchangeID, clipText(sale.PriceListID, 64), clipText(sale.PriceListName, 80))
		if err != nil {
			return err
		}
		// The same sale replayed under a NEW event id must not touch stock a second time.
		if saleTag.RowsAffected() != 1 {
			effects.skipLog = true
			return nil
		}
		if sale.Cafe != nil {
			if err := insertCafeOrder(ctx, tx, shop, sale.Cafe); err != nil {
				return err
			}
		}

		// Read once per sale: a cafe_features event earlier in this push is already applied.
		stockless, err := stocklessEnabled(ctx, tx, shop)
		if err != nil {
			return err
		}
		for _, item := range sale.Items {
			if _, err = tx.Exec(ctx, `
				INSERT INTO sale_items (
					id, sale_id, product_id, product_name, barcode, sold_as_pack,
					pack_qty, input_qty, base_qty, unit_price, unit_cost,
					line_total, line_profit, marking_code, shop_id,
					variant_id, variant_label, discount_uzs, discount_name
) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19)
ON CONFLICT (shop_id, id) DO NOTHING
			`, item.ID, sale.ID, item.ProductID, item.ProductName, item.Barcode,
				item.SoldAsPack, item.PackQty, item.InputQty, item.BaseQty,
				item.UnitPrice, item.UnitCost, item.LineTotal, item.LineProfit, item.MarkingCode, shop,
				item.VariantID, item.VariantLabel, item.DiscountUZS, item.DiscountName); err != nil {
				return err
			}

			// A refund only reverses the lines it carries (an exchange may return part of a receipt).
			delta := -item.BaseQty
			if sale.IsRefund {
				delta = item.BaseQty
			}
			pid, err := resolveProductID(ctx, tx, item.ProductID, item.Barcode)
			if err != nil {
				return err
			}
			if pid == "" {
				if err := recordPendingStockMove(ctx, tx, shop, item.ProductID, item.Barcode, delta, "sale", ev.ID); err != nil {
					return err
				}
				// The variant (if this server knows it) still moves: the product's share is parked above.
				if err := moveVariantStock(ctx, tx, shop, item.VariantID, delta); err != nil {
					return err
				}
				continue
			}
			var updated models.Product
			err = tx.QueryRow(ctx, `
					UPDATE products SET stock_qty = stock_qty + $1
					WHERE shop_id = $3 AND id = $2 AND (track_stock OR NOT $4::boolean)
					RETURNING id, name, barcode, pack_qty, stock_qty, min_stock_qty, is_weighed
				`, delta, pid, shop, stockless).Scan(
				&updated.ID, &updated.Name, &updated.Barcode,
				&updated.PackQty, &updated.StockQty, &updated.MinStockQty, &updated.IsWeighed,
			)
			if err != nil && !errors.Is(err, pgx.ErrNoRows) {
				return fmt.Errorf("sale stock update %s: %w", ev.ID, err)
			}
			if err == nil && updated.StockQty <= updated.MinStockQty {
				effects.LowStock = append(effects.LowStock, updated)
			}
			// The variant moves with its product (ErrNoRows = a stockless dish: nothing moves).
			if err == nil {
				if verr := moveVariantStock(ctx, tx, shop, item.VariantID, delta); verr != nil {
					return verr
				}
			}
		}

	case "stock_intake":
		var rec models.StockIntakeRecord
		if err := json.Unmarshal(ev.Payload, &rec); err != nil {
			return reject("malformed payload: %v", err)
		}
		if strings.TrimSpace(rec.ID) == "" {
			return reject("intake without id")
		}
		rec.NormalizeVariant()
		intakeTag, err := tx.Exec(ctx, `
			INSERT INTO stock_intakes (
				id, device_id, supplier_id, supplier_name, product_id, product_name,
				packs_qty, units_qty, pack_qty, total_base_qty, unit_cost,
				pack_cost, total_cost, paid_uzs, debt_uzs, notes, created_by, created_at, shop_id, expiry_date, variant_id
) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,NULLIF($20, ''),$21)
ON CONFLICT (shop_id, id) DO NOTHING
		`, rec.ID, deviceID, rec.SupplierID, rec.SupplierName, rec.ProductID, rec.ProductName,
			rec.PacksQty, rec.UnitsQty, rec.PackQty, rec.TotalBaseQty, rec.UnitCost,
			rec.PackCost, rec.TotalCost, rec.PaidUZS, rec.DebtUZS, rec.Notes, rec.CreatedBy, rec.CreatedAt, shop,
			strings.TrimSpace(rec.ExpiryDate), rec.VariantID)
		if err != nil {
			return err
		}
		if intakeTag.RowsAffected() != 1 {
			effects.skipLog = true
			return nil
		}
		pid, err := resolveProductID(ctx, tx, rec.ProductID, rec.Barcode)
		if err != nil {
			return err
		}
		if pid != "" {
			if _, err = tx.Exec(ctx, `
				UPDATE products
				SET stock_qty = stock_qty + $1,
					    cost_price = CASE WHEN $2 > 0 THEN $2 ELSE cost_price END
					WHERE shop_id = $4 AND id = $3
				`, rec.TotalBaseQty, rec.UnitCost, pid, shop); err != nil {
				return fmt.Errorf("intake stock update %s: %w", ev.ID, err)
			}
			if err = tx.QueryRow(ctx, `SELECT is_weighed FROM products WHERE shop_id = $1 AND id = $2`, shop, pid).Scan(&rec.IsWeighed); err != nil {
				return fmt.Errorf("intake weighed lookup %s: %w", ev.ID, err)
			}
		} else if err := recordPendingStockMove(ctx, tx, shop, rec.ProductID, rec.Barcode, rec.TotalBaseQty, "stock_intake", ev.ID); err != nil {
			return err
		}
		// A delivery of one variant also fills that variant (an unknown variant id changes nothing).
		if err := moveVariantStock(ctx, tx, shop, rec.VariantID, rec.TotalBaseQty); err != nil {
			return err
		}
		if err := projectIntakeLedger(ctx, tx, shop, deviceID, ev.Payload); err != nil {
			return err
		}
		effects.Intakes = append(effects.Intakes, rec)

	case "shift_open", "shift_close":
		var sh models.Shift
		if err := json.Unmarshal(ev.Payload, &sh); err != nil {
			return reject("malformed payload: %v", err)
		}
		if strings.TrimSpace(sh.ID) == "" {
			return reject("shift without id")
		}
		closing := ev.EventType == "shift_close"
		if !closing {
			// An open shift is open whatever the payload says; it can never reopen a stored closed row.
			sh.Status = "open"
			sh.ClosedAt = nil
		}
		n, err := writeShift(ctx, tx, shop, deviceID, sh, closing)
		if err != nil {
			return err
		}
		if n == 1 {
			if closing {
				effects.ClosedShift = append(effects.ClosedShift, sh)
				if err := applyPendingHandover(ctx, tx, shop, sh.ID); err != nil {
					return err
				}
			}
		} else {
			effects.skipLog = true
		}

	case "staff_upsert":
		var st models.StaffRecord
		if err := json.Unmarshal(ev.Payload, &st); err != nil {
			return reject("malformed payload: %v", err)
		}
		if strings.TrimSpace(st.ID) == "" {
			return reject("staff without id")
		}
		// Last writer wins by updated_at. The event is always logged: the kassas apply the same rule themselves.
		if _, err := tx.Exec(ctx, `
			INSERT INTO staff (shop_id, id, full_name, role, pin_hash, active, updated_at, phone, max_discount_pct)
			VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)
			ON CONFLICT (shop_id, id) DO UPDATE SET
				full_name = EXCLUDED.full_name, role = EXCLUDED.role, pin_hash = EXCLUDED.pin_hash,
				active = EXCLUDED.active, updated_at = EXCLUDED.updated_at,
				phone = EXCLUDED.phone, max_discount_pct = EXCLUDED.max_discount_pct
			WHERE COALESCE(baribiz_safe_ts(EXCLUDED.updated_at), '-infinity'::timestamptz)
			   >= COALESCE(baribiz_safe_ts(staff.updated_at), '-infinity'::timestamptz)
		`, shop, st.ID, st.FullName, st.Role, st.PinHash, st.Active, st.UpdatedAt, st.Phone, ClampDiscountPct(st.MaxDiscountPct)); err != nil {
			return err
		}

	case "cash_op":
		var op models.CashOp
		if err := json.Unmarshal(ev.Payload, &op); err != nil {
			return reject("malformed payload: %v", err)
		}
		if strings.TrimSpace(op.ID) == "" || strings.TrimSpace(op.ShiftID) == "" {
			return reject("cash op without id or shift_id")
		}
		switch op.Kind {
		case "out", "in", "transfer_out", "transfer_in":
		default:
			return reject("cash op with unknown kind %q", op.Kind)
		}
		if op.AmountUZS < 0 {
			return reject("cash op with negative amount")
		}
		opTag, err := tx.Exec(ctx, `
			INSERT INTO cash_ops (shop_id, id, shift_id, kind, amount_uzs, reason, note, counterpart_shift_id, created_by, created_at)
			VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
			ON CONFLICT (shop_id, id) DO NOTHING
		`, shop, op.ID, op.ShiftID, op.Kind, op.AmountUZS, op.Reason, op.Note, op.CounterpartShiftID, op.CreatedBy, op.CreatedAt)
		if err != nil {
			return err
		}
		if opTag.RowsAffected() != 1 {
			effects.skipLog = true
		}

	case "handover_accept":
		var h models.HandoverAccept
		if err := json.Unmarshal(ev.Payload, &h); err != nil {
			return reject("malformed payload: %v", err)
		}
		if strings.TrimSpace(h.ShiftID) == "" {
			h.ShiftID = ev.EntityID
		}
		if strings.TrimSpace(h.ShiftID) == "" {
			return reject("handover without shift_id")
		}
		if h.ReceivedCash < 0 {
			return reject("handover with negative cash")
		}
		applied, known, err := acceptHandover(ctx, tx, shop, h)
		if err != nil {
			return err
		}
		if !applied && !known {
			// The accept overtook the shift_close (different devices, offline): keep it, shift_close applies it.
			if err := stashHandover(ctx, tx, shop, h); err != nil {
				return err
			}
		}
		// A shift the server does not know yet is still relayed; a known shift that is not closed+pending
		// (already accepted, still open) ignores the event.
		if !applied && known {
			effects.skipLog = true
		}

	case "writeoff":
		var w models.WriteoffRecord
		if err := json.Unmarshal(ev.Payload, &w); err != nil {
			return reject("malformed payload: %v", err)
		}
		if strings.TrimSpace(w.ID) == "" {
			return reject("writeoff without id")
		}
		woTag, err := tx.Exec(ctx, `
			INSERT INTO stock_writeoffs (
				id, device_id, product_id, product_name, qty_base,
				unit_cost, total_loss, reason, created_by, created_at, shop_id
) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)
ON CONFLICT (shop_id, id) DO NOTHING
		`, w.ID, deviceID, w.ProductID, w.ProductName, w.QtyBase,
			w.UnitCost, w.TotalLoss, w.Reason, w.CreatedBy, w.CreatedAt, shop)
		if err != nil {
			return err
		}
		if woTag.RowsAffected() != 1 {
			effects.skipLog = true
			return nil
		}
		pid, err := resolveProductID(ctx, tx, w.ProductID, w.Barcode)
		if err != nil {
			return err
		}
		if pid != "" {
			if _, err = tx.Exec(ctx, `
				UPDATE products SET stock_qty = stock_qty - $1
				WHERE shop_id = $3 AND id = $2
			`, w.QtyBase, pid, shop); err != nil {
				return fmt.Errorf("writeoff stock update %s: %w", ev.ID, err)
			}
		} else if err := recordPendingStockMove(ctx, tx, shop, w.ProductID, w.Barcode, -w.QtyBase, "writeoff", ev.ID); err != nil {
			return err
		}

	case "inventory_audit":
		var audit models.InventoryAuditRecord
		if err := json.Unmarshal(ev.Payload, &audit); err != nil {
			return reject("malformed payload: %v", err)
		}
		if strings.TrimSpace(audit.ID) == "" {
			return reject("audit without id")
		}
		auditTag, err := tx.Exec(ctx, `
			INSERT INTO inventory_audits (
				id, device_id, title, auditor_name, total_products,
				counted_products, discrepancy_count, total_diff_value_uzs, notes, created_at, shop_id
) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)
ON CONFLICT (shop_id, id) DO NOTHING
		`, audit.ID, deviceID, audit.Title, audit.AuditorName, audit.TotalProducts,
			audit.CountedProducts, audit.DiscrepancyCount, audit.TotalDiffValueUZS, audit.Notes, audit.CreatedAt, shop)
		if err != nil {
			return err
		}
		if auditTag.RowsAffected() != 1 {
			effects.skipLog = true
			return nil
		}
		for i, item := range audit.Items {
			itemID := fmt.Sprintf("%s-%d", audit.ID, i)
			if _, err = tx.Exec(ctx, `
				INSERT INTO inventory_audit_items (
					id, audit_id, product_id, product_name, barcode, pack_qty,
					expected_qty, counted_qty, diff_qty, unit_cost, diff_value_uzs, shop_id
) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)
ON CONFLICT (shop_id, id) DO NOTHING
			`, itemID, audit.ID, item.ProductID, item.ProductName, item.Barcode, item.PackQty,
				item.ExpectedQty, item.CountedQty, item.DiffQty, item.UnitCost, item.DiffValueUZS, shop); err != nil {
				return err
			}
			// Apply the stocktake as a DELTA (counted - expected at count time) so sales or intakes that
			// happened while the count was in progress are never overwritten.
			pid, err := resolveProductID(ctx, tx, item.ProductID, item.Barcode)
			if err != nil {
				return err
			}
			if pid != "" {
				if _, err = tx.Exec(ctx, `
					UPDATE products SET stock_qty = stock_qty + $1
					WHERE shop_id = $3 AND id = $2
				`, item.CountedQty-item.ExpectedQty, pid, shop); err != nil {
					return fmt.Errorf("audit stock update %s: %w", ev.ID, err)
				}
				if err = tx.QueryRow(ctx, `SELECT is_weighed FROM products WHERE shop_id = $1 AND id = $2`, shop, pid).Scan(&audit.Items[i].IsWeighed); err != nil {
					return fmt.Errorf("audit weighed lookup %s: %w", ev.ID, err)
				}
			} else if err := recordPendingStockMove(ctx, tx, shop, item.ProductID, item.Barcode, item.CountedQty-item.ExpectedQty, "inventory_audit", ev.ID); err != nil {
				return err
			}
		}
		effects.InventoryAudits = append(effects.InventoryAudits, audit)

	case "stock_adjust":
		adj, err := parseStockAdjust(ev)
		if err != nil {
			return reject("%v", err)
		}
		pid, err := resolveProductID(ctx, tx, adj.ProductID, adj.Barcode)
		if err != nil {
			return err
		}
		if pid != "" {
			if err = tx.QueryRow(ctx, `SELECT name FROM products WHERE shop_id = $1 AND id = $2`, shop, pid).Scan(&adj.ProductName); err != nil {
				return fmt.Errorf("adjust product lookup %s: %w", ev.ID, err)
			}
			adj.ProductID = pid
		} else {
			log.Printf("[sync] stock_adjust %s: product %q / barcode %q unknown to the server, movement recorded without stock change", ev.ID, adj.ProductID, adj.Barcode)
		}
		adjTag, err := tx.Exec(ctx, `
			INSERT INTO stock_adjustments (shop_id, id, device_id, product_id, product_name, barcode, delta_base, reason, created_by, created_at)
			VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
			ON CONFLICT (shop_id, id) DO NOTHING
		`, shop, adj.ID, deviceID, adj.ProductID, adj.ProductName, adj.Barcode, adj.DeltaBase, adj.Reason, adj.CreatedBy, adj.CreatedAt)
		if err != nil {
			return err
		}
		if adjTag.RowsAffected() != 1 {
			effects.skipLog = true
			return nil
		}
		if pid != "" {
			// No clamp (stock may go negative) and no updated_at bump: that timestamp is for master data.
			var updated models.Product
			if err = tx.QueryRow(ctx, `
				UPDATE products SET stock_qty = stock_qty + $1
				WHERE shop_id = $3 AND id = $2
				RETURNING id, name, barcode, pack_qty, stock_qty, min_stock_qty, is_weighed
			`, adj.DeltaBase, pid, shop).Scan(&updated.ID, &updated.Name, &updated.Barcode,
				&updated.PackQty, &updated.StockQty, &updated.MinStockQty, &updated.IsWeighed); err != nil {
				return fmt.Errorf("adjust stock update %s: %w", ev.ID, err)
			}
			if adj.DeltaBase < 0 && updated.StockQty <= updated.MinStockQty {
				effects.LowStock = append(effects.LowStock, updated)
			}
		}

	case "customer_debt_tx", "supplier_tx":
		// Lenient on purpose (these events were always accepted): a payload the projection cannot use is
		// still kept verbatim in sync_log and pulled by other kassas, it just does not reach the structured
		// tables. Valid lines from the desktop / mobile never take this path.
		kind := kindCustomer
		if ev.EventType == "supplier_tx" {
			kind = kindSupplier
		}
		var lp ledgerPayload
		if err := json.Unmarshal(ev.Payload, &lp); err != nil {
			log.Printf("[sync] %s event %s not projected (malformed payload): %v", ev.EventType, ev.ID, err)
			return nil
		}
		applied, err := projectLedger(ctx, tx, shop, deviceID, kind, lp)
		var rej *errRejected
		if errors.As(err, &rej) {
			log.Printf("[sync] %s event %s not projected: %v", ev.EventType, ev.ID, err)
			return nil
		}
		if err != nil {
			return err
		}
		if !applied {
			effects.skipLog = true // same ledger line replayed under a new event id
		}

	case "cafe_features":
		// The kassa's feature profile (business_type + module switches): last writer wins by the profile's
		// updated_at (unstamped = older client, always applies). A stale profile changes nothing and is not
		// relayed, so the kassas converge on the newest one.
		features, err := models.ValidateShopFeatures(ev.Payload)
		if err != nil {
			return reject("malformed payload: %v", err)
		}
		won, err := putShopFeatures(ctx, tx, shop, features, ev.CreatedAt)
		if err != nil {
			return err
		}
		if !won {
			effects.skipLog = true
		}

	case "business_modules":
		// Business type + module overrides (models/modules.go): last writer wins by updated_at, like cafe_features.
		// A stale profile changes nothing and is not relayed.
		bm, err := models.ParseBusinessModules(ev.Payload, false)
		if err != nil {
			return reject("malformed payload: %v", err)
		}
		won, err := putShopModules(ctx, tx, shop, bm, deviceID, ev.CreatedAt)
		if err != nil {
			return err
		}
		if !won {
			effects.skipLog = true
		}

	case "product_variant_upsert":
		// Size / colour variant (clothing module "variants"): last writer wins by updated_at like product_upsert,
		// stock_qty in the payload is ignored. A barcode taken by another variant is dropped (stored and relayed
		// as ""), the rest of the edit still applies.
		v, err := models.ParseProductVariant(ev.Payload)
		if err != nil {
			return reject("malformed payload: %v", err)
		}
		won, conflict, err := putProductVariant(ctx, tx, shop, v)
		if err != nil {
			return err
		}
		if !won {
			effects.skipLog = true
			return nil
		}
		if conflict {
			if out, ok := withVariantBarcodeConflict(ev.Payload, v.Barcode); ok {
				effects.logPayload = out
			}
		}

	case "discount_rule_upsert":
		// Seasonal discount rule (clothing module "seasonal_discounts"): last writer wins by updated_at; deleting
		// a rule is is_active = false. Invalid rules are rejected.
		r, err := models.ParseDiscountRule(ev.Payload)
		if err != nil {
			return reject("malformed payload: %v", err)
		}
		won, err := putDiscountRule(ctx, tx, shop, r)
		if err != nil {
			return err
		}
		if !won {
			effects.skipLog = true
		}

	case "price_list_upsert", "product_price_upsert", "customer_price_list":
		// Wholesale price lists (models/pricelist.go, migration 039): last writer wins per row by updated_at. A stale
		// row changes nothing and is not relayed.
		won, err := applyWholesaleEvent(ctx, tx, shop, deviceID, ev)
		if err != nil {
			return err
		}
		if !won {
			effects.skipLog = true
		}

	case "cafe_config":
		// Menu tiles, modifier groups, dish links, recipes, tables: last writer wins per (shop, kind, key) by
		// updated_at. A stale entity changes nothing and is not relayed (same rule as product master data).
		cfg, err := models.ParseCafeConfig(ev.Payload)
		if err != nil {
			return reject("malformed payload: %v", err)
		}
		if taken, err := qrMenuTokenTaken(ctx, tx, shop, cfg); err != nil {
			return err
		} else if taken {
			return reject("qr_menu token already used by another shop")
		}
		put := putCafeConfig
		if cfg.Kind == models.CafeConfigQRMenu {
			put = putQRMenuConfig // the token rotated last wins (two kassas)
		}
		won, err := put(ctx, tx, shop, cfg)
		if err != nil {
			return err
		}
		if !won {
			effects.skipLog = true
		}

	case "loyalty_entry":
		// Cafe loyalty ledger line (append-only). Idempotent by id and by (sale, kind, phone); a replay changes
		// nothing and is not relayed again.
		le, err := models.ParseLoyaltyEntry(ev.Payload)
		if err != nil {
			return reject("malformed payload: %v", err)
		}
		inserted, err := insertLoyaltyEntry(ctx, tx, shop, deviceID, le)
		if err != nil {
			return err
		}
		if !inserted {
			effects.skipLog = true
		}

	case "cafe_prep_time":
		// Kitchen preparation time of one kitchen-screen ticket (the newest ready_at per ticket wins). Only the
		// owner's reports read it: never relayed to the other devices.
		pt, err := models.ParseCafePrepTime(ev.Payload)
		if err != nil {
			return reject("malformed payload: %v", err)
		}
		if err := putCafePrepTime(ctx, tx, shop, deviceID, pt); err != nil {
			return err
		}
		effects.skipLog = true

	case "cafe_kitchen_status":
		// The kitchen ticket result of a cafe order (printed after its sale was queued; reprints send it again).
		// Last writer wins per order by updated_at. An order this server does not have (its sale was rejected, or
		// lives in another shop) changes nothing; the event is still accepted so the kassa stops resending it.
		ks, err := models.ParseCafeKitchenStatus(ev.Payload)
		if err != nil {
			return reject("malformed payload: %v", err)
		}
		won, err := setCafeKitchenStatus(ctx, tx, shop, ks)
		if err != nil {
			return err
		}
		if !won {
			effects.skipLog = true
		}

	case "cafe_delivery_status":
		// A delivery order's courier / delivered / cancelled status (spec 2026-12-27-cafe-delivery.md). Merge rule
		// models.DeliveryStatusWins per order. An order this server does not have, or a losing status, changes nothing
		// and is not relayed; the event is still accepted so the kassa stops resending it.
		ds, err := models.ParseCafeDeliveryStatus(ev.Payload)
		if err != nil {
			return reject("malformed payload: %v", err)
		}
		won, err := setCafeDeliveryStatus(ctx, tx, shop, ds)
		if err != nil {
			return err
		}
		if !won {
			effects.skipLog = true
		}

	case "cart_removal":
		cr, err := parseCartRemoval(ev)
		if err != nil {
			return reject("%v", err)
		}
		crTag, err := tx.Exec(ctx, `
			INSERT INTO cart_removals (shop_id, id, device_id, shift_id, staff_id, cashier_name, product_id, product_name, qty_base, unit, amount, action, created_at)
			VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)
			ON CONFLICT (shop_id, id) DO NOTHING
		`, shop, cr.ID, deviceID, cr.ShiftID, cr.StaffID, cr.CashierName, cr.ProductID, cr.ProductName, cr.QtyBase, cr.Unit, cr.Amount, cr.Action, cr.CreatedAt)
		if err != nil {
			return err
		}
		if crTag.RowsAffected() != 1 {
			effects.skipLog = true // same removal replayed under a new event id
		}

	default:
		// Forward compatibility: a newer kassa / phone may emit event types this server does not know. They are
		// accepted and kept verbatim in sync_log (relayed to the other devices) without any projection, so
		// nothing is lost and the sender never retries them forever. Only an empty or absurd type is refused.
		if t := strings.TrimSpace(ev.EventType); t == "" || len(t) > 64 {
			return reject("bad event type %q", ev.EventType)
		}
		log.Printf("[sync] unknown event type %q (event %s): stored in sync_log without projection", ev.EventType, ev.ID)
	}
	return nil
}

// GetTodaySummary uses index-friendly range scan on created_at aligned to Asia/Tashkent (UTC+5).
func (s *Store) GetTodaySummary(ctx context.Context) (models.TodaySummary, error) {
	if err := requireShop(ctx); err != nil {
		return models.TodaySummary{}, err
	}
	startISO, endISO := todayRangeISO()
	var out models.TodaySummary
	err := s.pool.QueryRow(ctx, `
		SELECT
			COALESCE(SUM(total_uzs), 0),
			COALESCE(SUM(net_profit_uzs), 0),
			COALESCE(SUM(cash_uzs), 0),
			COALESCE(SUM(card_uzs), 0),
			COALESCE(SUM(debt_uzs), 0),
			COUNT(*)
		FROM sales
		WHERE shop_id = $3 AND created_ts >= $1::timestamptz AND created_ts < $2::timestamptz
`, startISO, endISO, ShopFrom(ctx)).Scan(
		&out.RevenueUZS, &out.ProfitUZS, &out.CashUZS, &out.CardUZS, &out.DebtUZS, &out.SalesCount,
	)
	return out, err
}

func (s *Store) SearchStock(ctx context.Context, query string) ([]models.Product, error) {
	return s.ListProducts(ctx, query, 20)
}

func (s *Store) ListProducts(ctx context.Context, query string, limit int) ([]models.Product, error) {
	return s.ListProductsPage(ctx, query, limit, "", "")
}

// ListProductsPage is ListProducts with keyset paging: ordered by (name, id), only rows strictly after
// (afterName, afterID) when afterID is not empty (the cursor of the previous page's last row).
func (s *Store) ListProductsPage(ctx context.Context, query string, limit int, afterName, afterID string) ([]models.Product, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	if limit <= 0 {
		limit = 500
	}
	if limit > 2000 {
		limit = 2000
	}
	q := "%" + strings.TrimSpace(query) + "%"
	rows, err := s.pool.Query(ctx, `
		SELECT id, name, barcode, pack_barcode, category, pack_qty, stock_qty,
		       min_stock_qty, cost_price, sale_price, pack_sale_price,
		       is_marked, is_active, created_at, updated_at, sku, is_weighed, unit, track_stock, min_qty, max_qty,
		       COALESCE((SELECT i.expiry_date FROM stock_intakes i
		                 WHERE i.shop_id = products.shop_id AND i.product_id = products.id
		                   AND i.expiry_date IS NOT NULL AND i.expiry_date <> ''
		                 ORDER BY i.created_at DESC, i.id DESC LIMIT 1), '')
		FROM products
		WHERE shop_id = $3 AND is_active = TRUE
AND (name ILIKE $1 OR barcode ILIKE $1 OR COALESCE(pack_barcode, '') ILIKE $1 OR sku ILIKE $1)
AND ($4::text = '' OR (name, id) > ($5::text, $4::text))
ORDER BY name ASC, id ASC
LIMIT $2
`, q, limit, ShopFrom(ctx), afterID, afterName)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	list := make([]models.Product, 0, 32)
	now := time.Now()
	for rows.Next() {
		var p models.Product
		var expiry string
		var track bool
		if err := rows.Scan(
			&p.ID, &p.Name, &p.Barcode, &p.PackBarcode, &p.Category,
			&p.PackQty, &p.StockQty, &p.MinStockQty, &p.CostPrice,
			&p.SalePrice, &p.PackSalePrice, &p.IsMarked, &p.IsActive,
			&p.CreatedAt, &p.UpdatedAt, &p.SKU, &p.IsWeighed, &p.Unit, &track, &p.MinQty, &p.MaxQty, &expiry,
		); err != nil {
			return nil, err
		}
		p.TrackStock = &track
		p.Unit = models.NormalizeUnit(p.Unit, p.IsWeighed)
		setProductExpiry(&p, expiry, now)
		list = append(list, p)
	}
	return list, rows.Err()
}

// GetLowStockProducts lists active products at or below their minimum. Stockless dishes (track_stock = false in a
// shop whose profile sells without stock) are never low; in a shop every product counts.
func (s *Store) GetLowStockProducts(ctx context.Context) ([]models.Product, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	shop := ShopFrom(ctx)
	stockless, err := stocklessEnabled(ctx, s.pool, shop)
	if err != nil {
		return nil, err
	}
	rows, err := s.pool.Query(ctx, `
		SELECT id, name, barcode, pack_qty, stock_qty, min_stock_qty, cost_price, sale_price, is_weighed
		FROM products
		WHERE shop_id = $1 AND is_active = TRUE AND (track_stock OR NOT $2::boolean) AND stock_qty <= min_stock_qty
ORDER BY stock_qty ASC
LIMIT 25
`, shop, stockless)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	list := make([]models.Product, 0, 25)
	for rows.Next() {
		var p models.Product
		if err := rows.Scan(&p.ID, &p.Name, &p.Barcode, &p.PackQty, &p.StockQty, &p.MinStockQty, &p.CostPrice, &p.SalePrice, &p.IsWeighed); err != nil {
			return nil, err
		}
		p.Unit = models.NormalizeUnit("", p.IsWeighed)
		list = append(list, p)
	}
	return list, rows.Err()
}

// GetDebtSummary reports what is still owed: the positive running balances of the supplier / customer ledgers,
// which already net out repayments (projected from supplier_tx / customer_debt_tx, see projectLedger).
func (s *Store) GetDebtSummary(ctx context.Context) (models.DebtSummary, error) {
	if err := requireShop(ctx); err != nil {
		return models.DebtSummary{}, err
	}
	var out models.DebtSummary
	err := s.pool.QueryRow(ctx, `
		SELECT
				(SELECT COALESCE(SUM(balance_uzs), 0)::bigint FROM suppliers WHERE shop_id = $1 AND balance_uzs > 0),
				(SELECT COALESCE(SUM(balance_uzs), 0)::bigint FROM customers WHERE shop_id = $1 AND balance_uzs > 0)
`, ShopFrom(ctx)).Scan(&out.SupplierDebtUZS, &out.CustomerDebtUZS)
	return out, err
}

func (s *Store) GetServerStats(ctx context.Context) (models.ServerStats, error) {
	if err := requireShop(ctx); err != nil {
		return models.ServerStats{}, err
	}
	var st models.ServerStats
	st.Engine = "postgresql"
	err := s.pool.QueryRow(ctx, `
		SELECT
			(SELECT COUNT(*) FROM products WHERE shop_id = $1 AND is_active = TRUE),
(SELECT COUNT(*) FROM sales WHERE shop_id = $1),
(SELECT COUNT(*) FROM sync_events WHERE shop_id = $1)
`, ShopFrom(ctx)).Scan(&st.ProductsCount, &st.SalesCount, &st.SyncedEventsCount)
	return st, err
}

func (s *Store) ListMovements(ctx context.Context, limit int) ([]models.WarehouseMovement, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	if limit <= 0 {
		limit = 50
	}
	if limit > 200 {
		limit = 200
	}
	rows, err := s.pool.Query(ctx, `
		SELECT m.id, m.kind, m.product_id, m.product_name, m.barcode, m.qty_delta, m.total_uzs, m.note, m.actor, m.created_at,
		       COALESCE(p.is_weighed, FALSE)
		FROM (
			(SELECT 'in-' || id AS id, 'kirim' AS kind, product_id, product_name, '' AS barcode,
			       total_base_qty AS qty_delta, total_cost AS total_uzs,
			       COALESCE(supplier_name, '') AS note, COALESCE(created_by, '') AS actor, created_at, created_ts
			FROM stock_intakes WHERE shop_id = $2 ORDER BY created_ts DESC NULLS LAST LIMIT $1)
			UNION ALL
			(SELECT 'wo-' || id AS id, 'spisaniye' AS kind, product_id, product_name, '' AS barcode,
			       -qty_base AS qty_delta, -total_loss AS total_uzs,
			       COALESCE(reason, '') AS note, COALESCE(created_by, '') AS actor, created_at, created_ts
			FROM stock_writeoffs WHERE shop_id = $2 ORDER BY created_ts DESC NULLS LAST LIMIT $1)
			UNION ALL
			(SELECT 'au-' || id AS id, 'inventar' AS kind, id AS product_id, title AS product_name, '' AS barcode,
			       counted_products AS qty_delta, total_diff_value_uzs AS total_uzs,
			       COALESCE(notes, '') AS note, COALESCE(auditor_name, '') AS actor, created_at, created_ts
			FROM inventory_audits WHERE shop_id = $2 ORDER BY created_ts DESC NULLS LAST LIMIT $1)
			UNION ALL
			(SELECT 'ad-' || id AS id, 'tuzatish' AS kind, product_id, product_name, barcode,
			       delta_base AS qty_delta, 0 AS total_uzs,
			       COALESCE(reason, '') AS note, COALESCE(created_by, '') AS actor, created_at, created_ts
			FROM stock_adjustments WHERE shop_id = $2 ORDER BY created_ts DESC NULLS LAST LIMIT $1)
		) m
		LEFT JOIN products p ON p.shop_id = $2 AND p.id = m.product_id AND m.kind <> 'inventar'
		ORDER BY m.created_ts DESC NULLS LAST
		LIMIT $1
	`, limit, ShopFrom(ctx))
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	out := make([]models.WarehouseMovement, 0, limit)
	for rows.Next() {
		var m models.WarehouseMovement
		if err := rows.Scan(
			&m.ID, &m.Kind, &m.ProductID, &m.ProductName, &m.Barcode,
			&m.QtyDelta, &m.TotalUZS, &m.Note, &m.Actor, &m.CreatedAt, &m.IsWeighed,
		); err != nil {
			return nil, err
		}
		out = append(out, m)
	}
	return out, rows.Err()
}

func (s *Store) SaveCrashReport(ctx context.Context, report models.CrashReport) (bool, error) {
	if err := requireShop(ctx); err != nil {
		return false, err
	}
	tag, err := s.pool.Exec(ctx, `
		INSERT INTO crash_reports (
			id, device_id, store_name, app_version, os_info, level,
			title, message, stack_trace, context, occurred_at, shop_id
) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)
ON CONFLICT (shop_id, id) DO NOTHING
	`, report.ID, report.DeviceID, report.StoreName, report.AppVersion, report.OSInfo,
		report.Level, report.Title, report.Message, report.StackTrace, report.Context, report.OccurredAt, ShopFrom(ctx))
	if err != nil {
		return false, err
	}
	return tag.RowsAffected() > 0, nil
}

func (s *Store) ListCrashReports(ctx context.Context, limit int) ([]models.CrashReport, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	if limit <= 0 {
		limit = 50
	}
	if limit > 200 {
		limit = 200
	}
	rows, err := s.pool.Query(ctx, `
		SELECT id, device_id, store_name, app_version, os_info, level,
		       title, message, stack_trace, context, occurred_at,
		       to_char(received_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"')
		FROM crash_reports
WHERE shop_id = $2
ORDER BY occurred_at DESC
LIMIT $1
`, limit, ShopFrom(ctx))
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	list := make([]models.CrashReport, 0, limit)
	for rows.Next() {
		var r models.CrashReport
		if err := rows.Scan(
			&r.ID, &r.DeviceID, &r.StoreName, &r.AppVersion, &r.OSInfo, &r.Level,
			&r.Title, &r.Message, &r.StackTrace, &r.Context, &r.OccurredAt, &r.ReceivedAt,
		); err != nil {
			return nil, err
		}
		list = append(list, r)
	}
	return list, rows.Err()
}

// PullEvents returns the shop's log entries after cursor (ordered by seq), without the caller's own device.
// The reply is also capped by size (maxPullBytes): once the next event would push the serialized payload past
// the cap the page ends with More=true (at least one event is always returned so a client can never stall).
func (s *Store) PullEvents(ctx context.Context, deviceID string, cursor int64, limit int) (*models.PullResponse, error) {
	return s.PullEventsOpts(ctx, deviceID, cursor, limit, false)
}

// PullEventsOpts is PullEvents; includeSelf=true also returns the caller's own device events (restore flows).
func (s *Store) PullEventsOpts(ctx context.Context, deviceID string, cursor int64, limit int, includeSelf bool) (*models.PullResponse, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	limit = clampPullLimit(limit)
	rows, err := s.pool.Query(ctx, `
		SELECT seq, event_id, device_id, event_type, entity_id, payload::text, created_at
		FROM sync_log
		WHERE shop_id = $1 AND seq > $2 AND ($5::boolean OR device_id <> $3)
		ORDER BY seq
		LIMIT $4
	`, ShopFrom(ctx), cursor, deviceID, limit+1, includeSelf)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := &models.PullResponse{Events: make([]models.PullEvent, 0, 32), NextCursor: cursor}
	size := 0
	for rows.Next() {
		var e models.PullEvent
		var payload string
		if err := rows.Scan(&e.Seq, &e.EventID, &e.DeviceID, &e.EventType, &e.EntityID, &payload, &e.CreatedAt); err != nil {
			return nil, err
		}
		e.Payload = json.RawMessage(payload)
		n := pullEventSize(e)
		if len(out.Events) == limit || (len(out.Events) > 0 && size+n > maxPullBytes) {
			out.More = true
			break
		}
		size += n
		out.Events = append(out.Events, e)
		out.NextCursor = e.Seq
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	rows.Close()
	if err := s.pool.QueryRow(ctx, `SELECT COALESCE(MAX(seq), 0) FROM sync_log WHERE shop_id = $1`, ShopFrom(ctx)).Scan(&out.LatestSeq); err != nil {
		return nil, err
	}
	// sync_log retention (SYNC_LOG_RETENTION_DAYS): remember the cursor this device has applied, so the janitor
	// never removes a row a kassa still has to pull. A no-op UPDATE while the cursor is unchanged; best effort.
	if strings.TrimSpace(deviceID) != "" {
		if _, err := s.pool.Exec(ctx, `UPDATE devices SET pull_cursor = $3, pull_cursor_at = NOW()
			WHERE shop_id = $1 AND device_id = $2 AND pull_cursor IS DISTINCT FROM $3`, ShopFrom(ctx), deviceID, cursor); err != nil {
			log.Printf("[sync] pull cursor of %s not recorded: %v", deviceID, err)
		}
	}
	return out, nil
}

// TouchDevice upserts the device registry row. A device unknown to the shop is refused beyond MaxDevicesPerShop,
// after devices unseen for DeviceStaleAfter were pruned. last_seen is written at most once per
// DeviceTouchEvery per device, so the hot path of a known device is a single, usually no-op, UPDATE.
func (s *Store) TouchDevice(ctx context.Context, d models.Device) error {
	return mapBusy(s.touchDevice(ctx, d))
}

func (s *Store) touchDevice(ctx context.Context, d models.Device) error {
	if err := requireShop(ctx); err != nil {
		return err
	}
	shop := ShopFrom(ctx)
	// Fast path (no lock): a known device only gets written when its last_seen is stale or its data changed.
	var known bool
	if err := s.pool.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM devices WHERE shop_id = $1 AND device_id = $2)`, shop, d.DeviceID).Scan(&known); err != nil {
		return err
	}
	if known {
		_, err := s.pool.Exec(ctx, `
			UPDATE devices SET
				kassa_no = CASE WHEN $3 > 0 THEN $3 ELSE kassa_no END,
				app_version = COALESCE(NULLIF($4, ''), app_version),
				last_seen = NOW()
			WHERE shop_id = $1 AND device_id = $2
			  AND (last_seen IS NULL OR last_seen < NOW() - make_interval(secs => $5)
			       OR ($3 > 0 AND kassa_no <> $3)
			       OR ($4 <> '' AND app_version IS DISTINCT FROM $4))
		`, shop, d.DeviceID, d.KassaNo, d.AppVersion, DeviceTouchEvery.Seconds())
		return err
	}

	tx, err := s.pool.Begin(ctx)
	if err != nil {
		return err
	}
	defer func() { _ = tx.Rollback(ctx) }()
	if err := setLockTimeout(ctx, tx); err != nil {
		return err
	}
	if _, err := tx.Exec(ctx, `SELECT pg_advisory_xact_lock(hashtext('devices:' || $1))`, shop); err != nil {
		return err
	}
	if err := tx.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM devices WHERE shop_id = $1 AND device_id = $2)`, shop, d.DeviceID).Scan(&known); err != nil {
		return err
	}
	if !known {
		var n int
		if err := tx.QueryRow(ctx, `SELECT COUNT(*) FROM devices d WHERE d.shop_id = $1 AND `+slotHeld("d")+``, shop).Scan(&n); err != nil {
			return err
		}
		if n >= MaxDevicesPerShop {
			// Free slots held by devices that vanished (replaced PCs, lost phones) before refusing a new one.
			if _, err := tx.Exec(ctx, `
				DELETE FROM devices
				WHERE shop_id = $1 AND COALESCE(last_seen, first_seen) < NOW() - make_interval(secs => $2)
			`, shop, DeviceStaleAfter.Seconds()); err != nil {
				return err
			}
			if err := tx.QueryRow(ctx, `SELECT COUNT(*) FROM devices d WHERE d.shop_id = $1 AND `+slotHeld("d")+``, shop).Scan(&n); err != nil {
				return err
			}
			if n >= MaxDevicesPerShop {
				return ErrTooManyDevices
			}
		}
	}
	if _, err := tx.Exec(ctx, `
		INSERT INTO devices (shop_id, device_id, kassa_no, app_version, last_seen, first_seen)
		VALUES ($1, $2, $3, NULLIF($4, ''), NOW(), NOW())
		ON CONFLICT (shop_id, device_id) DO UPDATE SET
			kassa_no = CASE WHEN EXCLUDED.kassa_no > 0 THEN EXCLUDED.kassa_no ELSE devices.kassa_no END,
			app_version = COALESCE(EXCLUDED.app_version, devices.app_version),
			last_seen = NOW()
	`, shop, d.DeviceID, d.KassaNo, d.AppVersion); err != nil {
		return err
	}
	return tx.Commit(ctx)
}

func (s *Store) ListDevices(ctx context.Context) ([]models.Device, error) {
	if err := requireShop(ctx); err != nil {
		return nil, err
	}
	rows, err := s.pool.Query(ctx, `
		SELECT d.device_id, d.kassa_no, COALESCE(d.app_version, ''),
		       COALESCE(to_char(d.first_seen AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"'), ''),
		       COALESCE(to_char(d.last_seen AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"'), ''),
		       COALESCE(to_char(h.last_seen AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"'), ''),
		       COALESCE(h.version, ''), COALESCE(h.pending, 0), COALESCE(h.failed, 0),
		       COALESCE(h.last_backup_at, ''), h.quick_check_ok, COALESCE(h.kassa_no, 0),
		       COALESCE(h.telemetry, '{}'::jsonb)
		FROM devices d
		LEFT JOIN device_heartbeats h ON h.shop_id = d.shop_id AND h.device_id = d.device_id
		WHERE d.shop_id = $1 ORDER BY d.device_id
	`, ShopFrom(ctx))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := make([]models.Device, 0, 8)
	for rows.Next() {
		var d models.Device
		var hb models.DeviceHeartbeat
		var tel []byte
		if err := rows.Scan(&d.DeviceID, &d.KassaNo, &d.AppVersion, &d.FirstSeen, &d.LastSeen,
			&hb.LastSeen, &hb.Version, &hb.Pending, &hb.Failed, &hb.LastBackupAt, &hb.QuickCheckOK, &hb.KassaNo, &tel); err != nil {
			return nil, err
		}
		decodeTelemetry(tel, &hb)
		if hb.LastSeen != "" {
			d.Heartbeat = &hb
		}
		out = append(out, d)
	}
	return out, rows.Err()
}

// writeShift stores a shift_open / shift_close. Insert when missing; a close also turns a stored OPEN row into the
// closed one (a stored closed row is never changed or reopened). Returns the rows touched (0 = ignored duplicate).
func writeShift(ctx context.Context, tx pgx.Tx, shop, deviceID string, sh models.Shift, closing bool) (int64, error) {
	if sh.CloseKind == "" {
		sh.CloseKind = "normal"
	}
	if sh.HandoverStatus == "" {
		sh.HandoverStatus = "none"
	}
	onConflict := "ON CONFLICT (shop_id, id) DO NOTHING"
	if closing {
		onConflict = `ON CONFLICT (shop_id, id) DO UPDATE SET
			closed_at = EXCLUDED.closed_at, opening_cash = EXCLUDED.opening_cash, expected_cash = EXCLUDED.expected_cash,
			actual_cash = EXCLUDED.actual_cash, cash_diff = EXCLUDED.cash_diff,
			total_cash_sales = EXCLUDED.total_cash_sales, total_card_sales = EXCLUDED.total_card_sales,
			total_debt_sales = EXCLUDED.total_debt_sales, total_refunds = EXCLUDED.total_refunds,
			total_sales_count = EXCLUDED.total_sales_count, net_profit = EXCLUDED.net_profit, status = EXCLUDED.status,
			staff_id = CASE WHEN EXCLUDED.staff_id <> '' THEN EXCLUDED.staff_id ELSE shifts.staff_id END,
			closed_by = EXCLUDED.closed_by, close_kind = EXCLUDED.close_kind, counted = EXCLUDED.counted,
			handover_status = EXCLUDED.handover_status, handover_cash = EXCLUDED.handover_cash,
			cash_diff_reason = EXCLUDED.cash_diff_reason,
			kassa_no = COALESCE(NULLIF(EXCLUDED.kassa_no, 0), shifts.kassa_no)
		WHERE shifts.status = 'open' AND EXCLUDED.status <> 'open'`
	}
	tag, err := tx.Exec(ctx, `
		INSERT INTO shifts (
			id, device_id, shift_number, cashier_name, opened_at, closed_at,
			opening_cash, expected_cash, actual_cash, cash_diff,
			total_cash_sales, total_card_sales, total_debt_sales,
			total_refunds, total_sales_count, net_profit, status, shop_id, kassa_no,
			staff_id, closed_by, close_kind, counted, handover_status, handover_cash, cash_diff_reason
) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,
	COALESCE(NULLIF($19::int, 0),
		(SELECT MIN(kassa_no) FROM sales WHERE shop_id = $18 AND shift_id = $1 AND kassa_no > 0),
		(SELECT kassa_no FROM devices WHERE shop_id = $18 AND device_id = $2), 0),
	$20,$21,$22,$23,$24,$25,$26)
`+onConflict, sh.ID, deviceID, sh.ShiftNumber, sh.CashierName, sh.OpenedAt, sh.ClosedAt,
		sh.OpeningCash, sh.ExpectedCash, sh.ActualCash, sh.CashDiff,
		sh.TotalCashSales, sh.TotalCardSales, sh.TotalDebtSales,
		sh.TotalRefunds, sh.TotalSalesCount, sh.NetProfit, sh.Status, shop, sh.KassaNo,
		sh.StaffID, sh.ClosedBy, sh.CloseKind, sh.Counted, sh.HandoverStatus, sh.HandoverCash, sh.CashDiffReason)
	if err != nil {
		return 0, err
	}
	return tag.RowsAffected(), nil
}

// acceptHandover marks a closed, pending shift as accepted. known reports whether the shift row exists.
func acceptHandover(ctx context.Context, tx pgx.Tx, shop string, h models.HandoverAccept) (applied, known bool, err error) {
	tag, err := tx.Exec(ctx, `
		UPDATE shifts SET handover_status = 'accepted', handover_cash = $3, handover_at = $4, handover_by = $5
		WHERE shop_id = $1 AND id = $2 AND status = 'closed' AND handover_status = 'pending'
	`, shop, h.ShiftID, h.ReceivedCash, h.AcceptedAt, h.AcceptedBy)
	if err != nil {
		return false, false, err
	}
	if tag.RowsAffected() == 1 {
		return true, true, nil
	}
	err = tx.QueryRow(ctx, `SELECT EXISTS (SELECT 1 FROM shifts WHERE shop_id = $1 AND id = $2)`, shop, h.ShiftID).Scan(&known)
	return false, known, err
}
