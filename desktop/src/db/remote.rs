//! Sync protocol v2 (desktop side): shop credentials, kassa number and applying remote events.
//!
//! Every event pulled from the server is applied in ONE SQLite transaction together with its id in
//! `applied_remote_events` and the advanced cursor, so a crash can neither lose nor double-apply it.
//! Applied events are never written to `sync_outbox` (no echo back to the server).
use super::*;
use rusqlite::{Connection, ErrorCode};
use serde_json::Value;

pub const SETTING_PULL_CURSOR: &str = "sync_pull_cursor";
pub const SETTING_KASSA_NO: &str = "kassa_no";
pub const SETTING_SHOP_ID: &str = "shop_id";
pub const SETTING_SHOP_TOKEN: &str = "shop_sync_token";
/// `account` once the owner linked this kassa to a shop of their website account (device onboarding). The license
/// replies then no longer replace `shop_id` / `shop_sync_token` (they would point back at the per-machine trial shop).
pub const SETTING_SHOP_BINDING: &str = "shop_binding";
/// `true` while the kassa runs in Demo rejim (local demo data; nothing is sent to the server).
pub const SETTING_DEMO_MODE: &str = "demo_mode";
pub const MAX_KASSA_NO: i64 = 99;
/// `pending` while an own-event recovery pass is armed, `done` after it (see `apply_remote_event_mode`).
pub const SETTING_OWN_RECOVERY: &str = "own_recovery";

/// A timestamp taken from a remote event, safe to store: empty or in the future (beyond a 5 minute skew allowance)
/// becomes `now`. Unparseable text is kept as it was (the license anchor ignores it as well).
pub(crate) fn clamp_remote_timestamp(raw: &str, now_rfc3339: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return now_rfc3339.to_string();
    }
    match (
        chrono::DateTime::parse_from_rfc3339(raw),
        chrono::DateTime::parse_from_rfc3339(now_rfc3339),
    ) {
        (Ok(t), Ok(now)) if t.timestamp() > now.timestamp() + 300 => now_rfc3339.to_string(),
        _ => raw.to_string(),
    }
}

/// `K<n>-<local receipt number>` as shown on receipts, in lists and in refund messages.
pub fn format_receipt_no(kassa_no: i64, receipt_number: i64) -> String {
    format!("K{kassa_no}-{receipt_number}")
}

fn parse_kassa_no(raw: Option<String>) -> i64 {
    raw.and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|n| (1..=MAX_KASSA_NO).contains(n))
        .unwrap_or(1)
}

/// Same lookup as [`Database::kassa_no`] for code that already holds a connection/transaction.
pub fn kassa_no_conn(conn: &Connection) -> i64 {
    let raw: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", params![SETTING_KASSA_NO], |r| r.get(0))
        .optional()
        .ok()
        .flatten();
    parse_kassa_no(raw)
}

/// Queues a sale/refund for the cloud; the payload carries this kassa's number next to the local receipt number.
pub(crate) fn enqueue_sale(tx: &rusqlite::Connection, record: &crate::db::sales::SaleRecord) -> DbResult<()> {
    enqueue_sale_approved(tx, record, None)
}

/// Same as [`enqueue_sale`]; a refund also carries the optional `approved_by` (the owner who allowed it). Old
/// readers ignore the extra key; sales and refunds without an approver look exactly as before.
pub(crate) fn enqueue_sale_approved(
    tx: &rusqlite::Connection,
    record: &crate::db::sales::SaleRecord,
    approved_by: Option<&str>,
) -> DbResult<()> {
    enqueue_refund_linked(tx, record, approved_by, None)
}

/// Same as [`enqueue_sale_approved`]; a refund of a CAFE sale also carries the optional `refund_of_sale_id` (the sale
/// it reverses) so the server can net refunded orders out of the cafe analytics. `None` / empty = key absent, so shop
/// refunds and sales look exactly as before.
pub(crate) fn enqueue_refund_linked(
    tx: &rusqlite::Connection,
    record: &crate::db::sales::SaleRecord,
    approved_by: Option<&str>,
    refund_of_sale_id: Option<&str>,
) -> DbResult<()> {
    let mut payload = serde_json::to_value(record)?;
    if let Some(obj) = payload.as_object_mut() {
        if let Some(name) = approved_by.map(str::trim).filter(|n| !n.is_empty()) {
            obj.insert("approved_by".into(), Value::from(name));
        }
        if let Some(orig) = refund_of_sale_id.map(str::trim).filter(|id| !id.is_empty() && record.is_refund) {
            obj.insert("refund_of_sale_id".into(), Value::from(orig));
        }
        // The number the receipt was issued under (changing the setting later must not relabel it).
        let k = if record.kassa_no > 0 { record.kassa_no } else { kassa_no_conn(tx) };
        obj.insert("kassa_no".into(), Value::from(k));
    }
    enqueue_outbox(tx, "sale", &record.id, &payload)
}

/// One event of a `GET /api/v1/sync/pull` page.
#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)]
pub struct RemoteEvent {
    #[serde(default)]
    pub seq: i64,
    pub event_id: String,
    #[serde(default)]
    pub device_id: String,
    pub event_type: String,
    #[serde(default)]
    pub entity_id: String,
    #[serde(default)]
    pub payload: Value,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RemoteOutcome {
    Applied {
        catalog_changed: bool,
        /// Operator-visible problems (WARN crash-log material), e.g. barcode clashes.
        warnings: Vec<String>,
    },
    /// Already applied earlier (pull replay, or it arrived over the LAN first).
    Duplicate,
    /// Unknown/ignored type or our own event: recorded as applied, nothing changed.
    Ignored,
    /// Payload unusable: recorded as applied so the cursor is never blocked by it.
    Malformed(String),
    /// Refers to a product this kassa does not know yet: stored in `deferred_remote_events` and retried later
    /// (after every product update and at the start of each pull cycle).
    Deferred,
}

impl Database {
    pub fn kassa_no(&self) -> i64 {
        parse_kassa_no(self.get_setting(SETTING_KASSA_NO).ok().flatten())
    }

    /// Token for cloud/LAN sync: the shop token handed out by the license server, else the legacy per-install one.
    pub fn effective_sync_token(&self) -> String {
        let shop = self.get_setting(SETTING_SHOP_TOKEN).ok().flatten().unwrap_or_default();
        if !shop.trim().is_empty() {
            return shop.trim().to_string();
        }
        self.get_setting("sync_token").ok().flatten().unwrap_or_default().trim().to_string()
    }

    /// True when this kassa has a shop sync token, i.e. the pull loop replays other kassas' stock deltas.
    pub fn pull_enabled(&self) -> bool {
        self.get_setting(SETTING_SHOP_TOKEN).ok().flatten().is_some_and(|t| !t.trim().is_empty())
    }

    /// Merges the server's catalog snapshot (`GET /products`). With pull active, stock is delta-driven only:
    /// a snapshot can be older or newer than the deltas still to be pulled, so it must never touch the stock of an
    /// existing product and unknown products start at 0 (their history arrives through pull replay) - otherwise a
    /// delta already contained in the snapshot would be counted twice. Without a shop token (legacy single-kassa
    /// setups with no pull) the snapshot stays authoritative for stock.
    pub fn merge_catalog_snapshot(&self, remote: &[crate::db::products::Product]) -> DbResult<usize> {
        if self.pull_enabled() {
            let zeroed: Vec<crate::db::products::Product> =
                remote.iter().cloned().map(|mut p| { p.stock_qty = 0; p }).collect();
            self.merge_remote_products_with(&zeroed, false)
        } else {
            self.merge_remote_products(remote)
        }
    }

    /// True when the shop credentials came from the owner's account (device onboarding), not from a license reply.
    pub fn shop_bound_to_account(&self) -> bool {
        self.get_setting(SETTING_SHOP_BINDING).ok().flatten().is_some_and(|v| v.trim() == "account")
    }

    /// True while Demo rejim is on: the sync worker then never talks to the server.
    pub fn demo_mode(&self) -> bool {
        self.get_setting(SETTING_DEMO_MODE).ok().flatten().is_some_and(|v| v.trim() == "true")
    }

    /// Stores `shop_id` / `sync_token` from a license reply (re-read on every trial/activate/refresh).
    pub fn store_shop_credentials(&self, shop_id: Option<&str>, sync_token: Option<&str>) {
        if let Some(id) = shop_id.map(str::trim).filter(|s| !s.is_empty()) {
            let _ = self.set_setting(SETTING_SHOP_ID, id);
        }
        if let Some(tok) = sync_token.map(str::trim).filter(|s| !s.is_empty()) {
            let _ = self.set_setting(SETTING_SHOP_TOKEN, tok);
        }
    }

    pub fn pull_cursor(&self) -> i64 {
        self.get_setting(SETTING_PULL_CURSOR)
            .ok()
            .flatten()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0)
    }

    /// Moves the cursor forward only (never back), e.g. to a page's `next_cursor` after its events were applied.
    pub fn advance_pull_cursor(&self, cursor: i64) -> DbResult<()> {
        self.with_conn(|conn| set_cursor_max(conn, cursor))
    }

    /// Server log was reset (`latest_seq` below our cursor): start pulling from 0 again. `applied_remote_events`
    /// is deliberately left untouched so the replay cannot apply anything twice.
    pub fn reset_pull_cursor(&self) -> DbResult<()> {
        self.set_setting(SETTING_PULL_CURSOR, "0")
    }

    #[allow(dead_code)]
    pub fn is_remote_event_applied(&self, event_id: &str) -> bool {
        self.with_conn(|conn| known(conn, event_id)).unwrap_or(false)
    }

    /// Applies one pulled event atomically (apply + applied-id + cursor). `Err` means a transient database
    /// problem: nothing was changed and the same event is retried on the next tick.
    pub fn apply_remote_event(&self, ev: &RemoteEvent, own_device_id: &str) -> DbResult<RemoteOutcome> {
        self.apply_remote_event_mode(ev, own_device_id, false)
    }

    /// [`Self::apply_remote_event`] with the own-event recovery switch. A normal run (`recover_own == false`) ignores
    /// events of this kassa's own device_id. In recovery mode (after a restore from backup or a power loss) an own
    /// `sale` / `stock_intake` / `writeoff` whose record is MISSING locally is applied once (its stock movement is
    /// restored; the id is then recorded as applied so it can never be applied twice). Own events whose record exists
    /// are still ignored.
    pub fn apply_remote_event_mode(&self, ev: &RemoteEvent, own_device_id: &str, recover_own: bool) -> DbResult<RemoteOutcome> {
        let is_own = !own_device_id.is_empty() && ev.device_id == own_device_id;
        let outcome = self.with_conn(|conn| {
            let mut tx = conn.transaction()?;
            let outcome = if known(&tx, &ev.event_id)? {
                RemoteOutcome::Duplicate
            } else if is_own && !(recover_own && own_event_missing(&tx, ev)?) {
                RemoteOutcome::Ignored
            } else {
                let sp = tx.savepoint()?;
                let mut defers: Vec<Value> = Vec::new();
                match apply_in(&sp, ev, false, &mut defers) {
                    Ok(o) => {
                        for payload in &defers {
                            store_deferred(&sp, &ev.event_id, "pull", &ev.event_type, &ev.device_id, payload)?;
                        }
                        sp.commit()?;
                        o
                    }
                    Err(DbError::Validation(m)) => {
                        drop(sp); // rolls back any partial writes of this event
                        RemoteOutcome::Malformed(m)
                    }
                    Err(DbError::Sqlite(rusqlite::Error::SqliteFailure(f, m)))
                        if f.code == ErrorCode::ConstraintViolation =>
                    {
                        drop(sp);
                        RemoteOutcome::Malformed(format!("constraint: {}", m.unwrap_or_default()))
                    }
                    Err(e) => return Err(e),
                }
            };
            if !is_own && !matches!(outcome, RemoteOutcome::Duplicate) {
                // A second selling kassa exists (loyalty offline guard, cafe/loyalty.rs).
                crate::cafe::loyalty::note_remote_device(&tx, &ev.event_type, &ev.device_id)?;
            }
            mark_known(&tx, &ev.event_id)?;
            if ev.seq > 0 {
                set_cursor_max(&tx, ev.seq)?;
            }
            tx.commit()?;
            Ok(outcome)
        })?;
        // A new/updated product may be exactly what a deferred stock event was waiting for.
        if ev.event_type == "product_upsert" && matches!(outcome, RemoteOutcome::Applied { catalog_changed: true, .. }) {
            self.retry_deferred_remote_events();
        }
        if ev.event_type == "sale" && !is_own && matches!(outcome, RemoteOutcome::Applied { .. }) {
            self.note_kassa_number_clash(ev);
        }
        Ok(outcome)
    }

