//! Delivery by the shop's own couriers ("Yetkazib berish", module switch `delivery`). Spec:
//! `docs/superpowers/specs/2026-12-27-cafe-delivery.md`.
//!
//! - A delivery order is an ordinary cafe SALE recorded at the kassa when the order is taken (kitchen ticket, stock,
//!   order number and receipt work exactly like a takeaway). It carries [`DeliveryInfo`] (customer phone, address,
//!   landmark, note, fee, payment) in `CafeOrderMeta.delivery`; the fee is ADDED to the receipt total like the service
//!   charge (revenue without cost, its own receipt / fiscal line) and is never discounted.
//! - Payment: `paid` (paid at the kassa, any method) or `cod` ("kuryer oladi": the courier collects CASH on delivery).
//!   A `cod` sale is a plain cash sale (the shift expects its cash) whose money is still with the courier until the
//!   order is marked `delivered` (= the courier came back and handed it over). The X/Z report lists per courier what
//!   was handed over and what is still out, so a cash count during open deliveries can be explained.
//! - Status: `cooking` -> `on_way` (courier assigned) -> `delivered`; any open order becomes `cancelled` only through
//!   a refund (Vozvrat, owner PIN), which also gives the money back. Every change is synced as a
//!   `cafe_delivery_status` event (other kassas of the shop + server); another kassa's deliveries are mirrored from its
//!   pulled sales (`cafe_remote_deliveries`), so any kassa can send the courier or mark the order delivered.
//! - The courier list syncs as `cafe_config` kind `courier`; the default fee and the MXIK code stay per kassa.
//! - Phone -> last address is remembered locally (`cafe_delivery_addresses`) to autofill the next order.
//!
//! Shops (not cafe mode, e.g. building materials): the same module, switched by the general `delivery` module of the
//! business profile (`crate::modules`, opt-in: off for grocery unless the owner turns it on). The kassa attaches the
//! details to the receipt and checkout sends a minimal `delivery` order meta (no table, no kitchen ticket), so the
//! order number, receipt block, courier list, statuses, X / Z courier report and sync all work unchanged.
//!
//! Inert with the module off: no `delivery` meta is sent, no rows, sale payloads unchanged.
use super::features::{CafeFeatures, KEY_CAFE_FEATURES};
use crate::db::{now_iso, Database, DbError, DbResult};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

/// Highest delivery fee one order may carry (so'm).
pub const MAX_DELIVERY_FEE: i64 = 1_000_000;
/// Settings (default fee, couriers): one JSON document. The couriers sync (`courier` entities), the fee is local.
pub const KEY_DELIVERY_SETTINGS: &str = "cafe_delivery";
/// MXIK code of the "Yetkazib berish" fiscal line (same rules as the service charge MXIK).
pub const DELIVERY_MXIK_KEY: &str = "cafe_delivery_mxik";
/// Printed / fiscal name of the fee line.
pub const FEE_LINE_NAME: &str = "Yetkazib berish";

pub const PAY_PAID: &str = "paid";
pub const PAY_COD: &str = "cod";

pub const ST_COOKING: &str = "cooking";
pub const ST_ON_WAY: &str = "on_way";
pub const ST_DELIVERED: &str = "delivered";
pub const ST_CANCELLED: &str = "cancelled";

const MAX_COURIERS: usize = 30;
const MAX_COURIER_CHARS: usize = 40;
const MAX_ADDRESS_CHARS: usize = 200;
const MAX_LANDMARK_CHARS: usize = 120;
const MAX_NOTE_CHARS: usize = 200;
/// Same byte cap as every cafe text field (backend `models.maxCafeText`).
const MAX_TEXT_BYTES: usize = 500;

/// Delivery details of a cafe sale: sent by the till (`CafeOrderMeta.delivery`) and carried by the sale record
/// (`CafeOrderRecord.delivery`, so the sale sync payload has `cafe.delivery`). Absent for every other order.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeliveryInfo {
    /// Normalized `+998 90 123 45 67`.
    pub phone: String,
    pub address: String,
    /// "Mo'ljal" (landmark), optional.
    #[serde(default)]
    pub landmark: String,
    #[serde(default)]
    pub note: String,
    /// Added to the receipt total (0..=[`MAX_DELIVERY_FEE`]).
    #[serde(default)]
    pub fee_uzs: i64,
    /// `paid` | `cod`.
    #[serde(default = "default_payment")]
    pub payment: String,
}

fn default_payment() -> String {
    PAY_PAID.to_string()
}

impl DeliveryInfo {
    pub fn is_cod(&self) -> bool {
        self.payment == PAY_COD
    }
}

/// Local delivery settings of this kassa.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DeliverySettings {
    /// Pre-filled fee of a new delivery order (editable per order).
    pub default_fee: i64,
    /// Courier names in the owner's order.
    pub couriers: Vec<String>,
}

impl DeliverySettings {
    /// Missing / broken document = no couriers, fee 0 (never stops the POS).
    pub fn load(db: &Database) -> Self {
        db.get_setting(KEY_DELIVERY_SETTINGS)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
            .map(|s| s.cleaned())
            .unwrap_or_default()
    }

    pub fn save(&self, db: &Database) -> DbResult<()> {
        let clean = self.validated()?;
        db.set_setting(KEY_DELIVERY_SETTINGS, &serde_json::to_string(&clean)?)
    }

    /// Trimmed names, empty / duplicate (case-insensitive) dropped, fee clamped. Used on load.
    fn cleaned(mut self) -> Self {
        self.default_fee = self.default_fee.clamp(0, MAX_DELIVERY_FEE);
        let mut seen: Vec<String> = Vec::new();
        self.couriers = self
            .couriers
            .iter()
            .map(|c| clip(c, MAX_COURIER_CHARS))
            .filter(|c| {
                let key = c.to_lowercase();
                if c.is_empty() || seen.contains(&key) {
                    false
                } else {
                    seen.push(key);
                    true
                }
            })
            .take(MAX_COURIERS)
            .collect();
        self
    }

    /// Like [`Self::cleaned`] but out-of-range values are errors (Uzbek messages for the settings panel).
    pub fn validated(&self) -> DbResult<Self> {
        if !(0..=MAX_DELIVERY_FEE).contains(&self.default_fee) {
            return Err(DbError::Validation(format!(
                "Yetkazish narxi 0 dan {} so'mgacha bo'lishi kerak",
                crate::db::format_uzs(MAX_DELIVERY_FEE)
            )));
        }
        if self.couriers.iter().any(|c| c.trim().chars().count() > MAX_COURIER_CHARS) {
            return Err(DbError::Validation(format!("Kuryer ismi {MAX_COURIER_CHARS} belgidan oshmasin")));
        }
        if self.couriers.iter().filter(|c| !c.trim().is_empty()).count() > MAX_COURIERS {
            return Err(DbError::Validation(format!("Ko'pi bilan {MAX_COURIERS} ta kuryer")));
        }
        Ok(self.clone().cleaned())
    }

