//! Phase 4: kitchen screen (KDS) and the "Buyurtmangiz tayyor" board. The tickets are local; the only sync event is
//! [`PREP_TIME_EVENT`] (`cafe_prep_time`, kitchen preparation time), queued when a ticket becomes ready while the
//! kitchen screen module is on (`docs/superpowers/specs/2026-12-28-cafe-kitchen-times.md`).
//!
//! Every time something goes to the kitchen a **prep ticket** is stored: one per paper ticket, with exactly the lines
//! the paper ticket prints (`kitchen_qty() > 0`, modifier options marked so the page shows them as `+ Pishloq x1`
//! under their dish). Fast-food / paid orders get their ticket inside the checkout transaction
//! ([`on_paid_order_tx`]); unpaid table rounds get one when the round is recorded as sent
//! ([`Database::cafe_prep_add_round`]). The paper ticket is printed exactly as before; the screens are in addition.
//!
//! Prep status of a ticket: `cooking` -> `ready` -> `served` (`ready` -> `cooking` = "Qaytarish"). An order with no
//! ticket is `new`. The status of an ORDER (kassa list, board) is the aggregate of its tickets: any `cooking` ->
//! cooking, else any `ready` -> ready, else served.
//!
//! Timestamps of a ticket: `created_at` = sent to the kitchen (a ticket starts `cooking` at once; there is no separate
//! "started" tap), `ready_at` = "Tayyor" (cleared by "Qaytarish", stamped again on the next "Tayyor"), `served_at` =
//! "Berildi". `station` = the kitchen station (`kitchen_stations` module) of all the ticket's dishes, "" when the
//! module is off or the dishes belong to different stations.
//!
//! Inert unless the business type is cafe / fast-food AND the `kds` or `order_board` module is on: no rows are written.
use super::features::{CafeFeatures, KEY_CAFE_FEATURES};
use super::orders::{order_day_of, order_type_label, CafeOrderRecord};
use crate::db::{new_id, now_iso, Database, DbError, DbResult};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const PREP_COOKING: &str = "cooking";
pub const PREP_READY: &str = "ready";
pub const PREP_SERVED: &str = "served";

/// Tickets older than this never show on the kitchen screen (a forgotten ticket from yesterday must not stay forever).
pub const KDS_MAX_AGE_SECS: i64 = 12 * 3600;
/// Ready tickets stay in the kitchen screen's "Tayyor" strip this long (so the cook can undo / mark served).
pub const KDS_READY_SECS: i64 = 30 * 60;
/// Ready numbers stay on the board this long unless marked served earlier.
pub const BOARD_READY_SECS: i64 = 5 * 60;

/// Settings keys of the screen secrets (local only, never synced).
pub const KEY_KDS_SECRET: &str = "cafe_kds_key";
pub const KEY_BOARD_SECRET: &str = "cafe_board_key";
const SECRET_CHARS: usize = 20;

/// Sync event of a kitchen preparation time (one per "Tayyor" of a ticket; see [`PrepTimePayload`]).
pub const PREP_TIME_EVENT: &str = "cafe_prep_time";
/// Local settings key (this kassa serves the kitchen screen, never synced): minutes after which a cooking card turns
/// red on the kitchen screen and a preparation counts as late in the reports.
pub const KEY_KDS_LATE_MIN: &str = "cafe_kds_late_min";
pub const DEFAULT_KDS_LATE_MIN: i64 = 15;
pub const MIN_KDS_LATE_MIN: i64 = 3;
pub const MAX_KDS_LATE_MIN: i64 = 120;

/// Payload of [`PREP_TIME_EVENT`]: one kitchen ticket reached "ready". `ticket_id` is the key (a ticket undone and
/// made ready again sends a newer event for the same ticket; the server keeps the newest `ready_at`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PrepTimePayload {
    pub ticket_id: String,
    /// Paid cafe order id, or the open table order id of an unpaid table round.
    pub order_ref: String,
    /// Sale of the paid order ("" for an unpaid table round).
    pub sale_id: String,
    pub order_no: i64,
    pub order_type: String,
    /// Kitchen station name ("" = no stations / mixed ticket).
    pub station: String,
    /// Dishes on the ticket (sum of the quantities, modifier options not counted).
    pub items: i64,
    /// Sent to the kitchen (RFC3339).
    pub sent_at: String,
    /// Marked ready (RFC3339).
    pub ready_at: String,
    /// `ready_at - sent_at` in seconds (>= 0).
    pub prep_sec: i64,
    /// The kassa's late threshold at that moment (seconds), so reports count "late" exactly like the red cards.
    pub late_after_sec: i64,
}

/// Order prep status (an order with no ticket is `New`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrepStatus {
    New,
    Cooking,
    Ready,
    Served,
}

impl PrepStatus {
    /// 0 new, 1 cooking, 2 ready, 3 served (the kassa list's `prep` field).
    pub fn code(self) -> i32 {
        match self {
            PrepStatus::New => 0,
            PrepStatus::Cooking => 1,
            PrepStatus::Ready => 2,
            PrepStatus::Served => 3,
        }
    }
}

/// What a screen / the kassa asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrepAction {
    /// "Tayyor": cooking -> ready.
    Ready,
    /// "Qaytarish": ready -> cooking.
    Undo,
    /// "Berildi": ready -> served.
    Served,
}

/// The state machine: the new status of a ticket in `current` after `action`, `None` = not allowed (nothing changes).
pub fn next_status(current: &str, action: PrepAction) -> Option<&'static str> {
    match (current, action) {
        (PREP_COOKING, PrepAction::Ready) => Some(PREP_READY),
        (PREP_READY, PrepAction::Undo) => Some(PREP_COOKING),
        (PREP_READY, PrepAction::Served) => Some(PREP_SERVED),
        _ => None,
    }
}

/// Aggregate status of an order from its tickets' statuses.
pub fn aggregate<'a>(statuses: impl IntoIterator<Item = &'a str>) -> PrepStatus {
    let mut any = false;
    let mut ready = false;
    for s in statuses {
        any = true;
        match s {
            PREP_COOKING => return PrepStatus::Cooking,
            PREP_READY => ready = true,
            _ => {}
        }
    }
    if ready {
        PrepStatus::Ready
    } else if any {
        PrepStatus::Served
    } else {
        PrepStatus::New
    }
}

/// True when prep tickets are written at all (cafe / fast-food with the kitchen screen or the board on).
pub fn screens_on(f: &CafeFeatures) -> bool {
    f.is_cafe() && (f.kds || f.order_board)
}

/// One dish (or modifier option) line of a ticket, as the paper ticket prints it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PrepLine {
    pub name: String,
    pub qty: i64,
    #[serde(default)]
    pub note: String,
    /// An option of a modifier group: shown as `+ Pishloq x1` under the dish above it.
    #[serde(default)]
    pub modifier: bool,
    /// Combo: what goes into it, pieces for the whole line (like the paper ticket's `- Cola x2`). Empty otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<PrepComponent>,
}

/// One combo component under a ticket line: `qty` = pieces for the whole line (per-combo pieces x combos).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrepComponent {
    pub name: String,
    pub qty: i64,
}

/// The components of a combo line as the kitchen paper ticket counts them ([`super::combos::kitchen_component_line`]).
fn prep_components(components: &[super::combos::ComboComponentLine], kitchen_qty: i64) -> Vec<PrepComponent> {
    components
        .iter()
        .map(|c| PrepComponent { name: c.name.trim().to_string(), qty: c.qty.max(1).saturating_mul(kitchen_qty.max(0)) })
        .collect()
}

/// Ticket lines of a kitchen record: only lines with something for the kitchen, quantities = what the paper prints.
pub fn ticket_lines(order: &CafeOrderRecord, modifiers: &HashSet<String>) -> Vec<PrepLine> {
    order
        .lines
        .iter()
        .filter(|l| l.kitchen_qty() > 0)
        .map(|l| PrepLine {
            name: l.name.clone(),
            qty: l.kitchen_qty(),
            note: l.note.trim().to_string(),
            modifier: modifiers.contains(&l.product_id),
            components: prep_components(&l.components, l.kitchen_qty()),
        })
        .collect()
}

