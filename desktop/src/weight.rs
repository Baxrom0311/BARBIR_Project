//! Weighed goods (tarozi): ONE place for the grams math, the kg text parser/formatter and the scale-label
//! barcode parser.
//!
//! Contract (docs/SYNC_PROTOCOL.md, "Weighed products"): a product with `is_weighed` is stored and moved in integer
//! GRAMS; `sale_price`, `cost_price`, `unit_price`, `unit_cost` are so'm per KILOGRAM and
//! `line = round_half_away(price_per_kg * grams / 1000)`.

use crate::db::{format_stock_packs, format_uzs};

/// Canonical unit code: `kg`, `litr` or `metr` for measured goods, anything else (empty, unknown, `dona`) is `dona`.
/// Measured units are stored as integer thousandths (g, ml, mm) and priced per whole unit, exactly like kg.
pub fn normalize_unit(raw: &str) -> &'static str {
    match raw.trim().to_lowercase().as_str() {
        "kg" => "kg",
        "litr" | "l" => "litr",
        "metr" | "m" => "metr",
        _ => "dona",
    }
}

/// Unit of a product from its two stored fields: an explicit measured `unit` wins, an old row with only
/// `is_weighed` is kg, everything else is dona.
pub fn unit_of(is_weighed: bool, unit: &str) -> &'static str {
    match normalize_unit(unit) {
        "dona" if is_weighed => "kg",
        u => u,
    }
}

/// True for kg / litr / metr.
pub fn is_measured_unit(unit: &str) -> bool {
    normalize_unit(unit) != "dona"
}

/// Price suffix of a measured unit (`/kg`, `/litr`, `/metr`), empty for dona.
pub fn price_suffix(unit: &str) -> String {
    match normalize_unit(unit) {
        "dona" => String::new(),
        u => format!("/{u}"),
    }
}

/// Hard upper bound of one weight entry / stock level: 100 tonnes in grams.
pub const MAX_WEIGHT_G: i64 = 100_000_000;

/// `round_half_away_from_zero(price_per_kg * grams / 1000)` computed in i128.
/// `None` when the weight is outside `±MAX_WEIGHT_G` or the result does not fit an i64.
pub fn weighed_amount(price_per_kg: i64, grams: i64) -> Option<i64> {
    if grams.unsigned_abs() > MAX_WEIGHT_G as u64 {
        return None;
    }
    let product = i128::from(price_per_kg) * i128::from(grams);
    let negative = product < 0;
    let q = (product.unsigned_abs() + 500) / 1000;
    let q = i128::try_from(q).ok()?;
    i64::try_from(if negative { -q } else { q }).ok()
}

/// Line amount (price or cost) of `qty_base` base units: grams for weighed goods, otherwise `unit * qty`
/// (saturating, exactly as before). `None` only when a weighed amount is out of range.
pub fn line_amount(is_weighed: bool, unit_amount: i64, qty_base: i64) -> Option<i64> {
    if is_weighed {
        weighed_amount(unit_amount, qty_base)
    } else {
        Some(unit_amount.saturating_mul(qty_base))
    }
}

/// Parses text typed by the cashier / warehouse clerk as kilograms with up to 3 decimals (`1,250`, `0.5`, `12`)
/// into grams. Accepts comma or dot, rejects signs, spaces, more than 3 decimals and anything above
/// `MAX_WEIGHT_G`. Zero is allowed (use [`parse_kg_positive`] where a real weight is required).
pub fn parse_kg(raw: &str) -> Result<i64, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Err("Vazn kiritilmagan".to_string());
    }
    let t = t.replace(',', ".");
    let (int_part, frac_part) = match t.split_once('.') {
        Some((i, f)) => (i, f),
        None => (t.as_str(), ""),
    };
    let digits_ok = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    if !digits_ok(int_part) || !digits_ok(frac_part) || (int_part.is_empty() && frac_part.is_empty()) {
        return Err("Vazn faqat raqam bo'lishi kerak (masalan 1,250)".to_string());
    }
    if frac_part.len() > 3 {
        return Err("Vazn ko'pi bilan 3 xona kasr bo'lishi mumkin (1,250 kg)".to_string());
    }
    let int_val: i64 = if int_part.is_empty() {
        0
    } else {
        int_part.parse().map_err(|_| "Vazn juda katta".to_string())?
    };
    let mut frac = frac_part.to_string();
    while frac.len() < 3 {
        frac.push('0');
    }
    let frac_val: i64 = frac.parse().map_err(|_| "Vazn noto'g'ri".to_string())?;
    let grams = int_val
        .checked_mul(1000)
        .and_then(|g| g.checked_add(frac_val))
        .ok_or_else(|| "Vazn juda katta".to_string())?;
    if grams > MAX_WEIGHT_G {
        return Err("Vazn juda katta".to_string());
    }
    Ok(grams)
}

