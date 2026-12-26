//! Stop-list (module `stop_list`): a dish marked "TUGADI" (out) cannot be sold on the kassa tiles, the scanner path or
//! the waiter phone. Two sources:
//! - **manual**: the cashier / owner taps the dish in "Stop-list" mode on the kassa menu (row in `cafe_stop_list`,
//!   synced to every kassa of the shop as a `cafe_config` event of kind `stop`, last writer wins);
//! - **auto** ("xomashyo tugadi"): with the `recipes` module on, a stockless recipe dish whose ingredient stock can no
//!   longer cover ONE more portion is shown as stopped. Computed on read, never stored; the owner can switch it off
//!   (`CafeFeatures::stop_auto_off`).
//!
//! Daily reset: a manual stop is "for today" (Tashkent calendar day `stop_day`). Unless the owner keeps stops overnight
//! (`CafeFeatures::stop_keep_overnight`), a row from an earlier day no longer counts and is purged locally on the first
//! read of a new day (no sync needed: every kassa applies the same day rule).
//!
//! Inert for shops and with the module off: nothing is read, [`Database::cafe_stopped`] is empty.
use super::features::{CafeFeatures, KEY_CAFE_FEATURES};
use crate::db::{now_iso, Database, DbError, DbResult};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashMap;

/// Tile / phone label of a manual stop.
pub const LABEL_MANUAL: &str = "TUGADI";
/// Tile / phone label of an automatic (recipe) stop.
pub const LABEL_AUTO: &str = "xomashyo tugadi";

/// Idempotent: called from `cafe::schema::migrate` on every start. One row = one manually stopped product.
pub fn migrate_stop_list(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS cafe_stop_list (
            product_id TEXT PRIMARY KEY,
            stop_day TEXT NOT NULL,
            stopped_at TEXT NOT NULL,
            stopped_by TEXT NOT NULL DEFAULT ''
        );",
    )
}

/// Why a dish is stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    Manual,
    Auto,
}

impl StopReason {
    pub fn label(self) -> &'static str {
        match self {
            StopReason::Manual => LABEL_MANUAL,
            StopReason::Auto => LABEL_AUTO,
        }
    }

    /// Wire value for the waiter phone (`stop_reason`).
    pub fn wire(self) -> &'static str {
        match self {
            StopReason::Manual => "manual",
            StopReason::Auto => "auto",
        }
    }
}

/// The stop-list rules in force, derived from the stored features.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StopSettings {
    /// cafe / fast-food with the `stop_list` module on.
    pub enabled: bool,
    /// Auto stop from recipes (`recipes` on and the owner did not switch it off).
    pub auto_recipes: bool,
    /// Manual stops count only on the day they were made.
    pub daily_reset: bool,
    /// "Qoldiqsiz taomlar" rule (only stockless recipe dishes take their ingredients from stock).
    pub cafe_stockless: bool,
}

impl StopSettings {
    pub fn from_features(f: &CafeFeatures) -> Self {
        let cafe = matches!(f.business_type.as_str(), "fastfood" | "cafe");
        let enabled = cafe && f.stop_list;
        Self {
            enabled,
            auto_recipes: enabled && f.recipes && !f.stop_auto_off,
            daily_reset: !f.stop_keep_overnight,
            cafe_stockless: cafe && f.sell_without_stock,
        }
    }

    /// Reads the `cafe_features` settings row directly (usable inside a transaction). Missing / broken = off.
    pub(crate) fn load_tx(conn: &Connection) -> Self {
        conn.query_row("SELECT value FROM settings WHERE key = ?1", params![KEY_CAFE_FEATURES], |r| r.get::<_, String>(0))
            .optional()
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<CafeFeatures>(&raw).ok())
            .map(|f| Self::from_features(&f))
            .unwrap_or_default()
    }
}

/// Today's Tashkent calendar day (`YYYY-MM-DD`), the day of a manual stop.
pub fn today() -> String {
    super::orders::order_day_of(&now_iso())
}

fn valid_day(day: &str) -> bool {
    chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").is_ok()
}

