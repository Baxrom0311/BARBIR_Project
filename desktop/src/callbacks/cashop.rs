//! Cash that moves in or out of the signed-in cashier's drawer without a sale, and hand-overs between cashiers
//! (boards K9 and K10: the receiving cashier types their PIN on the same screen).
#![allow(unused_imports)]
use crate::db::staff::ROLE_CASHIER;
use crate::*;

const OUT_REASONS: [&str; 5] = ["Inkassatsiya", "Mayda pul olish", "Xarajat", "Ta'minotchiga to'lov", "Boshqa"];
const IN_REASONS: [&str; 3] = ["Mayda pul", "Egasi berdi", "Boshqa"];
const TRANSFER_REASONS: [&str; 3] = ["Mayda pul", "Qaytim uchun", "Boshqa"];

fn reset_dialog(ui: &MainWindow, st: &mut AppState) {
    st.cashop_digits.clear();
    st.cashop_pin.clear();
    st.cashop_pending = None;
    st.pending_cashop_owner = false;
    st.cashop_approver = None;
    ui.set_cashop_field(0);
    ui.set_cashop_note("".into());
    ui.set_cashop_amount("".into());
    ui.set_cashop_error("".into());
    ui.set_cashop_pin_length(0);
}

fn close_dialog(ui: &MainWindow, st: &mut AppState) {
    reset_dialog(ui, st);
    ui.set_cashop_open(false);
    ui.set_keyboard_open(false);
}

fn amount_text(d: &str) -> String {
    if d.is_empty() {
        String::new()
    } else {
        format_uzs(d.parse::<i64>().unwrap_or(0))
    }
}