    /// Adds a courier (trimmed). Error when empty, too long, a duplicate or the list is full.
    pub fn add_courier(&mut self, name: &str) -> DbResult<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(DbError::Validation("Kuryer ismini kiriting".into()));
        }
        if name.chars().count() > MAX_COURIER_CHARS {
            return Err(DbError::Validation(format!("Kuryer ismi {MAX_COURIER_CHARS} belgidan oshmasin")));
        }
        if self.couriers.iter().any(|c| c.to_lowercase() == name.to_lowercase()) {
            return Err(DbError::Validation(format!("{name} ro'yxatda bor")));
        }
        if self.couriers.len() >= MAX_COURIERS {
            return Err(DbError::Validation(format!("Ko'pi bilan {MAX_COURIERS} ta kuryer")));
        }
        self.couriers.push(name.to_string());
        Ok(())
    }
}

// ------------------------------------------------------------------ courier list sync (cafe_config kind `courier`)
//
// Every courier is its own `cafe_config` entity: key = the lowercased trimmed name ([`courier_key`]), data
// `{"name": "Ali", "sort_order": 0}`, `null` = removed. Last writer wins per key like every other kind, so two kassas
// adding / removing couriers at the same time converge. Only the list travels; the default fee and the MXIK code stay
// per kassa. Courier names on delivery rows are plain text, so removing a courier never touches history.

/// `cafe_config` key of a courier: trimmed and lowercased (names are unique case-insensitively).
pub fn courier_key(name: &str) -> String {
    clip(name, MAX_COURIER_CHARS).to_lowercase()
}

fn load_settings_conn(conn: &Connection) -> DbResult<DeliverySettings> {
    let raw: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", params![KEY_DELIVERY_SETTINGS], |r| r.get(0))
        .optional()?;
    Ok(raw.and_then(|r| serde_json::from_str::<DeliverySettings>(&r).ok()).map(DeliverySettings::cleaned).unwrap_or_default())
}

fn store_settings_conn(conn: &Connection, s: &DeliverySettings) -> DbResult<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![KEY_DELIVERY_SETTINGS, serde_json::to_string(s)?],
    )?;
    Ok(())
}

/// `cafe_config` data of a courier entity (`config_sync::enqueue_current_tx`); `None` = not in the list (removed).
pub(crate) fn courier_data(conn: &Connection, key: &str) -> DbResult<Option<serde_json::Value>> {
    let s = load_settings_conn(conn)?;
    Ok(s.couriers
        .iter()
        .position(|c| courier_key(c) == key)
        .map(|i| serde_json::json!({"name": s.couriers[i], "sort_order": i})))
}

/// Pulled `courier` entity (another kassa added / renamed / removed a courier): the local list is updated, nothing is
/// queued. A full list ([`MAX_COURIERS`]) keeps its couriers (the new one is skipped). Never deferred. A name that
/// does not match its key is a validation error (malformed).
pub(crate) fn apply_remote_courier(conn: &Connection, key: &str, data: Option<&serde_json::Map<String, serde_json::Value>>) -> DbResult<bool> {
    let mut s = load_settings_conn(conn)?;
    let pos = s.couriers.iter().position(|c| courier_key(c) == key);
    match data {
        None => {
            if let Some(i) = pos {
                s.couriers.remove(i);
            }
        }
        Some(d) => {
            let name = clip(d.get("name").and_then(serde_json::Value::as_str).unwrap_or(""), MAX_COURIER_CHARS);
            if name.is_empty() || courier_key(&name) != key {
                return Err(DbError::Validation(format!("cafe_config: courier {key:?} nomi noto'g'ri")));
            }
            match pos {
                Some(i) => s.couriers[i] = name,
                None if s.couriers.len() < MAX_COURIERS => s.couriers.push(name),
                None => {}
            }
        }
    }
    store_settings_conn(conn, &s.cleaned())?;
    Ok(true)
}

/// Queues the couriers this kassa never sent (a list made before courier sync existed), inside the caller's tx.
/// `skip` = the key the caller queues itself (the courier just added / removed: always sent with its current state,
/// even when a version exists already, e.g. a courier added again after a removal).
fn enqueue_unsent_couriers_tx(tx: &Connection, s: &DeliverySettings, skip: &str) -> DbResult<()> {
    for c in &s.couriers {
        let key = courier_key(c);
        if key == skip {
            continue;
        }
        let known: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM cafe_config_versions WHERE kind = ?1 AND key = ?2)",
            params![super::config_sync::KIND_COURIER, key],
            |r| r.get(0),
        )?;
        if !known {
            super::config_sync::enqueue_current_tx(tx, super::config_sync::KIND_COURIER, &key)?;
        }
    }
    Ok(())
}

/// Trimmed, at most `max` characters AND at most [`MAX_TEXT_BYTES`] bytes (cut at a character boundary).
fn clip(s: &str, max: usize) -> String {
    let mut out = String::new();
    for ch in s.trim().chars().take(max) {
        if out.len() + ch.len_utf8() > MAX_TEXT_BYTES {
            break;
        }
        out.push(ch);
    }
    out
}

/// True for a fast-food / cafe profile with the `delivery` switch on.
pub fn module_on(f: &CafeFeatures) -> bool {
    f.is_cafe() && f.delivery
}

/// Shop mode (not a cafe) with the general `delivery` module on (business profile: building default, or an override).
pub fn shop_module_on(db: &Database) -> bool {
    !CafeFeatures::load(db).is_cafe() && crate::modules::effective_now(db).contains("delivery")
}

/// The stored features read on an open connection (inside the checkout transaction): a cafe follows its `delivery`
/// switch (unchanged rule); any other shop follows the general `delivery` module of its business profile.
fn module_on_conn(conn: &Connection) -> bool {
    let cafe = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", params![KEY_CAFE_FEATURES], |r| r.get::<_, String>(0))
        .optional()
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<CafeFeatures>(&raw).ok());
    if let Some(f) = cafe.as_ref().filter(|f| matches!(f.business_type.as_str(), "fastfood" | "cafe")) {
        return f.delivery;
    }
    crate::modules::effective_conn(conn).contains("delivery")
}

