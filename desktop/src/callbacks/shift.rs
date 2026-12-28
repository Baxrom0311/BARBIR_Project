//! Signing in with a PIN and the per-cashier shift dialog (open / close / close somebody else's forgotten shift).
#![allow(unused_imports)]
use crate::db::staff::{Staff, ROLE_CASHIER, ROLE_OWNER};
use crate::*;

/// A shift counts as forgotten after this many hours (or when the day has changed).
pub(crate) const STALE_SHIFT_HOURS: i64 = 14;

pub(crate) fn role_label(role: &str) -> &'static str {
    match role {
        ROLE_OWNER => "Do'kon egasi",
        crate::db::staff::ROLE_WAREHOUSE => "Omborchi",
        _ => "Kassir",
    }
}

/// Starts a session for the person who just entered their PIN.
/// The owner and the warehouse clerk go straight to Ombor; a cashier lands in Kassa and must have a shift.
pub(crate) fn enter_session(ui: &MainWindow, st: &mut AppState, staff: Staff) {
    clear_done_card(ui, st);
    st.current_staff = Some(staff.clone());
    st.ombor_actor = if staff.role == ROLE_CASHIER { None } else { Some(staff.clone()) };
    ui.set_is_owner_session(staff.role == ROLE_OWNER);
    ui.set_active_role_text(role_label(&staff.role).into());
    st.shift_cash_digits.clear();
    st.touch_activity();
    ui.set_active_user(staff.full_name.clone().into());
    ui.set_login_error("".into());
    ui.set_is_authenticated(true);
    if staff.role == ROLE_CASHIER {
        ui.global::<Theme>().set_is_ombor(false);
        ui.set_kassa_tab(0);
        prompt_shift(ui, st);
        // Receipts this cashier left on hold in their open shift come back after a restart or a sign-in.
        restore_carts(st);
        refresh_cart_ui(ui, st);
        crate::callbacks::tags::refresh_quick_ui(ui, st);
    } else {
        ui.set_shift_modal_mode(0);
        ui.global::<Theme>().set_is_ombor(true);
        ui.set_ombor_tab(9);
        ui.set_journal_period(0);
        crate::callbacks::tags::refresh_journal_ui(ui, st);
        ui.set_keyboard_open(false);
        refresh_products_and_kpis(ui, st, "");
        refresh_analytics_and_suppliers(ui, st);
        refresh_recent_intakes(ui, st);
    }
    refresh_shift_and_receipts(ui, st);
}

/// Ends the session (the shift itself stays open) and shows the PIN screen for the next person.
pub(crate) fn sign_out(ui: &MainWindow, st: &mut AppState) {
    clear_done_card(ui, st);
    st.auth_pin_buffer.clear();
    st.auth_pin_first.clear();
    st.shift_cash_digits.clear();
    st.pending_refund = None;
    st.pending_oversell = false;
    st.oversell_approved = false;
    st.oversell_approver = None;
    st.pending_cashop_owner = false;
    st.cashop_approver = None;
    st.pending_z_owner = false;
    st.z_cod_approver = None;
    st.pin_buffer.clear();
    st.current_staff = None;
    st.no_receipt = false;
    ui.set_no_receipt(false);
    st.reset_carts();
    ui.set_discount_input("".into());
    st.ombor_actor = None;
    // a PIN that was shown once never stays on screen after the owner leaves
    ui.set_staff_pin_card_pin("".into());
    ui.set_staff_pin_card_name("".into());
    ui.set_is_owner_session(false);
    ui.set_active_role_text("".into());
    ui.set_auth_pin_length(0);
    ui.set_auth_pin_confirm_step(false);
    ui.set_keyboard_open(false);
    ui.set_pin_modal_open(false);
    ui.set_intake_modal_open(false);
    ui.set_receipt_modal_open(false);
    ui.set_shift_modal_mode(0);

    ui.global::<Theme>().set_is_ombor(false);
    ui.set_kassa_tab(0);
    ui.set_login_password("".into());
    ui.set_login_error("".into());
    let pin_ready = st.db.get_setting("pin_configured").ok().flatten().map(|v| v == "true").unwrap_or(false);
    ui.set_auth_stage(if pin_ready { 2 } else { 1 });
    ui.set_is_authenticated(false);
    st.touch_activity();
}

/// Decides what the cashier has to do about their shift and shows the dialog (or hides it).
/// "kecha 18:00" / "bugun 09:05" / "19.12 18:00" (Tashkent time) for the amber card.
pub(crate) fn opened_since_label(opened_iso: &str, now: chrono::DateTime<chrono::Utc>) -> String {
    let Ok(opened) = chrono::DateTime::parse_from_rfc3339(opened_iso) else {
        return format_tashkent_time(opened_iso, true);
    };
    let tz = crate::db::tashkent_offset();
    let local = opened.with_timezone(&tz);
    let days = now.with_timezone(&tz).date_naive().signed_duration_since(local.date_naive()).num_days();
    let hm = local.format("%H:%M");
    match days {
        0 => format!("bugun {hm}"),
        1 => format!("kecha {hm}"),
        _ => format!("{} {hm}", local.format("%d.%m")),
    }
}

