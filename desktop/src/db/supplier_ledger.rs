//! The supplier's ledger as the owner reads it (board O5): one line per delivery with the REAL invoice total and
//! the amount paid for it, and one line per money movement (payment, manual debt, advance).
//!
//! Deliveries come from `stock_intakes` (`total_cost`, `paid_uzs`), not from the debt delta that
//! `supplier_transactions` keeps. The ledger lines `record_intake` writes next to every intake
//! (`tx_type = 'intake'`, or the "Kirim to'liq to'landi" payment of a fully paid one) are therefore left out, so
//! nothing is counted twice.
use super::*;
use rusqlite::params;

/// Lines of one `record_intake_batch` are written within milliseconds; a gap longer than this starts a new delivery.
const SAME_DELIVERY_SECS: i64 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedgerKind {
    /// A delivery of `products` different goods.
    Delivery { products: i64 },
    Payment,
    Debt,
    Advance,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerLine {
    pub created_at: String,
    pub kind: LedgerKind,
    /// Delivery: the product name when there is one, otherwise the note of a money movement.
    pub label: String,
    /// Invoice total (deliveries) or the debt added (manual debt); `None` where the board shows a dash.
    pub sum_uzs: Option<i64>,
    /// Money paid for it; `None` for a manual debt.
    pub paid_uzs: Option<i64>,
}

fn parse_secs(iso: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(iso).ok().map(|d| d.timestamp())
}

impl Database {
    /// Newest first, at most `limit` lines.
    pub fn list_supplier_ledger(&self, supplier_id: &str, limit: usize) -> DbResult<Vec<LedgerLine>> {
        self.with_conn(|conn| {
            let mut lines: Vec<LedgerLine> = Vec::new();

            // Deliveries, oldest first so that consecutive lines of one partiya fold together.
            let mut stmt = conn.prepare(
                "SELECT created_at, created_by, product_name, total_cost, paid_uzs
                 FROM stock_intakes WHERE supplier_id = ?1 AND total_cost > 0
                 ORDER BY created_at ASC, rowid ASC",
            )?;
            let intakes = stmt
                .query_map(params![supplier_id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut last: Option<(String, String)> = None; // (created_by, created_at of the previous line)
            for (at, by, name, total, paid) in intakes {
                let joins = match (&last, parse_secs(&at)) {
                    (Some((prev_by, prev_at)), Some(now)) => {
                        *prev_by == by && parse_secs(prev_at).is_some_and(|p| (now - p).abs() <= SAME_DELIVERY_SECS)
                    }
                    _ => false,
                };
                if let (true, Some(cur)) = (joins, lines.iter_mut().rev().find(|l| matches!(l.kind, LedgerKind::Delivery { .. }))) {
                    if let LedgerKind::Delivery { products } = &mut cur.kind {
                        *products += 1;
                    }
                    cur.sum_uzs = Some(cur.sum_uzs.unwrap_or(0).saturating_add(total));
                    cur.paid_uzs = Some(cur.paid_uzs.unwrap_or(0).saturating_add(paid));
                    cur.label.clear();
                    cur.created_at = at.clone();
                } else {
                    lines.push(LedgerLine {
                        created_at: at.clone(),
                        kind: LedgerKind::Delivery { products: 1 },
                        label: name,
                        sum_uzs: Some(total),
                        paid_uzs: Some(paid),
                    });
                }
                last = Some((by, at));
            }

            // Money movements that are not the by-product of an intake.
            let mut stmt = conn.prepare(
                "SELECT created_at, tx_type, amount_uzs, note FROM supplier_transactions
                 WHERE supplier_id = ?1 AND tx_type <> 'intake' AND note NOT LIKE 'Kirim to''liq to''landi:%'",
            )?;
            let moves = stmt
                .query_map(params![supplier_id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            for (at, kind, amount, note) in moves {
                let (kind, sum, paid) = match kind.as_str() {
                    "debt" => (LedgerKind::Debt, Some(amount), None),
                    "advance" => (LedgerKind::Advance, None, Some(amount)),
                    _ => (LedgerKind::Payment, None, Some(amount)),
                };
                lines.push(LedgerLine { created_at: at, kind, label: note, sum_uzs: sum, paid_uzs: paid });
            }

            lines.sort_by(|a, b| b.created_at.cmp(&a.created_at));
            lines.truncate(limit);
            Ok(lines)
        })
    }
}
