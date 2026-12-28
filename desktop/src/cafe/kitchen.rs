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

/// The ordinary kitchen printer is set: the `kitchen_printer` module on and a Windows printer name.
pub fn main_printer_on(f: &CafeFeatures) -> bool {
    f.kitchen_printer && !f.kitchen_printer_name.trim().is_empty()
}

/// Kitchen stations in use on THIS computer: cafe / fast-food, the `kitchen_stations` module on and at least one
/// station configured (stations are local settings). They print even without the ordinary kitchen printer.
pub fn stations_on(db: &Database, f: &CafeFeatures) -> bool {
    f.is_cafe() && f.kitchen_stations && !super::stations::KitchenStations::load(db).stations.is_empty()
}

/// Some kitchen paper can come out: the ordinary kitchen printer or kitchen stations.
pub fn printing_configured(db: &Database, f: &CafeFeatures) -> bool {
    main_printer_on(f) || stations_on(db, f)
}

/// True when the ticket has something for the kitchen: a `to_kitchen` line with an unsent remainder
/// (`qty - kitchen_sent_qty`). Drinks-only orders and fully sent table orders print nothing.
pub fn has_kitchen_lines(order: &CafeOrderRecord) -> bool {
    order.lines.iter().any(|l| l.kitchen_qty() > 0)
}

/// ESC/POS kitchen ticket. Only `to_kitchen` lines are printed, each with its unsent remainder
/// (`qty - kitchen_sent_qty`; fast-food lines have 0 sent, so the whole quantity prints). `store_name` is accepted
/// for a future header but deliberately not printed (the kitchen needs the order, not the shop name).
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
    // A paid table order whose earlier rounds were already cooked: only the rest, marked as an extra round.
    let extra = order.lines.iter().any(|l| l.to_kitchen && l.kitchen_sent_qty > 0);
    build_kitchen_ticket_escpos_extra(order, extra, cashier, cfg, modifiers)
}

/// Paid-order ticket with the `QO'SHIMCHA` mark given (kitchen stations: every station's share carries the mark of
/// the WHOLE order, see `super::stations`).
pub fn build_kitchen_ticket_escpos_extra(
    order: &CafeOrderRecord,
    extra: bool,
    cashier: &str,
    cfg: &ReceiptConfig,
    modifiers: &HashSet<String>,
) -> Vec<u8> {
    build_ticket(&format!("BUYURTMA #{}", order.order_no), extra, false, true, order, cashier, cfg, modifiers)
}

/// Kitchen ticket of an UNPAID table round ("Oshxonaga yuborish"): there is no order number yet, so the big
/// heading is the table (`STOL 5`); rounds after the first are marked `QO'SHIMCHA`. Same lines rule as above.
pub fn build_kitchen_round_escpos(order: &CafeOrderRecord, extra_round: bool, cashier: &str, cfg: &ReceiptConfig) -> Vec<u8> {
    build_kitchen_round_escpos_with_modifiers(order, extra_round, cashier, cfg, &HashSet::new())
}

/// [`build_kitchen_round_escpos`] with modifier lines printed as `  + Pishloq x1`.
pub fn build_kitchen_round_escpos_with_modifiers(
    order: &CafeOrderRecord,
    extra_round: bool,
    cashier: &str,
    cfg: &ReceiptConfig,
    modifiers: &HashSet<String>,
) -> Vec<u8> {
    let table = order.table_label.trim();
    let heading = if table.is_empty() { "STOL".to_string() } else { format!("STOL {table}") };
    build_ticket(&heading, extra_round, false, false, order, cashier, cfg, modifiers)
}

