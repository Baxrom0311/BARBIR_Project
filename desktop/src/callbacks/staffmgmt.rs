//! Ombor -> Xodimlar (people and PINs) and Ombor -> Smenalar (shifts of this kassa, owner handover).
#![allow(unused_imports)]
use crate::callbacks::shift::STALE_SHIFT_HOURS;
use crate::db::sales::Shift;
use crate::db::staff::{Staff, ROLE_CASHIER, ROLE_OWNER, ROLE_WAREHOUSE};
use crate::*;

fn role_text(role: &str) -> &'static str {
    match role {
        ROLE_OWNER => "Egasi",
        ROLE_WAREHOUSE => "Omborchi",
        _ => "Kassir",
    }
}

fn money(v: i64) -> String {
    if v < 0 {
        format!("−{} so'm", format_uzs(-v))
    } else {
        format!("{} so'm", format_uzs(v))
    }
}

// ---------------------------------------------------------------- staff

pub(crate) fn refresh_staff_ui(ui: &MainWindow, st: &AppState) {
    let selected = ui.get_staff_selected_id().to_string();
    let rows: Vec<StaffRow> = st
        .db
        .list_staff(true)
        .unwrap_or_default()
        .into_iter()
        .map(|s| {
            let in_shift = st.db.open_shift_of(&s.id).ok().flatten().is_some();
            StaffRow {
                selected: s.id == selected,
                status_text: if !s.active {
                    "ishdan bo'shatilgan"
                } else if in_shift {
                    "smenada"
                } else {
                    "faol"
                }
                .into(),
                role_text: role_text(&s.role).into(),
                active: s.active,
                initial: s
                    .full_name
                    .chars()
                    .next()
                    .map(|c| c.to_uppercase().collect::<String>())
                    .unwrap_or_default()
                    .into(),
                name: s.full_name.into(),
                id: s.id.into(),
            }
        })
        .collect();
    ui.set_staff_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
}

/// Name of the cashier account an owner makes for himself ("Bahrom - kassir"): on the till the owner signs in as a
/// cashier with a PIN of his own, so the owner-only screens (profit, staff) stay closed there.
pub(crate) fn self_cashier_name(owner: &str) -> String {
    let base: String = owner.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
    format!("{base} - kassir")
}

/// Creates the owner's own cashier account with a free random PIN. Returns the new person and the PIN (shown once).
pub(crate) fn make_self_cashier(db: &Database, owner_name: &str) -> Result<(Staff, String), String> {
    let name = self_cashier_name(owner_name);
    let exists = db.list_staff(true).map_err(|e| e.to_string())?.iter().any(|s| s.active && s.full_name == name);
    if exists {
        return Err(format!("«{name}» allaqachon bor. PINini almashtirish uchun uni ro'yxatdan tanlang"));
    }
    let pin = db.suggest_free_pin().map_err(|e| e.to_string())?;
    let staff = db.create_staff(&name, ROLE_CASHIER, &pin).map_err(|e| e.to_string())?;
    Ok((staff, pin))
}

fn clear_staff_form(ui: &MainWindow) {
    ui.set_staff_selected_id("".into());
    ui.set_staff_selected_owner(false);
    ui.set_staff_selected_active(true);
    ui.set_staff_form_name("".into());
    ui.set_staff_form_pin("".into());
    ui.set_staff_form_role(0);
    ui.set_staff_form_phone("".into());
    ui.set_staff_form_discount(crate::db::staff::DEFAULT_MAX_DISCOUNT_PCT as i32);
    ui.set_staff_selected_role_text("Kassir".into());
    ui.set_staff_form_error("".into());
}

// --------------------------------------------------------------- shifts

fn is_stale(shift: &Shift, stale: &[Shift]) -> bool {
    shift.status == "open" && stale.iter().any(|s| s.id == shift.id)
}

fn local_dt(iso: &str) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    chrono::DateTime::parse_from_rfc3339(iso).ok().map(|d| d.with_timezone(&crate::db::tashkent_offset()))
}

