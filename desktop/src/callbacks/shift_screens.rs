//! Cashier shift screens: the sign-in dialog (K7 / K8), the Z close screen (K11) and closing somebody else's
//! forgotten shift (K12). The banknote count shared by K8 and K11 lives here too.
#![allow(unused_imports)]
use crate::callbacks::shift::{finish_closed_shift, prompt_shift, sign_out, STALE_SHIFT_HOURS};
use crate::db::staff::{ROLE_CASHIER, ROLE_OWNER};
use crate::*;
use chrono::{Datelike, Timelike};
use std::cell::RefCell as StdRefCell;

/// Banknotes counted in the drawer, largest first (so'm).
pub(crate) const DENOMS: [i64; 8] = [200_000, 100_000, 50_000, 20_000, 10_000, 5_000, 2_000, 1_000];

#[derive(Default)]
struct ShiftUi {
    counts: [i64; 8],
    active: usize,
    touched: bool,
    foreign_target: Option<String>,
    /// Blind Z close: (shift id, counted cash) fixed by the cashier's first confirm. Kept until the shift closes, so
    /// leaving the Z screen and coming back cannot be used to re-type the count after the expected cash was shown.
    z_lock: Option<(String, i64)>,
}

thread_local! {
    // Slint callbacks all run on the UI thread, so a thread-local keeps this state out of the shared AppState.
    static SHIFT_UI: StdRefCell<ShiftUi> = StdRefCell::new(ShiftUi::default());
}

fn with_ui<R>(f: impl FnOnce(&mut ShiftUi) -> R) -> R {
    SHIFT_UI.with(|c| f(&mut c.borrow_mut()))
}

// ------------------------------------------------------------------ text helpers

const MONTHS: [&str; 12] =
    ["yanvar", "fevral", "mart", "aprel", "may", "iyun", "iyul", "avgust", "sentabr", "oktabr", "noyabr", "dekabr"];

fn local(iso: &str) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    chrono::DateTime::parse_from_rfc3339(iso).ok().map(|d| d.with_timezone(&crate::db::tashkent_offset()))
}

/// "20 dekabr, 14:32" (Tashkent time).
pub(crate) fn uz_date_time(iso: &str) -> String {
    match local(iso) {
        Some(d) => format!("{} {}, {:02}:{:02}", d.day(), MONTHS[(d.month0() as usize).min(11)], d.hour(), d.minute()),
        None => iso.to_string(),
    }
}

/// "14:32" (Tashkent time).
pub(crate) fn hhmm(iso: &str) -> String {
    local(iso).map(|d| format!("{:02}:{:02}", d.hour(), d.minute())).unwrap_or_default()
}

/// "19.12 18:00" (Tashkent time).
pub(crate) fn dd_mm_hhmm(iso: &str) -> String {
    local(iso).map(|d| format!("{:02}.{:02} {:02}:{:02}", d.day(), d.month(), d.hour(), d.minute())).unwrap_or_default()
}

pub(crate) fn hours_open(iso: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|d| chrono::Utc::now().signed_duration_since(d.with_timezone(&chrono::Utc)).num_hours().max(0))
        .unwrap_or(0)
}

pub(crate) fn signed(v: i64, plus_sign: bool) -> String {
    if v < 0 {
        format!("− {}", format_uzs(-v))
    } else if plus_sign {
        format!("+ {}", format_uzs(v))
    } else {
        format_uzs(v)
    }
}

fn digits_to_text(d: &str) -> String {
    if d.is_empty() {
        String::new()
    } else {
        format_uzs(d.parse::<i64>().unwrap_or(0))
    }
}

/// Feeds a keypad key into a digit string (max 10 digits, no leading zeros, "0" alone is a valid count).
pub(crate) fn apply_digit_key(digits: &mut String, key: &str) {
    match key {
        "⌫" => {
            digits.pop();
        }
        d if d.len() == 1 && d.chars().all(|c| c.is_ascii_digit()) => {
            if digits.len() < 10 {
                digits.push_str(d);
            }
        }
        _ => {}
    }
    if digits.len() > 1 && digits.starts_with('0') {
        *digits = digits.trim_start_matches('0').to_string();
        if digits.is_empty() {
            digits.push('0');
        }
    }
}

