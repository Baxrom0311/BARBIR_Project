//! The scannable receipt id printed on every sale receipt (a small QR code), and the parser that turns a scan of it
//! back into the sale id so the refund dialog can open that receipt at once.
//!
//! Payload: `BBCHK` + the sale's UUID as 32 upper-case hex digits (no dashes), e.g. `BBCHK0192F3A4...`.
//! Letters and digits only: a keyboard-wedge (HID) scanner types it the same on every keyboard layout setting that
//! keeps Latin letters, and it fits QR alphanumeric mode (version 2, 25x25 modules).

/// Prefix of a receipt code. A product barcode never starts with letters like this, so the kassa search can tell
/// the two apart.
pub const RECEIPT_CODE_PREFIX: &str = "BBCHK";

/// The text encoded in the receipt QR for `sale_id`, or `None` when the id is not a UUID (nothing is printed then).
pub fn receipt_scan_code(sale_id: &str) -> Option<String> {
    let id = uuid::Uuid::parse_str(sale_id.trim()).ok()?;
    let hex = id.simple().to_string().to_ascii_uppercase();
    Some(format!("{RECEIPT_CODE_PREFIX}{hex}"))
}

/// Reads a scanned receipt code back into the sale id (lower-case, with dashes, the way sale ids are stored).
/// Case does not matter (Caps Lock inverts scanner letters), surrounding spaces / CR / LF / GS are ignored, and the
/// UUID may come with or without dashes. Anything else (a product barcode, a typed name) gives `None`.
pub fn parse_receipt_scan(raw: &str) -> Option<String> {
    let cleaned: String = raw.chars().filter(|c| !c.is_control() && !c.is_whitespace()).collect();
    let prefix_len = RECEIPT_CODE_PREFIX.len();
    let head = cleaned.get(..prefix_len)?;
    if !head.eq_ignore_ascii_case(RECEIPT_CODE_PREFIX) {
        return None;
    }
    let rest = cleaned.get(prefix_len..)?;
    // some scanners or settings add a separator after the prefix
    let rest = rest.trim_start_matches([':', '-', '_']);
    let compact_len = rest.chars().filter(|c| *c != '-').count();
    if compact_len != 32 || !rest.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return None;
    }
    let id = uuid::Uuid::parse_str(rest).ok()?;
    Some(id.hyphenated().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0192f3a4-5b6c-7d8e-9f01-23456789abcd";

    #[test]
    fn a_sale_id_round_trips_through_its_receipt_code() {
        let code = receipt_scan_code(ID).unwrap_or_default();
        assert_eq!(code, "BBCHK0192F3A45B6C7D8E9F0123456789ABCD");
        assert!(code.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()), "alphanumeric only");
        assert_eq!(parse_receipt_scan(&code).as_deref(), Some(ID));
    }

    #[test]
    fn scanner_noise_case_and_dashes_are_tolerated() {
        assert_eq!(parse_receipt_scan("bbchk0192f3a45b6c7d8e9f0123456789abcd\r\n").as_deref(), Some(ID));
        assert_eq!(parse_receipt_scan(" BBCHK0192F3A45B6C7D8E9F0123456789ABCD ").as_deref(), Some(ID));
        assert_eq!(parse_receipt_scan("\u{1d}BBCHK0192F3A45B6C7D8E9F0123456789ABCD").as_deref(), Some(ID));
        assert_eq!(parse_receipt_scan(&format!("BBCHK{}", ID.to_uppercase())).as_deref(), Some(ID));
        assert_eq!(parse_receipt_scan(&format!("BBCHK:{ID}")).as_deref(), Some(ID));
    }

    #[test]
    fn product_barcodes_names_and_broken_codes_are_not_receipts() {
        for raw in [
            "",
            "4780000000011",
            "Coca-Cola",
            "BBCHK",
            "BBCHK0192F3A45B6C7D8E9F0123456789ABC",   // 31 hex digits
            "BBCHK0192F3A45B6C7D8E9F0123456789ABCDE", // 33 hex digits
            "BBCHK0192F3A45B6C7D8E9F0123456789ABCZ",  // not hex
            "XXCHK0192F3A45B6C7D8E9F0123456789ABCD",
            ID, // a bare UUID without the prefix is not taken as a receipt
            "BBЧК0192F3A45B6C7D8E9F0123456789ABCD",
        ] {
            assert_eq!(parse_receipt_scan(raw), None, "{raw:?}");
        }
    }

    #[test]
    fn non_uuid_ids_print_no_code() {
        assert_eq!(receipt_scan_code("s"), None);
        assert_eq!(receipt_scan_code(""), None);
    }
}