/// "bugun 11:24" for today, "19.12 08:50" for any other day (Tashkent time).
fn when_text(iso: &str) -> String {
    use chrono::Timelike;
    let today = chrono::Utc::now().with_timezone(&crate::db::tashkent_offset()).date_naive();
    match local_dt(iso) {
        Some(d) if d.date_naive() == today => format!("bugun {:02}:{:02}", d.hour(), d.minute()),
        Some(_) => crate::callbacks::shift_screens::dd_mm_hhmm(iso),
        None => iso.to_string(),
    }
}

/// "20 dekabr" is too long for a table: "bugun 11:24 — 18:05", "19.12 08:50 — 18:00".
fn period_text(s: &Shift) -> String {
    match &s.closed_at {
        None => format!("{} — davom etmoqda", when_text(&s.opened_at)),
        Some(c) => {
            let same_day = local_dt(&s.opened_at).map(|d| d.date_naive()) == local_dt(c).map(|d| d.date_naive());
            if same_day {
                format!("{} — {}", when_text(&s.opened_at), crate::callbacks::shift_screens::hhmm(c))
            } else {
                format!("{} — {}", when_text(&s.opened_at), crate::callbacks::shift_screens::dd_mm_hhmm(c))
            }
        }
    }
}

/// "−10 000" / "+2 000" / "0" (no space, the table column is narrow).
fn tight_diff(v: i64) -> String {
    match v {
        0 => "0".into(),
        d if d < 0 => format!("−{}", format_uzs(-d)),
        d => format!("+{}", format_uzs(d)),
    }
}

/// Is `opened_at` inside the chosen period (0 today, 1 last 7 days, 2 last 30 days)?
fn in_period(opened_at: &str, period: i32) -> bool {
    let days_ago = match period {
        0 => 0,
        2 => 29,
        _ => 6,
    };
    let (start, _, _) = crate::db::tashkent_day_utc_bounds(days_ago);
    match (chrono::DateTime::parse_from_rfc3339(opened_at), chrono::DateTime::parse_from_rfc3339(&start)) {
        (Ok(o), Ok(s)) => o >= s,
        _ => true,
    }
}

/// (badge text, kind 0 green / 1 amber / 2 red / 3 blue) of one line of the shifts table.
fn table_badge(s: &Shift, stale: &[Shift]) -> (&'static str, i32) {
    if s.status == "open" {
        return if is_stale(s, stale) { ("UNUTILGAN", 2) } else { ("OCHIQ", 0) };
    }
    if !s.counted {
        return ("SANALMAGAN", 1);
    }
    match s.cash_diff.unwrap_or(0) {
        0 => ("MOS", 0),
        d if d < 0 => ("KAM", 2),
        _ => ("ORTIQ", 3),
    }
}

fn table_diff(s: &Shift) -> (String, i32) {
    if s.status == "open" || !s.counted {
        return ("—".into(), 0);
    }
    let d = s.cash_diff.unwrap_or(0);
    (tight_diff(d), i32::from(d < 0))
}

fn handover_badge(s: &Shift) -> (&'static str, i32) {
    match s.handover_status.as_str() {
        "accepted" => ("QABUL QILINDI", 0),
        _ if s.close_kind != "normal" => ("MAJBURAN YOPILDI", 2),
        "pending" => ("TOPSHIRILMAGAN", 1),
        _ => ("YOPILGAN", 0),
    }
}

fn is_forced_waiting(s: &Shift) -> bool {
    s.status == "closed" && s.close_kind != "normal" && s.handover_status != "accepted"
}

fn is_pending_normal(s: &Shift) -> bool {
    s.status == "closed" && s.close_kind == "normal" && s.handover_status == "pending"
}

