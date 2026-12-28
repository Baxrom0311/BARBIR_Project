package alerts

import (
	"context"
	"fmt"
	"log"
	"os"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"
)

const (
	defaultInterval    = 5 * time.Minute
	defaultSummaryHour = 9
	// engineLockKey serializes ticks across server instances (only the holder evaluates and notifies).
	engineLockKey int64 = 7461590285
	// dbFailsBeforeAlert consecutive failed ticks make the engine report the database directly (it cannot
	// store an alert about a database it cannot reach).
	dbFailsBeforeAlert = 3
	salesRefresh       = time.Hour
	// startupGrace delays the first tick after a server start: after a long server outage every kassa looks
	// silent until it reconnects, and that must not page the vendor about the whole fleet.
	startupGrace    = 15 * time.Minute
	salesDays       = 36
	channelTelegram = "telegram"
)

// Config is read from the environment (see docs/ops/README.md).
type Config struct {
	// ChatID is VENDOR_TELEGRAM_CHAT_ID; 0 keeps the engine silent (alerts are still stored for the admin API).
	ChatID      int64
	Interval    time.Duration
	SummaryHour int
	// BackupStampFile is BACKUP_STAMP_FILE: a file the external backup touches after each successful run.
	BackupStampFile string
}

// ConfigFromEnv parses VENDOR_TELEGRAM_CHAT_ID, ALERTS_INTERVAL_MIN (1-60, default 5), ALERTS_SUMMARY_HOUR
// (0-23 Tashkent, default 9) and BACKUP_STAMP_FILE. An unparsable chat id is an error; bad optional values fall
// back to their defaults.
func ConfigFromEnv(getenv func(string) string) (Config, error) {
	cfg := Config{Interval: defaultInterval, SummaryHour: defaultSummaryHour}
	if raw := strings.TrimSpace(getenv("VENDOR_TELEGRAM_CHAT_ID")); raw != "" {
		id, err := strconv.ParseInt(raw, 10, 64)
		if err != nil || id == 0 {
			return cfg, fmt.Errorf("VENDOR_TELEGRAM_CHAT_ID noto'g'ri: %q", raw)
		}
		cfg.ChatID = id
	}
	if n, err := strconv.Atoi(strings.TrimSpace(getenv("ALERTS_INTERVAL_MIN"))); err == nil && n >= 1 && n <= 60 {
		cfg.Interval = time.Duration(n) * time.Minute
	}
	if h, err := strconv.Atoi(strings.TrimSpace(getenv("ALERTS_SUMMARY_HOUR"))); err == nil && h >= 0 && h <= 23 {
		cfg.SummaryHour = h
	}
	cfg.BackupStampFile = strings.TrimSpace(getenv("BACKUP_STAMP_FILE"))
	return cfg, nil
}

// Sender delivers one message to a Telegram chat.
type Sender func(chatID int64, text string) error

// LicenseLookup returns the licensing state of a shop.
type LicenseLookup func(shopID string) LicenseState

// Engine evaluates the rules periodically. Not safe for concurrent Tick calls (Run calls it from one goroutine).
type Engine struct {
	pool  *pgxpool.Pool
	store *Store
	cfg   Config
	send  Sender
	lic   LicenseLookup
	now   func() time.Time

	salesAt    time.Time
	salesCache map[string]map[string]int64

	dbFails     int
	dbAlertedAt time.Time
	nextSummary time.Time
}

// NewEngine builds an engine. send may be nil (no Telegram); lic may be nil (no license registry).
func NewEngine(pool *pgxpool.Pool, cfg Config, send Sender, lic LicenseLookup) *Engine {
	if cfg.Interval <= 0 {
		cfg.Interval = defaultInterval
	}
	return &Engine{pool: pool, store: NewStore(pool), cfg: cfg, send: send, lic: lic, now: time.Now}
}

func (e *Engine) canSend() bool { return e.send != nil && e.cfg.ChatID != 0 }

// Run ticks until ctx ends. Call it from main only when ALERTS_ENGINE=true.
func (e *Engine) Run(ctx context.Context) {
	if !e.canSend() {
		log.Printf("[alerts] engine on WITHOUT Telegram (VENDOR_TELEGRAM_CHAT_ID or bot token missing): alerts only in the admin API")
	}
	e.nextSummary = NextSummary(e.now(), e.cfg.SummaryHour)
	log.Printf("[alerts] engine on: every %s, summary %s", e.cfg.Interval, e.nextSummary.Format(time.RFC3339))
	select {
	case <-ctx.Done():
		return
	case <-time.After(startupGrace):
	}
	t := time.NewTicker(e.cfg.Interval)
	defer t.Stop()
	e.safeTick(ctx)
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
			e.safeTick(ctx)
		}
	}
}

// safeTick runs one tick with a deadline and turns a panic into a log line so the loop survives.
func (e *Engine) safeTick(parent context.Context) {
	defer func() {
		if r := recover(); r != nil {
			log.Printf("[alerts] panic: %v", r)
		}
	}()
	ctx, cancel := context.WithTimeout(parent, 2*time.Minute)
	defer cancel()
	if err := e.Tick(ctx); err != nil {
		e.dbFailed(err)
		return
	}
	e.dbFails = 0
}