/// The amber "previous shift not closed" card under the receipts column.
pub(crate) fn refresh_stale_card(ui: &MainWindow, st: &AppState) {
    let foreign = st.current_staff.as_ref().and_then(|me| {
        st.db
            .stale_open_shifts(STALE_SHIFT_HOURS)
            .unwrap_or_default()
            .into_iter()
            .find(|s| s.staff_id != me.id)
    });
    match foreign {
        Some(s) => {
            ui.set_stale_title(format!("{} · Kassa {}", s.cashier_name, s.kassa_no.max(1)).into());
            ui.set_stale_detail(format!("{} dan ochiq", opened_since_label(&s.opened_at, chrono::Utc::now())).into());
        }
        None => {
            ui.set_stale_title("".into());
            ui.set_stale_detail("".into());
        }
    }
}

pub(crate) fn prompt_shift(ui: &MainWindow, st: &mut AppState) {
    refresh_stale_card(ui, st);
    st.shift_cash_digits.clear();
    ui.set_shift_modal_error("".into());
    let Some(staff) = st.current_staff.clone() else {
        ui.set_shift_modal_mode(0);
        return;
    };
    if staff.role != ROLE_CASHIER {
        ui.set_shift_modal_mode(0);
        return;
    }
    ui.set_shift_modal_name(staff.full_name.clone().into());
    ui.set_shift_modal_initial(
        staff.full_name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into()).into(),
    );
    let stale = st.db.stale_open_shifts(STALE_SHIFT_HOURS).unwrap_or_default();
    // Other cashiers whose shift is open right now (K7 footer: "this does not affect you").
    let others: Vec<String> = st
        .db
        .list_open_shifts()
        .unwrap_or_default()
        .into_iter()
        .filter(|s| s.staff_id != staff.id && !s.cashier_name.is_empty())
        .map(|s| format!("{} (Kassa {})", s.cashier_name, s.kassa_no.max(1)))
        .collect();
    ui.set_shift_other_text(
        if others.is_empty() {
            String::new()
        } else {
            format!("{} smenasi hozir ochiq. Bu sizga ta'sir qilmaydi.", others.join(", "))
        }
        .into(),
    );
    let now = chrono::Utc::now().to_rfc3339();
    ui.set_shift_welcome_sub(
        format!(
            "Kassa {} · {} · PIN qabul qilindi",
            st.db.kassa_no(),
            crate::callbacks::shift_screens::uz_date_time(&now)
        )
        .into(),
    );
    if let Some(old) = stale.iter().find(|s| s.staff_id == staff.id) {
        crate::callbacks::shift_screens::fill_old_shift(ui, old);
        ui.set_shift_modal_mode(1);
    } else if st.db.open_shift_of(&staff.id).ok().flatten().is_some() {
        ui.set_shift_modal_mode(0);
    } else {
        crate::callbacks::shift_screens::fill_open_screen(ui, st, &staff.full_name);
        ui.set_shift_modal_mode(2);
    }
}

/// After a shift was closed: back-up, print the Z-report and sync (shared by the Z button and the dialog).
pub(crate) fn finish_closed_shift(ui: &MainWindow, st: &mut AppState, closed: crate::db::sales::Shift) {
    // VACUUM INTO of a year of data takes seconds: it runs on its own thread, never on the UI thread.
    {
        let backup_dir = st.data_dir.join("backups");
        let db = st.db.clone();
        let ui_bg = ui.as_weak();
        std::thread::spawn(move || {
            if let Err(err) = db.backup_database(&backup_dir) {
                let msg = format!("Zaxira xatosi: {err}");
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_bg.upgrade() {
                        ui.set_toast_is_error(true);
                        ui.set_toast_message(msg.into());
                    }
                });
            }
        });
    }
    st.sync_state.trigger_now();
    start_synchronized_shift_report_print(ui, st, closed, true, None);
}

/// Locks Ombor after idle time. Whoever signed in at the PIN screen (owner / warehouse clerk) is signed out cleanly;
/// a cashier who only stepped into Ombor goes back to their own till. The Kirim draft is never touched.
pub(crate) fn lock_ombor(ui: &MainWindow, st: &mut AppState) {
    st.pending_refund = None;
    st.pending_oversell = false;
    st.pending_cashop_owner = false;
    st.pending_z_owner = false;
    st.pin_buffer.clear();
    ui.set_intake_modal_open(false);
    ui.set_keyboard_open(false);
    if st.current_staff.as_ref().is_some_and(|s| s.role != ROLE_CASHIER) {
        sign_out(ui, st);
        return;
    }
    st.ombor_actor = None;
    ui.set_is_owner_session(false);
    ui.set_active_role_text(st.current_staff.as_ref().map(|s| role_label(&s.role)).unwrap_or("").into());
    ui.global::<Theme>().set_is_ombor(false);
    refresh_products_only(ui, st, "");
    ui.set_kassa_tab(0);
}

