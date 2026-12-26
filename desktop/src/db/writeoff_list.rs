//! Read side of the write-off screen (Ombor -> Chiqim): today's write-offs, newest first.
use super::*;

/// One write-off line for the "Bugungi chiqimlar" list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteoffEntry {
    pub created_at: String,
    pub product_name: String,
    /// Dona, or grams for weighed goods.
    pub qty_base: i64,
    pub is_weighed: bool,
    /// `dona`, `kg`, `litr` or `metr`.
    pub unit: String,
    pub total_loss: i64,
    pub reason: String,
}

impl Database {
    /// Write-offs created in `[since_iso, until_iso)`, newest first.
    pub fn list_writeoffs(&self, since_iso: &str, until_iso: &str, limit: i64) -> DbResult<Vec<WriteoffEntry>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT w.created_at, w.product_name, w.qty_base, COALESCE(p.is_weighed, 0), w.total_loss, w.reason, COALESCE(p.unit, 'dona')
                   FROM stock_writeoffs w LEFT JOIN products p ON p.id = w.product_id
                  WHERE w.created_at >= ?1 AND w.created_at < ?2
                  ORDER BY w.created_at DESC LIMIT ?3",
            )?;
            let rows = stmt
                .query_map(params![since_iso, until_iso, limit.max(1)], |r| {
                    Ok(WriteoffEntry {
                        created_at: r.get(0)?,
                        product_name: r.get(1)?,
                        qty_base: r.get(2)?,
                        is_weighed: r.get::<_, i64>(3)? != 0,
                        total_loss: r.get(4)?,
                        reason: r.get(5)?,
                        unit: r.get(6)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::products::UpsertProductInput;
    use super::*;

    #[test]
    fn todays_writeoffs_are_listed_newest_first_with_their_loss() {
        let db = Database::open_in_memory().unwrap();
        let pid = db
            .upsert_product(UpsertProductInput {
                id: None,
                name: "Sut 1L".into(),
                barcode: "4780000000201".into(),
                pack_barcode: None,
                category: "T".into(),
                pack_qty: 12,
                stock_qty: 24,
                min_stock_qty: 1,
                cost_price: 7_500,
                sale_price: 9_000,
                pack_sale_price: None,
                is_marked: false,
            })
            .unwrap()
            .id;
        db.record_writeoff(&pid, 2, "Muddati o'tgan", "baxrom").unwrap();
        db.record_writeoff(&pid, 1, "Namuna", "baxrom").unwrap();
        let from = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
        let to = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
        let list = db.list_writeoffs(&from, &to, 50).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].reason, "Namuna");
        assert_eq!((list[1].qty_base, list[1].total_loss), (2, 15_000));
        assert!(!list[0].is_weighed);
        assert!(db.list_writeoffs(&to, &to, 50).unwrap().is_empty());
    }
}
