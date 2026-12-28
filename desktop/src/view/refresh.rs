//! Extracted from main.rs (pure move, no behaviour change).
#![allow(unused_imports)]
use crate::*;

/// How long a toast stays: a short confirmation 2,5 s, longer text a little more (reading time, at most 7 s);
/// `None` = an error stays until it is tapped, so nobody misses it.
pub(crate) fn toast_duration_ms(msg: &str, is_error: bool) -> Option<u64> {
    if is_error {
        return None;
    }
    let extra = (msg.chars().count() as u64).saturating_sub(40) * 60;
    Some((2500 + extra).min(7000))
}

pub(crate) fn set_toast(ui: &MainWindow, state: &mut AppState, msg: &str, is_error: bool) {
    ui.set_toast_is_error(is_error);
    ui.set_toast_sticky(false);
    ui.set_toast_message(SharedString::from(msg));
    state.toast_expires_at = toast_duration_ms(msg, is_error).map(|ms| Instant::now() + Duration::from_millis(ms));
}

#[cfg(test)]
mod toast_tests {
    use super::*;

    #[test]
    fn errors_stay_and_confirmations_fit_their_length() {
        assert_eq!(toast_duration_ms("Xato", true), None);
        assert_eq!(toast_duration_ms("Saqlandi", false), Some(2500));
        let long = "x".repeat(140);
        assert_eq!(toast_duration_ms(&long, false), Some(7000));
        let mid = "x".repeat(60);
        assert_eq!(toast_duration_ms(&mid, false), Some(2500 + 20 * 60));
    }
}

pub(crate) fn refresh_recent_intakes(ui: &MainWindow, state: &AppState) {
    let list: Vec<IntakeHistoryRow> = state
        .db
        .list_recent_intakes(25)
        .unwrap_or_default()
        .into_iter()
        .map(|r| IntakeHistoryRow {
            product_name: r.product_name.into(),
            supplier_name: r.supplier_name.into(),
            qty_text: if r.is_weighed {
                format!("+{}", crate::weight::format_qty_stock(r.total_base_qty, crate::weight::unit_of(true, &r.unit)))
            } else {
                format!("{} bl + {} dona ({} ta)", r.packs_qty, r.units_qty, r.total_base_qty)
            }
            .into(),
            total_cost_text: format!("{} so'm", format_uzs(r.total_cost)).into(),
            debt_text: format!("{} so'm", format_uzs(r.debt_uzs)).into(),
            created_at: format_tashkent_time(&r.created_at, true).into(),
        })
        .collect();
    ui.set_recent_intakes(ModelRc::new(VecModel::from(list)));
}

pub(crate) fn select_product_for_kirim(ui: &MainWindow, state: &mut AppState, prod_id: &str) {
    if let Ok(p) = state.db.get_product_by_id(prod_id) {
        // Weighed goods: no blok, the quantity is typed in kg and the price is so'm per kg.
        let pack_cost = if p.is_weighed { p.cost_price } else { p.effective_pack_cost_price() };
        ui.set_intake_product_id(p.id.clone().into());
        ui.set_intake_product_name(p.name.clone().into());
        ui.set_intake_barcode(p.barcode.clone().into());
        ui.set_intake_pack_qty(p.pack_qty as i32);
        ui.set_intake_is_weighed(p.is_weighed);
        ui.set_intake_unit(p.unit_code().into());
        ui.set_intake_packs(if p.is_weighed { "" } else { "1" }.into());
        ui.set_intake_units("".into());
        ui.set_intake_price_by_pack(!p.is_weighed);
        ui.set_intake_cost_price(if pack_cost > 0 { pack_cost.to_string() } else { String::new() }.into());
        ui.set_intake_paid(if pack_cost > 0 { pack_cost.to_string() } else { String::new() }.into());
        state.last_auto_intake_total = pack_cost;
        ui.set_intake_error("".into());
        recalculate_intake_preview(ui, state);
    }
}

/// Writes the receipts to disk so a restart or a power cut loses nothing (they also block closing the shift).
///
/// A receipt bound to an open cafe table order is written as empty: the order itself is already in SQLite (and is
/// loaded again when the table is chosen). Restoring it as an ordinary held receipt would sell it twice.
pub(crate) fn persist_carts(state: &AppState) {
    let Some(shift) = state.current_shift() else { return };
    let table_slot = crate::callbacks::cafe_tables::open_order_slot();
    // Hisobni bo'lish: "Alohida chek" taomlari ham stol buyurtmasida turibdi (u ham yozilmaydi).
    let part_slot = crate::callbacks::cafe_tables::split_part_slot();
    let carts: Vec<Vec<crate::db::staff::HeldLine>> = state
        .carts
        .iter()
        .enumerate()
        .map(|(slot, c)| {
            if Some(slot) == table_slot || Some(slot) == part_slot {
                return Vec::new();
            }
            // Cafe: the receipt's order type rides on its first line (empty in a shop: nothing extra is written).
            let order_type = crate::callbacks::cafe::held_order_type(slot);
            // Yetkazish: the attached phone / address / fee ride on the first line too (None everywhere else).
            let delivery = crate::callbacks::cafe_delivery::held_info(slot);
            c.iter()
                .enumerate()
                .map(|(i, l)| crate::db::staff::HeldLine {
                    product_id: l.product.id.clone(),
                    sold_as_pack: l.sold_as_pack,
                    qty: l.qty,
                    marking_code: l.marking_code.clone(),
                    note: l.note.clone(),
                    order_type: if i == 0 { order_type.clone() } else { String::new() },
                    combo: l.combo.as_ref().map(|c| c.slot_picks()).unwrap_or_default(),
                    delivery: if i == 0 { delivery.clone() } else { None },
                    variant_id: l.variant_id.clone(),
                })
                .collect()
        })
        .collect();
    if let Err(err) = state.db.save_held_carts(&shift.id, &carts) {
        tracing::warn!(error = %err, "Kutayotgan cheklarni saqlab bo'lmadi");
    }
}

/// Brings back the receipts a cashier left on hold in their open shift (after a restart or a sign-in).
pub(crate) fn restore_carts(state: &mut AppState) {
    state.reset_carts();
    let Some(shift) = state.current_shift() else { return };
    let saved = state.db.load_held_carts(&shift.id).unwrap_or_default();
    let mut carts: Vec<Vec<CartLine>> = Vec::new();
    // Cafe: (restored slot, order type) — read before the lines are filtered (the first line may be gone).
    let mut order_types: Vec<(usize, String)> = Vec::new();
    let mut deliveries: Vec<(usize, crate::cafe::delivery::DeliveryInfo)> = Vec::new();
    for lines in saved.into_iter().take(crate::app_state::MAX_HELD_CARTS) {
        let order_type = lines.first().map(|l| l.order_type.clone()).unwrap_or_default();
        let delivery = lines.first().and_then(|l| l.delivery.clone());
        let restored: Vec<CartLine> = lines
            .into_iter()
            .filter_map(|l| {
                let product = state.db.get_line_product(&l.product_id, l.variant_id.as_deref()).ok().filter(|p| p.is_active)?;
                // Kombo: tanlangan tarkib joriy ta'rif bo'yicha qayta yig'iladi (narx / nomlar yangilanadi).
                let combo = if l.combo.is_empty() {
                    None
                } else {
                    state.db.cafe_combo(&product.id).ok().flatten().map(|d| crate::cafe::combos::resolve_pick(&d, &l.combo))
                };
                Some(CartLine { list_price: Default::default(), product, sold_as_pack: l.sold_as_pack, qty: l.qty, marking_code: l.marking_code, note: l.note, combo, variant_id: l.variant_id })
            })
            .collect();
        if !restored.is_empty() {
            if !order_type.is_empty() {
                order_types.push((carts.len(), order_type));
            }
            if let Some(d) = delivery {
                deliveries.push((carts.len(), d));
            }
            carts.push(restored);
        }
    }
    if !carts.is_empty() {
        state.carts = carts;
        crate::callbacks::cafe::restore_held_order_types(&order_types);
        crate::callbacks::cafe_delivery::restore_held(&deliveries);
    }
}

