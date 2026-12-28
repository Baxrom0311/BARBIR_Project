//! Kiyim / poyabzal modullari (docs/design/business-types.md), the `ClothingState` Slint global:
//! - O'lcham va rang: Ombor -> tovar "⋯" -> Variantlar (grid from sizes x colors, per-variant barcode, price, stock
//!   and Kirim);
//! - Mavsumiy chegirma: Ombor -> "% Chegirmalar" (rules; checkout applies them by itself);
//! - Almashtirish: the "ALMASHTIRISH" button of the refund window (the owner's PIN was already asked for it, same
//!   rule as a refund) -> pick the lines that come back -> scan the new goods -> Naqd / Karta on the bar.
use crate::db::discounts::{DiscountRule, SCOPE_ALL, SCOPE_CATEGORY, SCOPE_PRODUCTS};
use crate::db::sales::ExchangeInput;
use crate::db::variants::{self, ProductVariant};
use crate::*;

/// An exchange being prepared: the receipt, its lines (with the picked flags) and who approved it.
#[derive(Clone, Default)]
struct ExchangeDraft {
    sale_id: String,
    label: String,
    approver: Option<String>,
    /// `(sale_item id, name, qty label, line total, picked)`.
    lines: Vec<(String, String, String, i64, bool)>,
    subtotal: i64,
    discount: i64,
}

impl ExchangeDraft {
    fn picked_ids(&self) -> Vec<String> {
        self.lines.iter().filter(|l| l.4).map(|l| l.0.clone()).collect()
    }

    /// The money that goes back for the picked lines (their share of the receipt discount removed).
    fn returned(&self) -> i64 {
        let lines: i64 = self.lines.iter().filter(|l| l.4).map(|l| l.3).sum();
        crate::db::sales::prorated_refund(lines, self.subtotal, self.discount)
    }
}

thread_local! {
    static EXCHANGE: RefCell<Option<ExchangeDraft>> = RefCell::new(None);
    /// (product id, variants shown in the Variantlar window, in row order).
    static VARIANTS: RefCell<(String, Vec<ProductVariant>)> = RefCell::new((String::new(), Vec::new()));
}

fn cs(ui: &MainWindow) -> ClothingState<'_> {
    ui.global::<ClothingState>()
}

// ---------------------------------------------------------------- Variantlar

fn render_variants(ui: &MainWindow, db: &Database, product_id: &str) {
    let product = db.get_product_by_id(product_id).ok();
    let list = db.list_variants(product_id, true).unwrap_or_default();
    let rows: Vec<VariantRow> = list
        .iter()
        .map(|v| {
            let price = v.sale_price.unwrap_or_else(|| product.as_ref().map_or(0, |p| p.sale_price));
            VariantRow {
                id: v.id.clone().into(),
                label: v.short_label().into(),
                barcode: v.barcode.clone().into(),
                price_text: format!("{} so'm{}", format_uzs(price), if v.sale_price.is_some() { "" } else { " *" }).into(),
                stock_text: format!("{} dona", v.stock_qty).into(),
                active: v.is_active,
            }
        })
        .collect();
    let total: i64 = list.iter().filter(|v| v.is_active).map(|v| v.stock_qty).sum();
    let g = cs(ui);
    g.set_v_product_name(product.as_ref().map(|p| p.name.clone()).unwrap_or_default().into());
    g.set_v_rows(ModelRc::new(VecModel::from(rows)));
    if !list.is_empty() && g.get_v_error().is_empty() && g.get_v_status().is_empty() {
        g.set_v_status(format!("{} ta variant · jami {} dona · * = tovar narxi", list.len(), total).into());
    }
    VARIANTS.with(|c| *c.borrow_mut() = (product_id.to_string(), list));
}

fn selected_variant(ui: &MainWindow) -> Option<ProductVariant> {
    let idx = usize::try_from(cs(ui).get_v_selected()).ok()?;
    VARIANTS.with(|c| c.borrow().1.get(idx).cloned())
}

fn current_variant_product() -> String {
    VARIANTS.with(|c| c.borrow().0.clone())
}

fn variant_status(ui: &MainWindow, msg: &str, is_error: bool) {
    let g = cs(ui);
    if is_error {
        g.set_v_error(msg.into());
        g.set_v_status("".into());
    } else {
        g.set_v_error("".into());
        g.set_v_status(msg.into());
    }
}

