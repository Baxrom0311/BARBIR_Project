//! Loyalty / cashback by phone number (phase 4, module switch `loyalty`). Spec:
//! `docs/superpowers/specs/2026-12-26-cafe-phase4-loyalty.md`.
//!
//! - The customer is a normalized phone number (`+998 90 123 45 67`, [`crate::validation::validate_uz_phone`]).
//! - Ledger: append-only `cafe_loyalty_entries` (UUID v7 id, phone, delta, sale_id, kind, created_at). The balance is
//!   the sum of a phone's entries; nothing is ever updated in place, so pulled entries from other kassas converge.
//! - Paying with bonus is a DISCOUNT of the sale (`sales.discount_uzs` includes it): the receipt total, the shift
//!   money and the fiscal receipt only ever see money that was really paid.
//! - Every entry is written in the SAME transaction as its sale / refund, with a `loyalty_entry` outbox row.
//!
//! Inert for shops and with the switch off: checkout carries no `CafeOrderMeta.loyalty`, no rows, no events.
use super::features::{CafeFeatures, KEY_CAFE_FEATURES};
use crate::db::remote::RemoteOutcome;
use crate::db::{enqueue_outbox, format_uzs, new_id, now_iso, Database, DbError, DbResult};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

/// Sync event type of one ledger entry (payload = [`LoyaltyEntry`]).
pub const EVENT_TYPE: &str = "loyalty_entry";
pub const KIND_EARN: &str = "earn";
pub const KIND_SPEND: &str = "spend";
pub const KIND_REFUND: &str = "refund_reversal";

/// What the till sends with a cafe sale ([`super::CafeOrderMeta::loyalty`]): the customer's phone and the bonus the
/// cashier chose to spend (0 = only earn). The transaction re-checks the amount against the live balance and cap.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LoyaltyUse {
    pub phone: String,
    #[serde(default)]
    pub spend_uzs: i64,
}

/// Receipt lines of a loyalty sale ("Bonus: -X so'm", "Bonus +Z", "Bonus qoldig'i: Y"). Never synced.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoyaltyReceipt {
    pub phone: String,
    /// Bonus spent on this receipt (it is part of `discount_uzs`).
    pub spent: i64,
    /// Bonus earned by this receipt.
    pub earned: i64,
    /// Balance right after this receipt.
    pub balance: i64,
}

/// One ledger entry, also the `loyalty_entry` sync payload.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LoyaltyEntry {
    pub id: String,
    pub phone: String,
    pub delta: i64,
    #[serde(default)]
    pub sale_id: String,
    pub kind: String,
    pub created_at: String,
}

/// The owner's loyalty rules (from [`CafeFeatures`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoyaltySettings {
    pub pct: u32,
    pub min_sale: i64,
    pub max_share_pct: u32,
}

impl LoyaltySettings {
    /// `None` unless the business is a cafe / fast-food with the `loyalty` switch on.
    pub fn from_features(f: &CafeFeatures) -> Option<Self> {
        f.loyalty_on().then(|| Self {
            pct: f.loyalty_pct.min(super::features::MAX_LOYALTY_PCT),
            min_sale: f.loyalty_min_sale.max(0),
            max_share_pct: f.loyalty_max_share_pct.min(100),
        })
    }
}

/// Bonus earned by a receipt that brought `paid` so'm of real money: `floor(paid * pct / 100)`, 0 below `min_sale`.
pub fn earn_amount(paid: i64, pct: u32, min_sale: i64) -> i64 {
    if paid <= 0 || pct == 0 || paid < min_sale {
        return 0;
    }
    i64::try_from(i128::from(paid) * i128::from(pct) / 100).unwrap_or(0)
}

/// Most bonus a receipt of `base` so'm (after the manual discount, before the service charge) may take:
/// `min(balance, floor(base * max_share_pct / 100))`, never negative.
pub fn spend_cap(balance: i64, base: i64, max_share_pct: u32) -> i64 {
    if balance <= 0 || base <= 0 {
        return 0;
    }
    let share = i64::try_from(i128::from(base) * i128::from(max_share_pct.min(100)) / 100).unwrap_or(0);
    balance.min(share).max(0)
}