/// Hides the big "QAYTIM BERING" card (a new customer, a new cashier, a sign-out).
pub(crate) fn clear_done_card(ui: &MainWindow, state: &AppState) {
    state.done_card_sig.set(None);
    ui.set_done_title("".into());
    ui.set_done_amount("".into());
    ui.set_done_info("".into());
    ui.set_done_receipt("".into());
    ui.set_done_sale_id("".into());
    ui.set_done_print_failed(false);
}

pub(crate) fn refresh_cart_ui(ui: &MainWindow, state: &AppState) {
    // Ulgurji narx: faol chek narx ro'yxati / miqdor narxi bo'yicha qayta narxlanadi (modul o'chiq: inert).
    crate::callbacks::wholesale::reprice_active(ui, state);
    // The change card belongs to the receipt that was on screen when the sale ended: any change to it (a scan,
    // another slot, a removed line) means the next customer has started.
    if let Some(sig) = state.done_card_sig.get() {
        if sig != state.active_cart_signature() {
            clear_done_card(ui, state);
        }
    }
    let items: Vec<CartItemRow> = state
        .active_cart()
        .iter()
        .enumerate()
        .map(|(i, line)| CartItemRow {
            product_id: line.product.id.clone().into(),
            name: line.display_name().into(),
            barcode: line.product.barcode.clone().into(),
            pack_qty: line.product.pack_qty as i32,
            sold_as_pack: line.sold_as_pack,
            qty: line.qty.clamp(0, i32::MAX as i64) as i32,
            unit_price_text: if line.is_weighed() {
                format!("{} so'm/{}", format_uzs(line.unit_price()), line.unit_code())
            } else {
                format!("{} so'm", format_uzs(line.unit_price()))
            }
            .into(),
            price_plain: format_uzs(line.unit_price()).into(),
            line_total_text: format_uzs(line.line_total()).into(),
            stock_qty: line.product.stock_qty.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
            is_weighed: line.is_weighed(),
            qty_text: if line.is_weighed() { crate::weight::format_qty_receipt(line.qty, line.unit_code()) } else { line.qty.to_string() }.into(),
            stock_text: crate::weight::stock_label_unit(line.unit_code(), line.product.stock_qty, 1).into(),
            low_stock: (line.product.is_low_stock() || line.product.is_out_of_stock())
                && !crate::callbacks::cafe::stockless(&state.db, &line.product.id),
            is_marked: line.product.is_marked,
            has_marking: line.marking_code.is_some(),
            is_last_scanned: state.last_scanned_idx == Some(i),
        })
        .collect();

    let selected = state.last_scanned_idx.and_then(|i| state.active_cart().get(i).map(|l| (i, l)));
    ui.set_selected_name(selected.map(|(_, l)| l.product.name.clone()).unwrap_or_default().into());
    ui.set_selected_index(selected.map(|(i, _)| i as i32).unwrap_or(0));
    ui.set_selected_weighed(selected.is_some_and(|(_, l)| l.is_weighed()));
    ui.set_selected_unit(selected.map(|(_, l)| l.unit_code()).unwrap_or("dona").into());
    {
        let cart = state.active_cart();
        let pieces: i64 = cart.iter().filter(|l| !l.is_weighed()).map(|l| l.qty).sum();
        let weighed = cart.iter().filter(|l| l.is_weighed()).count();
        let text = if cart.is_empty() {
            "Savat bo'sh".to_string()
        } else if weighed > 0 {
            format!("{} tovar · {} dona + tarozi", cart.len(), pieces)
        } else {
            format!("{} tovar · {} dona", cart.len(), pieces)
        };
        ui.set_total_count_text(text.into());
    }
    ui.set_cart_items(ModelRc::new(VecModel::from(items)));
    ui.set_active_cart_slot(state.active_slot as i32);
    let held: Vec<HeldCartRow> = state
        .carts
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let active = i == state.active_slot;
            let pieces: i64 = c.iter().filter(|l| !l.is_weighed()).map(|l| l.qty).sum();
            let weighed = c.iter().filter(|l| l.is_weighed()).count();
            let sum: i64 = c.iter().map(CartLine::line_total).fold(0i64, i64::saturating_add);
            let age = state.held_at.get(&i).map(|t| t.elapsed().as_secs() / 60);
            let title = if active && c.is_empty() {
                format!("Chek {} · bo'sh", i + 1)
            } else if active {
                format!("Chek {} · hozir", i + 1)
            } else {
                match age {
                    Some(m) if m >= 1 => format!("Chek {} · {} daq", i + 1, m),
                    _ => format!("Chek {}", i + 1),
                }
            };
            let count_text = if c.is_empty() && active {
                "yangi sotuv".to_string()
            } else if c.is_empty() {
                "bo'sh".to_string()
            } else if weighed > 0 {
                format!("{} dona + {} tarozi", pieces, weighed)
            } else {
                format!("{} dona", pieces)
            };
            HeldCartRow {
                index: i as i32,
                title: title.into(),
                count_text: count_text.into(),
                sum_text: if c.is_empty() { "".into() } else { format!("{} so'm", format_uzs(sum)).into() },
                active,
            }
        })
        .collect();
    ui.set_held_carts(ModelRc::new(VecModel::from(held)));

    let subtotal = state.subtotal();
    let discount = parse_i64_digits(&ui.get_discount_input()).clamp(0, subtotal);
    // Kafe bonus (keshbek) chegirma kabi ayiriladi (do'kon / modul o'chiq -> 0, so'rovsiz).
    let bonus = crate::callbacks::cafe_loyalty::bonus_for(state, subtotal - discount);
    let discount = discount + bonus;
    // Kafe: xizmat haqi jamiga qo'shiladi (do'konda 0).
    let service = crate::callbacks::cafe::service_charge_at(&state.db, state.active_slot, subtotal - discount);
    // Kafe yetkazish: narxi jamiga qo'shiladi (do'kon / boshqa tur -> 0).
    let delivery = crate::callbacks::cafe_delivery::fee_at(state);
    let total = subtotal - discount + service + delivery;
    ui.set_total_text(format_uzs(total).into());
    // Mijoz ekrani: the receipt goes to the in-memory snapshot the Wi-Fi page polls (nothing at all while off).
    if crate::customer_display::HUB.is_enabled() {
        let extras = crate::customer_display::Extras { discount: discount - bonus, bonus, service, delivery, total };
        crate::customer_display::HUB.publish_cart(
            crate::customer_display::cart_view(state.active_cart(), extras),
            state.active_cart_signature(),
        );
    }
    crate::callbacks::cafe::refresh_cart_side(ui, state, subtotal - discount);
    crate::callbacks::cafe_loyalty::refresh_ui(ui, state, bonus);
    crate::callbacks::cafe_delivery::refresh_ui(ui, state);
    // After the cafe hook: a table receipt has just been saved as an open order, so it is left out (see above).
    persist_carts(state);

    refresh_pay_ui(ui, total);
}