/// `""` -> `None` (the product's price); digits -> the amount.
fn optional_amount(raw: &str) -> Result<Option<i64>, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let digits: String = t.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || t.chars().any(|c| !(c.is_ascii_digit() || c == ' ')) {
        return Err("Narx faqat raqam bo'lsin".into());
    }
    digits.parse::<i64>().map(Some).map_err(|_| "Narx juda katta".to_string())
}

// ---------------------------------------------------------------- Chegirmalar

fn render_discounts(ui: &MainWindow, db: &Database) {
    let rows: Vec<DiscountRow> = db
        .list_discount_rules()
        .unwrap_or_default()
        .iter()
        .map(|r| DiscountRow {
            id: r.id.clone().into(),
            name: r.name.clone().into(),
            summary: r.summary().into(),
            scope: r.scope_label().into(),
        })
        .collect();
    cs(ui).set_d_rows(ModelRc::new(VecModel::from(rows)));
}

/// The rule the form describes; product codes (barcode / SKU) are resolved to product ids.
fn rule_from_form(ui: &MainWindow, db: &Database) -> Result<DiscountRule, String> {
    let g = cs(ui);
    let percent = g.get_d_percent().trim().trim_end_matches('%').trim().parse::<i64>().map_err(|_| "Foizni kiriting (1-90)".to_string())?;
    let targets = variants::parse_list(&g.get_d_targets());
    let (scope, categories, product_ids) = match g.get_d_scope() {
        1 => (SCOPE_CATEGORY, targets, Vec::new()),
        2 => {
            let mut ids = Vec::new();
            for code in &targets {
                match db.resolve_scanned_code(code) {
                    Ok(Some(m)) => ids.push(m.product.id),
                    Ok(None) => match db.variant_by_barcode(code) {
                        Ok(Some((p, _))) => ids.push(p.id),
                        _ => return Err(format!("Tovar topilmadi: {code}")),
                    },
                    Err(e) => return Err(e.to_string()),
                }
            }
            (SCOPE_PRODUCTS, Vec::new(), ids)
        }
        _ => (SCOPE_ALL, Vec::new(), Vec::new()),
    };
    Ok(DiscountRule {
        id: String::new(),
        name: g.get_d_name().to_string(),
        percent,
        starts_on: g.get_d_from().trim().to_string(),
        ends_on: g.get_d_to().trim().to_string(),
        scope: scope.to_string(),
        categories,
        product_ids,
        is_active: true,
        created_at: String::new(),
        updated_at: String::new(),
    })
}

fn reset_discount_form(ui: &MainWindow) {
    let g = cs(ui);
    let today = crate::db::discounts::today_tashkent();
    let in_month = chrono::NaiveDate::parse_from_str(&today, "%Y-%m-%d")
        .map(|d| (d + chrono::Duration::days(30)).format("%Y-%m-%d").to_string())
        .unwrap_or_else(|_| today.clone());
    g.set_d_name("".into());
    g.set_d_percent("".into());
    g.set_d_from(today.into());
    g.set_d_to(in_month.into());
    g.set_d_scope(0);
    g.set_d_targets("".into());
    g.set_d_error("".into());
}

// ---------------------------------------------------------------- Almashtirish

fn render_exchange(ui: &MainWindow, d: &ExchangeDraft) {
    let rows: Vec<ExchangeLineRow> = d
        .lines
        .iter()
        .map(|l| ExchangeLineRow {
            id: l.0.clone().into(),
            name: l.1.clone().into(),
            qty_text: l.2.clone().into(),
            total_text: format_uzs(l.3).into(),
            picked: l.4,
        })
        .collect();
    let g = cs(ui);
    g.set_ex_title(format!("Almashtirish: Chek {}", d.label).into());
    g.set_ex_lines(ModelRc::new(VecModel::from(rows)));
    g.set_ex_return_text(format_uzs(d.returned()).into());
}

