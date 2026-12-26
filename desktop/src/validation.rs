use crate::db::{DbError, DbResult};

/// Official Uzbekistan 2-digit mobile operator & regional landline area codes
/// according to the ITU-T E.164 (+998) national numbering plan.
const VALID_UZ_PREFIXES: &[&str] = &[
    // Mobile operators (Beeline, Ucell, Uzmobile, Mobiuz, Humans, Perfectum, OQ)
    "20", "33", "50", "55", "70", "77", "88", "90", "91", "93", "94", "95", "97", "98", "99",
    // Regional landline & IP telephony area codes (Tashkent + all 12 regions + Karakalpakstan)
    "61", "62", "65", "66", "67", "69", "71", "72", "73", "74", "75", "76", "78", "79",
];

pub const MAX_UZS_AMOUNT: i64 = 10_000_000_000_000; // 10 trillion so'm
pub const MAX_QTY_AMOUNT: i64 = 1_000_000;

/// Extracts up to 9 local Uzbekistan phone digits from stored `+998 90 123 45 67` -> `"901234567"`.
pub fn extract_uz_local_digits(raw: &str) -> String {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    let local = if digits.len() >= 12 && digits.starts_with("998") {
        &digits[3..]
    } else {
        digits.as_str()
    };
    local.chars().take(9).collect()
}

fn format_local_9_spaced(local: &str) -> String {
    let mut out = String::with_capacity(12);
    for (i, ch) in local.chars().enumerate() {
        if i == 2 || i == 5 || i == 7 {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

/// Strictly validates an Uzbekistan phone number (`+998 XX XXX XX XX`).
///
/// - Rejects letters or invalid symbols (only digits, spaces, `+`, `-`, `(`, `)` allowed).
/// - NEVER silently truncates: must be **exact 9 local digits** (or **12 digits starting with `998`**).
/// - Validates against Uzbekistan's official operator / regional prefix list.
/// - Rejects dummy `0000000` subscriber numbers (e.g., `+998 90 000 00 00`).
/// - Returns canonical `"+998 XX XXX XX XX"`, or `""` when `required == false` and input is empty.
pub fn validate_uz_phone(raw: &str, required: bool) -> DbResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "+998" || trimmed == "998" {
        return if required {
            Err(DbError::Validation(
                "Telefon raqamini kiriting! Namuna: +998 90 123 45 67".into(),
            ))
        } else {
            Ok(String::new())
        };
    }

    if !trimmed
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '+' | '-' | '(' | ')'))
    {
        return Err(DbError::Validation(
            "Telefon raqamida harf yoki noto'g'ri belgi bo'lishi mumkin emas! Namuna: 90 123 45 67"
                .into(),
        ));
    }

    // Plus sign is only allowed at the very start
    if trimmed.chars().skip(1).any(|c| c == '+') {
        return Err(DbError::Validation(
            "Telefon raqami formati noto'g'ri! Namuna: +998 90 123 45 67".into(),
        ));
    }

    let digits: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
    let local: &str = if digits.len() == 12 && digits.starts_with("998") {
        &digits[3..]
    } else if digits.len() == 9 && !trimmed.starts_with('+') {
        &digits[..]
    } else if digits.len() < 9 || (trimmed.starts_with("+998") && digits.len() < 12) {
        let entered = if digits.starts_with("998") {
            digits.len().saturating_sub(3)
        } else {
            digits.len()
        };
        return Err(DbError::Validation(format!(
            "Telefon raqami to'liq emas ({entered}/9 ta raqam)! 9 ta raqam kiriting: 90 123 45 67"
        )));
    } else {
        return Err(DbError::Validation(
            "Telefon raqamida ortiqcha raqam kiritilgan! Aynan 9 ta raqam bo'lishi kerak: 90 123 45 67"
                .into(),
        ));
    };

    let prefix = &local[0..2];
    if !VALID_UZ_PREFIXES.contains(&prefix) {
        return Err(DbError::Validation(format!(
            "O'zbekiston operator kodi noto'g'ri ('{prefix}')! To'g'ri kodlar: 90, 91, 93, 94, 95, 97, 98, 99, 88, 77, 50, 33, 20, 71..."
        )));
    }

    if &local[2..] == "0000000" {
        return Err(DbError::Validation(
            "Haqiqiy telefon raqamini kiriting (000 00 00 mumkin emas)!".into(),
        ));
    }

    Ok(format!("+998 {}", format_local_9_spaced(local)))
}

