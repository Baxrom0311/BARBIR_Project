//! UI callbacks: suppliers. Moved verbatim out of main.rs (no behaviour change).
#![allow(unused_imports)]
use crate::*;

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {


    // 11. Offline Analytics Period Switcher + Suppliers, Writeoffs, Manual Backup
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_select_analytics_period(move |period| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                ui.set_analytics_period(period);
                refresh_analytics_and_suppliers(&ui, &st);
            }
        });
    }

    // 11a. Built-in Touch-Friendly Uzbek Calendar Date Picker Modal
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_open_date_picker(move |target| {
            use chrono::Datelike;
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                st.calendar_target = target;
                let existing_raw = if target == 0 {
                    ui.get_new_supplier_deadline().to_string()
                } else {
                    ui.get_selected_supplier_deadline().to_string()
                };
                let tz = db::tashkent_offset();
                let focus_date = parse_calendar_date_opt(&existing_raw)
                    .unwrap_or_else(|| chrono::Utc::now().with_timezone(&tz).date_naive());
                st.calendar_year = focus_date.year();
                st.calendar_month = focus_date.month();
                ui.set_keyboard_open(false);
                refresh_calendar_modal(&ui, &st);
                ui.set_calendar_modal_open(true);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_calendar_nav_month(move |delta| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                let mut m = st.calendar_month as i32 + delta;
                let mut y = st.calendar_year;
                if m < 1 {
                    m = 12;
                    y = (y - 1).max(2020);
                } else if m > 12 {
                    m = 1;
                    y = (y + 1).min(2100);
                }
                st.calendar_year = y;
                st.calendar_month = m as u32;
                refresh_calendar_modal(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_calendar_pick_date(move |date_str| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                if st.calendar_target == 0 {
                    ui.set_new_supplier_deadline(date_str);
                } else {
                    ui.set_selected_supplier_deadline(date_str);
                }
                ui.set_calendar_modal_open(false);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_calendar_pick_preset(move |days| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                let tz = db::tashkent_offset();
                let target_date = chrono::Utc::now().with_timezone(&tz).date_naive()
                    + chrono::Duration::days(days as i64);
                let formatted = target_date.format("%d.%m.%Y").to_string();
                if st.calendar_target == 0 {
                    ui.set_new_supplier_deadline(formatted.into());
                } else {
                    ui.set_selected_supplier_deadline(formatted.into());
                }
                ui.set_calendar_modal_open(false);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_calendar_clear_date(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                if st.calendar_target == 0 {
                    ui.set_new_supplier_deadline("".into());
                } else {
                    ui.set_selected_supplier_deadline("".into());
                }
                ui.set_calendar_modal_open(false);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_add_supplier(move |name, phone, deadline| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                let phone_clean = match validation::validate_uz_phone(&phone, true) {
                    Ok(v) => v,
                    Err(err) => {
                        set_toast(&ui, &mut st, &err.to_string(), true);
                        return;
                    }
                };
                match st.db.create_supplier_with_deadline(&name, &phone_clean, "", 0, &deadline) {
                    Ok(s) => {
                        ui.set_new_supplier_name("".into());
                        ui.set_new_supplier_phone("".into());
                        ui.set_new_supplier_deadline("".into());
                        ui.set_selected_supplier_id(s.id.clone().into());
                        refresh_analytics_and_suppliers(&ui, &st);
                        set_toast(&ui, &mut st, &format!("Ta'minotchi qo'shildi: {}", s.name), false);
                    }
                    Err(err) => set_toast(&ui, &mut st, &err.to_string(), true),
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_supplier_search_edited(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                refresh_analytics_and_suppliers(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_select_supplier(move |sup_id| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                ui.set_selected_supplier_id(sup_id);
                let raw_sups = st.db.list_suppliers().unwrap_or_default();
                refresh_supplier_selection_and_txs(&ui, &st, &raw_sups);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        // Returns true when the transaction was recorded: the dialog closes only then.
        ui.on_record_supplier_tx(move |sup_id, kind_idx, amt_str, dl_str, note| -> bool {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                if sup_id.trim().is_empty() {
                    set_toast(&ui, &mut st, "Avval chap ro'yxatdan ta'minotchini tanlang!", true);
                    return false;
                }
                let amount = match validation::parse_strict_uzs(&amt_str, "O'tkazma summasi", false) {
                    Ok(v) if v > 0 => v,
                    Ok(_) => {
                        set_toast(&ui, &mut st, "O'tkazma summasi 0 dan katta bo'lishi kerak!", true);
                        return false;
                    }
                    Err(err) => {
                        set_toast(&ui, &mut st, &err.to_string(), true);
                        return false;
                    }
                };
                let tx_type = match kind_idx {
                    1 => "debt",
                    2 => "advance",
                    _ => "payment",
                };
                let user = ui.get_active_user().to_string();
                let dl_opt = if dl_str.trim().is_empty() {
                    None
                } else {
                    Some(dl_str.as_str())
                };
                match st
                    .db
                    .record_supplier_transaction(&sup_id, tx_type, amount, dl_opt, &note, &user)
                {
                    Ok(rec) => {
                        ui.set_supplier_tx_amount("".into());
                        ui.set_supplier_tx_note("".into());
                        refresh_analytics_and_suppliers(&ui, &st);
                        st.sync_state.trigger_now();
                        set_toast(
                            &ui,
                            &mut st,
                            &format!(
                                "{}: {} so'm ({})",
                                rec.supplier_name,
                                format_uzs(rec.amount_uzs),
                                format_balance_after_short(rec.balance_after_uzs)
                            ),
                            false,
                        );
                        true
                    }
                    Err(err) => {
                        set_toast(&ui, &mut st, &err.to_string(), true);
                        false
                    }
                }
            } else {
                false
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_update_supplier_deadline(move |sup_id, dl_str| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                match st.db.update_supplier_deadline(&sup_id, &dl_str) {
                    Ok(norm) => {
                        refresh_analytics_and_suppliers(&ui, &st);
                        let msg = if norm.is_empty() {
                            "Deadline olib tashlandi".to_string()
                        } else {
                            let (lbl, _, _) = format_supplier_deadline(&norm);
                            format!("Deadline saqlandi: {lbl}")
                        };
                        set_toast(&ui, &mut st, &msg, false);
                    }
                    Err(err) => set_toast(&ui, &mut st, &err.to_string(), true),
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_set_deadline_days_preset(move |days| {
            if let Some(ui) = ui_weak.upgrade() {
                let tz = db::tashkent_offset();
                let target = chrono::Utc::now().with_timezone(&tz).date_naive()
                    + chrono::Duration::days(days as i64);
                ui.set_selected_supplier_deadline(target.format("%d.%m.%Y").to_string().into());
            }
        });
    }
}