/// The delivery of a sale as it will be stored: phone normalized, texts clipped, payment `paid` | `cod`.
/// Errors (Uzbek): bad phone, empty address, fee out of range, unknown payment.
pub fn normalize(info: &DeliveryInfo) -> DbResult<DeliveryInfo> {
    let phone = crate::validation::validate_uz_phone(&info.phone, true)?;
    let address = clip(&info.address, MAX_ADDRESS_CHARS);
    if address.is_empty() {
        return Err(DbError::Validation("Yetkazish manzilini kiriting".into()));
    }
    if !(0..=MAX_DELIVERY_FEE).contains(&info.fee_uzs) {
        return Err(DbError::Validation(format!(
            "Yetkazish narxi 0 dan {} so'mgacha bo'lishi kerak",
            crate::db::format_uzs(MAX_DELIVERY_FEE)
        )));
    }
    let payment = match info.payment.trim() {
        "" | PAY_PAID => PAY_PAID,
        PAY_COD => PAY_COD,
        other => return Err(DbError::Validation(format!("Noma'lum to'lov turi: {other}"))),
    };
    Ok(DeliveryInfo {
        phone,
        address,
        landmark: clip(&info.landmark, MAX_LANDMARK_CHARS),
        note: clip(&info.note, MAX_NOTE_CHARS),
        fee_uzs: info.fee_uzs,
        payment: payment.to_string(),
    })
}

/// The delivery of a checkout, validated INSIDE its transaction: `None` without delivery meta. A delivery is only
/// accepted on a `delivery` order of a cafe with the module on (else a clear error, never a silent fee).
pub(crate) fn checkout_delivery_tx(
    conn: &Connection,
    cafe: Option<&super::CafeOrderMeta>,
) -> DbResult<Option<DeliveryInfo>> {
    let Some(meta) = cafe else { return Ok(None) };
    let Some(info) = meta.delivery.as_ref() else { return Ok(None) };
    if super::orders::normalize_order_type(&meta.order_type) != "delivery" {
        return Err(DbError::Validation("Yetkazish ma'lumoti faqat \"Yetkazish\" buyurtmasida bo'ladi".into()));
    }
    if !module_on_conn(conn) {
        return Err(DbError::Validation("Yetkazib berish moduli o'chiq".into()));
    }
    normalize(info).map(Some)
}

/// "Kuryer oladi" is cash on delivery: the whole receipt must be cash (no card, no nasiya part).
pub(crate) fn check_cod_payment(delivery: Option<&DeliveryInfo>, card_uzs: i64, debt_uzs: i64) -> DbResult<()> {
    if delivery.is_some_and(DeliveryInfo::is_cod) && (card_uzs != 0 || debt_uzs != 0) {
        return Err(DbError::Validation(
            "\"Kuryer oladi\" buyurtmasi faqat naqd: kuryer pulni yetkazganda oladi".into(),
        ));
    }
    Ok(())
}

pub fn migrate_delivery(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS cafe_deliveries (
            sale_id TEXT PRIMARY KEY REFERENCES sales(id),
            order_id TEXT NOT NULL,
            phone TEXT NOT NULL DEFAULT '',
            address TEXT NOT NULL DEFAULT '',
            landmark TEXT NOT NULL DEFAULT '',
            note TEXT NOT NULL DEFAULT '',
            fee_uzs INTEGER NOT NULL DEFAULT 0,
            payment TEXT NOT NULL DEFAULT 'paid',
            status TEXT NOT NULL DEFAULT 'cooking',
            courier TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            settled_at TEXT NOT NULL DEFAULT ''
        );
        CREATE INDEX IF NOT EXISTS idx_cafe_deliveries_status ON cafe_deliveries(status, created_at);

        -- Deliveries sold on ANOTHER kassa of the shop (from its pulled sale's `cafe.delivery`): shown in this
        -- kassa's list so any kassa can send the courier / mark it delivered. No FK: the sale lives on the other kassa.
        CREATE TABLE IF NOT EXISTS cafe_remote_deliveries (
            sale_id TEXT PRIMARY KEY,
            order_id TEXT NOT NULL DEFAULT '',
            order_no INTEGER NOT NULL DEFAULT 0,
            order_day TEXT NOT NULL DEFAULT '',
            phone TEXT NOT NULL DEFAULT '',
            address TEXT NOT NULL DEFAULT '',
            landmark TEXT NOT NULL DEFAULT '',
            note TEXT NOT NULL DEFAULT '',
            fee_uzs INTEGER NOT NULL DEFAULT 0,
            payment TEXT NOT NULL DEFAULT 'paid',
            total_uzs INTEGER NOT NULL DEFAULT 0,
            status TEXT NOT NULL DEFAULT 'cooking',
            courier TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            kassa_no INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_cafe_remote_deliveries_status ON cafe_remote_deliveries(status, created_at);

        CREATE TABLE IF NOT EXISTS cafe_delivery_addresses (
            phone TEXT PRIMARY KEY,
            address TEXT NOT NULL,
            landmark TEXT NOT NULL DEFAULT '',
            updated_at TEXT NOT NULL
        );",
    )?;
    // `settled_at` (local clock): when THIS kassa first saw the order delivered / cancelled, so the X / Z report of
    // a later shift can list the cash-on-delivery orders of earlier shifts settled in it ("Oldingi smenadan").
    // Added to tables made before it; rows already settled get their status stamp.
    let has_settled: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('cafe_deliveries') WHERE name = 'settled_at')",
        [],
        |r| r.get(0),
    )?;
    if !has_settled {
        conn.execute_batch(
            "ALTER TABLE cafe_deliveries ADD COLUMN settled_at TEXT NOT NULL DEFAULT '';
             UPDATE cafe_deliveries SET settled_at = updated_at WHERE status IN ('delivered', 'cancelled');",
        )?;
    }
    // `cafe_remote_deliveries.kassa_no`: the selling kassa's number (from its sale payload; 0 = unknown), so marking
    // its cash-on-delivery order delivered here can say where the cash goes.
    let has_kassa_no: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('cafe_remote_deliveries') WHERE name = 'kassa_no')",
        [],
        |r| r.get(0),
    )?;
    if !has_kassa_no {
        conn.execute("ALTER TABLE cafe_remote_deliveries ADD COLUMN kassa_no INTEGER NOT NULL DEFAULT 0", [])?;
    }
    Ok(())
}

/// Called by `orders::insert_order_tx_with_components` in the checkout transaction (the info is already
/// normalized): the delivery row (`cooking`) and the phone's remembered address.
pub(crate) fn insert_tx(conn: &Connection, sale_id: &str, order_id: &str, info: &DeliveryInfo, now: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO cafe_deliveries (sale_id, order_id, phone, address, landmark, note, fee_uzs, payment, status,
                                      courier, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'cooking', '', ?9, ?9)",
        params![sale_id, order_id, info.phone, info.address, info.landmark, info.note, info.fee_uzs, info.payment, now],
    )?;
    conn.execute(
        "INSERT INTO cafe_delivery_addresses (phone, address, landmark, updated_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(phone) DO UPDATE SET address = excluded.address, landmark = excluded.landmark,
                                          updated_at = excluded.updated_at",
        params![info.phone, info.address, info.landmark, now],
    )?;
    Ok(())
}

