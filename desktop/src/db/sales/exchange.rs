//! Almashtirish (module `exchange`): the customer brings back some lines of a receipt and takes other goods. One
//! transaction records a REFUND of the returned lines and a NEW SALE of the new goods; both carry the same
//! `exchange_id` (sync payload + `sales.exchange_id`), the refund also names the receipt it reverses.
//!
//! Money: the refund is settled in cash and the new sale is paid in cash (minus the card part), so the drawer only
//! moves by the difference: the customer pays `new - returned` when positive (cash or card), or gets the difference
//! back in cash when negative. A receipt with a nasiya part cannot be exchanged (the debt would turn into cash), and
//! like a refund, a receipt can only be reversed once.
use super::checkout::sale_in_tx;
use super::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExchangeInput {
    pub original_sale_id: String,
    /// `sale_items.id` of the lines that come back (whole lines).
    pub return_item_ids: Vec<String>,
    /// The new goods (like a checkout; variants allowed).
    pub new_items: Vec<CheckoutItemInput>,
    /// The OPEN shift that books both receipts.
    pub shift_id: String,
    pub cashier_name: String,
    /// The customer pays a positive difference by card (else cash). A negative difference is always cash.
    pub pay_by_card: bool,
    /// The owner who approved the exchange (same rule as a refund).
    pub approved_by: Option<String>,
    /// The owner allowed taking stock below zero (same rule as a sale).
    pub allow_oversell: bool,
}

#[derive(Debug, Clone)]
pub struct ExchangeResult {
    pub exchange_id: String,
    pub refund: SaleRecord,
    pub sale: SaleRecord,
    /// `new total - returned total`: > 0 the customer paid it, < 0 the customer got it back (cash).
    pub difference: i64,
}

/// Money of returned lines: their line totals minus their share of the receipt discount (rounded down, so the
/// shop never pays back more than was paid).
pub fn prorated_refund(lines_total: i64, receipt_subtotal: i64, receipt_discount: i64) -> i64 {
    if lines_total <= 0 {
        return 0;
    }
    if receipt_subtotal <= 0 || receipt_discount <= 0 {
        return lines_total;
    }
    let share = i128::from(receipt_discount) * i128::from(lines_total);
    // ceil(share / subtotal): the discount share is rounded UP, the money back DOWN.
    let sub = i128::from(receipt_subtotal);
    let disc = (share + sub - 1) / sub;
    (i128::from(lines_total) - disc).clamp(0, i128::from(lines_total)) as i64
}

/// `(card part of the new sale, difference)`: a positive difference paid by card goes to the card, anything else
/// is cash.
pub fn exchange_difference(new_total: i64, returned_total: i64, pay_by_card: bool) -> (i64, i64) {
    let diff = new_total - returned_total;
    let card = if pay_by_card && diff > 0 { diff } else { 0 };
    (card, diff)
}

impl Database {
    /// Records an exchange atomically (see the module docs). Nothing is written when anything fails.
    pub fn complete_exchange(&self, input: ExchangeInput) -> DbResult<ExchangeResult> {
        #[cfg(not(test))]
        if !crate::license::sales_allowed() || !crate::license::current_state(self).allows_sales() {
            return Err(DbError::Validation(
                "Litsenziya yoki sinov muddati tugagan. Savdo uchun litsenziya kalitini kiriting.".into(),
            ));
        }
        let enforce_marking = self.marking_enforced();
        let exchange_id = new_id();
        self.with_conn(|conn| {
            // 1) A dry run (rolled back) tells the new total after variants / seasonal discounts, so the card part
            //    of the real sale is exact.
            let (card, diff) = {
                let probe = conn.transaction()?;
                let (refund, sale) = exchange_in_tx(&probe, &input, &exchange_id, enforce_marking, 0)?;
                probe.rollback()?;
                exchange_difference(sale.total_uzs, refund.total_uzs.abs(), input.pay_by_card)
            };
            // 2) The real thing.
            let tx = conn.transaction()?;
            let (refund, sale) = exchange_in_tx(&tx, &input, &exchange_id, enforce_marking, card)?;
            tx.commit()?;
            Ok(ExchangeResult { exchange_id: exchange_id.clone(), refund, sale, difference: diff })
        })
    }

    /// Lines of a receipt that an exchange may return: `(sale_item id, name, qty label, line total)`.
    pub fn exchange_lines(&self, sale_id: &str) -> DbResult<Vec<(String, String, String, i64)>> {
        let Some(sale) = self.get_sale_with_items(sale_id)? else {
            return Err(DbError::NotFound("Chek topilmadi".into()));
        };
        Ok(sale.items.iter().map(|i| (i.id.clone(), i.product_name.clone(), i.qty_label(), i.line_total)).collect())
    }
}

