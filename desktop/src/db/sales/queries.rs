//! Sales: queries (moved out of db/sales.rs, no behaviour change).
#![allow(unused_imports)]
use super::*;

impl Database {
    pub fn list_closed_shifts(&self, limit: i64) -> DbResult<Vec<Shift>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                &format!(
                "SELECT {SHIFT_COLS} FROM shifts
                 WHERE status = 'closed'
                 ORDER BY shift_number DESC, closed_at DESC
                 LIMIT ?1"
            ),
            )?;
            let rows = stmt
                .query_map(params![limit.max(1)], shift_from_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// `true` when a refund of this receipt already exists (the same check the refund itself makes).
    pub fn sale_already_refunded(&self, sale_id: &str) -> DbResult<bool> {
        self.with_conn(|conn| {
            let refunded: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sales WHERE refund_of_sale_id = ?1)",
                params![sale_id],
                |r| r.get(0),
            )?;
            Ok(refunded)
        })
    }

    pub fn get_sale_with_items(&self, sale_id: &str) -> DbResult<Option<SaleRecord>> {
        self.with_conn(|conn| {
            let mut sale_opt = conn
                .query_row(
                    "SELECT id, receipt_number, shift_id, cashier_name, payment_method,
                            customer_name, subtotal_uzs, discount_uzs, total_uzs, paid_uzs,
                            change_uzs, total_cost_uzs, net_profit_uzs, is_refund, created_at, kassa_no,
                            cash_uzs, card_uzs, debt_uzs, exchange_id
                     FROM sales
                     WHERE id = ?1",
                    params![sale_id],
                    |r| {
                        let pm_str: String = r.get(4)?;
                        let pm = match pm_str.as_str() {
                            "card" => PaymentMethod::Card,
                            "debt" => PaymentMethod::Debt,
                            _ => PaymentMethod::Cash,
                        };
                        Ok(SaleRecord {
                            id: r.get(0)?,
                            receipt_number: r.get(1)?,
                            shift_id: r.get(2)?,
                            cashier_name: r.get(3)?,
                            payment_method: pm,
                            customer_name: r.get(5)?,
                            subtotal_uzs: r.get(6)?,
                            discount_uzs: r.get(7)?,
                            total_uzs: r.get(8)?,
                            paid_uzs: r.get(9)?,
                            change_uzs: r.get(10)?,
                            total_cost_uzs: r.get(11)?,
                            net_profit_uzs: r.get(12)?,
                            is_refund: r.get::<_, i64>(13)? != 0,
                            created_at: r.get(14)?,
                            items: Vec::new(),
                            kassa_no: r.get(15)?,
                            cash_uzs: r.get(16)?,
                            card_uzs: r.get(17)?,
                            debt_uzs: r.get(18)?,
                            cafe: None,
                            exchange_id: Some(r.get::<_, String>(19)?).filter(|e| !e.is_empty()),
                            price_list_id: String::new(),
                            price_list_name: String::new(),
                        })
                    },
                )
                .optional()?;

            if let Some(ref mut sale) = sale_opt {
                let mut stmt = conn.prepare(
                    "SELECT id, sale_id, product_id, product_name, barcode, sold_as_pack,
                            pack_qty, input_qty, base_qty, unit_price, unit_cost,
                            line_total, line_profit, marking_code, is_weighed,
                            COALESCE((SELECT p.unit FROM products p WHERE p.id = sale_items.product_id), ''),
                            variant_id, variant_label, discount_uzs, discount_name
                     FROM sale_items
                     WHERE sale_id = ?1",
                )?;
                let items = stmt
                    .query_map(params![sale_id], |r| {
                        Ok(SaleItemRecord {
                            id: r.get(0)?,
                            sale_id: r.get(1)?,
                            product_id: r.get(2)?,
                            product_name: r.get(3)?,
                            barcode: r.get(4)?,
                            sold_as_pack: r.get::<_, i64>(5)? != 0,
                            pack_qty: r.get(6)?,
                            input_qty: r.get(7)?,
                            base_qty: r.get(8)?,
                            unit_price: r.get(9)?,
                            unit_cost: r.get(10)?,
                            line_total: r.get(11)?,
                            line_profit: r.get(12)?,
                            marking_code: r.get(13)?,
                            is_weighed: r.get::<_, i64>(14)? != 0,
                            unit: r.get(15)?,
                            extra: SaleItemExtra {
                                variant_id: Some(r.get::<_, String>(16)?).filter(|v| !v.is_empty()),
                                variant_label: r.get(17)?,
                                discount_uzs: r.get(18)?,
                                discount_name: r.get(19)?,
                            },
                        })
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                sale.items = items;
                sale.cafe = crate::cafe::orders::order_by_sale_conn(conn, sale_id).unwrap_or(None);
                // Wholesale price list snapshot (receipt reprint); a read error keeps the receipt printable.
                if let Ok(Some((id, name))) = crate::wholesale::sale_list_conn(conn, sale_id) {
                    sale.price_list_id = id;
                    sale.price_list_name = name;
                }
            }
            Ok(sale_opt)
        })
    }

    pub fn list_recent_sales(&self, limit: i64) -> DbResult<Vec<SaleRecord>> {
        self.list_sales_filtered(None, None, "", 1, limit)
    }

    /// Newest-first receipts of the Cheklar / Vozvrat screen. `from` (inclusive) and `to` (exclusive) are UTC RFC3339
    /// bounds of `created_at`; `number_query` is matched against the displayed number (`K1-123`, case-insensitive,
    /// part of it is enough) and `fallback_kassa_no` numbers the rows stored before the kassa number existed.
    pub fn list_sales_filtered(
        &self,
        from: Option<&str>,
        to: Option<&str>,
        number_query: &str,
        fallback_kassa_no: i64,
        limit: i64,
    ) -> DbResult<Vec<SaleRecord>> {
        let q = number_query.trim();
        let pattern = if q.is_empty() { String::new() } else { format!("%{}%", like_escape(q)) };
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, receipt_number, shift_id, cashier_name, payment_method,
                        customer_name, subtotal_uzs, discount_uzs, total_uzs, paid_uzs,
                        change_uzs, total_cost_uzs, net_profit_uzs, is_refund, created_at, kassa_no,
                            cash_uzs, card_uzs, debt_uzs, exchange_id
                 FROM sales
                 WHERE (?1 IS NULL OR created_at >= ?1)
                   AND (?2 IS NULL OR created_at < ?2)
                   AND (?3 = '' OR ('K' || (CASE WHEN kassa_no > 0 THEN kassa_no ELSE ?4 END) || '-' || receipt_number) LIKE ?3 ESCAPE '\\')
                 ORDER BY created_at DESC
                 LIMIT ?5",
            )?;
            let rows = stmt
                .query_map(params![from, to, pattern, fallback_kassa_no, limit.max(1)], |r| {
                    let pm_str: String = r.get(4)?;
                    let pm = match pm_str.as_str() {
                        "card" => PaymentMethod::Card,
                        "debt" => PaymentMethod::Debt,
                        _ => PaymentMethod::Cash,
                    };
                    Ok(SaleRecord {
                        id: r.get(0)?,
                        receipt_number: r.get(1)?,
                        shift_id: r.get(2)?,
                        cashier_name: r.get(3)?,
                        payment_method: pm,
                        customer_name: r.get(5)?,
                        subtotal_uzs: r.get(6)?,
                        discount_uzs: r.get(7)?,
                        total_uzs: r.get(8)?,
                        paid_uzs: r.get(9)?,
                        change_uzs: r.get(10)?,
                        total_cost_uzs: r.get(11)?,
                        net_profit_uzs: r.get(12)?,
                        is_refund: r.get::<_, i64>(13)? != 0,
                        created_at: r.get(14)?,
                        items: Vec::new(),
                        kassa_no: r.get(15)?,
                        cash_uzs: r.get(16)?,
                        card_uzs: r.get(17)?,
                        debt_uzs: r.get(18)?,
                        cafe: None,
                        exchange_id: Some(r.get::<_, String>(19)?).filter(|e| !e.is_empty()),
                        price_list_id: String::new(),
                        price_list_name: String::new(),
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }
}

/// Escapes `%`, `_` and `\` so user text is matched literally inside a LIKE pattern (`ESCAPE '\'`).
fn like_escape(q: &str) -> String {
    let mut out = String::with_capacity(q.len());
    for c in q.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