/// The delivery details of a sale (receipt reprint, fiscal line). `None` for every other sale.
pub(crate) fn info_for_sale_conn(conn: &Connection, sale_id: &str) -> rusqlite::Result<Option<DeliveryInfo>> {
    conn.query_row(
        "SELECT phone, address, landmark, note, fee_uzs, payment FROM cafe_deliveries WHERE sale_id = ?1",
        params![sale_id],
        |r| {
            Ok(DeliveryInfo {
                phone: r.get(0)?,
                address: r.get(1)?,
                landmark: r.get(2)?,
                note: r.get(3)?,
                fee_uzs: r.get(4)?,
                payment: r.get(5)?,
            })
        },
    )
    .optional()
}

/// Refund (Vozvrat) of a sale, in its transaction: its delivery (if any) is `cancelled`. No-op for other sales.
/// The cancellation is queued as a `cafe_delivery_status` event (other kassas and the server see it).
pub(crate) fn refund_tx(conn: &Connection, sale_id: &str, _now: &str) -> DbResult<()> {
    let Some(cur) = status_row(conn, Table::Local, sale_id)? else { return Ok(()) };
    if cur.status == ST_CANCELLED {
        return Ok(());
    }
    write_status_tx(conn, Table::Local, &cur, ST_CANCELLED, &cur.courier)
}

// ------------------------------------------------------------------ status sync (event `cafe_delivery_status`)
//
// Every manual status change ("Yo'lda" + courier, "Yetkazildi") and the refund cancel is queued in the same transaction
// as `cafe_delivery_status` `{sale_id, order_id, status, courier, updated_at}` (entity id = sale id). Other kassas
// apply it to their own row (`cafe_deliveries`, when they sold it) or to their mirror of the other kassa's delivery
// (`cafe_remote_deliveries`, filled from the pulled sale). Merge rule ([`status_wins`], same as the server's
// `models.DeliveryStatusWins`), independent of arrival order: `cancelled` > `delivered` > `on_way` > `cooking`
// regardless of the stamps; within one status the newer `updated_at` wins (equal stamp: greater courier; fully equal
// applies again, so replays are idempotent).

pub const STATUS_EVENT: &str = "cafe_delivery_status";
/// Mirror rows of other kassas' deliveries older than this are deleted (the list shows open + today's only).
const REMOTE_KEEP_DAYS: i64 = 30;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Table {
    Local,
    Remote,
}

impl Table {
    fn name(self) -> &'static str {
        match self {
            Table::Local => "cafe_deliveries",
            Table::Remote => "cafe_remote_deliveries",
        }
    }
}

#[derive(Debug, Clone)]
struct StatusRow {
    sale_id: String,
    order_id: String,
    status: String,
    courier: String,
    updated_at: String,
}

fn status_row(conn: &Connection, table: Table, sale_id: &str) -> DbResult<Option<StatusRow>> {
    Ok(conn
        .query_row(
            &format!("SELECT sale_id, order_id, status, courier, updated_at FROM {} WHERE sale_id = ?1", table.name()),
            params![sale_id],
            |r| {
                Ok(StatusRow {
                    sale_id: r.get(0)?,
                    order_id: r.get(1)?,
                    status: r.get(2)?,
                    courier: r.get(3)?,
                    updated_at: r.get(4)?,
                })
            },
        )
        .optional()?)
}

/// The row of a delivery: this kassa's own first, then the mirror of another kassa's.
fn find_row(conn: &Connection, sale_id: &str) -> DbResult<Option<(Table, StatusRow)>> {
    if let Some(r) = status_row(conn, Table::Local, sale_id)? {
        return Ok(Some((Table::Local, r)));
    }
    Ok(status_row(conn, Table::Remote, sale_id)?.map(|r| (Table::Remote, r)))
}

fn parse_ts(raw: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(raw.trim()).ok().map(|d| d.with_timezone(&chrono::Utc))
}

/// Rank of a status in the merge order: cooking (no event yet) < on_way < delivered < cancelled.
fn status_rank(status: &str) -> u8 {
    match status {
        ST_CANCELLED => 3,
        ST_DELIVERED => 2,
        ST_ON_WAY => 1,
        _ => 0,
    }
}

/// Merge rule of two status versions, order-independent (every kassa and the server converge whatever order the
/// events arrive in; the same as the server's `models.DeliveryStatusWins`): a higher rank wins regardless of the
/// stamps (`cancelled` beats everything and is final, `delivered` beats every open status, `on_way` beats `cooking`);
/// within the same rank the newer `updated_at` wins, an equal stamp is broken by the greater courier string, and a
/// fully equal version applies again (idempotent replay). A missing / unparsable current stamp loses its tie.
pub fn status_wins(cur_status: &str, cur_courier: &str, cur_at: &str, new_status: &str, new_courier: &str, new_at: &str) -> bool {
    let (cr, nr) = (status_rank(cur_status), status_rank(new_status));
    if cr != nr {
        return nr > cr;
    }
    match (parse_ts(cur_at), parse_ts(new_at)) {
        (Some(c), Some(n)) if n != c => n > c,
        (Some(_), Some(_)) => new_courier >= cur_courier,
        (None, _) => true,
        (Some(_), None) => false,
    }
}

/// Writes a LOCAL change (this kassa's own action) and queues its event. Stamp = now, or 1 ms after the row's
/// current version when the clock is behind it (a local action must win over what this kassa already holds).
fn write_status_tx(conn: &Connection, table: Table, cur: &StatusRow, status: &str, courier: &str) -> DbResult<()> {
    let now = chrono::Utc::now();
    let stamp = match parse_ts(&cur.updated_at) {
        Some(v) if v >= now => v + chrono::Duration::milliseconds(1),
        _ => now,
    };
    let updated_at = stamp.to_rfc3339();
    conn.execute(
        &format!("UPDATE {} SET status = ?2, courier = ?3, updated_at = ?4 WHERE sale_id = ?1", table.name()),
        params![cur.sale_id, status, courier, updated_at],
    )?;
    mark_settled_tx(conn, table, &cur.sale_id, status)?;
    let payload = serde_json::json!({
        "sale_id": cur.sale_id,
        "order_id": cur.order_id,
        "status": status,
        "courier": courier,
        "updated_at": updated_at,
    });
    crate::db::enqueue_outbox(conn, STATUS_EVENT, &cur.sale_id, &payload)
}

/// First time this kassa's own delivery becomes delivered / cancelled: `settled_at` = local now (the shift the cash
/// difference shows up in). A later change (delivered -> cancelled) keeps the first stamp. Mirror rows: nothing.
fn mark_settled_tx(conn: &Connection, table: Table, sale_id: &str, status: &str) -> DbResult<()> {
    if table != Table::Local || !matches!(status, ST_DELIVERED | ST_CANCELLED) {
        return Ok(());
    }
    conn.execute(
        "UPDATE cafe_deliveries SET settled_at = ?2 WHERE sale_id = ?1 AND settled_at = ''",
        params![sale_id, now_iso()],
    )?;
    Ok(())
}