// ------------------------------------------------------------------ banknote count

pub(crate) fn denom_total() -> i64 {
    with_ui(|u| u.counts.iter().zip(DENOMS).map(|(c, d)| c * d).sum())
}

pub(crate) fn reset_denoms() {
    with_ui(|u| {
        u.counts = [0; 8];
        u.active = 0;
        u.touched = false;
    });
}

pub(crate) fn refresh_denoms(ui: &MainWindow, expected: Option<i64>) {
    let rows: Vec<DenomRow> = with_ui(|u| {
        DENOMS
            .iter()
            .enumerate()
            .map(|(i, d)| DenomRow {
                value_text: format_uzs(*d).into(),
                count_text: u.counts[i].to_string().into(),
                sum_text: format_uzs(u.counts[i] * d).into(),
                active: u.active == i,
            })
            .collect()
    });
    ui.set_shift_denoms(ModelRc::new(VecModel::from(rows)));
    let total = denom_total();
    ui.set_shift_total_text(format_uzs(total).into());
    ui.set_shift_reason_needed(matches!(expected, Some(exp) if exp > 0 && total != exp));
    match expected {
        Some(exp) if exp > 0 => {
            if total == exp {
                ui.set_shift_match_text(format!("Kutilgan {} bilan mos", format_uzs(exp)).into());
                ui.set_shift_match_ok(true);
            } else {
                ui.set_shift_match_text(format!("Kutilgan {} dan farq: {}", format_uzs(exp), signed(total - exp, true)).into());
                ui.set_shift_match_ok(false);
            }
        }
        _ => {
            ui.set_shift_match_text("".into());
            ui.set_shift_match_ok(false);
        }
    }
}

fn expected_for_open(ui: &MainWindow, st: &AppState) -> Option<i64> {
    if ui.get_z_denom_open() || ui.get_shift_modal_mode() != 2 {
        None
    } else {
        st.db.default_opening_cash()
    }
}

// ------------------------------------------------------------------ K7 / K8 prompt

/// Fills the K8 "open a shift" screen.
pub(crate) fn fill_open_screen(ui: &MainWindow, st: &AppState, name: &str) {
    reset_denoms();
    ui.set_shift_reason("".into());
    let now = chrono::Utc::now().to_rfc3339();
    ui.set_shift_open_sub(
        format!("{} · Kassa {} · {}. Tortmadagi pulni sanab kiriting.", name, st.db.kassa_no(), uz_date_time(&now)).into(),
    );
    let expected = st.db.default_opening_cash();
    ui.set_shift_expected_text(expected.map(format_uzs).unwrap_or_default().into());
    refresh_denoms(ui, expected);
}

/// Fills the K7 screen: the cashier's own previous shift is still open.
pub(crate) fn fill_old_shift(ui: &MainWindow, old: &crate::db::sales::Shift) {
    ui.set_shift_old_title(format!("Smena №{} · {} dan", old.shift_number, uz_date_time(&old.opened_at)).into());
    ui.set_shift_old_age(format!("{} soat ochiq", hours_open(&old.opened_at)).into());
    ui.set_shift_old_count(old.total_sales_count.to_string().into());
    ui.set_shift_old_expected(format_uzs(old.expected_cash).into());
    ui.set_shift_old_card_debt(format!("{} / {}", format_uzs(old.total_card_sales), format_uzs(old.total_debt_sales)).into());
}

fn open_with(ui: &MainWindow, st: &mut AppState, amount: i64, expected: Option<i64>, note: &str) {
    let Some(staff) = st.current_staff.clone() else { return };
    match st.db.open_shift_noted(&staff.id, amount, expected, note) {
        Ok(shift) => {
            ui.set_shift_reason("".into());
            ui.set_shift_reason_needed(false);
            st.shift_cash_digits.clear();
            reset_denoms();
            ui.set_shift_modal_mode(0);
            ui.set_shift_modal_error("".into());
            st.reset_carts();
            refresh_cart_ui(ui, st);
            refresh_shift_and_receipts(ui, st);
            set_toast(ui, st, &format!("Smena #{} ochildi", shift.shift_number), false);
        }
        Err(err) => ui.set_shift_modal_error(err.to_string().into()),
    }
}

