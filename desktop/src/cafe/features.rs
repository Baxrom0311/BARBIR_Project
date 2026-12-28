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

/// Loyalty (cashback): highest cashback percent the owner can set.
pub const MAX_LOYALTY_PCT: u32 = 20;
/// Loyalty: default cashback percent.
pub const DEFAULT_LOYALTY_PCT: u32 = 5;
/// Loyalty: default share of a receipt (percent) that may be paid with bonus.
pub const DEFAULT_LOYALTY_MAX_SHARE_PCT: u32 = 50;
/// Loyalty: highest "minimum sale to earn" (so'm).
pub const MAX_LOYALTY_MIN_SALE: i64 = 10_000_000;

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
    /// Kitchen printer language: "" = ESC/POS (default), "tspl" = TSPL-only printer. Independent of the receipt
    /// printer's global `printer_language`. Like the printer name it describes THIS computer's printer.
    pub kitchen_printer_language: String,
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
    // Phase 4 (research 2026-12-26: what Uzbek fast-food POSes ship):
    /// "Buyurtmangiz tayyor" screen (TV / second monitor via the kassa's Wi-Fi server).
    pub order_board: bool,
    /// Kitchen screen (tablet browser via the kassa's Wi-Fi server): cooks tap a ticket ready.
    pub kds: bool,
    /// Stop-list: dishes marked "tugadi" can't be sold (kassa + waiter phone).
    pub stop_list: bool,
    /// Fixed-price combo sets (burger + fries + drink).
    pub combos: bool,
    /// Kitchen stations: each dish category goes to its own printer (grill, bar...).
    pub kitchen_stations: bool,
    /// Stop-list: the owner switched OFF the automatic "xomashyo tugadi" stop of recipe dishes (default false = auto
    /// stop on). Left out of the JSON while false, so older payloads stay byte-identical.
    #[serde(skip_serializing_if = "is_false")]
    pub stop_auto_off: bool,
    /// Stop-list: manual stops are kept overnight (default false = a stop is for today, cleared the next day).
    #[serde(skip_serializing_if = "is_false")]
    pub stop_keep_overnight: bool,
    /// Loyalty / cashback by phone number (phase 4). The four loyalty fields are left out of the JSON while they hold
    /// their defaults, so profiles of owners who never touched loyalty stay byte-identical.
    #[serde(skip_serializing_if = "is_false")]
    pub loyalty: bool,
    /// Cashback percent of the paid amount (0..=20, default 5).
    #[serde(skip_serializing_if = "is_default_loyalty_pct")]
    pub loyalty_pct: u32,
    /// Minimum paid amount (so'm) for a receipt to earn bonus (0 = every receipt).
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub loyalty_min_sale: i64,
    /// Highest share of a receipt (percent, 0..=100, default 50) that may be paid with bonus.
    #[serde(skip_serializing_if = "is_default_loyalty_share")]
    pub loyalty_max_share_pct: u32,
    /// Public QR menu: guests scan a QR on the table and see the menu on the cloud server (`/menu/<token>`, see
    /// [`super::qr_menu`]). Left out of the JSON while false, so older payloads stay byte-identical.
    #[serde(skip_serializing_if = "is_false")]
    pub qr_menu: bool,
    /// Guest calls from a table QR card ("Ofitsiantni chaqirish" / "Hisobni so'rash", see [`super::qr_call`]). Needs
    /// `qr_menu`. Left out of the JSON while false, so older payloads stay byte-identical.
    #[serde(skip_serializing_if = "is_false")]
    pub qr_call: bool,
    /// When this profile was saved (RFC3339, set by [`CafeFeatures::save`]). Pulled profiles older than (or as old
    /// as) the stored one are ignored, so the kassas converge on the newest save. "" = unstamped (older client).
    pub updated_at: String,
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
            kitchen_printer_language: String::new(),
            kitchen_copies: 1,
            service_charge_pct: 0,
            service_charge_dine_in_only: false,
            sell_without_stock: false,
            modifiers: false,
            tables: false,
            waiter_app: false,
            recipes: false,
            order_board: false,
            kds: false,
            stop_list: false,
            combos: false,
            kitchen_stations: false,
            stop_auto_off: false,
            stop_keep_overnight: false,
            loyalty: false,
            loyalty_pct: DEFAULT_LOYALTY_PCT,
            loyalty_min_sale: 0,
            loyalty_max_share_pct: DEFAULT_LOYALTY_MAX_SHARE_PCT,
            qr_menu: false,
            qr_call: false,
            updated_at: String::new(),
        }
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_default_loyalty_pct(v: &u32) -> bool {
    *v == DEFAULT_LOYALTY_PCT
}

