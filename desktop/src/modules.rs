//! Biznes turi va modullar (docs/design/business-types.md). One registry shared with the server
//! (`backend/internal/models/modules.go`) and the phone (`mobile/lib/models/business_modules.dart`): keep them in step.
//!
//! The profile `{business_type, modules (owner overrides), updated_at}` is stored in `settings` (key
//! [`KEY_BUSINESS_MODULES`]) and travels as the `business_modules` sync event (last writer wins by `updated_at`).
//! No profile = never configured (every kassa before this feature): every module that existed before the profile
//! ([`legacy_on`], the grocery set) stays ON, so nothing disappears for existing shops; modules built later
//! (variants, exchange, seasonal_discounts, wholesale, delivery) stay OFF until the owner picks them. A module switched off only hides screens and buttons; no data is deleted.
//!
//! Cafe mode keeps its own switches in [`CafeFeatures`]; the cafe modules here (tables, kitchen, modifiers, recipes,
//! waiter) and, IN CAFE MODE, delivery are aliases read from it, so older cafe kassas keep working unchanged.
//! Outside cafe mode delivery is an ordinary general module (building materials shops), like wholesale. Both are
//! "opt-in" ([`opt_in`]): a kassa that never saved a profile does not get them, so grocery shops are unchanged.
use crate::cafe::CafeFeatures;
use crate::db::remote::RemoteOutcome;
use crate::db::{enqueue_outbox, Database, DbError, DbResult};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};

pub const KEY_BUSINESS_MODULES: &str = "business_modules";

/// Bumped whenever the profile is stored (here or pulled), so the UI refreshes without polling the DB.
static VERSION: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleKind {
    /// Built; switched by the owner's overrides.
    General,
    /// Built for cafe / fast-food only; mirrors a [`CafeFeatures`] switch.
    Cafe,
    /// Not built yet ("Tez orada"): never on, cannot be enabled.
    Soon,
}

pub struct ModuleDef {
    pub code: &'static str,
    pub kind: ModuleKind,
    pub title: &'static str,
    pub detail: &'static str,
}

pub const MODULES: [ModuleDef; 19] = [
    ModuleDef { code: "pack_units", kind: ModuleKind::General, title: "Blok / dona", detail: "Qadoq (blok, quti) va dona, qadoq shtrix-kodi va narxi" },
    ModuleDef { code: "weighed", kind: ModuleKind::General, title: "Tarozi tovarlari", detail: "Kg, litr, metr; tarozi va vazn shtrix-kodi" },
    ModuleDef { code: "marking", kind: ModuleKind::General, title: "Markirovka (Asl Belgisi)", detail: "Yangi tovarga markirovka belgisi. Belgilangan tovarlar tekshiruvi doim ishlaydi" },
    ModuleDef { code: "nasiya", kind: ModuleKind::General, title: "Nasiya", detail: "Mijoz qarzi: Nasiyalar sahifasi va aralash to'lovda nasiya" },
    ModuleDef { code: "suppliers_debt", kind: ModuleKind::General, title: "Ta'minotchi qarzi", detail: "Ta'minotchilar sahifasi: qarz va to'lovlar" },
    ModuleDef { code: "reorder", kind: ModuleKind::General, title: "Buyurtma ro'yxati", detail: "Minimal qoldiqdan kam tovarlar, ta'minotchi bo'yicha" },
    ModuleDef { code: "price_tags", kind: ModuleKind::General, title: "Narx teglari", detail: "Teg chop etish, narxi o'zgargan teglar" },
    ModuleDef { code: "expiry", kind: ModuleKind::General, title: "Yaroqlilik muddati", detail: "Partiya muddati, \"Muddati\" ro'yxati" },
    ModuleDef { code: "variants", kind: ModuleKind::General, title: "O'lcham va rang", detail: "Har variantga shtrix-kod va qoldiq" },
    ModuleDef { code: "exchange", kind: ModuleKind::General, title: "Almashtirish", detail: "Vozvrat va yangi sotuv bitta amalda" },
    ModuleDef { code: "seasonal_discounts", kind: ModuleKind::General, title: "Mavsumiy chegirma", detail: "Kolleksiya / mavsum bo'yicha chegirma" },
    ModuleDef { code: "wholesale", kind: ModuleKind::General, title: "Ulgurji narx", detail: "Narx ro'yxatlari (Ulgurji, Usta), miqdor bo'yicha narx, mijozga narx guruhi" },
    ModuleDef { code: "delivery", kind: ModuleKind::General, title: "Yetkazib berish", detail: "Manzil, mo'ljal, kuryer, holat va naqd yetkazish (kafeda kafe sozlamasidan)" },
    ModuleDef { code: "tables", kind: ModuleKind::Cafe, title: "Stollar", detail: "Stollar, ochiq hisob, hisobni bo'lish" },
    ModuleDef { code: "kitchen", kind: ModuleKind::Cafe, title: "Oshxona", detail: "Oshxona printeri / ekrani" },
    ModuleDef { code: "modifiers", kind: ModuleKind::Cafe, title: "Modifikatorlar", detail: "Katta / kichik, qo'shimchalar" },
    ModuleDef { code: "recipes", kind: ModuleKind::Cafe, title: "Texnik karta", detail: "Retsept bo'yicha xomashyo ayirish" },
    ModuleDef { code: "waiter", kind: ModuleKind::Cafe, title: "Ofitsiant", detail: "Ofitsiant telefoni" },
    ModuleDef { code: "serials", kind: ModuleKind::Soon, title: "Seriya / IMEI", detail: "Seriya raqami va kafolat muddati" },
];