/// Room for one scan typed without a focused field: a GS1 DataMatrix (Asl Belgisi) is 83 to 130+ characters with FNC1
/// separators, so the old 64-byte cap cut the marking code. 512 leaves room for any real code.
pub(crate) const SCAN_BUF_MAX: usize = 512;

/// Appends scanned characters (`\x1d` is the GS1 group separator) without ever growing past [`SCAN_BUF_MAX`].
pub(crate) fn scan_buf_push(buf: &mut String, text: &str) {
    for c in text.chars() {
        if buf.len() + c.len_utf8() > SCAN_BUF_MAX {
            break;
        }
        buf.push(c);
    }
}

/// Longest pause between two characters of one scan, and the slowest average that still counts as a scanner.
const SCAN_MAX_GAP_MS: u128 = 120;
const SCAN_MAX_AVG_MS: u128 = 60;
const SCAN_MIN_LEN: usize = 4;

/// Decides whether the characters collected without a focused text field were a barcode scan.
pub(crate) fn scan_looks_like_scanner(len: usize, first_to_last_ms: u128) -> bool {
    len >= SCAN_MIN_LEN && first_to_last_ms / (len as u128).saturating_sub(1).max(1) <= SCAN_MAX_AVG_MS
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    {
        let st_rc = Rc::clone(state);
        ui.on_scan_char(move |text| {
            let mut st = st_rc.borrow_mut();
            let now = Instant::now();
            match st.scan_times {
                Some((first, last)) if now.duration_since(last).as_millis() <= SCAN_MAX_GAP_MS => {
                    st.scan_times = Some((first, now));
                }
                _ => {
                    st.scan_buf.clear();
                    st.scan_times = Some((now, now));
                }
            }
            scan_buf_push(&mut st.scan_buf, &text);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.on_scan_flush(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            let code = std::mem::take(&mut st.scan_buf);
            let times = st.scan_times.take();
            let Some((first, last)) = times else { return };
            if st.current_shift().is_none() || !scan_looks_like_scanner(code.chars().count(), last.duration_since(first).as_millis()) {
                return;
            }
            st.touch_activity();
            // A scan on Cheklar / Nasiyalar / X-Hisobot brings the cashier back to the sale screen
            if ui.get_kassa_tab() != 0 {
                ui.set_kassa_tab(0);
            }
            add_scanned_code_to_cart(&ui, &mut st, &code);
        });
    }
}

#[cfg(test)]
mod stale_label_tests {
    use super::opened_since_label;
    use chrono::TimeZone;

    #[test]
    fn card_says_today_yesterday_or_the_date() {
        let tz = crate::db::tashkent_offset();
        let now = tz.with_ymd_and_hms(2026, 12, 20, 14, 32, 0).unwrap().with_timezone(&chrono::Utc);
        let at = |d: u32, h: u32, m: u32| tz.with_ymd_and_hms(2026, 12, d, h, m, 0).unwrap().to_rfc3339();
        assert_eq!(opened_since_label(&at(20, 9, 5), now), "bugun 09:05");
        assert_eq!(opened_since_label(&at(19, 18, 0), now), "kecha 18:00");
        assert_eq!(opened_since_label(&at(17, 18, 0), now), "17.12 18:00");
    }
}

#[cfg(test)]
mod scan_tests {
    use super::{scan_buf_push, scan_looks_like_scanner, SCAN_BUF_MAX};

    #[test]
    fn a_full_datamatrix_code_with_group_separators_fits_in_the_buffer() {
        let code = format!("0104780000000011215abcdefghij{}91EE11{}92{}", '\u{1d}', '\u{1d}', "A".repeat(88));
        assert!(code.len() > 100 && code.len() < SCAN_BUF_MAX);
        let mut buf = String::new();
        // one character at a time, the way the key events arrive
        for c in code.chars() {
            scan_buf_push(&mut buf, &c.to_string());
        }
        assert_eq!(buf, code, "nothing is cut, the separators survive");
        assert!(buf.contains('\u{1d}'));
    }

    #[test]
    fn the_buffer_never_grows_past_its_cap() {
        let mut buf = String::new();
        for _ in 0..(SCAN_BUF_MAX + 50) {
            scan_buf_push(&mut buf, "7");
        }
        assert_eq!(buf.len(), SCAN_BUF_MAX);
        // a multi-byte character that does not fit is dropped whole, not split
        let mut small = "x".repeat(SCAN_BUF_MAX - 1);
        scan_buf_push(&mut small, "\u{0436}");
        assert_eq!(small.len(), SCAN_BUF_MAX - 1);
    }

    #[test]
    fn fast_bursts_are_scans_and_slow_typing_is_not() {
        // 13 digits in 60 ms (a scanner), 13 digits over 3 s (a person)
        assert!(scan_looks_like_scanner(13, 60));
        assert!(scan_looks_like_scanner(13, 12 * 50));
        assert!(!scan_looks_like_scanner(13, 3_000));
        // too short is never a barcode
        assert!(!scan_looks_like_scanner(3, 10));
        assert!(!scan_looks_like_scanner(0, 0));
    }
}