// ------------------------------------------------------------------ K11 Z close

/// Blind Z close: the expected cash (and therefore the difference and the cash lines it is made of) stays hidden
/// while a non-owner counts the drawer. The owner always sees it; once the count is fixed it is shown to everyone.
pub(crate) fn z_hides_expected(blind_setting: bool, role: &str, count_locked: bool) -> bool {
    blind_setting && role != ROLE_OWNER && !count_locked
}

/// What the confirm button does on the Z screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ZConfirmStep {
    /// Nothing counted yet.
    NeedCount,
    /// Blind count fixed but it does not match: show expected + difference and ask for the reason.
    RevealAndAskReason,
    /// A difference without a reason.
    NeedReason,
    /// Close the shift with this count.
    Close,
}

/// Pure decision of one confirm press. `hidden` is [`z_hides_expected`] before the press.
pub(crate) fn z_confirm_step(hidden: bool, counted: Option<i64>, expected: i64, reason: &str) -> ZConfirmStep {
    let Some(counted) = counted else { return ZConfirmStep::NeedCount };
    if counted == expected {
        ZConfirmStep::Close
    } else if hidden {
        ZConfirmStep::RevealAndAskReason
    } else if reason.trim().is_empty() {
        ZConfirmStep::NeedReason
    } else {
        ZConfirmStep::Close
    }
}

/// The count fixed by a blind confirm for this shift, if any.
pub(crate) fn z_locked_amount(shift_id: &str) -> Option<i64> {
    with_ui(|u| u.z_lock.as_ref().filter(|(id, _)| id == shift_id).map(|(_, a)| *a))
}

fn z_hidden_now(st: &AppState, shift_id: &str) -> bool {
    let role = st.current_staff.as_ref().map(|s| s.role.as_str()).unwrap_or(ROLE_CASHIER);
    z_hides_expected(st.db.z_blind_close_enabled(), role, z_locked_amount(shift_id).is_some())
}

