//! UI callbacks: checkout. Moved verbatim out of main.rs (no behaviour change).
#![allow(unused_imports)]
use crate::*;

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {


    // 8. Checkout -> SQLite atomic transaction + ESC/POS print
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_checkout_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                // A double tap / held F12 / second one-tap payment right after a sale must not sell the NEXT held
                // receipt (it became the active one the moment the paid receipt was removed).
                if checkout_cooling_down(st.last_checkout_at, Instant::now()) {
                    return;
                }
                // The owner's PIN approval is valid for exactly this one checkout.
                let oversell_approved = std::mem::take(&mut st.oversell_approved);
                let pin_approver = st.oversell_approver.take();
                if !license::sales_allowed() {
                    ui.set_license_modal_open(true);
                    set_toast(&ui, &mut st, "Litsenziya kerak — savdo vaqtincha bloklangan", true);
                    return;
                }
                if st.active_cart().is_empty() {
                    set_toast(&ui, &mut st, "Savat bo'sh — avval tovar skanerlang!", true);
                    return;
                }
                // Kafe stollari: oshxona bosqichi chop etilayotgan yoki telefon stolga yangi taom qo'shgan bo'lsa
                // to'lov rad etiladi (savat bazadagi buyurtma bilan birlashtiriladi). Do'kon / stolsiz chek: inert.
                if crate::callbacks::cafe_tables::checkout_blocked(&ui, &mut st) {
                    return;
                }
                // Kafe stop-list: savatga oldin qo'shilgan, keyin "TUGADI" bo'lgan taom to'lovni to'xtatmaydi (balki
                // tayyor), faqat sotuvdan keyin ogohlantiriladi. Do'konda / modul o'chiq: None, so'rovsiz.
                let stop_warning = crate::callbacks::cafe_stop::checkout_warning(&st.db, st.active_cart());

                // Another kassa or the phone changed stock / prices while this receipt was open: never sell blind and
                // never rewrite the receipt silently. Bring the lines up to date, say so, and let the cashier confirm.
                if cart_drift(&st.db, st.active_cart()) > 0 {
                    let _ = sync_carts_with_live_db(&mut st);
                    refresh_cart_ui(&ui, &st);
                    set_toast(
                        &ui,
                        &mut st,
                        "Qoldiq yoki narx o'zgargan: savat yangilandi. Chekni tekshirib, qayta bosing",
                        true,
                    );
                    return;
                }

                // Stock is not a hard stop: a sale that takes any line below zero needs the OWNER's PIN, each time.
                let oversold = cart_oversold(&st.db, st.active_cart());
                if !oversold.is_empty() && !oversell_approved {
                    let seller_is_owner = st
                        .current_staff
                        .as_ref()
                        .is_some_and(|s| s.role == crate::db::staff::ROLE_OWNER);
                    if oversell_needs_owner_pin(&oversold, seller_is_owner) {
                        st.pending_oversell = true;
                        st.pin_buffer.clear();
                        ui.set_pin_length(0);
                        ui.set_pin_error("Qoldiq yetarli emas: egasi PIN kerak".into());
                        ui.set_pin_modal_open(true);
                        set_toast(&ui, &mut st, "Qoldiq yetarli emas: egasi PIN kerak", true);
                        return;
                    }
                }

                // Kafe yetkazish: "Yetkazish" chekida telefon / manzil kiritilmagan bo'lsa oyna ochiladi (do'konda inert).
                if crate::callbacks::cafe_delivery::needs_details(&ui, &st) {
                    set_toast(&ui, &mut st, "Yetkazish: mijoz telefoni va manzilini kiriting", true);
                    return;
                }

                let cashier = st.actor_name();
                let Some(shift) = st.current_shift() else {
                    set_toast(&ui, &mut st, "Smena ochiq emas: avval smenani oching", true);
                    crate::callbacks::shift::prompt_shift(&ui, &mut st);
                    return;
                };

                let discount = match validation::parse_strict_uzs(
                    &ui.get_discount_input(),
                    "Chegirma",
                    true,
                ) {
                    Ok(v) => v,
                    Err(err) => {
                        set_toast(&ui, &mut st, &err.to_string(), true);
                        return;
                    }
                };
                // Each person has a ceiling for discounts (percent of the receipt), set by the owner in Xodimlar.
                if discount > 0 {
                    if let Some(me) = st.current_staff.clone() {
                        let pct = st.db.staff_max_discount(&me.id);
                        let subtotal = st.subtotal();
                        if !crate::db::staff::discount_within_limit(subtotal, discount, pct) {
                            let max_uzs = subtotal.saturating_mul(pct.max(0)) / 100;
                            let msg = if pct <= 0 {
                                "Sizga chegirma berish ruxsat etilmagan".to_string()
                            } else {
                                format!("Chegirma {pct}% dan oshmasin: bu chekda eng ko'pi {} so'm", format_uzs(max_uzs))
                            };
                            set_toast(&ui, &mut st, &msg, true);
                            return;
                        }
                    }
                }
                // Naqd / karta / nasiya amounts from the keypad. The summary validates them against the total.
                let after_manual = st.subtotal() - discount.clamp(0, st.subtotal());
                // Kafe bonus (keshbek): mijoz bonus bilan to'lasa u chegirma bo'ladi (do'kon / modul o'chiq -> 0).
                let bonus = crate::callbacks::cafe_loyalty::bonus_for(&st, after_manual);
                let after_discount = after_manual - bonus;
                // Kafe: xizmat haqi jamiga qo'shiladi; do'konda 0 va `cafe: None`.
                let total_now = after_discount
                    + crate::callbacks::cafe::service_charge_at(&st.db, st.active_slot, after_discount)
                    // Kafe yetkazish narxi (do'kon / boshqa tur -> 0).
                    + crate::callbacks::cafe_delivery::fee_at(&st);
                let mut cafe = crate::callbacks::cafe::checkout_meta(&st, after_discount);
                if let Some(meta) = cafe.as_mut() {
                    meta.loyalty = crate::callbacks::cafe_loyalty::checkout_use(&st, bonus);
                }
                let pay = crate::view::pay_entry::summarize(
                    total_now,
                    &ui.get_cash_input(),
                    &ui.get_card_input(),
                    &ui.get_debt_input(),
                );
                if let Some(msg) = &pay.error {
                    set_toast(&ui, &mut st, msg, true);
                    return;
                }
                // Plain cash sale keeps the old path (tendered cash -> change); any card/nasiya part is a split.
                // Kafe "Kuryer oladi": pulni kuryer yetkazganda oladi, kassada qaytim yo'q (aniq naqd).
                let paid = if pay.cash_auto || crate::callbacks::cafe_delivery::is_cod(&st) { 0 } else { pay.tendered };
                let customer = ui.get_customer_name().to_string();
                let raw_phone = ui.get_customer_phone().to_string();
                let customer_phone = match validation::validate_uz_phone(&raw_phone, false) {
                    Ok(v) => v,
                    Err(err) => {
                        set_toast(&ui, &mut st, &err.to_string(), true);
                        return;
                    }
                };

                let items: Vec<CheckoutItemInput> = st
                    .active_cart()
                    .iter()
                    .map(|l| CheckoutItemInput {
                        product_id: l.product.id.clone(),
                        sold_as_pack: l.sold_as_pack,
                        input_qty: l.qty,
                        marking_code: l.marking_code.clone(),
                    })
                    .collect();

                let checkout_input = CheckoutInput {
                    shift_id: shift.id,
                    cashier_name: cashier,
                    payment_method: PaymentMethod::Cash,
                    split: pay.split,
                    customer_name: customer,
                    customer_phone,
                    discount_uzs: discount,
                    paid_uzs: paid,
                    items,
                    cafe,
                };
                // Only a sale the owner approved (or made himself) may take the stock below zero.
                let sale_result = if oversold.is_empty() {
                    st.db.complete_sale(checkout_input)
                } else {
                    // The approving owner (PIN), or the owner himself when he is the one selling.
                    let approver = pin_approver.or_else(|| {
                        st.current_staff
                            .as_ref()
                            .filter(|s| s.role == crate::db::staff::ROLE_OWNER)
                            .map(|s| s.full_name.clone())
                    });
                    st.db.complete_sale_oversell_approved(checkout_input, approver.as_deref())
                };
                match sale_result {
                    Ok(sale) => {
                        info!(receipt = sale.receipt_number, total = sale.total_uzs, "Sotuv yakunlandi");
                        st.last_checkout_at = Some(Instant::now());
                        st.done_card_sig.set(None);

                        ui.set_mixed_open(false);
                        // The big "QAYTIM BERING" card stays on screen until the next product is scanned.
                        {
                            let method = if sale.debt_uzs > 0 && sale.cash_uzs + sale.card_uzs > 0 {
                                "Aralash"
                            } else if sale.debt_uzs > 0 {
                                "Nasiya"
                            } else if sale.card_uzs > 0 && sale.cash_uzs == 0 {
                                "Karta"
                            } else if sale.card_uzs > 0 {
                                "Aralash"
                            } else {
                                "Naqd"
                            };
                            ui.set_done_title(if sale.change_uzs > 0 { "QAYTIM BERING" } else { "TO'LANDI" }.into());
                            ui.set_done_amount(
                                format_uzs(if sale.change_uzs > 0 { sale.change_uzs } else { sale.total_uzs }).into(),
                            );
                            ui.set_done_info(
                                if sale.change_uzs > 0 {
                                    format!(
                                        "Mijoz {} berdi · Jami {} · {}",
                                        format_uzs(sale.paid_uzs),
                                        format_uzs(sale.total_uzs),
                                        method
                                    )
                                } else {
                                    format!("Jami {} · {}", format_uzs(sale.total_uzs), method)
                                }
                                .into(),
                            );
                            ui.set_done_sale_id(sale.id.clone().into());
                            ui.set_done_print_failed(false);
                            let label = sale.display_number(st.db.kassa_no());
                            let when = format_tashkent_time(&sale.created_at, true);
                            ui.set_done_receipt(
                                if st.no_receipt {
                                    format!("Chek {label} saqlandi (chop etilmadi) · {when}")
                                } else {
                                    format!("Chek {label} · {when}")
                                }
                                .into(),
                            );
                        }
                        // Clear cart immediately for high-speed next customer & re-sync the other held cart slot!
                        // Kafe: sotilgan chekning taom izohlari o'chadi, keyingi cheklarniki suriladi (do'konda inert).
                        crate::callbacks::cafe::forget_slot_notes(st.active_slot, st.carts.len());
                        st.finish_active_cart();
                        let held_adjusted = sync_carts_with_live_db(&mut st);
                        ui.set_discount_input("".into());
                        reset_pay_inputs(&ui);
                        ui.set_customer_name("".into());
                        ui.set_customer_phone("".into());
                        refresh_cart_ui(&ui, &st);
                        refresh_products_and_kpis(&ui, &st, "");
                        refresh_shift_and_receipts(&ui, &st);
                        refresh_nasiya_customers(&ui, &st);
                        refresh_analytics_and_suppliers(&ui, &st);
                        st.sync_state.trigger_now();
                        // Kafe: buyurtma raqami, izohlarni tozalash, oshxona cheki (fon oqimida). Do'konda hech narsa.
                        crate::callbacks::cafe::after_sale(&ui, &st, &sale);
                        crate::callbacks::cafe_loyalty::after_sale(&ui, &sale);
                        crate::callbacks::cafe_delivery::after_sale(&ui, &st, &sale);
                        // The card stays until the receipt on screen changes (next scan, another slot, sign-out).
                        st.done_card_sig.set(Some(st.active_cart_signature()));
                        // Mijoz ekrani: "Rahmat!" + Qaytim for 10 s or until the next scan (no-op while off).
                        crate::customer_display::HUB.publish_paid(
                            crate::customer_display::PaidView {
                                total: sale.total_uzs,
                                paid: sale.paid_uzs,
                                change: sale.change_uzs,
                                method: crate::customer_display::method_label(sale.cash_uzs, sale.card_uzs, sale.debt_uzs).into(),
                            },
                            st.active_cart_signature(),
                            Instant::now(),
                        );

                        finish_sale_receipt(&ui, &mut st, sale);
                        if held_adjusted {
                            set_toast(
                                &ui,
                                &mut st,
                                "Kutayotgan chekdagi tovar qoldig'i yoki narxi o'zgargan: tekshiring",
                                true,
                            );
                        }
                        if let Some(text) = stop_warning {
                            crate::callbacks::cafe_stop::show_checkout_warning(&ui, &mut st, text);
                        }
                    }
                    Err(err) => {
                        diagnostics::record_operational_error(
                            &st.db,
                            &st.data_dir,
                            "error",
                            "Sale Checkout Error",
                            &err.to_string(),
                            "kassa",
                        );
                        set_toast(&ui, &mut st, &format!("Sotuv xatosi: {err}"), true);
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_reprint_last_receipt(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                if print_busy(&ui, &mut st) {
                    return;
                }
                if let Some((shift, is_z)) = st.last_printed_shift.clone() {
                    start_synchronized_shift_report_print(&ui, &mut st, shift, is_z, None);
                } else if let Some(sale) = st.last_printed_sale.clone() {
                    start_synchronized_receipt_print(&ui, &mut st, sale);
                }
            }
        });
    }


    // "Chop etish" / "Qayta chop etish" on the change card: prints the receipt of that very sale (not the last
    // report that was printed in between), without leaving the sale screen.
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_reprint_done_receipt(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            if print_busy(&ui, &mut st) {
                return;
            }
            let sale_id = ui.get_done_sale_id().to_string();
            match st.db.get_sale_with_items(&sale_id) {
                Ok(Some(sale)) if !sale_id.is_empty() => start_synchronized_receipt_print(&ui, &mut st, sale),
                _ => set_toast(&ui, &mut st, "Chek topilmadi", true),
            }
        });
    }

    // 9. X-Report, Z-Report, Shift Report History Print, Vozvrat, Reprint, Nasiya Debtors
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_print_x_report(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                if print_busy(&ui, &mut st) {
                    return;
                }
                if let Some(shift) = st.current_shift() {
                    start_synchronized_shift_report_print(&ui, &mut st, shift, false, None);
                } else {
                    set_toast(&ui, &mut st, "Ochiq smena topilmadi", true);
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_close_z_shift(move |cash_str| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                let actual_cash = match validation::parse_strict_uzs(
                    &cash_str,
                    "Kassadagi haqiqiy naqd pul",
                    true,
                ) {
                    Ok(v) => v,
                    Err(err) => {
                        set_toast(&ui, &mut st, &err.to_string(), true);
                        return;
                    }
                };
                let (Some(open_shift), Some(staff)) = (st.current_shift(), st.current_staff.clone()) else {
                    set_toast(&ui, &mut st, "Ochiq smena topilmadi", true);
                    return;
                };
                match st.db.close_shift_as(&open_shift.id, Some(actual_cash), &staff.id) {
                    Ok(closed) => {
                        crate::callbacks::shift::finish_closed_shift(&ui, &mut st, closed);
                        // The shift is over: the next person signs in with their own PIN.
                        crate::callbacks::shift::sign_out(&ui, &mut st);
                    }
                    Err(err) => set_toast(&ui, &mut st, &format!("Z-Hisobot xatosi: {err}"), true),
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_print_shift_report(move |shift_id| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                if print_busy(&ui, &mut st) {
                    return;
                }
                if let Ok(Some(shift)) = st.db.get_shift_by_id(&shift_id) {
                    let is_z = shift.status == "closed";
                    start_synchronized_shift_report_print(&ui, &mut st, shift, is_z, None);
                } else {
                    set_toast(&ui, &mut st, "Hisobot topilmadi", true);
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_refund_receipt(move |sale_id| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                let authorized = st
                    .refund_authorized_until
                    .map(|until| Instant::now() < until)
                    .unwrap_or(false);
                if authorized || ui.global::<Theme>().get_is_ombor() {
                    // Only the owner's own Ombor session counts as the owner's approval.
                    st.refund_approver = st.ombor_owner().map(|o| o.full_name);
                    perform_refund(&ui, &mut st, &sale_id);
                } else {
                    // Refunds are an owner-only operation: ask for the Ombor PIN first.
                    st.pending_refund = Some(sale_id.to_string());
                    st.pin_buffer.clear();
                    ui.set_pin_length(0);
                    ui.set_pin_error("Vozvrat uchun Ombor PIN-kodini kiriting".into());
                    ui.set_pin_modal_open(true);
                }
            }
        });
    }

    // Refund split dialog (the cashier decides how the money goes back)
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_refund_select(move |i| {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_refund_active(i.clamp(0, 2));
            }
        });
        let ui_weak = ui.as_weak();
        let st_rc2 = Rc::clone(&state);
        ui.on_refund_key(move |key| {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc2.borrow();
                let next = |cur: String| crate::view::pay_entry::apply_key(&cur, &key);
                match ui.get_refund_active() {
                    0 => ui.set_refund_cash_input(next(ui.get_refund_cash_input().to_string()).into()),
                    1 => ui.set_refund_card_input(next(ui.get_refund_card_input().to_string()).into()),
                    _ => ui.set_refund_debt_input(next(ui.get_refund_debt_input().to_string()).into()),
                }
                refresh_refund_ui(&ui, &st);
            }
        });
        let ui_weak = ui.as_weak();
        let st_rc3 = Rc::clone(&state);
        ui.on_refund_rest(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc3.borrow();
                let Some((_, total, _, _)) = st.refund_draft.clone() else { return };
                let amt = |s: slint::SharedString| parse_i64_digits(&s);
                let (c, k, d) = (amt(ui.get_refund_cash_input()), amt(ui.get_refund_card_input()), amt(ui.get_refund_debt_input()));
                let active = ui.get_refund_active();
                let others = match active { 0 => k + d, 1 => c + d, _ => c + k };
                let rest = (total - others).max(0).to_string();
                let rest = if rest == "0" { String::new() } else { rest };
                match active {
                    0 => ui.set_refund_cash_input(rest.into()),
                    1 => ui.set_refund_card_input(rest.into()),
                    _ => ui.set_refund_debt_input(rest.into()),
                }
                refresh_refund_ui(&ui, &st);
            }
        });
        let ui_weak = ui.as_weak();
        let st_rc4 = Rc::clone(&state);
        ui.on_refund_confirm(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc4.borrow_mut();
                execute_refund(&ui, &mut st);
            }
        });
        let _ = st_rc;
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_select_receipt(move |sale_id| {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                fill_receipt_detail(&ui, &st, &sale_id);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_receipts_filter_changed(move |query, filter| {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                ui.set_receipt_search(query);
                ui.set_receipt_filter(filter);
                refresh_receipts(&ui, &st);
            }
        });
    }

    // Date chips of Cheklar / Vozvrat (Bugun / Kecha / Hafta): the list is read from the database for that range.
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_receipts_date_changed(move |chip| {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                ui.set_receipts_date_index(chip.clamp(0, 2));
                refresh_receipts(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_reprint_receipt(move |sale_id| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                if print_busy(&ui, &mut st) {
                    return;
                }
                if let Ok(Some(sale)) = st.db.get_sale_with_items(&sale_id) {
                    ui.set_receipt_modal_open(true);
                    start_synchronized_receipt_print(&ui, &mut st, sale);
                }
            }
        });
    }
}