/// Business types: (code, title, detail) in display order.
pub const BUSINESS_TYPES: [(&str, &str, &str); 5] = [
    ("grocery", "Oziq-ovqat", "Oziq-ovqat va ichimlik do'koni"),
    ("cafe", "Kafe", "Stollar, xizmat haqi"),
    ("fastfood", "Fast-food", "Menyu, buyurtma raqami"),
    ("clothing", "Kiyim", "Kiyim va poyabzal"),
    ("building", "Qurilish", "Qurilish va xo'jalik mollari"),
];

/// Default module set of a business type (the design doc table). Cafe "weighed (ixtiyoriy)" is off by default.
pub fn default_modules(business_type: &str) -> &'static [&'static str] {
    match normalize_type(business_type).as_str() {
        "grocery" => &["pack_units", "weighed", "marking", "nasiya", "suppliers_debt", "reorder", "price_tags", "expiry"],
        "cafe" | "fastfood" => &["tables", "kitchen", "modifiers", "recipes", "waiter"],
        "clothing" => &["variants", "exchange", "seasonal_discounts", "price_tags", "nasiya"],
        "building" => &["weighed", "wholesale", "nasiya", "suppliers_debt", "delivery", "reorder"],
        _ => &[],
    }
}

/// Built after the module profile existed: OFF for a kassa that never saved a profile (only an override or the type's
/// default switches it on). Same list as the server's `OptIn` flag.
pub fn opt_in(code: &str) -> bool {
    matches!(code, "wholesale" | "delivery")
}

/// A general module that, in cafe mode, follows a cafe switch instead of the overrides (server `CafeAlias`).
pub fn cafe_aliased(code: &str) -> bool {
    code == "delivery"
}

pub fn module_def(code: &str) -> Option<&'static ModuleDef> {
    MODULES.iter().find(|m| m.code == code)
}

pub fn known_type(t: &str) -> bool {
    BUSINESS_TYPES.iter().any(|(c, _, _)| *c == t)
}

/// "shop" (the cafe profile's value) and "" are the grocery type.
pub fn normalize_type(t: &str) -> String {
    let t = t.trim().to_ascii_lowercase();
    if t.is_empty() || t == "shop" {
        "grocery".into()
    } else {
        t
    }
}

pub fn default_on(business_type: &str, code: &str) -> bool {
    default_modules(business_type).contains(&code)
}

/// A general module that is ON for a shop that never saved a profile: the modules that existed before profiles
/// (exactly the grocery set). Clothing modules built later stay off there, so grocery shops are unaffected.
/// Same rule as the server's `EffectiveModules`.
pub fn legacy_on(code: &str) -> bool {
    default_on("grocery", code)
}

