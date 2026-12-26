//! Kitchen ticket ("OSHXONA" cheki): big order number, order type, dishes with notes, NO prices. Printed on the
//! kitchen printer (a second Windows printer) and the result is stored in `cafe_orders.kitchen_status`.
//! Never panics: a missing printer only marks the order `failed`, the sale itself is already saved.
use super::features::CafeFeatures;
use super::orders::{order_type_label, CafeOrderRecord};
use crate::db::{tashkent_offset, Database};
use crate::hardware::printer::{repeat_copies, PrintOutcome};
use crate::hardware::receipt_config::ReceiptConfig;
use crate::hardware::text_enc::{self, EncGuard};
use chrono::DateTime;
use std::collections::HashSet;

fn push_line(buf: &mut Vec<u8>, line: &str) {
    buf.extend_from_slice(&text_enc::encode(line));
    buf.push(b'\n');
}

fn pad_lr(left: &str, right: &str, width: usize) -> String {
    let l = text_enc::fold(left);
    let r = text_enc::fold(right);
    let total = l.chars().count() + r.chars().count();
    if total >= width {
        format!("{l} {r}")
    } else {
        format!("{l}{}{r}", " ".repeat(width - total))
    }
}

fn local_time(iso: &str) -> String {
    DateTime::parse_from_rfc3339(iso)
        .map(|dt| dt.with_timezone(&tashkent_offset()).format("%d.%m.%Y %H:%M").to_string())
        .unwrap_or_default()
}

/// ESC/POS kitchen ticket. Only `to_kitchen` lines are printed. `store_name` is accepted for a future header but
/// deliberately not printed (the kitchen needs the order, not the shop name).
pub fn build_kitchen_ticket_escpos(store_name: &str, order: &CafeOrderRecord, cashier: &str, cfg: &ReceiptConfig) -> Vec<u8> {
    build_kitchen_ticket_escpos_with_modifiers(store_name, order, cashier, cfg, &HashSet::new())
}

/// [`build_kitchen_ticket_escpos`] where lines whose product is in `modifiers` (options of a modifier group) are
/// printed as `  + Pishloq x1` under the dish instead of as dishes.
pub fn build_kitchen_ticket_escpos_with_modifiers(
    store_name: &str,
    order: &CafeOrderRecord,
    cashier: &str,
    cfg: &ReceiptConfig,
    modifiers: &HashSet<String>,
) -> Vec<u8> {
    let _ = store_name;
    let _enc = EncGuard::set(cfg.encoding);
    let w = cfg.width_chars();
    let dash = "-".repeat(w);
    let mut buf: Vec<u8> = Vec::with_capacity(512);

    buf.extend_from_slice(&[0x1B, 0x40]);
    buf.extend_from_slice(cfg.encoding.init_bytes());
    // centred, bold
    buf.extend_from_slice(&[0x1B, 0x61, 0x01, 0x1B, 0x45, 0x01]);
    push_line(&mut buf, "OSHXONA");
    // double width + height
    buf.extend_from_slice(&[0x1D, 0x21, 0x11]);
    push_line(&mut buf, &format!("BUYURTMA #{}", order.order_no));
    // double height, reversed (white on black)
    buf.extend_from_slice(&[0x1D, 0x21, 0x01, 0x1D, 0x42, 0x01]);
    push_line(&mut buf, &format!(" {} ", order_type_label(&order.order_type)));
    buf.extend_from_slice(&[0x1D, 0x42, 0x00, 0x1D, 0x21, 0x00]);
    if !order.table_label.trim().is_empty() {
        push_line(&mut buf, &format!("Stol: {}", order.table_label.trim()));
    }
    buf.extend_from_slice(&[0x1B, 0x45, 0x00, 0x1B, 0x61, 0x00]);
    let cashier_part = if cashier.trim().is_empty() { String::new() } else { format!("Kassir: {}", cashier.trim()) };
    push_line(&mut buf, &pad_lr(&local_time(&order.created_at), &cashier_part, w));
    push_line(&mut buf, &dash);

    for line in order.lines.iter().filter(|l| l.to_kitchen) {
        if modifiers.contains(&line.product_id) {
            push_line(&mut buf, &super::modifiers::kitchen_line(&line.name, line.qty));
            continue;
        }
        // dishes in double height, bold: readable from a distance
        buf.extend_from_slice(&[0x1B, 0x45, 0x01, 0x1D, 0x21, 0x01]);
        push_line(&mut buf, &format!("{:>2} x  {}", line.qty, line.name));
        buf.extend_from_slice(&[0x1D, 0x21, 0x00, 0x1B, 0x45, 0x00]);
        if !line.note.trim().is_empty() {
            push_line(&mut buf, &format!("      ! {}", line.note.trim()));
        }
    }
    push_line(&mut buf, &dash);
    if !order.note.trim().is_empty() {
        buf.extend_from_slice(&[0x1B, 0x45, 0x01]);
        push_line(&mut buf, &format!("Izoh: {}", order.note.trim()));
        buf.extend_from_slice(&[0x1B, 0x45, 0x00]);
    }
    buf.extend_from_slice(b"\n\n\n");
    if cfg.cut {
        buf.extend_from_slice(&[0x1D, 0x56, 0x42, 0x00]);
    }
    // the kitchen ticket never opens the cash drawer
    buf
}

