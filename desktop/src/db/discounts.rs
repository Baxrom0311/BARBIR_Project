//! Mavsumiy chegirma (module `seasonal_discounts`, docs/design/business-types.md): discount rules (name, percent,
//! date range, applies to every product / some categories / a product list). Checkout applies the BEST active rule
//! of each line automatically as a line discount (`SaleItemExtra::discount_uzs`), printed on the receipt.
//!
//! The owner manages the rules in Ombor > Chegirmalar; every change travels as `discount_rule_upsert` (payload =
//! [`DiscountRule`], last writer wins by `updated_at`). A deleted rule is `is_active = false`.
//!
//! The kassa screen shows the same discount before payment: a per-thread cache of the active rules
//! ([`reload_cache`], refreshed by the UI timer when the rules or the modules change) feeds `CartLine::line_total`.
use crate::db::remote::RemoteOutcome;
use crate::db::{enqueue_outbox, new_id, now_iso, Database, DbError, DbResult};
use chrono::NaiveDate;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};

pub const SCOPE_ALL: &str = "all";
pub const SCOPE_CATEGORY: &str = "category";
pub const SCOPE_PRODUCTS: &str = "products";
/// Biggest discount a rule may give (a typing slip must never sell for free).
pub const MAX_PERCENT: i64 = 90;
const MAX_PRODUCTS: usize = 500;
const MAX_CATEGORIES: usize = 50;

/// Bumped whenever a rule is stored here or pulled, so the screen cache reloads.
static VERSION: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscountRule {
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// 1..=90.
    pub percent: i64,
    /// `YYYY-MM-DD`, both days included (Tashkent calendar).
    pub starts_on: String,
    pub ends_on: String,
    /// `all`, `category` or `products`.
    #[serde(default = "default_scope")]
    pub scope: String,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub product_ids: Vec<String>,
    #[serde(default = "default_true")]
    pub is_active: bool,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

fn default_scope() -> String {
    SCOPE_ALL.to_string()
}

fn default_true() -> bool {
    true
}

fn parse_day(raw: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d").ok()
}

/// Today in Tashkent as `YYYY-MM-DD`.
pub fn today_tashkent() -> String {
    chrono::Utc::now().with_timezone(&crate::db::tashkent_offset()).date_naive().format("%Y-%m-%d").to_string()
}

/// The discount of one line in so'm (rounded down, never more than the line).
pub fn line_discount(gross: i64, percent: i64) -> i64 {
    if gross <= 0 || percent <= 0 {
        return 0;
    }
    let pct = i128::from(percent.min(MAX_PERCENT));
    let d = i128::from(gross) * pct / 100;
    i64::try_from(d).unwrap_or(0).clamp(0, gross)
}

impl DiscountRule {
    /// Normalised copy or an Uzbek message.
    pub fn validated(&self) -> Result<Self, String> {
        let mut r = self.clone();
        r.name = r.name.trim().to_string();
        if r.name.chars().count() < 2 || r.name.chars().count() > 80 {
            return Err("Chegirma nomi 2 dan 80 belgigacha bo'lsin".into());
        }
        if !(1..=MAX_PERCENT).contains(&r.percent) {
            return Err(format!("Chegirma foizi 1 dan {MAX_PERCENT} gacha bo'lsin"));
        }
        let (Some(from), Some(to)) = (parse_day(&r.starts_on), parse_day(&r.ends_on)) else {
            return Err("Sana YYYY-MM-DD ko'rinishida bo'lsin (masalan 2026-06-01)".into());
        };
        if from > to {
            return Err("Boshlanish sanasi tugash sanasidan keyin bo'lmasin".into());
        }
        r.starts_on = from.format("%Y-%m-%d").to_string();
        r.ends_on = to.format("%Y-%m-%d").to_string();
        r.scope = r.scope.trim().to_ascii_lowercase();
        r.categories = r.categories.iter().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect();
        r.product_ids = r.product_ids.iter().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect();
        r.categories.dedup();
        r.product_ids.dedup();
        match r.scope.as_str() {
            SCOPE_ALL => {}
            SCOPE_CATEGORY if r.categories.is_empty() => return Err("Kamida bitta kategoriya tanlang".into()),
            SCOPE_PRODUCTS if r.product_ids.is_empty() => return Err("Kamida bitta tovar tanlang".into()),
            SCOPE_CATEGORY | SCOPE_PRODUCTS => {}
            _ => return Err("Chegirma turi: hammasi, kategoriya yoki tovarlar".into()),
        }
        if r.categories.len() > MAX_CATEGORIES || r.product_ids.len() > MAX_PRODUCTS {
            return Err("Ro'yxat juda uzun".into());
        }
        Ok(r)
    }

    /// The rule is in force on `day` (`YYYY-MM-DD`).
    pub fn active_on(&self, day: &str) -> bool {
        self.is_active && self.starts_on.as_str() <= day && day <= self.ends_on.as_str()
    }

    /// The rule covers this product (scope only, not the date).
    pub fn covers(&self, product_id: &str, category: &str) -> bool {
        match self.scope.as_str() {
            SCOPE_ALL => true,
            SCOPE_CATEGORY => {
                let c = category.trim();
                !c.is_empty() && self.categories.iter().any(|x| x.eq_ignore_ascii_case(c))
            }
            SCOPE_PRODUCTS => self.product_ids.iter().any(|p| p == product_id),
            _ => false,
        }
    }

    /// `Yozgi chegirma · 20% · 01.06–31.08`.
    pub fn summary(&self) -> String {
        let dm = |d: &str| parse_day(d).map(|x| x.format("%d.%m.%Y").to_string()).unwrap_or_else(|| d.to_string());
        format!("{}% · {} – {}", self.percent, dm(&self.starts_on), dm(&self.ends_on))
    }

    /// `Hammasi`, `Kategoriya: Ko'ylaklar` or `3 ta tovar`.
    pub fn scope_label(&self) -> String {
        match self.scope.as_str() {
            SCOPE_CATEGORY => format!("Kategoriya: {}", self.categories.join(", ")),
            SCOPE_PRODUCTS => format!("{} ta tovar", self.product_ids.len()),
            _ => "Hamma tovarlar".to_string(),
        }
    }
}

/// The rule checkout applies to a line: the biggest percent among the rules in force that cover the product
/// (ties: the rule created first, by id, so every kassa picks the same one).
pub fn best_rule<'a>(rules: &'a [DiscountRule], product_id: &str, category: &str, day: &str) -> Option<&'a DiscountRule> {
    rules
        .iter()
        .filter(|r| r.active_on(day) && r.covers(product_id, category))
        .max_by(|a, b| a.percent.cmp(&b.percent).then_with(|| b.id.cmp(&a.id)))
}

