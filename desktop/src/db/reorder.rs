//! "Buyurtma ro'yxati": products at or below their minimum stock, with a suggested order quantity.
//! Quantities are base units (dona; thousandths for kg / litr / metr). Stock may be negative (a sale the owner
//! approved with no stock on the shelf), which simply raises the missing amount.
use crate::db::products::{enqueue_product_upsert, map_product_row, PRODUCT_SELECT_COLS};
use crate::db::{now_iso, Database, DbError, DbResult};
use rusqlite::{params, OptionalExtension};

/// Group title of products that have no usual supplier set.
pub const NO_SUPPLIER: &str = "Ta'minotchi belgilanmagan";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderItem {
    pub product_id: String,
    pub name: String,
    /// Usual supplier of the product ("" = none).
    pub supplier: String,
    pub stock_qty: i64,
    pub min_qty: i64,
    pub max_qty: i64,
    pub pack_qty: i64,
    /// `dona`, `kg`, `litr` or `metr`.
    pub unit: String,
    /// Suggested order in base units (always > 0).
    pub need: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderGroup {
    pub supplier: String,
    pub items: Vec<OrderItem>,
}

/// Suggested order quantity, or `None` when the product is not below its minimum.
/// Target = `max_qty` when it is set above `min_qty`, otherwise `min_qty * 2`; the order is target minus stock.
pub fn suggested_order(stock_qty: i64, min_qty: i64, max_qty: i64) -> Option<i64> {
    if min_qty <= 0 || stock_qty > min_qty {
        return None;
    }
    let target = if max_qty > min_qty { max_qty } else { min_qty.saturating_mul(2) };
    let need = target.saturating_sub(stock_qty);
    (need > 0).then_some(need)
}

/// `yetishmaydi: 3 blok 2 dona` (blok part only when the product has a pack of more than 1).
pub fn format_need(need: i64, pack_qty: i64, unit: &str) -> String {
    if crate::weight::is_measured_unit(unit) {
        return format!("yetishmaydi: {}", crate::weight::format_qty_stock(need, unit));
    }
    let pq = pack_qty.max(1);
    let body = if pq == 1 {
        format!("{need} dona")
    } else {
        match (need / pq, need % pq) {
            (0, r) => format!("{r} dona"),
            (p, 0) => format!("{p} blok"),
            (p, r) => format!("{p} blok {r} dona"),
        }
    };
    format!("yetishmaydi: {body}")
}

/// Groups by supplier: named suppliers alphabetically, products without one last; items by name inside a group.
pub fn group_by_supplier(items: Vec<OrderItem>) -> Vec<OrderGroup> {
    let mut groups: Vec<OrderGroup> = Vec::new();
    for it in items {
        let key = it.supplier.trim().to_string();
        match groups.iter_mut().find(|g| g.supplier.eq_ignore_ascii_case(&key)) {
            Some(g) => g.items.push(it),
            None => groups.push(OrderGroup { supplier: key, items: vec![it] }),
        }
    }
    for g in groups.iter_mut() {
        g.items.sort_by_key(|i| i.name.to_lowercase());
    }
    groups.sort_by(|a, b| match (a.supplier.is_empty(), b.supplier.is_empty()) {
        (true, true) => std::cmp::Ordering::Equal,
        (true, false) => std::cmp::Ordering::Greater,
        (false, true) => std::cmp::Ordering::Less,
        (false, false) => a.supplier.to_lowercase().cmp(&b.supplier.to_lowercase()),
    });
    groups
}

/// Parses an order threshold typed in the product form. Empty = 0 (not set). Whole dona for countable goods,
/// up to 3 decimals of the unit for kg / litr / metr (stored in thousandths).
pub fn parse_limit(raw: &str, label: &str, measured: bool) -> DbResult<i64> {
    if measured {
        if raw.trim().is_empty() {
            return Ok(0);
        }
        return crate::weight::parse_kg(raw).map_err(|e| DbError::Validation(format!("{label}: {e}")));
    }
    crate::validation::parse_strict_qty(raw, label, true)
}

/// Form text of a stored threshold (empty when not set).
pub fn limit_edit_text(qty: i64, measured: bool) -> String {
    if qty <= 0 {
        String::new()
    } else if measured {
        crate::weight::kg_edit_text(qty)
    } else {
        qty.to_string()
    }
}

impl Database {
    /// Active products with `min_qty > 0` and `stock_qty <= min_qty`, each with its suggested order.
    pub fn order_list(&self) -> DbResult<Vec<OrderItem>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, default_supplier, stock_qty, min_qty, max_qty, pack_qty, is_weighed, unit
                 FROM products
                 WHERE is_active = 1 AND min_qty > 0 AND stock_qty <= min_qty",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, i64>(7)? != 0,
                        r.get::<_, String>(8)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut out = Vec::new();
            for (product_id, name, supplier, stock_qty, min_qty, max_qty, pack_qty, weighed, unit_raw) in rows {
                if let Some(need) = suggested_order(stock_qty, min_qty, max_qty) {
                    out.push(OrderItem {
                        product_id,
                        name,
                        supplier: supplier.trim().to_string(),
                        stock_qty,
                        min_qty,
                        max_qty,
                        pack_qty,
                        unit: crate::weight::unit_of(weighed, &unit_raw).to_string(),
                        need,
                    });
                }
            }
            Ok(out)
        })
    }

    /// Number of products on the order list (for the chip counter).
    pub fn order_list_count(&self) -> DbResult<usize> {
        Ok(self.order_list()?.len())
    }

    /// Sets the order thresholds of a product and queues a `product_upsert` so the other devices get them.
    /// Returns `false` (and writes nothing) when nothing changed.
    pub fn set_product_order_limits(&self, product_id: &str, min_qty: i64, max_qty: i64) -> DbResult<bool> {
        if min_qty < 0 || max_qty < 0 {
            return Err(DbError::Validation("Qoldiq chegarasi manfiy bo'lishi mumkin emas".into()));
        }
        self.with_conn(|conn| {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let current: Option<(i64, i64)> = tx
                .query_row(
                    "SELECT min_qty, max_qty FROM products WHERE id = ?1 AND is_active = 1",
                    params![product_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((cur_min, cur_max)) = current else {
                return Err(DbError::NotFound(format!("tovar {product_id}")));
            };
            if cur_min == min_qty && cur_max == max_qty {
                return Ok(false);
            }
            tx.execute(
                "UPDATE products SET min_qty = ?1, max_qty = ?2, updated_at = ?3 WHERE id = ?4",
                params![min_qty, max_qty, now_iso(), product_id],
            )?;
            let sql = format!("SELECT {PRODUCT_SELECT_COLS} FROM products WHERE id = ?1");
            let product = tx.query_row(&sql, params![product_id], map_product_row)?;
            enqueue_product_upsert(&tx, None, &product)?;
            tx.commit()?;
            Ok(true)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::products::UpsertProductInput;

    fn item(name: &str, supplier: &str) -> OrderItem {
        OrderItem {
            product_id: name.into(),
            name: name.into(),
            supplier: supplier.into(),
            stock_qty: 0,
            min_qty: 6,
            max_qty: 0,
            pack_qty: 6,
            unit: "dona".into(),
            need: 12,
        }
    }

    fn input(id: Option<String>, name: &str) -> UpsertProductInput {
        UpsertProductInput {
            id,
            name: name.into(),
            barcode: "4780000000011".into(),
            pack_barcode: None,
            category: "Ichimliklar".into(),
            pack_qty: 6,
            stock_qty: 4,
            min_stock_qty: 1,
            cost_price: 5_000,
            sale_price: 7_000,
            pack_sale_price: None,
            is_marked: false,
        }
    }

    #[test]
    fn not_set_or_above_minimum_is_not_listed() {
        assert_eq!(suggested_order(0, 0, 50), None);
        assert_eq!(suggested_order(7, 6, 50), None);
        assert_eq!(suggested_order(100, 6, 50), None);
    }

    #[test]
    fn at_minimum_is_listed_and_uses_max_when_set() {
        assert_eq!(suggested_order(6, 6, 50), Some(44));
        assert_eq!(suggested_order(2, 6, 50), Some(48));
    }

    #[test]
    fn without_max_it_orders_up_to_double_the_minimum() {
        assert_eq!(suggested_order(2, 6, 0), Some(10));
        // a max that is not above the minimum is a mistake: treated as unset
        assert_eq!(suggested_order(2, 6, 6), Some(10));
        assert_eq!(suggested_order(2, 6, 3), Some(10));
    }

    #[test]
    fn negative_stock_raises_the_missing_amount() {
        assert_eq!(suggested_order(-3, 6, 0), Some(15));
        assert_eq!(suggested_order(-3, 6, 50), Some(53));
    }

    #[test]
    fn need_is_written_in_blok_and_dona() {
        assert_eq!(format_need(44, 6, "dona"), "yetishmaydi: 7 blok 2 dona");
        assert_eq!(format_need(12, 6, "dona"), "yetishmaydi: 2 blok");
        assert_eq!(format_need(5, 6, "dona"), "yetishmaydi: 5 dona");
        assert_eq!(format_need(7, 1, "dona"), "yetishmaydi: 7 dona");
        assert_eq!(format_need(2_500, 1, "kg"), "yetishmaydi: 2,5 kg");
    }

    #[test]
    fn groups_are_sorted_with_unnamed_last() {
        let g = group_by_supplier(vec![
            item("Fanta", ""),
            item("Cola", "Coca-Cola"),
            item("Suv", "Aqua"),
            item("Sprite", "coca-cola"),
        ]);
        let names: Vec<&str> = g.iter().map(|x| x.supplier.as_str()).collect();
        assert_eq!(names, vec!["Aqua", "Coca-Cola", ""]);
        assert_eq!(g[1].items.len(), 2);
        assert_eq!(g[1].items[0].name, "Cola");
    }

    #[test]
    fn limits_parse_as_dona_or_thousandths() {
        assert_eq!(parse_limit("", "Minimal qoldiq", false).ok(), Some(0));
        assert_eq!(parse_limit("12", "Minimal qoldiq", false).ok(), Some(12));
        assert!(parse_limit("-1", "Minimal qoldiq", false).is_err());
        assert!(parse_limit("1,5", "Minimal qoldiq", false).is_err());
        assert_eq!(parse_limit("2,5", "Minimal qoldiq", true).ok(), Some(2_500));
        assert_eq!(parse_limit(" ", "Minimal qoldiq", true).ok(), Some(0));
        assert_eq!(limit_edit_text(0, false), "");
        assert_eq!(limit_edit_text(12, false), "12");
        assert_eq!(limit_edit_text(2_500, true), "2,5");
    }

    #[test]
    fn database_lists_and_syncs_limits() {
        let db = Database::open_in_memory().expect("db");
        let p = db.upsert_product(input(None, "Cola")).expect("product");
        assert!(db.order_list().expect("list").is_empty());
        assert!(db.set_product_order_limits(&p.id, 6, 48).expect("limits"));
        assert!(!db.set_product_order_limits(&p.id, 6, 48).expect("same"));
        let list = db.order_list().expect("list");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].need, 44);
        assert_eq!(db.get_product_by_id(&p.id).expect("get").min_qty, 6);
        // a plain edit keeps the limits
        let again = db.upsert_product(input(Some(p.id.clone()), "Cola 1L")).expect("edit");
        assert_eq!((again.min_qty, again.max_qty), (6, 48));
        assert!(db.set_product_order_limits("yo'q", 1, 2).is_err());
    }
}