/// Every stopped product of the shop on `today` (product id -> reason). A manual stop wins over an auto one.
/// Empty when the module is off. Pure read.
pub(crate) fn stopped_tx(conn: &Connection, s: &StopSettings, today: &str) -> DbResult<HashMap<String, StopReason>> {
    let mut out = HashMap::new();
    if !s.enabled {
        return Ok(out);
    }
    {
        let mut stmt = conn.prepare("SELECT product_id, stop_day FROM cafe_stop_list")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        for (pid, day) in rows {
            if !s.daily_reset || day == today {
                out.insert(pid, StopReason::Manual);
            }
        }
    }
    // Only a stockless recipe dish is made from its ingredients at checkout (`RecipeBook::deduct_tx`); a dish that
    // tracks its own stock is already "Tugagan" by its own stock. Same filters as the recipe book: active
    // ingredients, positive amounts, no self reference, weighed dishes never use a recipe, a stockless ingredient
    // has no stock to run out of.
    if s.auto_recipes && s.cafe_stockless {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT r.product_id
             FROM cafe_recipes r
             JOIN products i ON i.id = r.ingredient_id
             JOIN products d ON d.id = r.product_id
             WHERE i.is_active = 1 AND r.qty_base > 0 AND r.ingredient_id <> r.product_id
               AND d.is_weighed = 0 AND d.track_stock = 0
               AND i.track_stock <> 0
               AND i.stock_qty < r.qty_base",
        )?;
        let ids = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        for pid in ids {
            out.entry(pid).or_insert(StopReason::Auto);
        }
    }
    Ok(out)
}

/// Local settings key: the last day earlier-day stops were purged (never synced).
pub const KEY_STOP_PURGED_DAY: &str = "cafe_stop_purged_day";

/// Deletes manual stops of earlier days at most ONCE per `today` (the day is remembered in [`KEY_STOP_PURGED_DAY`]):
/// the stop-list is read on every menu refresh and phone poll, and a DELETE each time took the write lock for
/// nothing. The day filter of [`stopped_tx`] keeps reads correct in between.
fn purge_old_days(conn: &Connection, today: &str) -> DbResult<()> {
    let last: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", params![KEY_STOP_PURGED_DAY], |r| r.get(0))
        .optional()?;
    if last.as_deref() == Some(today) {
        return Ok(());
    }
    conn.execute("DELETE FROM cafe_stop_list WHERE stop_day <> ?1", params![today])?;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![KEY_STOP_PURGED_DAY, today],
    )?;
    Ok(())
}

/// `cafe_config` (`stop`) data of a product: its row, `None` = not stopped.
pub(crate) fn stop_data(conn: &Connection, product_id: &str) -> DbResult<Option<Value>> {
    let row = conn
        .query_row(
            "SELECT stop_day, stopped_at, stopped_by FROM cafe_stop_list WHERE product_id = ?1",
            params![product_id],
            |r| {
                Ok(json!({
                    "product_id": product_id,
                    "stop_day": r.get::<_, String>(0)?,
                    "stopped_at": r.get::<_, String>(1)?,
                    "stopped_by": r.get::<_, String>(2)?,
                }))
            },
        )
        .optional()?;
    Ok(row)
}

/// Pulled `cafe_config` (`stop`). `Ok(false)` = deferred (unknown product). `data = null` = not stopped any more.
pub(crate) fn apply_remote_stop(
    conn: &Connection,
    product_id: &str,
    data: Option<&serde_json::Map<String, Value>>,
) -> DbResult<bool> {
    let Some(d) = data else {
        conn.execute("DELETE FROM cafe_stop_list WHERE product_id = ?1", params![product_id])?;
        return Ok(true);
    };
    let day = d.get("stop_day").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if !valid_day(day) {
        return Err(DbError::Validation(format!("cafe_config: stop_day {day:?}")));
    }
    let stopped_at = d.get("stopped_at").and_then(Value::as_str).unwrap_or("");
    let stopped_by: String = d.get("stopped_by").and_then(Value::as_str).unwrap_or("").chars().take(80).collect();
    let exists: bool =
        conn.query_row("SELECT EXISTS(SELECT 1 FROM products WHERE id = ?1)", params![product_id], |r| r.get(0))?;
    if !exists {
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO cafe_stop_list (product_id, stop_day, stopped_at, stopped_by) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(product_id) DO UPDATE SET
            stop_day = excluded.stop_day, stopped_at = excluded.stopped_at, stopped_by = excluded.stopped_by",
        params![product_id, day, stopped_at, stopped_by],
    )?;
    Ok(true)
}