fn is_default_loyalty_share(v: &u32) -> bool {
    *v == DEFAULT_LOYALTY_MAX_SHARE_PCT
}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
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
        clean.kitchen_printer_language = normalize_printer_language(&clean.kitchen_printer_language).to_string();
        clean.updated_at = crate::db::now_iso();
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

    /// True when the kitchen tickets go out as TSPL pages (`kitchen_printer_language == "tspl"`).
    pub fn kitchen_tspl(&self) -> bool {
        normalize_printer_language(&self.kitchen_printer_language) == "tspl"
    }

    /// True for fast-food and cafe (anything but the default shop).
    pub fn is_cafe(&self) -> bool {
        self.business_type != "shop"
    }

    /// Changes every time features are saved (UI refresh trigger).
    pub fn version() -> u64 {
        VERSION.load(Ordering::Relaxed)
    }

    /// Service charge for a receipt of `base` so'm (after discount), rounded DOWN to the so'm: at the 30 % cap a
    /// rounded-up charge would exceed `base * 30 / 100` and the sale would be refused (`validate_service_charge`).
    /// 0 when the charge is off, or when it is dine-in only and the order is not `dine_in`.
    pub fn service_charge_for(&self, base: i64, order_type: &str) -> i64 {
        let pct = self.service_charge_pct.min(MAX_SERVICE_CHARGE_PCT) as i64;
        if pct == 0 || base <= 0 || (self.service_charge_dine_in_only && order_type != "dine_in") {
            return 0;
        }
        let v = (base as i128 * pct as i128) / 100;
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
        if !matches!(self.kitchen_printer_language.trim().to_ascii_lowercase().as_str(), "" | "escpos" | "tspl") {
            return Err("Oshxona printeri tili noma'lum (ESC/POS yoki TSPL)".into());
        }
        if self.loyalty_pct > MAX_LOYALTY_PCT {
            return Err(format!("Bonus (keshbek) 0 dan {MAX_LOYALTY_PCT}% gacha bo'lishi kerak"));
        }
        if !(0..=MAX_LOYALTY_MIN_SALE).contains(&self.loyalty_min_sale) {
            return Err("Bonus uchun eng kam xarid summasi noto'g'ri".into());
        }
        if self.loyalty_max_share_pct > 100 {
            return Err("Bonus bilan to'lash ulushi 0 dan 100% gacha bo'lishi kerak".into());
        }
        Ok(())
    }

    pub(crate) fn sanitized(mut self) -> Self {
        if !known_business_type(&self.business_type) {
            self.business_type = "shop".into();
        }
        self.kitchen_copies = self.kitchen_copies.clamp(1, 3);
        self.service_charge_pct = self.service_charge_pct.min(MAX_SERVICE_CHARGE_PCT);
        self.kitchen_printer_language = normalize_printer_language(&self.kitchen_printer_language).to_string();
        self.loyalty_pct = self.loyalty_pct.min(MAX_LOYALTY_PCT);
        self.loyalty_min_sale = self.loyalty_min_sale.clamp(0, MAX_LOYALTY_MIN_SALE);
        self.loyalty_max_share_pct = self.loyalty_max_share_pct.min(100);
        self
    }

    /// True when the loyalty module is active (cafe / fast-food AND the `loyalty` switch).
    pub fn loyalty_on(&self) -> bool {
        self.is_cafe() && self.loyalty
    }

    /// True when the public QR menu is active (cafe / fast-food AND the `qr_menu` switch).
    pub fn qr_menu_on(&self) -> bool {
        self.is_cafe() && self.qr_menu
    }

    /// True when guests can call the waiter / ask for the bill from a table QR card (QR menu on AND `qr_call`).
    pub fn qr_call_on(&self) -> bool {
        self.qr_menu_on() && self.qr_call
    }
}

/// "tspl" stays "tspl"; anything else (incl. "escpos" and unknown values) is the ESC/POS default "".
fn normalize_printer_language(lang: &str) -> &'static str {
    if lang.trim().eq_ignore_ascii_case("tspl") {
        "tspl"
    } else {
        ""
    }
}

/// Last writer wins by `updated_at`: `true` when a pulled profile stamped `incoming` should replace the stored one
/// stamped `stored`. An unstamped pulled profile (older client) or an unstamped stored one always applies; equal or
/// older timestamps do not. Timestamps are compared as instants (RFC3339, any offset), text order as a fallback.
pub(crate) fn remote_features_newer(incoming: &str, stored: &str) -> bool {
    let (incoming, stored) = (incoming.trim(), stored.trim());
    if incoming.is_empty() || stored.is_empty() {
        return true;
    }
    match (chrono::DateTime::parse_from_rfc3339(incoming), chrono::DateTime::parse_from_rfc3339(stored)) {
        (Ok(a), Ok(b)) => a > b,
        _ => incoming > stored,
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
/// again. An invalid document is reported as malformed (the cursor moves on, the local features stay). A profile
/// that is not newer than the stored one (by `updated_at`, see [`remote_features_newer`]) is ignored.
pub(crate) fn apply_remote(conn: &Connection, payload: &serde_json::Value) -> DbResult<RemoteOutcome> {
    let mut f: CafeFeatures = serde_json::from_value(payload.clone())
        .map_err(|e| DbError::Validation(format!("cafe_features: {e}")))?;
    f.validate().map_err(|e| DbError::Validation(format!("cafe_features: {e}")))?;
    let local: Option<CafeFeatures> = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", params![KEY_CAFE_FEATURES], |r| r.get::<_, String>(0))
        .optional()?
        .and_then(|raw| serde_json::from_str::<CafeFeatures>(&raw).ok());
    if let Some(l) = local.as_ref() {
        if !remote_features_newer(&f.updated_at, &l.updated_at) {
            return Ok(RemoteOutcome::Ignored);
        }
    }
    // The kitchen printer (name and language) is a Windows queue of THIS computer: another kassa's value is not taken.
    let (name, lang) = local.map(|l| (l.kitchen_printer_name, l.kitchen_printer_language)).unwrap_or_default();
    f.kitchen_printer_name = name;
    f.kitchen_printer_language = normalize_printer_language(&lang).to_string();
    f.updated_at = f.updated_at.trim().to_string();
    store_setting(conn, &f)?;
    VERSION.fetch_add(1, Ordering::Relaxed);
    Ok(RemoteOutcome::Applied { catalog_changed: false, warnings: Vec::new() })
}
