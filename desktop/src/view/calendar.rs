//! Extracted from main.rs (pure move, no behaviour change).
#![allow(unused_imports)]
use crate::*;

pub(crate) fn parse_calendar_date_opt(raw: &str) -> Option<chrono::NaiveDate> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    chrono::NaiveDate::parse_from_str(t, "%d.%m.%Y")
        .or_else(|_| chrono::NaiveDate::parse_from_str(t, "%Y-%m-%d"))
        .ok()
}

pub(crate) fn refresh_calendar_modal(ui: &MainWindow, st: &AppState) {
    use chrono::Datelike;
    let tz = db::tashkent_offset();
    let today = chrono::Utc::now().with_timezone(&tz).date_naive();
    let selected_raw = if st.calendar_target == 0 {
        ui.get_new_supplier_deadline().to_string()
    } else {
        ui.get_selected_supplier_deadline().to_string()
    };
    let selected_date = parse_calendar_date_opt(&selected_raw);

    let first_of_month = chrono::NaiveDate::from_ymd_opt(st.calendar_year, st.calendar_month, 1)
        .unwrap_or(today);
    let next_month_first = if st.calendar_month >= 12 {
        chrono::NaiveDate::from_ymd_opt(st.calendar_year + 1, 1, 1).unwrap_or(today)
    } else {
        chrono::NaiveDate::from_ymd_opt(st.calendar_year, st.calendar_month + 1, 1).unwrap_or(today)
    };
    let days_in_month = (next_month_first - first_of_month).num_days().clamp(28, 31) as u32;
    let leading_blanks = first_of_month.weekday().num_days_from_monday() as usize;

    let mut cells: Vec<CalendarDayCell> = Vec::with_capacity(42);
    for slot in 0..42usize {
        if slot < leading_blanks || slot >= leading_blanks + days_in_month as usize {
            cells.push(CalendarDayCell {
                day_text: "".into(),
                date_value: "".into(),
                is_today: false,
                is_selected: false,
                is_past: false,
            });
        } else {
            let day_num = (slot - leading_blanks + 1) as u32;
            let date = chrono::NaiveDate::from_ymd_opt(st.calendar_year, st.calendar_month, day_num)
                .unwrap_or(today);
            cells.push(CalendarDayCell {
                day_text: day_num.to_string().into(),
                date_value: date.format("%d.%m.%Y").to_string().into(),
                is_today: date == today,
                is_selected: selected_date == Some(date),
                is_past: date < today,
            });
        }
    }

    let month_title = format!(
        "{} {}",
        crate::db::analytics::uz_month_name(st.calendar_month),
        st.calendar_year
    );
    ui.set_calendar_month_label(month_title.into());
    ui.set_calendar_selected_date(
        selected_date
            .map(|d| d.format("%d.%m.%Y").to_string())
            .unwrap_or_default()
            .into(),
    );
    ui.set_calendar_days(ModelRc::new(VecModel::from(cells)));
}