/// Like [`parse_kg`] but zero is an error.
pub fn parse_kg_positive(raw: &str) -> Result<i64, String> {
    let g = parse_kg(raw)?;
    if g <= 0 {
        return Err("Vazn 0 dan katta bo'lishi kerak".to_string());
    }
    Ok(g)
}

/// Fixed 3 decimals, comma separator, no unit: `1250` -> `1,250`, `-500` -> `-0,500`.
pub fn format_kg_fixed(grams: i64) -> String {
    let neg = grams < 0;
    let abs = grams.unsigned_abs();
    let (kg, rem) = (abs / 1000, abs % 1000);
    let kg_text = format_uzs(i64::try_from(kg).unwrap_or(i64::MAX));
    format!("{}{kg_text},{rem:03}", if neg { "-" } else { "" })
}

/// Shortest exact text: `12500` -> `12,5`, `12000` -> `12`, `250` -> `0,25`.
pub fn format_kg_trim(grams: i64) -> String {
    let fixed = format_kg_fixed(grams);
    let trimmed = fixed.trim_end_matches('0');
    trimmed.trim_end_matches(',').to_string()
}

/// Receipt style quantity: `1,250 kg`.
pub fn format_kg_receipt(grams: i64) -> String {
    format_qty_receipt(grams, "kg")
}

/// Ombor / stock style quantity: `12,5 kg`.
pub fn format_kg_stock(grams: i64) -> String {
    format_qty_stock(grams, "kg")
}

/// Receipt style quantity of any measured unit: `1,250 litr`.
pub fn format_qty_receipt(thousandths: i64, unit: &str) -> String {
    format!("{} {}", format_kg_fixed(thousandths), unit_text(unit))
}

/// Ombor / stock style quantity of any measured unit: `3,2 litr`, `7,5 metr`.
pub fn format_qty_stock(thousandths: i64, unit: &str) -> String {
    format!("{} {}", format_kg_trim(thousandths), unit_text(unit))
}

/// Unit text shown next to a quantity (`kg`, `litr`, `metr`, `dona`).
pub fn unit_text(unit: &str) -> &'static str {
    normalize_unit(unit)
}

/// Stock text of a product: `12,5 kg` for weighed goods, `6 blok + 2 dona` otherwise.
pub fn stock_label(is_weighed: bool, stock_qty: i64, pack_qty: i64) -> String {
    stock_label_unit(unit_of(is_weighed, ""), stock_qty, pack_qty)
}

/// Like [`stock_label`] for a product with an explicit unit code (`kg` / `litr` / `metr` / `dona`).
pub fn stock_label_unit(unit: &str, stock_qty: i64, pack_qty: i64) -> String {
    if is_measured_unit(unit) {
        format_qty_stock(stock_qty, unit)
    } else {
        format_stock_packs(stock_qty, pack_qty)
    }
}

/// Plain edit-field text for a weight (`1,25`), no unit and no thousands grouping.
pub fn kg_edit_text(grams: i64) -> String {
    let abs = grams.unsigned_abs();
    let (kg, rem) = (abs / 1000, abs % 1000);
    let mut s = if rem == 0 { kg.to_string() } else { format!("{kg},{rem:03}").trim_end_matches('0').to_string() };
    if grams < 0 {
        s.insert(0, '-');
    }
    s
}

/// Decoded scale label: EAN-13 `2 PPPPPP WWWWW C` (13 digits: prefix, 6-digit product code, 5-digit grams, check).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScaleLabel {
    pub plu: u64,
    pub grams: i64,
}

/// EAN-13 check digit of the first 12 digits.
fn ean13_check_digit(first12: &[u8]) -> u8 {
    let sum: u32 = first12
        .iter()
        .enumerate()
        .map(|(i, d)| u32::from(*d) * if i % 2 == 0 { 1 } else { 3 })
        .sum();
    ((10 - sum % 10) % 10) as u8
}

/// Parses a scale label: exactly 13 digits, first digit `2`, valid EAN-13 check digit. `PPPPPP` is the product
/// code (zero-padded numeric SKU of a weighed product; a 5-digit code simply has a leading 0), `WWWWW` the weight
/// in grams. Anything else is `None` (an ordinary barcode).
pub fn parse_scale_label(code: &str) -> Option<ScaleLabel> {
    let c = code.trim();
    if c.len() != 13 || !c.bytes().all(|b| b.is_ascii_digit()) || !c.starts_with('2') {
        return None;
    }
    let digits: Vec<u8> = c.bytes().map(|b| b - b'0').collect();
    if ean13_check_digit(&digits[..12]) != digits[12] {
        return None;
    }
    let plu: u64 = c.get(1..7)?.parse().ok()?;
    let grams: i64 = c.get(7..12)?.parse().ok()?;
    Some(ScaleLabel { plu, grams })
}