/// Recomputes everything the payment block shows from the three typed amounts.
pub(crate) fn refresh_pay_ui(ui: &MainWindow, total: i64) {
    use crate::view::pay_entry::{field_text, summarize};
    let sum = summarize(total, &ui.get_cash_input(), &ui.get_card_input(), &ui.get_debt_input());
    ui.set_cash_text(if sum.cash_auto { String::new() } else { field_text(&ui.get_cash_input()) }.into());
    ui.set_card_text(field_text(&ui.get_card_input()).into());
    ui.set_debt_text(field_text(&ui.get_debt_input()).into());
    ui.set_cash_auto(sum.cash_auto);
    ui.set_pay_error(sum.error.clone().unwrap_or_default().into());
    ui.set_change_text(format!("{} so'm", format_uzs(sum.change)).into());
    let (alloc, status) = crate::view::pay_entry::alloc_lines(total, &sum);
    ui.set_pay_alloc_text(alloc.into());
    ui.set_pay_alloc_status(status.into());

    // Banknote buttons follow the total; a note chosen for another total is dropped.
    let chips = crate::view::pay_entry::quick_cash_chips(total);
    ui.set_cash_chips(ModelRc::new(VecModel::from(
        chips.iter().map(|c| (*c).clamp(0, i64::from(i32::MAX)) as i32).collect::<Vec<i32>>(),
    )));
    ui.set_cash_chip_labels(ModelRc::new(VecModel::from(
        chips.iter().map(|c| SharedString::from(crate::view::pay_entry::quick_cash_label(*c))).collect::<Vec<SharedString>>(),
    )));
    let chosen = i64::from(ui.get_quick_cash());
    if chosen != 0 && !chips.contains(&chosen) {
        ui.set_quick_cash(0);
    }
}

/// Back to "all cash, exact".
pub(crate) fn reset_pay_inputs(ui: &MainWindow) {
    ui.set_cash_input("".into());
    ui.set_card_input("".into());
    ui.set_debt_input("".into());
    ui.set_active_pay(0);
}

pub(crate) fn refresh_kpis_only(ui: &MainWindow, state: &AppState) {
    if let Ok(kpis) = state.db.get_warehouse_kpis() {
        ui.set_kpi_products_count(format!("{} ta", kpis.total_products).into());
        ui.set_kpi_cost_value(format_uzs(kpis.total_cost_value).into());
        ui.set_kpi_sale_value(format_uzs(kpis.total_sale_value).into());
        ui.set_kpi_proj_profit(format!("+{}", format_compact_uzs(kpis.projected_profit).replace(" so'm", "")).into());
        ui.set_kpi_low_count(format!("{} ta", kpis.low_stock_count + kpis.out_of_stock_count).into());
        ui.set_count_all(kpis.total_products as i32);
        ui.set_count_low(kpis.low_stock_count as i32);
        ui.set_count_out(kpis.out_of_stock_count as i32);
    }
    let sold = state.db.sold_units_last_30_days().unwrap_or_default();
    let dead = state
        .db
        .search_products("", ProductFilter::All, None, 100_000)
        .unwrap_or_default()
        .iter()
        .filter(|p| p.stock_qty > 0 && sold.get(&p.id).copied().unwrap_or(0) == 0)
        .count();
    ui.set_count_dead(dead as i32);
    ui.set_count_expiring(state.db.expiring_count(crate::db::intake::EXPIRY_SOON_DAYS).unwrap_or(0) as i32);
    refresh_order_rows(ui, state);
}

/// Fills the Ombor "Buyurtma" list: products at or below their minimum stock, grouped by supplier.
pub(crate) fn refresh_order_rows(ui: &MainWindow, state: &AppState) {
    use crate::db::reorder::{format_need, group_by_supplier, NO_SUPPLIER};
    let items = state.db.order_list().unwrap_or_default();
    ui.set_count_order(items.len() as i32);
    let mut rows: Vec<OrderRow> = Vec::new();
    for g in group_by_supplier(items) {
        let title = if g.supplier.is_empty() { NO_SUPPLIER.to_string() } else { g.supplier.clone() };
        rows.push(OrderRow {
            id: "".into(),
            is_header: true,
            title: title.into(),
            sub: format!("{} ta tovar", g.items.len()).into(),
            need: "".into(),
        });
        for it in g.items {
            let measured = crate::weight::is_measured_unit(&it.unit);
            let stock = match crate::db::negative_stock_text(it.stock_qty) {
                Some(minus) if !measured => minus,
                _ => crate::weight::stock_label_unit(&it.unit, it.stock_qty, it.pack_qty),
            };
            let min = crate::weight::stock_label_unit(&it.unit, it.min_qty, it.pack_qty);
            let max_part = if it.max_qty > 0 {
                format!(" · max {}", crate::weight::stock_label_unit(&it.unit, it.max_qty, it.pack_qty))
            } else {
                String::new()
            };
            rows.push(OrderRow {
                id: it.product_id.clone().into(),
                is_header: false,
                title: it.name.clone().into(),
                sub: format!("Qoldiq: {stock} · min {min}{max_part}").into(),
                need: format_need(it.need, it.pack_qty, &it.unit).into(),
            });
        }
    }
    ui.set_order_rows(ModelRc::new(VecModel::from(rows)));
}

/// The "Vozvrat" button of a receipt (and a scanned receipt QR): refunds are owner-only, so without a fresh owner
/// approval (or the owner's own Ombor session) the Ombor PIN is asked first; after it the split dialog opens.
pub(crate) fn request_refund(ui: &MainWindow, st: &mut AppState, sale_id: &str) {
    let authorized = st.refund_authorized_until.map(|until| Instant::now() < until).unwrap_or(false);
    if authorized || ui.global::<Theme>().get_is_ombor() {
        // Only the owner's own Ombor session counts as the owner's approval.
        st.refund_approver = st.ombor_owner().map(|o| o.full_name);
        perform_refund(ui, st, sale_id);
    } else {
        st.pending_refund = Some(sale_id.to_string());
        st.pin_buffer.clear();
        ui.set_pin_length(0);
        ui.set_pin_error("Vozvrat uchun Ombor PIN-kodini kiriting".into());
        ui.set_pin_modal_open(true);
    }
}

/// A scanned receipt QR (`BBCHK...`, see `hardware::receipt_code`): checks that this kassa has the receipt and that it
/// can still be refunded BEFORE asking for the PIN, then opens it like the receipt's "Vozvrat" button (the whole
/// receipt is preselected; the cashier still chooses how the money goes back).
pub(crate) fn open_refund_from_scan(ui: &MainWindow, st: &mut AppState, sale_id: &str) {
    match st.db.get_sale_with_items(sale_id) {
        Ok(Some(sale)) if sale.is_refund => {
            set_toast(ui, st, "Bu vozvrat cheki: uni qaytarib bo'lmaydi", true);
            return;
        }
        Ok(Some(_)) => {}
        Ok(None) => {
            set_toast(ui, st, "Chek topilmadi: u boshqa kassada sotilgan bo'lishi mumkin", true);
            return;
        }
        Err(err) => {
            set_toast(ui, st, &format!("Chekni qidirishda xato: {err}"), true);
            return;
        }
    }
    match st.db.sale_already_refunded(sale_id) {
        Ok(true) => {
            set_toast(ui, st, "Bu chek allaqachon qaytarilgan", true);
            return;
        }
        Ok(false) => {}
        Err(err) => {
            set_toast(ui, st, &format!("Chekni qidirishda xato: {err}"), true);
            return;
        }
    }
    // a refund already open for another receipt is replaced by the scanned one
    if ui.get_refund_modal_open() {
        st.refund_draft = None;
        ui.set_refund_modal_open(false);
    }
    request_refund(ui, st, sale_id);
}