/// Recomputes every figure of the dialog from the typed amount, the mode and the chosen receiver.
pub(crate) fn refresh_dialog(ui: &MainWindow, st: &AppState) {
    let Some(shift) = st.current_shift() else { return };
    let amount: i64 = st.cashop_digits.parse().unwrap_or(0);
    let mine = shift.expected_cash;
    ui.set_cashop_amount(amount_text(&st.cashop_digits).into());
    ui.set_cashop_expected(format_uzs(mine).into());
    ui.set_cashop_my_name(shift.cashier_name.clone().into());
    match ui.get_cashop_mode() {
        0 => ui.set_cashop_after(format_uzs(mine - amount).into()),
        1 => ui.set_cashop_after(format_uzs(mine + amount).into()),
        _ => {
            ui.set_cashop_my_after(format_uzs(mine - amount).into());
            let idx = (ui.get_cashop_receiver().max(0) as usize).min(st.cashop_receivers.len().saturating_sub(1));
            if let Some((_, rec_shift, name)) = st.cashop_receivers.get(idx) {
                let rec_expected = st.db.get_shift_by_id(rec_shift).ok().flatten().map(|s| s.expected_cash).unwrap_or(0);
                ui.set_cashop_receiver_name(name.clone().into());
                ui.set_cashop_rec_expected(format_uzs(rec_expected).into());
                ui.set_cashop_rec_after(format_uzs(rec_expected + amount).into());
            } else {
                ui.set_cashop_receiver_name("".into());
                ui.set_cashop_rec_expected("".into());
                ui.set_cashop_rec_after("".into());
            }
        }
    }
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_cashop_open_requested(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            let (Some(staff), Some(shift)) = (st.current_staff.clone(), st.current_shift()) else {
                set_toast(&ui, &mut st, "Kassa amali uchun avval smenani oching", true);
                return;
            };
            if staff.role != ROLE_CASHIER {
                set_toast(&ui, &mut st, "Kassa pul amali faqat kassir smenasida", true);
                return;
            }
            reset_dialog(&ui, &mut st);
            let others: Vec<(String, String, String, i64)> = st
                .db
                .list_open_shifts()
                .unwrap_or_default()
                .into_iter()
                .filter(|s| s.id != shift.id && !s.staff_id.is_empty())
                .map(|s| (s.staff_id, s.id, s.cashier_name, s.expected_cash))
                .collect();
            ui.set_cashop_receivers(ModelRc::new(VecModel::from(
                others.iter().map(|o| SharedString::from(o.2.as_str())).collect::<Vec<_>>(),
            )));
            ui.set_cashop_receiver_info(ModelRc::new(VecModel::from(
                others
                    .iter()
                    .map(|o| SharedString::from(format!("Kutilgan naqd {}", format_uzs(o.3))))
                    .collect::<Vec<_>>(),
            )));
            st.cashop_receivers = others.into_iter().map(|o| (o.0, o.1, o.2)).collect();
            ui.set_cashop_mode(0);
            ui.set_cashop_reason(0);
            ui.set_cashop_receiver(0);
            refresh_dialog(&ui, &st);
            ui.set_cashop_open(true);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_cashop_cancel(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            close_dialog(&ui, &mut st);
        });
    }
    {
        // The mode chip or the receiver changed: every derived figure follows.
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_cashop_mode_changed(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.cashop_pin.clear();
            ui.set_cashop_pin_length(0);
            ui.set_cashop_error("".into());
            refresh_dialog(&ui, &st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_cashop_key(move |key| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            ui.set_cashop_error("".into());
            if ui.get_cashop_mode() == 2 && ui.get_cashop_field() == 1 {
                match key.as_str() {
                    "⌫" => {
                        st.cashop_pin.pop();
                    }
                    d if d.len() == 1 && d.chars().all(|c| c.is_ascii_digit()) && st.cashop_pin.len() < 4 => {
                        st.cashop_pin.push_str(d)
                    }
                    _ => {}
                }
                ui.set_cashop_pin_length(st.cashop_pin.len() as i32);
                return;
            }
            match key.as_str() {
                "⌫" => {
                    st.cashop_digits.pop();
                }
                d if d.len() == 1 && d.chars().all(|c| c.is_ascii_digit()) => {
                    if st.cashop_digits.len() < 10 && !(st.cashop_digits.is_empty() && d == "0") {
                        st.cashop_digits.push_str(d);
                    }
                }
                _ => {}
            }
            refresh_dialog(&ui, &st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_cashop_confirm(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            let (Some(staff), Some(shift)) = (st.current_staff.clone(), st.current_shift()) else {
                close_dialog(&ui, &mut st);
                return;
            };
            let amount: i64 = st.cashop_digits.parse().unwrap_or(0);
            if amount <= 0 {
                ui.set_cashop_error("Summani kiriting".into());
                return;
            }
            match ui.get_cashop_mode() {
                2 => {
                    let idx = ui.get_cashop_receiver().max(0) as usize;
                    let Some((rec_staff, rec_shift, rec_name)) = st.cashop_receivers.get(idx).cloned() else {
                        ui.set_cashop_error("Hozir uzatish uchun boshqa ochiq smena yo'q".into());
                        return;
                    };
                    if amount > shift.expected_cash {
                        ui.set_cashop_error(format!("Tortmada bunchalik naqd yo'q: {} so'm", format_uzs(shift.expected_cash)).into());
                        return;
                    }
                    if st.cashop_pin.len() < 4 {
                        ui.set_cashop_field(1);
                        ui.set_cashop_error(format!("{} o'z PIN-kodini kiritsin (4 raqam)", rec_name).into());
                        return;
                    }
                    // The receiving cashier confirms with their own PIN.
                    let who = st.db.authenticate_pin(&st.cashop_pin).unwrap_or(None);
                    st.cashop_pin.clear();
                    ui.set_cashop_pin_length(0);
                    match who {
                        Some(w) if w.id == rec_staff => {
                            let reason = TRANSFER_REASONS.get(ui.get_cashop_reason().max(0) as usize).copied().unwrap_or("Boshqa");
                            match st.db.transfer_cash(&shift.id, &rec_shift, amount, reason, &staff.full_name) {
                                Ok(()) => {
                                    st.sync_state.trigger_now();
                                    close_dialog(&ui, &mut st);
                                    refresh_shift_and_receipts(&ui, &st);
                                    set_toast(&ui, &mut st, &format!("{} so'm {} ga uzatildi", format_uzs(amount), rec_name), false);
                                }
                                Err(e) => ui.set_cashop_error(e.to_string().into()),
                            }
                        }
                        _ => {
                            let wait = st.db.pin_lock_remaining_secs();
                            ui.set_cashop_error(
                                if wait > 0 {
                                    format!("Juda ko'p noto'g'ri urinish! {wait} soniyadan keyin qayta urining.")
                                } else {
                                    format!("PIN {} ning PIN-kodiga mos kelmadi", rec_name)
                                }
                                .into(),
                            );
                        }
                    }
                }
                mode => {
                    let (kind, reasons): (&str, &[&str]) = if mode == 0 { ("out", &OUT_REASONS) } else { ("in", &IN_REASONS) };
                    let reason = reasons.get(ui.get_cashop_reason().max(0) as usize).copied().unwrap_or("Boshqa");
                    let note = ui.get_cashop_note().to_string();
                    // A big amount is not refused for the cashier any more: the owner's PIN approves it.
                    let approver = st.cashop_approver.take();
                    if approver.is_none() && crate::db::staff::cashop_needs_owner(st.db.cashop_owner_limit(), amount) {
                        st.pending_cashop_owner = true;
                        st.pin_buffer.clear();
                        ui.set_pin_length(0);
                        ui.set_pin_error("Katta summa uchun egasining PIN-kodini kiriting".into());
                        ui.set_pin_modal_open(true);
                        return;
                    }
                    match st.db.record_cash_op_approved(&shift.id, kind, amount, reason, &note, &staff.full_name, approver.as_deref()) {
                        Ok(_) => {
                            st.sync_state.trigger_now();
                            close_dialog(&ui, &mut st);
                            refresh_shift_and_receipts(&ui, &st);
                            let msg = if kind == "out" { "Kassadan pul chiqarildi" } else { "Kassaga pul qo'yildi" };
                            set_toast(&ui, &mut st, msg, false);
                        }
                        Err(e) => ui.set_cashop_error(e.to_string().into()),
                    }
                }
            }
        });
    }
}
