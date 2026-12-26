//! Business type and the cafe / fast-food modules the owner switched on. Stored as one JSON document in the
//! `settings` table (key [`KEY_CAFE_FEATURES`]), same pattern as `profile::ShopProfile`. A missing or broken
//! document always means "shop" (today's behaviour), so a bad value can never stop the POS.
use crate::db::{enqueue_outbox, Database, DbError, DbResult};
use crate::db::remote::RemoteOutcome;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

pub const KEY_CAFE_FEATURES: &str = "cafe_features";

/// Highest service charge the till accepts (percent of the receipt after discount).
pub const MAX_SERVICE_CHARGE_PCT: u32 = 30;

/// Bumped whenever the features are stored, so the UI can refresh without polling the DB.
static VERSION: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CafeFeatures {
    /// "shop" (default) | "fastfood" | "cafe"
    pub business_type: String,
    /// Menu tiles on the kassa screen.
    pub menu_grid: bool,
    /// Daily order number (big on the receipt).
    pub order_numbers: bool,
    /// "Shu yerda / Olib ketish" choice.
    pub order_types: bool,
    /// + "Yetkazib berish".
    pub delivery: bool,
    /// Per-dish note ("piyozsiz").
    pub item_notes: bool,
    /// Kitchen printer.
    pub kitchen_printer: bool,
    /// Windows printer name ('' = off).
    pub kitchen_printer_name: String,
    /// 1..3
    pub kitchen_copies: u32,
    /// 0..30, 0 = off.
    pub service_charge_pct: u32,
    pub service_charge_dine_in_only: bool,
    /// Sell `track_stock = 0` dishes without stock.
    pub sell_without_stock: bool,
    // Phase 2 (shown as "Tez kunda" in the UI for now):
    pub modifiers: bool,
    pub tables: bool,
    pub waiter_app: bool,
    pub recipes: bool,
}

impl Default for CafeFeatures {
    fn default() -> Self {
        Self {
            business_type: "shop".into(),
            menu_grid: false,
            order_numbers: false,
            order_types: false,
            delivery: false,
            item_notes: false,
            kitchen_printer: false,
            kitchen_printer_name: String::new(),
            kitchen_copies: 1,
            service_charge_pct: 0,
            service_charge_dine_in_only: false,
            sell_without_stock: false,
            modifiers: false,
            tables: false,
            waiter_app: false,
            recipes: false,
        }
    }
}

fn known_business_type(kind: &str) -> bool {
    matches!(kind, "shop" | "fastfood" | "cafe")
}

impl CafeFeatures {
    /// Unknown/corrupt JSON falls back to defaults (shop) so a bad document can never stop the POS.
    /// Out-of-range numbers of a stored document are clamped instead of rejected.
    pub fn load(db: &Database) -> Self {
        db.get_setting(KEY_CAFE_FEATURES)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
            .map(Self::sanitized)
            .unwrap_or_default()
    }

    /// Validates and stores the features (messages in Uzbek for the settings screen). In the same transaction a
    /// `cafe_features` outbox event (payload = this JSON object) is queued; the server keeps it per shop.
    pub fn save(&self, db: &Database) -> Result<(), String> {
        self.validate()?;
        let mut clean = self.clone();
        clean.kitchen_printer_name = clean.kitchen_printer_name.trim().to_string();
        db.with_conn(|conn| {
            let tx = conn.transaction()?;
            store_setting(&tx, &clean)?;
            enqueue_outbox(&tx, "cafe_features", KEY_CAFE_FEATURES, &clean)?;
            tx.commit()?;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
        VERSION.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// Recommended module set for a business type. Unknown kinds give the shop defaults.
    pub fn preset(kind: &str) -> Self {
        match kind {
            "fastfood" => Self {
                business_type: "fastfood".into(),
                menu_grid: true,
                order_numbers: true,
                order_types: true,
                item_notes: true,
                kitchen_printer: true,
                sell_without_stock: true,
                ..Self::default()
            },
            "cafe" => Self {
                business_type: "cafe".into(),
                service_charge_pct: 10,
                service_charge_dine_in_only: true,
                ..Self::preset("fastfood")
            },
            _ => Self::default(),
        }
    }

    /// True for fast-food and cafe (anything but the default shop).
    pub fn is_cafe(&self) -> bool {
        self.business_type != "shop"
    }

    /// Changes every time features are saved (UI refresh trigger).
    pub fn version() -> u64 {
        VERSION.load(Ordering::Relaxed)
    }

    /// Service charge for a receipt of `base` so'm (after discount), rounded to the nearest so'm.
    /// 0 when the charge is off, or when it is dine-in only and the order is not `dine_in`.
    pub fn service_charge_for(&self, base: i64, order_type: &str) -> i64 {
        let pct = self.service_charge_pct.min(MAX_SERVICE_CHARGE_PCT) as i64;
        if pct == 0 || base <= 0 || (self.service_charge_dine_in_only && order_type != "dine_in") {
            return 0;
        }
        let v = (base as i128 * pct as i128 + 50) / 100;
        i64::try_from(v).unwrap_or(0)
    }

    fn validate(&self) -> Result<(), String> {
        if !known_business_type(&self.business_type) {
            return Err(format!("Noma'lum biznes turi: {}", self.business_type));
        }
        if !(1..=3).contains(&self.kitchen_copies) {
            return Err("Oshxona cheki nusxasi 1 dan 3 gacha bo'lishi kerak".into());
        }
        if self.service_charge_pct > MAX_SERVICE_CHARGE_PCT {
            return Err(format!("Xizmat haqi 0 dan {MAX_SERVICE_CHARGE_PCT}% gacha bo'lishi kerak"));
        }
        if self.kitchen_printer_name.trim().chars().count() > 128 {
            return Err("Oshxona printeri nomi juda uzun".into());
        }
        Ok(())
    }

    fn sanitized(mut self) -> Self {
        if !known_business_type(&self.business_type) {
            self.business_type = "shop".into();
        }
        self.kitchen_copies = self.kitchen_copies.clamp(1, 3);
        self.service_charge_pct = self.service_charge_pct.min(MAX_SERVICE_CHARGE_PCT);
        self
    }
}

fn store_setting(conn: &Connection, features: &CafeFeatures) -> DbResult<()> {
    let raw = serde_json::to_string(features)?;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![KEY_CAFE_FEATURES, raw],
    )?;
    Ok(())
}

/// Pulled `cafe_features` event (another kassa / the server): stored like [`CafeFeatures::save`] but NOT queued
/// again. An invalid document is reported as malformed (the cursor moves on, the local features stay).
pub(crate) fn apply_remote(conn: &Connection, payload: &serde_json::Value) -> DbResult<RemoteOutcome> {
    let mut f: CafeFeatures = serde_json::from_value(payload.clone())
        .map_err(|e| DbError::Validation(format!("cafe_features: {e}")))?;
    f.validate().map_err(|e| DbError::Validation(format!("cafe_features: {e}")))?;
    // The kitchen printer name is a Windows queue name of THIS computer: another kassa's value is not taken.
    let local: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", params![KEY_CAFE_FEATURES], |r| r.get(0))
        .optional()?;
    f.kitchen_printer_name = local
        .and_then(|raw| serde_json::from_str::<CafeFeatures>(&raw).ok())
        .map(|l| l.kitchen_printer_name)
        .unwrap_or_default();
    store_setting(conn, &f)?;
    VERSION.fetch_add(1, Ordering::Relaxed);
    Ok(RemoteOutcome::Applied { catalog_changed: false, warnings: Vec::new() })
}