// dbFailed counts failed ticks and, after a few in a row, reports the database straight to the vendor chat
// (at most once per criticalRenotify).
func (e *Engine) dbFailed(err error) {
	e.dbFails++
	log.Printf("[alerts] tick failed (%d in a row): %v", e.dbFails, err)
	now := e.now()
	if e.dbFails < dbFailsBeforeAlert || !e.canSend() || (!e.dbAlertedAt.IsZero() && now.Sub(e.dbAlertedAt) < criticalRenotify) {
		return
	}
	msg := fmt.Sprintf("[KRITIK] Server bazasi bilan muammo: alert tekshiruvi %d marta ketma-ket bajarilmadi.\nQoida: server_db_unreachable", e.dbFails)
	if serr := e.send(e.cfg.ChatID, msg); serr == nil {
		e.dbAlertedAt = now
	}
}

// Tick takes one snapshot, reconciles the alerts table and sends what the policy asks for. Only the instance
// holding the advisory lock does the work; the others return nil.
func (e *Engine) Tick(ctx context.Context) error {
	conn, err := e.pool.Acquire(ctx)
	if err != nil {
		return err
	}
	defer conn.Release()
	var locked bool
	if err := conn.QueryRow(ctx, `SELECT pg_try_advisory_lock($1)`, engineLockKey).Scan(&locked); err != nil {
		return err
	}
	if !locked {
		return nil
	}
	defer func() {
		uctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()
		if _, err := conn.Exec(uctx, `SELECT pg_advisory_unlock($1)`, engineLockKey); err != nil {
			// A lock left on a pooled session would block every later tick: drop that session instead.
			log.Printf("[alerts] unlock: %v", err)
			_ = conn.Conn().Close(uctx)
		}
	}()

	now := e.now()
	snap, err := e.snapshot(ctx, now)
	if err != nil {
		return err
	}
	if err := e.reconcile(ctx, snap); err != nil {
		return err
	}
	e.store.Cleanup(ctx)
	if !e.nextSummary.IsZero() && !now.Before(e.nextSummary) {
		e.sendSummary(ctx, snap)
		e.nextSummary = NextSummary(now, e.cfg.SummaryHour)
	}
	return nil
}

// snapshot gathers the rule inputs. Only the devices query is mandatory; any optional source that fails is
// logged and left unavailable (its rules stay inactive for this tick).
func (e *Engine) snapshot(ctx context.Context, now time.Time) (*Snapshot, error) {
	devs, err := e.store.Devices(ctx, silentForget)
	if err != nil {
		return nil, fmt.Errorf("devices: %w", err)
	}
	s := &Snapshot{Now: now, Devices: devs}
	if s.ShopNames, err = e.store.ShopNames(ctx); err != nil {
		log.Printf("[alerts] shop names: %v", err)
		s.ShopNames = map[string]string{}
	}
	if s.Rejections, err = e.store.Rejections(ctx); err != nil {
		log.Printf("[alerts] rejections: %v", err)
		s.Rejections = nil
	}
	if s.Crashes, err = e.store.Crashes(ctx); err != nil {
		log.Printf("[alerts] crashes: %v", err)
		s.Crashes = nil
	}
	if s.Telemetry, s.TelemetryOK, err = e.store.Telemetry(ctx); err != nil {
		log.Printf("[alerts] telemetry: %v", err)
		s.Telemetry, s.TelemetryOK = nil, false
	}
	if s.TenantShops, s.TenantsOK, err = e.store.TenantShops(ctx); err != nil {
		log.Printf("[alerts] tenants: %v", err)
		s.TenantShops, s.TenantsOK = nil, false
	}
	// Sales counts change slowly (the rules look at complete days): refresh hourly.
	if e.salesCache == nil || now.Sub(e.salesAt) >= salesRefresh {
		if sales, err := e.store.SalesByDay(ctx, now.Add(-salesDays*24*time.Hour)); err != nil {
			log.Printf("[alerts] sales: %v", err)
		} else {
			e.salesCache, e.salesAt = sales, now
		}
	}
	s.SalesByDay = e.salesCache
	if e.lic != nil {
		s.Licenses = map[string]LicenseState{}
		for _, d := range devs {
			if _, ok := s.Licenses[d.ShopID]; !ok {
				s.Licenses[d.ShopID] = e.lic(d.ShopID)
			}
		}
	}
	if e.cfg.BackupStampFile != "" {
		s.ServerBackupConfigured = true
		if fi, err := os.Stat(e.cfg.BackupStampFile); err == nil {
			s.ServerBackupAt = fi.ModTime()
		}
	}
	return s, nil
}

// Plan is the outcome of reconciling findings with the open alerts (pure; see PlanReconcile).
type Plan struct {
	Upserts []Finding
	Resolve []Alert // open alerts whose rule was active and whose condition is gone
}

