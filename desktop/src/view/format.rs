//! Extracted from main.rs (pure move, no behaviour change).
#![allow(unused_imports)]
use crate::*;

pub(crate) fn parse_i64_digits(raw: &str) -> i64 {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    digits.parse::<i64>().unwrap_or(0)
}

pub(crate) fn format_compact_uzs(val: i64) -> String {
    let abs = val.unsigned_abs();
    let sign = if val < 0 { "-" } else { "" };
    if abs >= 1_000_000 {
        format!("{sign}{:.1}M so'm", abs as f64 / 1_000_000.0)
    } else if abs >= 1_000 {
        format!("{sign}{} so'm", format_uzs(abs as i64))
    } else {
        format!("{val} so'm")
    }
}

pub(crate) fn format_supplier_balance(debt_uzs: i64) -> (String, &'static str, i32) {
    if debt_uzs > 0 {
        (format!("{} so'm", format_uzs(debt_uzs)), "Qarzimiz", 1)
    } else if debt_uzs < 0 {
        (format!("+{} so'm", format_uzs(-debt_uzs)), "Avans / Boshqa pul", 2)
    } else {
        ("0 so'm".to_string(), "Hisob nol", 0)
    }
}

pub(crate) fn format_balance_after_short(bal: i64) -> String {
    if bal > 0 {
        format!("Qoldiq qarz: {} so'm", format_uzs(bal))
    } else if bal < 0 {
        format!("Qoldiq avans: +{} so'm", format_uzs(-bal))
    } else {
        "Qoldiq: 0 so'm".to_string()
    }
}

pub(crate) fn format_supplier_deadline(deadline_iso: &str) -> (String, String, i32) {
    let trimmed = deadline_iso.trim();
    if trimmed.is_empty() {
        return ("Belgilanmagan".to_string(), String::new(), 0);
    }
    let Ok(dl) = chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") else {
        return (trimmed.to_string(), trimmed.to_string(), 1);
    };
    let dmy = dl.format("%d.%m.%Y").to_string();
    let tz = db::tashkent_offset();
    let today = chrono::Utc::now().with_timezone(&tz).date_naive();
    let days = (dl - today).num_days();
    if days < 0 {
        (format!("{dmy} (Muddati o'tgan: {} kun!)", -days), dmy, 3)
    } else if days == 0 {
        (format!("{dmy} (BUGUN!)"), dmy, 2)
    } else if days <= 3 {
        (format!("{dmy} ({days} kun qoldi!)"), dmy, 2)
    } else {
        (format!("{dmy} ({days} kun qoldi)"), dmy, 1)
    }
}

pub(crate) fn supplier_tx_type_meta(kind: &str) -> (&'static str, i32) {
    match kind {
        "payment" => ("To'lov", 0),
        "debt" => ("Qarz", 1),
        "intake" => ("Kirim qarzi", 1),
        "advance" => ("Avans / Pul", 2),
        _ => ("O'tkazma", 0),
    }
}