pub(crate) fn refresh_shifts_ui(ui: &MainWindow, st: &AppState) {
    use crate::callbacks::shift_screens::{hhmm, hours_open, signed};
    let selected = ui.get_shifts_selected_id().to_string();
    let stale = st.db.stale_open_shifts(STALE_SHIFT_HOURS).unwrap_or_default();
    let all = st.db.list_recent_shifts(300).unwrap_or_default();
    let kassa_no = st.db.kassa_no();

    // ---- O9: table, KPIs
    let cashier_filter = ui.get_shifts_cashier_filter().to_string();
    let kassa_filter = ui.get_shifts_kassa_filter().to_string();
    let period = ui.get_shifts_period();
    let kassa_label = |s: &Shift| format!("Kassa {}", if s.kassa_no > 0 { s.kassa_no } else { kassa_no });
    // The menus offer exactly the people and kassas that have shifts, whatever the period.
    let mut cashiers: Vec<String> = all.iter().filter(|s| !s.cashier_name.is_empty()).map(|s| s.cashier_name.clone()).collect();
    cashiers.sort();
    cashiers.dedup();
    let mut kassas: Vec<String> = all.iter().map(|s| kassa_label(s)).collect();
    kassas.sort_by_key(|k| k.trim_start_matches("Kassa ").parse::<i64>().unwrap_or(0));
    kassas.dedup();
    let with_all = |v: Vec<String>| -> ModelRc<SharedString> {
        ModelRc::new(VecModel::from(
            std::iter::once("hammasi".to_string()).chain(v).map(SharedString::from).collect::<Vec<_>>(),
        ))
    };
    ui.set_shifts_cashier_options(with_all(cashiers));
    ui.set_shifts_kassa_options(with_all(kassas));
    let listed: Vec<&Shift> = all
        .iter()
        .filter(|s| in_period(&s.opened_at, period))
        .filter(|s| cashier_filter == "hammasi" || s.cashier_name == cashier_filter)
        .filter(|s| kassa_filter == "hammasi" || kassa_label(*s) == kassa_filter)
        .collect();
    let open_count = listed.iter().filter(|s| s.status == "open").count();
    let revenue: i64 = listed.iter().map(|s| s.totals().net_revenue).sum();
    let receipts: i64 = listed.iter().map(|s| s.total_sales_count).sum();
    let diff_sum: i64 = listed.iter().filter(|s| s.status == "closed" && s.counted).map(|s| s.cash_diff.unwrap_or(0)).sum();
    let short_count = listed.iter().filter(|s| s.status == "closed" && s.counted && s.cash_diff.unwrap_or(0) < 0).count();
    ui.set_shifts_kpi_count(listed.len().to_string().into());
    ui.set_shifts_kpi_count_sub(if open_count > 0 { format!("{open_count} ochiq") } else { "hammasi yopilgan".into() }.into());
    ui.set_shifts_kpi_revenue(format_uzs(revenue).into());
    ui.set_shifts_kpi_revenue_sub(format!("{receipts} chek").into());
    ui.set_shifts_kpi_diff(if diff_sum == 0 { "0".to_string() } else { signed(diff_sum, true) }.into());
    ui.set_shifts_kpi_diff_sub(if short_count > 0 { format!("{short_count} ta smenada kam") } else { "kam chiqqan smena yo'q".into() }.into());
    ui.set_shifts_kpi_diff_bad(diff_sum < 0);
    let table: Vec<ShiftTableRow> = listed
        .iter()
        .map(|s| {
            let (badge, badge_kind) = table_badge(s, &stale);
            let (diff_text, diff_kind) = table_diff(s);
            ShiftTableRow {
                id: s.id.clone().into(),
                number: format!("№{}", s.shift_number).into(),
                cashier: if s.cashier_name.is_empty() { "—".into() } else { s.cashier_name.clone().into() },
                kassa_text: kassa_label(*s).into(),
                period: period_text(s).into(),
                count_text: s.total_sales_count.to_string().into(),
                revenue_text: format_uzs(s.totals().net_revenue).into(),
                card_text: format_uzs(s.total_card_sales).into(),
                refund_text: format_uzs(s.total_refunds).into(),
                diff_text: diff_text.into(),
                diff_kind,
                badge_text: badge.into(),
                badge_kind,
            }
        })
        .collect();
    ui.set_shifts_table(ModelRc::new(VecModel::from(table)));

    // ---- O11: hand-over list
    let pending = all.iter().filter(|s| is_pending_normal(s)).count();
    let forced = all.iter().filter(|s| is_forced_waiting(s)).count();
    ui.set_shifts_pending_count(pending as i32);
    ui.set_shifts_forced_count(forced as i32);
    let filter = ui.get_shifts_handover_filter();
    let mut closed: Vec<&Shift> = all
        .iter()
        .filter(|s| s.status == "closed")
        .filter(|s| match filter {
            1 => is_pending_normal(s),
            2 => is_forced_waiting(s),
            _ => true,
        })
        .collect();
    // what still needs the owner comes first (the sort is stable: newest first inside each group)
    closed.sort_by_key(|s| s.handover_status == "accepted");
    let rows: Vec<HandoverRow> = closed
        .iter()
        .take(60)
        .map(|s| {
            let (badge, badge_kind) = handover_badge(s);
            let closed_at = s.closed_at.clone().unwrap_or_default();
            let closed_text = if s.close_kind != "normal" {
                format!(
                    "{} ({} s ochiq)",
                    crate::callbacks::shift_screens::dd_mm_hhmm(&closed_at).split(' ').next().unwrap_or(""),
                    {
                        let o = chrono::DateTime::parse_from_rfc3339(&s.opened_at).ok();
                        let c = chrono::DateTime::parse_from_rfc3339(&closed_at).ok();
                        match (o, c) {
                            (Some(o), Some(c)) => c.signed_duration_since(o).num_hours().max(0),
                            _ => 0,
                        }
                    }
                )
            } else {
                crate::callbacks::shift_screens::dd_mm_hhmm(&closed_at)
            };
            HandoverRow {
                id: s.id.clone().into(),
                number: format!("№{}", s.shift_number).into(),
                cashier: s.cashier_name.clone().into(),
                closed_text: closed_text.into(),
                counted_text: if s.counted { format_uzs(s.actual_cash.unwrap_or(0)) } else { "—".into() }.into(),
                diff_text: if s.counted { tight_diff(s.cash_diff.unwrap_or(0)) } else { "—".into() }.into(),
                badge_text: badge.into(),
                badge_kind,
                selected: s.id == selected,
            }
        })
        .collect();
    ui.set_shifts_handover_rows(ModelRc::new(VecModel::from(rows)));
    show_shift_detail(ui, st, &selected, &stale);
    let _ = (hhmm, hours_open);
}