// PlanReconcile decides what changes: every finding is upserted; an open alert is resolved when its rule was
// active on this snapshot and produced no finding with that fingerprint. Alerts of inactive (or unknown) rules
// are left alone, so missing data never closes an alert.
func PlanReconcile(findings []Finding, active map[string]bool, open map[string]Alert) Plan {
	p := Plan{Upserts: findings}
	hit := make(map[string]bool, len(findings))
	for _, f := range findings {
		hit[f.Fingerprint()] = true
	}
	fps := make([]string, 0, len(open))
	for fp := range open {
		fps = append(fps, fp)
	}
	sort.Strings(fps)
	for _, fp := range fps {
		a := open[fp]
		if !hit[fp] && active[a.Rule] {
			p.Resolve = append(p.Resolve, a)
		}
	}
	return p
}

type pending struct {
	alert Alert
	kind  string
}

func (e *Engine) reconcile(ctx context.Context, s *Snapshot) error {
	findings, active := Evaluate(s)
	open, err := e.store.OpenAlerts(ctx)
	if err != nil {
		return fmt.Errorf("open alerts: %w", err)
	}
	plan := PlanReconcile(findings, active, open)
	var outbox []pending
	for _, f := range plan.Upserts {
		a, err := e.store.Upsert(ctx, f, s.Now)
		if err != nil {
			return fmt.Errorf("upsert %s: %w", f.Fingerprint(), err)
		}
		a.ShopName = s.ShopNames[a.ShopID]
		if prev, ok := open[a.Fingerprint]; ok && prev.ID == a.ID {
			a.LastNotified, a.Notified = prev.LastNotified, prev.Notified
		}
		if ShouldNotify(a.Severity, a.FirstSeen, a.LastNotified, a.AckedAt, f.NotifyAfter, s.Now) {
			kind := "open"
			if a.LastNotified != nil {
				kind = "renotify"
			}
			outbox = append(outbox, pending{a, kind})
		}
	}
	ids := make([]int64, 0, len(plan.Resolve))
	for _, a := range plan.Resolve {
		ids = append(ids, a.ID)
		// Tell the vendor a paged critical alert is over (warnings close silently).
		if a.Severity == SevCritical && a.Notified > 0 && a.AckedAt == nil {
			a.ShopName = s.ShopNames[a.ShopID]
			outbox = append(outbox, pending{a, "resolved"})
		}
	}
	if err := e.store.Resolve(ctx, ids, s.Now); err != nil {
		return fmt.Errorf("resolve: %w", err)
	}
	e.deliver(ctx, outbox, s.Now)
	return nil
}

// deliver sends the pending messages in as few Telegram messages as possible and records each delivered one.
func (e *Engine) deliver(ctx context.Context, outbox []pending, now time.Time) {
	if len(outbox) == 0 || !e.canSend() {
		return
	}
	// Critical first, then by shop, so a mass outage reads top-down.
	sort.SliceStable(outbox, func(i, j int) bool {
		ri, rj := sevRank(outbox[i].alert.Severity), sevRank(outbox[j].alert.Severity)
		if ri != rj {
			return ri < rj
		}
		return outbox[i].alert.ShopID < outbox[j].alert.ShopID
	})
	blocks := make([]string, len(outbox))
	for i, p := range outbox {
		blocks[i] = FormatAlert(p.alert, p.kind, now)
	}
	for _, ch := range ChunkBlocks("BARI BIZ VENDOR ALERT", blocks, maxMessageRunes) {
		if err := e.send(e.cfg.ChatID, ch.Text); err != nil {
			log.Printf("[alerts] telegram send failed: %v", err)
			continue // not recorded: the next tick tries again
		}
		byKind := map[string][]int64{}
		for _, i := range ch.Indexes {
			byKind[outbox[i].kind] = append(byKind[outbox[i].kind], outbox[i].alert.ID)
		}
		for kind, ids := range byKind {
			if err := e.store.RecordNotifications(ctx, ids, channelTelegram, kind, now); err != nil {
				log.Printf("[alerts] record notifications: %v", err)
			}
		}
	}
}

func sevRank(sev string) int {
	switch sev {
	case SevCritical:
		return 0
	case SevWarn:
		return 1
	}
	return 2
}

func (e *Engine) sendSummary(ctx context.Context, s *Snapshot) {
	if !e.canSend() {
		return
	}
	open, err := e.store.List(ctx, "open", "", 1000)
	if err != nil {
		log.Printf("[alerts] summary: %v", err)
		return
	}
	for i := range open {
		open[i].ShopName = s.ShopNames[open[i].ShopID]
	}
	shops, err := e.store.NewShops(ctx, s.Now.Add(-24*time.Hour))
	if err != nil {
		log.Printf("[alerts] summary new shops: %v", err)
	}
	for i := range shops {
		shops[i].Name = s.ShopNames[shops[i].ShopID]
	}
	if err := e.send(e.cfg.ChatID, FormatSummary(s.Now, open, shops)); err != nil {
		log.Printf("[alerts] summary send failed: %v", err)
	}
}
