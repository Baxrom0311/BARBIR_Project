//! Sales: checkout (moved out of db/sales.rs, no behaviour change).
#![allow(unused_imports)]
use super::*;

fn fmt_stock_qty(unit: &str, qty: i64) -> String {
    if crate::weight::is_measured_unit(unit) {
        crate::weight::format_qty_stock(qty, unit)
    } else {
        format!("{qty} dona")
    }
}

/// Cafe service charge: 0 <= charge <= 30% of the receipt after discount (`base`).
pub(crate) fn validate_service_charge(charge: i64, base: i64) -> DbResult<()> {
    if charge < 0 {
        return Err(DbError::Validation("Xizmat haqi manfiy bo'lishi mumkin emas!".into()));
    }
    let max_pct = i128::from(crate::cafe::features::MAX_SERVICE_CHARGE_PCT);
    if i128::from(charge) * 100 > i128::from(base.max(0)) * max_pct {
        return Err(DbError::Validation(format!(
            "Xizmat haqi ({} so'm) chek summasining {max_pct}% idan oshmasligi kerak!",
            crate::db::format_uzs(charge)
        )));
    }
    Ok(())
}

impl Database {
    /// Executes an atomic checkout transaction:
    /// 1. Verifies DataMatrix uniqueness in `sold_markings`
    /// 2. Snapshots `unit_cost` on every `sale_item`
    /// 3. Deducts `base_qty` (in `dona`) from `products.stock_qty`
    /// 4. Updates active shift running totals
    /// 5. Enqueues `sale` event into `sync_outbox`
    pub fn complete_sale(&self, input: CheckoutInput) -> DbResult<SaleRecord> {
        // Second, independent license gate (the UI callback checks too): new sales need a valid trial/license.
        #[cfg(not(test))]
        if !crate::license::sales_allowed() || !crate::license::current_state(self).allows_sales() {
            return Err(DbError::Validation(
                "Litsenziya yoki sinov muddati tugagan. Savdo uchun litsenziya kalitini kiriting.".into(),
            ));
        }
        self.complete_sale_unchecked(input)
    }

    /// Like [`complete_sale`](Self::complete_sale), but a line may take the stock below zero. The caller must have
    /// asked the OWNER's PIN for this very sale first (the cashier never sells into negative stock alone).
    pub fn complete_sale_oversell_approved(
        &self,
        input: CheckoutInput,
        approved_by: Option<&str>,
    ) -> DbResult<SaleRecord> {
        #[cfg(not(test))]
        if !crate::license::sales_allowed() || !crate::license::current_state(self).allows_sales() {
            return Err(DbError::Validation(
                "Litsenziya yoki sinov muddati tugagan. Savdo uchun litsenziya kalitini kiriting.".into(),
            ));
        }
        self.complete_sale_inner(input, true, approved_by)
    }

    /// The sale itself, without the licence gate (demo data seeding runs before any licence is loaded).
    pub(crate) fn complete_sale_unchecked(&self, input: CheckoutInput) -> DbResult<SaleRecord> {
        self.complete_sale_inner(input, false, None)
    }

    fn complete_sale_inner(
        &self,
        input: CheckoutInput,
        allow_oversell: bool,
        approved_by: Option<&str>,
    ) -> DbResult<SaleRecord> {
        let enforce_marking = self.marking_enforced();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let record = sale_in_tx(&tx, input, allow_oversell, approved_by, enforce_marking, None)?;
            tx.commit()?;
            Ok(record)
        })
    }

    /// Asl Belgisi: marked drinks must carry a scanned DataMatrix code (disable only via settings).
    pub(crate) fn marking_enforced(&self) -> bool {
        self.get_setting("enforce_marking")
            .ok()
            .flatten()
            .map(|v| v.trim() != "false")
            .unwrap_or(true)
    }
}