/// Offline guard of a multi-kassa shop: what a phone may spend at this kassa =
/// `min(local balance, cloud-confirmed balance - this kassa's unsynced spends)`, never negative.
/// `confirmed` = the ledger without this kassa's entries still waiting in the outbox (`pending`): pulled lines,
/// restore-snapshot lines and own lines the server accepted (or rejected for good — `failed` rows are not waiting
/// for anything, so they never block a balance forever). In effect bonus earned here offline waits for the cloud.
/// It does NOT stop two offline kassas from spending the same confirmed balance; see the spec.
pub fn offline_spendable(balance: i64, confirmed: i64, unsynced_spend: i64) -> i64 {
    balance.min(confirmed.saturating_sub(unsynced_spend.max(0))).max(0)
}

/// The ledger key: `+998 90 123 45 67`. Empty / invalid numbers are an error (Uzbek message).
pub fn normalize_phone(raw: &str) -> DbResult<String> {
    crate::validation::validate_uz_phone(raw, true)
}

pub fn migrate_loyalty(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS cafe_loyalty_entries (
            id TEXT PRIMARY KEY,
            phone TEXT NOT NULL,
            delta INTEGER NOT NULL,
            sale_id TEXT NOT NULL DEFAULT '',
            kind TEXT NOT NULL,
            created_at TEXT NOT NULL,
            UNIQUE(sale_id, kind, phone)
        );
        CREATE INDEX IF NOT EXISTS idx_cafe_loyalty_phone ON cafe_loyalty_entries(phone, created_at);",
    )
}

/// The stored loyalty rules read on an open connection (inside a transaction). Broken / missing / shop = `None`.
fn settings_conn(conn: &Connection) -> Option<LoyaltySettings> {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", params![KEY_CAFE_FEATURES], |r| r.get::<_, String>(0))
        .optional()
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<CafeFeatures>(&raw).ok())
        .filter(|f| matches!(f.business_type.as_str(), "fastfood" | "cafe"))
        .and_then(|f| LoyaltySettings::from_features(&f))
}

pub(crate) fn balance_conn(conn: &Connection, phone: &str) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT COALESCE(SUM(delta), 0) FROM cafe_loyalty_entries WHERE phone = ?1",
        params![phone],
        |r| r.get(0),
    )
}

/// `(earn, spend)` of `phone` written by THIS kassa whose outbox row is still `pending` (not yet accepted by the
/// server): earn = sum of positive deltas, spend = sum of |negative deltas|. `failed` rows are deliberately left
/// out: the server refused them for good, nothing will ever confirm them. Reads only unsynced outbox rows (status
/// index) and the ledger primary key.
pub(crate) fn pending_conn(conn: &Connection, phone: &str) -> rusqlite::Result<(i64, i64)> {
    conn.query_row(
        "SELECT COALESCE(SUM(CASE WHEN e.delta > 0 THEN e.delta ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN e.delta < 0 THEN -e.delta ELSE 0 END), 0)
         FROM sync_outbox o JOIN cafe_loyalty_entries e ON e.id = o.entity_id
         WHERE o.status = 'pending' AND o.event_type = ?1 AND e.phone = ?2",
        params![EVENT_TYPE, phone],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
}

/// Settings key set (once, to the first such device id) when a pulled `sale` / `loyalty_entry` / shift event of
/// ANOTHER device arrives: proof that a second kassa sells for this shop. Phones (the Flutter app pushes only stock /
/// catalog events) and the web panel never set it. A shop sync token alone proves nothing: every licensed kassa
/// stores one, single kassas included.
pub const SETTING_PEER_KASSA: &str = "cafe_peer_kassa_seen";

/// Pulled event types that only a selling kassa produces.
fn is_kassa_event(event_type: &str) -> bool {
    matches!(event_type, "sale" | EVENT_TYPE | "shift_open" | "shift_close" | "cash_op")
}

/// Called by the pull (inside its transaction) for every NEW event of another device: remembers that this shop has
/// a second kassa. Cheap: one `INSERT OR IGNORE` only for kassa event types.
pub(crate) fn note_remote_device(conn: &Connection, event_type: &str, device_id: &str) -> rusqlite::Result<()> {
    let device = device_id.trim();
    if device.is_empty() || !is_kassa_event(event_type) {
        return Ok(());
    }
    conn.execute(
        "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
        params![SETTING_PEER_KASSA, device],
    )?;
    Ok(())
}

/// The shop has more than one selling kassa (another device's sale / loyalty / shift event was ever pulled). Only
/// then can a balance be spent twice while offline; a single kassa keeps the plain balance so its customers can
/// always spend what they earned, online or not.
fn multi_kassa_conn(conn: &Connection) -> bool {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", params![SETTING_PEER_KASSA], |r| r.get::<_, String>(0))
        .optional()
        .ok()
        .flatten()
        .is_some_and(|t| !t.trim().is_empty())
}

/// Balance a phone may spend now (the UI and [`plan_tx`] use the same number): the plain ledger balance on a single
/// kassa; on a multi-kassa shop [`offline_spendable`]. Online the outbox drains every 10 s, so both are the same;
/// offline, bonus earned here only becomes spendable once the cloud has it.
pub(crate) fn spendable_conn(conn: &Connection, phone: &str) -> rusqlite::Result<i64> {
    let balance = balance_conn(conn, phone)?;
    if !multi_kassa_conn(conn) {
        return Ok(balance.max(0));
    }
    let (pending_earn, pending_spend) = pending_conn(conn, phone)?;
    let confirmed = balance.saturating_sub(pending_earn).saturating_add(pending_spend);
    Ok(offline_spendable(balance, confirmed, pending_spend))
}

/// Checked loyalty part of one checkout (see [`plan_tx`]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SalePlan {
    pub phone: String,
    pub spend: i64,
    pub settings: LoyaltySettings,
}