    /// Another device issues receipts under the same `K<n>` as this kassa: receipt numbers are then ambiguous (a
    /// refund looks a receipt up by that number). The server does not assign numbers, so the owner is warned ONCE per
    /// other device (a WARN entry that reaches the owner like the other operational errors).
    fn note_kassa_number_clash(&self, ev: &RemoteEvent) {
        let theirs = ev.payload.get("kassa_no").and_then(Value::as_i64).unwrap_or(0);
        if theirs <= 0 || theirs != self.kassa_no() || ev.device_id.trim().is_empty() {
            return;
        }
        let key = format!("kassa_clash_warned_{}", ev.device_id.trim());
        if self.get_setting(&key).ok().flatten().is_some() {
            return;
        }
        let _ = self.set_setting(&key, "1");
        self.record_warn(
            "Kassa raqami takrorlangan",
            &format!(
                "Boshqa qurilma ({}) ham K{theirs} raqami bilan chek chiqarmoqda. Sozlamalarda har bir kassaga alohida raqam bering",
                ev.device_id.trim()
            ),
            &ev.device_id,
        );
    }

    /// Own-event recovery is armed (restore from backup, or a fresh database that may predate the server history):
    /// the next pull starts from 0 with `include_self=1` and re-applies this kassa's own missing events once.
    pub fn own_recovery_pending(&self) -> bool {
        self.get_setting(SETTING_OWN_RECOVERY).ok().flatten().as_deref() == Some("pending")
    }

    /// Arms the recovery and rewinds the pull cursor. `applied_remote_events` is kept, so nothing is applied twice.
    pub fn begin_own_recovery(&self) -> DbResult<()> {
        self.set_setting(SETTING_OWN_RECOVERY, "pending")?;
        self.reset_pull_cursor()
    }

    /// The recovery pass reached the end of the server log.
    pub fn finish_own_recovery(&self) -> DbResult<()> {
        self.set_setting(SETTING_OWN_RECOVERY, "done")
    }

    /// Start-up check. A database that has never been evaluated and holds no sales and no intakes is "younger than
    /// the server history" (fresh install on a known device id, or a reinstall): arm the recovery. A database with
    /// data is marked done, so a normal run is unchanged. Returns true when the recovery was armed now.
    pub fn arm_own_recovery_if_young(&self) -> DbResult<bool> {
        if self.get_setting(SETTING_OWN_RECOVERY)?.is_some() {
            return Ok(false);
        }
        let (sales, intakes): (i64, i64) = self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT (SELECT COUNT(*) FROM sales), (SELECT COUNT(*) FROM stock_intakes)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })?;
        if sales == 0 && intakes == 0 {
            self.begin_own_recovery()?;
            Ok(true)
        } else {
            self.finish_own_recovery()?;
            Ok(false)
        }
    }

    /// Retries every deferred stock event (pull and LAN). Called at the start of each pull cycle and after every
    /// applied product update. Entries older than 30 days are dropped with a WARN entry. Returns true when any
    /// stock changed.
    pub fn retry_deferred_remote_events(&self) -> bool {
        let rows = match self.with_conn(list_deferred) {
            Ok(r) if !r.is_empty() => r,
            _ => return false,
        };
        let cutoff = (chrono::Utc::now() - chrono::Duration::days(DEFERRED_MAX_DAYS)).to_rfc3339();
        let mut changed = false;
        for row in rows {
            if newer(&cutoff, &row.received_at) {
                let _ = self.with_conn(|c| delete_deferred(c, &row.event_id));
                self.record_warn(
                    "Kechiktirilgan hodisa tashlab yuborildi",
                    &format!("{} hodisasi 30 kun ichida tovar topilmagani uchun qo'llanmadi", row.event_type),
                    &row.event_id,
                );
                continue;
            }
            let res = if row.source == "lan" {
                crate::sync::local_http::mobile_events::retry_deferred_lan(self, &row)
            } else {
                self.retry_deferred_pull(&row)
            };
            match res {
                Ok(c) => changed |= c,
                Err(err) => tracing::warn!(error = %err, event = %row.event_id, "Kechiktirilgan hodisani qayta qo'llab bo'lmadi"),
            }
        }
        changed
    }

    fn retry_deferred_pull(&self, row: &DeferredRow) -> DbResult<bool> {
        let (changed, warn) = self.with_conn(|conn| {
            let mut tx = conn.transaction()?;
            let ev = RemoteEvent {
                seq: 0,
                event_id: row.event_id.clone(),
                device_id: row.device_id.clone(),
                event_type: row.event_type.clone(),
                entity_id: String::new(),
                payload: row.payload.clone(),
                created_at: String::new(),
            };
            let mut defers: Vec<Value> = Vec::new();
            let sp = tx.savepoint()?;
            let mut warn: Option<String> = None;
            let mut changed = false;
            match apply_in(&sp, &ev, true, &mut defers) {
                Ok(o) => {
                    sp.commit()?;
                    if let RemoteOutcome::Applied { catalog_changed, .. } = o {
                        changed = catalog_changed;
                    }
                    match defers.pop() {
                        Some(rest) => bump_deferred(&tx, &row.event_id, &rest)?,
                        None => delete_deferred(&tx, &row.event_id)?,
                    }
                }
                Err(DbError::Validation(m)) => {
                    drop(sp);
                    delete_deferred(&tx, &row.event_id)?;
                    warn = Some(m);
                }
                Err(DbError::Sqlite(rusqlite::Error::SqliteFailure(f, m))) if f.code == ErrorCode::ConstraintViolation => {
                    drop(sp);
                    delete_deferred(&tx, &row.event_id)?;
                    warn = Some(format!("constraint: {}", m.unwrap_or_default()));
                }
                Err(e) => return Err(e),
            }
            tx.commit()?;
            Ok((changed, warn))
        })?;
        if let Some(m) = warn {
            self.record_warn("Kechiktirilgan hodisa noto'g'ri", &format!("{}: {m}", row.event_type), &row.event_id);
        }
        Ok(changed)
    }

    /// Records a WARN entry (shipped to the owner with the other operational errors).
    pub fn record_warn(&self, title: &str, message: &str, context: &str) {
        let setting = |k: &str, d: &str| self.get_setting(k).ok().flatten().unwrap_or_else(|| d.to_string());
        let record = CrashLogRecord {
            id: new_id(),
            device_id: setting("device_id", "pos-terminal-1"),
            store_name: setting("store_name", "Bari Biz!"),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            os_info: crate::diagnostics::os_info(),
            level: "WARN".to_string(),
            title: title.to_string(),
            message: message.chars().take(500).collect(),
            stack_trace: String::new(),
            context: context.to_string(),
            occurred_at: now_iso(),
        };
        if let Err(err) = self.record_crash_log(&record) {
            tracing::warn!(error = %err, "WARN yozuvini saqlab bo'lmadi");
        }
    }
}

fn known(conn: &Connection, event_id: &str) -> DbResult<bool> {
    let found: Option<String> = conn
        .query_row(
            "SELECT event_id FROM applied_remote_events WHERE event_id = ?1 LIMIT 1",
            params![event_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}

/// True when an event this kassa itself produced has no local record: its `sales` / `stock_intakes` /
/// `stock_writeoffs` row (found by the event's entity id) is missing; an own `cafe_config` whose row is missing; an
/// own recipe `stock_adjust` whose sale / refund is missing ([`own_recipe_adjust_missing`]). Other event types are
/// never recovered.
fn own_event_missing(conn: &Connection, ev: &RemoteEvent) -> DbResult<bool> {
    let table = match ev.event_type.as_str() {
        "sale" => "sales",
        "stock_intake" => "stock_intakes",
        "writeoff" => "stock_writeoffs",
        "loyalty_entry" => "cafe_loyalty_entries",
        "cafe_config" => return crate::cafe::config_sync::own_missing(conn, &ev.payload),
        "stock_adjust" => return own_recipe_adjust_missing(conn, &ev.payload),
        _ => return Ok(false),
    };
    let id = ev.entity_id.trim();
    if id.is_empty() {
        return Ok(false);
    }
    let exists: bool = conn.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id = ?1)"), params![id], |r| r.get(0))?;
    Ok(!exists)
}

/// Own `stock_adjust` of a recipe deduction (or its refund): reason [`crate::cafe::recipes::REASON_RECIPE`] with the
/// `sale_id` of the sale / refund that wrote it. Such an adjust is written in the SAME transaction as its `sales`
/// row, so the sale row missing locally means the deduction is missing too (restored backup older than the sale).
/// The event id is then recorded as applied, so a second recovery pass never applies it twice. Other own adjusts
/// (manual corrections) are never recovered.
fn own_recipe_adjust_missing(conn: &Connection, payload: &Value) -> DbResult<bool> {
    let reason = str_of(payload, "reason");
    if reason != crate::cafe::recipes::REASON_RECIPE && reason != crate::cafe::combos::REASON_COMBO {
        return Ok(false);
    }
    let sale_id = str_of(payload, "sale_id");
    if sale_id.is_empty() {
        return Ok(false);
    }
    let exists: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM sales WHERE id = ?1)", params![sale_id], |r| r.get(0))?;
    Ok(!exists)
}

/// Used by the LAN path too: one table decides "already applied" for both routes.
pub(crate) fn mark_known(conn: &Connection, event_id: &str) -> DbResult<()> {
    conn.execute(
        "INSERT OR IGNORE INTO applied_remote_events (event_id, applied_at) VALUES (?1, ?2)",
        params![event_id, now_iso()],
    )?;
    Ok(())
}

pub(crate) fn is_known(conn: &Connection, event_id: &str) -> DbResult<bool> {
    known(conn, event_id)
}

fn set_cursor_max(conn: &Connection, cursor: i64) -> DbResult<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, CAST(?2 AS TEXT))
         ON CONFLICT(key) DO UPDATE SET value = CAST(MAX(CAST(settings.value AS INTEGER), ?2) AS TEXT)",
        params![SETTING_PULL_CURSOR, cursor],
    )?;
    Ok(())
}

fn bad(msg: impl Into<String>) -> DbError {
    DbError::Validation(msg.into())
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).map(str::trim).unwrap_or("")
}

fn applied(changed: bool) -> RemoteOutcome {
    RemoteOutcome::Applied { catalog_changed: changed, warnings: Vec::new() }
}

/// Deferred events are dropped after this many days (with a WARN entry).
pub const DEFERRED_MAX_DAYS: i64 = 30;

#[derive(Debug, Clone)]
pub(crate) struct DeferredRow {
    pub event_id: String,
    pub source: String,
    pub event_type: String,
    pub device_id: String,
    pub payload: Value,
    pub received_at: String,
}

pub(crate) fn store_deferred(
    conn: &Connection,
    event_id: &str,
    source: &str,
    event_type: &str,
    device_id: &str,
    payload: &Value,
) -> DbResult<()> {
    conn.execute(
        "INSERT INTO deferred_remote_events (event_id, source, event_type, device_id, payload, received_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(event_id) DO UPDATE SET payload = excluded.payload",
        params![event_id, source, event_type, device_id, serde_json::to_string(payload)?, now_iso()],
    )?;
    Ok(())
}

fn list_deferred(conn: &mut Connection) -> DbResult<Vec<DeferredRow>> {
    let mut stmt = conn.prepare(
        "SELECT event_id, source, event_type, device_id, payload, received_at
         FROM deferred_remote_events ORDER BY received_at, rowid LIMIT 1000",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows
        .into_iter()
        .map(|(event_id, source, event_type, device_id, payload, received_at)| DeferredRow {
            event_id,
            source,
            event_type,
            device_id,
            payload: serde_json::from_str(&payload).unwrap_or(Value::Null),
            received_at,
        })
        .collect())
}

pub(crate) fn delete_deferred(conn: &Connection, event_id: &str) -> DbResult<()> {
    conn.execute("DELETE FROM deferred_remote_events WHERE event_id = ?1", params![event_id])?;
    Ok(())
}

pub(crate) fn bump_deferred(conn: &Connection, event_id: &str, payload: &Value) -> DbResult<()> {
    conn.execute(
        "UPDATE deferred_remote_events SET payload = ?2, attempts = attempts + 1 WHERE event_id = ?1",
        params![event_id, serde_json::to_string(payload)?],
    )?;
    Ok(())
}

/// Applies one event. `defer` receives the payload to retry later when the event (or part of it) refers to a product
/// this kassa does not know yet; `retry` is true when re-running an already recorded deferred event.
pub(crate) fn apply_in(conn: &Connection, ev: &RemoteEvent, retry: bool, defer: &mut Vec<Value>) -> DbResult<RemoteOutcome> {
    match ev.event_type.as_str() {
        "product_upsert" => apply_product(conn, &ev.payload),
        "stock_intake" => apply_intake(conn, ev, defer),
        "stock_adjust" => apply_stock_adjust(conn, &ev.payload, defer),
        "writeoff" => apply_writeoff(conn, &ev.payload, defer),
        "sale" => apply_sale(conn, &ev.payload, defer),
        "inventory_audit" => apply_audit(conn, ev, retry, defer),
        "customer_debt_tx" => apply_customer_tx(conn, &ev.payload),
        "supplier_tx" => apply_supplier_tx(conn, &ev.payload),
        "staff_upsert" => super::staff::apply_staff_event(conn, &ev.payload),
        "handover_accept" => super::staff::apply_handover_event(conn, &ev.payload),
        "cafe_features" => crate::cafe::features::apply_remote(conn, &ev.payload),
        "business_modules" => crate::modules::apply_remote(conn, &ev.payload),
        "product_variant_upsert" => crate::db::variants::apply_remote(conn, &ev.payload),
        "discount_rule_upsert" => crate::db::discounts::apply_remote(conn, &ev.payload),
        "cafe_config" => crate::cafe::config_sync::apply_remote(conn, &ev.payload, defer),
        "loyalty_entry" => crate::cafe::loyalty::apply_remote(conn, &ev.payload),
        "cafe_delivery_status" => crate::cafe::delivery::apply_remote_status(conn, &ev.payload),
        "price_list_upsert" => crate::wholesale::apply_remote_list(conn, &ev.payload),
        "product_price_upsert" => crate::wholesale::apply_remote_price(conn, &ev.payload),
        "customer_price_list" => crate::wholesale::apply_remote_customer(conn, &ev.payload),
        "customer_upsert" => super::profile_sync::apply_remote_party(conn, &ev.payload, super::profile_sync::Party::Customer),
        "supplier_upsert" => super::profile_sync::apply_remote_party(conn, &ev.payload, super::profile_sync::Party::Supplier),
        "shop_settings" => super::profile_sync::apply_remote_settings(conn, &ev.payload),
        "quick_products" => super::profile_sync::apply_remote_quick(conn, &ev.payload),
        // shift_open / shift_close / cash_op are for the server and the phone; unknown types must never block the cursor.
        _ => Ok(RemoteOutcome::Ignored),
    }
}

