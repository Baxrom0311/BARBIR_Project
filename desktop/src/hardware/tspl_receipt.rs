//! Receipts for TSPL label printers (for example the Xprinter XP-Q371U): the receipt builders speak ESC/POS, this module
//! turns that byte stream into one TSPL job (text lines on a continuous 80 mm page). Used only for shops that set
//! `printer_language` = `tspl`; everyone else keeps sending ESC/POS untouched.

const DOTS_PER_MM: i64 = 8; // 203 dpi
const PAGE_WIDTH_MM: i64 = 80;
// Measured on the shop's XP-Q371U with a ruler print: the strip starts at the left edge (x = 0) and the last full
// character is at about x = 516. So the text block is 504 dots wide (42 characters) starting 6 dots from the left.
const MARGIN_DOTS: i64 = 6;
const USABLE_DOTS: i64 = 504;
const CHAR_W: i64 = 12; // TSPL font "2": 12 x 20 dots
const LINE_H: i64 = 24;
const MAX_MUL: i64 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
    text: String,
    align: u8,
    bold: bool,
    wmul: i64,
    hmul: i64,
    /// A QR code (its data) printed in place of text on this line.
    qr: Option<String>,
}

/// Byte-mode capacity of QR versions 1..=25 at error correction M (the printer picks the version itself; byte mode is
/// the largest a payload can need, so the space reserved for the symbol is never too small).
const QR_BYTE_CAPACITY_M: [usize; 25] = [
    14, 26, 42, 62, 84, 106, 122, 152, 180, 213, 251, 287, 331, 362, 412, 450, 504, 560, 624, 666, 711, 779, 857, 911, 997,
];

/// Modules per side of the smallest QR symbol that holds `len` bytes, `None` when it is too long for a receipt.
fn qr_modules(len: usize) -> Option<i64> {
    let version = QR_BYTE_CAPACITY_M.iter().position(|cap| *cap >= len)? + 1;
    Some(17 + 4 * version as i64)
}

