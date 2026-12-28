//! Local audit of receipt lines taken off BEFORE payment (a line removed, its quantity lowered, the basket cleared or
//! the receipt cancelled). Scanning goods and then removing them is a classic cash-theft pattern, so the owner sees
//! these rows in Smenalar.
//!
//! LOCAL ONLY for now: these rows are NOT written to `sync_outbox` and never reach the server or Telegram.
#![allow(unused_imports)]
use super::*;

/// What the cashier did. Stored as these codes; [`action_label`] gives the Uzbek text.
pub const ACTION_REMOVE: &str = "remove";
pub const ACTION_DECREASE: &str = "decrease";
pub const ACTION_CLEAR: &str = "clear";
pub const ACTION_CANCEL: &str = "cancel";

/// Uzbek label of an action code.
pub fn action_label(action: &str) -> &'static str {
    match action {
        ACTION_REMOVE => "Qator o'chirildi",
        ACTION_DECREASE => "Soni kamaytirildi",
        ACTION_CLEAR => "Savat tozalandi",
        ACTION_CANCEL => "Chek bekor qilindi",
        _ => "O'chirildi",
    }
}

/// One product (quantity) that left the receipt in one cart change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CartRemoval {
    pub product_id: String,
    pub product_name: String,
    /// Removed quantity in base units: dona, or thousandths (grams) for kg / litr / metr goods.
    pub qty_base: i64,
    /// `dona`, `kg`, `litr` or `metr`.
    pub unit: String,
    /// Value of the removed quantity at the receipt's sale prices (so'm).
    pub amount: i64,
}

/// A stored audit row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CartRemovalRow {
    pub id: String,
    pub shift_id: String,
    pub staff_id: String,
    pub cashier_name: String,
    pub product_id: String,
    pub product_name: String,
    pub qty_base: i64,
    pub unit: String,
    pub amount: i64,
    pub action: String,
    pub created_at: String,
}

impl Database {
    /// Stores the removals of one cart change (one transaction). Rows with a non-positive quantity are skipped.
    /// Returns how many rows were written.
    pub fn record_cart_removals(
        &self,
        shift_id: &str,
        staff_id: &str,
        cashier_name: &str,
        action: &str,
        removals: &[CartRemoval],
    ) -> DbResult<usize> {
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut written = 0usize;
            for r in removals.iter().filter(|r| r.qty_base > 0) {
                tx.execute(
                    "INSERT INTO cart_removals
                        (id, shift_id, staff_id, cashier_name, product_id, product_name, qty_base, unit, amount, action, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        new_id(),
                        shift_id,
                        staff_id,
                        cashier_name,
                        r.product_id,
                        r.product_name,
                        r.qty_base,
                        r.unit,
                        r.amount.max(0),
                        action,
                        now
                    ],
                )?;
                written += 1;
            }
            tx.commit()?;
            Ok(written)
        })
    }

    /// Audit rows of one shift, oldest first.
    pub fn list_cart_removals(&self, shift_id: &str) -> DbResult<Vec<CartRemovalRow>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, shift_id, staff_id, cashier_name, product_id, product_name, qty_base, unit, amount, action, created_at
                   FROM cart_removals WHERE shift_id = ?1
                  ORDER BY created_at, rowid",
            )?;
            let rows = stmt
                .query_map(params![shift_id], |r| {
                    Ok(CartRemovalRow {
                        id: r.get(0)?,
                        shift_id: r.get(1)?,
                        staff_id: r.get(2)?,
                        cashier_name: r.get(3)?,
                        product_id: r.get(4)?,
                        product_name: r.get(5)?,
                        qty_base: r.get(6)?,
                        unit: r.get(7)?,
                        amount: r.get(8)?,
                        action: r.get(9)?,
                        created_at: r.get(10)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn removal(name: &str, qty: i64) -> CartRemoval {
        CartRemoval { product_id: format!("p-{name}"), product_name: name.into(), qty_base: qty, unit: "dona".into(), amount: qty * 1_000 }
    }

    #[test]
    fn removals_are_stored_per_shift_in_order_and_not_queued_for_sync() {
        let db = Database::open_in_memory().unwrap();
        let outbox_before: i64 = db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM sync_outbox", [], |r| r.get(0))?)).unwrap();
        let n = db.record_cart_removals("s1", "st1", "Dilnoza", ACTION_REMOVE, &[removal("Cola", 2), removal("Zero", 0)]).unwrap();
        assert_eq!(n, 1, "a zero quantity is not a removal");
        db.record_cart_removals("s1", "st1", "Dilnoza", ACTION_CLEAR, &[removal("Fanta", 1)]).unwrap();
        db.record_cart_removals("s2", "st2", "Jasur", ACTION_DECREASE, &[removal("Sprite", 1)]).unwrap();

        let rows = db.list_cart_removals("s1").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].product_name.as_str(), rows[0].qty_base, rows[0].amount), ("Cola", 2, 2_000));
        assert_eq!((rows[0].cashier_name.as_str(), rows[0].action.as_str()), ("Dilnoza", ACTION_REMOVE));
        assert_eq!(rows[1].action, ACTION_CLEAR);
        assert_eq!(db.list_cart_removals("s2").unwrap().len(), 1);
        assert!(db.list_cart_removals("nope").unwrap().is_empty());

        let outbox_after: i64 = db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM sync_outbox", [], |r| r.get(0))?)).unwrap();
        assert_eq!(outbox_before, outbox_after, "local only: nothing is synced yet");
    }

    #[test]
    fn action_labels_are_uzbek() {
        assert_eq!(action_label(ACTION_REMOVE), "Qator o'chirildi");
        assert_eq!(action_label(ACTION_DECREASE), "Soni kamaytirildi");
        assert_eq!(action_label(ACTION_CLEAR), "Savat tozalandi");
        assert_eq!(action_label(ACTION_CANCEL), "Chek bekor qilindi");
        assert_eq!(action_label("x"), "O'chirildi");
    }
}