/// Strictly validates a human/business/store name (min/max chars, rejects pure digits).
pub fn validate_entity_name(
    raw: &str,
    field_label: &str,
    min_chars: usize,
    max_chars: usize,
) -> DbResult<String> {
    let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let count = collapsed.chars().count();
    if count < min_chars {
        return Err(DbError::Validation(format!(
            "{field_label} kamida {min_chars} ta belgidan iborat bo'lishi kerak"
        )));
    }
    if count > max_chars {
        return Err(DbError::Validation(format!(
            "{field_label} juda uzun (maksimal {max_chars} ta belgi)"
        )));
    }
    if !collapsed.chars().any(|c| c.is_alphabetic()) {
        return Err(DbError::Validation(format!(
            "{field_label} kamida bitta harfdan iborat bo'lishi kerak (faqat raqam mumkin emas)"
        )));
    }
    Ok(collapsed)
}

/// Strictly parses a non-negative money amount (UZS). Rejects letters, negatives, decimals, and overflow.
pub fn parse_strict_uzs(raw: &str, field_label: &str, allow_empty_as_zero: bool) -> DbResult<i64> {
    parse_strict_non_negative_int(raw, field_label, allow_empty_as_zero, MAX_UZS_AMOUNT)
}

/// Strictly parses a non-negative integer quantity (`dona` / `blok`). Rejects letters, negatives, decimals, and overflow.
pub fn parse_strict_qty(raw: &str, field_label: &str, allow_empty_as_zero: bool) -> DbResult<i64> {
    parse_strict_non_negative_int(raw, field_label, allow_empty_as_zero, MAX_QTY_AMOUNT)
}

fn parse_strict_non_negative_int(
    raw: &str,
    field_label: &str,
    allow_empty_as_zero: bool,
    max_val: i64,
) -> DbResult<i64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return if allow_empty_as_zero {
            Ok(0)
        } else {
            Err(DbError::Validation(format!("{field_label} ni kiriting")))
        };
    }
    if trimmed.starts_with('-') {
        return Err(DbError::Validation(format!(
            "{field_label} manfiy bo'lishi mumkin emas!"
        )));
    }
    if !trimmed.chars().all(|c| c.is_ascii_digit() || c == ' ' || c == '_') {
        return Err(DbError::Validation(format!(
            "{field_label} faqat musbat butun son bo'lishi kerak!"
        )));
    }
    let digits: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return if allow_empty_as_zero {
            Ok(0)
        } else {
            Err(DbError::Validation(format!("{field_label} ni kiriting")))
        };
    }
    let val = digits.parse::<i64>().map_err(|_| {
        DbError::Validation(format!(
            "{field_label} juda katta qiymat — tekshirib qayta kiriting!"
        ))
    })?;
    if val > max_val {
        return Err(DbError::Validation(format!(
            "{field_label} ruxsat etilgan chegaradan katta!"
        )));
    }
    Ok(val)
}

/// Strictly validates a product or pack barcode (3..=64 safe ASCII chars, no whitespace/control chars).
pub fn validate_barcode(raw: &str, field_label: &str) -> DbResult<String> {
    let trimmed = raw.trim();
    let len = trimmed.chars().count();
    if len < 3 {
        return Err(DbError::Validation(format!(
            "{field_label} kamida 3 ta belgidan iborat bo'lishi kerak"
        )));
    }
    if len > 64 {
        return Err(DbError::Validation(format!(
            "{field_label} juda uzun (maksimal 64 ta belgi)"
        )));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(DbError::Validation(format!(
            "{field_label} faqat raqam, harf va '-', '_' belgilaridan iborat bo'lishi kerak"
        )));
    }
    Ok(trimmed.to_string())
}

/// Strictly validates a 4-digit numeric security PIN (no letters, no truncation).
pub fn validate_pin(raw: &str) -> DbResult<String> {
    let trimmed = raw.trim();
    if trimmed.len() != 4 || !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return Err(DbError::Validation(
            "PIN-kod aynan 4 ta raqamdan iborat bo'lishi kerak (masalan: 1234)!".into(),
        ));
    }
    Ok(trimmed.to_string())
}