/// Opens the refund split dialog for a receipt (prefilled with how it was paid). Nothing is refunded yet.
pub(crate) fn perform_refund(ui: &MainWindow, st: &mut AppState, sale_id: &str) {
    let sale = match st.db.get_sale_with_items(sale_id) {
        Ok(Some(s)) if !s.is_refund => s,
        Ok(_) => {
            set_toast(ui, st, "Bu chekni qaytarib bo'lmaydi", true);
            return;
        }
        Err(err) => {
            set_toast(ui, st, &format!("Vozvrat xatosi: {err}"), true);
            return;
        }
    };
    let (cash, card, debt) = sale.split_amounts();
    let label = sale.display_number(st.db.kassa_no());
    st.refund_draft = Some((sale.id.clone(), sale.total_uzs, label.clone(), debt > 0));
    ui.set_refund_title(format!("Vozvrat: Chek {label}").into());
    ui.set_refund_total_text(format_uzs(sale.total_uzs).into());
    ui.set_refund_debt_allowed(debt > 0);
    ui.set_refund_active(0);
    set_refund_inputs(ui, cash, card, debt);
    refresh_refund_ui(ui, st);
    ui.set_refund_modal_open(true);
}

fn set_refund_inputs(ui: &MainWindow, cash: i64, card: i64, debt: i64) {
    let f = |v: i64| if v > 0 { v.to_string() } else { String::new() };
    ui.set_refund_cash_input(f(cash).into());
    ui.set_refund_card_input(f(card).into());
    ui.set_refund_debt_input(f(debt).into());
}

pub(crate) fn refresh_refund_ui(ui: &MainWindow, st: &AppState) {
    use crate::view::pay_entry::{field_text, summarize_refund};
    let Some((_, total, _, _)) = &st.refund_draft else { return };
    let (_, err) = summarize_refund(*total, &ui.get_refund_cash_input(), &ui.get_refund_card_input(), &ui.get_refund_debt_input());
    ui.set_refund_cash_text(field_text(&ui.get_refund_cash_input()).into());
    ui.set_refund_card_text(field_text(&ui.get_refund_card_input()).into());
    ui.set_refund_debt_text(field_text(&ui.get_refund_debt_input()).into());
    ui.set_refund_error(err.unwrap_or_default().into());
}

/// Executes the refund with the split the cashier entered and refreshes every dependent screen.
pub(crate) fn execute_refund(ui: &MainWindow, st: &mut AppState) {
    use crate::view::pay_entry::summarize_refund;
    let Some((sale_id, total, _, _)) = st.refund_draft.clone() else { return };
    let (split, err) = summarize_refund(total, &ui.get_refund_cash_input(), &ui.get_refund_card_input(), &ui.get_refund_debt_input());
    if let Some(e) = err {
        set_toast(ui, st, &e, true);
        return;
    }
    let cashier = ui.get_active_user().to_string();
    let Some(shift) = st.current_shift() else {
        set_toast(ui, st, "Vozvrat uchun avval smenani oching", true);
        return;
    };
    let approver = st.refund_approver.clone();
    match st.db.refund_sale_approved(&sale_id, &cashier, Some(split), Some(&shift.id), approver.as_deref()) {
        Ok(ref_sale) => {
            st.refund_draft = None;
            st.refund_approver = None;
            ui.set_refund_modal_open(false);
            refresh_shift_and_receipts(ui, st);
            refresh_nasiya_customers(ui, st);
            refresh_products_and_kpis(ui, st, "");
            refresh_analytics_and_suppliers(ui, st);
            ui.set_refund_result(
                format!("Vozvrat bajarildi: Chek {} - {} so'm", ref_sale.display_number(st.db.kassa_no()), format_uzs(ref_sale.total_uzs.abs())).into(),
            );
            set_toast(ui, st, &format!("Vozvrat bajarildi (Chek {})", ref_sale.display_number(st.db.kassa_no())), false);
        }
        // Keep the dialog open: the cashier can change the split (e.g. nasiya can no longer be reduced).
        Err(err) => set_toast(ui, st, &format!("Vozvrat xatosi: {err}"), true),
    }
}

/// Margin (in percent of the purchase price) below which a product gets the "FOYDA PAST" badge.
pub(crate) const LOW_MARGIN_PERCENT: f64 = 10.0;

/// The one extra badge of a product row (besides TUGAGAN / KAM QOLDI): `(text, tone)` with tone 1 red, 2 amber,
/// 3 blue, or `("", 0)`. Priority: expiry, not selling, low profit.
pub(crate) fn extra_badge(
    expiry_days_left: Option<i64>,
    not_sold_days: Option<i64>,
    low_margin: bool,
) -> (String, i32) {
    if let Some(d) = expiry_days_left {
        return if d < 0 {
            ("MUDDATI O'TGAN".to_string(), 1)
        } else if d == 0 {
            ("MUDDATI BUGUN".to_string(), 1)
        } else {
            (format!("MUDDATI {d} KUN"), 2)
        };
    }
    if let Some(d) = not_sold_days {
        return (if d >= 1 { format!("{d} KUN SOTILMADI") } else { "SOTILMAYAPTI".to_string() }, 3);
    }
    if low_margin {
        return ("FOYDA PAST".to_string(), 2);
    }
    (String::new(), 0)
}

/// `+33%`, `-5%`, or an em dash when the purchase price is unknown.
pub(crate) fn margin_label(cost: i64, sale: i64) -> String {
    if cost <= 0 {
        return "\u{2014}".to_string();
    }
    let pct = ((sale - cost) as f64 / cost as f64 * 100.0).round() as i64;
    if pct >= 0 { format!("+{pct}%") } else { format!("{pct}%") }
}

