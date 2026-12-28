//! Texnik karta (retsept): a dish (`product_id`) is made of ingredients (other products, `qty_base` per portion in
//! the ingredient's base unit: grams for kg, ml for litr, mm for metr, pieces for dona).
//!
//! What it does, all inside the sale / refund transaction and only when the `recipes` module is on:
//! - a sold portion deducts its ingredients from stock (never blocks the sale: a short ingredient goes down to 0 and a
//!   warning is logged) and queues one `stock_adjust` event per ingredient (reason [`REASON_RECIPE`]) with the
//!   delta that was really applied, so other kassas and the server end up with the same stock;
//! - the dish's sale line snapshots `unit_cost` = portion cost at the current cost prices (see [`portion_cost`]), so
//!   line profit and net profit are right;
//! - a refund gives back exactly what its sale deducted (local `cafe_recipe_usage` rows) with reverse
//!   `stock_adjust` events.
//!
//! Inert for shops and with the module off: no recipe rows are read, nothing changes. Editing a recipe queues a
//! `cafe_config` (`recipe`) event ([`super::config_sync`]) so every kassa of the shop holds the same recipes; the stock
//! effects of a sale still travel only as `stock_adjust` events.
//!
//! Weighed dishes (sold by kg/litr) never use a recipe: a portion is one sale unit, which a gram amount is not.
use crate::db::sales::SaleItemRecord;
use crate::db::{enqueue_outbox_as, new_id, Database, DbError, DbResult};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

/// `reason` of the `stock_adjust` events written for recipe deductions and their refunds (sign = direction).
pub const REASON_RECIPE: &str = "retsept";
/// Most ingredients one dish may have.
pub const MAX_INGREDIENTS: usize = 40;
/// Most pieces of a dona ingredient per portion.
pub const MAX_DONA_PER_PORTION: i64 = 10_000;

/// Tables of this module (called from `cafe::schema::migrate`). Idempotent.
pub fn migrate_recipes(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS cafe_recipes (
            product_id TEXT NOT NULL REFERENCES products(id),
            ingredient_id TEXT NOT NULL REFERENCES products(id),
            qty_base INTEGER NOT NULL,
            PRIMARY KEY (product_id, ingredient_id)
        );
        CREATE INDEX IF NOT EXISTS idx_cafe_recipes_ingredient ON cafe_recipes(ingredient_id);

        -- What a sale really deducted per ingredient (after the clamp at 0): a refund gives back exactly this.
        CREATE TABLE IF NOT EXISTS cafe_recipe_usage (
            sale_id TEXT NOT NULL,
            ingredient_id TEXT NOT NULL,
            qty_base INTEGER NOT NULL,
            PRIMARY KEY (sale_id, ingredient_id)
        );",
    )
}

/// One ingredient of a dish, with what the editor needs to show it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecipeIngredient {
    pub ingredient_id: String,
    pub name: String,
    /// `kg` / `litr` / `metr` / `dona`.
    pub unit: String,
    pub is_weighed: bool,
    /// Per portion, in the ingredient's base unit (g / ml / mm / dona). 0 for a search candidate.
    pub qty_base: i64,
    /// Per kg / litr / metr for measured goods, per piece otherwise.
    pub cost_price: i64,
    pub stock_qty: i64,
}

/// One line given to [`Database::cafe_set_recipe`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecipeLineInput {
    pub ingredient_id: String,
    pub qty_base: i64,
}

// ------------------------------------------------------------------ cost math

/// Cost of `qty_base` of one ingredient in THOUSANDTHS of a so'm (exact, no rounding):
/// measured goods: price per kg/litr/metr x grams/ml/mm (= so'm x 1000); dona: price x pieces x 1000.
fn cost_milli(cost_price: i64, qty_base: i64, is_weighed: bool) -> i128 {
    let c = i128::from(cost_price.max(0)) * i128::from(qty_base.max(0));
    if is_weighed {
        c
    } else {
        c * 1000
    }
}

fn round_milli(milli: i128) -> i64 {
    // Costs are never negative here, so half-up = half away from zero (same as crate::weight::weighed_amount).
    i64::try_from((milli.max(0) + 500) / 1000).unwrap_or(i64::MAX)
}

/// Cost of one ingredient line, rounded to the so'm (editor display). Same rule as [`portion_cost`].
pub fn ingredient_cost(cost_price: i64, qty_base: i64, is_weighed: bool) -> i64 {
    round_milli(cost_milli(cost_price, qty_base, is_weighed))
}

/// Cost of ONE portion from `(cost_price, qty_base, is_weighed)` lines.
///
/// Rounding: every line is summed exactly in thousandths of a so'm and the portion total is rounded ONCE, half up, to
/// a whole so'm. Example: 150 g of meat at 90 000 so'm/kg = 13 500 000 milli + 1 lavash at 2 000 = 2 000 000 milli
/// -> 15 500 so'm. 7 g of salt at 3 000 so'm/kg = 21 000 milli = 21 so'm. A sold line then costs
/// `portion_cost x portions` (the dish is a dona line), so a refund (which copies the line) reverses it exactly.
pub fn portion_cost<I: IntoIterator<Item = (i64, i64, bool)>>(lines: I) -> i64 {
    round_milli(lines.into_iter().map(|(c, q, w)| cost_milli(c, q, w)).sum())
}