fn exchange_in_tx(
    tx: &rusqlite::Transaction<'_>,
    input: &ExchangeInput,
    exchange_id: &str,
    enforce_marking: bool,
    card: i64,
) -> DbResult<(SaleRecord, SaleRecord)> {
    if input.new_items.is_empty() {
        return Err(DbError::Validation("Almashtirish uchun yangi tovar qo'shing".into()));
    }
    let approver = input.approved_by.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("").to_string();
    let refund = partial_refund_in_tx(tx, input, exchange_id, &approver)?;
    let sale_input = CheckoutInput {
        split: Some(PaymentSplit { cash_tendered: 0, card, debt: 0 }),
        shift_id: input.shift_id.clone(),
        cashier_name: input.cashier_name.clone(),
        payment_method: PaymentMethod::Cash,
        customer_name: String::new(),
        customer_phone: String::new(),
        discount_uzs: 0,
        paid_uzs: 0,
        items: input.new_items.clone(),
        cafe: None,
        // Wholesale: the new goods keep the price list of the receipt they replace (if it still exists).
        price_list_id: crate::wholesale::exchange_list_id(tx, input.original_sale_id.trim()),
    };
    let sale = sale_in_tx(
        tx,
        sale_input,
        input.allow_oversell,
        Some(approver.as_str()),
        enforce_marking,
        Some(exchange_id),
    )?;
    Ok((refund, sale))
}