/// The bar above the receipt table: what comes back, what the new goods cost and who pays the difference.
pub(crate) fn refresh_exchange_bar(ui: &MainWindow, st: &AppState) {
    let Some(d) = EXCHANGE.with(|c| c.borrow().clone()) else {
        if cs(ui).get_exchange_active() {
            cs(ui).set_exchange_active(false);
        }
        return;
    };
    if !cs(ui).get_exchange_active() {
        return;
    }
    let returned = d.returned();
    let new_total = st.subtotal();
    let diff = new_total - returned;
    let g = cs(ui);
    g.set_ex_bar_text(
        format!("Almashtirish · Chek {} · qaytadi {} so'm · yangi tovar {} so'm", d.label, format_uzs(returned), format_uzs(new_total))
            .into(),
    );
    g.set_ex_diff_text(
        if new_total == 0 {
            "Yangi tovarlarni skanerlang".to_string()
        } else if diff > 0 {
            format!("Mijoz to'laydi: {} so'm", format_uzs(diff))
        } else if diff < 0 {
            format!("Mijozga qaytariladi (naqd): {} so'm", format_uzs(-diff))
        } else {
            "Farq yo'q".to_string()
        }
        .into(),
    );
}

fn end_exchange(ui: &MainWindow) {
    EXCHANGE.with(|c| *c.borrow_mut() = None);
    let g = cs(ui);
    g.set_exchange_open(false);
    g.set_exchange_active(false);
    g.set_ex_error("".into());
}