/// Unit label of a per-portion quantity: `g`, `ml`, `mm` or `dona`.
pub fn qty_unit_label(unit: &str) -> &'static str {
    match crate::weight::normalize_unit(unit) {
        "kg" => "g",
        "litr" => "ml",
        "metr" => "mm",
        _ => "dona",
    }
}

/// Parses a per-portion quantity typed in the editor (whole g / ml / mm / dona, spaces allowed). `None` = invalid.
pub fn parse_qty_base(text: &str) -> Option<i64> {
    let digits: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    digits.parse::<i64>().ok()
}

/// Service charge given back when `refunded_items` so'm of a cafe receipt's `items_total` so'm are refunded:
/// `round_half_up(charge x refunded / total)`, clamped to `0..=charge`. Refunds are whole-receipt today
/// (refund.rs refunds `sales.total_uzs`, which already contains the charge), so the share is always the whole charge;
/// this is the rule for any partial refund that comes later.
pub fn service_charge_refund_share(charge: i64, items_total: i64, refunded_items: i64) -> i64 {
    if charge <= 0 || items_total <= 0 || refunded_items <= 0 {
        return 0;
    }
    if refunded_items >= items_total {
        return charge;
    }
    let v = (i128::from(charge) * i128::from(refunded_items) * 2 + i128::from(items_total)) / (2 * i128::from(items_total));
    i64::try_from(v).unwrap_or(charge).clamp(0, charge)
}

// ------------------------------------------------------------------ sale / refund hooks

/// True when the stored features are a cafe / fast-food with the `recipes` module on. Reads the settings row
/// directly (we are inside a transaction holding the connection).
fn recipes_enabled(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        params![super::features::KEY_CAFE_FEATURES],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|raw| serde_json::from_str::<super::CafeFeatures>(&raw).ok())
    .map_or(false, |f| f.is_cafe() && f.recipes)
}

#[derive(Debug, Clone)]
struct BookLine {
    ingredient_id: String,
    barcode: String,
    qty_base: i64,
    cost_price: i64,
    is_weighed: bool,
    track_stock: bool,
}

/// The recipes in force for one checkout (empty for shops / module off).
#[derive(Debug, Default)]
pub(crate) struct RecipeBook {
    dishes: HashMap<String, Vec<BookLine>>,
    /// The checkout's stock rule ([`super::menu::cafe_stockless_enabled`]), read once by the caller.
    cafe_stockless: bool,
}

impl RecipeBook {
    /// Never fails: a read error is logged and the sale goes on without recipes. `cafe_stockless` = the
    /// checkout's pre-loaded [`super::menu::cafe_stockless_enabled`].
    pub(crate) fn load_tx(conn: &Connection, cafe_stockless: bool) -> Self {
        if !recipes_enabled(conn) {
            return Self::default();
        }
        match Self::load_all(conn).map(|book| Self { cafe_stockless, ..book }) {
            Ok(book) => book,
            Err(err) => {
                tracing::warn!(error = %err, "texnik kartalarni o'qib bo'lmadi: sotuv retseptsiz o'tadi");
                Self::default()
            }
        }
    }

    fn load_all(conn: &Connection) -> DbResult<Self> {
        let mut stmt = conn.prepare(
            "SELECT r.product_id, r.ingredient_id, r.qty_base, p.barcode, p.cost_price, p.is_weighed, p.track_stock
             FROM cafe_recipes r JOIN products p ON p.id = r.ingredient_id
             WHERE p.is_active = 1 AND r.qty_base > 0 AND r.ingredient_id <> r.product_id",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    BookLine {
                        ingredient_id: r.get(1)?,
                        qty_base: r.get(2)?,
                        barcode: r.get(3)?,
                        cost_price: r.get(4)?,
                        is_weighed: r.get::<_, i64>(5)? != 0,
                        track_stock: r.get::<_, i64>(6)? != 0,
                    },
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut dishes: HashMap<String, Vec<BookLine>> = HashMap::new();
        for (dish, line) in rows {
            dishes.entry(dish).or_default().push(line);
        }
        Ok(Self { dishes, cafe_stockless: false })
    }

    /// Portion cost of a recipe dish (the sale line's `unit_cost`); `None` = not a recipe dish (keep the product's
    /// own `cost_price`). Weighed dishes never use a recipe.
    pub(crate) fn unit_cost(&self, product_id: &str, dish_is_weighed: bool) -> Option<i64> {
        if dish_is_weighed {
            return None;
        }
        let lines = self.dishes.get(product_id)?;
        Some(portion_cost(lines.iter().map(|l| (l.cost_price, l.qty_base, l.is_weighed))))
    }

    /// Deducts the ingredients of every recipe dish in `items` (portions = `base_qty` of the dona line). Never fails
    /// the sale: a short ingredient is clamped at 0 (warning logged); a database error rolls back only this step.
    /// `stock_moved[i]` = the checkout already moved the dish's OWN stock for `items[i]`: such a (stock-tracked)
    /// dish is not made from its recipe, so its ingredients are not deducted (no double stock loss). A missing entry
    /// counts as "moved" (nothing deducted).
    pub(crate) fn deduct_tx(
        &self,
        conn: &Connection,
        sale_id: &str,
        items: &[SaleItemRecord],
        stock_moved: &[bool],
        actor: &str,
        now: &str,
    ) {
        if self.dishes.is_empty() {
            return;
        }
        guarded(conn, "sotuv", || self.deduct_inner(conn, sale_id, items, stock_moved, actor, now));
    }