/// The refund half: the chosen lines go back (stock, variant stock, DataMatrix codes), money in cash.
fn partial_refund_in_tx(
    tx: &rusqlite::Transaction<'_>,
    input: &ExchangeInput,
    exchange_id: &str,
    approver: &str,
) -> DbResult<SaleRecord> {
    let orig_id = input.original_sale_id.trim();
    let already: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sales WHERE refund_of_sale_id = ?1)",
        params![orig_id],
        |r| r.get(0),
    )?;
    if already {
        return Err(DbError::Validation("Bu chek allaqachon qaytarilgan yoki almashtirilgan".into()));
    }
    let (subtotal, discount, debt): (i64, i64, i64) = tx
        .query_row(
            "SELECT subtotal_uzs, discount_uzs, debt_uzs FROM sales WHERE id = ?1 AND is_refund = 0",
            params![orig_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound("Chek topilmadi".into()))?;
    if debt != 0 {
        return Err(DbError::Validation("Nasiya chekni almashtirib bo'lmaydi: avval vozvrat qiling".into()));
    }
    let open: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM shifts WHERE id = ?1 AND status = 'open')",
        params![input.shift_id],
        |r| r.get(0),
    )?;
    if !open {
        return Err(DbError::Validation("Smena ochiq emas — almashtirish uchun avval smenani oching".into()));
    }
    let mut wanted: Vec<&str> = input.return_item_ids.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
    wanted.sort_unstable();
    wanted.dedup();
    if wanted.is_empty() {
        return Err(DbError::Validation("Qaytariladigan tovarni tanlang".into()));
    }

    let refund_id = new_id();
    let now = now_iso();
    let mut stmt = tx.prepare(
        "SELECT id, product_id, product_name, barcode, sold_as_pack, pack_qty, input_qty, base_qty, unit_price, unit_cost,
                line_total, line_profit, marking_code, is_weighed,
                COALESCE((SELECT p.unit FROM products p WHERE p.id = sale_items.product_id), ''),
                stock_moved, variant_id, variant_label, discount_uzs, discount_name
         FROM sale_items WHERE sale_id = ?1",
    )?;
    let all: Vec<(String, SaleItemRecord, bool)> = stmt
        .query_map(params![orig_id], |r| {
            let item = SaleItemRecord {
                id: new_id(),
                sale_id: refund_id.clone(),
                product_id: r.get(1)?,
                product_name: r.get(2)?,
                barcode: r.get(3)?,
                sold_as_pack: r.get::<_, i64>(4)? != 0,
                pack_qty: r.get(5)?,
                input_qty: r.get(6)?,
                base_qty: r.get(7)?,
                unit_price: r.get(8)?,
                unit_cost: r.get(9)?,
                line_total: -r.get::<_, i64>(10)?,
                line_profit: -r.get::<_, i64>(11)?,
                marking_code: r.get(12)?,
                is_weighed: r.get::<_, i64>(13)? != 0,
                unit: r.get(14)?,
                extra: SaleItemExtra {
                    variant_id: Some(r.get::<_, String>(16)?).filter(|v| !v.is_empty()),
                    variant_label: r.get(17)?,
                    discount_uzs: -r.get::<_, i64>(18)?,
                    discount_name: r.get(19)?,
                },
            };
            Ok((r.get::<_, String>(0)?, item, r.get::<_, i64>(15)? != 0))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    let chosen: Vec<(SaleItemRecord, bool)> =
        all.into_iter().filter(|(id, _, _)| wanted.contains(&id.as_str())).map(|(_, i, m)| (i, m)).collect();
    if chosen.len() != wanted.len() {
        return Err(DbError::Validation("Tanlangan qator bu chekda yo'q".into()));
    }

    let lines_total: i64 = chosen.iter().map(|(i, _)| -i.line_total).sum();
    let lines_cost: i64 = chosen.iter().map(|(i, _)| -(i.line_total - i.line_profit)).sum();
    let refund_total = prorated_refund(lines_total, subtotal, discount);
    let refund_profit = refund_total - lines_cost;
    let receipt_number: i64 = tx.query_row("SELECT COALESCE(MAX(receipt_number), 0) + 1 FROM sales", [], |r| r.get(0))?;
    let kassa_no = crate::db::remote::kassa_no_conn(tx);

    tx.execute(
        "INSERT INTO sales (
            id, receipt_number, shift_id, cashier_name, payment_method,
            customer_name, subtotal_uzs, discount_uzs, total_uzs, paid_uzs,
            change_uzs, total_cost_uzs, net_profit_uzs, is_refund, refund_of_sale_id, created_at, kassa_no,
            cash_uzs, card_uzs, debt_uzs, approved_by, exchange_id
        ) VALUES (?1, ?2, ?3, ?4, 'cash', '', ?5, ?6, ?7, ?7, 0, ?8, ?9, 1, ?10, ?11, ?12, ?7, 0, 0, ?13, ?14)",
        params![
            refund_id,
            receipt_number,
            input.shift_id,
            input.cashier_name,
            -lines_total,
            -(lines_total - refund_total),
            -refund_total,
            -lines_cost,
            -refund_profit,
            orig_id,
            now,
            kassa_no,
            approver,
            exchange_id,
        ],
    )?;
    for (item, moved) in &chosen {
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
                i64::from(item.sold_as_pack),
                item.pack_qty,
                item.input_qty,
                item.base_qty,
                item.unit_price,
                item.unit_cost,
                item.line_total,
                item.line_profit,
                item.marking_code,
                i64::from(item.is_weighed),
                i64::from(*moved),
                item.extra.variant_id.clone().unwrap_or_default(),
                item.extra.variant_label,
                item.extra.discount_uzs,
                item.extra.discount_name,
            ],
        )?;
        if *moved {
            tx.execute(
                "UPDATE products SET stock_qty = stock_qty + ?1 WHERE id = ?2",
                params![item.base_qty, item.product_id],
            )?;
            if let Some(vid) = &item.extra.variant_id {
                crate::db::variants::add_variant_stock(tx, vid, item.base_qty)?;
            }
        }
        if let Some(code) = &item.marking_code {
            tx.execute("DELETE FROM sold_markings WHERE marking_code = ?1", params![code])?;
            tx.execute("DELETE FROM remote_markings WHERE marking_code = ?1", params![code])?;
        }
    }
    tx.execute(
        "UPDATE shifts SET
            total_refunds = total_refunds + ?1,
            expected_cash = expected_cash - ?1,
            net_profit = net_profit - ?2
         WHERE id = ?3",
        params![refund_total, refund_profit, input.shift_id],
    )?;

    // Wholesale: the refund half keeps the price list snapshot of the receipt it reverses.
    let (price_list_id, price_list_name) = crate::wholesale::copy_sale_list_tx(tx, orig_id, &refund_id)?;
    let record = SaleRecord {
        id: refund_id,
        receipt_number,
        shift_id: input.shift_id.clone(),
        cashier_name: input.cashier_name.clone(),
        payment_method: PaymentMethod::Cash,
        customer_name: String::new(),
        subtotal_uzs: -lines_total,
        discount_uzs: -(lines_total - refund_total),
        total_uzs: -refund_total,
        paid_uzs: -refund_total,
        change_uzs: 0,
        cash_uzs: -refund_total,
        card_uzs: 0,
        debt_uzs: 0,
        total_cost_uzs: -lines_cost,
        net_profit_uzs: -refund_profit,
        is_refund: true,
        created_at: now,
        items: chosen.into_iter().map(|(i, _)| i).collect(),
        kassa_no,
        cafe: None,
        exchange_id: Some(exchange_id.to_string()),
        price_list_id,
        price_list_name,
    };
    crate::db::remote::enqueue_refund_linked(tx, &record, Some(approver), Some(orig_id))?;
    Ok(record)
}