fn from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<DiscountRule> {
    let cats: String = r.get(6)?;
    let prods: String = r.get(7)?;
    Ok(DiscountRule {
        id: r.get(0)?,
        name: r.get(1)?,
        percent: r.get(2)?,
        starts_on: r.get(3)?,
        ends_on: r.get(4)?,
        scope: r.get(5)?,
        categories: serde_json::from_str(&cats).unwrap_or_default(),
        product_ids: serde_json::from_str(&prods).unwrap_or_default(),
        is_active: r.get::<_, i64>(8)? != 0,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
    })
}

const COLS: &str = "id, name, percent, starts_on, ends_on, scope, categories, product_ids, is_active, created_at, updated_at";

/// Rules in force on `day`, read inside the sale transaction.
pub(crate) fn active_rules_conn(conn: &Connection, day: &str) -> DbResult<Vec<DiscountRule>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM discount_rules WHERE is_active = 1 AND starts_on <= ?1 AND ends_on >= ?1"
    ))?;
    let rows = stmt.query_map(params![day], from_row)?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn write_conn(conn: &Connection, r: &DiscountRule) -> DbResult<()> {
    conn.execute(
        "INSERT INTO discount_rules (id, name, percent, starts_on, ends_on, scope, categories, product_ids, is_active, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(id) DO UPDATE SET
            name = excluded.name, percent = excluded.percent, starts_on = excluded.starts_on, ends_on = excluded.ends_on,
            scope = excluded.scope, categories = excluded.categories, product_ids = excluded.product_ids,
            is_active = excluded.is_active, updated_at = excluded.updated_at",
        params![
            r.id,
            r.name,
            r.percent,
            r.starts_on,
            r.ends_on,
            r.scope,
            serde_json::to_string(&r.categories)?,
            serde_json::to_string(&r.product_ids)?,
            i64::from(r.is_active),
            r.created_at,
            r.updated_at
        ],
    )?;
    Ok(())
}

