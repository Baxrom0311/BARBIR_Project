//! UI callbacks: system. Moved verbatim out of main.rs (no behaviour change).
#![allow(unused_imports)]
use crate::*;

/// Wiping the database needs the owner and the typed word NOLGA (any letter case).
pub(crate) fn reset_confirmed(word: &str, is_owner: bool) -> bool {
    is_owner && word.trim().eq_ignore_ascii_case("NOLGA")
}

#[cfg(test)]
mod reset_tests {
    use super::*;

    #[test]
    fn reset_needs_the_owner_and_the_word() {
        assert!(reset_confirmed("NOLGA", true));
        assert!(reset_confirmed(" nolga ", true));
        assert!(!reset_confirmed("", true));
        assert!(!reset_confirmed("nol", true));
        assert!(!reset_confirmed("NOLGA", false));
    }
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_save_settings(move |store, owner, phone, pin, printer, sync_url| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                let store_clean = match validation::validate_entity_name(
                    &store,
                    "Do'kon nomi",
                    2,
                    80,
                ) {
                    Ok(v) => v,
                    Err(err) => {
                        set_toast(&ui, &mut st, &err.to_string(), true);
                        return;
                    }
                };
                let owner_clean = match validation::validate_entity_name(
                    &owner,
                    "Do'kon egasi ismi",
                    2,
                    80,
                ) {
                    Ok(v) => v,
                    Err(err) => {
                        set_toast(&ui, &mut st, &err.to_string(), true);
                        return;
                    }
                };
                let phone_clean = match validation::validate_uz_phone(&phone, true) {
                    Ok(v) => v,
                    Err(err) => {
                        set_toast(&ui, &mut st, &err.to_string(), true);
                        return;
                    }
                };
                let url_clean = match validation::validate_optional_url(&sync_url) {
                    Ok(v) => v,
                    Err(err) => {
                        set_toast(&ui, &mut st, &err.to_string(), true);
                        return;
                    }
                };
                // Last check before anything is written: a bad new PIN rejects the whole form.
                if let Err(err) = st.db.change_ombor_pin(&pin) {
                    set_toast(&ui, &mut st, &err.to_string(), true);
                    return;
                }
                let tagline = ui.global::<ReceiptCfg>().get_tagline().trim().to_string();
                if tagline.chars().count() > 40 {
                    set_toast(&ui, &mut st, "Chek shiori 40 belgidan oshmasligi kerak", true);
                    return;
                }
                // Shop name and receipt header are shop-wide: saved together and queued for the other kassas / web.
                if let Err(err) = st.db.save_shop_settings(&[("store_name", store_clean.clone()), ("receipt_tagline", tagline.clone())]) {
                    tracing::warn!(error = %err, "do'kon sozlamalarini saqlab bo'lmadi");
                }
                let _ = st.db.set_setting("owner_name", &owner_clean);
                let _ = st.db.set_setting("owner_phone", &phone_clean);
                let _ = st.db.set_setting("printer_name", printer.trim());
                let _ = st.db.set_setting("sync_url", &url_clean);
                ui.set_set_store_name(store_clean.into());
                ui.set_set_owner_name(owner_clean.clone().into());
                ui.set_set_owner_phone(validation::extract_uz_local_digits(&phone_clean).into());
                ui.set_set_new_pin("".into());
                ui.set_ombor_pin_is_set(st.db.has_ombor_pin());
                ui.set_set_sync_url(url_clean.into());
                ui.set_active_user(owner_clean.into());
                ui.set_keyboard_open(false);
                st.sync_state.trigger_now();
                st.updater_state.trigger_check();
                set_toast(&ui, &mut st, "Sozlamalar muvaffaqiyatli saqlandi!", false);
            }
        });
    }

    // Telefon bilan kirish: link this shop to a phone + password account (off the UI thread; password never stored/logged).
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_link_account(move |phone, pass, pass2, store| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let (db, local_ready) = {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                (st.db.clone(), st.sync_state.is_local_server_ready())
            };
            let phone = phone.to_string();
            let store = store.to_string();
            let pass = pass.to_string();
            let pass2 = pass2.to_string();
            // Clear the password fields right away: the values now live only in this job.
            ui.set_account_pass("".into());
            ui.set_account_pass2("".into());
            ui.set_account_busy(true);
            ui.set_account_status_error(false);
            ui.set_account_status("Yuborilmoqda...".into());
            ui.set_keyboard_open(false);
            let ui_bg = ui.as_weak();
            std::thread::spawn(move || {
                let result = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    Ok(rt) => rt.block_on(async {
                        let client = reqwest::Client::new();
                        crate::sync::account::link_account(&db, &client, local_ready, &phone, &pass, &pass2, &store).await
                    }),
                    Err(_) => Err(crate::sync::account::AccountLinkError::Offline),
                };
                drop(pass);
                drop(pass2);
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_bg.upgrade() {
                        ui.set_account_busy(false);
                        match result {
                            Ok(acc) => {
                                ui.set_account_status_error(false);
                                ui.set_account_status("Tayyor! Endi telefon ilovasida shu raqam va parol bilan kirasiz.".into());
                                ui.set_account_linked_phone(acc.phone.into());
                                ui.set_account_phone("".into());
                            }
                            Err(e) => {
                                ui.set_account_status_error(true);
                                ui.set_account_status(e.user_message().into());
                            }
                        }
                    }
                });
            });
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_backup_now(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_loading_message("Baza zaxira nusxasi yaratilmoqda...".into());
                ui.set_is_loading(true);
                let db_clone = st_rc.borrow().db.clone();
                let dir = st_rc.borrow().data_dir.join("backups");
                let ui_bg = ui.as_weak();
                std::thread::spawn(move || {
                    let res = db_clone.backup_database(&dir);
                    std::thread::sleep(Duration::from_millis(650));
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_bg.upgrade() {
                            ui.set_is_loading(false);
                            match res {
                                Ok(path) => {
                                    ui.set_toast_is_error(false);
                                    ui.set_toast_message(
                                        format!(
                                            "Zaxira yaratildi: {}",
                                            path.file_name().unwrap_or_default().to_string_lossy()
                                        )
                                        .into(),
                                    );
                                }
                                Err(err) => {
                                    ui.set_toast_is_error(true);
                                    ui.set_toast_message(format!("Zaxira xatosi: {err}").into());
                                }
                            }
                        }
                    });
                });
            }
        });
    }


    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_reset_database(move |word| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                if !reset_confirmed(word.as_str(), ui.get_is_owner_session()) {
                    set_toast(&ui, &mut st, "Bazani nolga tushirish bekor qilindi: NOLGA so'zi yozilmadi", true);
                    return;
                }
                let backup_dir = st.data_dir.join("backups");
                // Events the server has not received yet would be lost for good: ask for a second press first.
                let unsent = st.db.unsent_outbox_count().unwrap_or(0);
                let step = {
                    let mut armed = RESET_ARMED.lock().unwrap_or_else(|p| p.into_inner());
                    reset_step(&mut armed, Instant::now(), unsent)
                };
                let allow_loss = match step {
                    ResetStep::Proceed(allow) => allow,
                    ResetStep::AskConfirm => {
                        set_toast(
                            &ui,
                            &mut st,
                            &format!(
                                "Yuborilmagan {unsent} ta hodisa yo'qoladi. Davom etish uchun {RESET_CONFIRM_SECS} soniya ichida tugmani yana bosing"
                            ),
                            true,
                        );
                        return;
                    }
                };
                // Clear legacy external server JSON file if present; embedded server reads baribiz.db directly!
                let server_json = st.data_dir.join("server_sync_data.json");
                if server_json.exists() {
                    let _ = std::fs::remove_file(&server_json);
                }
                match st.db.reset_business_data_guarded(Some(&backup_dir), allow_loss) {
                    Ok(()) => {
                        st.reset_carts();
                        st.last_scanned_idx = None;
                        st.last_printed_sale = None;
                        st.last_printed_shift = None;
                        st.sync_state.pending_count.store(0, Ordering::Relaxed);
                        ui.set_search_text("".into());
                        reset_pay_inputs(&ui);
                        ui.set_discount_input("".into());
                        ui.set_customer_name("".into());
                        ui.set_customer_phone("".into());
                        ui.set_last_scanned_name("Skaner kutmoqda...".into());
                        ui.set_last_scanned_price("".into());
                        ui.set_intake_product_id("".into());
                        ui.set_intake_product_name("".into());
                        ui.set_selected_supplier_id("".into());
                        ui.set_selected_customer_id("".into());
                        ui.set_receipt_has_data(false);
                        refresh_cart_ui(&ui, &st);
                        refresh_products_and_kpis(&ui, &st, "");
                        refresh_shift_and_receipts(&ui, &st);
                        refresh_nasiya_customers(&ui, &st);
                        refresh_analytics_and_suppliers(&ui, &st);
                        refresh_recent_intakes(&ui, &st);
                        set_toast(
                            &ui,
                            &mut st,
                            "Baza nolga tushirildi (zaxira saqlandi) — toza holat",
                            false,
                        );
                    }
                    Err(err) => {
                        set_toast(&ui, &mut st, &format!("Bazani tozalash xatosi: {err}"), true);
                    }
                }
            }
        });
    }


    // 11b. Built-in Kassir Calculator callbacks
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_calc_key(move |key| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                st.calc.press(&key);
                ui.set_calc_display(st.calc.formatted_display().into());
                ui.set_calc_expression(st.calc.expression.clone().into());
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_calc_apply_cash(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                let val = st.calc.integer_result();
                ui.set_active_pay(0);
                ui.set_cash_input(val.to_string().into());
                ui.set_calc_modal_open(false);
                refresh_cart_ui(&ui, &st);
            }
        });
    }


    // 11b-2. Built-in Mobile QR Pairing Modal callbacks (Lokal Wi-Fi + Bulut pos.baribiz.uz)
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_open_qr_pairing(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                let cur_url = st
                    .db
                    .get_setting("sync_url")
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| crate::db::DEFAULT_SERVER_URL.to_string());
                let is_local = cur_url.starts_with("http://127.0.0.1")
                    || cur_url.starts_with("http://localhost");
                // Primary method: rotating single-use QR (never embeds the permanent shop token).
                // The old static Wi-Fi QR stays available as "Eski usul (faqat Wi-Fi)".
                let _ = (is_local, &mut st);
                ui.set_qr_mode(2);
                ui.set_qr_modal_open(true);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_qr_select_mode(move |mode| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                if mode == 2 {
                    ui.set_qr_mode(2);
                } else {
                    prepare_qr_pairing_modal(&ui, &mut st, mode);
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_qr_refresh(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                let mode = ui.get_qr_mode();
                if mode != 2 {
                    prepare_qr_pairing_modal(&ui, &mut st, mode);
                }
            }
        });
    }


    // 11c. Fullscreen Monoblock Kiosk controls (F11 dev toggle + PIN-protected Settings Exit)
    {
        let ui_weak = ui.as_weak();
        let cover_taskbar_state = Rc::new(RefCell::new(false));
        ui.on_toggle_fullscreen(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut cover = cover_taskbar_state.borrow_mut();
                *cover = !*cover;
                let _ = enforce_frameless_window_for_current_app(*cover);
                let _ = disable_edge_gestures_for_current_app();
                let _ = ui.window().is_maximized();
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_close_window(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let _ = ui.hide();
            }
        });
    }
}