/// Same ticket for TSPL-only printers (`printer_language` = `tspl`): the ESC/POS ticket converted to one TSPL page.
pub fn build_kitchen_ticket_tspl(store_name: &str, order: &CafeOrderRecord, cashier: &str, cfg: &ReceiptConfig) -> Vec<u8> {
    crate::hardware::tspl_receipt::escpos_to_tspl(&build_kitchen_ticket_escpos(store_name, order, cashier, cfg))
}

/// Ready-to-send kitchen ticket bytes in the printer's language (`printer_language` = `tspl` -> TSPL pages, otherwise
/// ESC/POS), `copies` clamped to 1..=3. Shared by the real ticket and the "Test chek (oshxona)" button.
pub fn kitchen_ticket_bytes(db: &Database, store_name: &str, order: &CafeOrderRecord, cashier: &str, copies: u32) -> Vec<u8> {
    let cfg = ReceiptConfig::load(db);
    let tspl = db.get_setting("printer_language").ok().flatten().as_deref().map(str::trim) == Some("tspl");
    let copies = copies.clamp(1, 3);
    let modifiers = db.cafe_modifier_product_ids().unwrap_or_default();
    let escpos = build_kitchen_ticket_escpos_with_modifiers(store_name, order, cashier, &cfg, &modifiers);
    if tspl {
        let one = crate::hardware::tspl_receipt::escpos_to_tspl(&escpos);
        let mut all = Vec::with_capacity(one.len() * copies as usize);
        for _ in 0..copies {
            all.extend_from_slice(&one);
        }
        all
    } else {
        repeat_copies(escpos, copies)
    }
}

/// Prints the kitchen ticket and records the result in `cafe_orders.kitchen_status`:
/// `skipped` (module off, no printer name, or nothing for the kitchen, e.g. drinks only), `printed` or `failed`.
/// Blocking (spooler I/O): call it from a background thread. Never panics.
pub fn print_kitchen_ticket(db: &Database, features: &CafeFeatures, order: &CafeOrderRecord, cashier: &str) -> PrintOutcome {
    let skipped = |message: &str| {
        let _ = db.cafe_set_kitchen_status(&order.id, "skipped");
        PrintOutcome { sent_to_hardware: false, fallback_used: false, message: message.to_string() }
    };
    if !order.lines.iter().any(|l| l.to_kitchen) {
        return skipped("Oshxonaga yuboriladigan taom yo'q");
    }
    let printer = features.kitchen_printer_name.trim();
    if !features.kitchen_printer || printer.is_empty() {
        return skipped("Oshxona printeri sozlanmagan");
    }

    let store_name = db.get_setting("store_name").ok().flatten().unwrap_or_default();
    let bytes = kitchen_ticket_bytes(db, &store_name, order, cashier, features.kitchen_copies);

    let outcome = crate::hardware::printer::send_raw_to_named_printer(printer, &bytes);
    let status = if outcome.sent_to_hardware { "printed" } else { "failed" };
    if let Err(err) = db.cafe_set_kitchen_status(&order.id, status) {
        tracing::warn!(error = %err, order = %order.id, "Oshxona cheki holatini yozib bo'lmadi");
    }
    outcome
}