/// Checkout step 1, inside the sale transaction after the manual discount checks: validates the requested bonus
/// against the LIVE balance and the cap of `base` (subtotal minus the manual discount). `None` = no loyalty on this
/// sale (no phone, or the module is off and nothing is spent). Spending while the module is off is refused.
pub(crate) fn plan_tx(conn: &Connection, wanted: Option<&LoyaltyUse>, base: i64) -> DbResult<Option<SalePlan>> {
    let Some(u) = wanted else { return Ok(None) };
    if u.spend_uzs < 0 {
        return Err(DbError::Validation("Bonus summasi manfiy bo'lishi mumkin emas".into()));
    }
    if u.phone.trim().is_empty() && u.spend_uzs == 0 {
        return Ok(None);
    }
    let Some(settings) = settings_conn(conn) else {
        if u.spend_uzs > 0 {
            return Err(DbError::Validation("Bonus tizimi o'chirilgan: bonus bilan to'lab bo'lmaydi".into()));
        }
        return Ok(None);
    };
    let phone = normalize_phone(&u.phone)?;
    if u.spend_uzs > 0 {
        // Spendable, not the raw balance: on a multi-kassa shop this kassa's unsynced credits wait for the cloud.
        let cap = spend_cap(spendable_conn(conn, &phone)?, base, settings.max_share_pct);
        if u.spend_uzs > cap {
            return Err(DbError::Validation(format!(
                "Bonus yetarli emas: bu chekda eng ko'pi {} so'm bonus bilan to'lash mumkin",
                format_uzs(cap)
            )));
        }
    }
    Ok(Some(SalePlan { phone, spend: u.spend_uzs, settings }))
}

/// Checkout step 2, after the sale row exists: the spend and earn entries (with their outbox rows) in the same
/// transaction. `earn_base` = money really received (total after bonus, without the nasiya part).
pub(crate) fn record_sale_tx(
    conn: &Connection,
    plan: &SalePlan,
    sale_id: &str,
    earn_base: i64,
    now: &str,
) -> DbResult<LoyaltyReceipt> {
    let earned = earn_amount(earn_base, plan.settings.pct, plan.settings.min_sale);
    if plan.spend > 0 {
        insert_local(conn, &entry(&plan.phone, -plan.spend, sale_id, KIND_SPEND, now))?;
    }
    if earned > 0 {
        insert_local(conn, &entry(&plan.phone, earned, sale_id, KIND_EARN, now))?;
    }
    let balance = balance_conn(conn, &plan.phone)?;
    Ok(LoyaltyReceipt { phone: plan.phone.clone(), spent: plan.spend, earned, balance })
}

