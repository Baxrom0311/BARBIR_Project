//! Embedded Wi-Fi sync server: queries (moved out of local_http.rs, no behaviour change).
#![allow(unused_imports)]
use super::*;

#[derive(Debug, Serialize)]
pub(crate) struct MobileMovementDto {
    pub(crate) id: String,
    pub(crate) kind: String,
    pub(crate) product_id: String,
    pub(crate) product_name: String,
    pub(crate) barcode: String,
    pub(crate) qty_delta: i64,
    pub(crate) total_uzs: i64,
    pub(crate) note: String,
    pub(crate) actor: String,
    pub(crate) created_at: String,
}

pub(crate) fn query_today_payment_breakdown(db: &Database) -> (i64, i64, i64) {
    let (start, end, _) = crate::db::tashkent_day_utc_bounds(0);
    db.with_conn(|conn| {
        let row: (i64, i64, i64) = conn.query_row(
            "SELECT
                COALESCE(SUM(cash_uzs), 0),
                COALESCE(SUM(card_uzs), 0),
                COALESCE(SUM(debt_uzs), 0)
             FROM sales WHERE created_at >= ?1 AND created_at < ?2",
            params![start, end],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        Ok(row)
    })
    .unwrap_or((0, 0, 0))
}

pub(crate) fn query_debts(db: &Database) -> (i64, i64) {
    db.with_conn(|conn| {
        let sup: i64 = conn.query_row(
            "SELECT COALESCE(SUM(CASE WHEN debt_uzs > 0 THEN debt_uzs ELSE 0 END), 0) FROM suppliers",
            [],
            |r| r.get(0),
        )?;
        let cust: i64 = conn.query_row(
            "SELECT COALESCE(SUM(CASE WHEN debt_uzs > 0 THEN debt_uzs ELSE 0 END), 0) FROM customers",
            [],
            |r| r.get(0),
        )?;
        Ok((sup, cust))
    })
    .unwrap_or((0, 0))
}

pub(crate) fn build_local_movements(db: &Database, limit: i64) -> Vec<MobileMovementDto> {
    let mut list = Vec::new();
    if let Ok(intakes) = db.list_recent_intakes(limit) {
        for r in intakes {
            list.push(MobileMovementDto {
                id: r.id,
                kind: "kirim".to_string(),
                product_id: r.product_id,
                product_name: r.product_name,
                barcode: r.barcode,
                qty_delta: r.total_base_qty,
                total_uzs: r.total_cost,
                note: if r.notes.is_empty() {
                    format!("Ta'minotchi: {}", r.supplier_name)
                } else {
                    r.notes
                },
                actor: r.created_by,
                created_at: r.created_at,
            });
        }
    }
    let _ = db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT w.id, w.product_id, w.product_name, COALESCE(p.barcode, ''),
                    w.qty_base, w.total_loss, w.reason, w.created_by, w.created_at
             FROM stock_writeoffs w
             LEFT JOIN products p ON p.id = w.product_id
             ORDER BY w.created_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit], |r| {
            Ok(MobileMovementDto {
                id: r.get(0)?,
                kind: "spisaniye".to_string(),
                product_id: r.get(1)?,
                product_name: r.get(2)?,
                barcode: r.get(3)?,
                qty_delta: -(r.get::<_, i64>(4)?),
                total_uzs: r.get(5)?,
                note: r.get(6)?,
                actor: r.get(7)?,
                created_at: r.get(8)?,
            })
        })?;
        for item in rows.flatten() {
            list.push(item);
        }
        Ok(())
    });
    list.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    list.truncate(limit as usize);
    list
}
