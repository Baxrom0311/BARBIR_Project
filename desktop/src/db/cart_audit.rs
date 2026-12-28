//! Local audit of receipt lines taken off BEFORE payment (a line removed, its quantity lowered, the basket cleared or
//! the receipt cancelled). Scanning goods and then removing them is a classic cash-theft pattern, so the owner sees
//! these rows in Smenalar.
//!
//! Every row is also queued in `sync_outbox` (event `cart_removal`, payload = [`CartRemovalRow`]) in the same
//! transaction, so the cloud keeps the audit too (server table `cart_removals`).
#![allow(unused_imports)]
use super::*;
use serde::{Deserialize, Serialize};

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

/// A stored audit row; also the `cart_removal` sync payload (field names match the server's `cartRemoval`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Stores the removals of one cart change (one transaction, each row with its `cart_removal` outbox event).
    /// Rows with a non-positive quantity are skipped. Returns how many rows were written.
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
                let row = CartRemovalRow {
                    id: new_id(),
                    shift_id: shift_id.to_string(),
                    staff_id: staff_id.to_string(),
                    cashier_name: cashier_name.to_string(),
                    product_id: r.product_id.clone(),
                    product_name: r.product_name.clone(),
                    qty_base: r.qty_base,
                    unit: r.unit.clone(),
                    amount: r.amount.max(0),
                    action: action.to_string(),
                    created_at: now.clone(),
                };
                tx.execute(
                    "INSERT INTO cart_removals
                        (id, shift_id, staff_id, cashier_name, product_id, product_name, qty_base, unit, amount, action, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        row.id,
                        row.shift_id,
                        row.staff_id,
                        row.cashier_name,
                        row.product_id,
                        row.product_name,
                        row.qty_base,
                        row.unit,
                        row.amount,
                        row.action,
                        row.created_at
                    ],
                )?;
                enqueue_outbox(&tx, "cart_removal", &row.id, &row)?;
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
    fn removals_are_stored_per_shift_in_order_and_queued_for_sync() {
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
        assert_eq!(outbox_after - outbox_before, 3, "one cart_removal event per stored row, none for the zero line");

        // Each event carries the stored row under the row's own id (the server keys cart_removals by it).
        let events: Vec<(String, String, String, String)> = db
            .with_conn(|c| {
                let mut stmt = c.prepare(
                    "SELECT event_type, entity_id, payload, status FROM sync_outbox
                      WHERE event_type = 'cart_removal' ORDER BY rowid",
                )?;
                let out = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(out)
            })
            .unwrap();
        assert_eq!(events.len(), 3);
        assert!(events.iter().all(|e| e.0 == "cart_removal" && e.3 == "pending"));
        let first: CartRemovalRow = serde_json::from_str(&events[0].2).unwrap();
        assert_eq!(first, rows[0], "the payload is the stored row");
        assert_eq!(events[0].1, rows[0].id, "entity id = audit row id");
        let second: serde_json::Value = serde_json::from_str(&events[1].2).unwrap();
        assert_eq!(second["action"], ACTION_CLEAR);
        assert_eq!(second["qty_base"], 1);
        assert_eq!(second["amount"], 1_000);
        assert_eq!(second["shift_id"], "s1");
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
