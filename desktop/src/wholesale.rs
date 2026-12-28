//! Ulgurji narx ro'yxatlari (module `wholesale`, docs/design/business-types.md). Same rules as the server
//! (`backend/internal/models/pricelist.go`):
//!
//! - "Chakana" (retail) is the default and is no row: a product's `sale_price` (and `pack_sale_price` for packs).
//! - Named lists ("Ulgurji", "Usta" ...) live in `price_lists` and sync as `price_list_upsert`.
//! - A product's price in a list lives in `product_prices` and syncs as `product_price_upsert`: `price` NULL = the
//!   product's `sale_price`; `tiers` = "from `min_qty` BASE units (dona, or thousandths of kg / litr / metr) the price
//!   per base unit is `price`". The reserved list id [`RETAIL_LIST`] carries retail tiers only.
//! - A customer's list is `customers.price_list_id` and syncs as `customer_price_list`.
//! - Every row is last writer wins by `updated_at`.
//!
//! Price of a cart line ([`line_unit_price`]): the rule of the chosen list for that product, else the retail tiers;
//! the best tier reached by the product's TOTAL base quantity on the receipt wins, else the list price, else
//! `sale_price`. The checkout transaction resolves it again from the database ([`CheckoutPricing`]), so the screen
//! and the stored sale always agree; the sale keeps the list id and name (receipt line "Narx: Ulgurji").
//!
//! Inert unless the module is on (opt-in: grocery shops never see it): no rows are read, sales are unchanged.
use crate::db::remote::RemoteOutcome;
use crate::db::{enqueue_outbox, new_id, now_iso, Database, DbError, DbResult};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Reserved id of the default list (tiers only, never a `price_lists` row).
pub const RETAIL_LIST: &str = "chakana";
/// Shown name of the default list.
pub const RETAIL_NAME: &str = "Chakana";
pub const MAX_LIST_NAME: usize = 40;
pub const MAX_LISTS: usize = 20;
pub const MAX_TIERS: usize = 5;
pub const MAX_PRICE: i64 = 1_000_000_000_000;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PriceList {
    pub id: String,
    pub name: String,
    pub sort_order: i64,
    pub deleted: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceTier {
    /// From this many base units.
    pub min_qty: i64,
    /// Price per base unit (so'm).
    pub price: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProductPrice {
    pub product_id: String,
    pub price_list_id: String,
    pub price: Option<i64>,
    pub tiers: Vec<PriceTier>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomerPriceList {
    pub customer_id: String,
    pub customer_name: String,
    pub phone: String,
    /// "" = Chakana.
    pub price_list_id: String,
    pub updated_at: String,
}

/// One product's rule in one list (or the retail tiers).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PriceRule {
    pub price: Option<i64>,
    /// Ascending by `min_qty`.
    pub tiers: Vec<PriceTier>,
}

impl PriceRule {
    pub fn is_empty(&self) -> bool {
        self.price.is_none() && self.tiers.is_empty()
    }
}

/// Pure: per-base-unit price of `qty` base units and whether the rule changed it (a list price or a tier reached).
/// No rule / nothing reached = `sale_price`, `false`.
pub fn select(sale_price: i64, rule: Option<&PriceRule>, qty: i64) -> (i64, bool) {
    let Some(rule) = rule else { return (sale_price, false) };
    let mut price = rule.price;
    for t in &rule.tiers {
        if qty >= t.min_qty {
            price = Some(t.price);
        }
    }
    match price {
        Some(p) => (p, true),
        None => (sale_price, false),
    }
}

/// Pure: the unit price of one cart / sale line. `product_qty` = the product's total base units on the receipt
/// (tiers count the whole receipt). Pack lines: an overridden per-base price times the pack size, otherwise the
/// retail pack price (`pack_sale_price`, else `sale_price` x pack). Weighed lines are never packs (price per unit).
pub fn line_unit_price(
    sale_price: i64,
    pack_sale_price: Option<i64>,
    pack_qty: i64,
    sold_as_pack: bool,
    rule: Option<&PriceRule>,
    product_qty: i64,
) -> i64 {
    let pq = pack_qty.max(1);
    let (per_base, overridden) = select(sale_price, rule, product_qty);
    if !sold_as_pack {
        return per_base;
    }
    if overridden {
        per_base.saturating_mul(pq)
    } else {
        pack_sale_price.unwrap_or_else(|| sale_price.saturating_mul(pq))
    }
}

/// Validates tiers (Uzbek messages): sorted, `min_qty > 0`, `0 <= price <= MAX_PRICE`, distinct, at most [`MAX_TIERS`].
pub fn normalize_tiers(tiers: &[PriceTier]) -> DbResult<Vec<PriceTier>> {
    if tiers.len() > MAX_TIERS {
        return Err(DbError::Validation(format!("Ko'pi bilan {MAX_TIERS} ta miqdor narxi")));
    }
    let mut out = tiers.to_vec();
    out.sort_by_key(|t| t.min_qty);
    for (i, t) in out.iter().enumerate() {
        if t.min_qty <= 0 {
            return Err(DbError::Validation("Miqdor 0 dan katta bo'lsin".into()));
        }
        if !(0..=MAX_PRICE).contains(&t.price) {
            return Err(DbError::Validation("Narx noto'g'ri".into()));
        }
        if i > 0 && out[i - 1].min_qty == t.min_qty {
            return Err(DbError::Validation("Bir xil miqdor ikki marta kiritilgan".into()));
        }
    }
    Ok(out)
}

fn tiers_from_db(raw: &str) -> Vec<PriceTier> {
    let mut t: Vec<PriceTier> = serde_json::from_str(raw).unwrap_or_default();
    t.retain(|x| x.min_qty > 0 && x.price >= 0);
    t.sort_by_key(|x| x.min_qty);
    t
}

fn newer(incoming: &str, stored: &str) -> bool {
    crate::cafe::features::remote_features_newer(incoming, stored)
}

/// Rules of the products of one receipt: the chosen list's and the retail tiers.
#[derive(Debug, Clone, Default)]
pub struct PriceBook {
    list: HashMap<String, PriceRule>,
    retail: HashMap<String, PriceRule>,
}

impl PriceBook {
    /// The rule for a product: the list's (when it has a price or tiers), else the retail tiers.
    pub fn rule(&self, product_id: &str) -> Option<&PriceRule> {
        self.list
            .get(product_id)
            .filter(|r| !r.is_empty())
            .or_else(|| self.retail.get(product_id).filter(|r| !r.is_empty()))
    }

    pub fn is_empty(&self) -> bool {
        self.list.values().all(PriceRule::is_empty) && self.retail.values().all(PriceRule::is_empty)
    }

    #[cfg(test)]
    pub fn from_rules(list: Vec<(&str, PriceRule)>, retail: Vec<(&str, PriceRule)>) -> Self {
        Self {
            list: list.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
            retail: retail.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        }
    }

    /// Loads the rules of `product_ids` for list `list_id` ("" = Chakana: retail tiers only).
    pub fn load_conn(conn: &Connection, list_id: &str, product_ids: &[String]) -> rusqlite::Result<Self> {
        let mut book = Self::default();
        let mut stmt = conn.prepare(
            "SELECT price_list_id, price, tiers FROM product_prices
             WHERE product_id = ?1 AND (price_list_id = ?2 OR price_list_id = ?3)",
        )?;
        for pid in product_ids {
            if book.retail.contains_key(pid) || book.list.contains_key(pid) {
                continue;
            }
            let rows = stmt
                .query_map(params![pid, RETAIL_LIST, list_id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, String>(2)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            for (lid, price, tiers) in rows {
                let rule = PriceRule { price, tiers: tiers_from_db(&tiers) };
                if lid == RETAIL_LIST {
                    book.retail.insert(pid.clone(), PriceRule { price: None, tiers: rule.tiers });
                } else if !list_id.is_empty() {
                    book.list.insert(pid.clone(), rule);
                }
            }
        }
        Ok(book)
    }
}

/// True when the module is on (read on an open connection: checkout transaction).
pub fn module_on_conn(conn: &Connection) -> bool {
    crate::modules::effective_conn(conn).contains("wholesale")
}

/// Pricing of one checkout, resolved inside its transaction.
#[derive(Debug, Clone, Default)]
pub struct CheckoutPricing {
    /// "" = Chakana.
    pub list_id: String,
    pub list_name: String,
    pub book: PriceBook,
    pub on: bool,
}

impl CheckoutPricing {
    /// Module off: inert (a non-empty list id is refused: the cashier chose it before the module was switched off).
    /// Unknown / deleted list: refused (Uzbek), so a sale is never priced at a list nobody sees any more.
    pub fn load_tx(conn: &Connection, list_id: &str, product_ids: &[String]) -> DbResult<Self> {
        let list_id = list_id.trim();
        let list_id = if list_id.eq_ignore_ascii_case(RETAIL_LIST) { "" } else { list_id };
        if !module_on_conn(conn) {
            if !list_id.is_empty() {
                return Err(DbError::Validation("Ulgurji narx moduli o'chiq: chekda narx turini Chakana qiling".into()));
            }
            return Ok(Self::default());
        }
        let list_name = if list_id.is_empty() {
            String::new()
        } else {
            conn.query_row("SELECT name FROM price_lists WHERE id = ?1 AND deleted = 0", params![list_id], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
            .ok_or_else(|| DbError::Validation("Narx ro'yxati o'chirilgan: chekda narx turini qayta tanlang".into()))?
        };
        let book = PriceBook::load_conn(conn, list_id, product_ids)?;
        Ok(Self { list_id: list_id.to_string(), list_name, book, on: true })
    }

    /// Unit price of a line (see [`line_unit_price`]); module off = the retail formula.
    pub fn line_unit_price(
        &self,
        product_id: &str,
        sale_price: i64,
        pack_sale_price: Option<i64>,
        pack_qty: i64,
        sold_as_pack: bool,
        product_qty: i64,
    ) -> i64 {
        line_unit_price(sale_price, pack_sale_price, pack_qty, sold_as_pack, self.book.rule(product_id), product_qty)
    }
}

/// Price list snapshot of a stored sale (`None` = Chakana / not stored).
pub(crate) fn sale_list_conn(conn: &Connection, sale_id: &str) -> rusqlite::Result<Option<(String, String)>> {
    conn.query_row(
        "SELECT price_list_id, price_list_name FROM sales WHERE id = ?1 AND price_list_id != ''",
        params![sale_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

/// Refund / exchange: the reversing receipt keeps the price list snapshot of the sale it reverses (its lines carry
/// the list prices already). Copies `sales.price_list_id / price_list_name` of `from_sale` onto `to_sale` and returns
/// them (`("", "")` = Chakana: nothing is written).
pub(crate) fn copy_sale_list_tx(conn: &Connection, from_sale: &str, to_sale: &str) -> rusqlite::Result<(String, String)> {
    let Some((id, name)) = sale_list_conn(conn, from_sale)? else {
        return Ok((String::new(), String::new()));
    };
    conn.execute(
        "UPDATE sales SET price_list_id = ?1, price_list_name = ?2 WHERE id = ?3",
        params![id, name, to_sale],
    )?;
    Ok((id, name))
}

/// Exchange: the new goods are priced at the list of the receipt they replace while that list still exists and the
/// module is on; otherwise Chakana ("" — the exchange is never refused over a list nobody sees any more).
pub(crate) fn exchange_list_id(conn: &Connection, original_sale: &str) -> String {
    if !module_on_conn(conn) {
        return String::new();
    }
    let Ok(Some((id, _))) = sale_list_conn(conn, original_sale) else {
        return String::new();
    };
    let alive = conn
        .query_row("SELECT EXISTS(SELECT 1 FROM price_lists WHERE id = ?1 AND deleted = 0)", params![id], |r| {
            r.get::<_, bool>(0)
        })
        .unwrap_or(false);
    if alive {
        id
    } else {
        String::new()
    }
}

/// Tables and columns of this module. Idempotent: runs on every start (after the main and cafe migrations).
pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS price_lists (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL DEFAULT '',
            sort_order INTEGER NOT NULL DEFAULT 0,
            deleted INTEGER NOT NULL DEFAULT 0,
            updated_at TEXT NOT NULL DEFAULT ''
        );
        CREATE TABLE IF NOT EXISTS product_prices (
            product_id TEXT NOT NULL,
            price_list_id TEXT NOT NULL,
            price INTEGER NULL,
            tiers TEXT NOT NULL DEFAULT '[]',
            updated_at TEXT NOT NULL DEFAULT '',
            PRIMARY KEY (product_id, price_list_id)
        );
        CREATE INDEX IF NOT EXISTS idx_product_prices_list ON product_prices(price_list_id);",
    )?;
    let has_col = |table: &str, col: &str| -> rusqlite::Result<bool> {
        conn.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name = ?1)"),
            params![col],
            |r| r.get(0),
        )
    };
    if !has_col("customers", "price_list_id")? {
        conn.execute_batch(
            "ALTER TABLE customers ADD COLUMN price_list_id TEXT NOT NULL DEFAULT '';
             ALTER TABLE customers ADD COLUMN price_list_updated_at TEXT NOT NULL DEFAULT '';",
        )?;
    }
    if !has_col("sales", "price_list_id")? {
        conn.execute_batch(
            "ALTER TABLE sales ADD COLUMN price_list_id TEXT NOT NULL DEFAULT '';
             ALTER TABLE sales ADD COLUMN price_list_name TEXT NOT NULL DEFAULT '';",
        )?;
    }
    Ok(())
}

fn clean_name(raw: &str) -> DbResult<String> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err(DbError::Validation("Narx ro'yxati nomini kiriting".into()));
    }
    if name.chars().count() > MAX_LIST_NAME {
        return Err(DbError::Validation(format!("Nom {MAX_LIST_NAME} belgidan oshmasin")));
    }
    if name.eq_ignore_ascii_case(RETAIL_NAME) || name.eq_ignore_ascii_case(RETAIL_LIST) {
        return Err(DbError::Validation("\"Chakana\" asosiy narx: boshqa nom tanlang".into()));
    }
    Ok(name)
}

fn list_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PriceList> {
    Ok(PriceList {
        id: r.get(0)?,
        name: r.get(1)?,
        sort_order: r.get(2)?,
        deleted: r.get::<_, i64>(3)? != 0,
        updated_at: r.get(4)?,
    })
}

fn store_list(conn: &Connection, p: &PriceList) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO price_lists (id, name, sort_order, deleted, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET name = excluded.name, sort_order = excluded.sort_order,
                                       deleted = excluded.deleted, updated_at = excluded.updated_at",
        params![p.id, p.name, p.sort_order, i64::from(p.deleted), p.updated_at],
    )?;
    Ok(())
}

fn store_price(conn: &Connection, p: &ProductPrice) -> DbResult<()> {
    conn.execute(
        "INSERT INTO product_prices (product_id, price_list_id, price, tiers, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(product_id, price_list_id) DO UPDATE SET price = excluded.price, tiers = excluded.tiers,
                                                             updated_at = excluded.updated_at",
        params![p.product_id, p.price_list_id, p.price, serde_json::to_string(&p.tiers)?, p.updated_at],
    )?;
    Ok(())
}

/// One customer with an assigned list (kassa picker, settings).
#[derive(Debug, Clone, PartialEq)]
pub struct ListCustomer {
    pub id: String,
    pub name: String,
    pub phone: String,
    /// "" = Chakana.
    pub price_list_id: String,
}

impl Database {
    /// Named lists (not deleted), in the owner's order.
    pub fn price_lists(&self) -> DbResult<Vec<PriceList>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, sort_order, deleted, updated_at FROM price_lists WHERE deleted = 0
                 ORDER BY sort_order, lower(name), id",
            )?;
            let rows = stmt.query_map([], list_from_row)?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Creates (`id` None) or renames a list; queues `price_list_upsert` in the same transaction.
    pub fn save_price_list(&self, id: Option<&str>, name: &str) -> DbResult<PriceList> {
        let name = clean_name(name)?;
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let clash: Option<String> = tx
                .query_row(
                    "SELECT id FROM price_lists WHERE deleted = 0 AND lower(name) = lower(?1) AND id != ?2 LIMIT 1",
                    params![name, id.unwrap_or("")],
                    |r| r.get(0),
                )
                .optional()?;
            if clash.is_some() {
                return Err(DbError::Validation(format!("\"{name}\" nomli ro'yxat bor")));
            }
            let mut list = match id {
                Some(id) => tx
                    .query_row(
                        "SELECT id, name, sort_order, deleted, updated_at FROM price_lists WHERE id = ?1 AND deleted = 0",
                        params![id],
                        list_from_row,
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound("Narx ro'yxati topilmadi".into()))?,
                None => {
                    let n: i64 = tx.query_row("SELECT COUNT(*) FROM price_lists WHERE deleted = 0", [], |r| r.get(0))?;
                    if n >= MAX_LISTS as i64 {
                        return Err(DbError::Validation(format!("Ko'pi bilan {MAX_LISTS} ta narx ro'yxati")));
                    }
                    let next: i64 =
                        tx.query_row("SELECT COALESCE(MAX(sort_order), 0) + 1 FROM price_lists", [], |r| r.get(0))?;
                    PriceList { id: new_id(), sort_order: next, ..PriceList::default() }
                }
            };
            list.name = name.clone();
            list.updated_at = now_iso();
            store_list(&tx, &list)?;
            enqueue_outbox(&tx, "price_list_upsert", &list.id, &list)?;
            tx.commit()?;
            Ok(list)
        })
    }

    /// Deletes a list (tombstone, synced). Its prices stay hidden; customers on it buy at Chakana.
    pub fn delete_price_list(&self, id: &str) -> DbResult<()> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut list = tx
                .query_row(
                    "SELECT id, name, sort_order, deleted, updated_at FROM price_lists WHERE id = ?1 AND deleted = 0",
                    params![id],
                    list_from_row,
                )
                .optional()?
                .ok_or_else(|| DbError::NotFound("Narx ro'yxati topilmadi".into()))?;
            list.deleted = true;
            list.updated_at = now_iso();
            store_list(&tx, &list)?;
            enqueue_outbox(&tx, "price_list_upsert", &list.id, &list)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// A product's own price / tiers in a list (`None` = nothing set: sale_price).
    pub fn product_price(&self, product_id: &str, list_id: &str) -> DbResult<Option<ProductPrice>> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT price, tiers, updated_at FROM product_prices WHERE product_id = ?1 AND price_list_id = ?2",
                    params![product_id, list_id],
                    |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
                )
                .optional()?;
            Ok(row
                .map(|(price, tiers, updated_at)| ProductPrice {
                    product_id: product_id.to_string(),
                    price_list_id: list_id.to_string(),
                    price,
                    tiers: tiers_from_db(&tiers),
                    updated_at,
                })
                .filter(|p| p.price.is_some() || !p.tiers.is_empty()))
        })
    }

    /// Sets a product's price (`None` = sale_price) and tiers in a list ([`RETAIL_LIST`] = retail tiers, no price);
    /// both empty removes it. Queues `product_price_upsert` in the same transaction.
    pub fn set_product_price(
        &self,
        product_id: &str,
        list_id: &str,
        price: Option<i64>,
        tiers: &[PriceTier],
    ) -> DbResult<ProductPrice> {
        let tiers = normalize_tiers(tiers)?;
        if let Some(p) = price {
            if !(0..=MAX_PRICE).contains(&p) {
                return Err(DbError::Validation("Narx noto'g'ri".into()));
            }
        }
        let list_id = list_id.trim();
        if list_id == RETAIL_LIST && price.is_some() {
            return Err(DbError::Validation("Chakana narx tovar kartochkasida o'zgartiriladi".into()));
        }
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let exists: bool =
                tx.query_row("SELECT EXISTS(SELECT 1 FROM products WHERE id = ?1)", params![product_id], |r| r.get(0))?;
            if !exists {
                return Err(DbError::NotFound("Tovar topilmadi".into()));
            }
            if list_id != RETAIL_LIST {
                let ok: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM price_lists WHERE id = ?1 AND deleted = 0)",
                    params![list_id],
                    |r| r.get(0),
                )?;
                if !ok {
                    return Err(DbError::NotFound("Narx ro'yxati topilmadi".into()));
                }
            }
            let rec = ProductPrice {
                product_id: product_id.to_string(),
                price_list_id: list_id.to_string(),
                price,
                tiers,
                updated_at: now_iso(),
            };
            store_price(&tx, &rec)?;
            enqueue_outbox(&tx, "product_price_upsert", &format!("{product_id}:{list_id}"), &rec)?;
            tx.commit()?;
            Ok(rec)
        })
    }

    /// Number of products priced in each list (settings screen).
    pub fn price_list_counts(&self) -> DbResult<HashMap<String, i64>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT price_list_id, COUNT(*) FROM product_prices
                 WHERE price IS NOT NULL OR tiers NOT IN ('', '[]') GROUP BY price_list_id",
            )?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
                .collect::<Result<HashMap<_, _>, _>>()?;
            Ok(rows)
        })
    }

    /// Assigns a list to a customer ("" = Chakana) and queues `customer_price_list`.
    pub fn assign_customer_price_list(&self, customer_id: &str, list_id: &str) -> DbResult<()> {
        let list_id = list_id.trim();
        let list_id = if list_id == RETAIL_LIST { "" } else { list_id };
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            if !list_id.is_empty() {
                let ok: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM price_lists WHERE id = ?1 AND deleted = 0)",
                    params![list_id],
                    |r| r.get(0),
                )?;
                if !ok {
                    return Err(DbError::NotFound("Narx ro'yxati topilmadi".into()));
                }
            }
            let (name, phone): (String, String) = tx
                .query_row("SELECT full_name, phone FROM customers WHERE id = ?1", params![customer_id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()?
                .ok_or_else(|| DbError::NotFound("Mijoz topilmadi".into()))?;
            let now = now_iso();
            tx.execute(
                "UPDATE customers SET price_list_id = ?1, price_list_updated_at = ?2 WHERE id = ?3",
                params![list_id, now, customer_id],
            )?;
            let rec = CustomerPriceList {
                customer_id: customer_id.to_string(),
                customer_name: name,
                phone,
                price_list_id: list_id.to_string(),
                updated_at: now,
            };
            enqueue_outbox(&tx, "customer_price_list", customer_id, &rec)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Customers for the kassa picker / settings: name or phone match (`query` "" = those with a list first, then the
    /// most recent ones), at most `limit`.
    pub fn price_list_customers(&self, query: &str, limit: i64) -> DbResult<Vec<ListCustomer>> {
        let q = query.trim().to_lowercase();
        let escaped = q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let like = format!("%{escaped}%");
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT c.id, c.full_name, c.phone, c.price_list_id FROM customers c
                 WHERE (?1 = '' OR lower(c.full_name) LIKE ?2 ESCAPE '\\' OR lower(c.phone) LIKE ?2 ESCAPE '\\')
                 ORDER BY CASE WHEN c.price_list_id != '' AND EXISTS(
                              SELECT 1 FROM price_lists l WHERE l.id = c.price_list_id AND l.deleted = 0) THEN 0 ELSE 1 END,
                          lower(c.full_name), c.id
                 LIMIT ?3",
            )?;
            let rows = stmt
                .query_map(params![q, like, limit.max(1)], |r| {
                    Ok(ListCustomer { id: r.get(0)?, name: r.get(1)?, phone: r.get(2)?, price_list_id: r.get(3)? })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }
}

// ------------------------------------------------------------------ pulled events

fn bad(msg: impl Into<String>) -> DbError {
    DbError::Validation(msg.into())
}

/// `price_list_upsert` from another kassa / the server: last writer wins by `updated_at`.
pub(crate) fn apply_remote_list(conn: &Connection, payload: &serde_json::Value) -> DbResult<RemoteOutcome> {
    let mut p: PriceList = serde_json::from_value(payload.clone()).map_err(|e| bad(format!("price_list_upsert: {e}")))?;
    p.id = p.id.trim().to_string();
    p.name = p.name.trim().chars().take(MAX_LIST_NAME).collect();
    if p.id.is_empty() || p.id.eq_ignore_ascii_case(RETAIL_LIST) || (!p.deleted && p.name.is_empty()) {
        return Err(bad("price_list_upsert: bad id / name"));
    }
    let stored: Option<String> = conn
        .query_row("SELECT updated_at FROM price_lists WHERE id = ?1", params![p.id], |r| r.get(0))
        .optional()?;
    if stored.as_deref().is_some_and(|s| !newer(&p.updated_at, s)) {
        return Ok(RemoteOutcome::Ignored);
    }
    store_list(conn, &p)?;
    Ok(RemoteOutcome::Applied { catalog_changed: false, warnings: Vec::new() })
}

/// `product_price_upsert`: last writer wins by `updated_at`. A product this kassa does not know yet is stored anyway
/// (the row is keyed by product id and read only through the product).
pub(crate) fn apply_remote_price(conn: &Connection, payload: &serde_json::Value) -> DbResult<RemoteOutcome> {
    let mut p: ProductPrice =
        serde_json::from_value(payload.clone()).map_err(|e| bad(format!("product_price_upsert: {e}")))?;
    p.product_id = p.product_id.trim().to_string();
    p.price_list_id = p.price_list_id.trim().to_string();
    if p.price_list_id.eq_ignore_ascii_case(RETAIL_LIST) {
        p.price_list_id = RETAIL_LIST.to_string();
        p.price = None;
    }
    if p.product_id.is_empty() || p.price_list_id.is_empty() || p.price.is_some_and(|v| !(0..=MAX_PRICE).contains(&v)) {
        return Err(bad("product_price_upsert: bad product / list / price"));
    }
    p.tiers = normalize_tiers(&p.tiers).map_err(|e| bad(format!("product_price_upsert: {e}")))?;
    let stored: Option<String> = conn
        .query_row(
            "SELECT updated_at FROM product_prices WHERE product_id = ?1 AND price_list_id = ?2",
            params![p.product_id, p.price_list_id],
            |r| r.get(0),
        )
        .optional()?;
    if stored.as_deref().is_some_and(|s| !newer(&p.updated_at, s)) {
        return Ok(RemoteOutcome::Ignored);
    }
    store_price(conn, &p)?;
    Ok(RemoteOutcome::Applied { catalog_changed: false, warnings: Vec::new() })
}

/// `customer_price_list`: the customer is found by id, else phone, else a phone-less name (same rule as the nasiya
/// ledger); unknown = created with no debt. Last writer wins by `updated_at`.
pub(crate) fn apply_remote_customer(conn: &Connection, payload: &serde_json::Value) -> DbResult<RemoteOutcome> {
    let mut c: CustomerPriceList =
        serde_json::from_value(payload.clone()).map_err(|e| bad(format!("customer_price_list: {e}")))?;
    c.customer_id = c.customer_id.trim().to_string();
    c.customer_name = c.customer_name.trim().chars().take(80).collect();
    c.phone = c.phone.trim().chars().take(40).collect();
    c.price_list_id = c.price_list_id.trim().to_string();
    if c.price_list_id.eq_ignore_ascii_case(RETAIL_LIST) {
        c.price_list_id.clear();
    }
    if c.customer_id.is_empty() {
        return Err(bad("customer_price_list without customer_id"));
    }
    let mut found: Option<(String, String)> = conn
        .query_row("SELECT id, price_list_updated_at FROM customers WHERE id = ?1", params![c.customer_id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    if found.is_none() && !c.phone.is_empty() {
        found = conn
            .query_row("SELECT id, price_list_updated_at FROM customers WHERE phone = ?1 LIMIT 1", params![c.phone], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
    }
    if found.is_none() && c.phone.is_empty() && !c.customer_name.is_empty() {
        found = conn
            .query_row(
                "SELECT id, price_list_updated_at FROM customers WHERE full_name = ?1 COLLATE NOCASE AND phone = '' LIMIT 1",
                params![c.customer_name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
    }
    match found {
        Some((id, stored)) => {
            if !stored.is_empty() && !newer(&c.updated_at, &stored) {
                return Ok(RemoteOutcome::Ignored);
            }
            conn.execute(
                "UPDATE customers SET price_list_id = ?1, price_list_updated_at = ?2 WHERE id = ?3",
                params![c.price_list_id, if c.updated_at.is_empty() { now_iso() } else { c.updated_at.clone() }, id],
            )?;
        }
        None => {
            if c.customer_name.is_empty() {
                return Err(bad("customer_price_list: unknown customer without a name"));
            }
            let now = now_iso();
            conn.execute(
                "INSERT INTO customers (id, full_name, phone, debt_uzs, notes, created_at, updated_at, price_list_id,
                                        price_list_updated_at)
                 VALUES (?1, ?2, ?3, 0, '', ?4, ?4, ?5, ?6)",
                params![
                    c.customer_id,
                    c.customer_name,
                    c.phone,
                    now,
                    c.price_list_id,
                    if c.updated_at.is_empty() { now.clone() } else { c.updated_at.clone() }
                ],
            )?;
        }
    }
    Ok(RemoteOutcome::Applied { catalog_changed: false, warnings: Vec::new() })
}

#[cfg(test)]
#[path = "wholesale_tests.rs"]
mod tests;