/// Idempotent: called from `cafe::schema::migrate` on every start.
pub fn migrate_prep(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS cafe_prep_tickets (
            id TEXT PRIMARY KEY,
            order_ref TEXT NOT NULL,
            order_no INTEGER NOT NULL DEFAULT 0,
            order_day TEXT NOT NULL,
            order_type TEXT NOT NULL DEFAULT 'dine_in',
            table_label TEXT NOT NULL DEFAULT '',
            extra_round INTEGER NOT NULL DEFAULT 0,
            note TEXT NOT NULL DEFAULT '',
            lines_json TEXT NOT NULL DEFAULT '[]',
            struck_json TEXT NOT NULL DEFAULT '[]',
            on_board INTEGER NOT NULL DEFAULT 0,
            status TEXT NOT NULL DEFAULT 'cooking',
            created_at TEXT NOT NULL,
            ready_at TEXT,
            served_at TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_cafe_prep_status ON cafe_prep_tickets(status, created_at);
        CREATE INDEX IF NOT EXISTS idx_cafe_prep_ref ON cafe_prep_tickets(order_ref);",
    )?;
    let has_station: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('cafe_prep_tickets') WHERE name = 'station')",
        [],
        |r| r.get(0),
    )?;
    if !has_station {
        conn.execute("ALTER TABLE cafe_prep_tickets ADD COLUMN station TEXT NOT NULL DEFAULT ''", [])?;
    }
    conn.execute_batch("CREATE INDEX IF NOT EXISTS idx_cafe_prep_day ON cafe_prep_tickets(order_day)")?;
    // Every start: forgotten tickets are closed and old ones deleted (the table must not grow forever). Never fails
    // the start.
    if let Err(err) = purge_old_tickets(conn, &now_iso()) {
        tracing::warn!(error = %err, "Eski oshxona ekrani chiptalarini tozalab bo'lmadi");
    }
    Ok(())
}

/// Tickets are deleted this long after they were created (today's orders list only needs today's).
pub const PREP_KEEP_SECS: i64 = 7 * 24 * 3600;

/// RFC3339 (UTC, like `now_iso`) of `now` minus `secs`; `created_at` values compare as text in the same format.
fn cutoff(now: &DateTime<Utc>, secs: i64) -> String {
    (*now - chrono::Duration::seconds(secs)).to_rfc3339()
}

/// Housekeeping at `now`: tickets still `cooking` / `ready` after [`KDS_MAX_AGE_SECS`] are marked `served` (nobody
/// will tap them any more), tickets older than [`PREP_KEEP_SECS`] are deleted. Runs at start and once per day from
/// the screen reads. Returns (closed, deleted).
pub fn purge_old_tickets(conn: &Connection, now: &str) -> rusqlite::Result<(usize, usize)> {
    let now_t = parse_ts(now).unwrap_or_else(Utc::now);
    let closed = conn.execute(
        "UPDATE cafe_prep_tickets SET status = 'served', served_at = ?1
         WHERE status IN ('cooking', 'ready') AND created_at < ?2",
        params![now_t.to_rfc3339(), cutoff(&now_t, KDS_MAX_AGE_SECS)],
    )?;
    let deleted =
        conn.execute("DELETE FROM cafe_prep_tickets WHERE created_at < ?1", params![cutoff(&now_t, PREP_KEEP_SECS)])?;
    Ok((closed, deleted))
}

/// Day (`YYYY-MM-DD`, Tashkent) of the last housekeeping run from a screen read in this process.
static PURGED_DAY: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// [`purge_old_tickets`] at most once per day per process (the screens poll every 2 s), by the kassa's real clock
/// (not the `now` a caller passes for display). Errors are only logged.
fn purge_daily(conn: &Connection) {
    let now_t = Utc::now();
    let day = order_day_of(&now_t.to_rfc3339());
    {
        let mut last = PURGED_DAY.lock().unwrap_or_else(|e| e.into_inner());
        if *last == day {
            return;
        }
        *last = day;
    }
    if let Err(err) = purge_old_tickets(conn, &now_t.to_rfc3339()) {
        tracing::warn!(error = %err, "Eski oshxona ekrani chiptalarini tozalab bo'lmadi");
    }
}

/// Open table order cancelled ("Bekor qilish"): its round cards leave the kitchen screen (marked `served`), so the
/// cooks do not keep cooking a cancelled table for hours. Inert when no tickets exist (screens off).
pub(crate) fn on_open_order_cancelled_tx(conn: &Connection, open_order_id: &str, now: &str) -> rusqlite::Result<usize> {
    conn.execute(
        "UPDATE cafe_prep_tickets SET status = 'served', served_at = ?1
         WHERE order_ref = ?2 AND status IN ('cooking', 'ready')",
        params![now, open_order_id],
    )
}

/// Open table order moved to another table: its cards show the new table (`STOL 6`).
pub(crate) fn on_open_order_moved_tx(conn: &Connection, open_order_id: &str, table_label: &str) -> rusqlite::Result<usize> {
    conn.execute(
        "UPDATE cafe_prep_tickets SET table_label = ?1 WHERE order_ref = ?2",
        params![table_label.trim(), open_order_id],
    )
}

/// The stored features read on an open connection (inside the checkout transaction). Broken / missing = shop.
fn features_conn(conn: &Connection) -> CafeFeatures {
    let raw: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", params![KEY_CAFE_FEATURES], |r| r.get(0))
        .optional()
        .ok()
        .flatten();
    let f = raw.and_then(|r| serde_json::from_str::<CafeFeatures>(&r).ok()).unwrap_or_default();
    if matches!(f.business_type.as_str(), "fastfood" | "cafe") {
        f
    } else {
        CafeFeatures::default()
    }
}

fn modifier_ids_conn(conn: &Connection) -> rusqlite::Result<HashSet<String>> {
    let mut stmt = conn.prepare("SELECT DISTINCT product_id FROM cafe_modifier_options")?;
    let ids = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<HashSet<_>, _>>()?;
    Ok(ids)
}

fn insert_ticket(
    conn: &Connection,
    order: &CafeOrderRecord,
    order_ref: &str,
    extra_round: bool,
    on_board: bool,
    lines: &[PrepLine],
    station: &str,
) -> rusqlite::Result<String> {
    let id = new_id();
    let lines_json = serde_json::to_string(lines).unwrap_or_else(|_| "[]".into());
    let created_at = if order.created_at.trim().is_empty() { now_iso() } else { order.created_at.clone() };
    let order_day = if order.order_day.trim().is_empty() { order_day_of(&created_at) } else { order.order_day.clone() };
    conn.execute(
        "INSERT INTO cafe_prep_tickets (id, order_ref, order_no, order_day, order_type, table_label, extra_round, note,
                                        lines_json, struck_json, on_board, status, created_at, station)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, '[]', ?10, 'cooking', ?11, ?12)",
        params![
            id,
            order_ref,
            order.order_no.max(0),
            order_day,
            order.order_type,
            order.table_label.trim(),
            i64::from(extra_round),
            order.note.trim(),
            lines_json,
            i64::from(on_board),
            created_at,
            station
        ],
    )?;
    Ok(id)
}

/// Called INSIDE the checkout transaction right after the cafe order is written. When the screens are on:
/// earlier (unpaid) table rounds of `open_order_id` are re-linked to the paid order (so the kassa's "Berildi" covers
/// them too), and the paper ticket's lines (the unsent remainder) become a new `cooking` ticket shown on the board.
/// Never fails the sale: errors are only logged.
pub(crate) fn on_paid_order_tx(conn: &Connection, order: &CafeOrderRecord, open_order_id: &str) {
    let f = features_conn(conn);
    if !screens_on(&f) {
        return;
    }
    let res: rusqlite::Result<()> = (|| {
        let open_order_id = open_order_id.trim();
        if !open_order_id.is_empty() {
            conn.execute(
                "UPDATE cafe_prep_tickets SET order_ref = ?1 WHERE order_ref = ?2",
                params![order.id, open_order_id],
            )?;
        }
        let modifiers = modifier_ids_conn(conn)?;
        let lines = ticket_lines(order, &modifiers);
        if lines.is_empty() {
            return Ok(());
        }
        let extra = order.lines.iter().any(|l| l.to_kitchen && l.kitchen_sent_qty > 0);
        let station = ticket_station(conn, &f, order, &modifiers);
        insert_ticket(conn, order, &order.id, extra, true, &lines, &station)?;
        Ok(())
    })();
    if let Err(err) = res {
        tracing::warn!(error = %err, order = %order.id, "Oshxona ekrani uchun buyurtmani yozib bo'lmadi");
    }
}