pub(crate) fn refresh_products_only(ui: &MainWindow, state: &AppState, query: &str) {
    // Purchase prices and margins exist only for the owner; the clerk's and cashier's lists never carry them.
    let show_cost = ui.global::<Theme>().get_is_ombor() && ui.get_is_owner_session();
    // History-sized aggregates: served from a cache that refreshes on every sale/intake/write-off (or after a minute),
    // so a keystroke in the Ombor search never rescans the whole sales history.
    let insights = state.db.product_insights();
    let expiring = &insights.expiring;
    let sold_30d = &insights.sold_30d;
    let last_sale_days = &insights.last_sale_days;
    let today = chrono::Utc::now();
    // The "Muddati" / "Sotilmayapti" chips filter after the search, so they must see every product (not only the
    // first page of the plain list).
    let limit = if state.expiry_only || state.dead_only { 100_000 } else { 200 };
    let list = state
        .db
        .search_products(query, state.ombor_filter, Some("Ichimliklar"), limit)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| state.price_filter.map_or(true, |price| p.sale_price == price))
        .filter(|p| !state.expiry_only || expiring.contains_key(&p.id))
        .filter(|p| !state.dead_only || (p.stock_qty > 0 && sold_30d.get(&p.id).copied().unwrap_or(0) == 0))
        .collect::<Vec<_>>();
    // O'lcham / rang: products with variants say how many (the per-variant stock is in the Variantlar window).
    let variant_counts = if ui.global::<Modules>().get_variants() {
        state.db.variant_counts().unwrap_or_default()
    } else {
        std::collections::HashMap::new()
    };

    let rows: Vec<ProductRow> = list
        .into_iter()
        .map(|p| {
            let status = if p.is_out_of_stock() {
                2
            } else if p.is_low_stock() {
                1
            } else {
                0
            };
            // Line 1 = status / blok text, line 2 = total. Weighed goods: "Tarozi" + `12,5 kg`.
            let stock_packs_text = if p.is_weighed {
                if p.stock_qty < 0 {
                    "Tarozi (Minus!)".to_string()
                } else if p.is_out_of_stock() {
                    "Tarozi (Tugagan!)".to_string()
                } else if p.is_low_stock() {
                    "Tarozi (Kam!)".to_string()
                } else {
                    "Tarozi".to_string()
                }
            } else if let Some(minus) = crate::db::negative_stock_text(p.stock_qty) {
                minus
            } else if p.is_out_of_stock() {
                "0 dona (Tugagan!)".to_string()
            } else if p.is_low_stock() {
                format!("{} (Kam!)", format_stock_packs(p.stock_qty, p.pack_qty))
            } else {
                format_stock_packs(p.stock_qty, p.pack_qty)
            };
            let stock_total_text = if p.is_weighed {
                crate::weight::format_qty_stock(p.stock_qty, p.unit_code())
            } else {
                format!("Jami: {} dona", p.stock_qty)
            };
            let unit_name = p.unit_code();
            let per_kg = |v: i64| format!("{} so'm/{}", format_uzs(v), unit_name);
            let low_margin = show_cost && p.cost_price > 0 && p.margin_percent() < LOW_MARGIN_PERCENT;
            let dead = p.stock_qty > 0 && sold_30d.get(&p.id).copied().unwrap_or(0) == 0;
            let not_sold_days = if dead {
                Some(last_sale_days.get(&p.id).copied().unwrap_or_else(|| {
                    chrono::DateTime::parse_from_rfc3339(&p.created_at)
                        .map(|t| (today - t.with_timezone(&chrono::Utc)).num_days().max(0))
                        .unwrap_or(0)
                }))
            } else {
                None
            };
            let (extra_text, extra_tone) = extra_badge(
                if p.stock_qty > 0 { expiring.get(&p.id).copied() } else { None },
                not_sold_days,
                low_margin,
            );

            ProductRow {
                id: p.id.clone().into(),
                name: p.name.clone().into(),
                barcode: p.barcode.clone().into(),
                sku: p.sku.clone().into(),
                is_weighed: p.is_weighed,
                pack_qty: p.pack_qty as i32,
                pack_label: if p.is_weighed {
                    format!("tarozi ({})", p.unit_code())
                } else if p.pack_qty > 1 {
                    format!("1 bl = {} ta", p.pack_qty)
                } else {
                    "Dona".to_string()
                }
                .into(),
                stock_packs_text: stock_packs_text.into(),
                stock_total_text: stock_total_text.into(),
                stock_status: status,
                cost_unit_text: if !show_cost {
                    String::new()
                } else if p.is_weighed {
                    per_kg(p.cost_price)
                } else {
                    format!("{} so'm", format_uzs(p.cost_price))
                }
                .into(),
                cost_pack_text: if show_cost && !p.is_weighed { format!("{}/bl", format_uzs(p.effective_pack_cost_price())) } else { String::new() }.into(),
                sale_unit_text: if p.is_weighed { per_kg(p.sale_price) } else { format!("{} so'm", format_uzs(p.sale_price)) }.into(),
                sale_pack_text: if p.is_weighed { String::new() } else { format!("{}/bl", format_uzs(p.effective_pack_sale_price())) }.into(),
                margin_text: if show_cost { margin_label(p.cost_price, p.sale_price) } else { String::new() }.into(),
                margin_tone: if !show_cost || p.cost_price <= 0 {
                    0
                } else if p.sale_price < p.cost_price {
                    2
                } else if low_margin {
                    1
                } else {
                    0
                },
                extra_badge: extra_text.into(),
                extra_tone: extra_tone,
                category: p.category.into(),
                cost_plain: if show_cost && !p.is_weighed { format_uzs(p.cost_price) } else if show_cost { format_uzs(p.cost_price) } else { String::new() }.into(),
                sale_plain: format_uzs(p.sale_price).into(),
                // second line "jami N dona" only when the first line is in blocks (otherwise it would repeat itself)
                total_plain: match variant_counts.get(&p.id) {
                    Some(n) => format!("{n} variant (o'lcham / rang)"),
                    None if p.is_weighed || p.pack_qty <= 1 || p.stock_qty < p.pack_qty => String::new(),
                    None => format!("jami {} dona", p.stock_qty),
                }
                .into(),
                stock_plain: if p.is_weighed {
                    crate::weight::format_qty_stock(p.stock_qty, unit_name)
                } else if let Some(minus) = crate::db::negative_stock_text(p.stock_qty) {
                    minus
                } else if p.stock_qty <= 0 {
                    "0 dona".to_string()
                } else {
                    format_stock_packs(p.stock_qty, p.pack_qty)
                }
                .into(),
            }
        })
        .collect();
    // Kafe rejimi: qoldiqsiz taomlar "Taom" (do'konda qatorlar o'zgarmaydi).
    let rows = crate::callbacks::cafe_menu_admin::mark_dish_rows(&state.db, state.ombor_filter, rows);

    ui.set_products(ModelRc::new(VecModel::from(rows)));
}

pub(crate) fn refresh_products_and_kpis(ui: &MainWindow, state: &AppState, query: &str) {
    refresh_kpis_only(ui, state);
    refresh_products_only(ui, state, query);
}

pub(crate) fn load_settings_into_ui(ui: &MainWindow, db: &Database) {
    crate::callbacks::receipt_cfg::refresh_profile_summary(ui, db);
    ui.set_set_store_name(db.get_setting("store_name").ok().flatten().unwrap_or_else(|| "Bari Biz!".into()).into());
    ui.set_set_owner_name(db.get_setting("owner_name").ok().flatten().unwrap_or_else(|| "Do'kon egasi".into()).into());
    let stored_phone = db.get_setting("owner_phone").ok().flatten().unwrap_or_default();
    ui.set_set_owner_phone(validation::extract_uz_local_digits(&stored_phone).into());
    // The PIN is stored hashed and never goes back into the UI.
    ui.set_set_new_pin("".into());
    ui.set_ombor_pin_is_set(db.has_ombor_pin());
    ui.set_set_printer_name(db.get_setting("printer_name").ok().flatten().unwrap_or_else(|| "XP-80C".into()).into());
    ui.set_set_sync_url(
        db.get_setting("sync_url")
            .ok()
            .flatten()
            .unwrap_or_else(|| crate::db::DEFAULT_SERVER_URL.into())
            .into(),
    );
}