fn show_shift_detail(ui: &MainWindow, st: &AppState, id: &str, stale: &[Shift]) {
    use crate::callbacks::shift_screens::{hhmm, signed};
    ui.set_shifts_can_accept(false);
    ui.set_shifts_can_force_close(false);
    let Some(s) = (!id.is_empty()).then(|| st.db.get_shift_by_id(id).ok().flatten()).flatten() else {
        ui.set_shifts_selected_id("".into());
        ui.set_shifts_detail_title("".into());
        ui.set_shifts_timeline(ModelRc::new(VecModel::from(Vec::<TimelineRow>::new())));
        ui.set_shifts_removed_count(0);
        ui.set_shifts_removed(ModelRc::new(VecModel::from(Vec::<TimelineRow>::new())));
        ui.set_shifts_h_title("".into());
        return;
    };
    let owner = st.ombor_owner().is_some();
    let revenue = s.totals().net_revenue;

    // ---- O10: the report
    ui.set_shifts_detail_title(format!("Smena №{} · {}", s.shift_number, s.cashier_name).into());
    let (badge, kind) = if s.status == "open" {
        if is_stale(&s, stale) { ("UNUTILGAN".to_string(), 2) } else { ("OCHIQ".to_string(), 0) }
    } else if !s.counted {
        ("SANALMAGAN".to_string(), 1)
    } else {
        match s.cash_diff.unwrap_or(0) {
            0 => ("MOS".to_string(), 0),
            d if d < 0 => (format!("FARQ {}", signed(d, true)), 2),
            d => (format!("FARQ {}", signed(d, true)), 3),
        }
    };
    ui.set_shifts_detail_badge(badge.into());
    ui.set_shifts_detail_badge_kind(kind);
    ui.set_shifts_d_revenue(format_uzs(revenue).into());
    ui.set_shifts_d_revenue_sub(format!("{} chek", s.total_sales_count).into());
    ui.set_shifts_d_profit(if owner { format_uzs(s.net_profit) } else { "—".into() }.into());
    let end_iso = s.closed_at.clone().unwrap_or_else(|| chrono::Utc::now().to_rfc3339());
    let minutes = match (chrono::DateTime::parse_from_rfc3339(&s.opened_at), chrono::DateTime::parse_from_rfc3339(&end_iso)) {
        (Ok(o), Ok(e)) => e.signed_duration_since(o).num_minutes().max(0),
        _ => 0,
    };
    ui.set_shifts_d_duration(format!("{} s {} daq", minutes / 60, minutes % 60).into());
    ui.set_shifts_d_duration_sub(
        if s.closed_at.is_some() {
            format!("{} — {}", hhmm(&s.opened_at), hhmm(&end_iso))
        } else {
            format!("{} dan, davom etmoqda", hhmm(&s.opened_at))
        }
        .into(),
    );
    ui.set_shifts_d_cash(format_uzs(s.total_cash_sales).into());
    ui.set_shifts_d_card(format_uzs(s.total_card_sales).into());
    ui.set_shifts_d_debt(format_uzs(s.total_debt_sales).into());
    ui.set_shifts_d_refund(if s.total_refunds > 0 { format!("− {}", format_uzs(s.total_refunds)) } else { "0".into() }.into());
    ui.set_shifts_d_expected(format_uzs(s.expected_cash).into());
    let closed = s.status == "closed";
    ui.set_shifts_d_counted(
        if !closed {
            "—".to_string()
        } else if s.counted {
            format_uzs(s.actual_cash.unwrap_or(0))
        } else {
            "sanalmagan".to_string()
        }
        .into(),
    );
    let diff = s.cash_diff.unwrap_or(0);
    ui.set_shifts_d_diff(
        if !closed || !s.counted { "—".to_string() } else if diff == 0 { "0".to_string() } else { signed(diff, true) }.into(),
    );
    ui.set_shifts_d_diff_bad(closed && s.counted && diff < 0);
    ui.set_shifts_d_reason(s.cash_diff_reason.clone().into());
    let timeline: Vec<TimelineRow> = st
        .db
        .shift_timeline(&s.id)
        .unwrap_or_default()
        .into_iter()
        .map(|e| TimelineRow { time_text: hhmm(&e.at).into(), title: e.title.into(), detail: e.detail.into() })
        .collect();
    ui.set_shifts_timeline(ModelRc::new(VecModel::from(timeline)));
    // Lines taken off receipts before payment (local audit): only the owner sees them.
    let removed: Vec<TimelineRow> = if owner {
        st.db
            .list_cart_removals(&s.id)
            .unwrap_or_default()
            .into_iter()
            .map(|r| {
                let mut detail = format!(
                    "{} · {} so'm · {}",
                    crate::cart_audit::removal_qty_text(r.qty_base, &r.unit),
                    format_uzs(r.amount),
                    crate::db::cart_audit::action_label(&r.action)
                );
                if !r.cashier_name.is_empty() && r.cashier_name != s.cashier_name {
                    detail.push_str(&format!(" · {}", r.cashier_name));
                }
                TimelineRow { time_text: hhmm(&r.created_at).into(), title: r.product_name.into(), detail: detail.into() }
            })
            .collect()
    } else {
        Vec::new()
    };
    ui.set_shifts_removed_count(i32::try_from(removed.len()).unwrap_or(i32::MAX));
    ui.set_shifts_removed(ModelRc::new(VecModel::from(removed)));
    ui.set_shifts_can_force_close(owner && s.status == "open");

    // ---- O11: the hand-over panel
    ui.set_shifts_h_title(format!("№{} · {}", s.shift_number, s.cashier_name).into());
    ui.set_shifts_h_expected(format_uzs(s.expected_cash).into());
    ui.set_shifts_h_counted(if s.counted { format_uzs(s.actual_cash.unwrap_or(0)) } else { "sanalmagan".into() }.into());
    ui.set_shifts_h_diff(if s.counted { if diff == 0 { "0".to_string() } else { signed(diff, true) } } else { "—".into() }.into());
    ui.set_shifts_h_diff_bad(s.counted && diff < 0);
    let can_accept = owner && s.status == "closed" && s.handover_status == "pending";
    ui.set_shifts_can_accept(can_accept);
    ui.set_shifts_h_default(format_uzs(s.actual_cash.unwrap_or(0)).into());
    if can_accept && ui.get_shifts_accept_cash().is_empty() {
        ui.set_shifts_accept_cash(format_uzs(s.actual_cash.unwrap_or(0)).into());
    }
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    // ------------------------------------------------------------ staff
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_staff_select(move |id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            let Ok(Some(s)) = st.db.get_staff(&id) else { return };
            ui.set_staff_selected_id(s.id.clone().into());
            ui.set_staff_selected_owner(s.role == ROLE_OWNER);
            ui.set_staff_selected_active(s.active);
            ui.set_staff_selected_role_text(role_text(&s.role).into());
            ui.set_staff_form_name(s.full_name.into());
            let (phone, pct) = st.db.staff_profile(&s.id).unwrap_or_default();
            ui.set_staff_form_phone(validation::extract_uz_local_digits(&phone).into());
            ui.set_staff_form_discount(pct.clamp(0, 100) as i32);
            ui.set_staff_form_pin("".into());
            ui.set_staff_form_error("".into());
            refresh_staff_ui(&ui, &st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_staff_new(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            clear_staff_form(&ui);
            refresh_staff_ui(&ui, &st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_staff_random_pin(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            match st.db.suggest_free_pin() {
                Ok(p) => {
                    ui.set_staff_form_pin(p.into());
                    ui.set_staff_form_error("".into());
                }
                Err(e) => ui.set_staff_form_error(e.to_string().into()),
            }
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_staff_save(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            if st.ombor_owner().is_none() {
                ui.set_staff_form_error("Xodimlarni faqat do'kon egasi o'zgartira oladi".into());
                return;
            }
            let id = ui.get_staff_selected_id().to_string();
            let pin = ui.get_staff_form_pin().to_string();
            let name = ui.get_staff_form_name().to_string();
            let phone = ui.get_staff_form_phone().to_string();
            let discount = i64::from(ui.get_staff_form_discount());
            // a PIN that was typed (or generated) is shown once on a card after saving
            let shown_pin = pin.trim().to_string();
            let shown_name = name.trim().to_string();
            let result = if id.is_empty() {
                let role = if ui.get_staff_form_role() == 1 { ROLE_WAREHOUSE } else { ROLE_CASHIER };
                // Check the phone first so a bad number does not leave a half-created person behind.
                crate::validation::validate_uz_phone(&phone, false).and_then(|_| {
                    let s = st.db.create_staff(&name, role, &pin)?;
                    st.db.update_staff_profile(&s.id, &s.full_name, &phone, discount)?;
                    Ok(format!("{} qo'shildi", s.full_name))
                })
            } else {
                // Existing person: save name, phone and discount ceiling; a typed PIN replaces the old one.
                let is_owner = id == crate::db::staff::OWNER_STAFF_ID;
                let limit = if is_owner { 100 } else { discount };
                st.db
                    .update_staff_profile(&id, &name, &phone, limit)
                    .and_then(|_| if pin.trim().is_empty() { Ok(()) } else { st.db.set_staff_pin(&id, &pin) })
                    .map(|_| if pin.trim().is_empty() { "Saqlandi".to_string() } else { "Saqlandi, PIN almashtirildi".to_string() })
            };
            match result {
                Ok(msg) => {
                    st.sync_state.trigger_now();
                    clear_staff_form(&ui);
                    if !shown_pin.is_empty() {
                        ui.set_staff_pin_card_name(shown_name.into());
                        ui.set_staff_pin_card_pin(shown_pin.into());
                    }
                    refresh_staff_ui(&ui, &st);
                    set_toast(&ui, &mut st, &msg, false);
                }
                Err(e) => ui.set_staff_form_error(e.to_string().into()),
            }
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        // "Men uchun kassir yarat": a cashier account for the owner himself (a one-person shop)
        ui.on_staff_self_cashier(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            let Some(owner) = st.ombor_owner() else {
                ui.set_staff_form_error("Xodimlarni faqat do'kon egasi o'zgartira oladi".into());
                return;
            };
            match make_self_cashier(&st.db, &owner.full_name) {
                Ok((staff, pin)) => {
                    st.sync_state.trigger_now();
                    clear_staff_form(&ui);
                    ui.set_staff_pin_card_name(staff.full_name.clone().into());
                    ui.set_staff_pin_card_pin(pin.into());
                    refresh_staff_ui(&ui, &st);
                    set_toast(&ui, &mut st, &format!("{} qo'shildi. Kassada shu PIN bilan kiring", staff.full_name), false);
                }
                Err(msg) => ui.set_staff_form_error(msg.into()),
            }
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_staff_toggle_active(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            if st.ombor_owner().is_none() {
                return;
            }
            let id = ui.get_staff_selected_id().to_string();
            if id.is_empty() {
                return;
            }
            let now_active = ui.get_staff_selected_active();
            match st.db.set_staff_active(&id, !now_active) {
                Ok(()) => {
                    st.sync_state.trigger_now();
                    ui.set_staff_selected_active(!now_active);
                    ui.set_staff_form_error("".into());
                    refresh_staff_ui(&ui, &st);
                }
                Err(e) => ui.set_staff_form_error(e.to_string().into()),
            }
        });
    }

    // ----------------------------------------------------------- shifts
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shifts_open_report(move |id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            ui.set_shifts_selected_id(id);
            ui.set_shifts_accept_cash("".into());
            ui.set_shifts_error("".into());
            ui.set_shifts_view(1);
            refresh_shifts_ui(&ui, &st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shifts_back(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            ui.set_shifts_view(0);
            ui.set_shifts_error("".into());
            ui.set_keyboard_open(false);
            refresh_shifts_ui(&ui, &st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shifts_set_period(move |p| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            ui.set_shifts_period(p.clamp(0, 2));
            refresh_shifts_ui(&ui, &st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shifts_set_cashier(move |name| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            ui.set_shifts_cashier_filter(name);
            refresh_shifts_ui(&ui, &st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shifts_set_kassa(move |name| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            ui.set_shifts_kassa_filter(name);
            refresh_shifts_ui(&ui, &st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shifts_open_handover(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            // start on the first closed shift that still waits for the owner
            let first = st
                .db
                .list_recent_shifts(300)
                .unwrap_or_default()
                .into_iter()
                .find(|s| s.status == "closed" && s.handover_status == "pending");
            ui.set_shifts_selected_id(first.map(|s| s.id).unwrap_or_default().into());
            ui.set_shifts_accept_cash("".into());
            ui.set_shifts_error("".into());
            ui.set_shifts_handover_filter(0);
            ui.set_shifts_view(2);
            refresh_shifts_ui(&ui, &st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shifts_handover_select(move |id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            ui.set_shifts_selected_id(id);
            ui.set_shifts_accept_cash("".into());
            ui.set_shifts_error("".into());
            refresh_shifts_ui(&ui, &st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shifts_set_handover_filter(move |f| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            ui.set_shifts_handover_filter(f.clamp(0, 2));
            refresh_shifts_ui(&ui, &st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shifts_open_selected(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            if !ui.get_shifts_selected_id().is_empty() {
                ui.set_shifts_view(1);
                refresh_shifts_ui(&ui, &st);
            }
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shifts_accept(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            let Some(owner) = st.ombor_owner() else {
                ui.set_shifts_error("Hisobotni faqat do'kon egasi qabul qila oladi".into());
                return;
            };
            let amount = match validation::parse_strict_uzs(&ui.get_shifts_accept_cash(), "Qabul qilingan naqd", true) {
                Ok(v) => v,
                Err(e) => {
                    ui.set_shifts_error(e.to_string().into());
                    return;
                }
            };
            let id = ui.get_shifts_selected_id().to_string();
            match st.db.accept_handover(&id, amount, &owner.id) {
                Ok(_) => {
                    st.sync_state.trigger_now();
                    ui.set_shifts_accept_cash("".into());
                    ui.set_shifts_error("".into());
                    ui.set_keyboard_open(false);
                    // continue with the next shift that waits for the owner
                    let next = st
                        .db
                        .list_recent_shifts(300)
                        .unwrap_or_default()
                        .into_iter()
                        .find(|s| s.status == "closed" && s.handover_status == "pending");
                    ui.set_shifts_selected_id(next.map(|s| s.id).unwrap_or(id).into());
                    refresh_shifts_ui(&ui, &st);
                    set_toast(&ui, &mut st, "Smena qabul qilindi", false);
                }
                Err(e) => ui.set_shifts_error(e.to_string().into()),
            }
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shifts_force_close(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            let Some(owner) = st.ombor_owner() else { return };
            let id = ui.get_shifts_selected_id().to_string();
            match st.db.close_shift_as(&id, None, &owner.id) {
                Ok(_) => {
                    st.sync_state.trigger_now();
                    ui.set_shifts_error("".into());
                    refresh_shifts_ui(&ui, &st);
                    set_toast(&ui, &mut st, "Smena majburan yopildi (sanalmagan)", false);
                }
                Err(e) => ui.set_shifts_error(e.to_string().into()),
            }
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_shifts_reprint(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            if print_busy(&ui, &mut st) {
                return;
            }
            let id = ui.get_shifts_selected_id().to_string();
            if let Ok(Some(shift)) = st.db.get_shift_by_id(&id) {
                let is_z = shift.status == "closed";
                start_synchronized_shift_report_print(&ui, &mut st, shift, is_z, None);
            }
        });
    }
}

#[cfg(test)]
mod self_cashier_tests {
    use super::*;

    #[test]
    fn the_name_marks_the_owner_as_a_cashier() {
        assert_eq!(self_cashier_name("  Bahrom   Aka "), "Bahrom Aka - kassir");
        assert!(self_cashier_name(&"x".repeat(200)).chars().count() <= 70);
    }

    #[test]
    fn the_owner_gets_one_cashier_account_with_a_pin_that_works() {
        let db = Database::open_in_memory().expect("db");
        db.set_ombor_pin("1111").expect("owner pin");
        let (staff, pin) = make_self_cashier(&db, "Bahrom").expect("created");
        assert_eq!(staff.role, ROLE_CASHIER);
        assert_eq!(staff.full_name, "Bahrom - kassir");
        assert_eq!(pin.len(), 4);
        assert_ne!(pin, "1111", "the owner's own PIN is never reused");
        // a second tap does not make a second account
        let again = make_self_cashier(&db, "Bahrom");
        assert!(again.is_err());
        assert_eq!(db.list_staff(true).expect("list").iter().filter(|s| s.role == ROLE_CASHIER).count(), 1);
    }
}
