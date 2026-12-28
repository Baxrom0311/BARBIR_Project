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
//! - Local status (never synced): `cooking` -> `on_way` (courier assigned) -> `delivered`; any open order becomes
//!   `cancelled` only through a refund (Vozvrat, owner PIN), which also gives the money back.
//! - Phone -> last address is remembered locally (`cafe_delivery_addresses`) to autofill the next order.
//!
//! Inert for shops and with the switch off: no `delivery` meta is sent, no rows, sale payloads unchanged.
use super::features::{CafeFeatures, KEY_CAFE_FEATURES};
use crate::db::{now_iso, Database, DbError, DbResult};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

/// Highest delivery fee one order may carry (so'm).
pub const MAX_DELIVERY_FEE: i64 = 1_000_000;
/// Local settings (default fee, couriers): one JSON document, this kassa only.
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
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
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
fn enqueue_unsent_couriers_tx(tx: &Connection, s: &DeliverySettings) -> DbResult<()> {
    for c in &s.couriers {
        let key = courier_key(c);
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

/// The stored features read on an open connection (inside the checkout transaction).
fn module_on_conn(conn: &Connection) -> bool {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", params![KEY_CAFE_FEATURES], |r| r.get::<_, String>(0))
        .optional()
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<CafeFeatures>(&raw).ok())
        .is_some_and(|f| matches!(f.business_type.as_str(), "fastfood" | "cafe") && f.delivery)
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
            updated_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_cafe_deliveries_status ON cafe_deliveries(status, created_at);

        CREATE TABLE IF NOT EXISTS cafe_delivery_addresses (
            phone TEXT PRIMARY KEY,
            address TEXT NOT NULL,
            landmark TEXT NOT NULL DEFAULT '',
            updated_at TEXT NOT NULL
        );",
    )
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
pub(crate) fn refund_tx(conn: &Connection, sale_id: &str, now: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE cafe_deliveries SET status = 'cancelled', updated_at = ?2 WHERE sale_id = ?1 AND status <> 'cancelled'",
        params![sale_id, now],
    )?;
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

impl Database {
    /// Adds a courier to the list (errors in Uzbek: empty, too long, duplicate, list full) and queues it as a
    /// `cafe_config` `courier` entity in the same transaction, so every kassa of the shop gets it.
    pub fn delivery_add_courier(&self, name: &str) -> DbResult<()> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut s = load_settings_conn(&tx)?;
            s.add_courier(name)?;
            store_settings_conn(&tx, &s)?;
            // The new courier has no version yet, so this queues it (plus any courier never sent before).
            enqueue_unsent_couriers_tx(&tx, &s)?;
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
            enqueue_unsent_couriers_tx(&tx, &s)?;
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
                "SELECT COUNT(*) FROM cafe_deliveries WHERE status IN ('cooking', 'on_way')",
                [],
                |r| r.get(0),
            )?)
        })
    }

    /// Open deliveries (any day, oldest first) followed by today's finished ones (newest first), at most `limit`.
    pub fn delivery_rows(&self, limit: i64) -> DbResult<Vec<DeliveryRow>> {
        let today = super::orders::order_day_of(&now_iso());
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT d.sale_id, COALESCE(o.order_no, 0), COALESCE(o.order_day, ''), d.created_at, d.phone, d.address,
                        d.landmark, d.note, d.fee_uzs, d.payment, d.status, d.courier, COALESCE(s.total_uzs, 0)
                 FROM cafe_deliveries d
                 LEFT JOIN cafe_orders o ON o.sale_id = d.sale_id
                 LEFT JOIN sales s ON s.id = d.sale_id
                 WHERE d.status IN ('cooking', 'on_way') OR o.order_day = ?1
                 ORDER BY CASE WHEN d.status IN ('cooking', 'on_way') THEN 0 ELSE 1 END,
                          CASE WHEN d.status IN ('cooking', 'on_way') THEN d.created_at END ASC,
                          d.created_at DESC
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
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let cur: Option<(String, String)> = tx
                .query_row(
                    "SELECT status, courier FROM cafe_deliveries WHERE sale_id = ?1",
                    params![sale_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((from, old_courier)) = cur else {
                return Err(DbError::NotFound("Yetkazma topilmadi".into()));
            };
            if !transition_ok(&from, status) {
                return Err(DbError::Validation(match from.as_str() {
                    ST_DELIVERED => "Bu buyurtma allaqachon yetkazilgan".to_string(),
                    ST_CANCELLED => "Bu buyurtma bekor qilingan".to_string(),
                    _ if status == ST_DELIVERED => "Avval kuryerni tanlang (Yo'lda)".to_string(),
                    _ => format!("Holatni o'zgartirib bo'lmaydi: {} -> {}", status_label(&from), status_label(status)),
                }));
            }
            let next_courier = if status == ST_ON_WAY { courier } else { old_courier };
            if next_courier.is_empty() {
                return Err(DbError::Validation("Kuryerni tanlang".into()));
            }
            tx.execute(
                "UPDATE cafe_deliveries SET status = ?2, courier = ?3, updated_at = ?4 WHERE sale_id = ?1",
                params![sale_id, status, next_courier, now],
            )?;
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

/// On-screen `(label, value, red)` rows of the courier block (X card, Z close): the printed lines, money still with
/// a courier in red.
pub fn rows_of(summary: &[CourierSummary]) -> Vec<(String, String, bool)> {
    shift_report_lines(summary)
        .into_iter()
        .map(|(label, value)| {
            let red = label.contains("Topshirishi kerak") || label.starts_with("Kuryerlarda");
            (label, value, red)
        })
        .collect()
}

/// [`rows_of`] for a shift read from the database (a read error gives no rows: the report still shows).
pub fn screen_rows(db: &Database, shift_id: &str) -> Vec<(String, String, bool)> {
    rows_of(&db.delivery_shift_summary(shift_id).unwrap_or_default())
}

/// Z close warning while couriers still hold cash-on-delivery money ("" = nothing to warn about).
pub fn z_warning(summary: &[CourierSummary]) -> String {
    let pending = pending_cod_total(summary);
    if pending <= 0 {
        return String::new();
    }
    let open: i64 = summary.iter().filter(|c| c.cod_pending > 0).map(|c| c.open).sum();
    format!(
        "Diqqat: kuryerlarda hali {} so'm naqd bor ({open} ta yetkazma). Kutilgan naqd bu pulni o'z ichiga oladi: \
         kuryer qaytib \"Yetkazildi\" belgilanganidan keyin sanang yoki farqni shu bilan izohlang.",
        crate::db::format_uzs(pending)
    )
}

/// Cash still with couriers in the shift (open `cod` orders).
pub fn pending_cod_total(summary: &[CourierSummary]) -> i64 {
    summary.iter().fold(0i64, |acc, c| acc.saturating_add(c.cod_pending))
}

#[cfg(test)]
#[path = "delivery_tests.rs"]
mod tests;