/// Builds a valid scale label (used by tests and handy for label printing).
#[allow(dead_code)]
pub fn build_scale_label(plu: u64, grams: i64) -> Option<String> {
    if plu > 999_999 || !(0..=99_999).contains(&grams) {
        return None;
    }
    let body = format!("2{plu:06}{grams:05}");
    let digits: Vec<u8> = body.bytes().map(|b| b - b'0').collect();
    Some(format!("{body}{}", ean13_check_digit(&digits)))
}


/// Two keys closer than this are a scanner, not a hand.
pub const SCANNER_KEY_GAP_MS: u128 = 35;
/// Enter commits the weight dialog only when the last key is at least this old.
pub const ENTER_AFTER_KEY_MS: u128 = 80;

/// What the weight dialog should do with a key press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyVerdict {
    /// Normal key: apply it.
    Apply,
    /// Part of a scanner burst: drop it.
    Ignore,
    /// The burst was just recognised: restore the input to this (the text from before the burst began).
    Revert(String),
}

/// Keeps a barcode scanner's keystrokes (they arrive as fast keyboard input) out of the weight dialog.
#[derive(Debug, Clone, Default)]
pub struct KeyGuard {
    last: Option<std::time::Instant>,
    pre_burst: String,
    in_burst: bool,
}

impl KeyGuard {
    /// Dialog just opened: a trailing Enter of the scan that opened it must not commit an empty/bogus weight.
    pub fn open(&mut self, now: std::time::Instant) {
        self.last = Some(now);
        self.pre_burst.clear();
        self.in_burst = false;
    }

    pub fn on_key(&mut self, now: std::time::Instant, current_input: &str) -> KeyVerdict {
        let fast = self
            .last
            .is_some_and(|l| now.saturating_duration_since(l).as_millis() < SCANNER_KEY_GAP_MS);
        self.last = Some(now);
        if fast {
            if self.in_burst {
                return KeyVerdict::Ignore;
            }
            self.in_burst = true;
            return KeyVerdict::Revert(self.pre_burst.clone());
        }
        self.in_burst = false;
        self.pre_burst = current_input.to_string();
        KeyVerdict::Apply
    }