fn finish_exchange(ui: &MainWindow, st: &mut AppState, by_card: bool) {
    let Some(d) = EXCHANGE.with(|c| c.borrow().clone()) else { return };
    if st.active_cart().is_empty() {
        set_toast(ui, st, "Almashtirish uchun yangi tovarni skanerlang", true);
        return;
    }
    let Some(shift) = st.current_shift() else {
        set_toast(ui, st, "Almashtirish uchun avval smenani oching", true);
        return;
    };
    let new_items: Vec<crate::db::sales::CheckoutItemInput> = st
        .active_cart()
        .iter()
        .map(|l| crate::db::sales::CheckoutItemInput {
            product_id: l.product.id.clone(),
            sold_as_pack: l.sold_as_pack,
            input_qty: l.qty,
            marking_code: l.marking_code.clone(),
            variant_id: l.variant_id.clone(),
        })
        .collect();
    let owner_selling =
        st.current_staff.as_ref().filter(|s| s.role == crate::db::staff::ROLE_OWNER).map(|s| s.full_name.clone());
    let approver = d.approver.clone().or(owner_selling);
    let input = ExchangeInput {
        original_sale_id: d.sale_id.clone(),
        return_item_ids: d.picked_ids(),
        new_items,
        shift_id: shift.id.clone(),
        cashier_name: ui.get_active_user().to_string(),
        pay_by_card: by_card,
        // The owner approved the exchange (PIN or his own session): a short stock does not stop it.
        allow_oversell: approver.is_some(),
        approved_by: approver,
    };
    match st.db.complete_exchange(input) {
        Ok(res) => {
            end_exchange(ui);
            st.finish_active_cart();
            let _ = sync_carts_with_live_db(st);
            refresh_cart_ui(ui, st);
            refresh_products_and_kpis(ui, st, "");
            refresh_shift_and_receipts(ui, st);
            refresh_analytics_and_suppliers(ui, st);
            st.sync_state.trigger_now();
            let msg = if res.difference > 0 {
                format!("Almashtirish bajarildi: mijoz {} so'm to'ladi ({})", format_uzs(res.difference), if by_card { "karta" } else { "naqd" })
            } else if res.difference < 0 {
                format!("Almashtirish bajarildi: mijozga {} so'm naqd qaytaring", format_uzs(-res.difference))
            } else {
                "Almashtirish bajarildi: farq yo'q".to_string()
            };
            let sale = res.sale;
            finish_sale_receipt(ui, st, sale);
            set_toast(ui, st, &msg, false);
        }
        Err(err) => set_toast(ui, st, &format!("Almashtirish xatosi: {err}"), true),
    }
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    let g = cs(ui);

    // ---- Variantlar
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        g.on_open_variants(move |product_id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            let g = cs(&ui);
            g.set_v_sizes("".into());
            g.set_v_colors("".into());
            g.set_v_selected(-1);
            g.set_v_barcode("".into());
            g.set_v_price("".into());
            g.set_v_intake_qty("".into());
            g.set_v_intake_cost("".into());
            g.set_v_error("".into());
            g.set_v_status("".into());
            g.set_v_show_cost(ui.get_is_owner_session());
            render_variants(&ui, &st.db, &product_id);
            g.set_variants_open(true);
        });
    }
    {
        let ui_weak = ui.as_weak();
        g.on_v_preset(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let sizes = usize::try_from(idx)
                .ok()
                .and_then(|i| variants::SIZE_PRESETS.get(i))
                .map(|(_, s)| s.join(", "))
                .unwrap_or_default();
            cs(&ui).set_v_sizes(sizes.into());
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        g.on_v_generate(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            let pid = current_variant_product();
            let sizes = variants::parse_list(&cs(&ui).get_v_sizes());
            let colors = variants::parse_list(&cs(&ui).get_v_colors());
            match st.db.generate_variants(&pid, &sizes, &colors) {
                Ok(0) => variant_status(&ui, "Bu variantlar allaqachon bor", false),
                Ok(n) => variant_status(&ui, &format!("{n} ta variant qo'shildi (shtrix-kodlar avtomatik)"), false),
                Err(e) => variant_status(&ui, &e.to_string(), true),
            }
            render_variants(&ui, &st.db, &pid);
            refresh_products_and_kpis(&ui, &st, "");
        });
    }
    {
        let ui_weak = ui.as_weak();
        g.on_v_select(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let g = cs(&ui);
            g.set_v_selected(idx);
            if let Some(v) = selected_variant(&ui) {
                g.set_v_barcode(v.barcode.clone().into());
                g.set_v_price(v.sale_price.map(|p| p.to_string()).unwrap_or_default().into());
                g.set_v_intake_qty("".into());
                g.set_v_intake_cost("".into());
                variant_status(&ui, &format!("{}: {} dona", v.short_label(), v.stock_qty), false);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        g.on_v_save_row(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            let Some(v) = selected_variant(&ui) else { return };
            let price = match optional_amount(&cs(&ui).get_v_price()) {
                Ok(p) => p,
                Err(e) => return variant_status(&ui, &e, true),
            };
            match st.db.update_variant(&v.id, &cs(&ui).get_v_barcode(), price, v.is_active) {
                Ok(saved) => variant_status(&ui, &format!("Saqlandi: {}", saved.short_label()), false),
                Err(e) => variant_status(&ui, &e.to_string(), true),
            }
            render_variants(&ui, &st.db, &v.product_id);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        g.on_v_toggle_row(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            let Some(v) = selected_variant(&ui) else { return };
            match st.db.update_variant(&v.id, &v.barcode, v.sale_price, !v.is_active) {
                Ok(saved) => variant_status(
                    &ui,
                    &format!("{}: {}", saved.short_label(), if saved.is_active { "yoqildi" } else { "o'chirildi (sotilmaydi)" }),
                    false,
                ),
                Err(e) => variant_status(&ui, &e.to_string(), true),
            }
            render_variants(&ui, &st.db, &v.product_id);
            refresh_products_and_kpis(&ui, &st, "");
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        g.on_v_intake(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            let Some(v) = selected_variant(&ui) else { return };
            let qty = parse_i64_digits(&cs(&ui).get_v_intake_qty());
            if qty <= 0 {
                return variant_status(&ui, "Kirim sonini kiriting", true);
            }
            let cost = if ui.get_is_owner_session() { parse_i64_digits(&cs(&ui).get_v_intake_cost()) } else { 0 };
            let who = ui.get_active_user().to_string();
            match st.db.record_variant_intake(&v.id, qty, cost, "", &who) {
                Ok(_) => {
                    cs(&ui).set_v_intake_qty("".into());
                    cs(&ui).set_v_intake_cost("".into());
                    variant_status(&ui, &format!("Kirim: {} +{} dona", v.short_label(), qty), false);
                }
                Err(e) => variant_status(&ui, &e.to_string(), true),
            }
            render_variants(&ui, &st.db, &v.product_id);
            refresh_products_and_kpis(&ui, &st, "");
            st.sync_state.trigger_now();
        });
    }

    // ---- Chegirmalar
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        g.on_open_discounts(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            reset_discount_form(&ui);
            render_discounts(&ui, &st.db);
            cs(&ui).set_discounts_open(true);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        g.on_d_save(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            let rule = match rule_from_form(&ui, &st.db) {
                Ok(r) => r,
                Err(e) => return cs(&ui).set_d_error(e.into()),
            };
            match st.db.save_discount_rule(&rule) {
                Ok(_) => {
                    reset_discount_form(&ui);
                    render_discounts(&ui, &st.db);
                    crate::db::discounts::reload_cache(&st.db);
                    refresh_cart_ui(&ui, &st);
                    st.sync_state.trigger_now();
                }
                Err(e) => cs(&ui).set_d_error(e.to_string().into()),
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        g.on_d_delete(move |id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            if let Err(e) = st.db.delete_discount_rule(&id) {
                cs(&ui).set_d_error(e.to_string().into());
            }
            render_discounts(&ui, &st.db);
            crate::db::discounts::reload_cache(&st.db);
            refresh_cart_ui(&ui, &st);
            st.sync_state.trigger_now();
        });
    }

    // ---- Almashtirish
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        g.on_start_exchange(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            let Some((sale_id, _, label, has_debt)) = st.refund_draft.clone() else { return };
            if has_debt {
                set_toast(&ui, &mut st, "Nasiya chekni almashtirib bo'lmaydi: vozvrat qiling", true);
                return;
            }
            let sale = match st.db.get_sale_with_items(&sale_id) {
                Ok(Some(s)) if !s.is_refund => s,
                Ok(_) => return set_toast(&ui, &mut st, "Bu chekni almashtirib bo'lmaydi", true),
                Err(e) => return set_toast(&ui, &mut st, &format!("Chekni o'qib bo'lmadi: {e}"), true),
            };
            let draft = ExchangeDraft {
                sale_id: sale.id.clone(),
                label,
                approver: st.refund_approver.clone(),
                lines: sale
                    .items
                    .iter()
                    .map(|i| (i.id.clone(), i.product_name.clone(), i.qty_price_label(), i.line_total, false))
                    .collect(),
                subtotal: sale.subtotal_uzs,
                discount: sale.discount_uzs,
            };
            st.refund_draft = None;
            ui.set_refund_modal_open(false);
            render_exchange(&ui, &draft);
            EXCHANGE.with(|c| *c.borrow_mut() = Some(draft));
            let g = cs(&ui);
            g.set_ex_error("".into());
            g.set_exchange_active(false);
            g.set_exchange_open(true);
        });
    }
    {
        let ui_weak = ui.as_weak();
        g.on_ex_toggle(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Ok(i) = usize::try_from(idx) else { return };
            let updated = EXCHANGE.with(|c| {
                let mut c = c.borrow_mut();
                let d = c.as_mut()?;
                let line = d.lines.get_mut(i)?;
                line.4 = !line.4;
                Some(d.clone())
            });
            if let Some(d) = updated {
                render_exchange(&ui, &d);
                cs(&ui).set_ex_error("".into());
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        g.on_ex_continue(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            let Some(d) = EXCHANGE.with(|c| c.borrow().clone()) else { return };
            if d.picked_ids().is_empty() {
                cs(&ui).set_ex_error("Qaytariladigan tovarni belgilang".into());
                return;
            }
            if !st.active_cart().is_empty() {
                cs(&ui).set_ex_error("Joriy chek bo'sh emas: avval uni yakunlang yoki bo'sh chekka o'ting".into());
                return;
            }
            // Wholesale: the new goods are priced at the original receipt's list (as the exchange books them).
            crate::callbacks::wholesale::use_exchange_list(&st, &d.sale_id);
            let g = cs(&ui);
            g.set_exchange_open(false);
            g.set_exchange_active(true);
            refresh_cart_ui(&ui, &st);
            refresh_exchange_bar(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        g.on_ex_cancel(move || {
            if let Some(ui) = ui_weak.upgrade() {
                end_exchange(&ui);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        g.on_ex_abort(move || {
            if let Some(ui) = ui_weak.upgrade() {
                end_exchange(&ui);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        g.on_ex_finish(move |by_card| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            finish_exchange(&ui, &mut st, by_card);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_price_parsing() {
        assert_eq!(optional_amount(""), Ok(None));
        assert_eq!(optional_amount(" 120 000 "), Ok(Some(120_000)));
        assert!(optional_amount("12a").is_err());
    }

    #[test]
    fn exchange_draft_money() {
        let d = ExchangeDraft {
            lines: vec![
                ("a".into(), "Ko'ylak · M".into(), "1 dona".into(), 100_000, true),
                ("b".into(), "Shim".into(), "1 dona".into(), 50_000, false),
            ],
            subtotal: 150_000,
            discount: 15_000,
            ..Default::default()
        };
        assert_eq!(d.picked_ids(), vec!["a".to_string()]);
        assert_eq!(d.returned(), 90_000, "10% receipt discount comes off the returned line");
    }
}