/// Station of a ticket: the one station (or [`super::stations::DEFAULT_LABEL`] for the ordinary kitchen printer) all
/// of its kitchen lines go to; "" when the `kitchen_stations` module is off or the lines go to different places.
/// Read errors only make it "" (never fails the ticket).
fn ticket_station(conn: &Connection, f: &CafeFeatures, order: &CafeOrderRecord, modifiers: &HashSet<String>) -> String {
    use super::stations::{route_lines, KitchenStations, KEY_KITCHEN_STATIONS};
    if !f.kitchen_stations {
        return String::new();
    }
    let stations: KitchenStations = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", params![KEY_KITCHEN_STATIONS], |r| r.get::<_, String>(0))
        .optional()
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    if stations.stations.is_empty() {
        return String::new();
    }
    let mut categories = std::collections::HashMap::new();
    for l in &order.lines {
        if categories.contains_key(&l.product_id) {
            continue;
        }
        let cat: Option<Option<String>> = conn
            .query_row("SELECT category FROM products WHERE id = ?1", params![l.product_id], |r| r.get(0))
            .optional()
            .ok()
            .flatten();
        if let Some(c) = cat.flatten() {
            categories.insert(l.product_id.clone(), c);
        }
    }
    let targets = route_lines(order, modifiers, &categories, &stations);
    let mut used: Vec<Option<usize>> = Vec::new();
    for (l, t) in order.lines.iter().zip(targets) {
        if l.kitchen_qty() > 0 && !used.contains(&t) {
            used.push(t);
        }
    }
    match used.as_slice() {
        [one] => stations.label(*one),
        _ => String::new(),
    }
}

/// The late threshold (seconds) from [`KEY_KDS_LATE_MIN`] on an open connection: default 15 min, clamped 3..=120 min.
fn late_secs_conn(conn: &Connection) -> i64 {
    let raw: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", params![KEY_KDS_LATE_MIN], |r| r.get(0))
        .optional()
        .ok()
        .flatten();
    clamp_late_min(raw.and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(DEFAULT_KDS_LATE_MIN)) * 60
}

/// Late threshold in minutes within [`MIN_KDS_LATE_MIN`]..=[`MAX_KDS_LATE_MIN`].
pub fn clamp_late_min(min: i64) -> i64 {
    min.clamp(MIN_KDS_LATE_MIN, MAX_KDS_LATE_MIN)
}

/// Dishes on a ticket for the reports: quantities of the non-modifier lines.
fn ticket_items(lines_json: &str) -> i64 {
    let lines: Vec<PrepLine> = serde_json::from_str(lines_json).unwrap_or_default();
    lines.iter().filter(|l| !l.modifier).map(|l| l.qty.max(0)).sum()
}

/// Queues one [`PREP_TIME_EVENT`] per ticket in `ids` (each just became ready at `now`), inside the caller's
/// transaction. Inert unless the business type is cafe / fast-food and the kitchen screen module is on.
fn queue_prep_times_tx(conn: &Connection, ids: &[String], now: &str) -> DbResult<usize> {
    let f = features_conn(conn);
    if !(f.is_cafe() && f.kds) || ids.is_empty() {
        return Ok(0);
    }
    let late_after_sec = late_secs_conn(conn);
    let ready_t = parse_ts(now).unwrap_or_else(Utc::now);
    let mut n = 0;
    for id in ids {
        let row: Option<(String, i64, String, String, String, String)> = conn
            .query_row(
                "SELECT order_ref, order_no, order_type, station, lines_json, created_at FROM cafe_prep_tickets WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()?;
        let Some((order_ref, order_no, order_type, station, lines_json, created_at)) = row else { continue };
        let sale_id: String = conn
            .query_row("SELECT sale_id FROM cafe_orders WHERE id = ?1", params![order_ref], |r| r.get(0))
            .optional()?
            .unwrap_or_default();
        let payload = PrepTimePayload {
            ticket_id: id.clone(),
            order_ref,
            sale_id,
            order_no,
            order_type,
            station,
            items: ticket_items(&lines_json),
            prep_sec: age_secs(&created_at, &ready_t),
            sent_at: created_at,
            ready_at: now.to_string(),
            late_after_sec,
        };
        crate::db::enqueue_outbox(conn, PREP_TIME_EVENT, id, &payload)?;
        n += 1;
    }
    Ok(n)
}

/// Kitchen preparation times of one day (tickets that reached ready; local, for the kassa's cafe analytics).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PrepSummary {
    pub count: i64,
    pub avg_sec: i64,
    /// 90th percentile (nearest rank).
    pub p90_sec: i64,
    /// Tickets that took at least the late threshold.
    pub late: i64,
    pub late_after_sec: i64,
}

/// Average / p90 / late count of `secs` (pure). Empty = all zero except the threshold.
pub fn summarize_prep(mut secs: Vec<i64>, late_after_sec: i64) -> PrepSummary {
    let mut out = PrepSummary { late_after_sec, ..PrepSummary::default() };
    if secs.is_empty() {
        return out;
    }
    secs.sort_unstable();
    let count = secs.len() as i64;
    let total: i64 = secs.iter().sum();
    out.count = count;
    out.avg_sec = (total + count / 2) / count;
    // nearest rank: ceil(0.9 * n), 1-based
    let rank = ((secs.len() * 9 + 9) / 10).max(1);
    out.p90_sec = secs[rank - 1];
    out.late = secs.iter().filter(|s| **s >= late_after_sec).count() as i64;
    out
}

fn parse_ts(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s.trim()).ok().map(|d| d.with_timezone(&Utc))
}

/// Seconds from `from` to `now` (0 when unparsable or in the future).
fn age_secs(from: &str, now: &DateTime<Utc>) -> i64 {
    parse_ts(from).map(|t| (*now - t).num_seconds().max(0)).unwrap_or(0)
}

/// One kitchen screen card.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct KdsTicket {
    pub id: String,
    pub order_no: i64,
    /// `#12` for a paid order, `STOL 5` for an unpaid table round.
    pub heading: String,
    pub order_type: String,
    pub type_label: String,
    pub table: String,
    /// A later round of the same table ("+ QO'SHIMCHA").
    pub extra: bool,
    pub note: String,
    pub age_sec: i64,
    pub lines: Vec<KdsLine>,
    /// A delivery order (own couriers): the card shows a "YETKAZISH" badge. Omitted from the JSON when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub delivery: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct KdsLine {
    pub i: usize,
    pub name: String,
    pub qty: i64,
    pub note: String,
    pub modifier: bool,
    pub struck: bool,
    /// Combo components (shown smaller under the combo line); omitted from the JSON when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<PrepComponent>,
}

/// A ready ticket in the kitchen screen's "Tayyor" strip.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct KdsReady {
    pub id: String,
    pub heading: String,
    pub age_sec: i64,
    /// Delivery order ("YETKAZISH" mark on the chip). Omitted from the JSON when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub delivery: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct KdsView {
    pub tickets: Vec<KdsTicket>,
    pub ready: Vec<KdsReady>,
    /// Cards cooking at least this long are red ([`KEY_KDS_LATE_MIN`]); amber from two thirds of it.
    pub late_sec: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BoardView {
    /// Order numbers still cooking, ascending.
    pub cooking: Vec<i64>,
    /// Ready order numbers, newest first.
    pub ready: Vec<i64>,
    /// The numbers (cooking or ready) that are delivery orders: the board marks them "YETKAZISH" (no address).
    pub delivery: Vec<i64>,
}

fn heading_of(order_no: i64, table: &str) -> String {
    if order_no > 0 {
        format!("#{order_no}")
    } else if table.trim().is_empty() {
        "STOL".to_string()
    } else {
        format!("STOL {}", table.trim())
    }
}

/// Generates a fresh screen secret (20 hex characters from a random UUID v4 pair).
fn new_secret() -> String {
    crate::db::generate_secret().chars().take(SECRET_CHARS).collect()
}

impl Database {
    /// Stores an unpaid table round (the same record the paper round ticket is built from) as a `cooking` ticket.
    /// Nothing is written when the screens are off or the round has nothing for the kitchen. Returns the ticket id.
    pub fn cafe_prep_add_round(&self, round: &CafeOrderRecord, extra_round: bool) -> DbResult<Option<String>> {
        self.with_conn(|conn| {
            let f = features_conn(conn);
            if !screens_on(&f) {
                return Ok(None);
            }
            let modifiers = modifier_ids_conn(conn)?;
            let lines = ticket_lines(round, &modifiers);
            if lines.is_empty() {
                return Ok(None);
            }
            let station = ticket_station(conn, &f, round, &modifiers);
            Ok(Some(insert_ticket(conn, round, &round.id, extra_round, false, &lines, &station)?))
        })
    }