/// Computes everything the Z screen shows from the signed-in cashier's open shift.
pub(crate) fn fill_z(ui: &MainWindow, st: &AppState) -> bool {
    let Some(shift) = st.current_shift() else { return false };
    let hidden = z_hidden_now(st, &shift.id);
    ui.set_z_blind(hidden);
    ui.set_z_count_locked(z_locked_amount(&shift.id).is_some());
    let b = st.db.shift_breakdown(&shift.id).unwrap_or_default();
    let mut lines: Vec<KvRow> = Vec::new();
    let mut push = |label: String, value: String, red: bool| {
        lines.push(KvRow { label: label.into(), value: value.into(), kind: i32::from(red) });
    };
    push("Smena ochilganda".into(), format_uzs(b.opening), false);
    push(format!("Naqd savdo ({} chek)", b.cash_sales_count), format!("+ {}", format_uzs(b.cash_sales)), false);
    push("Aralash chekdagi naqd qism".into(), format!("+ {}", format_uzs(b.mixed_cash)), false);
    push("Vozvrat (naqd qismi)".into(), format!("− {}", format_uzs(b.refund_cash)), b.refund_cash > 0);
    push(format!("Kassadan pul chiqarish ({} ta)", b.out_count), format!("− {}", format_uzs(b.out_total)), b.out_total > 0);
    push("Kassaga pul qo'yish".into(), format!("+ {}", format_uzs(b.in_total)), false);
    if b.other != 0 {
        push("Nasiya to'lovi va boshqa".into(), signed(b.other, true), b.other < 0);
    }
    // Kafe yetkazish: kuryerlar bo'yicha qatorlar (do'konda / yetkazmasiz bo'sh).
    for (label, value, red) in crate::cafe::delivery::screen_rows(&st.db, &shift.id) {
        push(label, value, red);
    }
    // Almashtirishlar (kiyim do'koni; boshqa do'konda bo'sh).
    for (label, value, red) in st.db.shift_exchange_rows(&shift.id) {
        push(label, value, red);
    }
    if hidden {
        // The cash lines add up to the expected amount: none of them reaches the screen during a blind count.
        lines.clear();
    }
    ui.set_z_lines(ModelRc::new(VecModel::from(lines)));
    let now = chrono::Utc::now().to_rfc3339();
    ui.set_z_sub(
        format!("{} · Smena №{} · {} dan {} gacha", shift.cashier_name, shift.shift_number, hhmm(&shift.opened_at), hhmm(&now)).into(),
    );
    ui.set_z_expected(if hidden { "—".to_string() } else { format_uzs(shift.expected_cash) }.into());
    ui.set_z_card(format_uzs(shift.total_card_sales).into());
    ui.set_z_debt(format_uzs(shift.total_debt_sales).into());
    ui.set_z_count(shift.total_sales_count.to_string().into());

    let waiting: Vec<(usize, i64)> = st
        .carts
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.is_empty())
        .map(|(i, c)| (i, c.iter().map(CartLine::line_total).fold(0i64, i64::saturating_add)))
        .collect();
    ui.set_z_warning(match waiting.first() {
        Some((i, sum)) => format!(
            "Diqqat: {} ta kutayotgan chek bor (Chek {} · {}). Smenani yopishdan oldin uni to'lang yoki bekor qiling.",
            waiting.len(),
            i + 1,
            format_uzs(*sum)
        ),
        None => crate::cafe::delivery::z_warning(&st.db.delivery_open_cod(&shift.id).unwrap_or_default()),
    }
    .into());

    ui.set_z_counted(digits_to_text(&st.shift_cash_digits).into());
    if st.shift_cash_digits.is_empty() || hidden {
        ui.set_z_diff_kind(0);
        ui.set_z_diff_text("".into());
    } else {
        let diff = st.shift_cash_digits.parse::<i64>().unwrap_or(0) - shift.expected_cash;
        match diff {
            0 => {
                ui.set_z_diff_kind(1);
                ui.set_z_diff_text("Mos".into());
            }
            d if d < 0 => {
                ui.set_z_diff_kind(2);
                ui.set_z_diff_text(format!("{} (kam)", signed(d, true)).into());
            }
            d => {
                ui.set_z_diff_kind(3);
                ui.set_z_diff_text(format!("{} (ortiq)", signed(d, true)).into());
            }
        }
    }
    true
}

/// Opens the Z screen for the signed-in cashier (menu "Z-Hisobot" or K7 "Yopib, hisobotni topshirish").
pub(crate) fn open_z(ui: &MainWindow, st: &mut AppState) {
    st.shift_cash_digits.clear();
    // A blind count already fixed for this shift comes back as it was (it cannot be typed again).
    if let Some(locked) = st.current_shift().and_then(|s| z_locked_amount(&s.id)) {
        st.shift_cash_digits = locked.to_string();
    }
    ui.set_z_reason("".into());
    ui.set_z_error("".into());
    ui.set_z_denom_open(false);
    if fill_z(ui, st) {
        ui.set_z_open(true);
    } else {
        ui.set_kassa_tab(0);
        set_toast(ui, st, "Ochiq smena topilmadi", true);
    }
}