/// Pulled `cafe_delivery_status` of another kassa: applied to this kassa's row (own or mirror) by [`status_wins`];
/// never queues anything. A delivery this kassa does not know (its sale was not pulled / older kassa) changes nothing.
/// A bad payload is a validation error (malformed: skipped with a WARN).
pub(crate) fn apply_remote_status(conn: &Connection, payload: &serde_json::Value) -> DbResult<crate::db::remote::RemoteOutcome> {
    use crate::db::remote::RemoteOutcome;
    let s = |k: &str| payload.get(k).and_then(serde_json::Value::as_str).map(str::trim).unwrap_or("").to_string();
    let (sale_id, status, updated_at) = (s("sale_id"), s("status"), s("updated_at"));
    if sale_id.is_empty() || sale_id.chars().count() > 100 {
        return Err(DbError::Validation("cafe_delivery_status: sale_id".into()));
    }
    if !matches!(status.as_str(), ST_ON_WAY | ST_DELIVERED | ST_CANCELLED) {
        return Err(DbError::Validation(format!("cafe_delivery_status: noma'lum holat {status:?}")));
    }
    if parse_ts(&updated_at).is_none() {
        return Err(DbError::Validation("cafe_delivery_status: updated_at RFC3339 emas".into()));
    }
    let courier = clip(&s("courier"), MAX_COURIER_CHARS);
    let Some((table, cur)) = find_row(conn, &sale_id)? else { return Ok(RemoteOutcome::Ignored) };
    if !status_wins(&cur.status, &cur.courier, &cur.updated_at, &status, &courier, &updated_at) {
        return Ok(RemoteOutcome::Ignored);
    }
    // Keep the courier when the event carries none (a cancel of an order still cooking).
    let courier = if courier.is_empty() { cur.courier } else { courier };
    conn.execute(
        &format!("UPDATE {} SET status = ?2, courier = ?3, updated_at = ?4 WHERE sale_id = ?1", table.name()),
        params![sale_id, status, courier, updated_at],
    )?;
    mark_settled_tx(conn, table, &sale_id, &status)?;
    Ok(RemoteOutcome::Applied { catalog_changed: false, warnings: Vec::new() })
}

/// Pulled `sale` of another kassa that carries `cafe.delivery` (not a refund): mirrored into
/// `cafe_remote_deliveries` (`cooking`), once. Called by `db::remote::apply_sale` before its stock work. Old mirror
/// rows are pruned here. Payloads without a usable delivery are ignored (never an error: the sale must apply).
pub(crate) fn mirror_remote_sale_tx(conn: &Connection, sale: &serde_json::Value) -> DbResult<()> {
    let Some(cafe) = sale.get("cafe").filter(|c| c.is_object()) else { return Ok(()) };
    let Some(d) = cafe.get("delivery").filter(|d| d.is_object()) else { return Ok(()) };
    if sale.get("is_refund").and_then(serde_json::Value::as_bool).unwrap_or(false) {
        return Ok(());
    }
    let s = |v: &serde_json::Value, k: &str| v.get(k).and_then(serde_json::Value::as_str).unwrap_or("").trim().to_string();
    let i = |v: &serde_json::Value, k: &str| v.get(k).and_then(serde_json::Value::as_i64).unwrap_or(0);
    let sale_id = s(sale, "id");
    if sale_id.is_empty() {
        return Ok(());
    }
    let created_at = Some(s(cafe, "created_at")).filter(|t| parse_ts(t).is_some()).unwrap_or_else(|| s(sale, "created_at"));
    let created_at = if parse_ts(&created_at).is_some() { created_at } else { now_iso() };
    let payment = if s(d, "payment") == PAY_COD { PAY_COD } else { PAY_PAID };
    conn.execute(
        "INSERT OR IGNORE INTO cafe_remote_deliveries (sale_id, order_id, order_no, order_day, phone, address, landmark,
             note, fee_uzs, payment, total_uzs, status, courier, created_at, updated_at, kassa_no)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'cooking', '', ?12, ?12, ?13)",
        params![
            sale_id,
            s(cafe, "id"),
            i(cafe, "order_no"),
            s(cafe, "order_day"),
            clip(&s(d, "phone"), 40),
            clip(&s(d, "address"), MAX_ADDRESS_CHARS),
            clip(&s(d, "landmark"), MAX_LANDMARK_CHARS),
            clip(&s(d, "note"), MAX_NOTE_CHARS),
            i(d, "fee_uzs").max(0),
            payment,
            i(sale, "total_uzs"),
            created_at,
            i(sale, "kassa_no").max(0)
        ],
    )?;
    let cutoff = (chrono::Utc::now() - chrono::Duration::days(REMOTE_KEEP_DAYS)).to_rfc3339();
    conn.execute("DELETE FROM cafe_remote_deliveries WHERE created_at < ?1", params![cutoff])?;
    Ok(())
}

/// Delivery block of the customer receipt (it travels with the courier): phone, address, landmark, note, payment.
pub fn receipt_lines(d: &DeliveryInfo) -> Vec<String> {
    let mut out = vec![format!("Tel: {}", d.phone), format!("Manzil: {}", d.address)];
    if !d.landmark.trim().is_empty() {
        out.push(format!("Mo'ljal: {}", d.landmark.trim()));
    }
    if !d.note.trim().is_empty() {
        out.push(format!("Izoh: {}", d.note.trim()));
    }
    if d.is_cod() {
        out.push("To'lov: kuryerga naqd (yetkazganda)".to_string());
    }
    out
}

/// Delivery block of the kitchen ticket (no prices): address first, then landmark, phone, note, the COD mark.
pub fn kitchen_lines(d: &DeliveryInfo) -> Vec<String> {
    let mut out = vec![format!("Manzil: {}", d.address)];
    if !d.landmark.trim().is_empty() {
        out.push(format!("Mo'ljal: {}", d.landmark.trim()));
    }
    out.push(format!("Tel: {}", d.phone));
    if !d.note.trim().is_empty() {
        out.push(format!("Izoh: {}", d.note.trim()));
    }
    if d.is_cod() {
        out.push("KURYER PULNI OLADI (NAQD)".to_string());
    }
    out
}

/// Allowed manual status changes: `cooking -> on_way`, `on_way -> on_way` (another courier), `on_way -> delivered`.
/// `cancelled` is reached only through a refund; `delivered` and `cancelled` are final.
pub fn transition_ok(from: &str, to: &str) -> bool {
    matches!((from, to), (ST_COOKING, ST_ON_WAY) | (ST_ON_WAY, ST_ON_WAY) | (ST_ON_WAY, ST_DELIVERED))
}