    /// Kitchen screen data at `now` (RFC3339): cooking tickets (oldest first, not older than [`KDS_MAX_AGE_SECS`])
    /// and the ready strip (newest first, ready for less than [`KDS_READY_SECS`]).
    pub fn cafe_prep_kds(&self, now: &str) -> DbResult<KdsView> {
        let now_t = parse_ts(now).unwrap_or_else(Utc::now);
        self.with_conn(|conn| {
            purge_daily(conn);
            let late_sec = late_secs_conn(conn);
            // Only the last 12 hours are read (index on status, created_at): old rows are never scanned.
            let mut stmt = conn.prepare(
                "SELECT id, order_no, order_type, table_label, extra_round, note, lines_json, struck_json, status,
                        created_at, COALESCE(ready_at, '')
                 FROM cafe_prep_tickets WHERE status IN ('cooking', 'ready') AND created_at >= ?1
                 ORDER BY created_at, rowid",
            )?;
            #[allow(clippy::type_complexity)]
            let rows: Vec<(String, i64, String, String, i64, String, String, String, String, String, String)> = stmt
                .query_map(params![cutoff(&now_t, KDS_MAX_AGE_SECS)], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                        r.get(9)?,
                        r.get(10)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut tickets = Vec::new();
            let mut ready = Vec::new();
            for (id, order_no, order_type, table, extra, note, lines_json, struck_json, status, created_at, ready_at) in rows {
                let age = age_secs(&created_at, &now_t);
                if status == PREP_READY {
                    let since = age_secs(&ready_at, &now_t);
                    if since < KDS_READY_SECS {
                        let delivery = order_type == "delivery";
                        ready.push(KdsReady { id, heading: heading_of(order_no, &table), age_sec: since, delivery });
                    }
                    continue;
                }
                if age > KDS_MAX_AGE_SECS {
                    continue;
                }
                let lines: Vec<PrepLine> = serde_json::from_str(&lines_json).unwrap_or_default();
                let struck: Vec<usize> = serde_json::from_str(&struck_json).unwrap_or_default();
                tickets.push(KdsTicket {
                    delivery: order_type == "delivery",
                    heading: heading_of(order_no, &table),
                    type_label: order_type_label(&order_type).to_string(),
                    id,
                    order_no,
                    order_type,
                    table,
                    extra: extra != 0,
                    note,
                    age_sec: age,
                    lines: lines
                        .into_iter()
                        .enumerate()
                        .map(|(i, l)| KdsLine {
                            i,
                            name: l.name,
                            qty: l.qty,
                            note: l.note,
                            modifier: l.modifier,
                            struck: struck.contains(&i),
                            components: l.components,
                        })
                        .collect(),
                });
            }
            ready.sort_by_key(|r| r.age_sec);
            Ok(KdsView { tickets, ready, late_sec })
        })
    }

    /// Board data at `now`: today's numbered orders (board tickets), per order. Cooking = any ticket cooking; ready =
    /// no ticket cooking, some ready for less than [`BOARD_READY_SECS`]. Served orders are gone.
    pub fn cafe_prep_board(&self, now: &str) -> DbResult<BoardView> {
        let now_t = parse_ts(now).unwrap_or_else(Utc::now);
        let day = order_day_of(&now_t.to_rfc3339());
        self.with_conn(|conn| {
            purge_daily(conn);
            let mut stmt = conn.prepare(
                "SELECT order_ref, order_no, status, COALESCE(ready_at, ''), order_type
                 FROM cafe_prep_tickets
                 WHERE on_board = 1 AND order_no > 0 AND order_day = ?1 AND status IN ('cooking', 'ready')
                       AND created_at >= ?2
                 ORDER BY rowid",
            )?;
            let rows: Vec<(String, i64, String, String, String)> = stmt
                .query_map(params![day, cutoff(&now_t, KDS_MAX_AGE_SECS)], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            // order_ref -> (order_no, any cooking, newest ready age)
            let mut orders: Vec<(String, i64, bool, Option<i64>)> = Vec::new();
            let mut delivery_nos: Vec<i64> = Vec::new();
            for (order_ref, order_no, status, ready_at, order_type) in rows {
                if order_type == "delivery" && !delivery_nos.contains(&order_no) {
                    delivery_nos.push(order_no);
                }
                let idx = match orders.iter().position(|o| o.0 == order_ref) {
                    Some(i) => i,
                    None => {
                        orders.push((order_ref.clone(), order_no, false, None));
                        orders.len() - 1
                    }
                };
                let entry = &mut orders[idx];
                if status == PREP_COOKING {
                    entry.2 = true;
                } else {
                    let since = age_secs(&ready_at, &now_t);
                    entry.3 = Some(entry.3.map_or(since, |s: i64| s.min(since)));
                }
            }
            let mut cooking: Vec<i64> = orders.iter().filter(|o| o.2).map(|o| o.1).collect();
            cooking.sort_unstable();
            cooking.dedup();
            let mut ready: Vec<(i64, i64)> = orders
                .iter()
                .filter(|o| !o.2)
                .filter_map(|o| o.3.filter(|s| *s < BOARD_READY_SECS).map(|s| (s, o.1)))
                .collect();
            ready.sort_unstable();
            let mut ready_nos: Vec<i64> = Vec::with_capacity(ready.len());
            for (_, no) in ready {
                if !ready_nos.contains(&no) {
                    ready_nos.push(no);
                }
            }
            // Only numbers that are on the board right now.
            delivery_nos.retain(|n| cooking.contains(n) || ready_nos.contains(n));
            delivery_nos.sort_unstable();
            Ok(BoardView { cooking, ready: ready_nos, delivery: delivery_nos })
        })
    }

    /// Applies `action` to ONE ticket (kitchen screen). `Served` marks every ready ticket of the same order served
    /// (the customer took the order). `Ok(false)` = not allowed in the current status / no such ticket.
    pub fn cafe_prep_ticket_action(&self, ticket_id: &str, action: PrepAction) -> DbResult<bool> {
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let row: Option<(String, String)> = tx
                .query_row("SELECT status, order_ref FROM cafe_prep_tickets WHERE id = ?1", params![ticket_id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()?;
            let Some((status, order_ref)) = row else { return Ok(false) };
            let Some(next) = next_status(&status, action) else { return Ok(false) };
            if action == PrepAction::Served {
                set_status_where(&tx, "order_ref = ?2 AND status = 'ready'", &order_ref, next, &now)?;
            } else {
                set_status_where(&tx, "id = ?2", ticket_id, next, &now)?;
            }
            if action == PrepAction::Ready {
                queue_prep_times_tx(&tx, &[ticket_id.to_string()], &now)?;
            }
            tx.commit()?;
            Ok(true)
        })
    }

    /// Applies `action` to every ticket of an order (kassa: "Tayyor" / "Berildi" in today's orders). Returns how many
    /// tickets changed.
    pub fn cafe_prep_order_action(&self, order_ref: &str, action: PrepAction) -> DbResult<usize> {
        let now = now_iso();
        let from = match action {
            PrepAction::Ready => PREP_COOKING,
            PrepAction::Undo | PrepAction::Served => PREP_READY,
        };
        let Some(next) = next_status(from, action) else { return Ok(0) };
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let ids: Vec<String> = {
                let mut stmt = tx.prepare("SELECT id FROM cafe_prep_tickets WHERE order_ref = ?1 AND status = ?2")?;
                let rows = stmt.query_map(params![order_ref, from], |r| r.get::<_, String>(0))?;
                rows.collect::<Result<Vec<_>, _>>()?
            };
            let n = tx.execute(
                &format!("UPDATE cafe_prep_tickets SET {} WHERE order_ref = ?2 AND status = ?5", status_sets()),
                params![next, order_ref, now, PREP_READY, from],
            )?;
            if action == PrepAction::Ready {
                queue_prep_times_tx(&tx, &ids, &now)?;
            }
            tx.commit()?;
            Ok(n)
        })
    }