fn close_z_screen(ui: &MainWindow, st: &mut AppState) {
    st.shift_cash_digits.clear();
    ui.set_z_open(false);
    ui.set_z_denom_open(false);
    ui.set_z_error("".into());
    ui.set_z_reason("".into());
    ui.set_keyboard_open(false);
    if ui.get_kassa_tab() == 2 {
        ui.set_kassa_tab(0);
    }
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    // ---- keypad of the banknote count (K8, and the count sheet of K11)
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shift_key(move |key| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            with_ui(|u| {
                let i = u.active.min(7);
                u.touched = true;
                match key.as_str() {
                    "⌫" => u.counts[i] /= 10,
                    d if d.len() == 1 && d.chars().all(|c| c.is_ascii_digit()) => {
                        let digit = d.parse::<i64>().unwrap_or(0);
                        if u.counts[i] < 1_000 {
                            u.counts[i] = u.counts[i] * 10 + digit;
                        }
                    }
                    _ => {}
                }
            });
            ui.set_shift_modal_error("".into());
            let expected = expected_for_open(&ui, &st);
            refresh_denoms(&ui, expected);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shift_denom_select(move |i| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            with_ui(|u| u.active = (i.max(0) as usize).min(7));
            let expected = expected_for_open(&ui, &st);
            refresh_denoms(&ui, expected);
        });
    }
    // ---- K8: open the shift
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shift_confirm(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            if ui.get_shift_modal_mode() != 2 {
                return;
            }
            if !with_ui(|u| u.touched) {
                ui.set_shift_modal_error("Tortmadagi pulni sanab kiriting".into());
                return;
            }
            let expected = st.db.default_opening_cash();
            let total = denom_total();
            let reason = ui.get_shift_reason().to_string();
            if expected.is_some_and(|e| e != total) && reason.trim().is_empty() {
                ui.set_shift_modal_error("Farq sababini yozing".into());
                return;
            }
            open_with(&ui, &mut st, total, expected, &reason);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shift_confirm_expected(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            if ui.get_shift_modal_mode() != 2 {
                return;
            }
            match st.db.default_opening_cash() {
                Some(v) => open_with(&ui, &mut st, v, Some(v), ""),
                None => ui.set_shift_modal_error("Egasi boshlang'ich pulni belgilamagan: sanab kiriting".into()),
            }
        });
    }
    // ---- K7: close my own old shift first (opens the Z screen on top)
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shift_close_old(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            open_z(&ui, &mut st);
        });
    }

    // ---- K11 handlers
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_z_key(move |key| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            if st.current_shift().is_some_and(|s| z_locked_amount(&s.id).is_some()) {
                return;
            }
            let mut digits = std::mem::take(&mut st.shift_cash_digits);
            apply_digit_key(&mut digits, &key);
            st.shift_cash_digits = digits;
            ui.set_z_error("".into());
            fill_z(&ui, &st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_z_back(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            close_z_screen(&ui, &mut st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_z_open_denom(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            if st.current_shift().is_some_and(|s| z_locked_amount(&s.id).is_some()) {
                return;
            }
            reset_denoms();
            ui.set_z_denom_open(true);
            refresh_denoms(&ui, None);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_z_denom_apply(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            let locked = st.current_shift().is_some_and(|s| z_locked_amount(&s.id).is_some());
            if with_ui(|u| u.touched) && !locked {
                st.shift_cash_digits = denom_total().to_string();
            }
            ui.set_z_denom_open(false);
            ui.set_z_error("".into());
            fill_z(&ui, &st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_z_confirm(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            let (Some(shift), Some(staff)) = (st.current_shift(), st.current_staff.clone()) else {
                ui.set_z_error("Ochiq smena topilmadi".into());
                return;
            };
            let hidden = z_hidden_now(&st, &shift.id);
            let counted: Option<i64> = match z_locked_amount(&shift.id) {
                Some(locked) => Some(locked),
                None if st.shift_cash_digits.is_empty() => None,
                None => Some(st.shift_cash_digits.parse().unwrap_or(0)),
            };
            let reason = ui.get_z_reason().to_string();
            if hidden {
                if let Some(c) = counted {
                    // The blind count is final from here on: the expected amount is about to be shown.
                    with_ui(|u| u.z_lock = Some((shift.id.clone(), c)));
                    st.shift_cash_digits = c.to_string();
                }
            }
            match z_confirm_step(hidden, counted, shift.expected_cash, &reason) {
                ZConfirmStep::NeedCount => {
                    ui.set_z_error("Tortmadagi naqd pulni sanab kiriting (bo'sh bo'lsa 0)".into());
                    return;
                }
                ZConfirmStep::RevealAndAskReason => {
                    fill_z(&ui, &st);
                    ui.set_z_error("Sanalgan summa qayd etildi. Farq bor: sababini yozing va smenani yoping".into());
                    return;
                }
                ZConfirmStep::NeedReason => {
                    ui.set_z_error("Farq sababini yozing".into());
                    return;
                }
                ZConfirmStep::Close => {}
            }
            let actual = counted.unwrap_or(0);
            // Kafe yetkazish: cash-on-delivery orders of this shift still out -> closing anyway needs the owner's
            // PIN (the approval is used by this one confirm only). The owner closing his own shift is not asked.
            let cod_approver = st.z_cod_approver.take();
            let open_cod = st.db.delivery_open_cod(&shift.id).unwrap_or_default();
            if !open_cod.is_empty() && cod_approver.is_none() && staff.role != crate::db::staff::ROLE_OWNER {
                st.pending_z_owner = true;
                st.pin_buffer.clear();
                ui.set_pin_length(0);
                ui.set_pin_error("Naqd yetkazmalar yopilmagan: smenani yopish uchun egasining PIN-kodi".into());
                ui.set_pin_modal_open(true);
                return;
            }
            let reason = crate::cafe::delivery::z_close_reason(&reason, &open_cod, cod_approver.as_deref());
            let forgotten = ui.get_shift_modal_mode() == 1;
            if forgotten {
                // Receipts left on hold in a forgotten shift are stale: drop them so they do not block the close.
                let _ = st.db.save_held_carts(&shift.id, &[]);
                st.reset_carts();
            }
            match st.db.close_shift_with_reason(&shift.id, Some(actual), &staff.id, &reason) {
                Ok(closed) => {
                    with_ui(|u| u.z_lock = None);
                    close_z_screen(&ui, &mut st);
                    finish_closed_shift(&ui, &mut st, closed);
                    if forgotten {
                        prompt_shift(&ui, &mut st);
                        set_toast(&ui, &mut st, "Eski smena yopildi. Endi yangi smenani oching", false);
                    } else {
                        // The shift is over: the next person signs in with their own PIN.
                        sign_out(&ui, &mut st);
                    }
                }
                Err(err) => {
                    // e.g. a waiting receipt: the (possibly just fixed) count is shown with its expected amount
                    fill_z(&ui, &st);
                    ui.set_z_error(err.to_string().into());
                }
            }
        });
    }

    // ---- K12: close the forgotten shift of another cashier
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shift_foreign_open(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            let Some(me) = st.current_staff.clone() else { return };
            let target = st
                .db
                .stale_open_shifts(STALE_SHIFT_HOURS)
                .unwrap_or_default()
                .into_iter()
                .find(|s| s.staff_id != me.id);
            let Some(t) = target else {
                crate::callbacks::shift::refresh_stale_card(&ui, &st);
                return;
            };
            with_ui(|u| u.foreign_target = Some(t.id.clone()));
            ui.set_foreign_title(format!("{} smenasini yopish", t.cashier_name).into());
            ui.set_foreign_sub(
                format!(
                    "Smena №{} · Kassa {} · {} dan ochiq qolgan ({} soat)",
                    t.shift_number,
                    t.kassa_no.max(1),
                    dd_mm_hhmm(&t.opened_at),
                    hours_open(&t.opened_at)
                )
                .into(),
            );
            ui.set_foreign_count(t.total_sales_count.to_string().into());
            ui.set_foreign_expected(format_uzs(t.expected_cash).into());
            ui.set_foreign_card_debt(format!("{} / {}", format_uzs(t.total_card_sales), format_uzs(t.total_debt_sales)).into());
            ui.set_foreign_closer(me.full_name.into());
            ui.set_foreign_counted(false);
            ui.set_foreign_amount("".into());
            ui.set_foreign_error("".into());
            ui.set_foreign_open(true);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shift_foreign_confirm(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            let Some(staff) = st.current_staff.clone() else { return };
            let Some(target_id) = with_ui(|u| u.foreign_target.clone()) else {
                ui.set_foreign_open(false);
                return;
            };
            let amount = if ui.get_foreign_counted() {
                let digits: String = ui.get_foreign_amount().chars().filter(|c| c.is_ascii_digit()).collect();
                if digits.is_empty() {
                    ui.set_foreign_error("Sanagan summangizni kiriting yoki \"Sanamadim\" ni tanlang".into());
                    return;
                }
                Some(digits.parse::<i64>().unwrap_or(0))
            } else {
                None
            };
            match st.db.close_shift_as(&target_id, amount, &staff.id) {
                Ok(closed) => {
                    st.sync_state.trigger_now();
                    ui.set_foreign_open(false);
                    ui.set_keyboard_open(false);
                    with_ui(|u| u.foreign_target = None);
                    crate::callbacks::shift::refresh_stale_card(&ui, &st);
                    prompt_shift(&ui, &mut st);
                    let how = if amount.is_some() { "sanalgan" } else { "sanalmagan" };
                    set_toast(
                        &ui,
                        &mut st,
                        &format!("{} smenasi yopildi ({how}): egasi tekshiradi", closed.cashier_name),
                        false,
                    );
                }
                Err(err) => ui.set_foreign_error(err.to_string().into()),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digit_keys_build_and_trim_numbers() {
        let mut d = String::new();
        for k in ["0", "0", "5", "0", "0"] {
            apply_digit_key(&mut d, k);
        }
        assert_eq!(d, "500");
        apply_digit_key(&mut d, "⌫");
        assert_eq!(d, "50");
        let mut z = String::new();
        apply_digit_key(&mut z, "0");
        assert_eq!(z, "0");
        for _ in 0..12 {
            apply_digit_key(&mut d, "9");
        }
        assert_eq!(d.len(), 10);
    }

    #[test]
    fn denom_total_follows_counts() {
        reset_denoms();
        with_ui(|u| {
            u.counts[0] = 1; // 200 000
            u.counts[1] = 2; // 2 x 100 000
            u.counts[7] = 3; // 3 x 1 000
        });
        assert_eq!(denom_total(), 403_000);
        reset_denoms();
        assert_eq!(denom_total(), 0);
    }

    #[test]
    fn blind_z_hides_the_expected_cash_from_everyone_but_the_owner_until_the_count_is_fixed() {
        assert!(z_hides_expected(true, ROLE_CASHIER, false));
        assert!(z_hides_expected(true, crate::db::staff::ROLE_WAREHOUSE, false));
        assert!(!z_hides_expected(true, ROLE_OWNER, false), "the owner always sees the expected cash");
        assert!(!z_hides_expected(true, ROLE_CASHIER, true), "shown once the count is fixed");
        assert!(!z_hides_expected(false, ROLE_CASHIER, false), "setting off: the classic screen");
    }

    #[test]
    fn z_confirm_steps() {
        use ZConfirmStep::*;
        assert_eq!(z_confirm_step(true, None, 100, ""), NeedCount);
        assert_eq!(z_confirm_step(false, None, 100, "x"), NeedCount);
        // blind: a matching count closes at once, a different one is revealed first (no reason asked blind)
        assert_eq!(z_confirm_step(true, Some(100), 100, ""), Close);
        assert_eq!(z_confirm_step(true, Some(90), 100, "sabab"), RevealAndAskReason);
        // open (or after the reveal): a difference needs a reason
        assert_eq!(z_confirm_step(false, Some(90), 100, "  "), NeedReason);
        assert_eq!(z_confirm_step(false, Some(90), 100, "qaytim xato"), Close);
        assert_eq!(z_confirm_step(false, Some(0), 0, ""), Close);
    }

    #[test]
    fn a_blind_lock_belongs_to_one_shift() {
        with_ui(|u| u.z_lock = Some(("s1".into(), 50_000)));
        assert_eq!(z_locked_amount("s1"), Some(50_000));
        assert_eq!(z_locked_amount("s2"), None);
        with_ui(|u| u.z_lock = None);
        assert_eq!(z_locked_amount("s1"), None);
    }

    #[test]
    fn uzbek_dates() {
        assert_eq!(uz_date_time("2026-12-20T09:32:00+00:00"), "20 dekabr, 14:32");
        assert_eq!(hhmm("2026-12-20T09:32:00Z"), "14:32");
        assert_eq!(dd_mm_hhmm("2026-12-19T13:00:00Z"), "19.12 18:00");
        assert_eq!(signed(-10_000, true), "− 10 000");
        assert_eq!(signed(5_000, true), "+ 5 000");
        assert_eq!(signed(5_000, false), "5 000");
    }
}