pub(crate) fn refresh_shift_and_receipts(ui: &MainWindow, state: &AppState) {
    // Only the signed-in cashier's own shift is shown; with no shift every figure reads zero.
    {
        let shift = state.current_shift().unwrap_or_default();
        let grand = shift.totals().net_revenue;
        ui.set_shift_number(format!("#{}", shift.shift_number).into());
        ui.set_shift_opened_at(format_tashkent_time(&shift.opened_at, true).into());
        ui.set_shift_sales_count(shift.total_sales_count as i32);
        ui.set_shift_cash_sales(format!("{} so'm", format_uzs(shift.total_cash_sales)).into());
        ui.set_shift_card_sales(format!("{} so'm", format_uzs(shift.total_card_sales)).into());
        ui.set_shift_debt_sales(format!("{} so'm", format_uzs(shift.total_debt_sales)).into());
        ui.set_shift_refunds(format!("{} so'm", format_uzs(shift.total_refunds)).into());
        ui.set_shift_grand_total(format!("{} so'm", format_uzs(grand)).into());
        ui.set_shift_expected_cash(format!("{} so'm", format_uzs(shift.expected_cash)).into());
    }

    let closed_shifts: Vec<ClosedShiftRow> = state
        .db
        .list_closed_shifts(30)
        .unwrap_or_default()
        .into_iter()
        .map(|sh| {
            let grand = sh.totals().net_revenue;
            let diff = sh.cash_diff.unwrap_or(0);
            let diff_text = if diff > 0 {
                format!("+{} so'm", format_uzs(diff))
            } else if diff < 0 {
                format!("-{} so'm", format_uzs(-diff))
            } else {
                "0 so'm".to_string()
            };
            ClosedShiftRow {
                id: sh.id.into(),
                shift_number: format!("#{}", sh.shift_number).into(),
                closed_at: sh
                    .closed_at
                    .as_deref()
                    .map(|t| format_tashkent_time(t, true))
                    .unwrap_or_default()
                    .into(),
                cashier_name: sh.cashier_name.into(),
                grand_total_text: format!("{} so'm", format_uzs(grand)).into(),
                cash_diff_text: diff_text.into(),
                sales_count_text: format!("{} chek", sh.total_sales_count).into(),
            }
        })
        .collect();
    ui.set_closed_shifts(ModelRc::new(VecModel::from(closed_shifts)));

    // X-Hisobot: how the expected drawer cash is made up (same lines as the Z close screen).
    let x_lines: Vec<KvRow> = match state.current_shift() {
        Some(shift) => x_cash_lines(&state.db.shift_breakdown(&shift.id).unwrap_or_default())
            .into_iter()
            // Kafe yetkazish: kuryerlar bo'yicha qatorlar (do'konda / yetkazmasiz bo'sh).
            .chain(crate::cafe::delivery::screen_rows(&state.db, &shift.id))
            .chain(state.db.shift_exchange_rows(&shift.id))
            .map(|(label, value, red)| KvRow { label: label.into(), value: value.into(), kind: i32::from(red) })
            .collect(),
        None => Vec::new(),
    };
    ui.set_x_lines(ModelRc::new(VecModel::from(x_lines)));

    refresh_receipts(ui, state);
}

/// Pure part of the Cheklar filter: `filter` 0 hammasi, 1 naqd, 2 karta, 3 nasiya, 4 vozvrat; `query` is matched
/// against the receipt number text. `split` is (cash, card, debt) of the receipt.
pub(crate) fn receipt_matches(filter: i32, query: &str, number: &str, is_refund: bool, split: (i64, i64, i64)) -> bool {
    let q = query.trim().to_lowercase();
    if !q.is_empty() && !number.to_lowercase().contains(&q) {
        return false;
    }
    let (cash, card, debt) = split;
    match filter {
        1 => !is_refund && cash > 0,
        2 => !is_refund && card > 0,
        3 => !is_refund && debt > 0,
        4 => is_refund,
        _ => true,
    }
}

/// Most receipts one date chip shows / one number search returns.
const RECEIPT_LIST_LIMIT: i64 = 500;
const RECEIPT_SEARCH_LIMIT: i64 = 200;

/// UTC bounds `[from, to)` of a Cheklar date chip, by Tashkent calendar days: 0 Bugun, 1 Kecha, 2 Hafta (today and
/// the six days before). Anything else counts as Bugun.
pub(crate) fn receipt_date_range(chip: i32, now: chrono::DateTime<chrono::Utc>) -> (String, String) {
    use chrono::TimeZone;
    let tz = crate::db::tashkent_offset();
    let today = now.with_timezone(&tz).date_naive();
    let (first_back, last_back) = match chip {
        1 => (1, 1),
        2 => (6, 0),
        _ => (0, 0),
    };
    let start_day = today - chrono::Duration::days(first_back);
    let end_day = today - chrono::Duration::days(last_back) + chrono::Duration::days(1);
    let to_utc = |d: chrono::NaiveDate| {
        d.and_hms_opt(0, 0, 0)
            .and_then(|naive| tz.from_local_datetime(&naive).single())
            .map(|dt| dt.with_timezone(&chrono::Utc))
            .unwrap_or(now)
    };
    (to_utc(start_day).to_rfc3339(), to_utc(end_day).to_rfc3339())
}

/// `(label, value, red)` lines of how the expected drawer cash is made up (X-Hisobot card).
pub(crate) fn x_cash_lines(b: &crate::db::shift_report::ShiftBreakdown) -> Vec<(String, String, bool)> {
    let mut lines = vec![
        ("Smena ochilganda".to_string(), format_uzs(b.opening), false),
        (format!("Naqd savdo ({} chek)", b.cash_sales_count), format!("+ {}", format_uzs(b.cash_sales)), false),
        ("Aralash chekdagi naqd qism".to_string(), format!("+ {}", format_uzs(b.mixed_cash)), false),
        ("Vozvrat (naqd qismi)".to_string(), format!("- {}", format_uzs(b.refund_cash)), b.refund_cash > 0),
        (format!("Kassadan pul chiqarish ({} ta)", b.out_count), format!("- {}", format_uzs(b.out_total)), b.out_total > 0),
        ("Kassaga pul qo'yish".to_string(), format!("+ {}", format_uzs(b.in_total)), false),
    ];
    if b.other != 0 {
        let value = if b.other < 0 { format!("- {}", format_uzs(-b.other)) } else { format!("+ {}", format_uzs(b.other)) };
        lines.push(("Nasiya to'lovi va boshqa".to_string(), value, b.other < 0));
    }
    lines
}

/// Fills the Cheklar / Vozvrat list (search + filter chips) and keeps the selected receipt's detail in step.
pub(crate) fn refresh_receipts(ui: &MainWindow, state: &AppState) {
    let kassa_no = state.db.kassa_no();
    let filter = ui.get_receipt_filter();
    let query = ui.get_receipt_search().to_string();
    // A typed number searches every receipt in the database; with nothing typed the date chip decides.
    let (from, to, limit) = if query.trim().is_empty() {
        let (a, b) = receipt_date_range(ui.get_receipts_date_index(), chrono::Utc::now());
        (Some(a), Some(b), RECEIPT_LIST_LIMIT)
    } else {
        (None, None, RECEIPT_SEARCH_LIMIT)
    };
    let receipts: Vec<ReceiptRow> = state
        .db
        .list_sales_filtered(from.as_deref(), to.as_deref(), &query, kassa_no, limit)
        .unwrap_or_default()
        .into_iter()
        .filter(|s| receipt_matches(filter, &query, &s.display_number(kassa_no), s.is_refund, s.split_amounts()))
        .map(|s| ReceiptRow {
            receipt_number: format!("Chek {}", s.display_number(kassa_no)).into(),
            id: s.id.clone().into(),
            created_at: format_tashkent_time(&s.created_at, true).into(),
            payment_label: if !s.customer_name.is_empty() {
                format!("{} • {}", s.payment_summary(), s.customer_name)
            } else {
                s.payment_summary()
            }
            .into(),
            total_text: format!("{} so'm", format_uzs(s.total_uzs)).into(),
            is_refund: s.is_refund,
        })
        .collect();
    ui.set_recent_receipts(ModelRc::new(VecModel::from(receipts)));
    let selected = ui.get_receipt_detail().id.to_string();
    fill_receipt_detail(ui, state, &selected);
}