fn build_ticket(
    heading: &str,
    extra_round: bool,
    reprint: bool,
    table_line: bool,
    order: &CafeOrderRecord,
    cashier: &str,
    cfg: &ReceiptConfig,
    modifiers: &HashSet<String>,
) -> Vec<u8> {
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
    push_line(&mut buf, heading);
    // double height, reversed (white on black)
    buf.extend_from_slice(&[0x1D, 0x21, 0x01, 0x1D, 0x42, 0x01]);
    push_line(&mut buf, &format!(" {} ", order_type_label(&order.order_type)));
    buf.extend_from_slice(&[0x1D, 0x42, 0x00, 0x1D, 0x21, 0x00]);
    if extra_round {
        buf.extend_from_slice(&[0x1D, 0x21, 0x01]);
        push_line(&mut buf, "+ QO'SHIMCHA");
        buf.extend_from_slice(&[0x1D, 0x21, 0x00]);
    }
    if reprint {
        // "Bugungi buyurtmalar > Qayta chop": the cook must not cook it twice.
        buf.extend_from_slice(&[0x1D, 0x21, 0x01]);
        push_line(&mut buf, "*** QAYTA CHOP ***");
        buf.extend_from_slice(&[0x1D, 0x21, 0x00]);
    }
    if table_line && !order.table_label.trim().is_empty() {
        push_line(&mut buf, &format!("Stol: {}", order.table_label.trim()));
    }
    buf.extend_from_slice(&[0x1B, 0x45, 0x00, 0x1B, 0x61, 0x00]);
    // Delivery: the address (and the "kuryer oladi" mark) for whoever packs the bag. No prices.
    if let Some(d) = order.delivery.as_ref() {
        buf.extend_from_slice(&[0x1B, 0x45, 0x01]);
        for line in super::delivery::kitchen_lines(d) {
            push_line(&mut buf, &line);
        }
        buf.extend_from_slice(&[0x1B, 0x45, 0x00]);
    }
    let cashier_part = if cashier.trim().is_empty() { String::new() } else { format!("Kassir: {}", cashier.trim()) };
    push_line(&mut buf, &pad_lr(&local_time(&order.created_at), &cashier_part, w));
    push_line(&mut buf, &dash);

    for line in order.lines.iter().filter(|l| l.kitchen_qty() > 0) {
        if modifiers.contains(&line.product_id) {
            push_line(&mut buf, &super::modifiers::kitchen_line(&line.name, line.kitchen_qty()));
            continue;
        }
        // dishes in double height, bold: readable from a distance
        buf.extend_from_slice(&[0x1B, 0x45, 0x01, 0x1D, 0x21, 0x01]);
        push_line(&mut buf, &format!("{:>2} x  {}", line.kitchen_qty(), line.name));
        buf.extend_from_slice(&[0x1D, 0x21, 0x00, 0x1B, 0x45, 0x00]);
        if !line.note.trim().is_empty() {
            push_line(&mut buf, &format!("      ! {}", line.note.trim()));
        }
        // Combo: what to put in the bag / on the tray.
        for c in &line.components {
            push_line(&mut buf, &super::combos::kitchen_component_line(c, line.kitchen_qty()));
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

/// Same ticket for TSPL-only kitchen printers (`kitchen_printer_language` = `tspl`): the ESC/POS ticket as one TSPL page.
pub fn build_kitchen_ticket_tspl(store_name: &str, order: &CafeOrderRecord, cashier: &str, cfg: &ReceiptConfig) -> Vec<u8> {
    crate::hardware::tspl_receipt::escpos_to_tspl(&build_kitchen_ticket_escpos(store_name, order, cashier, cfg))
}

/// Ready-to-send kitchen ticket bytes in the KITCHEN printer's language (`CafeFeatures::kitchen_printer_language`:
/// `tspl` -> TSPL pages, otherwise ESC/POS; the receipt printer's `printer_language` is not used), `copies`
/// clamped to 1..=3.
pub fn kitchen_ticket_bytes(db: &Database, store_name: &str, order: &CafeOrderRecord, cashier: &str, copies: u32) -> Vec<u8> {
    let tspl = CafeFeatures::load(db).kitchen_tspl();
    kitchen_ticket_bytes_lang(db, store_name, order, cashier, copies, tspl)
}

/// [`kitchen_ticket_bytes`] with the language given (`tspl`). The "Test chek (oshxona)" button passes the language
/// selected on the setup screen (maybe not saved yet).
pub fn kitchen_ticket_bytes_lang(db: &Database, store_name: &str, order: &CafeOrderRecord, cashier: &str, copies: u32, tspl: bool) -> Vec<u8> {
    let cfg = ReceiptConfig::load(db);
    let modifiers = db.cafe_modifier_product_ids().unwrap_or_default();
    let escpos = build_kitchen_ticket_escpos_with_modifiers(store_name, order, cashier, &cfg, &modifiers);
    in_kitchen_language(escpos, copies, tspl)
}

/// One ESC/POS ticket as `copies` (1..=3) copies in the kitchen printer's language.
pub(super) fn in_kitchen_language(escpos: Vec<u8>, copies: u32, tspl: bool) -> Vec<u8> {
    let copies = copies.clamp(1, 3);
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

/// Reprint ticket ("Qayta chop" in today's orders): the WHOLE order, every `to_kitchen` line with its full quantity
/// (earlier table rounds ignored), marked `*** QAYTA CHOP ***`, no `QO'SHIMCHA` mark.
pub fn build_kitchen_reprint_escpos(order: &CafeOrderRecord, cashier: &str, cfg: &ReceiptConfig, modifiers: &HashSet<String>) -> Vec<u8> {
    let full = full_order(order);
    build_ticket(&format!("BUYURTMA #{}", full.order_no), false, true, true, &full, cashier, cfg, modifiers)
}

/// The order with `kitchen_sent_qty` cleared, so `kitchen_qty()` is the whole quantity of every kitchen line.
fn full_order(order: &CafeOrderRecord) -> CafeOrderRecord {
    let mut full = order.clone();
    for line in &mut full.lines {
        line.kitchen_sent_qty = 0;
    }
    full
}

/// True when a reprint has anything for the kitchen (any `to_kitchen` line, already sent or not).
pub fn has_reprint_lines(order: &CafeOrderRecord) -> bool {
    order.lines.iter().any(|l| l.to_kitchen && l.qty > 0)
}

/// Status after a reprint attempt: success -> `printed`; a failure never downgrades an order that was already
/// printed (the kitchen has it), otherwise `failed`. `None` = leave the stored status as it is.
pub fn reprint_status(previous: &str, sent: bool) -> Option<&'static str> {
    if sent {
        Some("printed")
    } else if previous == "printed" {
        None
    } else {
        Some("failed")
    }
}

/// Reprints a paid order on the kitchen printer (see [`build_kitchen_reprint_escpos`]). Nothing for the kitchen or
/// no printer: nothing is printed and `kitchen_status` is left alone (never `skipped`). Blocking. Never panics.
pub fn reprint_kitchen_ticket(db: &Database, features: &CafeFeatures, order: &CafeOrderRecord, cashier: &str) -> PrintOutcome {
    let not_sent = |message: &str| PrintOutcome { status: crate::hardware::printer::PrinterStatus::Unknown, sent_to_hardware: false, fallback_used: false, message: message.to_string() };
    if !has_reprint_lines(order) {
        return not_sent("Oshxonaga yuboriladigan taom yo'q");
    }
    if stations_on(db, features) {
        return super::stations::reprint(db, features, order, cashier);
    }
    let printer = features.kitchen_printer_name.trim();
    if !main_printer_on(features) {
        return not_sent("Oshxona printeri sozlanmagan");
    }
    let cfg = ReceiptConfig::load(db);
    let modifiers = db.cafe_modifier_product_ids().unwrap_or_default();
    let escpos = build_kitchen_reprint_escpos(order, cashier, &cfg, &modifiers);
    let bytes = in_kitchen_language(escpos, features.kitchen_copies, features.kitchen_tspl());
    let outcome = crate::hardware::printer::send_raw_to_named_printer(printer, &bytes);
    if let Some(status) = reprint_status(&order.kitchen_status, outcome.sent_to_hardware) {
        if let Err(err) = db.cafe_set_kitchen_status(&order.id, status) {
            tracing::warn!(error = %err, order = %order.id, "Oshxona cheki holatini yozib bo'lmadi");
        }
    }
    outcome
}

/// Prints the kitchen ticket and records the result in `cafe_orders.kitchen_status`:
/// `skipped` (module off, no printer name, or nothing for the kitchen, e.g. drinks only), `printed` or `failed`.
/// Blocking (spooler I/O): call it from a background thread. Never panics.
pub fn print_kitchen_ticket(db: &Database, features: &CafeFeatures, order: &CafeOrderRecord, cashier: &str) -> PrintOutcome {
    let skipped = |message: &str| {
        let _ = db.cafe_set_kitchen_status(&order.id, "skipped");
        PrintOutcome { status: crate::hardware::printer::PrinterStatus::Unknown, sent_to_hardware: false, fallback_used: false, message: message.to_string() }
    };
    if !has_kitchen_lines(order) {
        return skipped("Oshxonaga yuboriladigan taom yo'q");
    }
    // Stations print their dishes even without the ordinary kitchen printer (then only the unmapped share fails).
    if stations_on(db, features) {
        return super::stations::print_paid(db, features, order, cashier);
    }
    let printer = features.kitchen_printer_name.trim();
    if !main_printer_on(features) {
        return skipped("Oshxona printeri sozlanmagan");
    }

    let store_name = db.get_setting("store_name").ok().flatten().unwrap_or_default();
    let bytes = kitchen_ticket_bytes_lang(db, &store_name, order, cashier, features.kitchen_copies, features.kitchen_tspl());

    let outcome = crate::hardware::printer::send_raw_to_named_printer(printer, &bytes);
    let status = if outcome.sent_to_hardware { "printed" } else { "failed" };
    if let Err(err) = db.cafe_set_kitchen_status(&order.id, status) {
        tracing::warn!(error = %err, order = %order.id, "Oshxona cheki holatini yozib bo'lmadi");
    }
    outcome
}

/// Prints an unpaid table round (see [`build_kitchen_round_escpos`]) on the kitchen printer. Nothing is recorded
/// (there is no `cafe_orders` row yet): the caller marks the lines sent only when `sent_to_hardware` is true.
/// Blocking (spooler I/O): call it from a background thread. Never panics.
pub fn print_kitchen_round(db: &Database, features: &CafeFeatures, order: &CafeOrderRecord, extra_round: bool, cashier: &str) -> PrintOutcome {
    print_kitchen_round_with(db, features, order, extra_round, cashier, &mut real_send)
}

fn real_send(printer: &str, bytes: &[u8]) -> PrintOutcome {
    crate::hardware::printer::send_raw_to_named_printer(printer, bytes)
}

/// [`print_kitchen_round`] with the printer sender given (tests pass a fake).
fn print_kitchen_round_with(
    db: &Database,
    features: &CafeFeatures,
    order: &CafeOrderRecord,
    extra_round: bool,
    cashier: &str,
    send: super::stations::SendFn<'_>,
) -> PrintOutcome {
    let not_sent = |message: &str| PrintOutcome { status: crate::hardware::printer::PrinterStatus::Unknown, sent_to_hardware: false, fallback_used: false, message: message.to_string() };
    if !has_kitchen_lines(order) {
        return not_sent("Oshxonaga yangi taom yo'q");
    }
    let printer = features.kitchen_printer_name.trim();
    if !features.kitchen_printer || printer.is_empty() {
        return not_sent("Oshxona printeri sozlanmagan");
    }
    let cfg = ReceiptConfig::load(db);
    let modifiers = db.cafe_modifier_product_ids().unwrap_or_default();
    let one = build_kitchen_round_escpos_with_modifiers(order, extra_round, cashier, &cfg, &modifiers);
    let bytes = in_kitchen_language(one, features.kitchen_copies, features.kitchen_tspl());
    send(printer, &bytes)
}

// ------------------------------------------------------------------ unpaid table rounds (kassa + waiter phones)

/// One unpaid table round at a time, from the kassa's "Oshxonaga yuborish" AND the waiter phones: the unsent
/// snapshot is taken, printed and recorded as sent while this lock is held, so two senders can never print the
/// same line twice.
static KITCHEN_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Open orders with a kitchen round printing right now (one entry per sender). Paying such a table is refused
/// until the round is recorded, otherwise the paid ticket would print the same dishes again.
static IN_FLIGHT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Marks an open order "round in flight" until dropped. Create it BEFORE handing the work to a background thread,
/// so a payment tapped right after "Oshxonaga yuborish" is already refused.
pub struct RoundInFlight {
    order_id: String,
}

impl RoundInFlight {
    pub fn begin(order_id: &str) -> Self {
        let mut v = IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner());
        v.push(order_id.to_string());
        RoundInFlight { order_id: order_id.to_string() }
    }
}

impl Drop for RoundInFlight {
    fn drop(&mut self) {
        let mut v = IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = v.iter().position(|id| id == &self.order_id) {
            v.remove(i);
        }
    }
}

/// True while a kitchen round of this open order is printing (kassa or phone).
pub fn round_in_flight(order_id: &str) -> bool {
    let v = IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner());
    v.iter().any(|id| id == order_id)
}

/// Result of [`send_open_order_round`].
#[derive(Debug, Clone, PartialEq)]
pub enum RoundResult {
    /// The order is not open any more, or every line was already sent.
    Nothing,
    /// No kitchen printer configured: nothing printed, nothing recorded.
    NotConfigured,
    /// Drinks only: recorded as sent without a ticket (the next round does not repeat them).
    DrinksOnly,
    /// The ticket went out. `record_err` = it printed but could not be recorded as sent.
    Printed { record_err: Option<String> },
    /// No kitchen printer, but the kitchen screen (KDS) is on: the round went to the screen only.
    /// `record_err` = it could not be recorded as sent (then nothing was put on the screen either).
    ToScreen { record_err: Option<String> },
    /// The ticket did not go out (or could not be prepared): nothing recorded, the caller may retry.
    Failed(String),
}

/// Sends the unsent remainder of an open table order to the kitchen. The snapshot of what is unsent is taken
/// INSIDE [`KITCHEN_LOCK`] (fresh from the database), printed, and recorded as sent before the lock is released,
/// so a concurrent sender (another phone, the kassa) sees it as sent. Blocking (spooler I/O): call it from a
/// background thread. Never panics.
pub fn send_open_order_round(db: &Database, features: &CafeFeatures, order_id: &str, cashier: &str) -> RoundResult {
    send_open_order_round_with(db, features, order_id, cashier, &mut real_send)
}

/// [`send_open_order_round`] with the printer sender given (tests pass a fake; stations and the ordinary kitchen
/// printer both use it).
pub fn send_open_order_round_with(
    db: &Database,
    features: &CafeFeatures,
    order_id: &str,
    cashier: &str,
    send: super::stations::SendFn<'_>,
) -> RoundResult {
    let _flight = RoundInFlight::begin(order_id);
    let _guard = KITCHEN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let order = match db.cafe_open_order(order_id) {
        Ok(Some(o)) if o.status == super::open_orders::STATUS_OPEN => o,
        Ok(_) => return RoundResult::Nothing,
        Err(err) => return RoundResult::Failed(err.to_string()),
    };
    // By open line id: two lines of one product (or a "+ Pishloq" under two dishes) are each marked on their own line.
    let snapshot = super::open_orders::unsent_snapshot(&order);
    if snapshot.is_empty() {
        return RoundResult::Nothing;
    }
    let stations = stations_on(db, features);
    let printer_ok = main_printer_on(features) || stations;
    // The kitchen screen alone is enough to send a round (no paper then); with a printer or stations the paper
    // decides (the screen never swallows station printing).
    let screen_only = !printer_ok && features.is_cafe() && features.kds;
    if !printer_ok && !screen_only {
        return RoundResult::NotConfigured;
    }
    let round = match db.cafe_open_order_kitchen_round(&order) {
        Ok(r) => r,
        Err(err) => {
            tracing::warn!(error = %err, order = %order_id, "Oshxona chekini tayyorlab bo'lmadi");
            return RoundResult::Failed(err.to_string());
        }
    };
    if !has_kitchen_lines(&round) {
        if let Err(err) = db.cafe_open_order_add_sent_lines(order_id, &snapshot) {
            tracing::warn!(error = %err, order = %order_id, "Yuborilgan miqdorni yozib bo'lmadi");
        }
        return RoundResult::DrinksOnly;
    }
    let extra_round = super::open_orders::any_sent(&order);
    if screen_only {
        let record_err = match db.cafe_open_order_add_sent_lines(order_id, &snapshot) {
            Ok(()) => {
                add_screen_round(db, &round, extra_round);
                None
            }
            Err(err) => {
                tracing::warn!(error = %err, order = %order_id, "Oshxona ekraniga yuborilgan deb belgilanmadi");
                Some(err.to_string())
            }
        };
        return RoundResult::ToScreen { record_err };
    }
    if stations {
        // Each station gets only its new dishes; printed stations are recorded even if another one failed, and
        // exactly what printed goes to the kitchen screen (a retry then adds only the rest).
        let st = super::stations::KitchenStations::load(db);
        let sr = super::stations::send_round_with(db, features, &st, &order, &round, cashier, send);
        if let Some(printed) = &sr.printed {
            add_screen_round(db, printed, super::stations::round_extra(printed));
        }
        return sr.result;
    }
    let outcome = print_kitchen_round_with(db, features, &round, extra_round, cashier, send);
    if !outcome.sent_to_hardware {
        tracing::warn!(order = %order_id, message = %outcome.message, "Oshxona cheki chiqmadi");
        return RoundResult::Failed(outcome.message);
    }
    let record_err = match db.cafe_open_order_add_sent_lines(order_id, &snapshot) {
        Ok(()) => {
            add_screen_round(db, &round, extra_round);
            None
        }
        Err(err) => {
            tracing::warn!(error = %err, order = %order_id, "Oshxona cheki chiqdi, lekin yuborilgan deb belgilanmadi");
            Some(err.to_string())
        }
    };
    RoundResult::Printed { record_err }
}

/// Puts a recorded table round on the kitchen screen / board (inert while those modules are off). Errors are only
/// logged: the round is already recorded as sent.
fn add_screen_round(db: &Database, round: &CafeOrderRecord, extra_round: bool) {
    if let Err(err) = db.cafe_prep_add_round(round, extra_round) {
        tracing::warn!(error = %err, order = %round.id, "Stol bosqichini oshxona ekraniga yozib bo'lmadi");
    }
}