fn newer(remote_ts: &str, local_ts: &str) -> bool {
    if let (Ok(r), Ok(l)) = (
        chrono::DateTime::parse_from_rfc3339(remote_ts.trim()),
        chrono::DateTime::parse_from_rfc3339(local_ts.trim()),
    ) {
        return r > l;
    }
    remote_ts > local_ts
}

fn apply_product(conn: &Connection, payload: &Value) -> DbResult<RemoteOutcome> {
    let mut p: crate::db::products::Product =
        serde_json::from_value(payload.clone()).map_err(|e| bad(format!("product_upsert: {e}")))?;
    let (id, bc, name) = (p.id.trim().to_string(), p.barcode.trim().to_string(), p.name.trim().to_string());
    if id.is_empty() || bc.is_empty() || name.is_empty() {
        return Err(bad("product_upsert without id/name/barcode"));
    }
    p.stock_qty = 0; // master data only: stock moves through intake/sale/writeoff/audit events
    let clash: Option<String> = conn
        .query_row("SELECT id FROM products WHERE barcode = ?1 AND id != ?2 LIMIT 1", params![bc, id], |r| r.get(0))
        .optional()?;
    if let Some(local_id) = clash {
        let msg = format!("Shtrix-kod {bc} boshqa tovarda ({local_id}); uzoqdagi tovar ({id}) qabul qilinmadi");
        return Ok(RemoteOutcome::Applied { catalog_changed: false, warnings: vec![msg] });
    }
    let pack_bc = p.pack_barcode.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let pack_bc: Option<String> = match pack_bc {
        Some(pb) => {
            let taken: Option<String> = conn
                .query_row("SELECT id FROM products WHERE pack_barcode = ?1 AND id != ?2 LIMIT 1", params![pb, id], |r| r.get(0))
                .optional()?;
            if taken.is_some() { None } else { Some(pb.to_string()) }
        }
        None => None,
    };
    let category = if p.category.trim().is_empty() { "Ichimliklar" } else { p.category.trim() };
    let has_sku = payload.get("sku").is_some_and(|v| v.is_string());
    let sku_conflict = has_sku && payload.get("sku_conflict").and_then(Value::as_bool).unwrap_or(false);
    let has_weighed = payload.get("is_weighed").is_some_and(Value::is_boolean);
    // Order thresholds: an event that omits them (a phone catalog edit) must not wipe the local values.
    let want_min_qty: Option<i64> = payload.get("min_qty").is_some_and(Value::is_number).then(|| p.min_qty.max(0));
    let want_max_qty: Option<i64> = payload.get("max_qty").is_some_and(Value::is_number).then(|| p.max_qty.max(0));
    let has_unit = payload.get("unit").is_some_and(|v| v.as_str().is_some_and(crate::weight::is_measured_unit));
    let mut warnings: Vec<String> = Vec::new();
    // Remote SKU: valid + unique among ACTIVE products (case-insensitive, never this product itself); on any problem
    // the local value stays and an operator-visible warning is returned (the worker writes it as WARN crash log).
    let mut resolve_sku = |local_sku: &str| -> DbResult<String> {
        if !has_sku {
            return Ok(local_sku.to_string());
        }
        let wanted = match crate::db::products::normalize_sku(&p.sku) {
            Ok(s) => s,
            Err(_) => {
                warnings.push(format!("SKU \"{}\" noto'g'ri ({id}); mahalliy qiymat qoldirildi", p.sku.trim()));
                return Ok(local_sku.to_string());
            }
        };
        if wanted.is_empty() || wanted.eq_ignore_ascii_case(local_sku) {
            return Ok(wanted);
        }
        let taken = crate::db::products::sku_taken_by(conn, &wanted, &id)?;
        if let Some(other) = taken {
            warnings.push(format!("SKU {wanted} boshqa tovarda band ({other}); mahalliy qiymat qoldirildi ({id})"));
            return Ok(local_sku.to_string());
        }
        // The server relayed its final SKU decision (a suffix was added because the code was taken): adopt it and say so.
        if sku_conflict {
            warnings.push(format!("SKU server qarori bilan {wanted} bo'ldi ({id})"));
        }
        Ok(wanted)
    };
    let local: Option<(String, i64, String)> = conn
        .query_row("SELECT updated_at, is_active, barcode FROM products WHERE id = ?1", params![id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    match local {
        Some((local_updated, _, local_bc)) => {
            if !newer(&p.updated_at, &local_updated) {
                return Ok(applied(false));
            }
            let (local_sku, local_weighed, local_unit_raw): (String, bool, String) = conn.query_row(
                "SELECT sku, is_weighed, unit FROM products WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, r.get(2)?)),
            )?;
            let local_unit = crate::weight::unit_of(local_weighed, &local_unit_raw);
            let local_id_for_check = id.clone();
            if !p.is_active {
                let archived = if local_bc.starts_with("deleted-") { local_bc } else { format!("deleted-{id}-{local_bc}") };
                conn.execute(
                    "UPDATE products SET is_active = 0, barcode = ?1, pack_barcode = NULL, sku = '', updated_at = ?2 WHERE id = ?3",
                    params![archived, p.updated_at, id],
                )?;
            } else {
                let new_sku = resolve_sku(&local_sku)?;
                let mut new_unit: &'static str = if has_unit {
                    crate::weight::normalize_unit(&p.unit)
                } else if has_weighed {
                    if !p.is_weighed {
                        "dona"
                    } else if local_weighed {
                        local_unit
                    } else {
                        "kg"
                    }
                } else {
                    local_unit
                };
                // The unit never flips on a product with stock or history: keep the local unit and say so.
                if new_unit != local_unit && crate::db::products::has_stock_or_history(conn, &local_id_for_check)? {
                    warnings.push(format!(
                        "{name}: o'lchov birligi (dona/kg/litr/metr) o'zgartirilmadi — tovarda qoldiq yoki tarix bor ({id})"
                    ));
                    new_unit = local_unit;
                }
                let new_weighed = new_unit != "dona";
                let new_sku = if new_weighed && new_sku.is_empty() {
                    Database::next_weighed_sku(conn)?
                } else {
                    new_sku
                };
                // Weighed goods: grams, pack_qty = 1, no pack barcode / pack price.
                let (pack_qty_v, pack_bc_v, pack_price_v) = if new_weighed {
                    (1, None, None)
                } else {
                    (p.pack_qty.max(1), pack_bc.clone(), p.pack_sale_price.map(|v| v.max(0)))
                };
                conn.execute(
                    "UPDATE products SET name = ?1, barcode = ?2, pack_barcode = ?3, category = ?4, pack_qty = ?5,
                        min_stock_qty = ?6, cost_price = ?7, sale_price = ?8, pack_sale_price = ?9,
                        is_marked = ?10, is_active = 1, updated_at = ?11, sku = ?13, is_weighed = ?14, unit = ?15,
                        min_qty = COALESCE(?16, min_qty), max_qty = COALESCE(?17, max_qty)
                     WHERE id = ?12",
                    params![
                        name, bc, pack_bc_v, category, pack_qty_v, p.min_stock_qty.max(0),
                        p.cost_price.max(0), p.sale_price.max(0), pack_price_v,
                        i64::from(p.is_marked), p.updated_at, id, new_sku, i64::from(new_weighed), new_unit,
                        want_min_qty, want_max_qty
                    ],
                )?;
                crate::cafe::menu::apply_remote_track_stock(conn, payload, &id)?;
                super::profile_sync::apply_remote_tax(conn, payload, &id, &mut warnings)?;
            }
            Ok(RemoteOutcome::Applied { catalog_changed: true, warnings })
        }
        None => {
            if !p.is_active {
                return Ok(applied(false));
            }
            let created = if p.created_at.trim().is_empty() { now_iso() } else { p.created_at.clone() };
            let updated = if p.updated_at.trim().is_empty() { created.clone() } else { p.updated_at.clone() };
            let unit_new: &'static str = if has_unit {
                crate::weight::normalize_unit(&p.unit)
            } else if has_weighed && p.is_weighed {
                "kg"
            } else {
                "dona"
            };
            let weighed_new = unit_new != "dona";
            let new_sku = resolve_sku("")?;
            let new_sku = if weighed_new && new_sku.is_empty() { Database::next_weighed_sku(conn)? } else { new_sku };
            let (pack_qty_v, pack_bc_v, pack_price_v) = if weighed_new {
                (1, None, None)
            } else {
                (p.pack_qty.max(1), pack_bc.clone(), p.pack_sale_price.map(|v| v.max(0)))
            };
            conn.execute(
                "INSERT INTO products (id, name, barcode, pack_barcode, category, pack_qty, stock_qty, min_stock_qty,
                    cost_price, sale_price, pack_sale_price, is_marked, is_active, created_at, updated_at, sku, is_weighed, unit,
                    min_qty, max_qty)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8, ?9, ?10, ?11, 1, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
                params![
                    id, name, bc, pack_bc_v, category, pack_qty_v, p.min_stock_qty.max(0),
                    p.cost_price.max(0), p.sale_price.max(0), pack_price_v,
                    i64::from(p.is_marked), created, updated, new_sku, i64::from(weighed_new), unit_new,
                    want_min_qty.unwrap_or(0), want_max_qty.unwrap_or(0)
                ],
            )?;
            crate::cafe::menu::apply_remote_track_stock(conn, payload, &id)?;
            super::profile_sync::apply_remote_tax(conn, payload, &id, &mut warnings)?;
            Ok(RemoteOutcome::Applied { catalog_changed: true, warnings })
        }
    }
}

