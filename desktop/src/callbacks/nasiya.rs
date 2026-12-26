//! UI callbacks: nasiya. Moved verbatim out of main.rs (no behaviour change).
#![allow(unused_imports)]
use crate::*;

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_nasiya_search_changed(move |q, only_debtors| {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                ui.set_nasiya_search_query(q);
                ui.set_nasiya_only_debtors(only_debtors);
                refresh_nasiya_customers(&ui, &st);
            }
        });
    }

    // Nasiya picker of the sale dialog: the usual customers, or the matches of what the cashier typed.
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_mixed_customer_search(move |q| {
            if let Some(ui) = ui_weak.upgrade() {
                // The picker can open while another handler still holds the state: skip, the next keystroke refreshes
                let Ok(st) = st_rc.try_borrow() else { return };
                refresh_mixed_customers(&ui, &st, q.as_str());
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_add_nasiya_customer(move |name, phone, debt_str| {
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
                let initial_debt = match validation::parse_strict_uzs(
                    &debt_str,
                    "Boshlang'ich qarz",
                    true,
                ) {
                    Ok(v) => v,
                    Err(err) => {
                        set_toast(&ui, &mut st, &err.to_string(), true);
                        return;
                    }
                };
                let user = ui.get_active_user().to_string();
                match st.db.create_customer(&name, &phone_clean, initial_debt, "", &user) {
                    Ok(c) => {
                        ui.set_new_cust_name("".into());
                        ui.set_new_cust_phone("".into());
                        ui.set_new_cust_debt("".into());
                        ui.set_selected_customer_id(c.id.clone().into());
                        if initial_debt == 0 {
                            ui.set_nasiya_only_debtors(false);
                        }
                        refresh_nasiya_customers(&ui, &st);
                        set_toast(&ui, &mut st, &format!("Mijoz qo'shildi: {}", c.full_name), false);
                    }
                    Err(err) => set_toast(&ui, &mut st, &err.to_string(), true),
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_nasiya_amount_key(move |key| {
            if let Some(ui) = ui_weak.upgrade() {
                let next = crate::view::pay_entry::apply_key(&ui.get_nasiya_tx_amount(), &key);
                ui.set_nasiya_tx_amount(next.into());
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_select_nasiya_customer(move |cid| {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                ui.set_selected_customer_id(cid);
                refresh_nasiya_customers(&ui, &st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_record_nasiya_tx(move |cid, mode_idx, amt_str, note| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                if cid.trim().is_empty() {
                    set_toast(&ui, &mut st, "Avval chap ro'yxatdan mijozni tanlang!", true);
                    return;
                }
                let amount = match validation::parse_strict_uzs(&amt_str, "Summa", false) {
                    Ok(v) if v > 0 => v,
                    Ok(_) => {
                        set_toast(&ui, &mut st, "Summa 0 dan katta bo'lishi kerak!", true);
                        return;
                    }
                    Err(err) => {
                        set_toast(&ui, &mut st, &err.to_string(), true);
                        return;
                    }
                };
                let (tx_type, pm) = match mode_idx {
                    1 => ("payment", "card"),
                    2 => ("debt", "debt"),
                    _ => ("payment", "cash"),
                };
                let user = ui.get_active_user().to_string();
                let shift_id = st.current_shift().map(|s| s.id);
                // No shift of their own (owner, clerk): the cash must not land in another cashier's drawer.
                let result = if shift_id.is_none() && pm == "cash" && tx_type == "payment" {
                    st.db.record_customer_debt_tx_no_drawer(&cid, tx_type, amount, pm, &note, &user)
                } else {
                    st.db.record_customer_debt_tx_in_shift(&cid, tx_type, amount, pm, &note, &user, shift_id.as_deref())
                };
                match result {
                    Ok(rec) => {
                        ui.set_nasiya_tx_amount("".into());
                        ui.set_nasiya_tx_note("".into());
                        refresh_nasiya_customers(&ui, &st);
                        refresh_shift_and_receipts(&ui, &st);
                        st.sync_state.trigger_now();
                        let action = if tx_type == "payment" { "to'lov qabul qilindi" } else { "qarz qo'shildi" };
                        set_toast(
                            &ui,
                            &mut st,
                            &format!(
                                "{}: {} so'm {action} (Qoldiq: {} so'm)",
                                rec.customer_name,
                                format_uzs(rec.amount_uzs),
                                format_uzs(rec.balance_after_uzs)
                            ),
                            false,
                        );
                    }
                    Err(err) => set_toast(&ui, &mut st, &err.to_string(), true),
                }
            }
        });
    }
}