/// Loads one receipt (header, lines, payment split) into the detail panel; an unknown / empty id clears it.
pub(crate) fn fill_receipt_detail(ui: &MainWindow, state: &AppState, sale_id: &str) {
    let sale = if sale_id.is_empty() { None } else { state.db.get_sale_with_items(sale_id).ok().flatten() };
    let Some(sale) = sale else {
        ui.set_receipt_detail(ReceiptDetail::default());
        return;
    };
    let kassa_no = state.db.kassa_no();
    let (cash, card, debt) = sale.split_amounts();
    let money = |v: i64| if v == 0 { String::new() } else { format!("{} so'm", format_uzs(v.abs())) };
    let lines: Vec<ReceiptLineRow> = sale
        .items
        .iter()
        .enumerate()
        .map(|(idx, item)| ReceiptLineRow {
            name: item.product_name.clone().into(),
            qty_price_text: item.qty_price_label().into(),
            total_text: format_uzs(item.line_total).into(),
            marking_text: SharedString::default(),
            components: component_rows(&sale, idx, &item.product_id),
        })
        .collect();
    let discount = if sale.discount_uzs != 0 { format!("{} so'm", format_uzs(sale.discount_uzs.abs())) } else { String::new() };
    // Kafe sotuvi: " · Buyurtma #N" va xizmat haqi; do'konda ikkalasi "".
    let (order_suffix, service) = crate::callbacks::cafe::receipt_detail_extras(&sale);
    ui.set_receipt_detail(ReceiptDetail {
        id: sale.id.clone().into(),
        number: format!("Chek {}{order_suffix}", sale.display_number(kassa_no)).into(),
        time_text: format_tashkent_time(&sale.created_at, true).into(),
        cashier: sale.cashier_name.clone().into(),
        customer: sale.customer_name.clone().into(),
        is_refund: sale.is_refund,
        subtotal_text: format!("{} so'm", format_uzs(sale.subtotal_uzs)).into(),
        discount_text: discount.into(),
        service_text: service.into(),
        total_text: format!("{} so'm", format_uzs(sale.total_uzs)).into(),
        cash_text: money(cash).into(),
        card_text: money(card).into(),
        debt_text: money(debt).into(),
        lines: ModelRc::new(VecModel::from(lines)),
    });
}

/// Fills the nasiya picker of the sale dialog (up to 3 customers, each with the debt they owe now).
pub(crate) fn refresh_mixed_customers(ui: &MainWindow, state: &AppState, query: &str) {
    let rows: Vec<CustomerDebtRow> = state
        .db
        .list_sale_customers(query, 3)
        .unwrap_or_default()
        .into_iter()
        .map(|c| CustomerDebtRow {
            id: c.id.into(),
            full_name: c.full_name.into(),
            phone: c.phone.into(),
            debt_text: format!("{} so'm", format_uzs(c.debt_uzs)).into(),
            debt_uzs: c.debt_uzs.clamp(0, i32::MAX as i64) as i32,
            has_debt: c.debt_uzs > 0,
            last_tx_text: SharedString::default(),
        })
        .collect();
    ui.set_mixed_customers(ModelRc::new(VecModel::from(rows)));
}

pub(crate) fn refresh_nasiya_customers(ui: &MainWindow, state: &AppState) {
    let summary = state.db.customer_debt_summary().unwrap_or_default();
    ui.set_nasiya_total_debt(format!("{} so'm", format_uzs(summary.total_debt_uzs)).into());
    ui.set_nasiya_debtors_count(format!("{} ta", summary.active_debtors_count).into());
    ui.set_nasiya_repaid_today(format!("{} so'm", format_uzs(summary.repaid_today_uzs)).into());

    let query = ui.get_nasiya_search_query().to_string();
    let only_debtors = ui.get_nasiya_only_debtors();
    let raw = state
        .db
        .list_customers(&query, only_debtors)
        .unwrap_or_default();

    let mut sel_id = ui.get_selected_customer_id().to_string();
    if !sel_id.is_empty() && !raw.iter().any(|c| c.id == sel_id) {
        sel_id.clear();
    }
    if sel_id.is_empty() {
        if let Some(first) = raw.first() {
            sel_id = first.id.clone();
        }
    }

    if let Some(cust) = raw.iter().find(|c| c.id == sel_id) {
        ui.set_selected_customer_id(cust.id.clone().into());
        ui.set_selected_customer_name(cust.full_name.clone().into());
        ui.set_selected_customer_phone(cust.phone.clone().into());
        ui.set_selected_customer_debt_text(
            if cust.debt_uzs > 0 {
                format!("Qarz: {} so'm", format_uzs(cust.debt_uzs))
            } else {
                "Qarz yo'q".to_string()
            }
            .into(),
        );
        ui.set_selected_customer_debt_uzs(cust.debt_uzs.clamp(0, i32::MAX as i64) as i32);
    } else {
        ui.set_selected_customer_id("".into());
        ui.set_selected_customer_name("".into());
        ui.set_selected_customer_phone("".into());
        ui.set_selected_customer_debt_text("0 so'm".into());
        ui.set_selected_customer_debt_uzs(0);
    }

    let rows: Vec<CustomerDebtRow> = raw
        .into_iter()
        .map(|c| {
            let last_tx_text = match (c.last_tx_date.as_deref(), c.last_tx_type.as_deref(), c.last_tx_amount) {
                (Some(dt), Some(tp), Some(amt)) => {
                    let sign = if tp == "payment" { "-" } else { "+" };
                    let kind = if tp == "payment" { "To'lov" } else { "Nasiya" };
                    format!("{kind}: {sign}{} so'm • {}", format_uzs(amt), format_tashkent_time(dt, true))
                }
                _ => "Hali harakatlar yo'q".to_string(),
            };
            CustomerDebtRow {
                id: c.id.into(),
                full_name: c.full_name.into(),
                phone: c.phone.into(),
                debt_text: format!("{} so'm", format_uzs(c.debt_uzs)).into(),
                debt_uzs: c.debt_uzs.clamp(0, i32::MAX as i64) as i32,
                has_debt: c.debt_uzs > 0,
                last_tx_text: last_tx_text.into(),
            }
        })
        .collect();
    ui.set_nasiya_customers(ModelRc::new(VecModel::from(rows)));

    let txs: Vec<CustomerDebtTxRow> = state
        .db
        .list_customer_txs(if sel_id.is_empty() { None } else { Some(sel_id.as_str()) }, 40)
        .unwrap_or_default()
        .into_iter()
        .map(|t| {
            let is_payment = t.tx_type == "payment";
            let tx_type_label = if is_payment {
                if t.payment_method == "card" { "To'lov (Karta)" } else { "To'lov (Naqd)" }
            } else {
                "Nasiya"
            };
            let sign = if is_payment { "-" } else { "+" };
            CustomerDebtTxRow {
                tx_type_label: tx_type_label.into(),
                is_payment,
                amount_text: format!("{sign}{} so'm", format_uzs(t.amount_uzs)).into(),
                balance_after_text: format!("Qoldiq: {} so'm", format_uzs(t.balance_after_uzs)).into(),
                note: t.note.into(),
                created_at: format_tashkent_time(&t.created_at, true).into(),
            }
        })
        .collect();
    ui.set_nasiya_customer_txs(ModelRc::new(VecModel::from(txs)));
}