/// The data stored by an ESC/POS `GS ( k` "store QR data" block (`cn` = 0x31, `fn` = 0x50) starting at `i`.
fn qr_store_data(data: &[u8], i: usize) -> Option<String> {
    if data.get(i + 2) != Some(&b'k') || data.get(i + 5) != Some(&0x31) || data.get(i + 6) != Some(&0x50) {
        return None;
    }
    let len = *data.get(i + 3)? as usize + *data.get(i + 4)? as usize * 256;
    let payload = data.get(i + 8..i + 5 + len)?;
    let text: String = payload
        .iter()
        .filter(|b| (0x20..=0x7E).contains(*b) && **b != b'"' && **b != b'\\')
        .map(|b| *b as char)
        .collect();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// True when the bytes already are a TSPL job (tags): they are sent as they are.
pub fn is_tspl(data: &[u8]) -> bool {
    data.starts_with(b"SIZE ") || data.starts_with(b"CLS") || data.starts_with(b"~!")
}

fn clean(text: &[u8]) -> String {
    text.iter()
        .map(|&b| match b {
            b'"' => '\'',
            0x20..=0x7E => b as char,
            _ => '?',
        })
        .collect()
}

/// Reads the ESC/POS subset the app produces (align, bold, size, feed, cut, drawer, QR) into text lines.
fn parse_escpos(data: &[u8]) -> (Vec<Line>, bool) {
    let mut lines: Vec<Line> = Vec::new();
    let mut buf: Vec<u8> = Vec::new();
    let (mut align, mut bold, mut wmul, mut hmul) = (0u8, false, 1i64, 1i64);
    let mut cut = false;
    let mut i = 0usize;
    let flush = |buf: &mut Vec<u8>, lines: &mut Vec<Line>, align: u8, bold: bool, wmul: i64, hmul: i64| {
        lines.push(Line { text: clean(buf), align, bold, wmul, hmul, qr: None });
        buf.clear();
    };
    while i < data.len() {
        let b = data[i];
        match b {
            0x0A => {
                flush(&mut buf, &mut lines, align, bold, wmul, hmul);
                i += 1;
            }
            0x0D => i += 1,
            0x1B => {
                let cmd = data.get(i + 1).copied().unwrap_or(0);
                match cmd {
                    b'@' => {
                        align = 0;
                        bold = false;
                        wmul = 1;
                        hmul = 1;
                        i += 2;
                    }
                    b'a' => {
                        align = data.get(i + 2).copied().unwrap_or(0) & 3;
                        i += 3;
                    }
                    b'E' => {
                        bold = data.get(i + 2).copied().unwrap_or(0) & 1 == 1;
                        i += 3;
                    }
                    b'd' => {
                        let n = data.get(i + 2).copied().unwrap_or(0) as usize;
                        if !buf.is_empty() {
                            flush(&mut buf, &mut lines, align, bold, wmul, hmul);
                        }
                        for _ in 0..n.min(10) {
                            lines.push(Line { text: String::new(), align, bold, wmul: 1, hmul: 1, qr: None });
                        }
                        i += 3;
                    }
                    b'p' => i += 5,                       // drawer pulse: ESC p m t1 t2
                    b't' | b'2' | b'3' | b'M' | b'-' | b'{' => i += 3, // one parameter
                    _ => i += 2,
                }
            }
            0x1D => {
                let cmd = data.get(i + 1).copied().unwrap_or(0);
                match cmd {
                    b'!' => {
                        let n = data.get(i + 2).copied().unwrap_or(0);
                        wmul = (((n >> 4) & 0x0F) as i64 + 1).min(MAX_MUL);
                        hmul = ((n & 0x0F) as i64 + 1).min(MAX_MUL);
                        i += 3;
                    }
                    b'V' => {
                        cut = true;
                        let m = data.get(i + 2).copied().unwrap_or(0);
                        i += if m == 65 || m == 66 { 4 } else { 3 };
                    }
                    b'(' => {
                        // GS ( k pL pH ...: QR code blocks. The "store data" block becomes a QR line (TSPL QRCODE);
                        // model / size / error-correction / print blocks are skipped.
                        if let Some(qr) = qr_store_data(data, i) {
                            if !buf.is_empty() {
                                flush(&mut buf, &mut lines, align, bold, wmul, hmul);
                            }
                            lines.push(Line { text: String::new(), align, bold: false, wmul: 1, hmul: 1, qr: Some(qr) });
                        }
                        let pl = data.get(i + 3).copied().unwrap_or(0) as usize;
                        let ph = data.get(i + 4).copied().unwrap_or(0) as usize;
                        i += 5 + pl + ph * 256;
                    }
                    _ => i += 2,
                }
            }
            0x20..=0x7E => {
                buf.push(b);
                i += 1;
            }
            _ => i += 1,
        }
    }
    if !buf.is_empty() {
        flush(&mut buf, &mut lines, align, bold, wmul, hmul);
    }
    (lines, cut)
}

/// Makes a line fit the page. A padded "name ... amount" line is squeezed out of its widest gap so the amount stays on
/// the same line; text that is still too long continues on the next line(s), indented like the first one.
fn wrap_line(text: &str, max_chars: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars {
        return vec![text.to_string()];
    }
    let excess = chars.len() - max_chars;
    // widest run of spaces (not the leading indent)
    let lead = chars.iter().take_while(|c| **c == ' ').count();
    let (mut best_start, mut best_len, mut run_start, mut run_len) = (0usize, 0usize, 0usize, 0usize);
    for (i, c) in chars.iter().enumerate().skip(lead) {
        if *c == ' ' {
            if run_len == 0 {
                run_start = i;
            }
            run_len += 1;
            if run_len > best_len {
                best_len = run_len;
                best_start = run_start;
            }
        } else {
            run_len = 0;
        }
    }
    // keep at least two spaces between the name and the amount
    if best_len >= excess + 2 {
        let mut out: String = chars[..best_start].iter().collect();
        out.extend(std::iter::repeat(' ').take(best_len - excess));
        out.extend(chars[best_start + best_len..].iter());
        return vec![out];
    }
    // word wrap
    let indent: String = " ".repeat(lead.min(max_chars / 2));
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.trim().split_whitespace() {
        let mut word: String = word.to_string();
        loop {
            let cur_len = current.chars().count();
            let sep = if current.trim().is_empty() { 0 } else { 1 };
            if cur_len + sep + word.chars().count() <= max_chars {
                if sep == 1 {
                    current.push(' ');
                }
                current.push_str(&word);
                break;
            }
            if !current.trim().is_empty() {
                out.push(std::mem::take(&mut current));
                current = if out.len() >= 1 { indent.clone() } else { String::new() };
                continue;
            }
            // one word longer than a line: cut it
            let head: String = word.chars().take(max_chars.saturating_sub(current.chars().count()).max(1)).collect();
            let rest: String = word.chars().skip(head.chars().count()).collect();
            current.push_str(&head);
            out.push(std::mem::take(&mut current));
            current = indent.clone();
            if rest.is_empty() {
                break;
            }
            word = rest;
        }
    }
    if !current.trim().is_empty() {
        out.push(current);
    }
    if out.is_empty() {
        out.push(chars.into_iter().take(max_chars).collect());
    }
    // the first line keeps the original indent
    if lead > 0 {
        if let Some(first) = out.first_mut() {
            let trimmed = first.trim_start().to_string();
            *first = format!("{}{}", " ".repeat(lead.min(max_chars / 2)), trimmed);
        }
    }
    out
}

/// "name        amount" -> "name ....... amount": the widest gap of a padded line is filled with dots so the eye can follow
/// the line from the name to its amount.
fn dot_leader(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let lead = chars.iter().take_while(|c| **c == ' ').count();
    let (mut best_start, mut best_len, mut run_start, mut run_len) = (0usize, 0usize, 0usize, 0usize);
    for (i, c) in chars.iter().enumerate().skip(lead) {
        if *c == ' ' {
            if run_len == 0 {
                run_start = i;
            }
            run_len += 1;
            if run_len > best_len {
                best_len = run_len;
                best_start = run_start;
            }
        } else {
            run_len = 0;
        }
    }
    let ends_with_text = best_start + best_len < chars.len();
    if best_len < 4 || !ends_with_text {
        return text.to_string();
    }
    let mut out: String = chars[..best_start].iter().collect();
    out.push(' ');
    out.extend(std::iter::repeat('.').take(best_len - 2));
    out.push(' ');
    out.extend(chars[best_start + best_len..].iter());
    out
}

/// Turns an ESC/POS receipt into a TSPL job on a continuous 80 mm page.
pub fn escpos_to_tspl(data: &[u8]) -> Vec<u8> {
    let (mut lines, _cut) = parse_escpos(data);
    while lines.last().is_some_and(|l| l.text.is_empty() && l.qr.is_none()) {
        lines.pop();
    }
    let mut body = String::new();
    let mut y = 16i64;
    for line in &lines {
        if let Some(qr) = &line.qr {
            let cell: i64 = if qr.len() <= 150 { 4 } else { 3 };
            let Some(modules) = qr_modules(qr.len()) else { continue };
            let side = modules * cell;
            let x = MARGIN_DOTS
                + match line.align {
                    1 => ((USABLE_DOTS - side) / 2).max(0),
                    2 => (USABLE_DOTS - side).max(0),
                    _ => 0,
                };
            body.push_str(&format!("QRCODE {x},{y},M,{cell},A,0,\"{qr}\"\r\n"));
            y += side + LINE_H / 2;
            continue;
        }
        let step = LINE_H * line.hmul;
        if line.text.is_empty() {
            y += step;
            continue;
        }
        let max_chars = (USABLE_DOTS / (CHAR_W * line.wmul)).max(1) as usize;
        for text in wrap_line(&line.text, max_chars) {
            let text = if line.align == 0 { dot_leader(&text) } else { text };
            let width = text.chars().count() as i64 * CHAR_W * line.wmul;
            let x = MARGIN_DOTS
                + match line.align {
                    1 => ((USABLE_DOTS - width) / 2).max(0),
                    2 => (USABLE_DOTS - width).max(0),
                    _ => 0,
                };
            body.push_str(&format!("TEXT {x},{y},\"2\",0,{},{},\"{text}\"\r\n", line.wmul, line.hmul));
            if line.bold {
                // no bold font: strike the line a second time one dot to the right
                body.push_str(&format!("TEXT {},{y},\"2\",0,{},{},\"{text}\"\r\n", x + 1, line.wmul, line.hmul));
            }
            y += step;
        }
    }
    let height_mm = ((y + 48) / DOTS_PER_MM + 1).clamp(20, 600);
    let mut out = format!("SIZE {PAGE_WIDTH_MM} mm,{height_mm} mm\r\nGAP 0 mm,0 mm\r\nDIRECTION 1\r\nCLS\r\n").into_bytes();
    out.extend_from_slice(body.as_bytes());
    out.extend_from_slice(b"PRINT 1,1\r\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(bytes: &[u8]) -> String {
        String::from_utf8(bytes.to_vec()).unwrap_or_default()
    }

    #[test]
    fn a_receipt_becomes_one_tspl_page_with_its_text() {
        let mut esc: Vec<u8> = vec![0x1B, 0x40, 0x1B, 0x61, 0x01, 0x1B, 0x45, 0x01, 0x1D, 0x21, 0x11];
        esc.extend_from_slice(b"BARI BIZ!\n");
        esc.extend_from_slice(&[0x1D, 0x21, 0x00, 0x1B, 0x45, 0x00, 0x1B, 0x61, 0x00]);
        esc.extend_from_slice(b"1. Coca-Cola 1.5L\n   2 x 12 000            24 000\nJAMI: 24 000 \"so'm\"\n\n\n");
        esc.extend_from_slice(&[0x1D, 0x56, 0x42, 0x00]);
        let t = text(&escpos_to_tspl(&esc));
        assert!(t.starts_with("SIZE 80 mm,"), "{t}");
        assert!(t.contains("GAP 0 mm,0 mm") && t.contains("CLS") && t.ends_with("PRINT 1,1\r\n"), "{t}");
        assert!(t.contains("\"BARI BIZ!\""), "{t}");
        assert!(t.contains("1. Coca-Cola 1.5L") && t.contains("JAMI: 24 000 'so'm'"), "{t}");
        // the title is double size and bold (struck twice), the body is normal
        assert!(t.matches("\"BARI BIZ!\"").count() == 2, "{t}");
        assert!(t.contains(",0,2,2,\"BARI BIZ!\"") || t.contains(",0,2,1,\"BARI BIZ!\""), "{t}");
        // cut / drawer bytes never leak into the text
        assert!(!t.contains('\u{1D}') && !t.contains('\u{1B}'));
    }

    #[test]
    fn centered_text_is_indented_and_long_lines_are_cut_to_the_page() {
        let mut esc: Vec<u8> = vec![0x1B, 0x61, 0x01];
        esc.extend_from_slice(b"ABCD\n");
        esc.extend_from_slice(&[0x1B, 0x61, 0x00]);
        esc.extend_from_slice("X".repeat(80).as_bytes());
        esc.push(b'\n');
        let t = text(&escpos_to_tspl(&esc));
        // 504 dots usable, 4 chars * 12 = 48: centered at 6 + 228
        assert!(t.contains("TEXT 234,"), "{t}");
        assert!(t.contains(&format!("\"{}\"", "X".repeat(42))), "{t}");
        assert!(!t.contains(&"X".repeat(43)));
    }

    #[test]
    fn a_48_character_line_keeps_its_amount_when_squeezed_to_the_page() {
        let line = format!("{}{}{}", "JAMI TO'LOV:", " ".repeat(16), "24 000 so'm");
        assert_eq!(line.chars().count(), 39);
        let wide = format!("1. Coca-Cola 1.5L{}12 000", " ".repeat(30));
        assert_eq!(wide.chars().count(), 53);
        let fitted = wrap_line(&wide, 44);
        assert_eq!(fitted.len(), 1);
        assert_eq!(fitted[0].chars().count(), 44);
        assert!(fitted[0].starts_with("1. Coca-Cola 1.5L") && fitted[0].ends_with("12 000"));
        assert_eq!(wrap_line(&line, 44), vec![line.clone()]);
        // a name too long for one line continues on the next one, nothing is lost
        let long = "2. Sut-Mahsulot pastyorizatsiyalangan sut 3.2% 1L premium";
        let parts = wrap_line(long, 30);
        assert!(parts.len() >= 2 && parts.iter().all(|p| p.chars().count() <= 30), "{parts:?}");
        assert_eq!(parts.join(" ").split_whitespace().collect::<Vec<_>>(), long.split_whitespace().collect::<Vec<_>>());
    }

    #[test]
    fn padded_lines_get_dot_leaders_but_centered_text_and_rulers_do_not() {
        let line = format!("JAMI TO'LOV:{}46 500 so'm", " ".repeat(19));
        let dotted = dot_leader(&line);
        assert_eq!(dotted.chars().count(), line.chars().count());
        assert!(dotted.starts_with("JAMI TO'LOV: ....") && dotted.ends_with(".... 46 500 so'm") || dotted.contains(" ... "), "{dotted}");
        assert!(dotted.starts_with("JAMI TO'LOV: .") && dotted.ends_with(". 46 500 so'm"), "{dotted}");
        // indent of an item line stays, plain text and a ruler are untouched
        assert!(dot_leader("   2 x 12 000            24 000").starts_with("   2 x 12 000 ."));
        assert_eq!(dot_leader("Xaridingiz uchun rahmat!"), "Xaridingiz uchun rahmat!");
        assert_eq!(dot_leader(&"-".repeat(42)), "-".repeat(42));
        let mut esc: Vec<u8> = vec![0x1B, 0x61, 0x01];
        esc.extend_from_slice(b"AB      CD\n");
        let t = text(&escpos_to_tspl(&esc));
        assert!(t.contains("\"AB      CD\""), "{t}");
    }

    #[test]
    fn drawer_and_qr_blocks_are_skipped_and_tags_are_left_alone() {
        let mut esc: Vec<u8> = b"HELLO\n".to_vec();
        esc.extend_from_slice(&[0x1D, 0x28, 0x6B, 0x03, 0x00, 0x31, 0x43, 0x06]); // QR size block
        esc.extend_from_slice(&[0x1B, 0x70, 0x00, 0x19, 0xFA]); // drawer pulse
        esc.extend_from_slice(b"BYE\n");
        let t = text(&escpos_to_tspl(&esc));
        assert!(t.contains("\"HELLO\"") && t.contains("\"BYE\""), "{t}");
        assert!(!t.contains("C\u{6}"));
        assert!(is_tspl(b"SIZE 40 mm, 30 mm\r\nCLS\r\n"));
        assert!(!is_tspl(&[0x1B, 0x40, b'A']));
    }

    #[test]
    fn a_stored_qr_becomes_a_centered_tspl_qrcode_below_the_text() {
        let code = "BBCHK0192F3A45B6C7D8E9F0123456789ABCD";
        let mut esc: Vec<u8> = vec![0x1B, 0x61, 0x01];
        esc.extend_from_slice(b"Vozvrat uchun kod:\n");
        esc.extend_from_slice(&[0x1D, 0x28, 0x6B, 0x03, 0x00, 0x31, 0x43, 0x04]); // module size
        let len = code.len() + 3;
        esc.extend_from_slice(&[0x1D, 0x28, 0x6B, (len & 0xFF) as u8, (len >> 8) as u8, 0x31, 0x50, 0x30]);
        esc.extend_from_slice(code.as_bytes());
        esc.extend_from_slice(&[0x1D, 0x28, 0x6B, 0x03, 0x00, 0x31, 0x51, 0x30]); // print
        esc.extend_from_slice(b"\nBYE\n");
        let t = text(&escpos_to_tspl(&esc));
        // 37 bytes -> version 3 (29 modules) x 4 dots = 116; centered: 6 + (504 - 116) / 2 = 200
        assert!(t.contains(&format!("QRCODE 200,40,M,4,A,0,\"{code}\"\r\n")), "{t}");
        assert!(t.contains("\"BYE\""), "{t}");
        let qr_at = t.find("QRCODE").unwrap_or(0);
        assert!(t.find("Vozvrat uchun kod:").unwrap_or(usize::MAX) < qr_at, "{t}");
        assert!(t.find("\"BYE\"").unwrap_or(0) > qr_at, "{t}");
        assert_eq!(qr_modules(14), Some(21));
        assert_eq!(qr_modules(5000), None);
    }
}