    fn deduct_inner(
        &self,
        conn: &Connection,
        sale_id: &str,
        items: &[SaleItemRecord],
        stock_moved: &[bool],
        actor: &str,
        now: &str,
    ) -> DbResult<()> {
        // Total need per ingredient over the whole receipt (one stock change and one event per ingredient).
        let mut demand: BTreeMap<&str, (&BookLine, i64)> = BTreeMap::new();
        for (i, si) in items.iter().enumerate() {
            if si.is_weighed || si.base_qty <= 0 {
                continue;
            }
            if stock_moved.get(i).copied().unwrap_or(true) {
                continue;
            }
            let Some(lines) = self.dishes.get(&si.product_id) else { continue };
            for line in lines {
                // A stockless ingredient (a stockless dish under the same rule as checkout) has no stock to move.
                if self.cafe_stockless && !line.track_stock {
                    continue;
                }
                let entry = demand.entry(line.ingredient_id.as_str()).or_insert((line, 0));
                entry.1 = entry.1.saturating_add(line.qty_base.saturating_mul(si.base_qty));
            }
        }
        for (ingredient_id, (line, need)) in demand {
            if need <= 0 {
                continue;
            }
            let stock: Option<i64> = conn
                .query_row("SELECT stock_qty FROM products WHERE id = ?1", params![ingredient_id], |r| r.get(0))
                .optional()?;
            let Some(stock) = stock else { continue };
            let take = need.min(stock.max(0));
            if take < need {
                tracing::warn!(
                    ingredient_id,
                    need,
                    stock,
                    sale_id,
                    "texnik karta: xomashyo yetmadi, qoldiq 0 gacha tushirildi (sotuv to'xtatilmadi)"
                );
            }
            if take <= 0 {
                continue;
            }
            conn.execute(
                "UPDATE products SET stock_qty = stock_qty - ?1 WHERE id = ?2",
                params![take, ingredient_id],
            )?;
            conn.execute(
                "INSERT INTO cafe_recipe_usage (sale_id, ingredient_id, qty_base) VALUES (?1, ?2, ?3)
                 ON CONFLICT(sale_id, ingredient_id) DO UPDATE SET qty_base = qty_base + excluded.qty_base",
                params![sale_id, ingredient_id, take],
            )?;
            enqueue_adjust(conn, ingredient_id, &line.barcode, -take, actor, now, sale_id)?;
        }
        Ok(())
    }
}