fn get_conn(conn: &Connection, id: &str) -> DbResult<Option<DiscountRule>> {
    use rusqlite::OptionalExtension;
    let r = conn.query_row(&format!("SELECT {COLS} FROM discount_rules WHERE id = ?1"), params![id], from_row).optional()?;
    Ok(r)
}

impl Database {
    /// Every active rule (newest first), for Ombor > Chegirmalar.
    pub fn list_discount_rules(&self) -> DbResult<Vec<DiscountRule>> {
        self.with_conn(|conn| {
            let mut stmt =
                conn.prepare(&format!("SELECT {COLS} FROM discount_rules WHERE is_active = 1 ORDER BY starts_on DESC, id DESC"))?;
            let rows = stmt.query_map([], from_row)?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Validates, stamps and stores a rule (new id when empty) and queues `discount_rule_upsert`.
    pub fn save_discount_rule(&self, rule: &DiscountRule) -> DbResult<DiscountRule> {
        let mut r = rule.validated().map_err(DbError::Validation)?;
        if r.id.trim().is_empty() {
            r.id = new_id();
        }
        let now = now_iso();
        r.updated_at = now.clone();
        if r.created_at.is_empty() {
            r.created_at = now;
        }
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            write_conn(&tx, &r)?;
            enqueue_outbox(&tx, "discount_rule_upsert", &r.id, &r)?;
            tx.commit()?;
            Ok(())
        })?;
        VERSION.fetch_add(1, Ordering::Relaxed);
        Ok(r)
    }

    /// Switches a rule off (kept for history; the other kassas get the change).
    pub fn delete_discount_rule(&self, id: &str) -> DbResult<()> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut r = get_conn(&tx, id)?.ok_or_else(|| DbError::NotFound("Chegirma topilmadi".into()))?;
            r.is_active = false;
            r.updated_at = now_iso();
            write_conn(&tx, &r)?;
            enqueue_outbox(&tx, "discount_rule_upsert", &r.id, &r)?;
            tx.commit()?;
            Ok(())
        })?;
        VERSION.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

/// Pulled `discount_rule_upsert`: validated like a local save; stored when newer than the local copy.
pub(crate) fn apply_remote(conn: &Connection, payload: &serde_json::Value) -> DbResult<RemoteOutcome> {
    let r: DiscountRule = serde_json::from_value(payload.clone())
        .map_err(|e| DbError::Validation(format!("discount_rule_upsert: {e}")))?;
    // An inactive (deleted) rule may carry anything else: only its id matters then.
    let r = if r.is_active {
        r.validated().map_err(|e| DbError::Validation(format!("discount_rule_upsert: {e}")))?
    } else {
        r
    };
    if r.id.trim().is_empty() {
        return Err(DbError::Validation("discount_rule_upsert: id kerak".into()));
    }
    if let Some(local) = get_conn(conn, &r.id)? {
        if !crate::cafe::features::remote_features_newer(&r.updated_at, &local.updated_at) {
            return Ok(RemoteOutcome::Ignored);
        }
    }
    write_conn(conn, &r)?;
    VERSION.fetch_add(1, Ordering::Relaxed);
    Ok(RemoteOutcome::Applied { catalog_changed: true, warnings: Vec::new() })
}

#[derive(Default)]
struct Cache {
    /// (rules version, modules version, cafe version) the cache was loaded at.
    loaded: Option<(u64, u64, u64)>,
    rules: Vec<DiscountRule>,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// Loads the active rules into this thread's cache (empty when the module is off). Called by the UI thread.
pub fn reload_cache(db: &Database) {
    let on = crate::modules::effective_now(db).contains("seasonal_discounts");
    let rules = if on { db.list_discount_rules().unwrap_or_default() } else { Vec::new() };
    let stamp = (
        VERSION.load(Ordering::Relaxed),
        crate::modules::BusinessModules::version(),
        crate::cafe::CafeFeatures::version(),
    );
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        c.rules = rules;
        c.loaded = Some(stamp);
    });
}