fn resolve_product(conn: &Connection, id: &str, barcode: &str) -> DbResult<Option<(String, i64)>> {
    if !id.is_empty() {
        let hit: Option<(String, i64)> = conn
            .query_row("SELECT id, pack_qty FROM products WHERE id = ?1 AND is_active = 1", params![id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        if hit.is_some() {
            return Ok(hit);
        }
    }
    if !barcode.is_empty() {
        let hit: Option<(String, i64)> = conn
            .query_row(
                "SELECT id, pack_qty FROM products WHERE is_active = 1 AND (barcode = ?1 OR pack_barcode = ?1) LIMIT 1",
                params![barcode],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        return Ok(hit);
    }
    Ok(None)
}

/// Relative stock change; stock is allowed to go negative. A stock-only change: `updated_at` (the catalog
/// last-writer-wins timestamp) is not touched.
fn add_stock(conn: &Connection, product_id: &str, delta: i64) -> DbResult<()> {
    conn.execute(
        "UPDATE products SET stock_qty = stock_qty + ?1 WHERE id = ?2",
        params![delta, product_id],
    )?;
    Ok(())
}

fn deferred(defer: &mut Vec<Value>, payload: &Value) -> RemoteOutcome {
    defer.push(payload.clone());
    RemoteOutcome::Deferred
}

fn apply_intake(conn: &Connection, ev: &RemoteEvent, defer: &mut Vec<Value>) -> DbResult<RemoteOutcome> {
    let v = &ev.payload;
    let Some((pid, _)) = resolve_product(conn, str_of(v, "product_id"), str_of(v, "barcode"))? else {
        return Ok(deferred(defer, v));
    };
    let (product_name, barcode, local_pack, weighed, unit_raw): (String, String, i64, bool, String) = conn.query_row(
        "SELECT name, barcode, pack_qty, is_weighed, unit FROM products WHERE id = ?1",
        params![pid],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? != 0, r.get(4)?)),
    )?;
    let int = |k: &str| v.get(k).and_then(Value::as_i64);
    // Weighed goods: grams, pack_qty = 1; the payload's pack fields are meaningless for them.
    let pq = if weighed { 1 } else { local_pack.max(1) };
    let (packs, units, total) = match int("total_base_qty") {
        Some(t) => {
            if weighed { (0, t, t) } else { (int("packs_qty").unwrap_or(0), int("units_qty").unwrap_or(t), t) }
        }
        None => {
            // Phone-style payload: packs + units.
            let packs = if weighed { None } else { int("packs_qty") };
            let units = int("units_qty");
            if packs.is_none() && units.is_none() {
                return Err(bad("stock_intake without quantity"));
            }
            let pack_qty = if weighed { 1 } else { int("pack_qty").filter(|p| *p >= 1).unwrap_or(pq) };
            let total = packs.unwrap_or(0).saturating_mul(pack_qty).saturating_add(units.unwrap_or(0));
            (packs.unwrap_or(0), units.unwrap_or(0), total)
        }
    };
    if total <= 0 {
        return Err(bad("stock_intake: miqdor 0 dan katta bo'lishi kerak"));
    }
    if total > crate::db::intake::MAX_INTAKE_QTY {
        return Err(bad("stock_intake: miqdor juda katta"));
    }
    // Purchase price per dona / per kg, the same fields the LAN path reads.
    let pack_cost = int("pack_cost").filter(|c| *c > 0);
    let unit_cost = int("unit_cost")
        .filter(|c| *c > 0)
        .or_else(|| pack_cost.map(|pc| if weighed { pc } else { (pc + pq / 2) / pq }))
        .unwrap_or(0);
    let total_cost = match int("total_cost").filter(|c| *c >= 0) {
        Some(c) => c,
        None => crate::weight::line_amount(weighed, unit_cost, total)
            .ok_or_else(|| bad("stock_intake: summa juda katta"))?,
    };
    let paid = int("paid_uzs").unwrap_or(0).clamp(0, total_cost);
    let debt = total_cost - paid;
    let intake_id = match str_of(v, "id") {
        "" => ev.event_id.as_str(),
        i => i,
    };
    let seen: Option<String> = conn
        .query_row("SELECT id FROM stock_intakes WHERE id = ?1", params![intake_id], |r| r.get(0))
        .optional()?;
    if seen.is_some() {
        return Ok(RemoteOutcome::Duplicate);
    }
    let now = now_iso();
    // A remote clock must never move this kassa's license clock anchor: future stamps are clamped to now.
    let created_at = clamp_remote_timestamp(str_of(v, "created_at"), &now);
    let created_by = match str_of(v, "created_by") {
        "" => "Sinxron".to_string(),
        c => c.to_string(),
    };
    let supplier_name = match str_of(v, "supplier_name") {
        "" => "Umumiy ta'minotchi".to_string(),
        n => n.to_string(),
    };
    let explicit_supplier = !str_of(v, "supplier_name").is_empty();
    let ledger_separate = v.get("supplier_tx_emitted").and_then(Value::as_bool).unwrap_or(false);

    // Supplier row: by id, then by name (same lookup as the LAN path). A desktop sender's ledger line arrives as its
    // own `supplier_tx`, so then the debt is not booked here (it would count twice).
    let remote_sid = str_of(v, "supplier_id");
    let mut supplier_id: Option<String> = if remote_sid.is_empty() {
        None
    } else {
        conn.query_row("SELECT id FROM suppliers WHERE id = ?1", params![remote_sid], |r| r.get(0)).optional()?
    };
    if supplier_id.is_none() && !ledger_separate {
        supplier_id = conn
            .query_row("SELECT id FROM suppliers WHERE lower(name) = lower(?1) LIMIT 1", params![supplier_name], |r| r.get(0))
            .optional()?;
        if supplier_id.is_none() && (explicit_supplier || debt > 0) {
            let id = new_id();
            conn.execute(
                "INSERT INTO suppliers (id, name, phone, notes, debt_uzs, created_at, updated_at)
                 VALUES (?1, ?2, '', 'Kirim orqali yaratilgan', 0, ?3, ?3)",
                params![id, supplier_name, now],
            )?;
            supplier_id = Some(id);
        }
    }
    let record = crate::db::intake::StockIntakeRecord {
        id: intake_id.to_string(),
        supplier_id: supplier_id.clone(),
        supplier_name,
        product_id: pid.clone(),
        product_name: product_name.clone(),
        barcode,
        packs_qty: packs,
        units_qty: units,
        pack_qty: pq,
        total_base_qty: total,
        unit_cost,
        pack_cost: pack_cost.unwrap_or(unit_cost.saturating_mul(pq)),
        total_cost,
        paid_uzs: paid,
        debt_uzs: debt,
        notes: str_of(v, "notes").to_string(),
        created_by: created_by.clone(),
        created_at,
        is_weighed: weighed,
        unit: if weighed { crate::weight::unit_of(true, &unit_raw).to_string() } else { String::new() },
        supplier_tx_emitted: ledger_separate,
        expiry_date: Some(str_of(v, "expiry_date").to_string()).filter(|d| !d.is_empty()),
        variant_id: Some(str_of(v, "variant_id").to_string()).filter(|d| !d.is_empty()),
    };
    crate::db::intake::insert_intake_row(conn, &record)?;
    crate::db::intake::apply_intake_stock(conn, &pid, total, unit_cost)?;
    // Variant intake of the other kassa: the variant grows too (unknown variant: only the product total moves).
    if let Some(vid) = &record.variant_id {
        crate::db::variants::add_variant_stock(conn, vid, total)?;
    }
    if let (Some(sid), false) = (&supplier_id, ledger_separate) {
        if total_cost > 0 {
            // Deterministic ledger id, never re-emitted to the outbox.
            crate::db::intake::book_supplier_ledger(
                conn, sid, &format!("si-{intake_id}"), debt, total_cost, paid, &product_name, &created_by, &now,
            )?;
        }
    }
    Ok(applied(true))
}

fn apply_stock_adjust(conn: &Connection, v: &Value, defer: &mut Vec<Value>) -> DbResult<RemoteOutcome> {
    let delta = v.get("delta_base").and_then(Value::as_i64).ok_or_else(|| bad("stock_adjust without delta_base"))?;
    let Some((pid, _)) = resolve_product(conn, str_of(v, "product_id"), str_of(v, "barcode"))? else {
        return Ok(deferred(defer, v));
    };
    add_stock(conn, &pid, delta)?;
    Ok(applied(delta != 0))
}

fn apply_writeoff(conn: &Connection, v: &Value, defer: &mut Vec<Value>) -> DbResult<RemoteOutcome> {
    let qty = v.get("qty_base").and_then(Value::as_i64).ok_or_else(|| bad("writeoff without qty_base"))?;
    if qty <= 0 {
        return Err(bad("writeoff: miqdor 0 dan katta bo'lishi kerak"));
    }
    let Some((pid, _)) = resolve_product(conn, str_of(v, "product_id"), str_of(v, "barcode"))? else {
        return Ok(deferred(defer, v));
    };
    add_stock(conn, &pid, -qty)?;
    Ok(applied(true))
}

fn apply_sale(conn: &Connection, v: &Value, defer: &mut Vec<Value>) -> DbResult<RemoteOutcome> {
    let items = v.get("items").and_then(Value::as_array).ok_or_else(|| bad("sale without items"))?;
    let is_refund = v.get("is_refund").and_then(Value::as_bool).unwrap_or(false);
    let mut changed = false;
    let mut unknown: Vec<Value> = Vec::new();
    // DataMatrix codes sold (or returned) on the other kassa: remember them so this kassa cannot sell the same code.
    let warnings = apply_markings(conn, v, items, is_refund)?;
    // A delivery order of the other kassa appears in this kassa's "Yetkazmalar" list (no-op for other sales).
    crate::cafe::delivery::mirror_remote_sale_tx(conn, v)?;
    // Same stock rule as checkout, read once for the whole event. The payload does not say whether the other
    // kassa moved stock, so the CURRENT rule of this kassa decides (features are shop-wide and synced).
    let cafe_stockless = crate::cafe::menu::cafe_stockless_enabled(conn);
    for item in items {
        let Some(qty) = item.get("base_qty").and_then(Value::as_i64) else { continue };
        if str_of(item, "product_id").is_empty() && str_of(item, "barcode").is_empty() {
            continue; // nothing to match on, ever
        }
        let Some((pid, _)) = resolve_product(conn, str_of(item, "product_id"), str_of(item, "barcode"))? else {
            // The marking was recorded above: a later replay of the deferred item must not redo it.
            let mut kept = item.clone();
            if let Some(obj) = kept.as_object_mut() {
                obj.remove("marking_code");
            }
            unknown.push(kept);
            continue;
        };
        // Refund payloads carry the original (positive) quantities; the stock goes back.
        // Stockless cafe dishes (track_stock = 0 + "Qoldiqsiz taomlar" on) never move stock, same as checkout.
        if !crate::cafe::menu::stockless_with(conn, &pid, cafe_stockless)? {
            let delta = if is_refund { qty.abs() } else { -qty.abs() };
            add_stock(conn, &pid, delta)?;
            // A variant line moves the variant too (unknown variant: only the product total moves).
            let vid = str_of(item, "variant_id");
            if !vid.is_empty() {
                crate::db::variants::add_variant_stock(conn, vid, delta)?;
            }
        }
        changed = true;
    }
    if unknown.is_empty() {
        return Ok(RemoteOutcome::Applied { catalog_changed: changed, warnings });
    }
    defer.push(serde_json::json!({"is_refund": is_refund, "items": unknown}));
    Ok(if changed { RemoteOutcome::Applied { catalog_changed: true, warnings } } else { RemoteOutcome::Deferred })
}

/// Records the DataMatrix codes of a sale made on another kassa in `remote_markings` (a refund frees them).
/// A code that is already known as sold (here or on a third kassa) is NOT an error: the sale already happened, so
/// the stock must still move; the clash comes back as a warning for the owner instead.
fn apply_markings(conn: &Connection, v: &Value, items: &[Value], is_refund: bool) -> DbResult<Vec<String>> {
    let mut warnings = Vec::new();
    let sale_id = str_of(v, "id");
    let sold_at = str_of(v, "created_at");
    for item in items {
        let code = str_of(item, "marking_code");
        if code.is_empty() {
            continue;
        }
        if is_refund {
            conn.execute("DELETE FROM remote_markings WHERE marking_code = ?1", params![code])?;
            continue;
        }
        let sold_here: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sold_markings WHERE marking_code = ?1)",
            params![code],
            |r| r.get(0),
        )?;
        let prior: Option<String> = conn
            .query_row("SELECT sale_id FROM remote_markings WHERE marking_code = ?1", params![code], |r| r.get(0))
            .optional()?;
        if sold_here || prior.as_deref().is_some_and(|p| p != sale_id) {
            warnings.push(format!("DataMatrix kodi ikki kassada sotilgan: {code}"));
        }
        conn.execute(
            "INSERT OR IGNORE INTO remote_markings (marking_code, sale_id, sold_at) VALUES (?1, ?2, ?3)",
            params![code, sale_id, sold_at],
        )?;
    }
    Ok(warnings)
}

/// Stocktake delta logic shared by the LAN path and the pull path. Returns `(any_applied, unmatched items)`; items
/// of products this kassa does not know are returned whole so the caller can defer them.
pub(crate) fn apply_audit_items(conn: &Connection, items: &[Value], _now: &str) -> DbResult<(bool, Vec<Value>)> {
    let mut unmatched: Vec<Value> = Vec::new();
    let mut applied = false;
    for item in items {
        let pid = item.get("product_id").and_then(Value::as_str).unwrap_or("");
        let bc = item.get("barcode").and_then(Value::as_str).unwrap_or("");
        let counted = item.get("counted_qty").and_then(Value::as_i64);
        let expected = item.get("expected_qty").and_then(Value::as_i64);
        let Some(cqty) = counted else { continue };
        if cqty < 0 || expected.is_some_and(|e| e < 0) {
            return Err(bad("inventory_audit: manfiy miqdor"));
        }
        // Apply the stocktake as a DELTA (counted - expected at count time) so sales made while the count
        // was running are not overwritten. Without `expected_qty` (legacy clients) use the absolute value.
        // No clamping: the stock is whatever the arithmetic says. Stock-only change: `updated_at` is not bumped.
        let updated = match expected {
            Some(exp) => conn.execute(
                "UPDATE products SET stock_qty = stock_qty + ?1 WHERE is_active = 1 AND (id = ?2 OR (barcode != '' AND barcode = ?3))",
                params![cqty - exp, pid, bc],
            )?,
            None => conn.execute(
                "UPDATE products SET stock_qty = ?1 WHERE is_active = 1 AND (id = ?2 OR (barcode != '' AND barcode = ?3))",
                params![cqty, pid, bc],
            )?,
        };
        if updated > 0 {
            applied = true;
        } else {
            unmatched.push(item.clone());
        }
    }
    Ok((applied, unmatched))
}

/// Items nobody can ever match (no id and no barcode) are not worth deferring.
pub(crate) fn matchable_items(items: Vec<Value>) -> Vec<Value> {
    items
        .into_iter()
        .filter(|i| !str_of(i, "product_id").is_empty() || !str_of(i, "barcode").is_empty())
        .collect()
}

fn apply_audit(conn: &Connection, ev: &RemoteEvent, retry: bool, defer: &mut Vec<Value>) -> DbResult<RemoteOutcome> {
    let items = ev.payload.get("items").and_then(Value::as_array).ok_or_else(|| bad("inventory_audit without items"))?;
    // The stocktake's own id is shared by every copy of it (phone event, desktop re-publication).
    let audit_id = match str_of(&ev.payload, "id") {
        "" => ev.event_id.as_str(),
        id => id,
    };
    if !retry && known(conn, audit_id)? {
        return Ok(RemoteOutcome::Duplicate);
    }
    let (any, unmatched) = apply_audit_items(conn, items, &now_iso())?;
    if !retry {
        mark_known(conn, audit_id)?;
    }
    let unmatched = matchable_items(unmatched);
    if !unmatched.is_empty() {
        defer.push(serde_json::json!({"id": audit_id, "items": unmatched}));
    }
    Ok(if any || defer.is_empty() { applied(any) } else { RemoteOutcome::Deferred })
}