/// Refund of a whole receipt: gives back what its sale deducted (`cafe_recipe_usage`), with reverse `stock_adjust`
/// events. Runs whatever the module state is (rows exist only if something was deducted). Never fails the refund.
pub(crate) fn refund_tx(conn: &Connection, original_sale_id: &str, refund_id: &str, actor: &str, now: &str) {
    guarded(conn, "vozvrat", || {
        let rows: Vec<(String, i64, String)> = {
            let mut stmt = conn.prepare(
                "SELECT u.ingredient_id, u.qty_base, COALESCE(p.barcode, '')
                 FROM cafe_recipe_usage u LEFT JOIN products p ON p.id = u.ingredient_id
                 WHERE u.sale_id = ?1 AND u.qty_base > 0
                 ORDER BY u.ingredient_id",
            )?;
            let rows = stmt
                .query_map(params![original_sale_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        for (ingredient_id, qty, barcode) in rows {
            conn.execute(
                "UPDATE products SET stock_qty = stock_qty + ?1 WHERE id = ?2",
                params![qty, ingredient_id],
            )?;
            enqueue_adjust(conn, &ingredient_id, &barcode, qty, actor, now, refund_id)?;
        }
        Ok(())
    });
}

/// Runs `f` inside a SAVEPOINT of the surrounding transaction: on error only this step is undone and logged.
fn guarded<F: FnOnce() -> DbResult<()>>(conn: &Connection, what: &str, f: F) {
    if let Err(err) = conn.execute_batch("SAVEPOINT cafe_recipe") {
        tracing::warn!(error = %err, what, "texnik karta: savepoint ochilmadi, xomashyo harakati o'tkazib yuborildi");
        return;
    }
    match f() {
        Ok(()) => {
            if let Err(err) = conn.execute_batch("RELEASE cafe_recipe") {
                tracing::warn!(error = %err, what, "texnik karta: savepoint yopilmadi");
            }
        }
        Err(err) => {
            tracing::warn!(error = %err, what, "texnik karta: xomashyo harakati bekor qilindi (sotuv/vozvrat davom etadi)");
            if let Err(err) = conn.execute_batch("ROLLBACK TO cafe_recipe; RELEASE cafe_recipe") {
                tracing::warn!(error = %err, what, "texnik karta: savepoint qaytarilmadi");
            }
        }
    }
}

/// Same wire shape as the `stock_adjust` of `db::products` (+ `sale_id` for traceability, ignored by readers).
fn enqueue_adjust(
    conn: &Connection,
    product_id: &str,
    barcode: &str,
    delta: i64,
    actor: &str,
    now: &str,
    sale_id: &str,
) -> DbResult<()> {
    if delta == 0 {
        return Ok(()); // the server rejects a zero delta
    }
    let id = new_id();
    let payload = serde_json::json!({
        "id": id,
        "product_id": product_id,
        "barcode": barcode,
        "delta_base": delta,
        "reason": REASON_RECIPE,
        "created_by": actor,
        "created_at": now,
        "sale_id": sale_id,
    });
    enqueue_outbox_as(conn, &id, "stock_adjust", product_id, &payload)?;
    Ok(())
}

// ------------------------------------------------------------------ editor API

fn map_ingredient(r: &rusqlite::Row<'_>) -> rusqlite::Result<RecipeIngredient> {
    let is_weighed = r.get::<_, i64>(3)? != 0;
    let unit_raw: String = r.get(2)?;
    Ok(RecipeIngredient {
        ingredient_id: r.get(0)?,
        name: r.get(1)?,
        unit: crate::weight::unit_of(is_weighed, &unit_raw).to_string(),
        is_weighed,
        qty_base: r.get(4)?,
        cost_price: r.get(5)?,
        stock_qty: r.get(6)?,
    })
}

impl Database {
    /// Ingredients of a dish (active products only), by name. Empty = no recipe.
    pub fn cafe_recipe(&self, product_id: &str) -> DbResult<Vec<RecipeIngredient>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT r.ingredient_id, p.name, p.unit, p.is_weighed, r.qty_base, p.cost_price, p.stock_qty
                 FROM cafe_recipes r JOIN products p ON p.id = r.ingredient_id
                 WHERE r.product_id = ?1 AND p.is_active = 1
                 ORDER BY p.name COLLATE NOCASE",
            )?;
            let rows = stmt.query_map(params![product_id], map_ingredient)?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Replaces the recipe of a dish (empty `lines` = no recipe) and queues a `cafe_config` (`recipe`) event.
    pub fn cafe_set_recipe(&self, product_id: &str, lines: &[RecipeLineInput]) -> DbResult<()> {
        if lines.len() > MAX_INGREDIENTS {
            return Err(DbError::Validation(format!("Texnik kartada ko'pi bilan {MAX_INGREDIENTS} ta xomashyo bo'ladi")));
        }
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let dish: Option<(String, bool)> = tx
                .query_row(
                    "SELECT name, is_weighed FROM products WHERE id = ?1 AND is_active = 1",
                    params![product_id],
                    |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0)),
                )
                .optional()?;
            let Some((_, dish_weighed)) = dish else {
                return Err(DbError::NotFound(format!("Taom topilmadi: {product_id}")));
            };
            if dish_weighed && !lines.is_empty() {
                return Err(DbError::Validation(
                    "Tarozida (kg / litr) sotiladigan taomga texnik karta qo'yib bo'lmaydi".into(),
                ));
            }
            let mut seen: HashSet<&str> = HashSet::new();
            for line in lines {
                let iid = line.ingredient_id.as_str();
                if iid == product_id {
                    return Err(DbError::Validation("Taom o'zining xomashyosi bo'la olmaydi".into()));
                }
                if !seen.insert(iid) {
                    return Err(DbError::Validation("Bir xomashyo ikki marta kiritilgan".into()));
                }
                let ing: Option<(String, bool, bool)> = tx
                    .query_row(
                        "SELECT name, is_weighed, track_stock FROM products WHERE id = ?1 AND is_active = 1",
                        params![iid],
                        |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, r.get::<_, i64>(2)? != 0)),
                    )
                    .optional()?;
                let Some((name, weighed, tracked)) = ing else {
                    return Err(DbError::NotFound(format!("Xomashyo topilmadi: {iid}")));
                };
                if !tracked {
                    return Err(DbError::Validation(format!(
                        "«{name}» qoldiqsiz taom: xomashyo bo'la olmaydi"
                    )));
                }
                let max = if weighed { crate::weight::MAX_WEIGHT_G } else { MAX_DONA_PER_PORTION };
                if line.qty_base <= 0 || line.qty_base > max {
                    return Err(DbError::Validation(format!("«{name}» miqdori noto'g'ri")));
                }
            }
            tx.execute("DELETE FROM cafe_recipes WHERE product_id = ?1", params![product_id])?;
            for line in lines {
                tx.execute(
                    "INSERT INTO cafe_recipes (product_id, ingredient_id, qty_base) VALUES (?1, ?2, ?3)",
                    params![product_id, line.ingredient_id, line.qty_base],
                )?;
            }
            super::config_sync::enqueue_current_tx(&tx, super::config_sync::KIND_RECIPE, product_id)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Portion cost of a dish at the current cost prices; `None` = no recipe.
    pub fn cafe_portion_cost(&self, product_id: &str) -> DbResult<Option<i64>> {
        let lines = self.cafe_recipe(product_id)?;
        if lines.is_empty() {
            return Ok(None);
        }
        Ok(Some(portion_cost(lines.iter().map(|l| (l.cost_price, l.qty_base, l.is_weighed)))))
    }

    /// Products that can be an ingredient of `dish_id`: active, stock-tracked, not the dish itself (qty_base 0).
    pub fn cafe_recipe_candidates(&self, query: &str, dish_id: &str, limit: i64) -> DbResult<Vec<RecipeIngredient>> {
        let stockless = self.stockless_product_ids()?;
        let found = self.search_products(query, crate::db::products::ProductFilter::All, None, limit.max(1) + 4)?;
        Ok(found
            .into_iter()
            .filter(|p| p.id != dish_id && !stockless.contains(&p.id))
            .take(usize::try_from(limit.max(1)).unwrap_or(8))
            .map(|p| RecipeIngredient {
                unit: crate::weight::unit_of(p.is_weighed, &p.unit).to_string(),
                ingredient_id: p.id,
                name: p.name,
                is_weighed: p.is_weighed,
                qty_base: 0,
                cost_price: p.cost_price,
                stock_qty: p.stock_qty,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::features::CafeFeatures;
    use crate::cafe::orders::CafeOrderMeta;
    use crate::db::products::{ProductExtras, UpsertProductInput};
    use crate::db::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod, SaleRecord};

    fn input(name: &str, barcode: &str, stock: i64, cost: i64, sale: i64) -> UpsertProductInput {
        UpsertProductInput {
            id: None,
            name: name.into(),
            barcode: barcode.into(),
            pack_barcode: None,
            category: "Taomlar".into(),
            pack_qty: 1,
            stock_qty: stock,
            min_stock_qty: 0,
            cost_price: cost,
            sale_price: sale,
            pack_sale_price: None,
            is_marked: false,
        }
    }

    fn product(db: &Database, name: &str, barcode: &str, unit: &str, stock: i64, cost: i64, sale: i64) -> String {
        db.upsert_product_with_unit(input(name, barcode, stock, cost, sale), ProductExtras::default(), unit)
            .expect("product")
            .id
    }

    /// A stockless dish (like the product form does once a recipe is saved).
    fn dish(db: &Database, name: &str, barcode: &str, cost: i64, sale: i64) -> String {
        let id = product(db, name, barcode, "dona", 0, cost, sale);
        db.set_track_stock(&id, false).expect("stockless");
        id
    }

    fn enable(db: &Database, recipes: bool) {
        let mut f = CafeFeatures::preset("cafe");
        f.recipes = recipes;
        f.save(db).expect("features");
    }

    fn sell(db: &Database, items: Vec<(&str, i64)>, cafe: Option<CafeOrderMeta>) -> SaleRecord {
        try_sell(db, items, cafe).expect("sale")
    }

    fn try_sell(db: &Database, items: Vec<(&str, i64)>, cafe: Option<CafeOrderMeta>) -> DbResult<SaleRecord> {
        let shift = db.ensure_open_shift("Ali", 0).expect("shift");
        db.complete_sale(CheckoutInput { price_list_id: String::new(),
            split: None,
            shift_id: shift.id,
            cashier_name: "Ali".into(),
            payment_method: PaymentMethod::Cash,
            customer_name: String::new(),
            customer_phone: String::new(),
            discount_uzs: 0,
            paid_uzs: 0,
            items: items
                .into_iter()
                .map(|(pid, qty)| CheckoutItemInput {
                    product_id: pid.into(),
                    sold_as_pack: false,
                    input_qty: qty,
                    marking_code: None, variant_id: None,
                })
                .collect(),
            cafe,
        })
    }

    fn stock(db: &Database, pid: &str) -> i64 {
        db.get_product_by_id(pid).expect("product").stock_qty
    }

    fn adjusts(db: &Database) -> Vec<serde_json::Value> {
        db.fetch_pending_outbox(1000)
            .expect("outbox")
            .into_iter()
            .filter(|e| e.event_type == "stock_adjust" && e.payload["reason"] == REASON_RECIPE)
            .map(|e| e.payload)
            .collect()
    }

    fn line(id: &str, qty: i64) -> RecipeLineInput {
        RecipeLineInput { ingredient_id: id.into(), qty_base: qty }
    }

    /// Lavash: 150 g meat (90 000 so'm/kg), 1 bread (2 000 so'm/dona), 30 ml sauce (40 000 so'm/litr).
    /// Portion = 13 500 + 2 000 + 1 200 = 16 700 so'm.
    fn lavash_setup(db: &Database) -> (String, String, String, String) {
        let meat = product(db, "Go'sht", "4780000100017", "kg", 10_000, 90_000, 120_000);
        let bread = product(db, "Lavash noni", "4780000100024", "dona", 50, 2_000, 3_000);
        let sauce = product(db, "Sous", "4780000100031", "litr", 2_000, 40_000, 60_000);
        let lavash = dish(db, "Lavash", "4780000100048", 5_000, 28_000);
        db.cafe_set_recipe(&lavash, &[line(&meat, 150), line(&bread, 1), line(&sauce, 30)]).expect("recipe");
        (lavash, meat, bread, sauce)
    }

    #[test]
    fn cost_math_kg_and_dona_ingredients() {
        // kg: price per kg x grams / 1000
        assert_eq!(ingredient_cost(90_000, 150, true), 13_500);
        // dona: price x pieces
        assert_eq!(ingredient_cost(2_000, 3, false), 6_000);
        // litr: per litre x ml / 1000
        assert_eq!(ingredient_cost(40_000, 30, true), 1_200);
        // one rounding for the whole portion: 7 g salt at 3 001 so'm/kg = 21.007 -> 21; 333 g at 1 500 = 499.5 -> 500
        assert_eq!(portion_cost([(3_001, 7, true)]), 21);
        assert_eq!(portion_cost([(1_500, 333, true)]), 500);
        // lines add up exactly before the one rounding: 1 + 0.5 = 1.5 -> 2; 0.5 + 0.5 = 1 (per-line rounding: 2)
        assert_eq!(portion_cost([(1_000, 1, true), (500, 1, true)]), 2);
        assert_eq!(portion_cost([(500, 1, true), (500, 1, true)]), 1);
        assert_eq!(portion_cost(std::iter::empty()), 0);
        assert_eq!(qty_unit_label("kg"), "g");
        assert_eq!(qty_unit_label("litr"), "ml");
        assert_eq!(qty_unit_label("dona"), "dona");
        assert_eq!(parse_qty_base(" 1 500 "), Some(1_500));
        assert_eq!(parse_qty_base("1,5"), None);
        assert_eq!(parse_qty_base(""), None);

        let db = Database::open_in_memory().unwrap();
        let (lavash, _, _, _) = lavash_setup(&db);
        assert_eq!(db.cafe_portion_cost(&lavash).unwrap(), Some(16_700));
        let rec = db.cafe_recipe(&lavash).unwrap();
        assert_eq!(rec.len(), 3);
        let meat = rec.iter().find(|r| r.name == "Go'sht").expect("meat");
        assert_eq!((meat.unit.as_str(), meat.qty_base, meat.is_weighed), ("kg", 150, true));
    }

    #[test]
    fn recipe_validation() {
        let db = Database::open_in_memory().unwrap();
        let (lavash, meat, _, _) = lavash_setup(&db);
        assert!(db.cafe_set_recipe(&lavash, &[line(&lavash, 1)]).is_err(), "a dish is not its own ingredient");
        assert!(db.cafe_set_recipe(&lavash, &[line(&meat, 1), line(&meat, 2)]).is_err(), "duplicate");
        assert!(db.cafe_set_recipe(&lavash, &[line(&meat, 0)]).is_err(), "zero qty");
        let other = dish(&db, "Hot-dog", "4780000100055", 0, 20_000);
        assert!(db.cafe_set_recipe(&lavash, &[line(&other, 1)]).is_err(), "a stockless dish is no ingredient");
        let kg_dish = product(&db, "Osh (kg)", "4780000100062", "kg", 0, 0, 80_000);
        assert!(db.cafe_set_recipe(&kg_dish, &[line(&meat, 100)]).is_err(), "weighed dish");
        assert_eq!(db.cafe_recipe(&lavash).unwrap().len(), 3, "a rejected save keeps the old recipe");
        // empty = remove the recipe
        db.cafe_set_recipe(&lavash, &[]).unwrap();
        assert_eq!(db.cafe_portion_cost(&lavash).unwrap(), None);
        // candidates: no dish itself, no stockless dish
        let c = db.cafe_recipe_candidates("", &lavash, 50).unwrap();
        assert!(c.iter().any(|i| i.ingredient_id == meat));
        assert!(!c.iter().any(|i| i.ingredient_id == lavash || i.ingredient_id == other));
    }

    #[test]
    fn sale_deducts_ingredients_sets_unit_cost_and_queues_stock_adjust() {
        let db = Database::open_in_memory().unwrap();
        enable(&db, true);
        let (lavash, meat, bread, sauce) = lavash_setup(&db);
        let sale = sell(&db, vec![(&lavash, 2)], None);

        assert_eq!(stock(&db, &meat), 10_000 - 300);
        assert_eq!(stock(&db, &bread), 48);
        assert_eq!(stock(&db, &sauce), 2_000 - 60);
        assert_eq!(stock(&db, &lavash), 0, "the dish itself is stockless");

        // profit: unit_cost = portion cost (not the product's own cost_price 5 000)
        let it = &sale.items[0];
        assert_eq!(it.unit_cost, 16_700);
        assert_eq!(it.line_total, 56_000);
        assert_eq!(it.line_profit, 56_000 - 33_400);
        assert_eq!(sale.total_cost_uzs, 33_400);
        assert_eq!(sale.net_profit_uzs, 56_000 - 33_400);
        let stored = db.get_sale_with_items(&sale.id).unwrap().expect("sale");
        assert_eq!(stored.items[0].unit_cost, 16_700);

        let adj = adjusts(&db);
        assert_eq!(adj.len(), 3, "one event per ingredient");
        let meat_adj = adj.iter().find(|a| a["product_id"] == meat.as_str()).expect("meat adjust");
        assert_eq!(meat_adj["delta_base"], -300);
        assert_eq!(meat_adj["created_by"], "Ali");
        assert_eq!(meat_adj["barcode"], "4780000100017");
        assert!(meat_adj["id"].as_str().is_some_and(|s| !s.is_empty()));
    }

    #[test]
    fn same_ingredient_in_two_dishes_is_one_event() {
        let db = Database::open_in_memory().unwrap();
        enable(&db, true);
        let (lavash, meat, _, _) = lavash_setup(&db);
        let burger = dish(&db, "Burger", "4780000100079", 0, 30_000);
        db.cafe_set_recipe(&burger, &[line(&meat, 100)]).unwrap();
        sell(&db, vec![(&lavash, 1), (&burger, 2)], None);
        assert_eq!(stock(&db, &meat), 10_000 - 150 - 200);
        let meat_adj: Vec<_> = adjusts(&db).into_iter().filter(|a| a["product_id"] == meat.as_str()).collect();
        assert_eq!(meat_adj.len(), 1);
        assert_eq!(meat_adj[0]["delta_base"], -350);
    }

    #[test]
    fn short_ingredient_clamps_at_zero_and_never_blocks_the_sale() {
        let db = Database::open_in_memory().unwrap();
        enable(&db, true);
        let (lavash, meat, bread, _) = lavash_setup(&db);
        // only 1 bread and 200 g meat left
        let edit = |id: &str, name: &str, barcode: &str, unit: &str, stock: i64, cost: i64, sale: i64| {
            let mut i = input(name, barcode, stock, cost, sale);
            i.id = Some(id.into());
            db.upsert_product_with_unit(i, ProductExtras::default(), unit).expect("edit");
        };
        edit(&bread, "Lavash noni", "4780000100024", "dona", 1, 2_000, 3_000);
        edit(&meat, "Go'sht", "4780000100017", "kg", 200, 90_000, 120_000);

        let sale = sell(&db, vec![(&lavash, 3)], None);
        assert_eq!(sale.total_uzs, 84_000, "the sale went through");
        assert_eq!(stock(&db, &bread), 0, "clamped at 0, never negative");
        assert_eq!(stock(&db, &meat), 0);
        let adj = adjusts(&db);
        let b = adj.iter().find(|a| a["product_id"] == bread.as_str()).expect("bread adjust");
        assert_eq!(b["delta_base"], -1, "the event carries what was really deducted");
        let m = adj.iter().find(|a| a["product_id"] == meat.as_str()).expect("meat adjust");
        assert_eq!(m["delta_base"], -200);

        // with nothing left at all: still sells, no zero-delta event
        let before = adjusts(&db).len();
        sell(&db, vec![(&lavash, 1)], None);
        let after: Vec<_> = adjusts(&db).into_iter().skip(before).collect();
        assert!(after.iter().all(|a| a["product_id"] != bread.as_str() && a["product_id"] != meat.as_str()));
        assert!(after.iter().all(|a| a["delta_base"] != 0));
    }

    #[test]
    fn module_off_or_shop_changes_nothing() {
        let db = Database::open_in_memory().unwrap();
        let (lavash, meat, _, _) = lavash_setup(&db);
        // shop (no features stored): `track_stock = 0` means nothing, the dish (0 in stock) needs stock
        assert!(matches!(try_sell(&db, vec![(&lavash, 1)], None), Err(DbError::Validation(_))));
        let mut i = input("Lavash", "4780000100048", 5, 5_000, 28_000);
        i.id = Some(lavash.clone());
        db.upsert_product_with_unit(i, ProductExtras::default(), "dona").expect("stock");
        // ... and with stock the recipe is ignored, the product's own cost is used
        let s = sell(&db, vec![(&lavash, 1)], None);
        assert_eq!(s.items[0].unit_cost, 5_000);
        assert_eq!(stock(&db, &meat), 10_000);
        assert_eq!(stock(&db, &lavash), 4, "the dish's own stock moved");
        // cafe with the module off: same
        enable(&db, false);
        let s = sell(&db, vec![(&lavash, 1)], None);
        assert_eq!(s.items[0].unit_cost, 5_000);
        assert_eq!(stock(&db, &meat), 10_000);
        assert!(adjusts(&db).is_empty());
    }

    #[test]
    fn stock_tracked_recipe_dish_loses_only_its_own_stock() {
        let db = Database::open_in_memory().unwrap();
        enable(&db, true);
        let (_, meat, bread, _) = lavash_setup(&db);
        // a dish bought ready (stock tracked, 4 in stock) that still has a texnik karta (e.g. from another kassa)
        let burger = product(&db, "Burger", "4780000100093", "dona", 4, 9_000, 30_000);
        db.cafe_set_recipe(&burger, &[line(&meat, 100), line(&bread, 1)]).unwrap();
        let sale = sell(&db, vec![(&burger, 2)], None);
        assert_eq!(stock(&db, &burger), 2, "own stock moved once");
        assert_eq!((stock(&db, &meat), stock(&db, &bread)), (10_000, 50), "no second deduction from the recipe");
        assert_eq!(sale.items[0].unit_cost, 9_000, "its own cost, not the recipe's");
        assert!(adjusts(&db).is_empty());
        db.refund_sale(&sale.id, "Ali").unwrap();
        assert_eq!((stock(&db, &burger), stock(&db, &meat), stock(&db, &bread)), (4, 10_000, 50));

        // a dish with a recipe cannot be switched to stock tracking
        let hotdog = dish(&db, "Hot-dog", "4780000100109", 0, 20_000);
        db.cafe_set_recipe(&hotdog, &[line(&bread, 1)]).unwrap();
        let err = db.set_track_stock(&hotdog, true).unwrap_err();
        assert!(matches!(err, DbError::Validation(_)), "{err:?}");
        assert!(!db.product_tracks_stock(&hotdog).unwrap(), "stays stockless");
        db.set_track_stock(&hotdog, false).expect("re-saving stockless is fine");
        db.cafe_set_recipe(&hotdog, &[]).unwrap();
        db.set_track_stock(&hotdog, true).expect("without a recipe it may track stock");
    }

    #[test]
    fn shop_sale_of_plain_goods_is_unaffected() {
        let db = Database::open_in_memory().unwrap();
        enable(&db, true);
        let (_, meat, bread, _) = lavash_setup(&db);
        let cola = product(&db, "Cola", "4780000100086", "dona", 10, 7_000, 10_000);
        let s = sell(&db, vec![(&cola, 2)], None);
        assert_eq!(s.items[0].unit_cost, 7_000);
        assert_eq!(s.net_profit_uzs, 6_000);
        assert_eq!(stock(&db, &cola), 8);
        assert_eq!((stock(&db, &meat), stock(&db, &bread)), (10_000, 50));
        assert!(adjusts(&db).is_empty());
        // an ingredient sold directly moves only its own stock
        sell(&db, vec![(&bread, 2)], None);
        assert_eq!(stock(&db, &bread), 48);
        assert!(adjusts(&db).is_empty());
    }

    #[test]
    fn refund_returns_ingredients_with_reverse_events() {
        let db = Database::open_in_memory().unwrap();
        enable(&db, true);
        let (lavash, meat, bread, sauce) = lavash_setup(&db);
        let sale = sell(&db, vec![(&lavash, 2)], None);
        // the recipe changes after the sale: the refund still gives back what the sale took
        db.cafe_set_recipe(&lavash, &[line(&meat, 500)]).unwrap();
        let refund = db.refund_sale(&sale.id, "Vali").expect("refund");
        assert_eq!((stock(&db, &meat), stock(&db, &bread), stock(&db, &sauce)), (10_000, 50, 2_000));
        assert_eq!(refund.net_profit_uzs, -sale.net_profit_uzs, "profit reversed with the snapshotted cost");
        assert_eq!(refund.total_cost_uzs, -33_400);

        let adj = adjusts(&db);
        let back: Vec<_> = adj.iter().filter(|a| a["sale_id"] == refund.id.as_str()).collect();
        assert_eq!(back.len(), 3);
        let m = back.iter().find(|a| a["product_id"] == meat.as_str()).expect("meat back");
        assert_eq!(m["delta_base"], 300);
        assert_eq!(m["created_by"], "Vali");
        // every recipe movement nets to zero per ingredient
        for id in [&meat, &bread, &sauce] {
            let sum: i64 = adj.iter().filter(|a| a["product_id"] == id.as_str()).filter_map(|a| a["delta_base"].as_i64()).sum();
            assert_eq!(sum, 0);
        }
    }

    #[test]
    fn refund_of_a_clamped_sale_gives_back_only_what_was_taken() {
        let db = Database::open_in_memory().unwrap();
        enable(&db, true);
        let (lavash, _, bread, _) = lavash_setup(&db);
        let mut i = input("Lavash noni", "4780000100024", 1, 2_000, 3_000);
        i.id = Some(bread.clone());
        db.upsert_product_with_unit(i, ProductExtras::default(), "dona").unwrap();
        let sale = sell(&db, vec![(&lavash, 3)], None);
        assert_eq!(stock(&db, &bread), 0);
        db.refund_sale(&sale.id, "Ali").unwrap();
        assert_eq!(stock(&db, &bread), 1, "no stock invented");
    }

    #[test]
    fn cafe_refund_returns_the_service_charge_share() {
        assert_eq!(service_charge_refund_share(4_500, 45_000, 45_000), 4_500, "whole receipt = whole charge");
        assert_eq!(service_charge_refund_share(4_500, 45_000, 15_000), 1_500);
        assert_eq!(service_charge_refund_share(1_000, 3, 1), 333);
        assert_eq!(service_charge_refund_share(1_000, 3, 2), 667);
        assert_eq!(service_charge_refund_share(0, 45_000, 45_000), 0);
        assert_eq!(service_charge_refund_share(4_500, 45_000, 90_000), 4_500, "never more than the charge");

        let db = Database::open_in_memory().unwrap();
        enable(&db, true);
        let (lavash, _, _, _) = lavash_setup(&db);
        let meta = CafeOrderMeta { order_type: "dine_in".into(), service_charge_uzs: 5_600, ..CafeOrderMeta::default() };
        let sale = sell(&db, vec![(&lavash, 2)], Some(meta));
        assert_eq!(sale.total_uzs, 56_000 + 5_600);
        assert_eq!(sale.net_profit_uzs, 56_000 + 5_600 - 33_400, "the charge is profit without cost");
        let shift = db.ensure_open_shift("Ali", 0).unwrap();
        let cash_before_refund = shift.expected_cash;

        let refund = db.refund_sale(&sale.id, "Ali").unwrap();
        let share = service_charge_refund_share(5_600, sale.subtotal_uzs, sale.subtotal_uzs);
        assert_eq!(share, 5_600);
        assert_eq!(refund.total_uzs, -(sale.subtotal_uzs - sale.discount_uzs + share), "the charge goes back too");
        assert_eq!(refund.cash_uzs, -61_600);
        assert_eq!(refund.net_profit_uzs, -sale.net_profit_uzs);
        let shift = db.ensure_open_shift("Ali", 0).unwrap();
        assert_eq!(shift.expected_cash, cash_before_refund - 61_600);
        assert_eq!(shift.net_profit, 0, "sale + refund = 0 profit, charge included");
    }
}
