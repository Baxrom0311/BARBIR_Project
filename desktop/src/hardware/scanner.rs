use tracing::warn;

/// Parsed result from either a 1D barcode scanner or a 2D GS1 DataMatrix (Asl Belgisi) scanner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedScan {
    /// Extracted EAN-13 / GTIN barcode to look up in `products`.
    pub barcode: String,
    /// Present when the input is a GS1 DataMatrix (Asl Belgisi) marking code.
    pub marking_code: Option<String>,
    /// Raw unmodified string received from scanner.
    pub raw: String,
}

/// Parses raw HID or USB-COM scanner input.
///
/// Supports:
/// - Standard 1D barcodes (EAN-13, EAN-8, Code128, internal codes)
/// - GS1 DataMatrix (Asl Belgisi) strings starting with `01<14-digit GTIN>21<serial>\x1d93<crypto>...`
///   where `\x1d` (ASCII GS 29) separates variable-length Application Identifiers.
pub fn parse_scanner_input(raw: &str) -> ParsedScan {
    let cleaned = raw.trim_matches(|c| c == '\r' || c == '\n' || c == ' ');

    // Detect GS1 DataMatrix: starts with "01" followed by 14 digits and "21"
    let has_gs_sep = cleaned.contains('\x1d');
    let looks_like_gs1 = cleaned.len() >= 20
        && cleaned.starts_with("01")
        && cleaned.get(2..16).map(|g| g.chars().all(|c| c.is_ascii_digit())).unwrap_or(false)
        && cleaned.get(16..18) == Some("21");

    if has_gs_sep || looks_like_gs1 {
        // Strip leading FNC1 / GS prefix if scanner prepended one
        let body = cleaned.trim_start_matches('\x1d');
        if body.len() >= 16 && body.starts_with("01") {
            if let Some(gtin14) = body.get(2..16) {
                // Convert 14-digit GTIN to EAN-13 when leading zero is present
                let ean = if gtin14.starts_with('0') {
                    gtin14[1..].to_string()
                } else {
                    gtin14.to_string()
                };
                // Normalize marking code (keep AI 01 + 21 up to first GS or full code)
                let marking = body.replace('\x1d', "<GS>");
                return ParsedScan {
                    barcode: ean,
                    marking_code: Some(marking),
                    raw: cleaned.to_string(),
                };
            }
        }
    }

    ParsedScan {
        barcode: cleaned.to_string(),
        marking_code: None,
        raw: cleaned.to_string(),
    }
}

/// Checks if any USB-COM serial scanner ports are currently visible on the machine.
/// Never panics if serial enumeration fails.
pub fn list_serial_scanner_ports() -> Vec<String> {
    match serialport::available_ports() {
        Ok(ports) => ports.into_iter().map(|p| p.port_name).collect(),
        Err(err) => {
            warn!(error = %err, "USB-COM portlarni o'qib bo'lmadi");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_ean13() {
        let p = parse_scanner_input("4780012345678\r\n");
        assert_eq!(p.barcode, "4780012345678");
        assert_eq!(p.marking_code, None);
    }

    #[test]
    fn test_parse_gs1_datamatrix() {
        let raw = "0104780012345678215ABCdef123\x1d93ABCD";
        let p = parse_scanner_input(raw);
        assert_eq!(p.barcode, "4780012345678");
        assert!(p.marking_code.is_some());
        assert_eq!(
            p.marking_code.as_deref(),
            Some("0104780012345678215ABCdef123<GS>93ABCD")
        );
    }
}