    /// Kitchen preparation times of the Tashkent day of `now` (tickets of that day that reached ready, including the
    /// ones served since). Local; works whenever tickets exist (kitchen screen or board module).
    pub fn cafe_prep_summary_day(&self, now: &str) -> DbResult<PrepSummary> {
        let day = order_day_of(now);
        self.with_conn(|conn| {
            let late_after_sec = late_secs_conn(conn);
            let mut stmt = conn.prepare(
                "SELECT created_at, ready_at FROM cafe_prep_tickets WHERE order_day = ?1 AND ready_at IS NOT NULL",
            )?;
            let rows = stmt.query_map(params![day], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            let mut secs = Vec::new();
            for row in rows {
                let (created, ready) = row?;
                if let Some(t) = parse_ts(&ready) {
                    secs.push(age_secs(&created, &t));
                }
            }
            Ok(summarize_prep(secs, late_after_sec))
        })
    }

    /// The kitchen screen's late threshold in minutes (local setting, default 15).
    pub fn cafe_kds_late_min(&self) -> i64 {
        self.with_conn(|conn| Ok(late_secs_conn(conn) / 60)).unwrap_or(DEFAULT_KDS_LATE_MIN)
    }

    /// Stores the late threshold (clamped to 3..=120 minutes); returns the stored value.
    pub fn cafe_set_kds_late_min(&self, min: i64) -> DbResult<i64> {
        let v = clamp_late_min(min);
        self.set_setting(KEY_KDS_LATE_MIN, &v.to_string())?;
        Ok(v)
    }

    /// Aggregate prep status of an order (paid order id or open table order id).
    pub fn cafe_prep_order_status(&self, order_ref: &str) -> DbResult<PrepStatus> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT status FROM cafe_prep_tickets WHERE order_ref = ?1")?;
            let statuses = stmt.query_map(params![order_ref], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
            Ok(aggregate(statuses.iter().map(String::as_str)))
        })
    }

    /// Strikes / un-strikes line `index` of a cooking ticket. `Ok(false)` = no such cooking ticket or line.
    pub fn cafe_prep_toggle_strike(&self, ticket_id: &str, index: usize) -> DbResult<bool> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let row: Option<(String, String)> = tx
                .query_row(
                    "SELECT lines_json, struck_json FROM cafe_prep_tickets WHERE id = ?1 AND status = 'cooking'",
                    params![ticket_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((lines_json, struck_json)) = row else { return Ok(false) };
            let lines: Vec<PrepLine> = serde_json::from_str(&lines_json).unwrap_or_default();
            if index >= lines.len() {
                return Ok(false);
            }
            let mut struck: Vec<usize> = serde_json::from_str(&struck_json).unwrap_or_default();
            if let Some(pos) = struck.iter().position(|&i| i == index) {
                struck.remove(pos);
            } else {
                struck.push(index);
                struck.sort_unstable();
            }
            let raw = serde_json::to_string(&struck).unwrap_or_else(|_| "[]".into());
            tx.execute("UPDATE cafe_prep_tickets SET struck_json = ?1 WHERE id = ?2", params![raw, ticket_id])?;
            tx.commit()?;
            Ok(true)
        })
    }

    /// The (kitchen screen, board) secrets, generated and stored on first use.
    pub fn cafe_screen_keys(&self) -> DbResult<(String, String)> {
        let get = |key: &str| -> DbResult<String> {
            let v = self.get_setting(key)?.map(|s| s.trim().to_string()).unwrap_or_default();
            if v.is_empty() {
                let fresh = new_secret();
                self.set_setting(key, &fresh)?;
                Ok(fresh)
            } else {
                Ok(v)
            }
        };
        Ok((get(KEY_KDS_SECRET)?, get(KEY_BOARD_SECRET)?))
    }

    /// "Yangi kalit": both secrets replaced (old screen URLs stop working).
    pub fn cafe_screen_keys_regenerate(&self) -> DbResult<(String, String)> {
        let (kds, board) = (new_secret(), new_secret());
        if kds.len() < SECRET_CHARS || board.len() < SECRET_CHARS {
            return Err(DbError::Validation("Kalit yaratib bo'lmadi".into()));
        }
        self.set_setting(KEY_KDS_SECRET, &kds)?;
        self.set_setting(KEY_BOARD_SECRET, &board)?;
        Ok((kds, board))
    }
}

/// SET clause for a status change: params ?1 = new status, ?3 = now, ?4 = 'ready'. `ready_at` is stamped when a
/// ticket becomes ready (cleared on undo), `served_at` when it is served.
fn status_sets() -> &'static str {
    "status = ?1,
     ready_at = CASE WHEN ?1 = ?4 THEN ?3 WHEN ?1 = 'cooking' THEN NULL ELSE ready_at END,
     served_at = CASE WHEN ?1 = 'served' THEN ?3 ELSE served_at END"
}