pub(crate) fn recalculate_intake_preview(ui: &MainWindow, state: &mut AppState) {
    if ui.get_intake_is_weighed() && !ui.get_intake_product_id().is_empty() {
        recalculate_weighed_intake_preview(ui, state);
        return;
    }
    let pq = (ui.get_intake_pack_qty() as i64).max(1);
    let packs = parse_i64_digits(&ui.get_intake_packs());
    let units = parse_i64_digits(&ui.get_intake_units());
    let entered_price = parse_i64_digits(&ui.get_intake_cost_price());
    let total_units = packs.saturating_mul(pq).saturating_add(units);

    let (unit_cost, total_cost) = if ui.get_intake_price_by_pack() {
        let u = (entered_price.saturating_add(pq / 2)) / pq;
        let tc = packs
            .saturating_mul(entered_price)
            .saturating_add(units.saturating_mul(u));
        (u, tc)
    } else {
        (entered_price, entered_price.saturating_mul(total_units))
    };

    // Keep `To'landi` synced with `total_cost` unless the user manually typed a partial/custom payment
    let current_paid = parse_i64_digits(&ui.get_intake_paid());
    if current_paid == state.last_auto_intake_total {
        ui.set_intake_paid(if total_cost > 0 { total_cost.to_string() } else { String::new() }.into());
        state.last_auto_intake_total = total_cost;
    }

    ui.set_intake_computed_units(format!("{total_units} dona ({packs} bl + {units} dona)").into());
    ui.set_intake_computed_unit_cost(format!("{} so'm / dona", format_uzs(unit_cost)).into());
    ui.set_intake_computed_total(format!("{} so'm", format_uzs(total_cost)).into());
}

/// Kirim preview of a weighed product: kg typed in the "units" field, price per kg.
fn recalculate_weighed_intake_preview(ui: &MainWindow, state: &mut AppState) {
    let grams = crate::weight::parse_kg(ui.get_intake_units().as_str()).unwrap_or(0);
    let price = parse_i64_digits(&ui.get_intake_cost_price());
    let total_cost = crate::weight::weighed_amount(price, grams).unwrap_or(0);

    let current_paid = parse_i64_digits(&ui.get_intake_paid());
    if current_paid == state.last_auto_intake_total {
        ui.set_intake_paid(if total_cost > 0 { total_cost.to_string() } else { String::new() }.into());
        state.last_auto_intake_total = total_cost;
    }

    let unit = crate::weight::unit_of(true, ui.get_intake_unit().as_str());
    ui.set_intake_computed_units(crate::weight::format_qty_stock(grams, unit).into());
    ui.set_intake_computed_unit_cost(format!("{} so'm / {}", format_uzs(price), unit).into());
    ui.set_intake_computed_total(format!("{} so'm", format_uzs(total_cost)).into());
}

#[cfg(test)]
mod row_badge_tests {
    use super::*;

    #[test]
    fn expiry_wins_then_not_selling_then_low_margin() {
        assert_eq!(extra_badge(Some(12), Some(70), true), ("MUDDATI 12 KUN".to_string(), 2));
        assert_eq!(extra_badge(Some(-3), None, false), ("MUDDATI O'TGAN".to_string(), 1));
        assert_eq!(extra_badge(Some(0), None, false), ("MUDDATI BUGUN".to_string(), 1));
        assert_eq!(extra_badge(None, Some(70), true), ("70 KUN SOTILMADI".to_string(), 3));
        assert_eq!(extra_badge(None, Some(0), false), ("SOTILMAYAPTI".to_string(), 3));
        assert_eq!(extra_badge(None, None, true), ("FOYDA PAST".to_string(), 2));
        assert_eq!(extra_badge(None, None, false), (String::new(), 0));
    }

    #[test]
    fn margin_label_is_signed_and_dash_without_cost() {
        assert_eq!(margin_label(9_000, 12_000), "+33%");
        assert_eq!(margin_label(11_500, 12_000), "+4%");
        assert_eq!(margin_label(10_000, 9_000), "-10%");
        assert_eq!(margin_label(0, 9_000), "\u{2014}");
    }
}

#[cfg(test)]
mod receipt_list_tests {
    use super::*;

    #[test]
    fn filter_chips_pick_receipts_by_payment_and_refund() {
        let cash = (50_000, 0, 0);
        let mixed = (20_000, 30_000, 10_000);
        assert!(receipt_matches(0, "", "K1-000001", false, cash));
        assert!(receipt_matches(1, "", "K1-000001", false, cash));
        assert!(!receipt_matches(2, "", "K1-000001", false, cash));
        assert!(receipt_matches(1, "", "K1-000002", false, mixed));
        assert!(receipt_matches(2, "", "K1-000002", false, mixed));
        assert!(receipt_matches(3, "", "K1-000002", false, mixed));
        // a refund (negative amounts) only shows under Vozvrat
        assert!(!receipt_matches(1, "", "K1-000003", true, (-50_000, 0, 0)));
        assert!(receipt_matches(4, "", "K1-000003", true, (-50_000, 0, 0)));
        assert!(!receipt_matches(4, "", "K1-000001", false, cash));
    }

    #[test]
    fn search_matches_part_of_the_number_ignoring_case_and_spaces() {
        assert!(receipt_matches(0, " 000123 ", "K1-000123", false, (1, 0, 0)));
        assert!(receipt_matches(0, "k1-0001", "K1-000123", false, (1, 0, 0)));
        assert!(!receipt_matches(0, "999", "K1-000123", false, (1, 0, 0)));
        assert!(!receipt_matches(2, "123", "K1-000123", false, (1, 0, 0)));
    }

    #[test]
    fn date_chips_cover_tashkent_days() {
        use chrono::TimeZone;
        // 2026-12-26 10:00 UTC = 15:00 in Tashkent, the 26th
        let now = chrono::Utc.with_ymd_and_hms(2026, 12, 26, 10, 0, 0).single().unwrap();
        assert_eq!(
            receipt_date_range(0, now),
            ("2026-12-25T19:00:00+00:00".to_string(), "2026-12-26T19:00:00+00:00".to_string())
        );
        assert_eq!(
            receipt_date_range(1, now),
            ("2026-12-24T19:00:00+00:00".to_string(), "2026-12-25T19:00:00+00:00".to_string())
        );
        assert_eq!(
            receipt_date_range(2, now),
            ("2026-12-19T19:00:00+00:00".to_string(), "2026-12-26T19:00:00+00:00".to_string())
        );
        // 20:30 UTC is already 01:30 on the 27th in Tashkent: "Bugun" moves on with the local calendar
        let late = chrono::Utc.with_ymd_and_hms(2026, 12, 26, 20, 30, 0).single().unwrap();
        assert_eq!(
            receipt_date_range(0, late),
            ("2026-12-26T19:00:00+00:00".to_string(), "2026-12-27T19:00:00+00:00".to_string())
        );
        // an unknown chip is Bugun
        assert_eq!(receipt_date_range(9, now), receipt_date_range(0, now));
    }

    #[test]
    fn x_cash_lines_follow_the_breakdown_and_hide_zero_other() {
        let b = crate::db::shift_report::ShiftBreakdown {
            opening: 100_000,
            cash_sales: 200_000,
            cash_sales_count: 4,
            mixed_cash: 10_000,
            refund_cash: 5_000,
            out_total: 20_000,
            out_count: 1,
            in_total: 0,
            other: 0,
            expected: 285_000,
        };
        let lines = x_cash_lines(&b);
        assert_eq!(lines.len(), 6);
        assert_eq!(lines[0], ("Smena ochilganda".to_string(), "100 000".to_string(), false));
        assert_eq!(lines[1].0, "Naqd savdo (4 chek)");
        assert!(lines[3].2 && lines[4].2);
        let with_other = crate::db::shift_report::ShiftBreakdown { other: -3_000, ..b };
        let lines = x_cash_lines(&with_other);
        assert_eq!(lines.len(), 7);
        assert_eq!(lines[6].1, "- 3 000");
        assert!(lines[6].2);
    }
}