/// Strictly validates an optional HTTP/HTTPS sync URL.
pub fn validate_optional_url(raw: &str) -> DbResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(DbError::Validation(
            "Server manzilida (URL) bo'sh joy bo'lishi mumkin emas!".into(),
        ));
    }
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .ok_or_else(|| {
            DbError::Validation(
                "Server manzili 'http://' yoki 'https://' bilan boshlanishi kerak!".into(),
            )
        })?;
    if rest.is_empty() || rest.starts_with('/') {
        return Err(DbError::Validation(
            "Server manzili to'liq emas (masalan: https://pos.baribiz.uz)!".into(),
        ));
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_uz_phone_validation_strict() {
        // Valid mobile & regional formats
        assert_eq!(validate_uz_phone("901234567", true).unwrap(), "+998 90 123 45 67");
        assert_eq!(validate_uz_phone("90 123 45 67", true).unwrap(), "+998 90 123 45 67");
        assert_eq!(validate_uz_phone("+998 91 222 33 44", true).unwrap(), "+998 91 222 33 44");
        assert_eq!(validate_uz_phone("+998(71)200-10-10", true).unwrap(), "+998 71 200 10 10");
        assert_eq!(validate_uz_phone("998331112233", true).unwrap(), "+998 33 111 22 33");
        assert_eq!(validate_uz_phone("20 555 66 77", true).unwrap(), "+998 20 555 66 77");
        assert_eq!(validate_uz_phone("", false).unwrap(), "");
        assert_eq!(validate_uz_phone("+998 ", false).unwrap(), "");

        // Rejects empty when required
        assert!(validate_uz_phone("", true).is_err());
        assert!(validate_uz_phone("+998", true).is_err());

        // Rejects too short (NEVER silently accepts!)
        assert!(validate_uz_phone("90123", true).is_err());
        assert!(validate_uz_phone("90123", false).is_err());
        assert!(validate_uz_phone("1", false).is_err());

        // Rejects too long (NEVER silently truncates!)
        assert!(validate_uz_phone("9012345678", true).is_err());
        assert!(validate_uz_phone("+998 90 123 45 67 89", false).is_err());

        // Rejects letters / garbage
        assert!(validate_uz_phone("90abc4567", true).is_err());
        assert!(validate_uz_phone("salom", false).is_err());

        // Rejects invalid Uzbekistan operator / regional prefix
        assert!(validate_uz_phone("00 123 45 67", true).is_err());
        assert!(validate_uz_phone("12 123 45 67", true).is_err());
        assert!(validate_uz_phone("44 123 45 67", false).is_err());

        // Rejects dummy 000 00 00
        assert!(validate_uz_phone("90 000 00 00", true).is_err());
    }

    #[test]
    fn test_names_numbers_barcodes_pins_and_urls() {
        assert_eq!(validate_entity_name("  Coca-Cola   Uz ", "Nom", 2, 80).unwrap(), "Coca-Cola Uz");
        assert!(validate_entity_name("A", "Nom", 2, 80).is_err());
        assert!(validate_entity_name("123456", "Nom", 2, 80).is_err());

        assert_eq!(parse_strict_uzs("150 000", "Summa", false).unwrap(), 150_000);
        assert_eq!(parse_strict_uzs("", "Summa", true).unwrap(), 0);
        assert!(parse_strict_uzs("", "Summa", false).is_err());
        assert!(parse_strict_uzs("-5000", "Summa", false).is_err());
        assert!(parse_strict_uzs("12abc", "Summa", false).is_err());
        assert!(parse_strict_uzs("12.5", "Summa", false).is_err());
        assert!(parse_strict_uzs("99999999999999999999999", "Summa", false).is_err());

        assert_eq!(validate_barcode("4780012345678", "Shtrix-kod").unwrap(), "4780012345678");
        assert!(validate_barcode("12", "Shtrix-kod").is_err());
        assert!(validate_barcode("478 001", "Shtrix-kod").is_err());

        assert_eq!(validate_pin("1234").unwrap(), "1234");
        assert!(validate_pin("12a4").is_err());
        assert!(validate_pin("123").is_err());
        assert!(validate_pin("12345").is_err());

        assert_eq!(validate_optional_url("").unwrap(), "");
        assert_eq!(validate_optional_url("https://pos.baribiz.uz").unwrap(), "https://pos.baribiz.uz");
        assert!(validate_optional_url("ftp://bad").is_err());
        assert!(validate_optional_url("https://").is_err());
    }
}