fn set_status_where(conn: &Connection, filter: &str, key: &str, next: &str, now: &str) -> rusqlite::Result<usize> {
    conn.execute(
        &format!("UPDATE cafe_prep_tickets SET {} WHERE {filter}", status_sets()),
        params![next, key, now, PREP_READY],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::orders::CafeOrderLine;

    fn enable(db: &Database, kds: bool, board: bool) {
        let mut f = CafeFeatures::preset("fastfood");
        f.kds = kds;
        f.order_board = board;
        f.save(db).expect("features");
    }

    fn record(id: &str, order_no: i64, created_at: &str, lines: Vec<CafeOrderLine>) -> CafeOrderRecord {
        CafeOrderRecord {
            id: id.into(),
            sale_id: String::new(),
            order_no,
            order_day: order_day_of(created_at),
            order_type: "takeaway".into(),
            table_label: String::new(),
            note: "tezroq".into(),
            service_charge_uzs: 0,
            kitchen_status: "pending".into(),
            created_at: created_at.into(),
            lines,
            loyalty: None,
            delivery: None,
        }
    }

    fn line(name: &str, qty: i64, to_kitchen: bool, sent: i64) -> CafeOrderLine {
        CafeOrderLine { product_id: format!("p-{name}"), name: name.into(), qty, note: String::new(), to_kitchen, kitchen_sent_qty: sent, components: Vec::new() }
    }

    fn paid(db: &Database, order: &CafeOrderRecord) {
        db.with_conn(|conn| {
            on_paid_order_tx(conn, order, "");
            Ok(())
        })
        .expect("tx");
    }

    #[test]
    fn state_machine_and_aggregate() {
        assert_eq!(next_status(PREP_COOKING, PrepAction::Ready), Some(PREP_READY));
        assert_eq!(next_status(PREP_READY, PrepAction::Undo), Some(PREP_COOKING));
        assert_eq!(next_status(PREP_READY, PrepAction::Served), Some(PREP_SERVED));
        assert_eq!(next_status(PREP_COOKING, PrepAction::Served), None, "served only after ready");
        assert_eq!(next_status(PREP_COOKING, PrepAction::Undo), None);
        assert_eq!(next_status(PREP_SERVED, PrepAction::Ready), None);
        assert_eq!(next_status(PREP_SERVED, PrepAction::Undo), None);
        assert_eq!(aggregate(Vec::<&str>::new()), PrepStatus::New);
        assert_eq!(aggregate(["ready", "cooking"]), PrepStatus::Cooking);
        assert_eq!(aggregate(["served", "ready"]), PrepStatus::Ready);
        assert_eq!(aggregate(["served"]), PrepStatus::Served);
        assert_eq!(PrepStatus::Ready.code(), 2);
    }

    #[test]
    fn modifier_options_are_flagged_like_the_paper_ticket() {
        let o = record("o", 1, "2030-01-02T08:00:00Z", vec![line("Burger", 1, true, 0), line("Pishloq", 1, true, 0)]);
        let mods: HashSet<String> = HashSet::from(["p-Pishloq".to_string()]);
        let lines = ticket_lines(&o, &mods);
        assert_eq!(lines.iter().map(|l| l.modifier).collect::<Vec<_>>(), vec![false, true]);
    }

    #[test]
    fn combo_components_follow_the_line_like_the_paper_ticket() {
        use crate::cafe::combos::ComboComponentLine;
        let comp = |name: &str, qty: i64| ComboComponentLine { product_id: format!("p-{name}"), name: name.into(), qty };
        let mut combo = line("Kombo 1", 3, true, 1);
        combo.components = vec![comp("Burger", 1), comp(" Cola ", 2)];
        let o = record("o", 1, "2030-01-02T08:00:00Z", vec![combo, line("Lavash", 1, true, 0)]);
        let lines = ticket_lines(&o, &HashSet::new());
        // 2 combos still to cook: 2 burgers, 4 colas (same numbers as kitchen_component_line)
        assert_eq!(
            lines[0].components,
            vec![PrepComponent { name: "Burger".into(), qty: 2 }, PrepComponent { name: "Cola".into(), qty: 4 }]
        );
        assert!(lines[1].components.is_empty());
        // stored JSON of a plain line is unchanged (no `components` key)
        let raw = serde_json::to_value(&lines[1]).unwrap();
        assert!(raw.get("components").is_none());
        let old: PrepLine = serde_json::from_str(r#"{"name":"Somsa","qty":1}"#).unwrap();
        assert!(old.components.is_empty(), "tickets stored before combos still load");
    }

    #[test]
    fn combo_components_reach_the_kitchen_screen_for_paid_orders_and_table_rounds() {
        use crate::cafe::combos::ComboComponentLine;
        let db = Database::open_in_memory().unwrap();
        enable(&db, true, true);
        let now = now_iso();
        let comps = vec![ComboComponentLine { product_id: "p-b".into(), name: "Burger".into(), qty: 1 }];
        let mut combo = line("Kombo", 2, true, 0);
        combo.components = comps.clone();
        paid(&db, &record("o1", 5, &now, vec![combo.clone()]));
        let mut round = record("open-1", 0, &now, vec![combo]);
        round.table_label = "3".into();
        db.cafe_prep_add_round(&round, false).unwrap().expect("round ticket");
        let view = db.cafe_prep_kds(&now).unwrap();
        assert_eq!(view.tickets.len(), 2);
        for t in &view.tickets {
            assert_eq!(t.lines[0].components, vec![PrepComponent { name: "Burger".into(), qty: 2 }], "{}", t.heading);
            let json = serde_json::to_value(&t.lines[0]).unwrap();
            assert_eq!(json["components"][0]["qty"], 2);
        }
    }

    #[test]
    fn delivery_orders_get_the_yetkazish_badge_on_both_screens() {
        let db = Database::open_in_memory().unwrap();
        enable(&db, true, true);
        let now = now_iso();
        let mut d = record("d1", 12, &now, vec![line("Lavash", 1, true, 0)]);
        d.order_type = "delivery".into();
        paid(&db, &d);
        paid(&db, &record("t1", 13, &now, vec![line("Burger", 1, true, 0)]));
        let view = db.cafe_prep_kds(&now).unwrap();
        let flags: Vec<(String, bool)> = view.tickets.iter().map(|t| (t.heading.clone(), t.delivery)).collect();
        assert_eq!(flags, vec![("#12".to_string(), true), ("#13".to_string(), false)]);
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(json["tickets"][0]["delivery"], true);
        assert!(json["tickets"][1].get("delivery").is_none(), "other orders: JSON unchanged");
        assert_eq!(db.cafe_prep_board(&now).unwrap(), BoardView { cooking: vec![12, 13], ready: vec![], delivery: vec![12] });

        let id = view.tickets[0].id.clone();
        assert!(db.cafe_prep_ticket_action(&id, PrepAction::Ready).unwrap());
        let later = now_iso();
        let ready = db.cafe_prep_kds(&later).unwrap().ready;
        assert_eq!((ready[0].heading.as_str(), ready[0].delivery), ("#12", true));
        assert_eq!(db.cafe_prep_board(&later).unwrap(), BoardView { cooking: vec![13], ready: vec![12], delivery: vec![12] });
        assert!(db.cafe_prep_ticket_action(&id, PrepAction::Served).unwrap());
        assert_eq!(db.cafe_prep_board(&now_iso()).unwrap().delivery, Vec::<i64>::new(), "served: off the board");
    }

    #[test]
    fn nothing_is_written_while_the_screens_are_off() {
        let db = Database::open_in_memory().unwrap();
        let o = record("o1", 1, &now_iso(), vec![line("Lavash", 2, true, 0)]);
        paid(&db, &o);
        assert_eq!(db.cafe_prep_order_status("o1").unwrap(), PrepStatus::New, "shop: inert");
        let mut f = CafeFeatures::preset("fastfood");
        f.save(&db).unwrap();
        paid(&db, &o);
        assert_eq!(db.cafe_prep_order_status("o1").unwrap(), PrepStatus::New, "modules off: inert");
        assert_eq!(db.cafe_prep_add_round(&o, false).unwrap(), None);
        f.kds = true;
        f.business_type = "shop".into();
        f.save(&db).unwrap();
        paid(&db, &o);
        assert_eq!(db.cafe_prep_order_status("o1").unwrap(), PrepStatus::New, "shop with the flag left on: inert");
    }

    #[test]
    fn paid_order_ticket_matches_the_paper_ticket_and_moves_through_states() {
        let db = Database::open_in_memory().unwrap();
        enable(&db, true, true);
        let now = now_iso();
        let mut lavash = line("Lavash", 3, true, 1);
        lavash.note = "piyozsiz".into();
        let o = record("o1", 7, &now, vec![lavash, line("Cola", 1, false, 0), line("Pishloq", 1, true, 0)]);
        paid(&db, &o);
        assert_eq!(db.cafe_prep_order_status("o1").unwrap(), PrepStatus::Cooking);

        let view = db.cafe_prep_kds(&now).unwrap();
        assert_eq!(view.tickets.len(), 1);
        let t = &view.tickets[0];
        assert_eq!((t.heading.as_str(), t.type_label.as_str(), t.extra, t.note.as_str()), ("#7", "OLIB KETISH", true, "tezroq"));
        let shown: Vec<(&str, i64)> = t.lines.iter().map(|l| (l.name.as_str(), l.qty)).collect();
        assert_eq!(shown, vec![("Lavash", 2), ("Pishloq", 1)], "unsent remainder only, no drinks");
        assert_eq!(t.lines[0].note, "piyozsiz");
        assert_eq!(db.cafe_prep_board(&now).unwrap(), BoardView { cooking: vec![7], ready: vec![], delivery: vec![] });

        // strike a line, then un-strike; out of range refused
        assert!(db.cafe_prep_toggle_strike(&t.id, 1).unwrap());
        assert!(db.cafe_prep_kds(&now).unwrap().tickets[0].lines[1].struck);
        assert!(db.cafe_prep_toggle_strike(&t.id, 1).unwrap());
        assert!(!db.cafe_prep_kds(&now).unwrap().tickets[0].lines[1].struck);
        assert!(!db.cafe_prep_toggle_strike(&t.id, 9).unwrap());

        // served before ready is refused
        assert!(!db.cafe_prep_ticket_action(&t.id, PrepAction::Served).unwrap());
        assert!(db.cafe_prep_ticket_action(&t.id, PrepAction::Ready).unwrap());
        assert!(!db.cafe_prep_toggle_strike(&t.id, 0).unwrap(), "only cooking tickets are struck");
        let later = now_iso();
        let view = db.cafe_prep_kds(&later).unwrap();
        assert!(view.tickets.is_empty());
        assert_eq!(view.ready.len(), 1);
        assert_eq!(view.ready[0].heading, "#7");
        assert_eq!(db.cafe_prep_board(&later).unwrap(), BoardView { cooking: vec![], ready: vec![7], delivery: vec![] });
        assert_eq!(db.cafe_prep_order_status("o1").unwrap(), PrepStatus::Ready);

        // undo, ready again, then served: gone everywhere
        assert!(db.cafe_prep_ticket_action(&t.id, PrepAction::Undo).unwrap());
        assert_eq!(db.cafe_prep_board(&later).unwrap().cooking, vec![7]);
        assert!(db.cafe_prep_ticket_action(&t.id, PrepAction::Ready).unwrap());
        assert!(db.cafe_prep_ticket_action(&t.id, PrepAction::Served).unwrap());
        assert_eq!(db.cafe_prep_order_status("o1").unwrap(), PrepStatus::Served);
        let view = db.cafe_prep_kds(&later).unwrap();
        assert!(view.tickets.is_empty() && view.ready.is_empty());
        assert_eq!(db.cafe_prep_board(&later).unwrap(), BoardView { cooking: vec![], ready: vec![], delivery: vec![] });
        assert!(!db.cafe_prep_ticket_action("nope", PrepAction::Ready).unwrap());
    }

    #[test]
    fn ready_numbers_leave_the_board_after_a_few_minutes() {
        let db = Database::open_in_memory().unwrap();
        enable(&db, false, true);
        let now = Utc::now();
        let o = record("o2", 3, &now.to_rfc3339(), vec![line("Burger", 1, true, 0)]);
        paid(&db, &o);
        assert_eq!(db.cafe_prep_order_action("o2", PrepAction::Ready).unwrap(), 1, "kassa: Tayyor");
        let soon = (now + chrono::Duration::seconds(60)).to_rfc3339();
        assert_eq!(db.cafe_prep_board(&soon).unwrap().ready, vec![3]);
        let late = (now + chrono::Duration::seconds(BOARD_READY_SECS + 60)).to_rfc3339();
        assert!(db.cafe_prep_board(&late).unwrap().ready.is_empty());
        assert_eq!(db.cafe_prep_order_status("o2").unwrap(), PrepStatus::Ready, "still ready until served");
        assert_eq!(db.cafe_prep_order_action("o2", PrepAction::Served).unwrap(), 1, "kassa: Berildi");
        assert_eq!(db.cafe_prep_order_action("o2", PrepAction::Served).unwrap(), 0);
        // drinks-only order: no ticket at all
        paid(&db, &record("o3", 4, &now.to_rfc3339(), vec![line("Cola", 2, false, 0)]));
        assert_eq!(db.cafe_prep_order_status("o3").unwrap(), PrepStatus::New);
    }

    #[test]
    fn table_rounds_are_cards_and_get_linked_to_the_paid_order() {
        let db = Database::open_in_memory().unwrap();
        enable(&db, true, true);
        let now = now_iso();
        let mut round = record("open-1", 0, &now, vec![line("Shashlik", 4, true, 0)]);
        round.table_label = "5".into();
        round.order_type = "dine_in".into();
        let first = db.cafe_prep_add_round(&round, false).unwrap().expect("ticket");
        let mut round2 = round.clone();
        round2.lines = vec![line("Shashlik", 6, true, 4)];
        db.cafe_prep_add_round(&round2, true).unwrap().expect("second round");
        let view = db.cafe_prep_kds(&now).unwrap();
        assert_eq!(view.tickets.len(), 2, "every round is its own card");
        assert_eq!((view.tickets[0].heading.as_str(), view.tickets[0].extra), ("STOL 5", false));
        assert_eq!((view.tickets[1].lines[0].qty, view.tickets[1].extra), (2, true));
        assert!(db.cafe_prep_board(&now).unwrap().cooking.is_empty(), "unpaid table rounds have no number");
        assert!(db.cafe_prep_ticket_action(&first, PrepAction::Ready).unwrap());

        // paid with nothing new for the kitchen: rounds re-linked, no new ticket, not on the board
        let paid_order = record("paid-1", 9, &now, vec![line("Shashlik", 6, true, 6)]);
        db.with_conn(|conn| {
            on_paid_order_tx(conn, &paid_order, "open-1");
            Ok(())
        })
        .unwrap();
        assert_eq!(db.cafe_prep_order_status("open-1").unwrap(), PrepStatus::New);
        assert_eq!(db.cafe_prep_order_status("paid-1").unwrap(), PrepStatus::Cooking);
        assert!(db.cafe_prep_board(&now).unwrap().cooking.is_empty());
        assert_eq!(db.cafe_prep_order_action("paid-1", PrepAction::Ready).unwrap(), 1);
        assert_eq!(db.cafe_prep_order_action("paid-1", PrepAction::Served).unwrap(), 2);
    }

    #[test]
    fn old_tickets_drop_off_the_kitchen_screen() {
        let db = Database::open_in_memory().unwrap();
        enable(&db, true, false);
        let now = Utc::now();
        let then = now - chrono::Duration::seconds(KDS_MAX_AGE_SECS + 10);
        paid(&db, &record("o-old", 1, &then.to_rfc3339(), vec![line("Somsa", 1, true, 0)]));
        assert!(db.cafe_prep_kds(&now.to_rfc3339()).unwrap().tickets.is_empty());
        let recent = now - chrono::Duration::seconds(125);
        paid(&db, &record("o-new", 2, &recent.to_rfc3339(), vec![line("Somsa", 1, true, 0)]));
        let view = db.cafe_prep_kds(&now.to_rfc3339()).unwrap();
        assert_eq!(view.tickets.len(), 1);
        assert_eq!(view.tickets[0].age_sec, 125, "age is computed by the kassa, not the tablet clock");
    }

    #[test]
    fn forgotten_tickets_are_closed_and_old_ones_deleted() {
        let db = Database::open_in_memory().unwrap();
        enable(&db, true, true);
        let now = Utc::now();
        let ago = |secs: i64| (now - chrono::Duration::seconds(secs)).to_rfc3339();
        paid(&db, &record("fresh", 1, &ago(60), vec![line("Somsa", 1, true, 0)]));
        paid(&db, &record("stale", 2, &ago(KDS_MAX_AGE_SECS + 60), vec![line("Somsa", 1, true, 0)]));
        paid(&db, &record("ancient", 3, &ago(PREP_KEEP_SECS + 60), vec![line("Somsa", 1, true, 0)]));
        let run = || db.with_conn(|c| Ok(purge_old_tickets(c, &now.to_rfc3339())?)).unwrap();
        assert_eq!(run(), (2, 1), "stale + ancient closed, ancient deleted");
        assert_eq!(db.cafe_prep_order_status("fresh").unwrap(), PrepStatus::Cooking);
        assert_eq!(db.cafe_prep_order_status("stale").unwrap(), PrepStatus::Served);
        assert_eq!(db.cafe_prep_order_status("ancient").unwrap(), PrepStatus::New, "row gone");
        assert_eq!(run(), (0, 0), "idempotent");
        let view = db.cafe_prep_kds(&now.to_rfc3339()).unwrap();
        assert_eq!(view.tickets.len(), 1);
        assert_eq!(view.tickets[0].order_no, 1);
    }

    #[test]
    fn cancelled_table_rounds_leave_the_screen_and_moved_ones_show_the_new_table() {
        use crate::cafe::open_orders::CafeTableInput;
        let db = Database::open_in_memory().unwrap();
        enable(&db, true, false);
        let t5 = db.cafe_table_upsert(&CafeTableInput { label: "5".into(), seats: 4, ..Default::default() }).unwrap();
        let t6 = db.cafe_table_upsert(&CafeTableInput { label: "6".into(), seats: 4, ..Default::default() }).unwrap();
        let o = db.cafe_open_order_create(&t5.id, "").unwrap();
        let now = now_iso();
        let mut round = record(&o.id, 0, &now, vec![line("Shashlik", 2, true, 0)]);
        round.table_label = "5".into();
        round.order_type = "dine_in".into();
        db.cafe_prep_add_round(&round, false).unwrap().expect("ticket");
        assert_eq!(db.cafe_prep_kds(&now).unwrap().tickets[0].heading, "STOL 5");

        db.cafe_open_order_move(&o.id, &t6.id).unwrap();
        let view = db.cafe_prep_kds(&now).unwrap();
        assert_eq!((view.tickets[0].heading.as_str(), view.tickets[0].table.as_str()), ("STOL 6", "6"));

        db.cafe_open_order_cancel(&o.id, "mijoz ketdi").unwrap();
        assert!(db.cafe_prep_kds(&now).unwrap().tickets.is_empty(), "a cancelled table is not cooked");
        assert_eq!(db.cafe_prep_order_status(&o.id).unwrap(), PrepStatus::Served);
    }

    #[test]
    fn screen_keys_are_created_once_and_regenerated() {
        let db = Database::open_in_memory().unwrap();
        let (k1, b1) = db.cafe_screen_keys().unwrap();
        assert_eq!((k1.len(), b1.len()), (SECRET_CHARS, SECRET_CHARS));
        assert_ne!(k1, b1, "the board (read-only) has its own key");
        assert_eq!(db.cafe_screen_keys().unwrap(), (k1.clone(), b1.clone()));
        let (k2, b2) = db.cafe_screen_keys_regenerate().unwrap();
        assert!(k2 != k1 && b2 != b1);
        assert_eq!(db.cafe_screen_keys().unwrap(), (k2, b2));
    }

    fn prep_events(db: &Database) -> Vec<PrepTimePayload> {
        db.with_conn(|conn| {
            let mut stmt =
                conn.prepare("SELECT payload FROM sync_outbox WHERE event_type = ?1 ORDER BY rowid")?;
            let rows = stmt.query_map(params![PREP_TIME_EVENT], |r| r.get::<_, String>(0))?;
            let mut out = Vec::new();
            for raw in rows {
                out.push(serde_json::from_str::<PrepTimePayload>(&raw?).expect("payload"));
            }
            Ok(out)
        })
        .unwrap()
    }

    #[test]
    fn summarize_prep_average_p90_and_late() {
        assert_eq!(summarize_prep(vec![], 900), PrepSummary { late_after_sec: 900, ..PrepSummary::default() });
        let s = summarize_prep(vec![600, 60, 120, 1200, 300, 180, 240, 420, 480, 960], 900);
        assert_eq!(s.count, 10);
        assert_eq!(s.avg_sec, 456, "4560 / 10");
        assert_eq!(s.p90_sec, 960, "nearest rank 9 of 10");
        assert_eq!(s.late, 2, "960 and 1200 are at least 15 min");
        assert_eq!(summarize_prep(vec![500], 900).p90_sec, 500);
        assert_eq!(summarize_prep(vec![900], 900).late, 1, "exactly the threshold counts as late");
        assert_eq!(clamp_late_min(0), MIN_KDS_LATE_MIN);
        assert_eq!(clamp_late_min(999), MAX_KDS_LATE_MIN);
        assert_eq!(ticket_items(r#"[{"name":"Burger","qty":2},{"name":"Pishloq","qty":1,"modifier":true},{"name":"Lavash","qty":1}]"#), 3);
        assert_eq!(ticket_items("broken"), 0);
    }

    #[test]
    fn ready_queues_one_prep_time_event_per_ticket_while_the_kitchen_screen_is_on() {
        let db = Database::open_in_memory().unwrap();
        enable(&db, true, true);
        let sent = Utc::now() - chrono::Duration::seconds(400);
        let o = record("o1", 7, &sent.to_rfc3339(), vec![line("Lavash", 2, true, 0), line("Pishloq", 1, true, 0)]);
        paid(&db, &o);
        let id = db.cafe_prep_kds(&now_iso()).unwrap().tickets[0].id.clone();
        assert!(prep_events(&db).is_empty(), "nothing queued while cooking");
        assert!(db.cafe_prep_ticket_action(&id, PrepAction::Ready).unwrap());
        let ev = prep_events(&db);
        assert_eq!(ev.len(), 1);
        let e = &ev[0];
        assert_eq!((e.ticket_id.as_str(), e.order_ref.as_str(), e.order_no, e.order_type.as_str()), (id.as_str(), "o1", 7, "takeaway"));
        assert_eq!(e.items, 3, "no modifier products configured: every line counts");
        assert_eq!(e.station, "", "stations module off");
        assert!((400..=405).contains(&e.prep_sec), "{}", e.prep_sec);
        assert_eq!(e.late_after_sec, DEFAULT_KDS_LATE_MIN * 60);
        assert_eq!(e.sent_at, sent.to_rfc3339());
        assert!(parse_ts(&e.ready_at).is_some());

        // undo + ready again: a newer event for the same ticket; served queues nothing
        assert!(db.cafe_prep_ticket_action(&id, PrepAction::Undo).unwrap());
        assert_eq!(prep_events(&db).len(), 1, "undo queues nothing");
        assert!(db.cafe_prep_ticket_action(&id, PrepAction::Ready).unwrap());
        assert!(db.cafe_prep_ticket_action(&id, PrepAction::Served).unwrap());
        let ev = prep_events(&db);
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[1].ticket_id, id);

        // kassa "Tayyor" on an order with two tickets: one event each
        let mut round = record("open-9", 0, &now_iso(), vec![line("Shashlik", 4, true, 0)]);
        round.table_label = "2".into();
        db.cafe_prep_add_round(&round, false).unwrap().expect("t1");
        db.cafe_prep_add_round(&round, true).unwrap().expect("t2");
        db.cafe_set_kds_late_min(20).unwrap();
        assert_eq!(db.cafe_prep_order_action("open-9", PrepAction::Ready).unwrap(), 2);
        let ev = prep_events(&db);
        assert_eq!(ev.len(), 4);
        assert!(ev[2..].iter().all(|e| e.order_ref == "open-9" && e.sale_id.is_empty() && e.items == 4 && e.late_after_sec == 1200));
        assert_eq!(db.cafe_prep_order_action("open-9", PrepAction::Ready).unwrap(), 0);
        assert_eq!(prep_events(&db).len(), 4, "nothing changed, nothing queued");
    }

    #[test]
    fn no_prep_time_events_without_the_kitchen_screen_module() {
        let db = Database::open_in_memory().unwrap();
        enable(&db, false, true); // board only: the kassa taps "Tayyor"
        paid(&db, &record("o1", 1, &now_iso(), vec![line("Burger", 1, true, 0)]));
        assert_eq!(db.cafe_prep_order_action("o1", PrepAction::Ready).unwrap(), 1);
        assert!(prep_events(&db).is_empty());
        // local summary still works (times are stamped either way)
        let s = db.cafe_prep_summary_day(&now_iso()).unwrap();
        assert_eq!(s.count, 1);
    }

    #[test]
    fn day_summary_counts_ready_tickets_of_today_including_served_ones() {
        let db = Database::open_in_memory().unwrap();
        enable(&db, true, false);
        db.cafe_set_kds_late_min(10).unwrap();
        let now = Utc::now();
        let ago = |secs: i64| (now - chrono::Duration::seconds(secs)).to_rfc3339();
        // created_at is the order time; ready is stamped now, so prep = age
        paid(&db, &record("a", 1, &ago(300), vec![line("Somsa", 1, true, 0)]));
        paid(&db, &record("b", 2, &ago(900), vec![line("Somsa", 1, true, 0)]));
        paid(&db, &record("c", 3, &ago(60), vec![line("Somsa", 1, true, 0)]));
        assert_eq!(db.cafe_prep_summary_day(&now.to_rfc3339()).unwrap().count, 0, "none ready yet");
        db.cafe_prep_order_action("a", PrepAction::Ready).unwrap();
        db.cafe_prep_order_action("b", PrepAction::Ready).unwrap();
        db.cafe_prep_order_action("b", PrepAction::Served).unwrap();
        let s = db.cafe_prep_summary_day(&now_iso()).unwrap();
        assert_eq!(s.count, 2, "c still cooking");
        assert!((600..=605).contains(&s.avg_sec), "{}", s.avg_sec);
        assert_eq!(s.late, 1, "b took 15 min, threshold 10");
        assert_eq!(s.late_after_sec, 600);
        assert_eq!(db.cafe_prep_kds(&now_iso()).unwrap().late_sec, 600, "the kitchen screen uses the same threshold");
        assert_eq!(db.cafe_kds_late_min(), 10);
        assert_eq!(db.cafe_set_kds_late_min(1).unwrap(), MIN_KDS_LATE_MIN);
    }

    #[test]
    fn ticket_station_is_the_single_station_of_its_dishes() {
        use crate::cafe::stations::{KitchenStation, KitchenStations};
        use crate::db::products::UpsertProductInput;
        let db = Database::open_in_memory().unwrap();
        let mut f = CafeFeatures::preset("fastfood");
        f.kds = true;
        f.kitchen_stations = true;
        f.save(&db).unwrap();
        KitchenStations {
            stations: vec![KitchenStation {
                name: "Gril".into(),
                printer_name: "XP-80".into(),
                categories: vec!["Grill".into()],
                ..Default::default()
            }],
        }
        .save(&db)
        .unwrap();
        let mk = |name: &str, barcode: &str, category: &str| {
            db.upsert_product(UpsertProductInput {
                id: None,
                name: name.into(),
                barcode: barcode.into(),
                pack_barcode: None,
                category: category.into(),
                pack_qty: 1,
                stock_qty: 10,
                min_stock_qty: 0,
                cost_price: 1_000,
                sale_price: 2_000,
                pack_sale_price: None,
                is_marked: false,
            })
            .unwrap()
            .id
        };
        let kebab = mk("Kabob", "4780000009101", "Grill");
        let soup = mk("Sho'rva", "4780000009102", "Suyuq");
        let l = |pid: &str| CafeOrderLine { product_id: pid.into(), name: pid.into(), qty: 1, note: String::new(), to_kitchen: true, kitchen_sent_qty: 0, components: Vec::new() };
        let now = now_iso();
        let station_of = |order: &CafeOrderRecord| {
            let f = CafeFeatures::load(&db);
            db.with_conn(|conn| Ok(ticket_station(conn, &f, order, &HashSet::new()))).unwrap()
        };
        assert_eq!(station_of(&record("g", 1, &now, vec![l(&kebab), l(&kebab)])), "Gril");
        assert_eq!(station_of(&record("s", 2, &now, vec![l(&soup)])), crate::cafe::stations::DEFAULT_LABEL);
        assert_eq!(station_of(&record("m", 3, &now, vec![l(&kebab), l(&soup)])), "", "mixed ticket");
        // stored on the ticket and sent with the event
        paid(&db, &record("g", 1, &now, vec![l(&kebab)]));
        db.cafe_prep_order_action("g", PrepAction::Ready).unwrap();
        assert_eq!(prep_events(&db)[0].station, "Gril");
    }

    #[test]
    fn a_table_round_goes_to_the_screen_when_there_is_no_kitchen_printer() {
        use crate::cafe::kitchen::{send_open_order_round, RoundResult};
        use crate::cafe::open_orders::{unsent_lines, CafeTableInput, OpenOrderLineInput};
        use crate::db::products::UpsertProductInput;
        let db = Database::open_in_memory().unwrap();
        enable(&db, true, false);
        let t = db.cafe_table_upsert(&CafeTableInput { label: "4".into(), seats: 4, ..Default::default() }).unwrap();
        let pid = db
            .upsert_product(UpsertProductInput {
                id: None,
                name: "Lag'mon".into(),
                barcode: "4780000009001".into(),
                pack_barcode: None,
                category: "Taomlar".into(),
                pack_qty: 1,
                stock_qty: 10,
                min_stock_qty: 0,
                cost_price: 10_000,
                sale_price: 25_000,
                pack_sale_price: None,
                is_marked: false,
            })
            .unwrap()
            .id;
        let o = db.cafe_open_order_create(&t.id, "").unwrap();
        db.cafe_open_order_save_lines(&o.id, &[OpenOrderLineInput { product_id: pid, qty: 2, ..Default::default() }]).unwrap();
        let f = CafeFeatures::load(&db);
        assert_eq!(send_open_order_round(&db, &f, &o.id, "Ali"), RoundResult::ToScreen { record_err: None });
        assert!(unsent_lines(&db.cafe_open_order(&o.id).unwrap().unwrap()).is_empty(), "recorded as sent");
        let view = db.cafe_prep_kds(&now_iso()).unwrap();
        assert_eq!(view.tickets.len(), 1);
        assert_eq!((view.tickets[0].heading.as_str(), view.tickets[0].lines[0].qty), ("STOL 4", 2));
        assert_eq!(send_open_order_round(&db, &f, &o.id, "Ali"), RoundResult::Nothing, "never twice");

        // kitchen screen off, board on, no printer: not configured as before
        let mut f2 = f.clone();
        f2.kds = false;
        f2.order_board = true;
        assert_eq!(send_open_order_round(&db, &f2, &o.id, "Ali"), RoundResult::Nothing);
    }
}
