//! UI callbacks: auth. Moved verbatim out of main.rs (no behaviour change).
#![allow(unused_imports)]
use crate::*;

/// Ombor tab shown after the "Ombor (PIN)" unlock: Bosh sahifa (9), or Sozlamalar (5) when the Devices jump asked for it.
pub(crate) fn ombor_landing_tab(devices_jump: bool) -> i32 {
    if devices_jump {
        5
    } else {
        9
    }
}

#[cfg(test)]
mod landing_tests {
    use super::*;

    #[test]
    fn unlocking_ombor_lands_on_bosh_sahifa() {
        assert_eq!(ombor_landing_tab(false), 9);
        assert_eq!(ombor_landing_tab(true), 5);
    }
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {


    // 2c. Shop Owner Login -> Create Unified 4-Digit PIN -> Quick PIN Unlock
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_submit_login(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                let name = match validation::validate_entity_name(
                    &ui.get_login_owner_name(),
                    "Do'kon egasi ismi",
                    2,
                    80,
                ) {
                    Ok(v) => v,
                    Err(err) => {
                        ui.set_login_error(err.to_string().into());
                        return;
                    }
                };
                let phone = match validation::validate_uz_phone(&ui.get_login_phone(), true) {
                    Ok(v) => v,
                    Err(err) => {
                        ui.set_login_error(err.to_string().into());
                        return;
                    }
                };
                let pass = ui.get_login_password().trim().to_string();

                // Forgotten-PIN recovery on an activated shop: the owner's phone must match too.
                if !st.db.owner_phone_matches(&phone) {
                    ui.set_login_error("Telefon raqami do'kon egasining raqamiga mos kelmadi.".into());
                    return;
                }
                if !st.db.verify_shop_password(&pass).unwrap_or(false) {
                    let wait = st.db.pin_lock_remaining_secs();
                    ui.set_login_error(if wait > 0 {
                        format!("Juda ko'p noto'g'ri urinish! {wait} soniyadan keyin qayta urining.").into()
                    } else {
                        "Aktivatsiya kodi noto'g'ri! O'rnatish paytida egasiga berilgan kodni kiriting.".into()
                    });
                    return;
                }
                // Activation succeeded: the one-time code file is no longer needed.
                remove_activation_code_file(&st.data_dir);

                let _ = st.db.set_setting("owner_name", &name);
                let _ = st.db.set_setting("owner_phone", &phone);
                let _ = st.db.set_setting("shop_activated", "true");
                let _ = st.db.set_setting("auth_logged_in", "true");
                // the code is never shown again after the shop is activated
                ui.set_activation_code_hint("".into());
                ui.set_active_user(name.into());
                ui.set_login_password("".into());
                ui.set_login_error("".into());
                ui.set_keyboard_open(false);
                load_settings_into_ui(&ui, &st.db);
                refresh_shift_and_receipts(&ui, &st);

                // Move directly to Stage 1: Owner creates their personal 4-digit PIN (used for App & Ombor!)
                st.auth_pin_buffer.clear();
                st.auth_pin_first.clear();
                ui.set_auth_pin_length(0);
                ui.set_auth_pin_confirm_step(false);
                ui.set_auth_stage(1);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_auth_pin_digit(move |digit| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                if st.auth_pin_buffer.len() >= 4 {
                    return;
                }
                st.auth_pin_buffer.push_str(&digit);
                let len = st.auth_pin_buffer.len();
                ui.set_auth_pin_length(len as i32);
                ui.set_login_error("".into());

                if len == 4 {
                    let entered = st.auth_pin_buffer.clone();
                    let stage = ui.get_auth_stage();
                    if stage == 1 {
                        // Stage 1: Create & Confirm Unified PIN (App Unlock + Ombor PIN)
                        if !ui.get_auth_pin_confirm_step() {
                            st.auth_pin_first = entered;
                            st.auth_pin_buffer.clear();
                            ui.set_auth_pin_length(0);
                            ui.set_auth_pin_confirm_step(true);
                        } else if entered == st.auth_pin_first {
                            st.auth_pin_buffer.clear();
                            st.auth_pin_first.clear();
                            ui.set_auth_pin_length(0);
                            ui.set_auth_pin_confirm_step(false);
                            if let Err(err) = st.db.set_ombor_pin(&entered) {
                                ui.set_login_error(format!("PIN-kod saqlanmadi: {err}").into());
                                return;
                            }
                            let _ = st.db.set_setting("pin_configured", "true");
                            ui.set_auth_stage(2);
                            ui.set_set_new_pin("".into());
                            ui.set_ombor_pin_is_set(true);
                            match st.db.get_staff(crate::db::staff::OWNER_STAFF_ID).ok().flatten() {
                                Some(owner) => crate::callbacks::shift::enter_session(&ui, &mut st, owner),
                                None => ui.set_is_authenticated(true),
                            }
                            set_toast(&ui, &mut st, "PIN-kod saqlandi! Savdo kuni barakali bo'lsin", false);
                        } else {
                            st.auth_pin_buffer.clear();
                            st.auth_pin_first.clear();
                            ui.set_auth_pin_length(0);
                            ui.set_auth_pin_confirm_step(false);
                            ui.set_login_error("PIN-kodlar mos kelmadi! Qaytadan yarating.".into());
                        }
                    } else if stage == 2 {
                        // Stage 2: Returning Quick PIN Unlock (matches unified ombor_pin) — INSTANT!
                        let who = st.db.authenticate_pin(&entered).unwrap_or(None);
                        st.auth_pin_buffer.clear();
                        ui.set_auth_pin_length(0);
                        if let Some(staff) = who {
                            // A recovery file requested by mistake must not stay on disk.
                            remove_activation_code_file(&st.data_dir);
                            crate::callbacks::shift::enter_session(&ui, &mut st, staff);
                        } else {
                            let wait = st.db.pin_lock_remaining_secs();
                            if wait > 0 {
                                ui.set_login_error(
                                    format!("Juda ko'p noto'g'ri urinish! {wait} soniyadan keyin qayta urining.").into(),
                                );
                            } else {
                                ui.set_login_error("Noto'g'ri PIN-kod! Qayta urinib ko'ring.".into());
                            }
                        }
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_auth_pin_backspace(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.auth_pin_buffer.pop();
                ui.set_auth_pin_length(st.auth_pin_buffer.len() as i32);
                ui.set_login_error("".into());
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_auth_pin_clear(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.auth_pin_buffer.clear();
                ui.set_auth_pin_length(0);
                ui.set_login_error("".into());
            }
        });
    }

    {
        // "Kodni chekda chiqarish": the first-run activation code on the receipt printer
        let ui_weak = ui.as_weak();
        ui.on_print_activation_code(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let code = ui.get_activation_code_hint().to_string();
            if code.is_empty() {
                return;
            }
            let printer = ui.global::<ReceiptCfg>().get_printer().to_string();
            let bytes = activation_code_escpos(&code);
            let ui_bg = ui.as_weak();
            std::thread::spawn(move || {
                let res = send_raw_to_printer(&printer, &bytes);
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_bg.upgrade() {
                        ui.set_toast_is_error(!res.sent_to_hardware);
                        ui.set_toast_message(
                            if res.sent_to_hardware {
                                "Kod chekda chiqarildi"
                            } else {
                                "Printer ulanmagan: kodni ekrandan yozib oling"
                            }
                            .into(),
                        );
                    }
                });
            });
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_auth_switch_to_login(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.pending_refund = None;
                st.pin_buffer.clear();
                st.auth_pin_buffer.clear();
                st.auth_pin_first.clear();
                ui.set_auth_pin_length(0);
                ui.set_auth_pin_confirm_step(false);
                ui.set_login_password("".into());
                // Forgotten PIN: it is stored hashed and cannot be shown. The activation code is NOT handed out
                // here (anyone at the lock screen could read it): the owner types the code they were given at
                // installation, plus their phone number.
                ui.set_login_error(
                    "PIN esdan chiqqan bo'lsa: egasining ismi, telefon raqami va o'rnatishda berilgan aktivatsiya kodini kiriting.".into(),
                );
                ui.set_auth_stage(0);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_logout_owner(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                crate::callbacks::shift::sign_out(&ui, &mut st);
            }
        });
    }


    // 3. Theme toggle
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_toggle_theme(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                let next = !ui.global::<Theme>().get_dark_mode();
                ui.global::<Theme>().set_dark_mode(next);
                let _ = st.db.set_setting("dark_mode", if next { "true" } else { "false" });
            }
        });
    }


    // 4. PIN Modal Keypad
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_pin_digit(move |digit| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                if st.pin_buffer.len() < 4 {
                    st.pin_buffer.push_str(&digit);
                    ui.set_pin_length(st.pin_buffer.len() as i32);
                    ui.set_pin_error("".into());
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_pin_clear(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.pin_buffer.clear();
                ui.set_pin_length(0);
                ui.set_pin_error("".into());
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_pin_backspace(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.pin_buffer.pop();
                ui.set_pin_length(st.pin_buffer.len() as i32);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_pin_submit(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                let who = st.db.authenticate_pin(&st.pin_buffer).unwrap_or(None);
                // A refund needs the owner's PIN; the Ombor button also lets the warehouse clerk in.
                // A refund, a sale into negative stock and a big cash operation each need the OWNER's own PIN.
                let owner_only = st.pending_refund.is_some() || st.pending_oversell || st.pending_cashop_owner || st.pending_z_owner;
                let valid = match (&who, owner_only) {
                    (Some(w), true) => w.role == crate::db::staff::ROLE_OWNER,
                    (Some(w), false) => w.role != crate::db::staff::ROLE_CASHIER,
                    (None, _) => false,
                };
                if valid {
                    remove_activation_code_file(&st.data_dir);
                }
                if valid && owner_only {
                    // The PIN was requested for ONE action: perform exactly that action (no time window that
                    // would let further ones through without a PIN) and stay in Kassa mode.
                    st.pin_buffer.clear();
                    st.touch_activity();
                    ui.set_pin_length(0);
                    ui.set_pin_error("".into());
                    ui.set_pin_modal_open(false);
                    // `valid` with a pending owner action means the owner's own PIN.
                    let owner_name = who.as_ref().map(|w| w.full_name.clone());
                    let waiting_refund = st.pending_refund.take();
                    if let Some(sale_id) = waiting_refund {
                        st.refund_approver = owner_name;
                        perform_refund(&ui, &mut st, &sale_id);
                    } else if st.pending_oversell {
                        // Run the very same checkout again, this time approved (used by that one checkout only).
                        st.pending_oversell = false;
                        st.oversell_approved = true;
                        st.oversell_approver = owner_name;
                        drop(st);
                        ui.invoke_checkout_clicked();
                    } else if st.pending_cashop_owner {
                        st.pending_cashop_owner = false;
                        st.cashop_approver = owner_name;
                        drop(st);
                        ui.invoke_cashop_confirm();
                    } else if st.pending_z_owner {
                        // Z close with cash-on-delivery orders still out: the very same close again, approved.
                        st.pending_z_owner = false;
                        st.z_cod_approver = owner_name;
                        drop(st);
                        ui.invoke_z_confirm();
                    }
                } else if valid {
                    st.pin_buffer.clear();
                    st.touch_activity();
                    ui.set_pin_length(0);
                    ui.set_pin_modal_open(false);
                    st.ombor_actor = who.clone();
                    ui.set_is_owner_session(who.as_ref().is_some_and(|w| w.role == crate::db::staff::ROLE_OWNER));
                    if let Some(w) = &who {
                        ui.set_active_role_text(crate::callbacks::shift::role_label(&w.role).into());
                    }
                    ui.global::<Theme>().set_is_ombor(true);
                    // Lands on Bosh sahifa (today's summary), like signing in with the PIN does
                    let jump = ui.get_devices_jump_pending();
                    ui.set_ombor_tab(ombor_landing_tab(jump));
                    ui.set_devices_jump_pending(false);
                    ui.set_keyboard_open(false);
                    ui.set_journal_period(0);
                    crate::callbacks::tags::refresh_journal_ui(&ui, &st);
                    refresh_products_and_kpis(&ui, &st, "");
                    refresh_analytics_and_suppliers(&ui, &st);
                    refresh_recent_intakes(&ui, &st);
                    set_toast(&ui, &mut st, "Ombor bo'limi ochildi", false);
                } else {
                    st.pin_buffer.clear();
                    ui.set_pin_length(0);
                    let wait = st.db.pin_lock_remaining_secs();
                    if wait > 0 {
                        ui.set_pin_error(
                            format!("Juda ko'p noto'g'ri urinish! {wait} soniyadan keyin qayta urining.").into(),
                        );
                    } else {
                        ui.set_pin_error(
                            if who.is_some() {
                                "Bu amal uchun do'kon egasining PIN-kodi kerak."
                            } else {
                                "Noto'g'ri PIN-kod! Qayta urinib ko'ring."
                            }
                            .into(),
                        );
                    }
                }
            }
        });
    }


    // 4b. PIN dialog dismissed: forget any refund that was waiting for authorization
    {
        let st_rc = Rc::clone(&state);
        ui.on_pin_cancelled(move || {
            if let Ok(mut st) = st_rc.try_borrow_mut() {
                st.pending_refund = None;
                st.pending_oversell = false;
                st.pending_cashop_owner = false;
                st.pending_z_owner = false;
                st.pin_buffer.clear();
            }
        });
    }


    // 5. Switch back to Kassa
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_switch_to_kassa(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                // The owner / warehouse clerk signed in at the PIN screen: leaving Ombor ends their session,
                // and the next person (a cashier) signs in with their own PIN.
                if st.current_staff.as_ref().is_some_and(|s| s.role != crate::db::staff::ROLE_CASHIER) {
                    crate::callbacks::shift::sign_out(&ui, &mut st);
                    return;
                }
                st.ombor_actor = None;
                ui.set_is_owner_session(false);
                ui.set_active_role_text(
                    st.current_staff.as_ref().map(|s| crate::callbacks::shift::role_label(&s.role)).unwrap_or("").into(),
                );
                ui.global::<Theme>().set_is_ombor(false);
                crate::callbacks::tags::refresh_quick_ui(&ui, &mut st);
                ui.set_set_new_pin("".into()); // never keep a typed, unsaved PIN around
                refresh_products_only(&ui, &st, "");
                ui.set_kassa_tab(0);
                ui.set_search_text("".into());
                ui.set_keyboard_open(false);
                let adjusted = sync_carts_with_live_db(&mut st);
                refresh_cart_ui(&ui, &st);
                if adjusted {
                    set_toast(
                        &ui,
                        &mut st,
                        "Savatdagi tovarlar ombordagi yangi qoldiq va narxlarga moslashtirildi",
                        false,
                    );
                }
            }
        });
    }
}