/// Reloads the cache when a rule or the modules changed since the last load (UI timer).
pub fn refresh_cache_if_stale(db: &Database) -> bool {
    let stamp = (
        VERSION.load(Ordering::Relaxed),
        crate::modules::BusinessModules::version(),
        crate::cafe::CafeFeatures::version(),
    );
    if CACHE.with(|c| c.borrow().loaded) == Some(stamp) {
        return false;
    }
    reload_cache(db);
    true
}

/// `(percent, rule name)` of the rule checkout will apply to this product today (screen preview).
pub fn cached_rule_for(product_id: &str, category: &str) -> Option<(i64, String)> {
    CACHE.with(|c| {
        let c = c.borrow();
        if c.rules.is_empty() {
            return None;
        }
        let day = today_tashkent();
        best_rule(&c.rules, product_id, category, &day).map(|r| (r.percent, r.name.clone()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: &str, pct: i64, from: &str, to: &str, scope: &str) -> DiscountRule {
        DiscountRule {
            id: id.into(),
            name: format!("Chegirma {id}"),
            percent: pct,
            starts_on: from.into(),
            ends_on: to.into(),
            scope: scope.into(),
            categories: vec!["Ko'ylaklar".into()],
            product_ids: vec!["p1".into()],
            is_active: true,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn line_discount_rounds_down_and_is_capped() {
        assert_eq!(line_discount(120_000, 20), 24_000);
        assert_eq!(line_discount(9_999, 15), 1_499);
        assert_eq!(line_discount(0, 20), 0);
        assert_eq!(line_discount(100, 0), 0);
        assert_eq!(line_discount(1_000, 100), 900, "capped at 90%");
    }

    #[test]
    fn validation_rules() {
        assert!(rule("a", 20, "2026-06-01", "2026-08-31", "all").validated().is_ok());
        assert!(rule("a", 0, "2026-06-01", "2026-08-31", "all").validated().is_err());
        assert!(rule("a", 91, "2026-06-01", "2026-08-31", "all").validated().is_err());
        assert!(rule("a", 10, "2026-09-01", "2026-08-31", "all").validated().is_err());
        assert!(rule("a", 10, "01.06.2026", "2026-08-31", "all").validated().is_err());
        assert!(rule("a", 10, "2026-06-01", "2026-08-31", "season").validated().is_err());
        let mut r = rule("a", 10, "2026-6-1", "2026-08-31", "category");
        r.categories = vec!["  ".into()];
        assert!(r.validated().is_err(), "a category rule needs a category");
        let ok = rule("a", 10, "2026-6-1", "2026-08-31", "products").validated().unwrap();
        assert_eq!(ok.starts_on, "2026-06-01");
    }

    #[test]
    fn best_rule_selection_by_scope_date_and_percent() {
        let rules = vec![
            rule("r1", 10, "2026-06-01", "2026-08-31", "all"),
            rule("r2", 30, "2026-06-01", "2026-06-30", "category"),
            rule("r3", 20, "2026-07-01", "2026-07-31", "products"),
        ];
        // June: the category rule beats the all rule for a shirt, a hat only gets the all rule
        assert_eq!(best_rule(&rules, "p9", "ko'ylaklar", "2026-06-15").map(|r| r.id.as_str()), Some("r2"));
        assert_eq!(best_rule(&rules, "p9", "Shapka", "2026-06-15").map(|r| r.id.as_str()), Some("r1"));
        // July: the product list rule for p1, the all rule for others
        assert_eq!(best_rule(&rules, "p1", "Shapka", "2026-07-10").map(|r| r.id.as_str()), Some("r3"));
        assert_eq!(best_rule(&rules, "p2", "Shapka", "2026-07-10").map(|r| r.id.as_str()), Some("r1"));
        // both edge days are included; after the season nothing applies
        assert_eq!(best_rule(&rules, "p2", "", "2026-08-31").map(|r| r.id.as_str()), Some("r1"));
        assert!(best_rule(&rules, "p2", "", "2026-09-01").is_none());
        // a switched-off rule never applies
        let mut off = rules.clone();
        off[0].is_active = false;
        assert!(best_rule(&off, "p2", "", "2026-08-01").is_none());
        // ties: the same rule on every kassa (smallest id)
        let tie = vec![rule("b", 15, "2026-01-01", "2026-12-31", "all"), rule("a", 15, "2026-01-01", "2026-12-31", "all")];
        assert_eq!(best_rule(&tie, "x", "", "2026-05-05").map(|r| r.id.as_str()), Some("a"));
    }
}