/// The stored profile.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BusinessModules {
    pub business_type: String,
    /// Owner overrides by module code (absent = the type's default). Unknown codes (a newer kassa) are kept.
    pub modules: BTreeMap<String, bool>,
    pub updated_at: String,
}

impl BusinessModules {
    /// The stored profile; `None` = never configured (or unreadable: then the safe "everything on" applies).
    pub fn load(db: &Database) -> Option<Self> {
        db.get_setting(KEY_BUSINESS_MODULES)
            .ok()
            .flatten()
            .filter(|raw| !raw.trim().is_empty())
            .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
            .and_then(|p| p.validated().ok())
    }

    /// Validates, stamps and stores the profile; queues a `business_modules` outbox event in the same transaction.
    pub fn save(&self, db: &Database) -> Result<(), String> {
        let mut clean = self.validated()?;
        clean.updated_at = crate::db::now_iso();
        db.with_conn(|conn| {
            let tx = conn.transaction()?;
            store_setting(&tx, &clean)?;
            enqueue_outbox(&tx, "business_modules", KEY_BUSINESS_MODULES, &clean)?;
            tx.commit()?;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
        VERSION.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// Normalized copy (type "shop" -> grocery); Uzbek message when the type is unknown or the map is absurd.
    pub fn validated(&self) -> Result<Self, String> {
        let mut p = self.clone();
        p.business_type = normalize_type(&p.business_type);
        if !known_type(&p.business_type) {
            return Err(format!("Noma'lum biznes turi: {}", p.business_type));
        }
        if p.modules.len() > 64 || p.modules.keys().any(|k| k.trim().is_empty() || k.len() > 40) {
            return Err("Modullar ro'yxati noto'g'ri".into());
        }
        p.updated_at = p.updated_at.trim().to_string();
        Ok(p)
    }

    /// Changes every time a profile is stored (UI refresh trigger).
    pub fn version() -> u64 {
        VERSION.load(Ordering::Relaxed)
    }

    /// A draft for the settings screen when nothing is stored: the resolved type with every built general
    /// module explicitly ON (the current behaviour), so saving it changes nothing the owner did not touch.
    pub fn legacy_draft(cafe: &CafeFeatures) -> Self {
        let mut modules = BTreeMap::new();
        for m in MODULES.iter().filter(|m| m.kind == ModuleKind::General && legacy_on(m.code)) {
            modules.insert(m.code.to_string(), true);
        }
        Self { business_type: resolve_type(None, cafe), modules, updated_at: String::new() }
    }

    /// Draft state of one general module (override, else the type's default). Soon / cafe modules: false.
    pub fn general_on(&self, code: &str) -> bool {
        match module_def(code) {
            Some(m) if m.kind == ModuleKind::General => {
                self.modules.get(code).copied().unwrap_or_else(|| default_on(&self.business_type, code))
            }
            _ => false,
        }
    }
}

/// The shop's business type: the cafe profile decides cafe vs. not (what the kassa actually runs), the module
/// profile picks among the non-cafe types. Same rule as the server's `ResolveBusinessType`.
pub fn resolve_type(p: Option<&BusinessModules>, cafe: &CafeFeatures) -> String {
    if cafe.is_cafe() {
        return cafe.business_type.clone();
    }
    match p.map(|p| normalize_type(&p.business_type)) {
        Some(t) if known_type(&t) && t != "cafe" && t != "fastfood" => t,
        _ => "grocery".into(),
    }
}

fn cafe_alias_on(code: &str, f: &CafeFeatures) -> bool {
    if !f.is_cafe() {
        return false;
    }
    match code {
        "delivery" => f.order_types && f.delivery,
        "tables" => f.tables,
        "kitchen" => f.kitchen_printer || f.kds || f.kitchen_stations,
        "modifiers" => f.modifiers,
        "recipes" => f.recipes,
        "waiter" => f.waiter_app,
        _ => false,
    }
}

/// Codes of the modules that are ON (same rule as the server's `EffectiveModules`).
pub fn effective(p: Option<&BusinessModules>, cafe: &CafeFeatures) -> BTreeSet<&'static str> {
    let t = resolve_type(p, cafe);
    let mut on = BTreeSet::new();
    for m in MODULES.iter() {
        let v = match m.kind {
            ModuleKind::Soon => false,
            ModuleKind::Cafe => cafe_alias_on(m.code, cafe),
            ModuleKind::General if cafe.is_cafe() && cafe_aliased(m.code) => cafe_alias_on(m.code, cafe),
            ModuleKind::General => match p {
                None => legacy_on(m.code),
                Some(p) => p.modules.get(m.code).copied().unwrap_or_else(|| default_on(&t, m.code)),
            },
        };
        if v {
            on.insert(m.code);
        }
    }
    on
}

/// Effective modules of this kassa right now.
pub fn effective_now(db: &Database) -> BTreeSet<&'static str> {
    effective(BusinessModules::load(db).as_ref(), &CafeFeatures::load(db))
}

/// [`effective_now`] read on an open connection (inside a checkout transaction). Unreadable documents fall back like
/// [`BusinessModules::load`] / [`CafeFeatures::load`] do.
pub fn effective_conn(conn: &Connection) -> BTreeSet<&'static str> {
    let read = |key: &str| -> Option<String> {
        conn.query_row("SELECT value FROM settings WHERE key = ?1", params![key], |r| r.get::<_, String>(0))
            .optional()
            .ok()
            .flatten()
            .filter(|raw| !raw.trim().is_empty())
    };
    let profile = read(KEY_BUSINESS_MODULES)
        .and_then(|raw| serde_json::from_str::<BusinessModules>(&raw).ok())
        .and_then(|p| p.validated().ok());
    let cafe = read(crate::cafe::features::KEY_CAFE_FEATURES)
        .and_then(|raw| serde_json::from_str::<CafeFeatures>(&raw).ok())
        .map(CafeFeatures::sanitized)
        .unwrap_or_default();
    effective(profile.as_ref(), &cafe)
}