/// Uzbek label of a status (screen).
pub fn status_label(status: &str) -> &'static str {
    match status {
        ST_ON_WAY => "Yo'lda",
        ST_DELIVERED => "Yetkazildi",
        ST_CANCELLED => "Bekor",
        _ => "Tayyorlanmoqda",
    }
}

/// [`status_label`] for a shop (not a cafe): goods are gathered, not cooked.
pub fn shop_status_label(status: &str) -> &'static str {
    match status {
        ST_COOKING => "Yig'ilmoqda",
        other => status_label(other),
    }
}

/// One row of the "Yetkazmalar" screen.
#[derive(Debug, Clone, PartialEq)]
pub struct DeliveryRow {
    pub sale_id: String,
    pub order_no: i64,
    pub order_day: String,
    pub created_at: String,
    pub info: DeliveryInfo,
    pub status: String,
    pub courier: String,
    /// The sale's receipt total (fee included): what a `cod` courier collects.
    pub total_uzs: i64,
    /// Sold on another kassa of the shop (mirror row): courier / delivered work here, "Bekor" (refund) does not.
    pub remote: bool,
    /// The selling kassa's number for a mirror row (0 = this kassa / unknown).
    pub kassa_no: i64,
}

/// Confirm note before marking ANOTHER kassa's cash-on-delivery order delivered here: the courier's cash belongs to
/// the selling kassa's shift (its expected cash already has it). `None` for own or prepaid orders.
pub fn remote_cod_note(r: &DeliveryRow) -> Option<String> {
    if !r.remote || !r.info.is_cod() {
        return None;
    }
    let kassa = if r.kassa_no > 0 { format!("Kassa {}", r.kassa_no) } else { "boshqa kassa".to_string() };
    Some(format!(
        "Naqd pul ({} so'm) sotgan kassaga topshirilsin ({kassa})",
        crate::db::format_uzs(r.total_uzs)
    ))
}

/// Per-courier money of one shift (X / Z report). `courier` "" = not assigned yet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CourierSummary {
    pub courier: String,
    /// Delivered orders.
    pub delivered: i64,
    /// Orders not delivered yet (cooking / on the way).
    pub open: i64,
    /// Delivery fees of the delivered + open orders.
    pub fees: i64,
    /// Cash-on-delivery money the courier already handed over (delivered `cod` orders).
    pub cod_handed: i64,
    /// Cash-on-delivery money still with the courier / to collect (open `cod` orders).
    pub cod_pending: i64,
}

/// A cash-on-delivery order of the shift whose money is still out (Z close: warning + owner PIN).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenCod {
    pub sale_id: String,
    pub order_no: i64,
    /// "" = no courier yet (still cooking).
    pub courier: String,
    pub total_uzs: i64,
}

/// A cash-on-delivery order sold in an EARLIER shift and settled (delivered / cancelled) during this one: its cash is
/// in the earlier shift's expected cash, so it explains a surplus in this drawer ("Oldingi smenadan").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarriedCod {
    pub sale_id: String,
    pub order_no: i64,
    pub courier: String,
    /// `delivered` | `cancelled`.
    pub status: String,
    pub total_uzs: i64,
}