fn apply_customer_tx(conn: &Connection, v: &Value) -> DbResult<RemoteOutcome> {
    let tx_id = str_of(v, "id");
    let kind = str_of(v, "tx_type");
    let amount = v.get("amount_uzs").and_then(Value::as_i64).unwrap_or(0);
    if tx_id.is_empty() || !matches!(kind, "debt" | "payment") || amount <= 0 {
        return Err(bad("customer_debt_tx: bad id/type/amount"));
    }
    let seen: Option<String> = conn
        .query_row("SELECT id FROM customer_debt_txs WHERE id = ?1", params![tx_id], |r| r.get(0))
        .optional()?;
    if seen.is_some() {
        return Ok(applied(false));
    }
    let now = now_iso();
    let name = str_of(v, "customer_name");
    let phone = match str_of(v, "customer_phone") {
        "" => str_of(v, "phone"),
        p => p,
    };
    let remote_cid = str_of(v, "customer_id");
    let mut found: Option<(String, i64)> = None;
    if !remote_cid.is_empty() {
        found = conn
            .query_row("SELECT id, debt_uzs FROM customers WHERE id = ?1", params![remote_cid], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
    }
    if found.is_none() && !phone.is_empty() {
        found = conn
            .query_row("SELECT id, debt_uzs FROM customers WHERE phone = ?1 LIMIT 1", params![phone], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
    }
    // A name alone identifies nobody: two different "Ali" must not share a ledger. Name fallback only when neither
    // the event nor the candidate has a phone; otherwise the remote id becomes a new customer.
    if found.is_none() && phone.is_empty() && !name.is_empty() {
        found = conn
            .query_row(
                "SELECT id, debt_uzs FROM customers WHERE full_name = ?1 COLLATE NOCASE AND phone = '' LIMIT 1",
                params![name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
    }
    let (cid, old_debt) = match found {
        Some(f) => f,
        None => {
            let id = if remote_cid.is_empty() { new_id() } else { remote_cid.to_string() };
            let full = if name.is_empty() { "Mijoz" } else { name };
            conn.execute(
                "INSERT INTO customers (id, full_name, phone, debt_uzs, notes, created_at, updated_at)
                 VALUES (?1, ?2, ?3, 0, '', ?4, ?4)",
                params![id, full, phone, now],
            )?;
            (id, 0)
        }
    };
    let new_debt = if kind == "payment" { (old_debt - amount).max(0) } else { old_debt.saturating_add(amount) };
    conn.execute("UPDATE customers SET debt_uzs = ?1, updated_at = ?2 WHERE id = ?3", params![new_debt, now, cid])?;
    let created = match str_of(v, "created_at") {
        "" => now.as_str(),
        c => c,
    };
    let method = match str_of(v, "payment_method") {
        "" => "cash",
        m => m,
    };
    conn.execute(
        "INSERT INTO customer_debt_txs (id, customer_id, sale_id, receipt_number, tx_type, payment_method,
            amount_uzs, balance_after_uzs, note, created_by, created_at)
         VALUES (?1, ?2, NULL, NULL, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![tx_id, cid, kind, method, amount, new_debt, str_of(v, "note"), str_of(v, "created_by"), created],
    )?;
    Ok(applied(false))
}

fn apply_supplier_tx(conn: &Connection, v: &Value) -> DbResult<RemoteOutcome> {
    let tx_id = str_of(v, "id");
    let kind = str_of(v, "tx_type");
    let amount = v.get("amount_uzs").and_then(Value::as_i64).unwrap_or(0);
    if tx_id.is_empty() || !matches!(kind, "debt" | "payment" | "advance" | "intake") || amount <= 0 {
        return Err(bad("supplier_tx: bad id/type/amount"));
    }
    let seen: Option<String> = conn
        .query_row("SELECT id FROM supplier_transactions WHERE id = ?1", params![tx_id], |r| r.get(0))
        .optional()?;
    if seen.is_some() {
        return Ok(applied(false));
    }
    let now = now_iso();
    let name = str_of(v, "supplier_name");
    let phone = str_of(v, "supplier_phone");
    let remote_sid = str_of(v, "supplier_id");
    let mut found: Option<(String, i64)> = None;
    if !remote_sid.is_empty() {
        found = conn
            .query_row("SELECT id, debt_uzs FROM suppliers WHERE id = ?1", params![remote_sid], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
    }
    if found.is_none() && !phone.is_empty() {
        found = conn
            .query_row("SELECT id, debt_uzs FROM suppliers WHERE phone = ?1 LIMIT 1", params![phone], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
    }
    // Same rule as customers: a bare name is trusted only when neither side has a phone.
    if found.is_none() && phone.is_empty() && !name.is_empty() {
        found = conn
            .query_row(
                "SELECT id, debt_uzs FROM suppliers WHERE name = ?1 COLLATE NOCASE AND phone = '' LIMIT 1",
                params![name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
    }
    let (sid, old_debt) = match found {
        Some(f) => f,
        None => {
            let id = if remote_sid.is_empty() { new_id() } else { remote_sid.to_string() };
            let full = if name.is_empty() { "Ta'minotchi" } else { name };
            conn.execute(
                "INSERT INTO suppliers (id, name, phone, notes, debt_uzs, deadline_at, created_at, updated_at)
                 VALUES (?1, ?2, ?3, '', 0, '', ?4, ?4)",
                params![id, full, phone, now],
            )?;
            (id, 0)
        }
    };
    // `delta_uzs` (signed balance change) wins: a fully paid intake line is a ledger entry with delta 0.
    let new_balance = match v.get("delta_uzs").and_then(Value::as_i64) {
        Some(d) => old_debt.saturating_add(d),
        None => match kind {
            "debt" | "intake" => old_debt.saturating_add(amount),
            "payment" | "advance" => old_debt.saturating_sub(amount),
            _ => old_debt,
        },
    };
    conn.execute(
        "UPDATE suppliers SET debt_uzs = ?1, updated_at = ?2,
            deadline_at = CASE WHEN ?1 <= 0 THEN '' ELSE deadline_at END
         WHERE id = ?3",
        params![new_balance, now, sid],
    )?;
    let created = match str_of(v, "created_at") {
        "" => now.as_str(),
        c => c,
    };
    conn.execute(
        "INSERT INTO supplier_transactions (id, supplier_id, tx_type, amount_uzs, balance_after_uzs, note, created_by, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![tx_id, sid, kind, amount, new_balance, str_of(v, "note"), str_of(v, "created_by"), created],
    )?;
    Ok(applied(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::products::{Product, UpsertProductInput};
    use serde_json::json;

    fn product(db: &Database, name: &str, barcode: &str, stock: i64) -> Product {
        db.upsert_product(UpsertProductInput {
            id: None,
            name: name.into(),
            barcode: barcode.into(),
            pack_barcode: None,
            category: "Ichimliklar".into(),
            pack_qty: 6,
            stock_qty: stock,
            min_stock_qty: 1,
            cost_price: 100,
            sale_price: 150,
            pack_sale_price: None,
            is_marked: false,
        })
        .expect("product")
    }

    fn ev(seq: i64, id: &str, kind: &str, payload: Value) -> RemoteEvent {
        RemoteEvent {
            seq,
            event_id: id.into(),
            device_id: "other-kassa".into(),
            event_type: kind.into(),
            entity_id: String::new(),
            payload,
            created_at: now_iso(),
        }
    }

    fn stock(db: &Database, id: &str) -> i64 {
        db.get_product_by_id(id).expect("product").stock_qty
    }

    fn outbox_len(db: &Database) -> usize {
        db.fetch_pending_outbox(500).expect("outbox").len()
    }

    #[test]
    fn intake_writeoff_sale_and_refund_move_stock_idempotently_without_echo() {
        let db = Database::open_in_memory().unwrap();
        let p = product(&db, "Fanta", "111", 10);
        let base = outbox_len(&db);
        let apply = |e: RemoteEvent| db.apply_remote_event(&e, "me").unwrap();

        let intake = ev(1, "e-in", "stock_intake", json!({"product_id": p.id, "total_base_qty": 12}));
        assert!(matches!(apply(intake.clone()), RemoteOutcome::Applied { catalog_changed: true, .. }));
        assert_eq!(stock(&db, &p.id), 22);
        assert_eq!(apply(intake), RemoteOutcome::Duplicate, "re-apply is a no-op");
        assert_eq!(stock(&db, &p.id), 22);

        apply(ev(2, "e-wo", "writeoff", json!({"product_id": p.id, "qty_base": 2})));
        assert_eq!(stock(&db, &p.id), 20);

        let sale = json!({"is_refund": false, "items": [{"product_id": p.id, "base_qty": 5}, {"product_id": "ghost", "base_qty": 9}]});
        apply(ev(3, "e-sale", "sale", sale));
        assert_eq!(stock(&db, &p.id), 15);
        let refund = json!({"is_refund": true, "total_uzs": -750, "items": [{"product_id": p.id, "base_qty": 2}]});
        apply(ev(4, "e-ref", "sale", refund));
        assert_eq!(stock(&db, &p.id), 17);

        let sales_rows: i64 = db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM sales", [], |r| r.get(0))?)).unwrap();
        assert_eq!(sales_rows, 0, "remote sales never become local sales");
        assert_eq!(outbox_len(&db), base, "applied remote events are never echoed to the outbox");
        assert_eq!(db.pull_cursor(), 4);
    }

    #[test]
    fn remote_sale_blocks_the_same_datamatrix_here_and_a_remote_refund_frees_it() {
        let db = Database::open_in_memory().unwrap();
        let p = product(&db, "Kola", "555", 10);
        let sale = json!({"id": "rs1", "is_refund": false, "items": [{"product_id": p.id, "base_qty": 1, "marking_code": "CODE-X"}]});
        db.apply_remote_event(&ev(1, "m1", "sale", sale), "me").unwrap();
        let cnt = |db: &Database| -> i64 {
            db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM remote_markings", [], |r| r.get(0))?)).unwrap()
        };
        assert_eq!(cnt(&db), 1);
        // a replay with the same sale id is not a clash
        let again = json!({"id": "rs1", "is_refund": false, "items": [{"product_id": p.id, "base_qty": 1, "marking_code": "CODE-X"}]});
        let out = db.apply_remote_event(&ev(2, "m2", "sale", again), "me").unwrap();
        assert!(matches!(&out, RemoteOutcome::Applied { warnings, .. } if warnings.is_empty()), "{out:?}");
        // a different sale of the same code is applied (stock moves) but reported
        let clash = json!({"id": "rs2", "is_refund": false, "items": [{"product_id": p.id, "base_qty": 1, "marking_code": "CODE-X"}]});
        let out = db.apply_remote_event(&ev(3, "m3", "sale", clash), "me").unwrap();
        assert!(matches!(&out, RemoteOutcome::Applied { warnings, .. } if warnings.len() == 1), "{out:?}");
        assert_eq!(stock(&db, &p.id), 7);
        // the local till refuses the code
        let shift = db.ensure_open_shift("T", 0).unwrap();
        let res = db.complete_sale(crate::db::sales::CheckoutInput { price_list_id: String::new(),
            split: None,
            shift_id: shift.id.clone(),
            cashier_name: "T".into(),
            payment_method: crate::db::sales::PaymentMethod::Cash,
            customer_name: String::new(),
            customer_phone: String::new(),
            discount_uzs: 0,
            paid_uzs: 0,
            items: vec![crate::db::sales::CheckoutItemInput {
                product_id: p.id.clone(),
                sold_as_pack: false,
                input_qty: 1,
                marking_code: Some("CODE-X".into()), variant_id: None,
            }],
            cafe: None,
        });
        assert!(matches!(res, Err(DbError::DuplicateMarking(_))));
        // a refund event frees the code
        let refund = json!({"id": "rr1", "is_refund": true, "items": [{"product_id": p.id, "base_qty": 1, "marking_code": "CODE-X"}]});
        db.apply_remote_event(&ev(4, "m4", "sale", refund), "me").unwrap();
        assert_eq!(cnt(&db), 0);
    }

    #[test]
    fn stock_may_go_negative_and_phone_style_intake_uses_packs() {
        let db = Database::open_in_memory().unwrap();
        let p = product(&db, "Cola", "222", 3);
        db.apply_remote_event(&ev(1, "s1", "sale", json!({"items": [{"product_id": p.id, "base_qty": 10}]})), "me").unwrap();
        assert_eq!(stock(&db, &p.id), -7);
        db.apply_remote_event(&ev(2, "s2", "stock_intake", json!({"barcode": "222", "packs_qty": 2, "units_qty": 1})), "me").unwrap();
        assert_eq!(stock(&db, &p.id), -7 + 13);
    }

    #[test]
    fn product_upsert_is_master_data_only_newer_wins_and_barcode_clash_keeps_local() {
        let db = Database::open_in_memory().unwrap();
        let local = product(&db, "Lokal", "333", 40);
        let mut remote = local.clone();
        remote.name = "Yangi nom".into();
        remote.sale_price = 999;
        remote.stock_qty = 5_000; // must be ignored
        remote.updated_at = (chrono::Utc::now() + chrono::Duration::seconds(60)).to_rfc3339();
        db.apply_remote_event(&ev(1, "p1", "product_upsert", serde_json::to_value(&remote).unwrap()), "me").unwrap();
        let got = db.get_product_by_id(&local.id).unwrap();
        assert_eq!((got.name.as_str(), got.sale_price, got.stock_qty), ("Yangi nom", 999, 40));

        // older update loses
        let mut stale = remote.clone();
        stale.name = "Eski".into();
        stale.updated_at = "2000-01-01T00:00:00+00:00".into();
        db.apply_remote_event(&ev(2, "p2", "product_upsert", serde_json::to_value(&stale).unwrap()), "me").unwrap();
        assert_eq!(db.get_product_by_id(&local.id).unwrap().name, "Yangi nom");

        // unknown product is inserted with zero stock, and nothing is echoed
        let before = outbox_len(&db);
        let mut fresh = remote.clone();
        fresh.id = "remote-new".into();
        fresh.barcode = "444".into();
        db.apply_remote_event(&ev(3, "p3", "product_upsert", serde_json::to_value(&fresh).unwrap()), "me").unwrap();
        assert_eq!(stock(&db, "remote-new"), 0);
        assert_eq!(outbox_len(&db), before);

        // barcode clash with a different id: local row kept, warning returned
        let mut clash = remote.clone();
        clash.id = "other-id".into();
        let out = db.apply_remote_event(&ev(4, "p4", "product_upsert", serde_json::to_value(&clash).unwrap()), "me").unwrap();
        assert!(matches!(&out, RemoteOutcome::Applied { warnings, .. } if warnings.len() == 1), "{out:?}");
        assert!(db.get_product_by_id("other-id").is_err());
    }

    #[test]
    fn audit_uses_the_lan_delta_logic_and_is_applied_once_across_both_routes() {
        let db = Database::open_in_memory().unwrap();
        let p = product(&db, "Suv", "555", 30);
        let payload = json!({"id": "audit-1", "items": [{"product_id": p.id, "barcode": "555", "expected_qty": 20, "counted_qty": 25}]});

        // LAN first ...
        let lan = crate::sync::local_http::mobile_events::MobileOutboxEvent { id: "audit-1".into(), event_type: "inventory_audit".into(), payload: payload.clone() };
        let mut changed = false;
        assert!(crate::sync::local_http::mobile_events::apply_mobile_event(&db, &lan, &mut changed));
        assert_eq!(stock(&db, &p.id), 35);
        // ... then the same stocktake arrives by pull (same event id, and a re-published copy with another id)
        assert_eq!(db.apply_remote_event(&ev(1, "audit-1", "inventory_audit", payload.clone()), "me").unwrap(), RemoteOutcome::Duplicate);
        assert_eq!(db.apply_remote_event(&ev(2, "re-pub", "inventory_audit", payload), "me").unwrap(), RemoteOutcome::Duplicate);
        assert_eq!(stock(&db, &p.id), 35, "applied exactly once");

        // pull first, then LAN
        let p2 = product(&db, "Sok", "556", 10);
        let payload2 = json!({"id": "audit-2", "items": [{"product_id": p2.id, "expected_qty": 10, "counted_qty": 12}]});
        db.apply_remote_event(&ev(3, "audit-2", "inventory_audit", payload2.clone()), "me").unwrap();
        assert_eq!(stock(&db, &p2.id), 12);
        assert!(crate::sync::local_http::mobile_events::is_event_processed(&db, "audit-2"));
        let lan2 = crate::sync::local_http::mobile_events::MobileOutboxEvent { id: "audit-2".into(), event_type: "inventory_audit".into(), payload: payload2 };
        assert!(crate::sync::local_http::mobile_events::apply_mobile_event(&db, &lan2, &mut changed));
        assert_eq!(stock(&db, &p2.id), 12);
    }

    #[test]
    fn remote_future_timestamps_are_clamped_and_never_lock_the_license_clock() {
        let now = "2026-12-26T10:00:00+00:00";
        assert_eq!(clamp_remote_timestamp("", now), now);
        assert_eq!(clamp_remote_timestamp("2030-01-01T00:00:00Z", now), now);
        assert_eq!(clamp_remote_timestamp("2026-12-26T10:03:00+00:00", now), "2026-12-26T10:03:00+00:00");
        assert_eq!(clamp_remote_timestamp("2026-12-20T10:00:00+05:00", now), "2026-12-20T10:00:00+05:00");
        assert_eq!(clamp_remote_timestamp("garbage", now), "garbage");

        let db = Database::open_in_memory().unwrap();
        let p = product(&db, "Fanta", "9001", 10);
        let intake = json!({"product_id": p.id, "total_base_qty": 6, "created_at": "2099-01-01T00:00:00+00:00"});
        db.apply_remote_event(&ev(1, "far-future", "stock_intake", intake), "me").unwrap();
        let newest: String = db
            .with_conn(|c| Ok(c.query_row("SELECT MAX(created_at) FROM stock_intakes", [], |r| r.get(0))?))
            .unwrap();
        assert!(!newest.starts_with("2099"), "stored created_at was {newest}");
    }

    #[test]
    fn customer_and_supplier_transactions_apply_once_and_create_unknown_parties() {
        let db = Database::open_in_memory().unwrap();
        let tx = json!({"id": "t1", "customer_id": "c-remote", "customer_name": "Aziz Karimov", "customer_phone": "+998901112233",
            "tx_type": "debt", "payment_method": "debt", "amount_uzs": 50_000, "balance_after_uzs": 50_000, "note": "", "created_by": "k2", "created_at": now_iso()});
        db.apply_remote_event(&ev(1, "ev-c1", "customer_debt_tx", tx.clone()), "me").unwrap();
        db.apply_remote_event(&ev(2, "ev-c1b", "customer_debt_tx", tx), "me").unwrap(); // same tx id, other event id
        let debt: i64 = db.with_conn(|c| Ok(c.query_row("SELECT debt_uzs FROM customers WHERE id = 'c-remote'", [], |r| r.get(0))?)).unwrap();
        assert_eq!(debt, 50_000);
        let pay = json!({"id": "t2", "customer_id": "someone-else", "customer_name": "aziz karimov", "tx_type": "payment", "payment_method": "cash", "amount_uzs": 20_000});
        db.apply_remote_event(&ev(3, "ev-c2", "customer_debt_tx", pay), "me").unwrap();
        let (debt, n): (i64, i64) = db
            .with_conn(|c| Ok((c.query_row("SELECT debt_uzs FROM customers WHERE id = 'c-remote'", [], |r| r.get(0))?, c.query_row("SELECT COUNT(*) FROM customers", [], |r| r.get(0))?)))
            .unwrap();
        // A name alone never merges ledgers when the existing customer has a phone: a new customer, balance untouched.
        assert_eq!((debt, n), (50_000, 2), "no name match against a customer who has a phone");

        let st = json!({"id": "s1", "supplier_id": "sup-r", "supplier_name": "Distribyutor", "tx_type": "debt", "amount_uzs": 100_000});
        db.apply_remote_event(&ev(4, "ev-s1", "supplier_tx", st), "me").unwrap();
        let sp = json!({"id": "s2", "supplier_id": "sup-r", "supplier_name": "Distribyutor", "tx_type": "payment", "amount_uzs": 40_000});
        db.apply_remote_event(&ev(5, "ev-s2", "supplier_tx", sp), "me").unwrap();
        let bal: i64 = db.with_conn(|c| Ok(c.query_row("SELECT debt_uzs FROM suppliers WHERE id = 'sup-r'", [], |r| r.get(0))?)).unwrap();
        assert_eq!(bal, 60_000);
        assert_eq!(outbox_len(&db), 0, "no echo");
    }

    #[test]
    fn unknown_malformed_and_own_events_never_block_the_cursor() {
        let db = Database::open_in_memory().unwrap();
        let p = product(&db, "Non", "666", 5);
        assert_eq!(db.apply_remote_event(&ev(1, "u1", "from_the_future", json!({})), "me").unwrap(), RemoteOutcome::Ignored);
        assert_eq!(db.apply_remote_event(&ev(2, "sc", "shift_close", json!({"id": "x"})), "me").unwrap(), RemoteOutcome::Ignored);
        let out = db.apply_remote_event(&ev(3, "m1", "stock_intake", json!({"product_id": p.id})), "me").unwrap();
        assert!(matches!(out, RemoteOutcome::Malformed(_)), "{out:?}");
        let out = db.apply_remote_event(&ev(4, "m2", "customer_debt_tx", json!({"id": "x", "tx_type": "debt", "amount_uzs": -5})), "me").unwrap();
        assert!(matches!(out, RemoteOutcome::Malformed(_)));
        let mut own = ev(5, "own1", "stock_intake", json!({"product_id": p.id, "total_base_qty": 100}));
        own.device_id = "me".into();
        assert_eq!(db.apply_remote_event(&own, "me").unwrap(), RemoteOutcome::Ignored);
        assert_eq!(stock(&db, &p.id), 5);
        assert_eq!(db.pull_cursor(), 5, "cursor advanced past every skipped event");
        assert!(db.is_remote_event_applied("m1"));
    }

    #[test]
    fn a_failed_event_rolls_back_stock_id_and_cursor_together() {
        let db = Database::open_in_memory().unwrap();
        let p = product(&db, "Chips", "777", 10);
        db.apply_remote_event(&ev(1, "ok", "stock_intake", json!({"product_id": p.id, "total_base_qty": 1})), "me").unwrap();
        // sabotage: the applied-id table disappears, so recording the id fails after the stock update
        db.with_conn(|c| Ok(c.execute_batch("DROP TABLE applied_remote_events")?)).unwrap();
        let res = db.apply_remote_event(&ev(2, "bad", "stock_intake", json!({"product_id": p.id, "total_base_qty": 50})), "me");
        assert!(res.is_err());
        assert_eq!(stock(&db, &p.id), 11, "stock change rolled back");
        assert_eq!(db.pull_cursor(), 1, "cursor not advanced");
    }

    #[test]
    fn cursor_only_moves_forward_and_kassa_no_is_validated() {
        let db = Database::open_in_memory().unwrap();
        db.advance_pull_cursor(10).unwrap();
        db.advance_pull_cursor(4).unwrap();
        assert_eq!(db.pull_cursor(), 10);
        assert_eq!(db.kassa_no(), 1);
        db.set_setting(SETTING_KASSA_NO, "7").unwrap();
        assert_eq!(db.kassa_no(), 7);
        db.set_setting(SETTING_KASSA_NO, "150").unwrap();
        assert_eq!(db.kassa_no(), 1);
        assert_eq!(format_receipt_no(2, 15), "K2-15");
    }

    #[test]
    fn shop_token_wins_over_the_legacy_token() {
        let db = Database::open_in_memory().unwrap();
        let legacy = db.get_setting("sync_token").unwrap().unwrap();
        assert_eq!(db.effective_sync_token(), legacy);
        db.store_shop_credentials(Some("shop-1"), Some("shop-token"));
        assert_eq!(db.effective_sync_token(), "shop-token");
        db.store_shop_credentials(None, Some("rotated"));
        assert_eq!(db.effective_sync_token(), "rotated");
        db.store_shop_credentials(Some(""), Some("  "));
        assert_eq!(db.effective_sync_token(), "rotated", "empty values never wipe the token");
    }

    #[test]
    fn sale_outbox_payload_carries_kassa_no() {
        let db = Database::open_in_memory().unwrap();
        db.set_setting(SETTING_KASSA_NO, "3").unwrap();
        let rec = crate::db::sales::SaleRecord {
            exchange_id: None,
            id: "s".into(), receipt_number: 9, shift_id: "sh".into(), cashier_name: "k".into(),
            payment_method: crate::db::sales::PaymentMethod::Cash, customer_name: String::new(),
            subtotal_uzs: 1, discount_uzs: 0, total_uzs: 1, paid_uzs: 1, change_uzs: 0, total_cost_uzs: 0,
            cash_uzs: 1, card_uzs: 0, debt_uzs: 0,
            net_profit_uzs: 1, is_refund: false, created_at: now_iso(), items: vec![], kassa_no: 0, cafe: None,
            price_list_id: String::new(), price_list_name: String::new(),
        };
        db.with_conn(|c| {
            let tx = c.transaction()?;
            enqueue_sale(&tx, &rec)?;
            tx.commit()?;
            Ok(())
        })
        .unwrap();
        let ev = db.fetch_pending_outbox(10).unwrap().pop().unwrap();
        assert_eq!(ev.event_type, "sale");
        assert_eq!(ev.payload["kassa_no"], 3);
        assert_eq!(ev.payload["receipt_number"], 9);
    }

    // ---- multi-kassa sync defects ----

    fn set_snapshot_stock(p: &Product, stock: i64) -> Product {
        let mut snap = p.clone();
        snap.stock_qty = stock;
        snap.updated_at = (chrono::Utc::now() + chrono::Duration::seconds(120)).to_rfc3339();
        snap
    }

    #[test]
    fn catalog_snapshot_never_double_counts_a_stock_delta_when_pull_is_active() {
        let db = Database::open_in_memory().unwrap();
        db.store_shop_credentials(Some("shop-1"), Some("shop-token"));
        let p = product(&db, "Fanta", "9001", 10);
        // other kassa sold 1 -> the server snapshot already says 9 ...
        let snap = set_snapshot_stock(&p, 9);
        let mut fresh = set_snapshot_stock(&p, 7);
        fresh.id = "new-on-server".into();
        fresh.barcode = "9002".into();
        db.merge_catalog_snapshot(&[snap, fresh]).unwrap();
        assert_eq!(stock(&db, &p.id), 10, "snapshot must not touch existing stock");
        assert_eq!(stock(&db, "new-on-server"), 0, "unknown product starts at 0, history arrives via pull");
        // ... and its sale delta is pulled afterwards: counted exactly once
        let sale = json!({"items": [{"product_id": p.id, "base_qty": 1}]});
        db.apply_remote_event(&ev(1, "other-sale", "sale", sale), "me").unwrap();
        assert_eq!(stock(&db, &p.id), 9);
        db.apply_remote_event(&ev(2, "new-intake", "stock_intake", json!({"product_id": "new-on-server", "total_base_qty": 7})), "me").unwrap();
        assert_eq!(stock(&db, "new-on-server"), 7);
    }

    #[test]
    fn catalog_snapshot_keeps_legacy_stock_overwrite_without_shop_token() {
        let db = Database::open_in_memory().unwrap();
        assert!(!db.pull_enabled());
        let p = product(&db, "Cola", "9003", 10);
        db.merge_catalog_snapshot(&[set_snapshot_stock(&p, 9)]).unwrap();
        assert_eq!(stock(&db, &p.id), 9);
    }

    fn lan(id: &str, kind: &str, payload: Value) -> crate::sync::local_http::mobile_events::MobileOutboxEvent {
        crate::sync::local_http::mobile_events::MobileOutboxEvent { id: id.into(), event_type: kind.into(), payload }
    }

    #[test]
    fn phone_event_by_lan_is_republished_under_its_own_id_and_applied_once() {
        use crate::sync::local_http::mobile_events::{apply_mobile_event, is_event_processed, mark_event_processed};
        let db = Database::open_in_memory().unwrap();
        let p = product(&db, "Suv", "9004", 10);
        let mut changed = false;
        let intake = json!({"product_id": p.id, "packs_qty": 1, "units_qty": 0, "unit_cost": 100, "paid_uzs": 600});
        let e = lan("phone-in-1", "stock_intake", intake.clone());
        assert!(apply_mobile_event(&db, &e, &mut changed));
        mark_event_processed(&db, &e.id);
        assert_eq!(stock(&db, &p.id), 16);
        let out = db.fetch_pending_outbox(500).unwrap();
        let published: Vec<_> = out.iter().filter(|o| o.event_type == "stock_intake").collect();
        assert_eq!(published.len(), 1);
        assert_eq!(published[0].id, "phone-in-1", "the server sees the phone's own event id");

        // the same event later arrives by pull (phone pushed to the cloud directly): dropped
        assert!(is_event_processed(&db, "phone-in-1"));
        assert_eq!(db.apply_remote_event(&ev(1, "phone-in-1", "stock_intake", intake), "me").unwrap(), RemoteOutcome::Duplicate);
        assert_eq!(stock(&db, &p.id), 16);

        // writeoff + product edit + audit keep the phone ids; an id that already sits in the outbox is not an error
        let wo = lan("phone-wo-1", "writeoff", json!({"product_id": p.id, "qty_base": 2, "reason": "sinish"}));
        assert!(apply_mobile_event(&db, &wo, &mut changed));
        let mut edit = db.get_product_by_id(&p.id).unwrap();
        edit.name = "Suv yangi".into();
        let pe = lan("phone-pe-1", "product_upsert", serde_json::to_value(&edit).unwrap());
        assert!(apply_mobile_event(&db, &pe, &mut changed));
        let au = lan("phone-au-1", "inventory_audit", json!({"id": "audit-x", "items": [{"product_id": p.id, "expected_qty": 14, "counted_qty": 15}]}));
        assert!(apply_mobile_event(&db, &au, &mut changed));
        let ids: Vec<String> = db.fetch_pending_outbox(500).unwrap().into_iter().map(|o| o.id).collect();
        for want in ["phone-wo-1", "phone-pe-1", "phone-au-1"] {
            assert_eq!(ids.iter().filter(|i| i.as_str() == want).count(), 1, "{want}");
        }
        let wo2 = lan("phone-wo-1", "writeoff", json!({"product_id": p.id, "qty_base": 1}));
        assert!(apply_mobile_event(&db, &wo2, &mut changed), "id collision in the outbox is treated as already published");
        assert_eq!(db.fetch_pending_outbox(500).unwrap().iter().filter(|o| o.id == "phone-wo-1").count(), 1);
    }

    fn parties(db: &Database) -> Vec<(String, String, String, i64)> {
        db.with_conn(|c| {
            let mut st = c.prepare("SELECT id, full_name, phone, debt_uzs FROM customers ORDER BY id")?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .unwrap()
    }

    #[test]
    fn debts_round_trip_between_two_kassas_without_echo_or_double_apply() {
        use crate::db::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod};
        let a = Database::open_in_memory().unwrap();
        let b = Database::open_in_memory().unwrap();
        a.set_setting(SETTING_KASSA_NO, "2").unwrap();
        let p = product(&a, "Fanta", "9100", 50);
        let shift = a.ensure_open_shift("Kassir", 0).unwrap();
        a.complete_sale(CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
            shift_id: shift.id.clone(),
            cashier_name: "Kassir".into(),
            payment_method: PaymentMethod::Debt,
            customer_name: "Aziz Karimov".into(),
            customer_phone: "+998901112233".into(),
            discount_uzs: 0,
            paid_uzs: 0,
            items: vec![CheckoutItemInput { product_id: p.id.clone(), sold_as_pack: false, input_qty: 2, marking_code: None, variant_id: None }],
        })
        .unwrap();
        let aziz = parties(&a).remove(0);
        assert_eq!(aziz.3, 300);
        a.record_customer_debt_tx(&aziz.0, "payment", 100, "cash", "", "Kassir").unwrap();
        a.create_customer("Bobur Aliyev", "+998909998877", 5_000, "", "Kassir").unwrap();
        let sup = a.create_supplier_with_deadline("Distribyutor", "+998711234567", "", 0, "").unwrap();
        a.record_supplier_transaction(&sup.id, "debt", 90_000, None, "", "Egasi").unwrap();
        a.record_supplier_transaction(&sup.id, "payment", 30_000, None, "", "Egasi").unwrap();

        let outbox = a.fetch_pending_outbox(500).unwrap();
        let debt_events: Vec<_> = outbox.iter().filter(|o| o.event_type == "customer_debt_tx").collect();
        assert_eq!(debt_events.len(), 3, "debt sale, payment, opening debt");
        for e in &debt_events {
            assert_eq!(e.payload["id"], e.entity_id.as_str(), "tx id is the idempotency key");
            assert_eq!(e.payload["kassa_no"], 2);
            assert!(!e.payload["customer_phone"].as_str().unwrap().is_empty());
        }
        // the sale event itself must not move customer balances on the other kassa
        let sale_ev = outbox.iter().find(|o| o.event_type == "sale").unwrap();
        b.apply_remote_event(&ev(1, &sale_ev.id, "sale", sale_ev.payload.clone()), "b").unwrap();
        assert!(parties(&b).is_empty());

        let mut seq = 1;
        for e in outbox.iter().filter(|o| matches!(o.event_type.as_str(), "customer_debt_tx" | "supplier_tx")) {
            seq += 1;
            b.apply_remote_event(&ev(seq, &e.id, &e.event_type, e.payload.clone()), "b").unwrap();
        }
        assert_eq!(parties(&a), parties(&b), "identical customer balances");
        let sup_bal = |d: &Database| -> i64 { d.with_conn(|c| Ok(c.query_row("SELECT debt_uzs FROM suppliers WHERE id = ?1", params![sup.id], |r| r.get(0))?)).unwrap() };
        assert_eq!((sup_bal(&a), sup_bal(&b)), (60_000, 60_000));
        let phone_b: String = b.with_conn(|c| Ok(c.query_row("SELECT phone FROM suppliers WHERE id = ?1", params![sup.id], |r| r.get(0))?)).unwrap();
        assert_eq!(phone_b, sup.phone);

        // replay is a no-op, nothing is echoed
        for e in outbox.iter().filter(|o| matches!(o.event_type.as_str(), "customer_debt_tx" | "supplier_tx")) {
            seq += 1;
            assert_eq!(b.apply_remote_event(&ev(seq, &e.id, &e.event_type, e.payload.clone()), "b").unwrap(), RemoteOutcome::Duplicate);
            // same tx under a fresh event id (server re-log) is still a no-op
            seq += 1;
            b.apply_remote_event(&ev(seq, &format!("again-{}", e.id), &e.event_type, e.payload.clone()), "b").unwrap();
        }
        assert_eq!(parties(&a), parties(&b));
        assert_eq!(sup_bal(&b), 60_000);
        assert_eq!(b.fetch_pending_outbox(500).unwrap().len(), 0, "no echo");
    }

    #[test]
    fn intake_debt_and_paid_intake_lines_sync_with_the_right_balance_effect() {
        let a = Database::open_in_memory().unwrap();
        let b = Database::open_in_memory().unwrap();
        let p = product(&a, "Sok", "9200", 0);
        let mk = |paid: i64| crate::db::intake::IntakeInput {
            supplier_id: None, supplier_name: "Kirim Ltd".into(), product_id: p.id.clone(), packs_qty: 1, units_qty: 0,
            entered_as_pack_cost: false, entered_price: 100, paid_uzs: paid, notes: String::new(), created_by: "Egasi".into(),
        };
        a.record_intake(mk(200)).unwrap(); // total 600, debt 400
        a.record_intake(mk(600)).unwrap(); // fully paid: ledger line only
        let txs: Vec<_> = a.fetch_pending_outbox(500).unwrap().into_iter().filter(|o| o.event_type == "supplier_tx").collect();
        assert_eq!(txs.len(), 2);
        for (i, e) in txs.iter().enumerate() {
            b.apply_remote_event(&ev(i as i64 + 1, &e.id, "supplier_tx", e.payload.clone()), "b").unwrap();
        }
        let bal = |d: &Database| -> i64 { d.with_conn(|c| Ok(c.query_row("SELECT debt_uzs FROM suppliers WHERE name = 'Kirim Ltd'", [], |r| r.get(0))?)).unwrap() };
        assert_eq!((bal(&a), bal(&b)), (400, 400));
    }

    #[test]
    fn remote_product_upsert_applies_sku_and_weighed_and_keeps_local_when_absent_or_clashing() {
        let db = Database::open_in_memory().unwrap();
        let local = product(&db, "Lokal", "9300", 5);
        let other = product(&db, "Boshqa", "9301", 5);
        db.upsert_product_with(
            UpsertProductInput { id: Some(other.id.clone()), name: "Boshqa".into(), barcode: "9301".into(), pack_barcode: None,
                category: "Ichimliklar".into(), pack_qty: 6, stock_qty: 5, min_stock_qty: 1, cost_price: 100, sale_price: 150,
                pack_sale_price: None, is_marked: false },
            crate::db::products::ProductExtras { sku: Some("Taken1".into()), is_weighed: None },
        ).unwrap();
        let later = |secs: i64| (chrono::Utc::now() + chrono::Duration::seconds(secs)).to_rfc3339();

        // applies sku + is_weighed
        let mut m = serde_json::to_value(&local).unwrap();
        m["sku"] = json!("KG7"); m["is_weighed"] = json!(true); m["updated_at"] = json!(later(60));
        db.apply_remote_event(&ev(1, "pu1", "product_upsert", m), "me").unwrap();
        let got = db.get_product_by_id(&local.id).unwrap();
        // The product has stock: dona <-> kg is refused (local unit kept, warning), the SKU still applies.
        assert_eq!((got.sku.as_str(), got.is_weighed, got.stock_qty), ("KG7", false, 5));

        // payload without the fields keeps the local values
        let mut m = serde_json::to_value(&local).unwrap();
        m.as_object_mut().unwrap().remove("sku");
        m.as_object_mut().unwrap().remove("is_weighed");
        m["name"] = json!("Lokal 2"); m["updated_at"] = json!(later(120));
        db.apply_remote_event(&ev(2, "pu2", "product_upsert", m), "me").unwrap();
        let got = db.get_product_by_id(&local.id).unwrap();
        assert_eq!((got.name.as_str(), got.sku.as_str(), got.is_weighed), ("Lokal 2", "KG7", false));

        // clash (case-insensitive) with an active product: local value stays + warning
        let mut m = serde_json::to_value(&local).unwrap();
        m["sku"] = json!("taken1"); m["updated_at"] = json!(later(180));
        let out = db.apply_remote_event(&ev(3, "pu3", "product_upsert", m), "me").unwrap();
        assert!(matches!(&out, RemoteOutcome::Applied { warnings, .. } if warnings.len() == 1), "{out:?}");
        assert_eq!(db.get_product_by_id(&local.id).unwrap().sku, "KG7");

        // server-relayed SKU decision (suffix added): adopted, with a notice; without `sku` the local value stays
        let mut m = serde_json::to_value(&local).unwrap();
        m["sku"] = json!("KG7-2"); m["sku_requested"] = json!("KG7"); m["sku_conflict"] = json!(true);
        m["updated_at"] = json!(later(200));
        let out = db.apply_remote_event(&ev(6, "pu6", "product_upsert", m.clone()), "me").unwrap();
        assert!(matches!(&out, RemoteOutcome::Applied { warnings, .. } if warnings.len() == 1), "{out:?}");
        assert_eq!(db.get_product_by_id(&local.id).unwrap().sku, "KG7-2");
        m.as_object_mut().unwrap().remove("sku");
        m["updated_at"] = json!(later(220));
        db.apply_remote_event(&ev(7, "pu7", "product_upsert", m), "me").unwrap();
        assert_eq!(db.get_product_by_id(&local.id).unwrap().sku, "KG7-2");

        // new product from remote gets its sku; a clashing/too long one is dropped with a warning
        let mut m = serde_json::to_value(&local).unwrap();
        m["id"] = json!("rem-1"); m["barcode"] = json!("9302"); m["sku"] = json!("NEW1"); m["is_weighed"] = json!(true);
        db.apply_remote_event(&ev(4, "pu4", "product_upsert", m.clone()), "me").unwrap();
        let got = db.get_product_by_id("rem-1").unwrap();
        assert_eq!((got.sku.as_str(), got.is_weighed, got.stock_qty), ("NEW1", true, 0));
        m["id"] = json!("rem-2"); m["barcode"] = json!("9303"); m["sku"] = json!("this-is-way-too-long");
        let out = db.apply_remote_event(&ev(5, "pu5", "product_upsert", m), "me").unwrap();
        assert!(matches!(&out, RemoteOutcome::Applied { warnings, .. } if warnings.len() == 1), "{out:?}");
        assert_eq!(db.get_product_by_id("rem-2").unwrap().sku, "1", "invalid remote SKU dropped, weighed product gets the next free number");

        // outgoing payloads carry both fields
        let ob = db.fetch_pending_outbox(500).unwrap();
        let last = ob.iter().rev().find(|o| o.event_type == "product_upsert").unwrap();
        assert!(last.payload.get("sku").is_some() && last.payload.get("is_weighed").is_some());
    }

    fn own_ev(seq: i64, id: &str, kind: &str, entity: &str, payload: Value) -> RemoteEvent {
        RemoteEvent { device_id: "me".into(), entity_id: entity.into(), ..ev(seq, id, kind, payload) }
    }

    #[test]
    fn own_events_are_ignored_in_a_normal_run_and_recovered_once_when_the_record_is_missing() {
        let db = Database::open_in_memory().unwrap();
        let p = product(&db, "Fanta", "111", 20);
        let sale = json!({"id": "lost-sale", "is_refund": false, "items": [{"product_id": p.id, "base_qty": 3}]});

        // Normal run: an own event is never applied.
        let normal = own_ev(1, "o-normal", "sale", "lost-sale", sale.clone());
        assert_eq!(db.apply_remote_event(&normal, "me").unwrap(), RemoteOutcome::Ignored);
        assert_eq!(stock(&db, &p.id), 20);

        // Recovery mode: the sale has no local record, so its stock movement is restored ...
        let lost = own_ev(2, "o-lost", "sale", "lost-sale", sale);
        let out = db.apply_remote_event_mode(&lost, "me", true).unwrap();
        assert!(matches!(out, RemoteOutcome::Applied { catalog_changed: true, .. }), "{out:?}");
        assert_eq!(stock(&db, &p.id), 17);
        // ... and exactly once.
        assert_eq!(db.apply_remote_event_mode(&lost, "me", true).unwrap(), RemoteOutcome::Duplicate);
        assert_eq!(stock(&db, &p.id), 17);

        // An own event whose record exists locally is left alone even in recovery mode.
        let kept = db.record_writeoff(&p.id, 2, "Singan", "x").unwrap();
        assert_eq!(stock(&db, &p.id), 15);
        let existing = own_ev(3, "o-wo", "writeoff", &kept.id, json!({"product_id": p.id, "qty_base": 2}));
        assert_eq!(db.apply_remote_event_mode(&existing, "me", true).unwrap(), RemoteOutcome::Ignored);
        assert_eq!(stock(&db, &p.id), 15);

        // Other event types of the own device are never recovered.
        let upsert = own_ev(4, "o-pu", "product_upsert", &p.id, json!({}));
        assert_eq!(db.apply_remote_event_mode(&upsert, "me", true).unwrap(), RemoteOutcome::Ignored);
    }

    #[test]
    fn own_recipe_stock_adjust_is_recovered_once_when_its_sale_is_missing() {
        let db = Database::open_in_memory().unwrap();
        let meat = product(&db, "Gosht", "222", 1_000);
        let adj = |sale_id: &str, reason: &str| {
            json!({"id": "x", "product_id": meat.id, "barcode": "222", "delta_base": -300, "reason": reason, "sale_id": sale_id})
        };

        // Normal run: never applied.
        let normal = own_ev(1, "ra-normal", "stock_adjust", &meat.id, adj("lost-sale", "retsept"));
        assert_eq!(db.apply_remote_event(&normal, "me").unwrap(), RemoteOutcome::Ignored);
        assert_eq!(stock(&db, &meat.id), 1_000);

        // Recovery: the sale that wrote it is missing locally -> the deduction is restored, exactly once.
        let lost = own_ev(2, "ra-lost", "stock_adjust", &meat.id, adj("lost-sale", "retsept"));
        assert!(matches!(db.apply_remote_event_mode(&lost, "me", true).unwrap(), RemoteOutcome::Applied { .. }));
        assert_eq!(stock(&db, &meat.id), 700);
        assert_eq!(db.apply_remote_event_mode(&lost, "me", true).unwrap(), RemoteOutcome::Duplicate);
        assert_eq!(stock(&db, &meat.id), 700);

        // The sale exists locally (its deduction was written in the same transaction): left alone.
        let shift = db.ensure_open_shift("T", 0).unwrap();
        let sale = db
            .complete_sale(crate::db::sales::CheckoutInput { price_list_id: String::new(),
                split: None,
                shift_id: shift.id.clone(),
                cashier_name: "T".into(),
                payment_method: crate::db::sales::PaymentMethod::Cash,
                customer_name: String::new(),
                customer_phone: String::new(),
                discount_uzs: 0,
                paid_uzs: 0,
                items: vec![crate::db::sales::CheckoutItemInput {
                    product_id: meat.id.clone(),
                    sold_as_pack: false,
                    input_qty: 1,
                    marking_code: None, variant_id: None,
                }],
                cafe: None,
            })
            .unwrap();
        assert_eq!(stock(&db, &meat.id), 699);
        let present = own_ev(3, "ra-present", "stock_adjust", &meat.id, adj(&sale.id, "retsept"));
        assert_eq!(db.apply_remote_event_mode(&present, "me", true).unwrap(), RemoteOutcome::Ignored);
        // Manual corrections and adjusts without a sale id are never recovered.
        let manual = own_ev(4, "ra-manual", "stock_adjust", &meat.id, adj("lost-sale", "Inventarizatsiya"));
        assert_eq!(db.apply_remote_event_mode(&manual, "me", true).unwrap(), RemoteOutcome::Ignored);
        let no_sale = own_ev(5, "ra-nosale", "stock_adjust", &meat.id, adj("", "retsept"));
        assert_eq!(db.apply_remote_event_mode(&no_sale, "me", true).unwrap(), RemoteOutcome::Ignored);
        assert_eq!(stock(&db, &meat.id), 699);
    }

    #[test]
    fn pulled_sale_of_a_track_stock_zero_product_moves_stock_in_a_shop() {
        let db = Database::open_in_memory().unwrap();
        let p = product(&db, "Somsa", "333", 10);
        db.set_track_stock(&p.id, false).unwrap();
        // shop (no cafe features): track_stock alone means nothing, the stock moves like on the selling kassa
        let sale = json!({"id": "ps1", "is_refund": false, "items": [{"product_id": p.id, "base_qty": 4}]});
        db.apply_remote_event(&ev(1, "ps-1", "sale", sale), "me").unwrap();
        assert_eq!(stock(&db, &p.id), 6);
        let refund = json!({"id": "pr1", "is_refund": true, "items": [{"product_id": p.id, "base_qty": 4}]});
        db.apply_remote_event(&ev(2, "ps-2", "sale", refund), "me").unwrap();
        assert_eq!(stock(&db, &p.id), 10);
    }

    #[test]
    fn own_intake_is_recovered_exactly_once() {
        let db = Database::open_in_memory().unwrap();
        let p = product(&db, "Fanta", "333", 5);
        let intake = json!({"product_id": p.id, "total_base_qty": 6});
        let lost = own_ev(1, "o-intake", "stock_intake", "lost-intake", intake);
        assert_eq!(db.apply_remote_event(&lost, "me").unwrap(), RemoteOutcome::Ignored);
        assert_eq!(stock(&db, &p.id), 5);
        // Ignored in the normal run marks the id known; a fresh id in recovery mode is applied.
        let again = own_ev(2, "o-intake-2", "stock_intake", "lost-intake", json!({"product_id": p.id, "total_base_qty": 6}));
        let out = db.apply_remote_event_mode(&again, "me", true).unwrap();
        assert!(matches!(out, RemoteOutcome::Applied { .. }), "{out:?}");
        assert_eq!(stock(&db, &p.id), 11);
        assert_eq!(db.apply_remote_event_mode(&again, "me", true).unwrap(), RemoteOutcome::Duplicate);
        assert_eq!(stock(&db, &p.id), 11);
    }

    #[test]
    fn recovery_is_armed_for_a_young_database_and_never_for_one_with_history() {
        let young = Database::open_in_memory().unwrap();
        assert!(!young.own_recovery_pending());
        assert!(young.arm_own_recovery_if_young().unwrap());
        assert!(young.own_recovery_pending());
        assert_eq!(young.pull_cursor(), 0);
        young.finish_own_recovery().unwrap();
        assert!(!young.own_recovery_pending());
        assert!(!young.arm_own_recovery_if_young().unwrap(), "evaluated once only");

        // A database with an intake is "old": a normal run stays unchanged.
        let old = Database::open_in_memory().unwrap();
        let p = product(&old, "Kola", "222", 0);
        old.record_intake(crate::db::intake::IntakeInput {
            supplier_id: None,
            supplier_name: "S".into(),
            product_id: p.id.clone(),
            packs_qty: 0,
            units_qty: 6,
            entered_as_pack_cost: false,
            entered_price: 100,
            paid_uzs: 600,
            notes: String::new(),
            created_by: "t".into(),
        })
        .unwrap();
        assert!(!old.arm_own_recovery_if_young().unwrap());
        assert!(!old.own_recovery_pending());
    }

    #[test]
    fn begin_recovery_rewinds_the_cursor_but_keeps_applied_ids() {
        let db = Database::open_in_memory().unwrap();
        let p = product(&db, "Fanta", "111", 10);
        db.apply_remote_event(&ev(7, "x1", "stock_intake", json!({"product_id": p.id, "total_base_qty": 5})), "me").unwrap();
        assert_eq!(db.pull_cursor(), 7);
        db.begin_own_recovery().unwrap();
        assert_eq!(db.pull_cursor(), 0);
        assert!(db.own_recovery_pending());
        assert_eq!(stock(&db, &p.id), 15);
        // replaying the old event after the rewind does not double-count
        let out = db.apply_remote_event(&ev(7, "x1", "stock_intake", json!({"product_id": p.id, "total_base_qty": 5})), "me").unwrap();
        assert_eq!(out, RemoteOutcome::Duplicate);
        assert_eq!(stock(&db, &p.id), 15);
    }

    #[test]
    fn another_device_with_the_same_kassa_number_is_reported_once() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(db.kassa_no(), 1);
        let sale = |seq: i64, id: &str, device: &str, kassa: i64| RemoteEvent {
            device_id: device.into(),
            ..ev(seq, id, "sale", json!({"id": id, "is_refund": false, "kassa_no": kassa, "items": []}))
        };
        let base = db.pending_crash_log_count().unwrap();
        db.apply_remote_event(&sale(1, "c1", "dev-b", 2), "me").unwrap();
        assert_eq!(db.pending_crash_log_count().unwrap(), base, "a different number is fine");
        db.apply_remote_event(&sale(2, "c2", "dev-b", 1), "me").unwrap();
        assert_eq!(db.pending_crash_log_count().unwrap(), base + 1, "same number as this kassa: warned");
        db.apply_remote_event(&sale(3, "c3", "dev-b", 1), "me").unwrap();
        assert_eq!(db.pending_crash_log_count().unwrap(), base + 1, "only once per device");
        db.apply_remote_event(&sale(4, "c4", "dev-c", 1), "me").unwrap();
        assert_eq!(db.pending_crash_log_count().unwrap(), base + 2, "a second clashing device is a new warning");
    }
}
