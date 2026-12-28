//! UI callbacks: cart. Moved verbatim out of main.rs (no behaviour change).
#![allow(unused_imports)]
use crate::*;

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {


    // 1. Search / Barcode scan submitted
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_search_submitted(move |text| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                if ui.global::<Theme>().get_is_ombor() {
                    refresh_products_and_kpis(&ui, &st, &text);
                } else {
                    add_scanned_code_to_cart(&ui, &mut st, &text);
                    ui.set_search_text("".into());
                    ui.set_catalog_open(false);
                    st.price_filter = None;
                    ui.set_price_filter_text("".into());
                    refresh_products_only(&ui, &st, "");
                }
            }
        });
    }


    // 2. Live search changed (ultra-fast FTS5 filter only, no redundant KPI recompute)
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_search_changed(move |text| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                st.price_filter = None;
                ui.set_price_filter_text("".into());
                if ui.global::<Theme>().get_is_ombor() {
                    refresh_products_only(&ui, &st, &text);
                } else {
                    // Kassa: live name / SKU lookup. Barcode-like input (scanner burst, 5+ digits; SKUs are
                    // short) never shows the list.
                    let q = text.trim();
                    let barcode_like = q.len() >= 5 && q.chars().all(|c| c.is_ascii_digit());
                    if q.is_empty() {
                        ui.set_catalog_open(false);
                        refresh_products_only(&ui, &st, "");
                    } else if barcode_like {
                        ui.set_catalog_open(false);
                    } else {
                        refresh_products_only(&ui, &st, q);
                        ui.set_catalog_open(true);
                    }
                }
            }
        });
    }


    // 2b. Manual Refresh (Topbar Refresh button or F5) — instant <5ms local reload, ZERO fake blocking spinner!
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_refresh_clicked(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                load_settings_into_ui(&ui, &st.db);
                refresh_products_and_kpis(&ui, &st, &ui.get_search_text());
                refresh_shift_and_receipts(&ui, &st);
                refresh_nasiya_customers(&ui, &st);
                refresh_analytics_and_suppliers(&ui, &st);
                refresh_recent_intakes(&ui, &st);
                refresh_cart_ui(&ui, &st);
                st.sync_state.trigger_now();
                st.updater_state.trigger_check();
                if st.sync_state.is_online() {
                    set_toast(&ui, &mut st, "Ma'lumotlar yangilandi, sinxronlash boshlandi", false);
                } else {
                    set_toast(&ui, &mut st, "Server bilan aloqa yo'q: savdolar qurilmada saqlanadi, aloqa tiklansa yuboriladi", true);
                }
            }
        });
    }


    // 6. Tab changed refresh (loads ONLY the data needed for the active tab)
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_tab_changed(move |idx| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                if ui.global::<Theme>().get_is_ombor() {
                    match idx {
                        0 => refresh_products_and_kpis(&ui, &st, &ui.get_search_text()),
                        1 => {
                            refresh_products_only(&ui, &st, &ui.get_search_text());
                            refresh_recent_intakes(&ui, &st);
                        }
                        2 | 3 => refresh_analytics_and_suppliers(&ui, &st),
                        4 => crate::callbacks::writeoff::refresh_writeoff_ui(&ui, &st),
                        5 => load_settings_into_ui(&ui, &st.db),
                        6 => crate::callbacks::staffmgmt::refresh_shifts_ui(&ui, &st),
                        7 => crate::callbacks::staffmgmt::refresh_staff_ui(&ui, &st),
                        8 => crate::callbacks::tags::refresh_tags_ui(&ui, &st),
                        9 => crate::callbacks::tags::refresh_journal_ui(&ui, &st),
                        10 => crate::callbacks::tags::refresh_quick_ui(&ui, &mut st),
                        _ => {}
                    }
                } else {
                    if idx == 5 {
                        refresh_nasiya_customers(&ui, &st);
                    } else if idx == 2 {
                        // Z-Hisobot is the full-screen "close the shift" board (K11)
                        crate::callbacks::shift_screens::open_z(&ui, &mut st);
                    } else if idx >= 1 {
                        refresh_shift_and_receipts(&ui, &st);
                    }
                }
            }
        });
    }


    // 7. Cart controls
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_select_cart_slot(move |slot| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                let leaving = st.active_slot;
                st.held_at.insert(leaving, Instant::now());
                st.active_slot = (slot.max(0) as usize).min(st.carts.len().saturating_sub(1));
                let entered = st.active_slot;
                st.held_at.remove(&entered);
                st.last_scanned_idx = None;
                // Kafe stollari: stolga bog'langan chekka qaytildi — telefon qo'shgan taomlar savatga birlashtiriladi.
                crate::callbacks::cafe_tables::on_slot_entered(&ui, &mut st);
                let adjusted = sync_carts_with_live_db(&mut st);
                // Kafe: shu chekning o'z buyurtma turi (xizmat haqi unga qarab). Do'konda inert.
                crate::callbacks::cafe::on_slot_switched(&ui, &st);
                refresh_cart_ui(&ui, &st);
                if adjusted {
                    set_toast(
                        &ui,
                        &mut st,
                        "Bu chekdagi qoldiqlar ombordagi mavjud miqdorga moslashtirildi",
                        false,
                    );
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_new_cart(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                if st.current_shift().is_none() {
                    set_toast(&ui, &mut st, "Avval smenani oching", true);
                    return;
                }
                if st.active_cart().is_empty() {
                    set_toast(&ui, &mut st, "Joriy chek bo'sh: avval tovar qo'shing", false);
                    return;
                }
                if !st.new_cart() {
                    set_toast(&ui, &mut st, "Kutayotgan cheklar soni chegaraga yetdi (9 ta)", true);
                    return;
                }
                ui.set_discount_input("".into());
                reset_pay_inputs(&ui);
                refresh_cart_ui(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_clear_cart(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                let before = st.active_cart().clone();
                // Kafe: yopilgan chekning taom izohlari keyingi chekka o'tib qolmasin (do'konda inert).
                crate::callbacks::cafe::forget_slot_notes(st.active_slot, st.carts.len());
                st.finish_active_cart();
                crate::cart_audit::record(&st, &before, &[], crate::db::cart_audit::ACTION_CLEAR);
                ui.set_discount_input("".into());
                reset_pay_inputs(&ui);
                refresh_cart_ui(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_toggle_pack_mode(move |idx| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                let line_idx = idx as usize;
                let check = st.active_cart().get(line_idx).map(|l| {
                    (
                        l.product.id.clone(),
                        l.product.name.clone(),
                        l.product.pack_qty.max(1),
                        l.qty,
                        l.sold_as_pack,
                        l.base_qty(),
                    )
                });
                if let Some((pid, _name, pq, qty, cur_pack, cur_base)) = check {
                    if pq > 1 {
                        let next_pack = !cur_pack;
                        let next_base = if next_pack { qty.saturating_mul(pq) } else { qty };
                        let live_stock = st
                            .db
                            .get_product_by_id(&pid)
                            .map(|p| p.stock_qty)
                            .unwrap_or(0);
                        let other_base =
                            cart_base_qty_for_product(st.active_cart(), &pid) - cur_base;
                        let projected_total = other_base.saturating_add(next_base);
                        if let Some(line) = st.active_cart_mut().get_mut(line_idx) {
                            line.product.stock_qty = live_stock;
                            line.sold_as_pack = next_pack;
                        }
                        if projected_total > live_stock {
                            set_toast(&ui, &mut st, "Qoldiq yetarli emas: egasi PIN kerak", true);
                        }
                    }
                }
                refresh_cart_ui(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_inc_qty(move |idx| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                let line_idx = idx as usize;
                if st.active_cart().get(line_idx).is_some_and(CartLine::is_weighed) {
                    // Weighed lines have no +/- buttons: the weight is changed by tapping it.
                    return;
                }
                let check = st.active_cart().get(line_idx).map(|l| {
                    (
                        l.product.id.clone(),
                        l.product.name.clone(),
                        if l.sold_as_pack { l.product.pack_qty.max(1) } else { 1 },
                        l.marking_code.is_some(),
                    )
                });
                if let Some((_, name, _, true)) = &check {
                    // One DataMatrix code identifies exactly one bottle: more units need their own scan.
                    set_toast(
                        &ui,
                        &mut st,
                        &format!("Markirovkali tovar ({name}): har bir dona uchun alohida DataMatrix skanerlang"),
                        true,
                    );
                    return;
                }
                if let Some((pid, name, _, _)) = &check {
                    // Kafe stop-list: "TUGADI" taomning sonini oshirib bo'lmaydi (qo'shishdagi bilan bir xil xabar).
                    // Do'konda / modul o'chiq: so'rovsiz None.
                    if let Some(msg) = crate::callbacks::cafe_stop::blocked(&st.db, pid, name) {
                        set_toast(&ui, &mut st, &msg, true);
                        return;
                    }
                }
                if let Some((pid, _, step, _)) = check {
                    // Kafe: qoldiqsiz taom uchun PIN ogohlantirishi yo'q. Do'konda doim false.
                    let stockless = crate::callbacks::cafe::stockless(&st.db, &pid);
                    let live_stock = st
                        .db
                        .get_product_by_id(&pid)
                        .map(|p| p.stock_qty)
                        .unwrap_or(0);
                    let cur_total = cart_base_qty_for_product(st.active_cart(), &pid);
                    if let Some(line) = st.active_cart_mut().get_mut(line_idx) {
                        line.product.stock_qty = live_stock;
                        line.qty += 1;
                    }
                    if !stockless && cur_total.saturating_add(step) > live_stock {
                        set_toast(&ui, &mut st, "Qoldiq yetarli emas: egasi PIN kerak", true);
                    }
                }
                refresh_cart_ui(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_dec_qty(move |idx| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                let rm_idx = idx as usize;
                if st.active_cart().get(rm_idx).is_some_and(CartLine::is_weighed) {
                    return;
                }
                let before = st.active_cart().clone();
                let mut removed = false;
                {
                    let cart = st.active_cart_mut();
                    if let Some(line) = cart.get_mut(rm_idx) {
                        if line.qty > 1 {
                            line.qty -= 1;
                        } else {
                            cart.remove(rm_idx);
                            removed = true;
                        }
                    }
                }
                let action = if removed { crate::db::cart_audit::ACTION_REMOVE } else { crate::db::cart_audit::ACTION_DECREASE };
                crate::cart_audit::record(&st, &before, st.active_cart(), action);
                if removed {
                    st.last_scanned_idx = match st.last_scanned_idx {
                        Some(last) if last == rm_idx => None,
                        Some(last) if last > rm_idx => Some(last - 1),
                        other => other,
                    };
                }
                refresh_cart_ui(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_remove_item(move |idx| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                let rm_idx = idx as usize;
                let before = st.active_cart().clone();
                let mut removed = false;
                {
                    let cart = st.active_cart_mut();
                    if rm_idx < cart.len() {
                        cart.remove(rm_idx);
                        removed = true;
                    }
                }
                crate::cart_audit::record(&st, &before, st.active_cart(), crate::db::cart_audit::ACTION_REMOVE);
                if removed {
                    st.last_scanned_idx = match st.last_scanned_idx {
                        Some(last) if last == rm_idx => None,
                        Some(last) if last > rm_idx => Some(last - 1),
                        other => other,
                    };
                }
                refresh_cart_ui(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_quick_add_barcode(move |bc| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                add_scanned_code_to_cart(&ui, &mut st, &bc);
                if !ui.get_search_text().trim().is_empty() && !ui.global::<Theme>().get_is_ombor() {
                    ui.set_search_text("".into());
                    refresh_products_only(&ui, &st, "");
                }
            }
        });
    }

    // Weight-entry dialog for weighed goods (keypad / keyboard, confirm, cancel) and tap-to-edit on a cart line.
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_weight_key(move |key| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                let current = ui.get_weight_input().to_string();
                // A barcode scanner types like a very fast keyboard: its burst must never become a weight.
                let next = match st.weight_guard.on_key(std::time::Instant::now(), &current) {
                    crate::weight::KeyVerdict::Apply => weight_input_key(&current, key.as_str()),
                    crate::weight::KeyVerdict::Ignore => return,
                    crate::weight::KeyVerdict::Revert(before) => before,
                };
                ui.set_weight_input(next.into());
                ui.set_weight_error("".into());
                refresh_weight_dialog(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_weight_confirm(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                // Enter right after a key is the tail of a scanner burst, not a decision of the cashier.
                if !st.weight_guard.confirm_allowed(std::time::Instant::now()) {
                    return;
                }
                confirm_weight_dialog(&ui, &mut st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_weight_cancel(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.weight_target = None;
                ui.set_weight_dialog_open(false);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_edit_cart_weight(move |idx| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                let index = idx.max(0) as usize;
                let line = st.active_cart().get(index).filter(|l| l.is_weighed()).map(|l| (l.product.id.clone(), l.qty));
                if let Some((pid, grams)) = line {
                    if let Ok(live) = st.db.get_product_by_id(&pid) {
                        open_weight_dialog(&ui, &mut st, &live, WeightTarget::EditLine { index }, grams);
                    }
                }
            }
        });
    }

    // Payment keypad: pick a row (naqd / karta / nasiya), type its amount, or fill what is left.
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_select_pay(move |i| {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                let i = i.clamp(0, 2);
                let total = current_total(&ui, &st);
                ui.set_active_pay(i);
                // One tap = the whole receipt on card / nasiya (as before). After typed cash the remainder goes
                // there instead; anything typed in the tapped row is kept.
                if let Some(amount) = crate::view::pay_entry::remainder_on_select(
                    i,
                    total,
                    &ui.get_cash_input(),
                    &ui.get_card_input(),
                    &ui.get_debt_input(),
                ) {
                    set_pay_field(&ui, i, amount);
                }
                refresh_cart_ui(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_toggle_no_receipt(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.no_receipt = !st.no_receipt;
                ui.set_no_receipt(st.no_receipt);
            }
        });
    }

    // The keypad beside the total: digits are the quantity of the selected line; SKU / SHTRIX / NARX turn them
    // into a lookup; NOM opens the on-screen keyboard (handled in the UI).
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_entry_commit(move |mode, text| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            let typed = text.trim().replace(',', ".");
            let digits: String = typed.chars().filter(|c| c.is_ascii_digit()).collect();
            if digits.is_empty() {
                return;
            }
            match mode {
                0 => {
                    let Some(idx) = st.last_scanned_idx else {
                        set_toast(&ui, &mut st, "Avval savatdagi qatorni tanlang", true);
                        return;
                    };
                    let Some(line) = st.active_cart().get(idx).cloned() else { return };
                    if line.is_weighed() {
                        // Weighed goods: the typed number is kilograms ("1,250").
                        let Ok(live) = st.db.get_product_by_id(&line.product.id) else { return };
                        let grams = match crate::weight::parse_kg_positive(&typed) {
                            Ok(g) => g,
                            Err(msg) => {
                                set_toast(&ui, &mut st, &msg, true);
                                return;
                            }
                        };
                        let stockless = crate::callbacks::cafe::stockless(&st.db, &live.id);
                        match apply_weight_checked(st.active_cart_mut(), &WeightTarget::EditLine { index: idx }, &live, grams, !stockless) {
                            Ok(_) => refresh_cart_ui(&ui, &st),
                            Err(msg) => set_toast(&ui, &mut st, &msg, true),
                        }
                        return;
                    }
                    let qty = match crate::view::entry_pad::piece_qty(&typed) {
                        Ok(q) => q,
                        Err(msg) => {
                            set_toast(&ui, &mut st, msg, true);
                            return;
                        }
                    };
                    if line.marking_code.is_some() && qty != 1 {
                        set_toast(&ui, &mut st, "Markirovkali tovar: har bir dona alohida skanerlanadi", true);
                        return;
                    }
                    let step = if line.sold_as_pack { line.product.pack_qty.max(1) } else { 1 };
                    let live_stock = if crate::callbacks::cafe::stockless(&st.db, &line.product.id) {
                        i64::MAX
                    } else {
                        st.db.get_product_by_id(&line.product.id).map(|p| p.stock_qty).unwrap_or(0)
                    };
                    let others = cart_base_qty_for_product(st.active_cart(), &line.product.id) - line.qty * step;
                    let over = others.saturating_add(qty.saturating_mul(step)) > live_stock;
                    if let Some(l) = st.active_cart_mut().get_mut(idx) {
                        l.qty = qty;
                    }
                    if over {
                        set_toast(&ui, &mut st, "Qoldiq yetarli emas: egasi PIN kerak", true);
                    }
                    refresh_cart_ui(&ui, &st);
                }
                1 | 2 => {
                    // SKU / SHTRIX: an exact lookup only. A mistyped code must never pick another product by name.
                    let scale_ok = st.db.scale_barcodes_enabled() && digits.len() == 13;
                    match st.db.resolve_scanned_code(&digits) {
                        Ok(Some(_)) => add_scanned_code_to_cart(&ui, &mut st, &digits),
                        Ok(None) if scale_ok => add_scanned_code_to_cart(&ui, &mut st, &digits),
                        Ok(None) => {
                            let what = if mode == 1 { "SKU" } else { "Shtrix-kod" };
                            set_toast(&ui, &mut st, &format!("{what} bo'yicha tovar topilmadi: {digits}"), true);
                        }
                        Err(err) => set_toast(&ui, &mut st, &format!("Qidirish xatosi: {err}"), true),
                    }
                }
                3 => {
                    let Ok(price) = digits.parse::<i64>() else { return };
                    st.price_filter = Some(price);
                    ui.set_price_filter_text(format!("Narxi {} so'm bo'lgan tovarlar", format_uzs(price)).into());
                    refresh_products_only(&ui, &st, "");
                    ui.set_catalog_open(true);
                }
                _ => {}
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_entry_key(move |key| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut text = ui.get_entry_text().to_string();
            if key == "back" {
                text.pop();
            } else if text.chars().count() < 13 {
                let kg_entry = ui.get_entry_mode() == 0 && ui.get_selected_weighed();
                if !crate::view::entry_pad::key_allowed(&text, key.as_str(), kg_entry) {
                    return;
                }
                text.push_str(&key);
            }
            ui.set_entry_text(text.into());
        });
    }

    // "Tovarlar ro'yxati": prints the basket so far for the customer. Not a receipt: nothing is saved.
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_print_basket(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            if st.active_cart().is_empty() {
                set_toast(&ui, &mut st, "Savat bo'sh: ro'yxat chop etilmaydi", true);
                return;
            }
            let lines: Vec<crate::hardware::printer::BasketSlipLine> = st
                .active_cart()
                .iter()
                .map(|l| crate::hardware::printer::BasketSlipLine {
                    name: l.product.name.clone(),
                    qty_label: if l.is_weighed() {
                        crate::weight::format_qty_receipt(l.qty, l.unit_code())
                    } else if l.sold_as_pack {
                        format!("{} bl({})", l.qty, l.product.pack_qty)
                    } else {
                        format!("{} dona", l.qty)
                    },
                    unit_price: l.unit_price(),
                    line_total: l.line_total(),
                })
                .collect();
            // Same amount as the screen (`current_total`): after the typed discount, plus the cafe service charge.
            let subtotal = st.subtotal();
            let discount = parse_i64_digits(&ui.get_discount_input()).clamp(0, subtotal);
            let discount = discount + crate::callbacks::cafe_loyalty::bonus_for(&st, subtotal - discount);
            let service = crate::callbacks::cafe::service_charge_at(&st.db, st.active_slot, subtotal - discount);
            let extras = crate::hardware::printer::BasketSlipExtras {
                total: current_total(&ui, &st),
                discount,
                service,
                service_label: crate::cafe::service_charge_label(service, subtotal - discount),
            };
            let cfg = crate::hardware::receipt_config::ReceiptConfig::load(&st.db);
            let store_name = st
                .db
                .get_setting("store_name")
                .ok()
                .flatten()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "BARI BIZ!".to_string());
            let printer_name = st
                .db
                .get_setting("printer_name")
                .ok()
                .flatten()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "XP-80C".to_string());
            let cashier = st.actor_name();
            let time = format_tashkent_time(&chrono::Utc::now().to_rfc3339(), false);
            let bytes =
                crate::hardware::printer::build_basket_slip_escpos_with_extras(&store_name, &lines, &extras, &cashier, &time, &cfg);
            let ui_bg = ui.as_weak();
            std::thread::spawn(move || {
                let res = crate::hardware::printer::send_raw_to_printer(&printer_name, &bytes);
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_bg.upgrade() {
                        ui.set_toast_is_error(!res.sent_to_hardware);
                        ui.set_toast_message(if res.sent_to_hardware { "Ro'yxat chop etildi" } else { "Printer ulanmagan" }.into());
                    }
                });
            });
        });
    }

    // The catalog / price lookup closed: forget the price filter so the next catalog shows everything again.
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_catalog_dismissed(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            if st.price_filter.take().is_some() {
                ui.set_price_filter_text("".into());
                refresh_products_only(&ui, &st, ui.get_search_text().as_str());
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_select_line(move |idx| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.last_scanned_idx = Some(idx.max(0) as usize);
            refresh_cart_ui(&ui, &st);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_cancel_check(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            let before = st.active_cart().clone();
            crate::cart_audit::record(&st, &before, &[], crate::db::cart_audit::ACTION_CANCEL);
            // Kafe: bekor qilingan chekning taom izohlari o'chadi, keyingi cheklarniki bittaga suriladi (do'konda inert).
            crate::callbacks::cafe::forget_slot_notes(st.active_slot, st.carts.len());
            if st.carts.len() > 1 {
                let slot = st.active_slot;
                st.carts.remove(slot);
                st.held_at.clear();
                st.active_slot = st.active_slot.min(st.carts.len() - 1);
            } else {
                st.active_cart_mut().clear();
            }
            st.last_scanned_idx = None;
            clear_done_card(&ui, &st);
            refresh_cart_ui(&ui, &st);
        });
    }

    // One tap: the whole receipt in cash (exact) / on the card, then straight to checkout.
    for card in [false, true] {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        let handler = move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut st = st_rc.borrow_mut();
                // Right after a sale the next held receipt is already active: a second tap must not pay it.
                if checkout_cooling_down(st.last_checkout_at, Instant::now()) {
                    return;
                }
                let total = current_total(&ui, &st);
                if st.active_cart().is_empty() || total <= 0 {
                    return;
                }
                let given = i64::from(ui.get_quick_cash());
                if !card && given > 0 && given < total {
                    set_toast(
                        &ui,
                        &mut st,
                        &format!("Mijoz bergan {} so'm jami {} so'mdan kam", format_uzs(given), format_uzs(total)),
                        true,
                    );
                    return;
                }
                reset_pay_inputs(&ui);
                if card {
                    set_pay_field(&ui, 1, total);
                } else {
                    // The customer handed over a banknote (50 000 / 100 000): the change is worked out from it.
                    let given = i64::from(ui.get_quick_cash());
                    if given > total {
                        set_pay_field(&ui, 0, given);
                    }
                }
                refresh_cart_ui(&ui, &st);
            }
            ui.set_quick_cash(0);
            ui.invoke_checkout_clicked();
        };
        if card {
            ui.on_pay_card_now(handler);
        } else {
            ui.on_pay_cash_now(handler);
        }
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_pay_key(move |key| {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                let cur = get_pay_field(&ui, ui.get_active_pay());
                let next = crate::view::pay_entry::apply_key(&cur, &key);
                set_pay_field_raw(&ui, ui.get_active_pay(), &next);
                refresh_cart_ui(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_pay_rest(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                let total = current_total(&ui, &st);
                let active = ui.get_active_pay();
                let rest = crate::view::pay_entry::rest_for(
                    active,
                    total,
                    &ui.get_cash_input(),
                    &ui.get_card_input(),
                    &ui.get_debt_input(),
                );
                set_pay_field(&ui, active, rest);
                refresh_cart_ui(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_pay_reset(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                reset_pay_inputs(&ui);
                refresh_cart_ui(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_discount_input_changed(move |_| {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                refresh_cart_ui(&ui, &st);
            }
        });
    }
}

/// Receipt total after the typed discount.
fn current_total(ui: &MainWindow, st: &AppState) -> i64 {
    let subtotal = st.subtotal();
    let after_manual = subtotal - parse_i64_digits(&ui.get_discount_input()).clamp(0, subtotal);
    // Kafe bonus (keshbek) chegirma kabi (do'kon / modul o'chiq -> 0).
    let after_discount = after_manual - crate::callbacks::cafe_loyalty::bonus_for(st, after_manual);
    after_discount
        + crate::callbacks::cafe::service_charge_at(&st.db, st.active_slot, after_discount)
        + crate::callbacks::cafe_delivery::fee_at(st)
}

fn get_pay_field(ui: &MainWindow, i: i32) -> String {
    match i {
        0 => ui.get_cash_input().to_string(),
        1 => ui.get_card_input().to_string(),
        _ => ui.get_debt_input().to_string(),
    }
}

fn set_pay_field_raw(ui: &MainWindow, i: i32, v: &str) {
    match i {
        0 => ui.set_cash_input(v.into()),
        1 => ui.set_card_input(v.into()),
        _ => ui.set_debt_input(v.into()),
    }
}

/// Puts an amount into a field ("" when it is 0).
fn set_pay_field(ui: &MainWindow, i: i32, amount: i64) {
    set_pay_field_raw(ui, i, &if amount > 0 { amount.to_string() } else { String::new() });
}