/// Whether module `code` is ON, read inside a caller's transaction (checkout). Same rule as [`effective`].
pub(crate) fn module_on_conn(conn: &Connection, code: &str) -> bool {
    effective_conn(conn).contains(code)
}

fn store_setting(conn: &Connection, p: &BusinessModules) -> DbResult<()> {
    let raw = serde_json::to_string(p)?;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![KEY_BUSINESS_MODULES, raw],
    )?;
    Ok(())
}

/// Pulled `business_modules` event: stored like [`BusinessModules::save`] but not queued again. Invalid = malformed
/// (cursor moves on, local profile stays); not newer than the stored one (by `updated_at`) = ignored.
pub(crate) fn apply_remote(conn: &Connection, payload: &serde_json::Value) -> DbResult<RemoteOutcome> {
    let p: BusinessModules = serde_json::from_value(payload.clone())
        .map_err(|e| DbError::Validation(format!("business_modules: {e}")))?;
    let p = p.validated().map_err(|e| DbError::Validation(format!("business_modules: {e}")))?;
    let local: Option<BusinessModules> = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", params![KEY_BUSINESS_MODULES], |r| r.get::<_, String>(0))
        .optional()?
        .and_then(|raw| serde_json::from_str::<BusinessModules>(&raw).ok());
    if let Some(l) = local.as_ref() {
        if !crate::cafe::features::remote_features_newer(&p.updated_at, &l.updated_at) {
            return Ok(RemoteOutcome::Ignored);
        }
    }
    store_setting(conn, &p)?;
    VERSION.fetch_add(1, Ordering::Relaxed);
    Ok(RemoteOutcome::Applied { catalog_changed: false, warnings: Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined(set: &BTreeSet<&str>) -> String {
        set.iter().copied().collect::<Vec<_>>().join(" ")
    }

    fn profile(t: &str, overrides: &[(&str, bool)]) -> BusinessModules {
        BusinessModules {
            business_type: t.into(),
            modules: overrides.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn registry_matches_the_design_doc() {
        let codes: Vec<&str> = MODULES.iter().map(|m| m.code).collect();
        assert_eq!(
            codes,
            [
                "pack_units", "weighed", "marking", "nasiya", "suppliers_debt", "reorder", "price_tags", "expiry",
                "variants", "exchange", "seasonal_discounts", "wholesale", "delivery", "tables", "kitchen",
                "modifiers", "recipes", "waiter", "serials"
            ]
        );
        for built in ["variants", "exchange", "seasonal_discounts", "wholesale", "delivery"] {
            assert_eq!(module_def(built).map(|m| m.kind), Some(ModuleKind::General), "{built}");
            assert!(!legacy_on(built), "{built} must stay off for never-configured shops");
        }
        for soon in ["serials"] {
            assert_eq!(module_def(soon).map(|m| m.kind), Some(ModuleKind::Soon), "{soon}");
        }
        for built in ["wholesale", "delivery"] {
            assert_eq!(module_def(built).map(|m| m.kind), Some(ModuleKind::General), "{built}");
            assert!(opt_in(built), "{built}");
        }
        let types: Vec<&str> = BUSINESS_TYPES.iter().map(|t| t.0).collect();
        assert_eq!(types, ["grocery", "cafe", "fastfood", "clothing", "building"]);
        let sorted = |t: &str| {
            let mut v = default_modules(t).to_vec();
            v.sort_unstable();
            v.join(" ")
        };
        assert_eq!(sorted("grocery"), "expiry marking nasiya pack_units price_tags reorder suppliers_debt weighed");
        assert_eq!(sorted("shop"), sorted("grocery"));
        assert_eq!(sorted("cafe"), "kitchen modifiers recipes tables waiter");
        assert_eq!(sorted("fastfood"), sorted("cafe"));
        assert_eq!(sorted("clothing"), "exchange nasiya price_tags seasonal_discounts variants");
        assert_eq!(sorted("building"), "delivery nasiya reorder suppliers_debt weighed wholesale");
        for t in types {
            for c in default_modules(t) {
                assert!(module_def(c).is_some(), "{t}: {c}");
            }
        }
        for m in MODULES.iter() {
            assert!(!m.title.is_empty() && !m.detail.is_empty(), "{}", m.code);
        }
    }

    #[test]
    fn effective_keeps_existing_shops_unchanged_and_follows_overrides() {
        let shop = CafeFeatures::default();
        let all = "expiry marking nasiya pack_units price_tags reorder suppliers_debt weighed";
        assert_eq!(joined(&effective(None, &shop)), all, "never configured = everything built stays on");

        let mut cafe = CafeFeatures::preset("cafe");
        cafe.tables = true;
        cafe.delivery = true; // order_types is on in the preset
        assert_eq!(
            joined(&effective(None, &cafe)),
            "delivery expiry kitchen marking nasiya pack_units price_tags reorder suppliers_debt tables weighed"
        );
        assert_eq!(resolve_type(None, &cafe), "cafe");

        let p = profile("grocery", &[("nasiya", false), ("expiry", false)]);
        assert_eq!(joined(&effective(Some(&p), &shop)), "marking pack_units price_tags reorder suppliers_debt weighed");
        // clothing: its own modules are built now
        let p = profile("clothing", &[("variants", true)]);
        assert_eq!(joined(&effective(Some(&p), &shop)), "exchange nasiya price_tags seasonal_discounts variants");
        let p = profile("clothing", &[("exchange", false)]);
        assert_eq!(joined(&effective(Some(&p), &shop)), "nasiya price_tags seasonal_discounts variants");
        // a grocery profile never gets them by default; an override can switch one on
        let p = profile("grocery", &[]);
        assert!(!effective(Some(&p), &shop).contains("variants"));
        let p = profile("grocery", &[("seasonal_discounts", true)]);
        assert!(effective(Some(&p), &shop).contains("seasonal_discounts"));
        // not built yet: never on, even when a profile says so
        let p = profile("clothing", &[("serials", true)]);
        assert!(!effective(Some(&p), &shop).contains("serials"));
        let p = profile("building", &[]);
        assert_eq!(joined(&effective(Some(&p), &shop)), "delivery nasiya reorder suppliers_debt weighed wholesale");
        assert_eq!(resolve_type(Some(&p), &shop), "building");
        let p = profile("building", &[("delivery", false), ("wholesale", false)]);
        assert_eq!(joined(&effective(Some(&p), &shop)), "nasiya reorder suppliers_debt weighed");
        // grocery may opt in; never configured never gets the opt-in modules, even with a cafe delivery switch
        let p = profile("grocery", &[("wholesale", true)]);
        assert!(effective(Some(&p), &shop).contains("wholesale"));
        let mut shop_with_switch = CafeFeatures::default();
        shop_with_switch.delivery = true;
        shop_with_switch.order_types = true;
        assert_eq!(joined(&effective(None, &shop_with_switch)), all);
        // in cafe mode the delivery override is ignored (the cafe switch decides)
        let mut cafe_no_delivery = CafeFeatures::preset("cafe");
        cafe_no_delivery.delivery = false;
        let p = profile("cafe", &[("delivery", true)]);
        assert!(!effective(Some(&p), &cafe_no_delivery).contains("delivery"));
        // profile says cafe but the kassa runs shop mode: grocery
        let p = profile("cafe", &[]);
        assert_eq!(resolve_type(Some(&p), &shop), "grocery");
        assert_eq!(joined(&effective(Some(&p), &shop)), all);
        // the cafe profile wins over a non-cafe module profile
        let p = profile("clothing", &[("weighed", true)]);
        assert_eq!(resolve_type(Some(&p), &cafe), "cafe");
        assert_eq!(joined(&effective(Some(&p), &cafe)), "delivery kitchen tables weighed");

        // the legacy draft keeps every built module on
        let d = BusinessModules::legacy_draft(&shop);
        assert_eq!(d.business_type, "grocery");
        assert_eq!(joined(&effective(Some(&d), &shop)), all);
        assert!(d.general_on("nasiya") && !d.general_on("variants") && !d.general_on("tables"));
        assert!(!d.modules.contains_key("wholesale") && !d.modules.contains_key("delivery"), "opt-in stays off");
    }

    #[test]
    fn profile_is_saved_queued_and_pulled_last_writer_wins() {
        let db = Database::open_in_memory().unwrap();
        assert!(BusinessModules::load(&db).is_none());
        assert_eq!(effective_now(&db).len(), 8);

        let p = profile("shop", &[("nasiya", false)]);
        p.save(&db).unwrap();
        let stored = BusinessModules::load(&db).unwrap();
        assert_eq!(stored.business_type, "grocery");
        assert!(!stored.updated_at.is_empty());
        assert!(!effective_now(&db).contains("nasiya"));
        let queued: Vec<_> =
            db.fetch_pending_outbox(500).unwrap().into_iter().filter(|e| e.event_type == "business_modules").collect();
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].payload["business_type"], "grocery");
        assert_eq!(queued[0].payload["modules"]["nasiya"], false);

        let remote = |payload: serde_json::Value| crate::db::remote::RemoteEvent {
            seq: 0,
            event_id: crate::db::new_id(),
            device_id: "other-kassa".into(),
            event_type: "business_modules".into(),
            entity_id: String::new(),
            payload,
            created_at: crate::db::now_iso(),
        };
        let newer = serde_json::json!({"business_type": "building", "modules": {"teleport": true}, "updated_at": "2100-01-01T00:00:00Z"});
        let out = db.apply_remote_event(&remote(newer), "me").unwrap();
        assert!(matches!(out, RemoteOutcome::Applied { .. }), "{out:?}");
        let now = BusinessModules::load(&db).unwrap();
        assert_eq!(now.business_type, "building");
        assert_eq!(now.modules.get("teleport"), Some(&true), "a newer kassa's module is kept");
        let stale = serde_json::json!({"business_type": "clothing", "updated_at": "2099-01-01T00:00:00Z"});
        assert_eq!(db.apply_remote_event(&remote(stale), "me").unwrap(), RemoteOutcome::Ignored);
        let bad = serde_json::json!({"business_type": "bar", "updated_at": "2101-01-01T00:00:00Z"});
        assert!(matches!(db.apply_remote_event(&remote(bad), "me").unwrap(), RemoteOutcome::Malformed(_)));
        assert_eq!(BusinessModules::load(&db).unwrap().business_type, "building");
        let pushed = db.fetch_pending_outbox(500).unwrap().into_iter().filter(|e| e.event_type == "business_modules").count();
        assert_eq!(pushed, 1, "a pulled profile is not pushed back");
    }
}