impl Database {
    /// Adds a courier to the list (errors in Uzbek: empty, too long, duplicate, list full) and queues it as a
    /// `cafe_config` `courier` entity in the same transaction, so every kassa of the shop gets it.
    pub fn delivery_add_courier(&self, name: &str) -> DbResult<()> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut s = load_settings_conn(&tx)?;
            s.add_courier(name)?;
            store_settings_conn(&tx, &s)?;
            // The added courier is always queued (a re-add after a removal already has a version: its tombstone),
            // plus, once, any courier of a list saved before courier sync.
            let key = courier_key(name);
            enqueue_unsent_couriers_tx(&tx, &s, &key)?;
            super::config_sync::enqueue_current_tx(&tx, super::config_sync::KIND_COURIER, &key)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Removes a courier (case-insensitive name) and queues the removal (`data = null`). Unknown name = no-op.
    pub fn delivery_remove_courier(&self, name: &str) -> DbResult<()> {
        let key = courier_key(name);
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut s = load_settings_conn(&tx)?;
            let before = s.couriers.len();
            s.couriers.retain(|c| courier_key(c) != key);
            if s.couriers.len() == before {
                return Ok(());
            }
            store_settings_conn(&tx, &s)?;
            enqueue_unsent_couriers_tx(&tx, &s, &key)?;
            super::config_sync::enqueue_current_tx(&tx, super::config_sync::KIND_COURIER, &key)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// The phone's last delivery address `(address, landmark)` (autofill). `None` when never delivered there.
    pub fn delivery_last_address(&self, phone: &str) -> DbResult<Option<(String, String)>> {
        let Ok(phone) = crate::validation::validate_uz_phone(phone, true) else { return Ok(None) };
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT address, landmark FROM cafe_delivery_addresses WHERE phone = ?1",
                    params![phone],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?)
        })
    }

    /// Number of open deliveries (cooking / on the way), any day.
    pub fn delivery_active_count(&self) -> DbResult<i64> {
        self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT (SELECT COUNT(*) FROM cafe_deliveries WHERE status IN ('cooking', 'on_way'))
                      + (SELECT COUNT(*) FROM cafe_remote_deliveries WHERE status IN ('cooking', 'on_way'))",
                [],
                |r| r.get(0),
            )?)
        })
    }

    /// Open deliveries (any day, oldest first) followed by today's finished ones (newest first), at most `limit`.
    /// Includes the deliveries sold on other kassas of the shop (`remote = true`, mirrored from their pulled sales).
    pub fn delivery_rows(&self, limit: i64) -> DbResult<Vec<DeliveryRow>> {
        let today = super::orders::order_day_of(&now_iso());
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT * FROM (
                    SELECT d.sale_id, COALESCE(o.order_no, 0), COALESCE(o.order_day, ''), d.created_at AS created_at,
                           d.phone, d.address, d.landmark, d.note, d.fee_uzs, d.payment, d.status AS status, d.courier,
                           COALESCE(s.total_uzs, 0), 0 AS remote, 0 AS kassa_no
                    FROM cafe_deliveries d
                    LEFT JOIN cafe_orders o ON o.sale_id = d.sale_id
                    LEFT JOIN sales s ON s.id = d.sale_id
                    WHERE d.status IN ('cooking', 'on_way') OR o.order_day = ?1
                    UNION ALL
                    SELECT r.sale_id, r.order_no, r.order_day, r.created_at, r.phone, r.address, r.landmark, r.note,
                           r.fee_uzs, r.payment, r.status, r.courier, r.total_uzs, 1 AS remote, r.kassa_no
                    FROM cafe_remote_deliveries r
                    WHERE (r.status IN ('cooking', 'on_way') OR r.order_day = ?1)
                          AND r.sale_id NOT IN (SELECT sale_id FROM cafe_deliveries)
                 ) AS x
                 ORDER BY CASE WHEN x.status IN ('cooking', 'on_way') THEN 0 ELSE 1 END,
                          CASE WHEN x.status IN ('cooking', 'on_way') THEN x.created_at END ASC,
                          x.created_at DESC
                 LIMIT ?2",
            )?;
            let rows = stmt
                .query_map(params![today, limit.max(1)], |r| {
                    Ok(DeliveryRow {
                        sale_id: r.get(0)?,
                        order_no: r.get(1)?,
                        order_day: r.get(2)?,
                        created_at: r.get(3)?,
                        info: DeliveryInfo {
                            phone: r.get(4)?,
                            address: r.get(5)?,
                            landmark: r.get(6)?,
                            note: r.get(7)?,
                            fee_uzs: r.get(8)?,
                            payment: r.get(9)?,
                        },
                        status: r.get(10)?,
                        courier: r.get(11)?,
                        total_uzs: r.get(12)?,
                        remote: r.get::<_, i64>(13)? != 0,
                        kassa_no: r.get(14)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Manual status change ("Yo'lda" with a courier, "Yetkazildi"). Errors (Uzbek) for a final / skipped status,
    /// a missing courier or an unknown order.
    pub fn delivery_set_status(&self, sale_id: &str, status: &str, courier: &str) -> DbResult<()> {
        let courier = clip(courier, MAX_COURIER_CHARS);
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let Some((table, cur)) = find_row(&tx, sale_id)? else {
                return Err(DbError::NotFound("Yetkazma topilmadi".into()));
            };
            let from = cur.status.as_str();
            if !transition_ok(from, status) {
                return Err(DbError::Validation(match from {
                    ST_DELIVERED => "Bu buyurtma allaqachon yetkazilgan".to_string(),
                    ST_CANCELLED => "Bu buyurtma bekor qilingan".to_string(),
                    _ if status == ST_DELIVERED => "Avval kuryerni tanlang (Yo'lda)".to_string(),
                    _ => format!("Holatni o'zgartirib bo'lmaydi: {} -> {}", status_label(from), status_label(status)),
                }));
            }
            let next_courier = if status == ST_ON_WAY { courier } else { cur.courier.clone() };
            if next_courier.is_empty() {
                return Err(DbError::Validation("Kuryerni tanlang".into()));
            }
            // Same transaction: the change and its `cafe_delivery_status` event (other kassas + server).
            write_status_tx(&tx, table, &cur, status, &next_courier)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Per-courier summary of the deliveries sold in `shift_id` (refunded / cancelled ones left out), couriers in
    /// name order with the unassigned group ("") first. Empty without deliveries (shops: always empty).
    pub fn delivery_shift_summary(&self, shift_id: &str) -> DbResult<Vec<CourierSummary>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT d.courier, d.status, d.payment, d.fee_uzs, s.total_uzs
                 FROM cafe_deliveries d JOIN sales s ON s.id = d.sale_id
                 WHERE s.shift_id = ?1 AND d.status <> 'cancelled'
                 ORDER BY d.courier, d.created_at",
            )?;
            let rows = stmt
                .query_map(params![shift_id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(summarize(&rows))
        })
    }

    /// Cash-on-delivery orders sold in `shift_id` that are still open (cooking / on the way), oldest first.
    pub fn delivery_open_cod(&self, shift_id: &str) -> DbResult<Vec<OpenCod>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT d.sale_id, COALESCE(o.order_no, 0), d.courier, s.total_uzs
                 FROM cafe_deliveries d JOIN sales s ON s.id = d.sale_id
                 LEFT JOIN cafe_orders o ON o.sale_id = d.sale_id
                 WHERE s.shift_id = ?1 AND d.payment = 'cod' AND d.status IN ('cooking', 'on_way')
                 ORDER BY d.created_at",
            )?;
            let rows = stmt
                .query_map(params![shift_id], |r| {
                    Ok(OpenCod { sale_id: r.get(0)?, order_no: r.get(1)?, courier: r.get(2)?, total_uzs: r.get(3)? })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Cash-on-delivery orders sold BEFORE `shift_id` opened (an earlier shift of this kassa) and settled while it
    /// was open (`settled_at` between its opening and its close / now), in settle order. Empty for shops.
    pub fn delivery_carried_in(&self, shift_id: &str) -> DbResult<Vec<CarriedCod>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT d.sale_id, COALESCE(o.order_no, 0), d.courier, d.status, s.total_uzs
                 FROM cafe_deliveries d JOIN sales s ON s.id = d.sale_id
                 LEFT JOIN cafe_orders o ON o.sale_id = d.sale_id
                 JOIN shifts sh ON sh.id = ?1
                 WHERE d.payment = 'cod' AND d.status IN ('delivered', 'cancelled') AND d.settled_at <> ''
                   AND s.shift_id <> sh.id
                   AND julianday(s.created_at) <= julianday(sh.opened_at)
                   AND julianday(d.settled_at) >= julianday(sh.opened_at)
                   AND (sh.closed_at IS NULL OR sh.closed_at = '' OR julianday(d.settled_at) <= julianday(sh.closed_at))
                 ORDER BY d.settled_at, d.created_at",
            )?;
            let rows = stmt
                .query_map(params![shift_id], |r| {
                    Ok(CarriedCod {
                        sale_id: r.get(0)?,
                        order_no: r.get(1)?,
                        courier: r.get(2)?,
                        status: r.get(3)?,
                        total_uzs: r.get(4)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }
}

/// Folds `(courier, status, payment, fee, total)` rows into per-courier summaries (input sorted by courier).
pub(crate) fn summarize(rows: &[(String, String, String, i64, i64)]) -> Vec<CourierSummary> {
    let mut out: Vec<CourierSummary> = Vec::new();
    for (courier, status, payment, fee, total) in rows {
        if status == ST_CANCELLED {
            continue;
        }
        let idx = match out.iter().position(|c| &c.courier == courier) {
            Some(i) => i,
            None => {
                out.push(CourierSummary { courier: courier.clone(), ..CourierSummary::default() });
                out.len() - 1
            }
        };
        let c = &mut out[idx];
        let delivered = status == ST_DELIVERED;
        if delivered {
            c.delivered += 1;
        } else {
            c.open += 1;
        }
        c.fees = c.fees.saturating_add(*fee);
        if payment == PAY_COD {
            if delivered {
                c.cod_handed = c.cod_handed.saturating_add(*total);
            } else {
                c.cod_pending = c.cod_pending.saturating_add(*total);
            }
        }
    }
    out.sort_by(|a, b| a.courier.cmp(&b.courier));
    out
}

/// `(label, value)` lines of the courier block of a printed X / Z report. Empty without deliveries.
pub fn shift_report_lines(summary: &[CourierSummary]) -> Vec<(String, String)> {
    if summary.is_empty() {
        return Vec::new();
    }
    let f = crate::db::format_uzs;
    let mut lines = vec![("YETKAZMALAR".to_string(), String::new())];
    let mut pending_total = 0i64;
    for c in summary {
        let name = if c.courier.is_empty() { "Kuryersiz".to_string() } else { c.courier.clone() };
        lines.push((format!("{name}:"), format!("{} ta yetkazdi", c.delivered)));
        if c.open > 0 {
            lines.push(("  Yo'lda / tayyorlanmoqda:".into(), format!("{} ta", c.open)));
        }
        if c.fees > 0 {
            lines.push(("  Yetkazish haqi:".into(), format!("{} so'm", f(c.fees))));
        }
        if c.cod_handed > 0 {
            lines.push(("  Naqd topshirdi:".into(), format!("{} so'm", f(c.cod_handed))));
        }
        if c.cod_pending > 0 {
            lines.push(("  Topshirishi kerak:".into(), format!("{} so'm", f(c.cod_pending))));
        }
        pending_total = pending_total.saturating_add(c.cod_pending);
    }
    if pending_total > 0 {
        lines.push(("Kuryerlarda (kutilgan naqdda bor):".into(), format!("{} so'm", f(pending_total))));
    }
    lines
}

/// "Oldingi smenadan" lines: cash-on-delivery orders of earlier shifts settled in this one (their cash is in the
/// earlier shift's expected cash, so this drawer may hold that much more). `limit` caps the order lines (screen);
/// the rest is one "va yana N ta" line. Empty when there are none.
pub fn carried_lines(carried: &[CarriedCod], limit: usize) -> Vec<(String, String)> {
    if carried.is_empty() {
        return Vec::new();
    }
    let f = crate::db::format_uzs;
    let total = carried.iter().fold(0i64, |acc, c| acc.saturating_add(c.total_uzs));
    let mut lines = vec![(format!("Oldingi smenadan ({} ta):", carried.len()), format!("{} so'm", f(total)))];
    for c in carried.iter().take(limit) {
        let who = if c.courier.is_empty() { "kuryersiz" } else { c.courier.as_str() };
        let what = if c.status == ST_CANCELLED { "bekor (vozvrat)" } else { "yetkazildi" };
        lines.push((format!("  №{} · {who} · {what}", c.order_no), format!("{} so'm", f(c.total_uzs))));
    }
    if carried.len() > limit {
        lines.push((format!("  va yana {} ta", carried.len() - limit), String::new()));
    }
    lines
}

/// The whole courier block of an X / Z report: this shift's couriers, then "Oldingi smenadan". Empty when both are.
pub fn report_lines(summary: &[CourierSummary], carried: &[CarriedCod], carried_limit: usize) -> Vec<(String, String)> {
    let mut lines = shift_report_lines(summary);
    if !carried.is_empty() {
        if lines.is_empty() {
            lines.push(("YETKAZMALAR".to_string(), String::new()));
        }
        lines.extend(carried_lines(carried, carried_limit));
    }
    lines
}

/// Printed courier block of a shift read from the database (every carried order listed; read errors = no lines).
pub fn print_lines(db: &Database, shift_id: &str) -> Vec<(String, String)> {
    report_lines(
        &db.delivery_shift_summary(shift_id).unwrap_or_default(),
        &db.delivery_carried_in(shift_id).unwrap_or_default(),
        usize::MAX,
    )
}

/// Carried orders shown one by one on the X card / Z screen (rows are 46 px tall there).
const SCREEN_CARRIED_LIMIT: usize = 3;

/// On-screen `(label, value, red)` rows of the courier block (X card, Z close): the printed lines (at most
/// [`SCREEN_CARRIED_LIMIT`] carried orders), money still with a courier in red.
pub fn rows_of(summary: &[CourierSummary], carried: &[CarriedCod]) -> Vec<(String, String, bool)> {
    report_lines(summary, carried, SCREEN_CARRIED_LIMIT)
        .into_iter()
        .map(|(label, value)| {
            let red = label.contains("Topshirishi kerak") || label.starts_with("Kuryerlarda");
            (label, value, red)
        })
        .collect()
}

/// [`rows_of`] for a shift read from the database (a read error gives no rows: the report still shows).
pub fn screen_rows(db: &Database, shift_id: &str) -> Vec<(String, String, bool)> {
    rows_of(
        &db.delivery_shift_summary(shift_id).unwrap_or_default(),
        &db.delivery_carried_in(shift_id).unwrap_or_default(),
    )
}

/// Z close warning while cash-on-delivery orders of the shift are still out ("" = nothing to warn about): lists
/// them (at most 3, then "va yana N ta"); closing anyway needs the owner's PIN (`z_confirm`).
pub fn z_warning(open: &[OpenCod]) -> String {
    if open.is_empty() {
        return String::new();
    }
    let f = crate::db::format_uzs;
    let total = open.iter().fold(0i64, |acc, o| acc.saturating_add(o.total_uzs));
    let mut list: Vec<String> = open
        .iter()
        .take(3)
        .map(|o| {
            let who = if o.courier.is_empty() { "kuryersiz" } else { o.courier.as_str() };
            format!("№{} {who} {}", o.order_no, f(o.total_uzs))
        })
        .collect();
    if open.len() > 3 {
        list.push(format!("va yana {} ta", open.len() - 3));
    }
    format!(
        "Diqqat: {} ta naqd yetkazma yopilmagan ({}), jami {} so'm hali kassaga kelmagan. Kutilgan naqd bu pulni o'z ichiga \
         oladi. Avval \"Yetkazildi\" belgilang; baribir yopish uchun egasining PIN-kodi kerak.",
        open.len(),
        list.join(", "),
        f(total)
    )
}

/// Cash-difference reason of a Z close the owner approved while cash-on-delivery orders were still out: the typed
/// reason plus who approved and how much was out (stored only when the count differs, like every reason).
pub fn z_close_reason(reason: &str, open: &[OpenCod], approver: Option<&str>) -> String {
    let Some(name) = approver.filter(|_| !open.is_empty()) else { return reason.to_string() };
    let total = open.iter().fold(0i64, |acc, o| acc.saturating_add(o.total_uzs));
    let note = format!("Kuryerlarda naqd: {} so'm ({} ta), egasi ruxsat berdi: {name}", crate::db::format_uzs(total), open.len());
    if reason.trim().is_empty() {
        note
    } else {
        format!("{} · {note}", reason.trim())
    }
}

/// Cash still with couriers in the shift (open `cod` orders).
#[cfg(test)]
pub fn pending_cod_total(summary: &[CourierSummary]) -> i64 {
    summary.iter().fold(0i64, |acc, c| acc.saturating_add(c.cod_pending))
}

#[cfg(test)]
#[path = "delivery_tests.rs"]
mod tests;