/// The whole sale inside a transaction owned by the caller (checkout commits it alone; an exchange commits it
/// together with the refund). `exchange_id` links the sale to its exchange (sent in the payload, shown on X/Z).
pub(super) fn sale_in_tx(
    tx: &rusqlite::Transaction<'_>,
    input: CheckoutInput,
    allow_oversell: bool,
    approved_by: Option<&str>,
    enforce_marking: bool,
    exchange_id: Option<&str>,
) -> DbResult<SaleRecord> {
    {
        // The owner who allowed a sale below zero stock (stored with the sale and sent in its sync payload).
        let approver = approved_by.map(str::trim).filter(|n| !n.is_empty()).unwrap_or("").to_string();
        if input.items.is_empty() {
            return Err(DbError::Validation("Savat bo'sh".into()));
        }
        // Any nasiya part (single method or split) needs a named customer.
        let has_debt_part = match input.split {
            Some(sp) => sp.debt > 0,
            None => input.payment_method == PaymentMethod::Debt,
        };
        let clean_cust_name = if has_debt_part {
            crate::validation::validate_entity_name(
                &input.customer_name,
                "Mijoz ismi-familiyasi",
                2,
                80,
            )?
        } else {
            input.customer_name.trim().to_string()
        };
        let clean_cust_phone = crate::validation::validate_uz_phone(&input.customer_phone, false)?;
        if input.discount_uzs < 0 {
            return Err(DbError::Validation(
                "Chegirma manfiy bo'lishi mumkin emas!".into(),
            ));
        }
        let receipt_customer_display = if !clean_cust_name.is_empty() && !clean_cust_phone.is_empty() {
            format!("{clean_cust_name} ({clean_cust_phone})")
        } else {
            clean_cust_name.clone()
        };

        let sale_id = new_id();
        let now = now_iso();
        let exchange_id = exchange_id.map(str::trim).filter(|e| !e.is_empty()).map(str::to_string);

        {
            let receipt_number: i64 = tx.query_row(
                "SELECT COALESCE(MAX(receipt_number), 0) + 1 FROM sales",
                [],
                |r| r.get(0),
            )?;
            let kassa_no = crate::db::remote::kassa_no_conn(&tx);

            let mut subtotal_uzs: i64 = 0;
            let mut total_cost_uzs: i64 = 0;
            let mut sale_items: Vec<SaleItemRecord> = Vec::with_capacity(input.items.len());
            let mut seen_markings: HashSet<String> = HashSet::new();
            let mut stock_demand: HashMap<String, (String, i64, i64)> = HashMap::new();
            // Stock rule (read once): a `track_stock = 0` dish moves no stock only in a cafe with "Qoldiqsiz taomlar"
            // on; in a shop every product moves stock. `stock_moved[i]` = the decision for `sale_items[i]`.
            let cafe_stockless = crate::cafe::menu::cafe_stockless_enabled(&tx);
            let mut stock_moved: Vec<bool> = Vec::with_capacity(input.items.len());
            // Cafe texnik karta (empty unless the `recipes` module is on): portion cost + ingredient deduction.
            let recipes = crate::cafe::recipes::RecipeBook::load_tx(&tx, cafe_stockless);
            // Cafe kombo to'plamlari (empty unless `combos` + the stockless rule are on): one priced line per combo,
            // its components' stock / ingredients deducted below. `combo_components[i]` belongs to `sale_items[i]`.
            let combos = crate::cafe::combos::ComboBook::load_tx(&tx, cafe_stockless);
            let mut combo_sold: Vec<(crate::cafe::combos::ResolvedCombo, i64)> = Vec::new();
            let mut combo_components: Vec<Vec<crate::cafe::combos::ComboComponentLine>> = Vec::with_capacity(input.items.len());
            // Mavsumiy chegirma rules of today (empty unless the `seasonal_discounts` module is on).
            let discount_day = crate::db::discounts::today_tashkent();
            let discount_rules = if crate::modules::module_on_conn(tx, "seasonal_discounts") {
                crate::db::discounts::active_rules_conn(tx, &discount_day)?
            } else {
                Vec::new()
            };
            // Ulgurji narx (module `wholesale`): the chosen list + quantity tiers, resolved here from the database. Inert
            // (no rows read) with the module off; tiers count each product's TOTAL base units on the receipt.
            let product_ids: Vec<String> = input.items.iter().map(|i| i.product_id.clone()).collect();
            let pricing = crate::wholesale::CheckoutPricing::load_tx(tx, &input.price_list_id, &product_ids)?;
            let mut product_qty: HashMap<String, i64> = HashMap::new();
            if pricing.on {
                for item in &input.items {
                    let (pq, weighed): (i64, bool) = tx
                        .query_row("SELECT pack_qty, is_weighed FROM products WHERE id = ?1", params![item.product_id], |r| {
                            Ok((r.get(0)?, r.get::<_, i64>(1)? != 0))
                        })
                        .optional()?
                        .unwrap_or((1, false));
                    // A variant line is always dona (see below), so it never counts as packs.
                    let as_pack = item.sold_as_pack && !weighed && item.variant_id.as_deref().map(str::trim).unwrap_or("").is_empty();
                    let base = if as_pack { item.input_qty.saturating_mul(pq.max(1)) } else { item.input_qty };
                    let e = product_qty.entry(item.product_id.clone()).or_insert(0);
                    *e = e.saturating_add(base.max(0));
                }
            }

            for (item_idx, item) in input.items.iter().enumerate() {
                if item.input_qty <= 0 {
                    return Err(DbError::Validation("Tovar soni musbat bo'lishi kerak".into()));
                }

                // Fetch current active product state & live stock inside transaction
                let (name, barcode, pack_qty, stock_qty, cost_price, sale_price, pack_sale_price, is_marked, is_weighed, unit_raw, track_stock, category): (
                    String,
                    String,
                    i64,
                    i64,
                    i64,
                    i64,
                    Option<i64>,
                    bool,
                    bool,
                    String,
                    bool,
                    String,
                ) = tx
                    .query_row(
                        "SELECT name, barcode, pack_qty, stock_qty, cost_price, sale_price, pack_sale_price, is_marked, is_weighed, unit, track_stock, category
                         FROM products WHERE id = ?1 AND is_active = 1",
                        params![item.product_id],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                                r.get(6)?,
                                r.get::<_, i64>(7)? != 0,
                                r.get::<_, i64>(8)? != 0,
                                r.get(9)?,
                                r.get::<_, i64>(10)? != 0,
                                r.get(11)?,
                            ))
                        },
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound(format!("Tovar faol emas yoki topilmadi: {}", item.product_id)))?;

                // O'lcham / rang varianti: o'z narxi, qoldig'i va shtrix-kodi bilan, doim dona bo'lib sotiladi.
                let variant = match item.variant_id.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                    Some(vid) => Some(
                        crate::db::variants::load_for_sale(tx, vid, &item.product_id)?
                            .ok_or_else(|| DbError::NotFound(format!("Variant faol emas yoki topilmadi: {name}")))?,
                    ),
                    None => None,
                };
                if variant.is_some() && is_weighed {
                    return Err(DbError::Validation(format!("Tarozi tovarining varianti bo'lmaydi: {name}")));
                }
                let (name, barcode, stock_qty, sale_price, pack_sale_price) = match &variant {
                    Some(v) => (
                        crate::db::variants::variant_label(&name, &v.size, &v.color),
                        if v.barcode.is_empty() { barcode } else { v.barcode.clone() },
                        v.stock_qty,
                        v.sale_price.unwrap_or(sale_price),
                        None,
                    ),
                    None => (name, barcode, stock_qty, sale_price, pack_sale_price),
                };
                // Stock is checked per variant (the product row keeps the total of its variants).
                let demand_key = match &variant {
                    Some(v) => format!("variant:{}", v.id),
                    None => item.product_id.clone(),
                };

                // Measured goods (kg / litr / metr): thousandths, never packs; prices are per whole unit.
                let unit_code = crate::weight::unit_of(is_weighed, &unit_raw);
                let sold_as_pack = item.sold_as_pack && !is_weighed && variant.is_none();
                if is_weighed && item.input_qty > crate::weight::MAX_WEIGHT_G {
                    return Err(DbError::Validation(format!("Vazn juda katta: {name}")));
                }
                let pq = if is_weighed { 1 } else { pack_qty.max(1) };
                let base_qty = if sold_as_pack {
                    item.input_qty.saturating_mul(pq)
                } else {
                    item.input_qty
                };

                // Aggregate total base units requested per product across the entire cart
                let entry = stock_demand
                    .entry(demand_key)
                    .or_insert_with(|| (name.clone(), stock_qty, 0));
                entry.2 = entry.2.saturating_add(base_qty);
                // Stockless cafe dishes are sold without stock: no check here, no decrement below.
                let moves_stock = !(cafe_stockless && !track_stock);
                if moves_stock && !allow_oversell && entry.1 <= 0 {
                    return Err(DbError::Validation(format!(
                        "Omborda qoldiq qolmagan: {} (0 {})",
                        entry.0,
                        unit_code
                    )));
                }
                if moves_stock && !allow_oversell && entry.2 > entry.1 {
                    return Err(DbError::Validation(format!(
                        "Omborda yetarli qoldiq yo'q: {} (omborda: {}, so'raldi: {})",
                        entry.0,
                        fmt_stock_qty(unit_code, entry.1),
                        fmt_stock_qty(unit_code, entry.2)
                    )));
                }

                // A combo (stockless combo product sold by the piece): its components are checked like cart lines.
                let combo = if !moves_stock && !sold_as_pack && !is_weighed && !combos.is_empty() {
                    let picks = crate::cafe::combos::picks_for(input.cafe.as_ref(), item_idx, &item.product_id);
                    combos
                        .resolve(&item.product_id, &picks)
                        .map_err(|m| DbError::Validation(format!("«{name}» kombosini sotib bo'lmaydi: {m}")))?
                } else {
                    None
                };
                if let Some(c) = &combo {
                    for comp in c.components.iter().filter(|comp| comp.track_stock) {
                        let need = comp.qty.saturating_mul(base_qty);
                        let e = stock_demand
                            .entry(comp.product_id.clone())
                            .or_insert_with(|| (comp.name.clone(), comp.stock_qty, 0));
                        e.2 = e.2.saturating_add(need);
                        if !allow_oversell && e.1 <= 0 {
                            return Err(DbError::Validation(format!("Omborda qoldiq qolmagan: {} (0 dona)", e.0)));
                        }
                        if !allow_oversell && e.2 > e.1 {
                            return Err(DbError::Validation(format!(
                                "Omborda yetarli qoldiq yo'q: {} (omborda: {}, so'raldi: {})",
                                e.0,
                                fmt_stock_qty("dona", e.1),
                                fmt_stock_qty("dona", e.2)
                            )));
                        }
                    }
                }

                // Retail formula unless the wholesale module prices this product (list price / tier reached).
                // Variant + price list rule: a variant's own price replaces `sale_price` (the BASE price; variant lines
                // are never packs); a price list price / tier set for the PRODUCT then wins over it for every variant
                // (lists price products, not sizes); tiers count all variants of the product together. The seasonal
                // discount below is taken off whatever this resolves to.
                let unit_price = pricing.line_unit_price(
                    &item.product_id,
                    sale_price,
                    pack_sale_price,
                    pq,
                    sold_as_pack,
                    product_qty.get(&item.product_id).copied().unwrap_or(base_qty),
                );
                // Combo: price of the combo product + surcharges of the picked swaps (from the stored definition).
                let unit_price = match &combo {
                    Some(c) => sale_price.saturating_add(c.surcharge()),
                    None => unit_price,
                };
                // Pack lines: price per pack x packs; single / weighed lines: crate::weight handles grams.
                let line_total = if sold_as_pack {
                    unit_price.saturating_mul(item.input_qty)
                } else {
                    crate::weight::line_amount(is_weighed, unit_price, item.input_qty)
                        .ok_or_else(|| DbError::Validation(format!("Summa juda katta: {name}")))?
                };
                if is_weighed && line_total <= 0 {
                    return Err(DbError::Validation(format!(
                        "Summa 0 so'm bo'lib qoldi: {name} — vazn juda kichik yoki narx noto'g'ri"
                    )));
                }
                // Mavsumiy chegirma: the best active rule for this product, as a line discount (receipt shows it).
                let (line_discount, discount_name) =
                    match crate::db::discounts::best_rule(&discount_rules, &item.product_id, &category, &discount_day) {
                        Some(rule) => (crate::db::discounts::line_discount(line_total, rule.percent), rule.name.clone()),
                        None => (0, String::new()),
                    };
                let line_total = line_total - line_discount;
                // A stock-tracked dish is not made from its recipe here (its own stock moves), so its own cost applies.
                let cost_price = if moves_stock {
                    cost_price
                } else {
                    recipes.unit_cost(&item.product_id, is_weighed).unwrap_or(cost_price)
                };
                // Combo: sum of its components' costs (profit stays right whatever the combo price).
                let cost_price = match &combo {
                    Some(c) => c.unit_cost(&recipes),
                    None => cost_price,
                };
                let line_cost = crate::weight::line_amount(is_weighed, cost_price, base_qty)
                    .ok_or_else(|| DbError::Validation(format!("Tannarx juda katta: {name}")))?;
                let line_profit = line_total - line_cost;

                if enforce_marking
                    && is_marked
                    && item
                        .marking_code
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .is_none()
                {
                    return Err(DbError::Validation(format!(
                        "Asl Belgisi majburiy: \"{name}\" uchun DataMatrix kodini skanerlang"
                    )));
                }
                // Validate Asl Belgisi DataMatrix code uniqueness (both within current cart & in DB)
                if let Some(code) = item.marking_code.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    if !seen_markings.insert(code.to_string()) {
                        return Err(DbError::DuplicateMarking(code.to_string()));
                    }
                    let already_sold: bool = tx
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM sold_markings WHERE marking_code = ?1)
                             OR EXISTS(SELECT 1 FROM remote_markings WHERE marking_code = ?1)",
                            params![code],
                            |r| r.get(0),
                        )?;
                    if already_sold {
                        return Err(DbError::DuplicateMarking(code.to_string()));
                    }
                }

                subtotal_uzs = subtotal_uzs.saturating_add(line_total);
                total_cost_uzs = total_cost_uzs.saturating_add(line_cost);
                stock_moved.push(moves_stock);

                sale_items.push(SaleItemRecord {
                    id: new_id(),
                    sale_id: sale_id.clone(),
                    product_id: item.product_id.clone(),
                    product_name: name,
                    barcode,
                    sold_as_pack,
                    pack_qty: pq,
                    input_qty: item.input_qty,
                    base_qty,
                    unit_price,
                    unit_cost: cost_price,
                    line_total,
                    line_profit,
                    marking_code: item
                        .marking_code
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                    is_weighed,
                    unit: if is_weighed { unit_code.to_string() } else { String::new() },
                    extra: SaleItemExtra {
                        variant_id: variant.as_ref().map(|v| v.id.clone()),
                        variant_label: variant
                            .as_ref()
                            .map(|v| crate::db::variants::short_label(&v.size, &v.color))
                            .unwrap_or_default(),
                        discount_uzs: if line_discount > 0 { line_discount } else { 0 },
                        discount_name: if line_discount > 0 { discount_name } else { String::new() },
                    },
                });
                combo_components.push(combo.as_ref().map(|c| c.component_lines()).unwrap_or_default());
                if let Some(c) = combo {
                    combo_sold.push((c, base_qty));
                }
            }

            if input.discount_uzs > subtotal_uzs {
                return Err(DbError::Validation(format!(
                    "Chegirma ({} so'm) jami summadan ({} so'm) katta bo'lishi mumkin emas!",
                    crate::db::format_uzs(input.discount_uzs),
                    crate::db::format_uzs(subtotal_uzs),
                )));
            }
            // The person's discount ceiling is enforced here too (not only in the UI callback), against the
            // subtotal this transaction just computed from the live prices. A shift without a staff owner (old
            // data, demo seeding) has no ceiling.
            if input.discount_uzs > 0 {
                let ceiling: Option<i64> = tx
                    .query_row(
                        "SELECT st.max_discount_pct FROM shifts sh JOIN staff st ON st.id = sh.staff_id WHERE sh.id = ?1",
                        params![input.shift_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(pct) = ceiling {
                    if !crate::db::staff::discount_within_limit(subtotal_uzs, input.discount_uzs, pct) {
                        return Err(DbError::Validation(if pct <= 0 {
                            "Sizga chegirma berish ruxsat etilmagan".to_string()
                        } else {
                            format!(
                                "Chegirma {pct}% dan oshmasin: bu chekda eng ko'pi {} so'm",
                                crate::db::format_uzs(subtotal_uzs.saturating_mul(pct) / 100)
                            )
                        }));
                    }
                }
            }
            // Cafe loyalty (bonus): checked against the live balance and the cap of the receipt after the manual
            // discount, then ADDED to the discount (paying with bonus is a discount: totals, shift money and the fiscal
            // receipt only see real money). `None` for shops and without the module: the discount is unchanged.
            let loyalty_plan = crate::cafe::loyalty::plan_tx(
                &tx,
                input.cafe.as_ref().and_then(|c| c.loyalty.as_ref()),
                subtotal_uzs - input.discount_uzs,
            )?;
            let bonus_uzs = loyalty_plan.as_ref().map_or(0, |p| p.spend);
            let discount_uzs = input.discount_uzs + bonus_uzs;
            // Cafe service charge: added on top of the total after discount. It is revenue with no cost, so it is
            // part of net_profit_uzs (and of the shift totals through the payment split) but of no line_profit.
            let service_charge_uzs = input.cafe.as_ref().map_or(0, |c| c.service_charge_uzs);
            validate_service_charge(service_charge_uzs, subtotal_uzs - discount_uzs)?;
            // Cafe delivery: the fee is added on top like the service charge (never discounted; revenue with no cost,
            // so it is part of net_profit_uzs). `None` without delivery meta: the total is unchanged.
            let delivery = crate::cafe::delivery::checkout_delivery_tx(&tx, input.cafe.as_ref())?;
            let delivery_fee_uzs = delivery.as_ref().map_or(0, |d| d.fee_uzs);
            let total_uzs = subtotal_uzs - discount_uzs + service_charge_uzs + delivery_fee_uzs;
            let net_profit_uzs = total_uzs - total_cost_uzs;

            let pay = resolve_payment(total_uzs, input.payment_method, input.paid_uzs, input.split)?;
            // "Kuryer oladi" (cash on delivery): the courier collects cash, so no card / nasiya part.
            crate::cafe::delivery::check_cod_payment(delivery.as_ref(), pay.card, pay.debt)?;
            let (paid_uzs, change_uzs) = (pay.paid, pay.change);
            let stored_method = if input.split.is_some() { pay.dominant() } else { input.payment_method };

            tx.execute(
                "INSERT INTO sales (
                    id, receipt_number, shift_id, cashier_name, payment_method,
                    customer_name, subtotal_uzs, discount_uzs, total_uzs, paid_uzs,
                    change_uzs, total_cost_uzs, net_profit_uzs, is_refund, created_at, kassa_no,
                    cash_uzs, card_uzs, debt_uzs, approved_by, exchange_id
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 0, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
                params![
                    sale_id,
                    receipt_number,
                    input.shift_id,
                    input.cashier_name,
                    stored_method.as_str(),
                    receipt_customer_display,
                    subtotal_uzs,
                    discount_uzs,
                    total_uzs,
                    paid_uzs,
                    change_uzs,
                    total_cost_uzs,
                    net_profit_uzs,
                    now,
                    kassa_no,
                    pay.cash,
                    pay.card,
                    pay.debt,
                    approver,
                    exchange_id.clone().unwrap_or_default(),
                ],
            )?;

            if !pricing.list_id.is_empty() {
                tx.execute(
                    "UPDATE sales SET price_list_id = ?1, price_list_name = ?2 WHERE id = ?3",
                    params![pricing.list_id, pricing.list_name, sale_id],
                )?;
            }

            for (si, &moved) in sale_items.iter().zip(stock_moved.iter()) {
                tx.execute(
                    "INSERT INTO sale_items (
                        id, sale_id, product_id, product_name, barcode, sold_as_pack,
                        pack_qty, input_qty, base_qty, unit_price, unit_cost,
                        line_total, line_profit, marking_code, is_weighed, stock_moved,
                        variant_id, variant_label, discount_uzs, discount_name
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
                    params![
                        si.id,
                        si.sale_id,
                        si.product_id,
                        si.product_name,
                        si.barcode,
                        if si.sold_as_pack { 1 } else { 0 },
                        si.pack_qty,
                        si.input_qty,
                        si.base_qty,
                        si.unit_price,
                        si.unit_cost,
                        si.line_total,
                        si.line_profit,
                        si.marking_code,
                        i64::from(si.is_weighed),
                        i64::from(moved),
                        si.extra.variant_id.clone().unwrap_or_default(),
                        si.extra.variant_label,
                        si.extra.discount_uzs,
                        si.extra.discount_name,
                    ],
                )?;

                if moved {
                    tx.execute(
                        "UPDATE products SET stock_qty = stock_qty - ?1 WHERE id = ?2",
                        params![si.base_qty, si.product_id],
                    )?;
                    if let Some(vid) = &si.extra.variant_id {
                        crate::db::variants::add_variant_stock(tx, vid, -si.base_qty)?;
                    }
                }

                if let Some(code) = &si.marking_code {
                    tx.execute(
                        "INSERT INTO sold_markings (marking_code, product_id, sale_id, sold_at)
                         VALUES (?1, ?2, ?3, ?4)",
                        params![code, si.product_id, sale_id, now],
                    )?;
                }
            }

            // Only stockless dish lines are made from their recipe: a stock-tracked dish already lost its own stock.
            // A combo line is made from its components (below), never from a recipe of the combo product itself.
            let recipe_moved: Vec<bool> =
                stock_moved.iter().zip(combo_components.iter()).map(|(m, c)| *m || !c.is_empty()).collect();
            recipes.deduct_tx(&tx, &sale_id, &sale_items, &recipe_moved, &input.cashier_name, &now);
            if !combo_sold.is_empty() {
                crate::cafe::combos::deduct_tx(&tx, &sale_id, &combo_sold, &recipes, &input.cashier_name, &now)?;
            }

            let (cash_add, card_add, debt_add) = (pay.cash, pay.card, pay.debt);

            tx.execute(
                "UPDATE shifts SET
                    total_cash_sales = total_cash_sales + ?1,
                    total_card_sales = total_card_sales + ?2,
                    total_debt_sales = total_debt_sales + ?3,
                    expected_cash = expected_cash + ?1,
                    total_sales_count = total_sales_count + 1,
                    net_profit = net_profit + ?4
                 WHERE id = ?5",
                params![cash_add, card_add, debt_add, net_profit_uzs, input.shift_id],
            )?;

            // When sold on Nasiya (Debt), link/create customer & update their running debt ledger atomically!
            if pay.debt > 0 {
                // A phone number identifies a customer. A name alone is only trusted when it points to exactly
                // one customer who has no phone yet: two different people called "Ali" must never share a
                // debt ledger (or have the phone of one overwritten by the other).
                let by_phone: Option<(String, String, i64)> = if !clean_cust_phone.is_empty() {
                    tx.query_row(
                        "SELECT id, phone, debt_uzs FROM customers WHERE phone = ?1 LIMIT 1",
                        params![clean_cust_phone],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?
                } else {
                    None
                };
                let existing_cust: Option<(String, String, i64)> = if by_phone.is_some() {
                    by_phone
                } else {
                    let mut st = tx.prepare(
                        "SELECT id, phone, debt_uzs FROM customers
                         WHERE lower(full_name) = lower(?1) AND (?2 = '' OR phone = '')
                         LIMIT 2",
                    )?;
                    let rows = st
                        .query_map(params![clean_cust_name, clean_cust_phone], |r| {
                            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    if rows.len() == 1 { rows.into_iter().next() } else { None }
                };

                let (cust_id, new_cust_debt) = if let Some((cid, old_phone, old_debt)) = existing_cust {
                    let next_debt = old_debt.saturating_add(pay.debt);
                    let phone_learned = !clean_cust_phone.is_empty() && clean_cust_phone != old_phone;
                    let next_phone = if !clean_cust_phone.is_empty() {
                        clean_cust_phone.clone()
                    } else {
                        old_phone
                    };
                    tx.execute(
                        "UPDATE customers SET debt_uzs = ?1, phone = ?2, updated_at = ?3 WHERE id = ?4",
                        params![next_debt, next_phone, now, cid],
                    )?;
                    if phone_learned {
                        crate::db::profile_sync::enqueue_party_upsert(
                            &tx,
                            crate::db::profile_sync::Party::Customer,
                            &cid,
                            &["phone"],
                            false,
                        )?;
                    }
                    (cid, next_debt)
                } else {
                    let cid = new_id();
                    tx.execute(
                        "INSERT INTO customers (id, full_name, phone, debt_uzs, notes, created_at, updated_at)
                         VALUES (?1, ?2, ?3, ?4, '', ?5, ?5)",
                        params![cid, clean_cust_name, clean_cust_phone, pay.debt, now],
                    )?;
                    crate::db::profile_sync::enqueue_party_upsert(
                        &tx,
                        crate::db::profile_sync::Party::Customer,
                        &cid,
                        crate::db::profile_sync::PARTY_ALL,
                        true,
                    )?;
                    (cid, pay.debt)
                };

                let debt_tx_id = new_id();
                tx.execute(
                    "INSERT INTO customer_debt_txs (
                        id, customer_id, sale_id, receipt_number, tx_type, payment_method,
                        amount_uzs, balance_after_uzs, note, created_by, created_at
                     ) VALUES (?1, ?2, ?3, ?4, 'debt', 'debt', ?5, ?6, ?7, ?8, ?9)",
                    params![
                        debt_tx_id,
                        cust_id,
                        sale_id,
                        receipt_number,
                        pay.debt,
                        new_cust_debt,
                        format!("Nasiya chek #{receipt_number}"),
                        input.cashier_name,
                        now,
                    ],
                )?;
                let cust_name: String = tx.query_row(
                    "SELECT full_name FROM customers WHERE id = ?1",
                    params![cust_id],
                    |r| r.get(0),
                )?;
                crate::db::customers::enqueue_customer_debt_tx(
                    &tx,
                    &crate::db::customers::CustomerDebtTx {
                        id: debt_tx_id.clone(),
                        customer_id: cust_id.clone(),
                        customer_name: cust_name,
                        sale_id: Some(sale_id.clone()),
                        receipt_number: Some(receipt_number),
                        tx_type: "debt".to_string(),
                        payment_method: "debt".to_string(),
                        amount_uzs: pay.debt,
                        balance_after_uzs: new_cust_debt,
                        note: format!("Nasiya chek #{receipt_number}"),
                        created_by: input.cashier_name.clone(),
                        created_at: now.clone(),
                    },
                )?;
            }

            let mut record = SaleRecord {
                id: sale_id.clone(),
                receipt_number,
                shift_id: input.shift_id,
                cashier_name: input.cashier_name,
                payment_method: stored_method,
                customer_name: receipt_customer_display,
                subtotal_uzs,
                discount_uzs,
                total_uzs,
                paid_uzs,
                change_uzs,
                cash_uzs: pay.cash,
                card_uzs: pay.card,
                debt_uzs: pay.debt,
                total_cost_uzs,
                net_profit_uzs,
                is_refund: false,
                created_at: now,
                items: sale_items,
                kassa_no,
                cafe: None,
                exchange_id,
                price_list_id: pricing.list_id.clone(),
                price_list_name: pricing.list_name.clone(),
            };
            if let Some(meta) = &input.cafe {
                record.cafe = Some(crate::cafe::orders::insert_order_tx_with_components(
                    &tx,
                    &sale_id,
                    meta,
                    &record.created_at,
                    &combo_components,
                )?);
            }
            // Loyalty ledger entries (spend + earn) and their outbox rows, in this transaction. Earned on the money
            // really received: the total after bonus, without the nasiya part.
            if let (Some(plan), Some(order)) = (loyalty_plan.as_ref(), record.cafe.as_mut()) {
                let earn_base = (record.total_uzs - record.debt_uzs).max(0);
                order.loyalty =
                    Some(crate::cafe::loyalty::record_sale_tx(&tx, plan, &sale_id, earn_base, &record.created_at)?);
            }

            crate::db::remote::enqueue_sale_approved(tx, &record, Some(approver.as_str()))?;
            Ok(record)
        }
    }
}