/// How long the owner has to press "Bazani nolga tushirish" a second time to accept losing unsent events.
const RESET_CONFIRM_SECS: u64 = 15;

static RESET_ARMED: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ResetStep {
    /// Nothing is waiting to be sent, or the owner confirmed: run the reset (`true` = unsent events may be lost).
    Proceed(bool),
    /// Unsent events exist and no confirmation yet: warn and wait for a second press.
    AskConfirm,
}

/// Two-press confirmation for a reset that would destroy events the server has not received yet.
pub(crate) fn reset_step(armed_at: &mut Option<Instant>, now: Instant, unsent: i64) -> ResetStep {
    if unsent <= 0 {
        *armed_at = None;
        return ResetStep::Proceed(false);
    }
    match *armed_at {
        Some(t) if now.duration_since(t) <= Duration::from_secs(RESET_CONFIRM_SECS) => {
            *armed_at = None;
            ResetStep::Proceed(true)
        }
        _ => {
            *armed_at = Some(now);
            ResetStep::AskConfirm
        }
    }
}

#[cfg(test)]
mod reset_step_tests {
    use super::*;

    #[test]
    fn an_empty_outbox_resets_at_once() {
        let mut armed = None;
        assert_eq!(reset_step(&mut armed, Instant::now(), 0), ResetStep::Proceed(false));
    }

    #[test]
    fn unsent_events_need_a_second_press_within_the_window() {
        let mut armed = None;
        let t0 = Instant::now();
        assert_eq!(reset_step(&mut armed, t0, 3), ResetStep::AskConfirm);
        assert_eq!(reset_step(&mut armed, t0 + Duration::from_secs(5), 3), ResetStep::Proceed(true));
        // The confirmation is used up: the next press asks again.
        assert_eq!(reset_step(&mut armed, t0 + Duration::from_secs(6), 3), ResetStep::AskConfirm);
    }

    #[test]
    fn a_late_second_press_only_asks_again() {
        let mut armed = None;
        let t0 = Instant::now();
        assert_eq!(reset_step(&mut armed, t0, 2), ResetStep::AskConfirm);
        assert_eq!(reset_step(&mut armed, t0 + Duration::from_secs(60), 2), ResetStep::AskConfirm);
    }
}