    /// Enter / OK may commit only when no key arrived in the last 80 ms (a scanner ends its burst with Enter).
    pub fn confirm_allowed(&self, now: std::time::Instant) -> bool {
        self.last.map_or(true, |l| now.saturating_duration_since(l).as_millis() >= ENTER_AFTER_KEY_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amount_rounding_table() {
        // (price per kg, grams, expected)
        let table = [
            (12_000, 1_250, 15_000),
            (9_999, 333, 3_330), // 3329.667 -> 3330
            (9_999, 1, 10),      // 9.999 -> 10
            (500, 1, 1),         // 0.5 -> rounds away from zero
            (499, 1, 0),         // 0.499 -> 0
            (1_500, 1_000, 1_500),
            (7, 1_500, 11),      // 10.5 -> 11
            (12_000, 0, 0),
            (-500, 1, -1),       // symmetric
            (12_000, -1_250, -15_000),
        ];
        for (price, g, want) in table {
            assert_eq!(weighed_amount(price, g), Some(want), "{price} x {g} g");
        }
    }

    #[test]
    fn huge_values_are_rejected() {
        assert_eq!(weighed_amount(i64::MAX, 1_250), None);
        assert_eq!(weighed_amount(1, MAX_WEIGHT_G + 1), None);
        assert_eq!(weighed_amount(1, i64::MIN), None);
        assert_eq!(weighed_amount(i64::MAX, MAX_WEIGHT_G), None);
        assert_eq!(weighed_amount(1_000, MAX_WEIGHT_G), Some(100_000_000));
    }

    #[test]
    fn line_amount_keeps_non_weighed_math() {
        assert_eq!(line_amount(false, 3_000, 5), Some(15_000));
        assert_eq!(line_amount(false, i64::MAX, 2), Some(i64::MAX)); // saturating as before
        assert_eq!(line_amount(true, 3_000, 500), Some(1_500));
    }

    #[test]
    fn kg_parser() {
        assert_eq!(parse_kg("1,250"), Ok(1_250));
        assert_eq!(parse_kg("1.250"), Ok(1_250));
        assert_eq!(parse_kg(" 0,5 "), Ok(500));
        assert_eq!(parse_kg("12"), Ok(12_000));
        assert_eq!(parse_kg("0,001"), Ok(1));
        assert_eq!(parse_kg(".5"), Ok(500));
        assert_eq!(parse_kg("2."), Ok(2_000));
        assert_eq!(parse_kg("0"), Ok(0));
        assert_eq!(parse_kg("100000"), Ok(MAX_WEIGHT_G));
        for bad in ["", "  ", ".", ",", "1,2345", "-1", "-0,5", "+1", "abc", "1,2,3", "1 250", "1e3", "100000,001", "99999999999999999999"] {
            assert!(parse_kg(bad).is_err(), "must reject {bad:?}");
        }
        assert!(parse_kg_positive("0").is_err());
        assert!(parse_kg_positive("0,000").is_err());
        assert_eq!(parse_kg_positive("0,001"), Ok(1));
    }

    #[test]
    fn kg_formatting() {
        assert_eq!(format_kg_receipt(1_250), "1,250 kg");
        assert_eq!(format_kg_receipt(5), "0,005 kg");
        assert_eq!(format_kg_receipt(1_234_567), "1 234,567 kg");
        assert_eq!(format_kg_stock(12_500), "12,5 kg");
        assert_eq!(format_kg_stock(12_000), "12 kg");
        assert_eq!(format_kg_stock(250), "0,25 kg");
        assert_eq!(format_kg_stock(0), "0 kg");
        assert_eq!(kg_edit_text(1_250), "1,25");
        assert_eq!(kg_edit_text(2_000), "2");
        assert_eq!(parse_kg(&kg_edit_text(1_005)), Ok(1_005));
    }

    #[test]
    fn unit_helpers() {
        assert_eq!(normalize_unit("Litr"), "litr");
        assert_eq!(normalize_unit(" METR "), "metr");
        assert_eq!(normalize_unit("kg"), "kg");
        assert_eq!(normalize_unit(""), "dona");
        assert_eq!(normalize_unit("xyz"), "dona");
        assert_eq!(unit_of(true, ""), "kg");
        assert_eq!(unit_of(true, "dona"), "kg");
        assert_eq!(unit_of(true, "litr"), "litr");
        assert_eq!(unit_of(false, ""), "dona");
        assert_eq!(unit_of(false, "dona"), "dona");
        assert!(is_measured_unit("metr") && !is_measured_unit("dona"));
        assert_eq!(price_suffix("litr"), "/litr");
        assert_eq!(price_suffix("kg"), "/kg");
        assert_eq!(price_suffix("dona"), "");
    }

    #[test]
    fn unit_formatting() {
        assert_eq!(format_qty_receipt(1_250, "litr"), "1,250 litr");
        assert_eq!(format_qty_receipt(5, "metr"), "0,005 metr");
        assert_eq!(format_qty_stock(3_200, "litr"), "3,2 litr");
        assert_eq!(format_qty_stock(7_500, "metr"), "7,5 metr");
        assert_eq!(format_qty_stock(12_000, "kg"), "12 kg");
        assert_eq!(stock_label_unit("litr", 3_200, 1), "3,2 litr");
        assert_eq!(stock_label_unit("dona", 8, 6), format_stock_packs(8, 6));
        assert_eq!(stock_label(true, 12_500, 1), "12,5 kg");
        // the amount math is the same for every measured unit: 8 000 so'm per litr x 1,250 litr
        assert_eq!(weighed_amount(8_000, 1_250), Some(10_000));
    }

    #[test]
    fn scale_label_parser() {
        let code = build_scale_label(12, 1_250).expect("label");
        assert_eq!(code.len(), 13);
        assert_eq!(parse_scale_label(&code), Some(ScaleLabel { plu: 12, grams: 1_250 }));
        // independent EAN-13 vector: 4006381333931
        assert_eq!(ean13_check_digit(&[4, 0, 0, 6, 3, 8, 1, 3, 3, 3, 9, 3]), 1);
        let wrong_check = {
            let mut c = code.clone();
            let last = c.pop().and_then(|d| d.to_digit(10)).unwrap_or(0);
            c.push(char::from_digit((last + 1) % 10, 10).unwrap_or('0'));
            c
        };
        assert_eq!(parse_scale_label(&wrong_check), None);
        // not starting with 2, wrong length, letters
        assert_eq!(parse_scale_label("4780012345678"), None);
        assert_eq!(parse_scale_label("20000120125"), None);
        assert_eq!(parse_scale_label("20000012012503"), None);
        assert_eq!(parse_scale_label("200001201250A"), None);
        // zero weight still parses (the caller decides)
        let zero = build_scale_label(7, 0).expect("label");
        assert_eq!(parse_scale_label(&zero), Some(ScaleLabel { plu: 7, grams: 0 }));
        assert_eq!(build_scale_label(1_000_000, 1), None);
        assert_eq!(build_scale_label(12, 1_250).as_deref().map(|c| &c[..12]), Some("200001201250"));
        assert_eq!(build_scale_label(1, 100_000), None);
    }
}
