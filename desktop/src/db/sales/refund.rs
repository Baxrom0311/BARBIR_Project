//! Sales: refund (moved out of db/sales.rs, no behaviour change).
#![allow(unused_imports)]
use super::*;

impl Database {
    /// Processes a full receipt refund (Vozvrat): restores stock in `dona` and records refund sale + outbox.
    pub fn refund_sale(&self, original_sale_id: &str, cashier_name: &str) -> DbResult<SaleRecord> {
        self.refund_sale_split(original_sale_id, cashier_name, None)
    }

    /// Full refund where the cashier decides how the money goes back. `None` = give back the way it was paid
    /// (the nasiya part reduces the customer's debt; anything the debt can no longer absorb is paid out in cash).
    /// `Some(split)` must add up to the receipt total and may only use the channels of the sale: its `debt` part must
    /// equal what the customer still owes of the original nasiya part (never more than the receipt had), the card
    /// part cannot exceed the card payment, the cash part cannot exceed the cash payment plus the nasiya that could
    /// not be cancelled.
    pub fn refund_sale_split(
        &self,
        original_sale_id: &str,
        cashier_name: &str,
        split: Option<RefundSplit>,
    ) -> DbResult<SaleRecord> {
        self.refund_sale_in_shift(original_sale_id, cashier_name, split, None)
    }

    /// Same as [`refund_sale_split`], but the refund (and the cash that leaves the drawer) is booked into the
    /// given OPEN shift: the cashier who handles the refund pays it, whoever sold the goods.
    /// `None` keeps the old behaviour (the most recently opened shift).
    pub fn refund_sale_in_shift(
        &self,
        original_sale_id: &str,
        cashier_name: &str,
        split: Option<RefundSplit>,
        target_shift: Option<&str>,
    ) -> DbResult<SaleRecord> {
        self.refund_sale_approved(original_sale_id, cashier_name, split, target_shift, None)
    }