fn entry(phone: &str, delta: i64, sale_id: &str, kind: &str, now: &str) -> LoyaltyEntry {
    LoyaltyEntry {
        id: new_id(),
        phone: phone.to_string(),
        delta,
        sale_id: sale_id.to_string(),
        kind: kind.to_string(),
        created_at: now.to_string(),
    }
}

/// A local entry and its `loyalty_entry` outbox row. A clash is a bug: the error rolls the whole sale back.
fn insert_local(conn: &Connection, e: &LoyaltyEntry) -> DbResult<()> {
    conn.execute(
        "INSERT INTO cafe_loyalty_entries (id, phone, delta, sale_id, kind, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![e.id, e.phone, e.delta, e.sale_id, e.kind, e.created_at],
    )?;
    enqueue_outbox(conn, EVENT_TYPE, &e.id, e)?;
    Ok(())
}

/// Refund of `sale_id` (same transaction as the refund): one `refund_reversal` entry per phone cancels the earn AND
/// the spend of that sale (delta = -(earn + spend)), so the bonus spent comes back and the bonus earned goes away.
/// No-op for sales without loyalty entries (shops, loyalty off) or when the sale is already reversed.
pub(crate) fn refund_tx(conn: &Connection, sale_id: &str, now: &str) -> DbResult<()> {
    let sums: Vec<(String, i64)> = {
        let mut stmt = conn.prepare(
            "SELECT phone, COALESCE(SUM(delta), 0) FROM cafe_loyalty_entries
             WHERE sale_id = ?1 AND kind IN ('earn', 'spend')
             GROUP BY phone ORDER BY phone",
        )?;
        let rows = stmt
            .query_map(params![sale_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    for (phone, sum) in sums {
        if sum == 0 {
            continue;
        }
        let done: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM cafe_loyalty_entries WHERE sale_id = ?1 AND kind = ?2 AND phone = ?3)",
            params![sale_id, KIND_REFUND, phone],
            |r| r.get(0),
        )?;
        if !done {
            insert_local(conn, &entry(&phone, -sum, sale_id, KIND_REFUND, now))?;
        }
    }
    Ok(())
}

/// Pulled `loyalty_entry` (another kassa of the shop): stored once (`INSERT OR IGNORE` on the id and on
/// (sale_id, kind, phone)), never queued again. Stored whatever the local switch says, so balances converge.
pub(crate) fn apply_remote(conn: &Connection, payload: &serde_json::Value) -> DbResult<RemoteOutcome> {
    insert_remote(conn, payload)?;
    Ok(RemoteOutcome::Applied { catalog_changed: false, warnings: Vec::new() })
}

/// Validates and `INSERT OR IGNORE`s one remote ledger line; true when it was new locally.
fn insert_remote(conn: &Connection, payload: &serde_json::Value) -> DbResult<bool> {
    let e: LoyaltyEntry = serde_json::from_value(payload.clone())
        .map_err(|err| DbError::Validation(format!("loyalty_entry: {err}")))?;
    let id = e.id.trim();
    if id.is_empty() || id.len() > 64 || e.sale_id.trim().len() > 64 {
        return Err(DbError::Validation("loyalty_entry: bad id".into()));
    }
    let kind_ok = match e.kind.as_str() {
        KIND_EARN => e.delta > 0,
        KIND_SPEND => e.delta < 0,
        KIND_REFUND => e.delta != 0,
        _ => false,
    };
    if !kind_ok {
        return Err(DbError::Validation(format!("loyalty_entry: bad kind/delta {} {}", e.kind, e.delta)));
    }
    let phone = normalize_phone(&e.phone).map_err(|err| DbError::Validation(format!("loyalty_entry: {err}")))?;
    let created = crate::db::remote::clamp_remote_timestamp(&e.created_at, &now_iso());
    let n = conn.execute(
        "INSERT OR IGNORE INTO cafe_loyalty_entries (id, phone, delta, sale_id, kind, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, phone, e.delta, e.sale_id.trim(), e.kind, created],
    )?;
    Ok(n > 0)
}

/// Receipt lines of `sale_id` (reprint): spent / earned of that sale and the phone's balance as of that sale.
pub(crate) fn receipt_for_sale_conn(conn: &Connection, sale_id: &str) -> rusqlite::Result<Option<LoyaltyReceipt>> {
    let rows: Vec<(String, String, i64, String)> = {
        let mut stmt = conn.prepare(
            "SELECT phone, kind, delta, created_at FROM cafe_loyalty_entries
             WHERE sale_id = ?1 AND kind IN ('earn', 'spend') ORDER BY created_at, id",
        )?;
        let rows = stmt
            .query_map(params![sale_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    let Some((phone, _, _, _)) = rows.first().cloned() else { return Ok(None) };
    let mut out = LoyaltyReceipt { phone: phone.clone(), ..LoyaltyReceipt::default() };
    let mut at = String::new();
    for (p, kind, delta, created) in &rows {
        if *p != phone {
            continue;
        }
        if kind == KIND_SPEND {
            out.spent = out.spent.saturating_sub(*delta);
        } else {
            out.earned = out.earned.saturating_add(*delta);
        }
        if *created > at {
            at = created.clone();
        }
    }
    out.balance = conn.query_row(
        "SELECT COALESCE(SUM(delta), 0) FROM cafe_loyalty_entries WHERE phone = ?1 AND created_at <= ?2",
        params![phone, at],
        |r| r.get(0),
    )?;
    Ok(Some(out))
}

/// Outcome of importing one page of the `loyalty` restore-snapshot section.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SnapshotImport {
    /// Lines that were new locally.
    pub inserted: usize,
    /// Lines already present (same id, or the same sale/kind/phone).
    pub known: usize,
    /// Malformed lines skipped (bad phone, kind/sign mismatch, ...).
    pub skipped: usize,
}

impl Database {
    /// Imports one page of `GET /api/v1/restore/snapshot?section=loyalty` (items = `loyalty_entry` payloads) in ONE
    /// transaction: `INSERT OR IGNORE` through the same validation as a pulled entry, never queued to the outbox.
    /// Idempotent (a second import of the same page inserts nothing). Runs whatever the local switch says, so the
    /// balances of a restored kassa match the cloud; an empty page (loyalty never used) changes nothing.
    pub fn import_loyalty_snapshot(&self, items: &[serde_json::Value]) -> DbResult<SnapshotImport> {
        if items.is_empty() {
            return Ok(SnapshotImport::default());
        }
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut out = SnapshotImport::default();
            for item in items {
                match insert_remote(&tx, item) {
                    Ok(true) => out.inserted += 1,
                    Ok(false) => out.known += 1,
                    Err(DbError::Validation(_)) => out.skipped += 1,
                    Err(e) => return Err(e),
                }
            }
            tx.commit()?;
            Ok(out)
        })
    }

    /// Balance of a phone (any format `validate_uz_phone` accepts). Invalid phone = error (Uzbek message).
    pub fn loyalty_balance(&self, raw_phone: &str) -> DbResult<i64> {
        let phone = normalize_phone(raw_phone)?;
        self.with_conn(|conn| Ok(balance_conn(conn, &phone)?))
    }

    /// `(balance, spendable)` of a phone (see [`spendable_conn`]); spendable < balance only on a multi-kassa shop
    /// with bonus credited here that the server has not accepted yet. Invalid phone = error (Uzbek message).
    pub fn loyalty_balance_spendable(&self, raw_phone: &str) -> DbResult<(i64, i64)> {
        let phone = normalize_phone(raw_phone)?;
        self.with_conn(|conn| Ok((balance_conn(conn, &phone)?, spendable_conn(conn, &phone)?)))
    }

    /// Newest-first entries of a phone.
    pub fn loyalty_entries(&self, raw_phone: &str, limit: i64) -> DbResult<Vec<LoyaltyEntry>> {
        let phone = normalize_phone(raw_phone)?;
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, phone, delta, sale_id, kind, created_at FROM cafe_loyalty_entries
                 WHERE phone = ?1 ORDER BY created_at DESC, id DESC LIMIT ?2",
            )?;
            let rows = stmt
                .query_map(params![phone, limit.max(1)], |r| {
                    Ok(LoyaltyEntry {
                        id: r.get(0)?,
                        phone: r.get(1)?,
                        delta: r.get(2)?,
                        sale_id: r.get(3)?,
                        kind: r.get(4)?,
                        created_at: r.get(5)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }
}

#[cfg(test)]
#[path = "loyalty_tests.rs"]
mod loyalty_tests;