/// Result of a tap in "Stop-list" mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopToggle {
    /// The dish is now on the stop-list (manual).
    Stopped,
    /// The manual stop was lifted (the dish may still be auto-stopped).
    Resumed,
}

/// Message for a stopped dish someone tried to sell (kassa toast, phone 422).
pub fn blocked_message(name: &str, reason: StopReason) -> String {
    match reason {
        StopReason::Manual => format!("\"{name}\" tugadi (stop-list): sotib bo'lmaydi"),
        StopReason::Auto => format!("\"{name}\": xomashyo tugadi (texnik karta) — sotib bo'lmaydi"),
    }
}

impl Database {
    /// Stopped products right now (Tashkent day), see [`stopped_tx`]. Empty for shops / module off. With the daily
    /// reset on, rows of earlier days are purged locally once per day (so switching "keep overnight" on later never
    /// brings back old stops).
    pub fn cafe_stopped(&self) -> DbResult<HashMap<String, StopReason>> {
        self.cafe_stopped_on(&today())
    }

    /// [`Self::cafe_stopped`] for a given day (tests).
    pub fn cafe_stopped_on(&self, today: &str) -> DbResult<HashMap<String, StopReason>> {
        self.with_conn(|conn| {
            let s = StopSettings::load_tx(conn);
            if !s.enabled {
                return Ok(HashMap::new());
            }
            if s.daily_reset {
                purge_old_days(conn, today)?;
            }
            stopped_tx(conn, &s, today)
        })
    }

    /// Why `product_id` is stopped right now (`None` = sellable, module off or shop).
    pub fn cafe_stop_reason(&self, product_id: &str) -> DbResult<Option<StopReason>> {
        Ok(self.cafe_stopped()?.get(product_id).copied())
    }