    /// Same as [`refund_sale_in_shift`]; `approved_by` is the name of the owner who allowed the refund (stored with
    /// the refund and sent in its sync payload as the optional `approved_by`).
    pub fn refund_sale_approved(
        &self,
        original_sale_id: &str,
        cashier_name: &str,
        split: Option<RefundSplit>,
        target_shift: Option<&str>,
        approved_by: Option<&str>,
    ) -> DbResult<SaleRecord> {
        let approver = approved_by.map(str::trim).filter(|n| !n.is_empty()).unwrap_or("").to_string();
        let now = now_iso();
        let refund_id = new_id();

        self.with_conn(|conn| {
            let tx = conn.transaction()?;

            let already_refunded: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sales WHERE refund_of_sale_id = ?1)",
                params![original_sale_id],
                |r| r.get(0),
            )?;
            if already_refunded {
                return Err(DbError::Validation("Bu chek allaqachon qaytarilgan".into()));
            }

            let (orig_shift_id, total_uzs, total_cost_uzs, net_profit_uzs, o_cash, o_card, o_debt): (
                String,
                i64,
                i64,
                i64,
                i64,
                i64,
                i64,
            ) = tx
                .query_row(
                    "SELECT shift_id, total_uzs, total_cost_uzs, net_profit_uzs, cash_uzs, card_uzs, debt_uzs
                     FROM sales WHERE id = ?1 AND is_refund = 0",
                    params![original_sale_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
                )
                .optional()?
                .ok_or_else(|| DbError::NotFound("Chek topilmadi".into()))?;

            // Attribute refund to the currently OPEN shift so closed historical Z-reports are never mutated
            // and today's cash drawer expected_cash stays accurate.
            // With no open shift we refuse instead of falling back to the original (possibly already
            // Z-printed and synced) shift: that would silently change a closed report.
            let _ = &orig_shift_id;
            let target_shift_id: String = tx
                .query_row(
                    "SELECT id FROM shifts WHERE status = 'open' AND (?1 IS NULL OR id = ?1)
                     ORDER BY opened_at DESC LIMIT 1",
                    params![target_shift],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or_else(|| {
                    DbError::Validation("Smena ochiq emas — qaytarish uchun avval smenani oching".into())
                })?;

            // How the money goes back: (cash, card, debt-reversal) before checking the customer's current debt.
            let (mut r_cash, r_card, mut r_debt) = match split {
                None => (o_cash, o_card, o_debt),
                Some(sp) => {
                    if sp.cash < 0 || sp.card < 0 || sp.debt < 0 {
                        return Err(DbError::Validation("Qaytarish summasi manfiy bo'lishi mumkin emas".into()));
                    }
                    let sum = sp.cash.saturating_add(sp.card).saturating_add(sp.debt);
                    if sum != total_uzs {
                        return Err(DbError::Validation(format!(
                            "Qaytarish summalari yig'indisi {} so'm bo'lishi kerak (kiritildi: {} so'm)",
                            crate::db::format_uzs(total_uzs),
                            crate::db::format_uzs(sum)
                        )));
                    }
                    if sp.debt > o_debt {
                        return Err(DbError::Validation(format!(
                            "Nasiyadan qaytariladigan qism {} so'mdan oshmasligi kerak (chekdagi nasiya)",
                            crate::db::format_uzs(o_debt)
                        )));
                    }
                    // Money can only go back through the channels the sale used: the card part to the card
                    // (never more than was charged to it), cash only up to what was paid in cash plus the nasiya
                    // the customer could no longer be credited for (checked below).
                    if sp.card > o_card {
                        return Err(DbError::Validation(format!(
                            "Kartaga qaytariladigan summa chekdagi karta to'lovidan ({} so'm) oshmasligi kerak",
                            crate::db::format_uzs(o_card)
                        )));
                    }
                    let cash_allowed = o_cash.saturating_add(o_debt - sp.debt);
                    if sp.cash > cash_allowed {
                        return Err(DbError::Validation(format!(
                            "Naqd qaytariladigan summa chekdagi naqd to'lovdan ({} so'm) oshmasligi kerak: nasiya va karta qismini naqd qilib bo'lmaydi",
                            crate::db::format_uzs(cash_allowed)
                        )));
                    }
                    (sp.cash, sp.card, sp.debt)
                }
            };
            // The nasiya part can only reduce a debt that still exists.
            let linked_cust: Option<String> = if o_debt > 0 {
                tx.query_row(
                    "SELECT customer_id FROM customer_debt_txs WHERE sale_id = ?1 AND tx_type = 'debt' LIMIT 1",
                    params![original_sale_id],
                    |r| r.get(0),
                )
                .optional()?
            } else {
                None
            };
            let cust_old_debt: i64 = match &linked_cust {
                Some(cid) => tx
                    .query_row("SELECT debt_uzs FROM customers WHERE id = ?1", params![cid], |r| r.get(0))
                    .unwrap_or(0),
                None => 0,
            };
            let reversible = cust_old_debt.min(r_debt).max(0);
            // A cashier-chosen split must still cancel as much nasiya as the customer owes (never less, so a
            // nasiya receipt cannot be paid out in cash while the debt stays).
            if split.is_some() && r_debt < cust_old_debt.min(o_debt).max(0) {
                return Err(DbError::Validation(format!(
                    "Nasiya qismi mijozning qarzini kamaytirishi kerak: kamida {} so'm nasiyadan qaytariladi",
                    crate::db::format_uzs(cust_old_debt.min(o_debt))
                )));
            }
            if r_debt > reversible {
                if split.is_some() {
                    return Err(DbError::Validation(format!(
                        "Mijozning hozirgi qarzi {} so'm: shuncha nasiyani kamaytirib bo'lmaydi. Qolganini naqd yoki karta qilib qaytaring",
                        crate::db::format_uzs(cust_old_debt)
                    )));
                }
                r_cash = r_cash.saturating_add(r_debt - reversible);
                r_debt = reversible;
            }
            let refund_pay = ResolvedPayment { cash: -r_cash, card: -r_card, debt: -r_debt, paid: -total_uzs, change: 0 };
            let payment_str = refund_pay.dominant().as_str();

            let mut stmt = tx.prepare(
                "SELECT product_id, product_name, barcode, sold_as_pack, pack_qty,
                        input_qty, base_qty, unit_price, unit_cost, line_total, line_profit, marking_code, is_weighed,
                        COALESCE((SELECT p.unit FROM products p WHERE p.id = sale_items.product_id), ''),
                        stock_moved, variant_id, variant_label, discount_uzs, discount_name
                 FROM sale_items WHERE sale_id = ?1",
            )?;
            // `orig_moved[i]`: the sale moved stock for line i (`sale_items.stock_moved`). The refund gives stock back
            // exactly for those lines, so sold -5 / refunded +5 always nets to zero, whatever `track_stock` or the
            // cafe features are now.
            let (orig_items, orig_moved): (Vec<SaleItemRecord>, Vec<bool>) = stmt
                .query_map(params![original_sale_id], |r| {
                    let item = SaleItemRecord {
                        id: new_id(),
                        sale_id: refund_id.clone(),
                        product_id: r.get(0)?,
                        product_name: r.get(1)?,
                        barcode: r.get(2)?,
                        sold_as_pack: r.get::<_, i64>(3)? != 0,
                        pack_qty: r.get(4)?,
                        input_qty: r.get(5)?,
                        base_qty: r.get(6)?,
                        unit_price: r.get(7)?,
                        unit_cost: r.get(8)?,
                        line_total: -r.get::<_, i64>(9)?,
                        line_profit: -r.get::<_, i64>(10)?,
                        marking_code: r.get(11)?,
                        is_weighed: r.get::<_, i64>(12)? != 0,
                        unit: r.get(13)?,
                        extra: SaleItemExtra {
                            variant_id: Some(r.get::<_, String>(15)?).filter(|v| !v.is_empty()),
                            variant_label: r.get(16)?,
                            discount_uzs: -r.get::<_, i64>(17)?,
                            discount_name: r.get(18)?,
                        },
                    };
                    Ok((item, r.get::<_, i64>(14)? != 0))
                })?
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .unzip();
            drop(stmt);

            let receipt_number: i64 = tx.query_row(
                "SELECT COALESCE(MAX(receipt_number), 0) + 1 FROM sales",
                [],
                |r| r.get(0),
            )?;

            let kassa_no = crate::db::remote::kassa_no_conn(&tx);
            tx.execute(
                "INSERT INTO sales (
                    id, receipt_number, shift_id, cashier_name, payment_method,
                    customer_name, subtotal_uzs, discount_uzs, total_uzs, paid_uzs,
                    change_uzs, total_cost_uzs, net_profit_uzs, is_refund, refund_of_sale_id, created_at, kassa_no,
                    cash_uzs, card_uzs, debt_uzs, approved_by
                ) VALUES (?1, ?2, ?3, ?4, ?5, '', ?6, 0, ?6, ?6, 0, ?7, ?8, 1, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                params![
                    refund_id,
                    receipt_number,
                    target_shift_id,
                    cashier_name,
                    payment_str,
                    -total_uzs,
                    -total_cost_uzs,
                    -net_profit_uzs,
                    original_sale_id,
                    now,
                    kassa_no,
                    refund_pay.cash,
                    refund_pay.card,
                    refund_pay.debt,
                    approver,
                ],
            )?;

            for (item, &moved) in orig_items.iter().zip(orig_moved.iter()) {
                tx.execute(
                    "INSERT INTO sale_items (
                        id, sale_id, product_id, product_name, barcode, sold_as_pack,
                        pack_qty, input_qty, base_qty, unit_price, unit_cost,
                        line_total, line_profit, marking_code, is_weighed, stock_moved,
                        variant_id, variant_label, discount_uzs, discount_name
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
                    params![
                        item.id,
                        item.sale_id,
                        item.product_id,
                        item.product_name,
                        item.barcode,
                        if item.sold_as_pack { 1 } else { 0 },
                        item.pack_qty,
                        item.input_qty,
                        item.base_qty,
                        item.unit_price,
                        item.unit_cost,
                        item.line_total,
                        item.line_profit,
                        item.marking_code,
                        i64::from(item.is_weighed),
                        i64::from(moved),
                        item.extra.variant_id.clone().unwrap_or_default(),
                        item.extra.variant_label,
                        item.extra.discount_uzs,
                        item.extra.discount_name,
                    ],
                )?;
                if moved {
                    tx.execute(
                        "UPDATE products SET stock_qty = stock_qty + ?1 WHERE id = ?2",
                        params![item.base_qty, item.product_id],
                    )?;
                    if let Some(vid) = &item.extra.variant_id {
                        crate::db::variants::add_variant_stock(&tx, vid, item.base_qty)?;
                    }
                }
                if let Some(code) = &item.marking_code {
                    tx.execute(
                        "DELETE FROM sold_markings WHERE marking_code = ?1",
                        params![code],
                    )?;
                    tx.execute("DELETE FROM remote_markings WHERE marking_code = ?1", params![code])?;
                }
            }

            // The nasiya part reduces the customer's debt (ledger entry + customer row).
            if let (Some(cid), true) = (linked_cust.as_ref(), r_debt > 0) {
                let new_debt = (cust_old_debt - r_debt).max(0);
                tx.execute(
                    "UPDATE customers SET debt_uzs = ?1, updated_at = ?2 WHERE id = ?3",
                    params![new_debt, now, cid],
                )?;
                let rev_tx_id = new_id();
                tx.execute(
                    "INSERT INTO customer_debt_txs (
                        id, customer_id, sale_id, receipt_number, tx_type, payment_method,
                        amount_uzs, balance_after_uzs, note, created_by, created_at
                     ) VALUES (?1, ?2, ?3, ?4, 'payment', 'debt', ?5, ?6, ?7, ?8, ?9)",
                    params![
                        rev_tx_id,
                        cid,
                        refund_id,
                        receipt_number,
                        r_debt,
                        new_debt,
                        format!("Vozvrat chek #{receipt_number}"),
                        cashier_name,
                        now,
                    ],
                )?;
                let cust_name: String = tx.query_row(
                    "SELECT full_name FROM customers WHERE id = ?1",
                    params![cid],
                    |r| r.get(0),
                )?;
                crate::db::customers::enqueue_customer_debt_tx(
                    &tx,
                    &crate::db::customers::CustomerDebtTx {
                        id: rev_tx_id.clone(),
                        customer_id: cid.clone(),
                        customer_name: cust_name,
                        sale_id: Some(refund_id.clone()),
                        receipt_number: Some(receipt_number),
                        tx_type: "payment".to_string(),
                        payment_method: "debt".to_string(),
                        amount_uzs: r_debt,
                        balance_after_uzs: new_debt,
                        note: format!("Vozvrat chek #{receipt_number}"),
                        created_by: cashier_name.to_string(),
                        created_at: now.clone(),
                    },
                )?;
            }
            // Only the cash part leaves the drawer.
            let cash_sub = r_cash;

            tx.execute(
                "UPDATE shifts SET
                    total_refunds = total_refunds + ?1,
                    expected_cash = expected_cash - ?2,
                    net_profit = net_profit - ?3
                 WHERE id = ?4",
                params![total_uzs, cash_sub, net_profit_uzs, target_shift_id],
            )?;

            // Cafe texnik karta: ingredients deducted by the sale go back (no-op without recipe usage rows).
            crate::cafe::recipes::refund_tx(&tx, original_sale_id, &refund_id, cashier_name, &now);
            // Cafe kombo: stock-tracked components deducted by the sale go back (no-op without combo usage rows).
            crate::cafe::combos::refund_tx(&tx, original_sale_id, &refund_id, cashier_name, &now)?;
            // Cafe bonus: the earn and the spend of the sale are reversed (no-op without loyalty entries).
            crate::cafe::loyalty::refund_tx(&tx, original_sale_id, &now)?;
            // A refunded delivery order is cancelled (no-op for other sales).
            crate::cafe::delivery::refund_tx(&tx, original_sale_id, &now)?;

            let pm = refund_pay.dominant();
            // Wholesale: the refund keeps the price list snapshot of the sale it reverses.
            let (price_list_id, price_list_name) = crate::wholesale::copy_sale_list_tx(&tx, original_sale_id, &refund_id)?;

            let record = SaleRecord {
                id: refund_id.clone(),
                receipt_number,
                shift_id: target_shift_id,
                cashier_name: cashier_name.to_string(),
                payment_method: pm,
                customer_name: String::new(),
                subtotal_uzs: -total_uzs,
                discount_uzs: 0,
                total_uzs: -total_uzs,
                paid_uzs: -total_uzs,
                change_uzs: 0,
                cash_uzs: refund_pay.cash,
                card_uzs: refund_pay.card,
                debt_uzs: refund_pay.debt,
                total_cost_uzs: -total_cost_uzs,
                net_profit_uzs: -net_profit_uzs,
                is_refund: true,
                created_at: now,
                items: orig_items,
                kassa_no,
                cafe: None,
                exchange_id: None,
                price_list_id,
                price_list_name,
            };

            // Only a cafe sale's refund names the sale it reverses (cafe analytics on the server); a shop refund
            // payload stays exactly as before.
            let is_cafe_sale: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM cafe_orders WHERE sale_id = ?1)",
                params![original_sale_id],
                |r| r.get(0),
            )?;
            let refund_of = if is_cafe_sale { Some(original_sale_id) } else { None };
            crate::db::remote::enqueue_refund_linked(&tx, &record, Some(approver.as_str()), refund_of)?;
            tx.commit()?;
            Ok(record)
        })
    }
}