    /// Puts a product on (`stopped`) or takes it off the manual stop-list for `today` and queues a `cafe_config`
    /// (`stop`) event in the same transaction. Unknown products are refused.
    pub fn cafe_stop_set_on(&self, product_id: &str, stopped: bool, actor: &str, today: &str) -> DbResult<()> {
        let product_id = product_id.trim();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let exists: bool =
                tx.query_row("SELECT EXISTS(SELECT 1 FROM products WHERE id = ?1)", params![product_id], |r| r.get(0))?;
            if !exists {
                return Err(DbError::NotFound(format!("Taom topilmadi: {product_id}")));
            }
            if stopped {
                let by: String = actor.trim().chars().take(80).collect();
                tx.execute(
                    "INSERT INTO cafe_stop_list (product_id, stop_day, stopped_at, stopped_by) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(product_id) DO UPDATE SET
                        stop_day = excluded.stop_day, stopped_at = excluded.stopped_at, stopped_by = excluded.stopped_by",
                    params![product_id, today, now_iso(), by],
                )?;
            } else {
                tx.execute("DELETE FROM cafe_stop_list WHERE product_id = ?1", params![product_id])?;
            }
            super::config_sync::enqueue_current_tx(&tx, super::config_sync::KIND_STOP, product_id)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// [`Self::cafe_stop_set_on`] for today.
    pub fn cafe_stop_set(&self, product_id: &str, stopped: bool, actor: &str) -> DbResult<()> {
        self.cafe_stop_set_on(product_id, stopped, actor, &today())
    }

    /// A tap in "Stop-list" mode: a dish manually stopped today is resumed, anything else is stopped.
    pub fn cafe_stop_toggle_on(&self, product_id: &str, actor: &str, today: &str) -> DbResult<StopToggle> {
        let manual_now = self.cafe_stopped_on(today)?.get(product_id.trim()) == Some(&StopReason::Manual);
        self.cafe_stop_set_on(product_id, !manual_now, actor, today)?;
        Ok(if manual_now { StopToggle::Resumed } else { StopToggle::Stopped })
    }

    /// [`Self::cafe_stop_toggle_on`] for today.
    pub fn cafe_stop_toggle(&self, product_id: &str, actor: &str) -> DbResult<StopToggle> {
        self.cafe_stop_toggle_on(product_id, actor, &today())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::config_sync::{self, KIND_STOP};
    use crate::cafe::recipes::RecipeLineInput;
    use crate::db::products::UpsertProductInput;
    use crate::db::remote::{RemoteEvent, RemoteOutcome};

    const DAY: &str = "2026-12-26";
    const NEXT_DAY: &str = "2026-12-27";

    fn product(db: &Database, name: &str, barcode: &str, stock: i64) -> String {
        db.upsert_product(UpsertProductInput {
            id: None,
            name: name.into(),
            barcode: barcode.into(),
            pack_barcode: None,
            category: "Taomlar".into(),
            pack_qty: 1,
            stock_qty: stock,
            min_stock_qty: 0,
            cost_price: 1_000,
            sale_price: 3_000,
            pack_sale_price: None,
            is_marked: false,
        })
        .expect("product")
        .id
    }

    fn features(db: &Database, edit: impl FnOnce(&mut CafeFeatures)) {
        let mut f = CafeFeatures::preset("cafe");
        f.stop_list = true;
        edit(&mut f);
        f.save(db).expect("features");
    }

    fn stop_events(db: &Database) -> Vec<Value> {
        db.fetch_pending_outbox(1000)
            .expect("outbox")
            .into_iter()
            .filter(|e| e.event_type == config_sync::EVENT_TYPE && e.payload["kind"] == KIND_STOP)
            .map(|e| e.payload)
            .collect()
    }

    fn apply(db: &Database, payload: &Value) -> RemoteOutcome {
        db.with_conn(|c| {
            let mut defer = Vec::new();
            config_sync::apply_remote(c, payload, &mut defer)
        })
        .expect("apply")
    }

    #[test]
    fn manual_stop_toggles_and_queues_its_state() {
        let db = Database::open_in_memory().expect("db");
        features(&db, |_| {});
        let lavash = product(&db, "Lavash", "4780000301001", 0);

        assert_eq!(db.cafe_stop_toggle_on(&lavash, "Ali", DAY).expect("stop"), StopToggle::Stopped);
        assert_eq!(db.cafe_stopped_on(DAY).expect("read").get(&lavash), Some(&StopReason::Manual));
        let ev = stop_events(&db).last().cloned().expect("stop event");
        assert_eq!(ev["key"], lavash.as_str());
        assert_eq!(ev["data"]["stop_day"], DAY);
        assert_eq!(ev["data"]["stopped_by"], "Ali");

        assert_eq!(db.cafe_stop_toggle_on(&lavash, "Ali", DAY).expect("resume"), StopToggle::Resumed);
        assert!(db.cafe_stopped_on(DAY).expect("read").is_empty());
        assert!(stop_events(&db).last().map_or(false, |e| e["data"].is_null()), "resume = data null");

        assert!(matches!(db.cafe_stop_set_on("nope", true, "Ali", DAY), Err(DbError::NotFound(_))));
    }

    #[test]
    fn module_off_or_shop_sees_no_stops() {
        let db = Database::open_in_memory().expect("db");
        let lavash = product(&db, "Lavash", "4780000301002", 0);
        features(&db, |_| {});
        db.cafe_stop_set_on(&lavash, true, "", DAY).expect("stop");
        features(&db, |f| f.stop_list = false);
        assert!(db.cafe_stopped_on(DAY).expect("read").is_empty());
        CafeFeatures::default().save(&db).expect("shop");
        assert!(db.cafe_stopped_on(DAY).expect("read").is_empty());
        // the row survived (module back on = stop back)
        features(&db, |_| {});
        assert_eq!(db.cafe_stopped_on(DAY).expect("read").len(), 1);
    }

    #[test]
    fn daily_reset_drops_yesterdays_stops_unless_kept_overnight() {
        let db = Database::open_in_memory().expect("db");
        features(&db, |f| f.stop_keep_overnight = true);
        let lavash = product(&db, "Lavash", "4780000301003", 0);
        db.cafe_stop_set_on(&lavash, true, "", DAY).expect("stop");
        assert_eq!(db.cafe_stopped_on(NEXT_DAY).expect("kept").get(&lavash), Some(&StopReason::Manual));

        features(&db, |f| f.stop_keep_overnight = false);
        assert_eq!(db.cafe_stopped_on(DAY).expect("same day").len(), 1);
        assert!(db.cafe_stopped_on(NEXT_DAY).expect("next day").is_empty(), "a stop is for today");
        // purged: switching "keep overnight" back on does not resurrect it
        features(&db, |f| f.stop_keep_overnight = true);
        assert!(db.cafe_stopped_on(NEXT_DAY).expect("after purge").is_empty());
        // a tap on the next day stops it again (not "resume")
        features(&db, |_| {});
        db.cafe_stop_set_on(&lavash, true, "", DAY).expect("stop again");
        assert_eq!(db.cafe_stop_toggle_on(&lavash, "", NEXT_DAY).expect("toggle"), StopToggle::Stopped);
        assert_eq!(db.cafe_stopped_on(NEXT_DAY).expect("read").get(&lavash), Some(&StopReason::Manual));
    }

    #[test]
    fn earlier_days_are_purged_once_per_day_not_on_every_read() {
        let db = Database::open_in_memory().expect("db");
        features(&db, |_| {});
        let lavash = product(&db, "Lavash", "4780000301013", 0);
        let rows = |db: &Database| -> i64 {
            db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM cafe_stop_list", [], |r| r.get(0))?)).expect("count")
        };
        assert!(db.cafe_stopped_on(DAY).expect("first read").is_empty());
        assert_eq!(db.get_setting(KEY_STOP_PURGED_DAY).expect("setting").as_deref(), Some(DAY));
        // a stale row arriving later the same day (e.g. pulled from another kassa) is not counted...
        db.cafe_stop_set_on(&lavash, true, "", "2026-12-25").expect("stale stop");
        assert!(db.cafe_stopped_on(DAY).expect("read").is_empty(), "the day filter still applies");
        // ...and not deleted again today: no write on every read
        assert_eq!(rows(&db), 1);
        // the first read of the next day purges it
        assert!(db.cafe_stopped_on(NEXT_DAY).expect("next day").is_empty());
        assert_eq!(rows(&db), 0);
        assert_eq!(db.get_setting(KEY_STOP_PURGED_DAY).expect("setting").as_deref(), Some(NEXT_DAY));
    }

    #[test]
    fn auto_stop_when_an_ingredient_cannot_cover_one_portion() {
        let db = Database::open_in_memory().expect("db");
        features(&db, |f| f.recipes = true);
        let meat = product(&db, "Go'sht", "4780000301010", 150);
        let bread = product(&db, "Non", "4780000301011", 5);
        let lavash = product(&db, "Lavash", "4780000301012", 0);
        db.set_track_stock(&lavash, false).expect("stockless dish");
        let lines = [
            RecipeLineInput { ingredient_id: meat.clone(), qty_base: 150 },
            RecipeLineInput { ingredient_id: bread.clone(), qty_base: 1 },
        ];
        db.cafe_set_recipe(&lavash, &lines).expect("recipe");

        // exactly one portion left: still sellable
        assert!(db.cafe_stopped_on(DAY).expect("read").is_empty());
        // 149 < 150: auto stop
        db.with_conn(|c| Ok(c.execute("UPDATE products SET stock_qty = 149 WHERE id = ?1", params![meat])?)).expect("stock");
        assert_eq!(db.cafe_stopped_on(DAY).expect("read").get(&lavash), Some(&StopReason::Auto));
        assert_eq!(StopReason::Auto.label(), "xomashyo tugadi");
        // a manual stop wins over the auto one
        db.cafe_stop_set_on(&lavash, true, "", DAY).expect("stop");
        assert_eq!(db.cafe_stopped_on(DAY).expect("read").get(&lavash), Some(&StopReason::Manual));
        db.cafe_stop_set_on(&lavash, false, "", DAY).expect("resume");
        assert_eq!(db.cafe_stopped_on(DAY).expect("read").get(&lavash), Some(&StopReason::Auto), "still short");

        // owner switched auto-stop off, or recipes off: not stopped
        features(&db, |f| {
            f.recipes = true;
            f.stop_auto_off = true;
        });
        assert!(db.cafe_stopped_on(DAY).expect("read").is_empty());
        features(&db, |f| f.recipes = false);
        assert!(db.cafe_stopped_on(DAY).expect("read").is_empty());

        // a dish tracking its own stock does not use its recipe: no auto stop
        features(&db, |f| f.recipes = true);
        assert_eq!(db.cafe_stopped_on(DAY).expect("read").len(), 1);
        db.cafe_set_recipe(&lavash, &[]).expect("clear recipe");
        db.set_track_stock(&lavash, true).expect("tracked");
        db.with_conn(|c| {
            Ok(c.execute(
                "INSERT INTO cafe_recipes (product_id, ingredient_id, qty_base) VALUES (?1, ?2, 150)",
                params![lavash, meat],
            )?)
        })
        .expect("raw recipe");
        assert!(db.cafe_stopped_on(DAY).expect("read").is_empty());
    }

    #[test]
    fn stop_list_syncs_between_kassas_last_writer_wins() {
        let a = Database::open_in_memory().expect("a");
        let b = Database::open_in_memory().expect("b");
        features(&a, |_| {});
        features(&b, |_| {});
        let lavash = product(&a, "Lavash", "4780000301020", 0);
        a.cafe_stop_set_on(&lavash, true, "Ali", DAY).expect("stop");
        // replay every pending event of A into B (products first, as pulled)
        for (i, e) in a.fetch_pending_outbox(1000).expect("outbox").into_iter().enumerate() {
            let ev = RemoteEvent {
                seq: i64::try_from(i).unwrap_or(0) + 1,
                event_id: e.id,
                device_id: "kassa-a".into(),
                event_type: e.event_type,
                entity_id: e.entity_id,
                payload: e.payload,
                created_at: e.created_at,
            };
            b.apply_remote_event(&ev, "kassa-b").expect("apply");
        }
        assert_eq!(b.cafe_stopped_on(DAY).expect("read").get(&lavash), Some(&StopReason::Manual));
        assert!(stop_events(&b).is_empty(), "applied stop is never queued again");

        let ev = |data: Value, ts: &str| json!({"kind": "stop", "key": lavash, "updated_at": ts, "data": data});
        let row = json!({"product_id": lavash, "stop_day": DAY, "stopped_at": "", "stopped_by": "Vali"});
        // an older resume is ignored
        assert_eq!(apply(&b, &ev(Value::Null, "2000-01-01T00:00:00Z")), RemoteOutcome::Ignored);
        assert_eq!(b.cafe_stopped_on(DAY).expect("read").len(), 1);
        // a newer resume wins
        assert!(matches!(apply(&b, &ev(Value::Null, "2099-01-01T00:00:00Z")), RemoteOutcome::Applied { .. }));
        assert!(b.cafe_stopped_on(DAY).expect("read").is_empty());
        // ...and the older stop arriving late does not bring it back
        assert_eq!(apply(&b, &ev(row.clone(), "2098-01-01T00:00:00Z")), RemoteOutcome::Ignored);
        assert!(b.cafe_stopped_on(DAY).expect("read").is_empty());
        // a local tap after it is stamped later than everything seen: it wins
        b.cafe_stop_set_on(&lavash, true, "", DAY).expect("local stop");
        assert_eq!(apply(&b, &ev(Value::Null, "2099-01-01T00:00:00Z")), RemoteOutcome::Ignored);
        assert_eq!(b.cafe_stopped_on(DAY).expect("read").len(), 1);

        // unknown product: deferred; bad day: malformed
        let unknown = json!({"kind": "stop", "key": "not-here", "updated_at": "2026-12-26T10:00:00Z",
            "data": {"product_id": "not-here", "stop_day": DAY}});
        assert_eq!(apply(&b, &unknown), RemoteOutcome::Deferred);
        let bad = json!({"kind": "stop", "key": lavash, "updated_at": "2100-01-01T00:00:00Z",
            "data": {"product_id": lavash, "stop_day": "bugun"}});
        let res = b.with_conn(|c| {
            let mut defer = Vec::new();
            config_sync::apply_remote(c, &bad, &mut defer)
        });
        assert!(matches!(res, Err(DbError::Validation(_))), "{res:?}");
    }

    #[test]
    fn blocked_messages_are_clear() {
        assert!(blocked_message("Lavash", StopReason::Manual).contains("tugadi"));
        assert!(blocked_message("Lavash", StopReason::Auto).contains("xomashyo tugadi"));
    }
}
