use crate::db::{format_tashkent_time, format_uzs};
use crate::db::sales::{SaleRecord, Shift};
use super::receipt_config::ReceiptConfig;
use super::text_enc::{self, EncGuard};
use crate::fiscal::FiscalReceipt;
pub use super::print_log::PrintKind;
use tracing::info;
#[cfg(windows)]
use tracing::warn;

/// Result of a print operation. Never panics even if USB printer is disconnected.
#[derive(Debug, Clone)]
pub struct PrintOutcome {
    pub sent_to_hardware: bool,
    /// USB-direct mode failed and the bytes went to the Windows print queue instead: success is NOT certain.
    pub fallback_used: bool,
    pub message: String,
    /// What the Windows spooler / USB check said just before sending (always `Ready` outside Windows).
    pub status: PrinterStatus,
}

/// The printer's state as far as Windows can tell, read right before a job is sent. A fault never stops the job
/// (the status can be stale and the sale must never wait for paper); it only gives the cashier a clear message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub enum PrinterStatus {
    Ready,
    /// The status could not be read (old driver, plain USB port monitor): treated like `Ready`.
    Unknown,
    PaperOut,
    PaperProblem,
    CoverOpen,
    Offline,
    Paused,
    Error,
    /// No Windows printer with this name is installed.
    NotFound,
}

impl PrinterStatus {
    /// The Uzbek message for the cashier, `None` when there is nothing to warn about.
    pub fn message(self) -> Option<&'static str> {
        match self {
            PrinterStatus::Ready | PrinterStatus::Unknown => None,
            PrinterStatus::PaperOut => Some("Printerda qog'oz tugadi"),
            PrinterStatus::PaperProblem => Some("Printerda qog'oz tiqildi yoki noto'g'ri qo'yilgan"),
            PrinterStatus::CoverOpen => Some("Printer qopqog'i ochiq"),
            PrinterStatus::Offline => Some("Printer o'chiq yoki ulanmagan"),
            PrinterStatus::Paused => Some("Printer navbati pauzada (Windows): navbatni davom ettiring"),
            PrinterStatus::Error => Some("Printerda xatolik: printerni tekshiring"),
            PrinterStatus::NotFound => Some("Printer topilmadi: Sozlamalarda printer nomini tekshiring"),
        }
    }

    pub fn is_fault(self) -> bool {
        self.message().is_some()
    }
}

const SPOOLER_PAUSED: u32 = 0x0000_0001;
const SPOOLER_USER_INTERVENTION: u32 = 0x0010_0000;
const PRINTER_ATTRIBUTE_WORK_OFFLINE: u32 = 0x0000_0400;

/// Maps a `PRINTER_INFO_2` `Attributes` / `Status` pair to what the cashier is told. The most actionable problem wins:
/// paper first (the cashier can fix it), then the cover, then "off / unplugged", then a paused queue, then any error.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn status_from_spooler(attributes: u32, status: u32) -> PrinterStatus {
    if status & SPOOLER_PAPER_OUT != 0 {
        PrinterStatus::PaperOut
    } else if status & (SPOOLER_PAPER_JAM | SPOOLER_PAPER_PROBLEM) != 0 {
        PrinterStatus::PaperProblem
    } else if status & SPOOLER_DOOR_OPEN != 0 {
        PrinterStatus::CoverOpen
    } else if status & (SPOOLER_OFFLINE | SPOOLER_NOT_AVAILABLE) != 0 || attributes & PRINTER_ATTRIBUTE_WORK_OFFLINE != 0 {
        PrinterStatus::Offline
    } else if status & SPOOLER_PAUSED != 0 {
        PrinterStatus::Paused
    } else if status & (SPOOLER_ERROR | SPOOLER_USER_INTERVENTION) != 0 {
        PrinterStatus::Error
    } else {
        PrinterStatus::Ready
    }
}

/// The outcome text with the status warning in front of it (unchanged when the printer looked fine).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn with_status_note(status: PrinterStatus, message: String) -> String {
    match status.message() {
        Some(note) => format!("{note}. {message}"),
        None => message,
    }
}

/// Windows spooler status bits that mean "this printer will not print right now".
const SPOOLER_ERROR: u32 = 0x0000_0002;
const SPOOLER_PAPER_JAM: u32 = 0x0000_0008;
const SPOOLER_PAPER_OUT: u32 = 0x0000_0010;
const SPOOLER_PAPER_PROBLEM: u32 = 0x0000_0040;
const SPOOLER_OFFLINE: u32 = 0x0000_0080;
const SPOOLER_NOT_AVAILABLE: u32 = 0x0000_1000;
const SPOOLER_DOOR_OPEN: u32 = 0x0040_0000;
const SPOOLER_FAULT_MASK: u32 = SPOOLER_ERROR
    | SPOOLER_PAPER_JAM
    | SPOOLER_PAPER_OUT
    | SPOOLER_PAPER_PROBLEM
    | SPOOLER_OFFLINE
    | SPOOLER_NOT_AVAILABLE
    | SPOOLER_DOOR_OPEN;

/// `true` when a `PRINTER_INFO_6` status says the printer is off, out of paper, jammed or has its cover open.
#[allow(dead_code)]
pub fn spooler_status_is_fault(status: u32) -> bool {
    status & SPOOLER_FAULT_MASK != 0
}

/// The optional per-shop line under the shop name (`receipt_tagline` setting); nothing is printed when it is empty.
fn push_tagline(buf: &mut Vec<u8>, cfg: &ReceiptConfig) {
    let t = cfg.tagline.trim();
    if !t.is_empty() {
        push_ascii_line(buf, t);
    }
}

/// Builds raw ESC/POS bytes for a standard 80mm Uzbekistan retail thermal receipt (Xprinter).
pub fn build_receipt_escpos(store_name: &str, store_phone: &str, sale: &SaleRecord, cfg: &ReceiptConfig, fiscal: Option<&FiscalReceipt>) -> Vec<u8> {
    let _enc = EncGuard::set(cfg.encoding);
    let mut buf: Vec<u8> = Vec::with_capacity(1024);
    let w = cfg.width_chars();
    let dash = "-".repeat(w);

    // Initialize printer (ESC @)
    buf.extend_from_slice(&[0x1B, 0x40]);
    buf.extend_from_slice(cfg.encoding.init_bytes());
    // Center align (ESC a 1)
    buf.extend_from_slice(&[0x1B, 0x61, 0x01]);
    // Bold ON (ESC E 1) + Double height/width (GS ! 0x11)
    buf.extend_from_slice(&[0x1B, 0x45, 0x01, 0x1D, 0x21, 0x11]);
    push_ascii_line(&mut buf, store_name);
    // Normal size & bold OFF
    buf.extend_from_slice(&[0x1D, 0x21, 0x00, 0x1B, 0x45, 0x00]);
    if !store_phone.trim().is_empty() {
        push_ascii_line(&mut buf, &format!("Tel: {}", store_phone.trim()));
    }
    if !cfg.address.is_empty() {
        push_ascii_line(&mut buf, &cfg.address);
    }
    push_tagline(&mut buf, cfg);
    push_ascii_line(&mut buf, &dash);

    // Receipt title centered bold
    buf.extend_from_slice(&[0x1B, 0x45, 0x01]);
    let title = if sale.is_refund {
        format!("VOZVRAT CHEKI {}", sale.display_number(cfg.kassa_no))
    } else {
        format!("SAVDO CHEKI {}", sale.display_number(cfg.kassa_no))
    };
    push_ascii_line(&mut buf, &title);
    if let Some(order) = &sale.cafe {
        // Cafe sale: big order number (double width + height) and the order type.
        buf.extend_from_slice(&[0x1D, 0x21, 0x11]);
        push_ascii_line(&mut buf, &format!("BUYURTMA #{}", order.order_no));
        buf.extend_from_slice(&[0x1D, 0x21, 0x00]);
        push_ascii_line(&mut buf, crate::cafe::order_type_label(&order.order_type));
    }
    buf.extend_from_slice(&[0x1B, 0x45, 0x00]);
    // Cafe delivery: who and where (the receipt travels with the courier). Nothing for other sales.
    let delivery = sale.cafe.as_ref().and_then(|o| o.delivery.as_ref());
    if let Some(d) = delivery {
        buf.extend_from_slice(&[0x1B, 0x61, 0x00]);
        for line in crate::cafe::delivery::receipt_lines(d) {
            push_ascii_line(&mut buf, &line);
        }
    }

    // Left align (ESC a 0)
    buf.extend_from_slice(&[0x1B, 0x61, 0x00]);
    let date_clean = format_tashkent_time(&sale.created_at, false);
    push_ascii_line(&mut buf, &pad_lr("Sana:", &date_clean, w));
    push_ascii_line(&mut buf, &pad_lr("Kassir:", &sale.cashier_name, w));
    push_ascii_line(&mut buf, &pad_lr("To'lov turi:", sale.payment_label(), w));
    if sale.is_mixed() {
        for (name, amount) in sale.split_lines() {
            push_ascii_line(&mut buf, &pad_lr(&format!("  {name}:"), &format!("{} so'm", format_uzs(amount.abs())), w));
        }
    }
    if !sale.customer_name.is_empty() {
        push_ascii_line(&mut buf, &pad_lr("Mijoz:", &sale.customer_name, w));
    }
    // Ulgurji narx ro'yxati (Chakana chekda bu qator yo'q).
    if !sale.price_list_name.is_empty() {
        push_ascii_line(&mut buf, &pad_lr("Narx:", &sale.price_list_name, w));
    }
    push_ascii_line(&mut buf, &dash);

    for (idx, item) in sale.items.iter().enumerate() {
        push_ascii_line(&mut buf, &format!("{}. {}", idx + 1, item.product_name));
        let left = format!("   {}", item.qty_price_label());
        let right = format_uzs(item.line_total);
        push_ascii_line(&mut buf, &pad_lr(&left, &right, w));
        if let Some(code) = &item.marking_code {
            let short: String = code.chars().take(24).collect();
            push_ascii_line(&mut buf, &format!("   [Asl Belgisi: {short}]"));
        }
        if let Some(d) = item.discount_label() {
            push_ascii_line(&mut buf, &format!("   {d}"));
        }
        // Cafe combo: its components under the one priced line, indented and unpriced (none for other lines).
        for c in crate::cafe::combos::sale_item_components(sale.cafe.as_ref(), idx, &item.product_id) {
            push_ascii_line(&mut buf, &crate::cafe::combos::receipt_component_line(c));
        }
    }

    push_ascii_line(&mut buf, &dash);
    let service = sale.cafe.as_ref().map_or(0, |o| o.service_charge_uzs);
    // Cafe bonus (loyalty): the bonus spent is part of `discount_uzs`; it gets its own "Bonus:" line and only the
    // manual rest is printed as "Chegirma:". Without loyalty `bonus_spent` is 0 and the lines are as before.
    let loyalty = sale.cafe.as_ref().and_then(|o| o.loyalty.as_ref());
    let bonus_spent = loyalty.map_or(0, |l| l.spent).clamp(0, sale.discount_uzs.max(0));
    let manual_discount = sale.discount_uzs - bonus_spent;
    let delivery_fee = delivery.map_or(0, |d| d.fee_uzs);
    if sale.discount_uzs > 0 || service > 0 || delivery_fee > 0 {
        push_ascii_line(&mut buf, &pad_lr("Oraliq jami:", &format!("{} so'm", format_uzs(sale.subtotal_uzs)), w));
        if manual_discount > 0 {
            push_ascii_line(&mut buf, &pad_lr("Chegirma:", &format!("-{} so'm", format_uzs(manual_discount)), w));
        }
        if bonus_spent > 0 {
            push_ascii_line(&mut buf, &pad_lr("Bonus:", &format!("-{} so'm", format_uzs(bonus_spent)), w));
        }
    }
    if service > 0 {
        let base = sale.subtotal_uzs - sale.discount_uzs;
        let label = format!("{}:", crate::cafe::service_charge_label(service, base));
        push_ascii_line(&mut buf, &pad_lr(&label, &format!("{} so'm", format_uzs(service)), w));
    }
    if delivery_fee > 0 {
        let label = format!("{}:", crate::cafe::delivery::FEE_LINE_NAME);
        push_ascii_line(&mut buf, &pad_lr(&label, &format!("{} so'm", format_uzs(delivery_fee)), w));
    }
    // Bold ON + double height for JAMI TO'LOV
    buf.extend_from_slice(&[0x1B, 0x45, 0x01, 0x1D, 0x21, 0x01]);
    push_ascii_line(&mut buf, &pad_lr("JAMI TO'LOV:", &format!("{} so'm", format_uzs(sale.total_uzs)), w));
    buf.extend_from_slice(&[0x1D, 0x21, 0x00, 0x1B, 0x45, 0x00]);
    push_ascii_line(&mut buf, &pad_lr("Qabul qilindi:", &format!("{} so'm", format_uzs(sale.paid_uzs)), w));
    if sale.change_uzs > 0 {
        push_ascii_line(&mut buf, &pad_lr("Qaytim:", &format!("{} so'm", format_uzs(sale.change_uzs)), w));
    }
    if let Some(l) = loyalty {
        // "Bonus +Z" (earned) and "Bonus qoldig'i: Y" (balance after this receipt). The "Bonus:" discount is above.
        if l.earned > 0 {
            push_ascii_line(&mut buf, &pad_lr("Bonus +", &format!("{} so'm", format_uzs(l.earned)), w));
        }
        push_ascii_line(&mut buf, &pad_lr("Bonus qoldig'i:", &format!("{} so'm", format_uzs(l.balance)), w));
    }
    push_ascii_line(&mut buf, &dash);

    // Center footer
    buf.extend_from_slice(&[0x1B, 0x61, 0x01]);
    if !cfg.footer.is_empty() {
        push_ascii_line(&mut buf, &cfg.footer);
    }
    push_ascii_line(&mut buf, &format!("Chek ID: {}", sale.display_number(cfg.kassa_no)));
    if let Some(f) = fiscal {
        push_ascii_line(&mut buf, &format!("Fiskal belgi: {}", f.fiscal_sign));
        push_qr(&mut buf, &f.qr_url);
    }
    // Small QR with the sale id: scanning it at the kassa opens this receipt for a refund (setting `receipt_refund_qr`).
    if cfg.refund_qr && !sale.is_refund {
        if let Some(code) = super::receipt_code::receipt_scan_code(&sale.id) {
            push_ascii_line(&mut buf, "Vozvrat uchun kod:");
            push_qr_module(&mut buf, &code, 4);
        }
    }
    buf.extend_from_slice(b"\n\n\n");
    // Partial cut (GS V 66 0), optional
    finish_receipt(&mut buf, cfg, true);

    buf
}

/// Sample receipt used by the "Test chek" button (no sale needed).
pub fn build_test_receipt_escpos(store_name: &str, store_phone: &str, cfg: &ReceiptConfig) -> Vec<u8> {
    let _enc = EncGuard::set(cfg.encoding);
    let w = cfg.width_chars();
    let dash = "-".repeat(w);
    let mut buf: Vec<u8> = vec![0x1B, 0x40];
    buf.extend_from_slice(cfg.encoding.init_bytes());
    buf.extend_from_slice(&[0x1B, 0x61, 0x01, 0x1B, 0x45, 0x01]);
    push_ascii_line(&mut buf, store_name);
    push_tagline(&mut buf, cfg);
    buf.extend_from_slice(&[0x1B, 0x45, 0x00]);
    if !store_phone.trim().is_empty() {
        push_ascii_line(&mut buf, &format!("Tel: {}", store_phone.trim()));
    }
    if !cfg.address.is_empty() {
        push_ascii_line(&mut buf, &cfg.address);
    }
    push_ascii_line(&mut buf, &dash);
    push_ascii_line(&mut buf, "TEST CHEK");
    buf.extend_from_slice(&[0x1B, 0x61, 0x00]);
    push_ascii_line(&mut buf, &format!("Qog'oz: {} mm ({} belgi)", cfg.paper_mm, w));
    push_ascii_line(&mut buf, &pad_lr("1. Namuna tovar", "12 000", w));
    push_ascii_line(&mut buf, &pad_lr("JAMI TO'LOV:", "12 000 so'm", w));
    push_ascii_line(&mut buf, &dash);
    buf.extend_from_slice(&[0x1B, 0x61, 0x01]);
    if !cfg.footer.is_empty() {
        push_ascii_line(&mut buf, &cfg.footer);
    }
    buf.extend_from_slice(b"\n\n\n");
    finish_receipt(&mut buf, cfg, true);
    buf
}

/// QR menu table card ("QR'ni chop etish", cafe module `qr_menu`): shop name, a big native QR code of the public menu
/// URL, "Menyuni ko'rish uchun skanerlang" and the URL itself (for typing). ESC/POS only: a TSPL receipt printer drops
/// QR blocks, so the caller must not send this there (see [`tspl_receipts_enabled`]). Never opens the till.
pub fn build_qr_menu_card_escpos(store_name: &str, url: &str, cfg: &ReceiptConfig) -> Vec<u8> {
    let _enc = EncGuard::set(cfg.encoding);
    let mut buf: Vec<u8> = vec![0x1B, 0x40];
    buf.extend_from_slice(cfg.encoding.init_bytes());
    buf.extend_from_slice(&[0x1B, 0x61, 0x01]); // centre
    buf.extend_from_slice(&[0x1B, 0x45, 0x01, 0x1D, 0x21, 0x11]); // bold, double width + height
    push_ascii_line(&mut buf, store_name.trim());
    buf.extend_from_slice(&[0x1D, 0x21, 0x00]);
    push_ascii_line(&mut buf, "MENYU");
    buf.extend_from_slice(&[0x1B, 0x45, 0x00]);
    buf.push(b'\n');
    // Short URLs: 8-dot modules (a version 3-4 symbol is ~260 dots, fits 58 mm paper) so phones read it from afar.
    let module = if url.len() <= 80 { 8 } else { 0 };
    push_qr_with_module(&mut buf, url.trim(), module);
    buf.push(b'\n');
    buf.extend_from_slice(&[0x1B, 0x45, 0x01]);
    push_ascii_line(&mut buf, "Menyuni ko'rish uchun skanerlang");
    buf.extend_from_slice(&[0x1B, 0x45, 0x00]);
    push_ascii_line(&mut buf, url.trim());
    buf.extend_from_slice(b"\n\n\n");
    finish_receipt(&mut buf, cfg, false);
    buf
}

/// Per-table QR card (cafe modules `qr_menu` + tables, spec `2026-12-27-cafe-qr-call.md`): shop name, the table name in
/// big letters ("STOL 5"), a big QR of the table's menu URL (`/menu/<token>?t=<ref>`) and a hint ("... ofitsiantni
/// chaqirish" when guest calls are on). Same ESC/POS-only rule as [`build_qr_menu_card_escpos`]; each card ends with
/// its own cut, so several cards can be sent as one job ("Hammasini chop etish"). Never opens the till.
pub fn build_qr_table_card_escpos(store_name: &str, table_label: &str, url: &str, calls: bool, cfg: &ReceiptConfig) -> Vec<u8> {
    let _enc = EncGuard::set(cfg.encoding);
    let mut buf: Vec<u8> = vec![0x1B, 0x40];
    buf.extend_from_slice(cfg.encoding.init_bytes());
    buf.extend_from_slice(&[0x1B, 0x61, 0x01]); // centre
    buf.extend_from_slice(&[0x1B, 0x45, 0x01]);
    push_ascii_line(&mut buf, store_name.trim());
    buf.extend_from_slice(&[0x1D, 0x21, 0x11]); // double width + height
    push_ascii_line(&mut buf, &format!("STOL {}", table_label.trim()));
    buf.extend_from_slice(&[0x1D, 0x21, 0x00, 0x1B, 0x45, 0x00]);
    buf.push(b'\n');
    // A table URL is ~90 characters (version 5-6 symbol): 7-dot modules still fit 58 mm paper.
    let len = url.trim().len();
    let module = if len <= 80 { 8 } else if len <= 110 { 7 } else { 0 };
    push_qr_with_module(&mut buf, url.trim(), module);
    buf.push(b'\n');
    buf.extend_from_slice(&[0x1B, 0x45, 0x01]);
    if calls {
        push_ascii_line(&mut buf, "Menyu va ofitsiantni chaqirish");
        push_ascii_line(&mut buf, "uchun skanerlang");
    } else {
        push_ascii_line(&mut buf, "Menyuni ko'rish uchun skanerlang");
    }
    buf.extend_from_slice(&[0x1B, 0x45, 0x00]);
    buf.extend_from_slice(b"\n\n\n");
    finish_receipt(&mut buf, cfg, false);
    buf
}

/// The picker has room for this many printers; the printer name can always be typed by hand.
const MAX_LISTED_PRINTERS: usize = 8;

/// Names of installed printers (Windows: `Get-Printer`; elsewhere: CUPS `lpstat -e`). Empty on failure.
/// One line of the printed basket list.
#[derive(Debug, Clone)]
pub struct BasketSlipLine {
    pub name: String,
    /// `3 dona`, `2 bl(6)`, `1,250 kg` or `1,250 litr`
    pub qty_label: String,
    pub unit_price: i64,
    pub line_total: i64,
}

/// "TOVARLAR RO'YXATI": the goods taken so far, printed before payment. It is NOT a receipt: nothing is saved.
pub fn build_basket_slip_escpos(
    store_name: &str,
    lines: &[BasketSlipLine],
    total: i64,
    cashier: &str,
    time: &str,
    cfg: &ReceiptConfig,
) -> Vec<u8> {
    build_basket_slip_escpos_with_extras(store_name, lines, &BasketSlipExtras { total, ..Default::default() }, cashier, time, cfg)
}

/// Totals of the basket list: `total` is what the customer will pay (after the discount, plus the cafe service
/// charge), the same amount the kassa screen shows. `discount` / `service` lines print only when > 0.
#[derive(Debug, Clone, Default)]
pub struct BasketSlipExtras {
    pub total: i64,
    pub discount: i64,
    pub service: i64,
    /// e.g. `Xizmat haqi 10%`
    pub service_label: String,
}

/// [`build_basket_slip_escpos`] with the discount and service charge lines before `JAMI`.
pub fn build_basket_slip_escpos_with_extras(
    store_name: &str,
    lines: &[BasketSlipLine],
    extras: &BasketSlipExtras,
    cashier: &str,
    time: &str,
    cfg: &ReceiptConfig,
) -> Vec<u8> {
    let total = extras.total;
    let _enc = EncGuard::set(cfg.encoding);
    let mut buf: Vec<u8> = Vec::with_capacity(1024);
    let w = cfg.width_chars();
    let dash = "-".repeat(w);
    buf.extend_from_slice(&[0x1B, 0x40]);
    buf.extend_from_slice(cfg.encoding.init_bytes());
    buf.extend_from_slice(&[0x1B, 0x61, 0x01, 0x1B, 0x45, 0x01]);
    push_ascii_line(&mut buf, store_name);
    push_tagline(&mut buf, cfg);
    push_ascii_line(&mut buf, "TOVARLAR RO'YXATI");
    buf.extend_from_slice(&[0x1B, 0x45, 0x00]);
    push_ascii_line(&mut buf, "Bu chek emas: to'lov qilinmagan");
    buf.extend_from_slice(&[0x1B, 0x61, 0x00]);
    push_ascii_line(&mut buf, &dash);
    push_ascii_line(&mut buf, &pad_lr("Sana:", time, w));
    push_ascii_line(&mut buf, &pad_lr("Kassir:", cashier, w));
    push_ascii_line(&mut buf, &dash);
    for (idx, l) in lines.iter().enumerate() {
        push_ascii_line(&mut buf, &format!("{}. {}", idx + 1, l.name));
        let left = format!("   {} x {}", l.qty_label, format_uzs(l.unit_price));
        push_ascii_line(&mut buf, &pad_lr(&left, &format_uzs(l.line_total), w));
    }
    push_ascii_line(&mut buf, &dash);
    if extras.discount > 0 {
        push_ascii_line(&mut buf, &pad_lr("Chegirma:", &format!("-{} so'm", format_uzs(extras.discount)), w));
    }
    if extras.service > 0 {
        let label = if extras.service_label.trim().is_empty() { "Xizmat haqi" } else { extras.service_label.trim() };
        push_ascii_line(&mut buf, &pad_lr(&format!("{label}:"), &format!("{} so'm", format_uzs(extras.service)), w));
    }
    buf.extend_from_slice(&[0x1B, 0x45, 0x01, 0x1D, 0x21, 0x01]);
    push_ascii_line(&mut buf, &pad_lr("JAMI:", &format!("{} so'm", format_uzs(total)), w));
    buf.extend_from_slice(&[0x1D, 0x21, 0x00, 0x1B, 0x45, 0x00]);
    push_ascii_line(&mut buf, &dash);
    buf.extend_from_slice(&[0x1B, 0x61, 0x01]);
    push_ascii_line(&mut buf, "To'lov uchun kassaga murojaat qiling");
    buf.extend_from_slice(b"\n\n\n");
    // Never opens the till.
    finish_receipt(&mut buf, cfg, false);
    buf
}

pub fn list_printers() -> Vec<String> {
    use std::process::Command;
    #[cfg(windows)]
    let out = {
        use std::os::windows::process::CommandExt;
        Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-Printer | Select-Object -ExpandProperty Name"])
            .creation_flags(0x0800_0000)
            .output()
    };
    #[cfg(not(windows))]
    let out = Command::new("lpstat").arg("-e").output();
    let Ok(o) = out else { return Vec::new() };
    let mut names: Vec<String> = String::from_utf8_lossy(&o.stdout)
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    let mut seen = std::collections::HashSet::new();
    names.retain(|n| seen.insert(n.clone()));
    names.truncate(MAX_LISTED_PRINTERS);
    names
}

/// Paper cut and cash-drawer kick at the end of a receipt (both optional).
fn finish_receipt(buf: &mut Vec<u8>, cfg: &ReceiptConfig, kick_drawer: bool) {
    if cfg.cut {
        buf.extend_from_slice(&[0x1D, 0x56, 0x42, 0x00]);
    }
    if cfg.drawer && kick_drawer {
        buf.extend_from_slice(&DRAWER_KICK);
    }
}

/// ESC p 0: pulse drawer pin 2.
const DRAWER_KICK: [u8; 5] = [0x1B, 0x70, 0x00, 0x19, 0xFA];

/// Repeats a receipt `copies` times (each copy ends with its own cut). The cash drawer is kicked only
/// after the LAST copy, not once per copy.
pub fn repeat_copies(bytes: Vec<u8>, copies: u32) -> Vec<u8> {
    let n = copies.clamp(1, 3) as usize;
    let without_kick: &[u8] = bytes.strip_suffix(&DRAWER_KICK).unwrap_or(&bytes);
    let mut out = Vec::with_capacity(bytes.len() * n);
    for i in 0..n {
        out.extend_from_slice(if i + 1 == n { &bytes } else { without_kick });
    }
    out
}

/// Builds raw ESC/POS bytes for X-Report or Z-Report.
pub fn build_shift_report_escpos(store_name: &str, shift: &Shift, is_z_report: bool, cfg: &ReceiptConfig) -> Vec<u8> {
    build_shift_report_escpos_with_extra(store_name, shift, is_z_report, cfg, &[])
}

/// [`build_shift_report_escpos`] with an extra block of `(label, value)` lines before the end (cafe delivery: per
/// courier money). A line with an empty value is a bold heading. Empty `extra` = exactly the plain report.
pub fn build_shift_report_escpos_with_extra(
    store_name: &str,
    shift: &Shift,
    is_z_report: bool,
    cfg: &ReceiptConfig,
    extra: &[(String, String)],
) -> Vec<u8> {
    let _enc = EncGuard::set(cfg.encoding);
    let mut buf: Vec<u8> = Vec::with_capacity(1024);
    let w = cfg.width_chars();
    let dash = "-".repeat(w);
    buf.extend_from_slice(&[0x1B, 0x40]);
    buf.extend_from_slice(cfg.encoding.init_bytes());
    buf.extend_from_slice(&[0x1B, 0x61, 0x01, 0x1B, 0x45, 0x01]);
    push_ascii_line(&mut buf, store_name);
    push_tagline(&mut buf, cfg);
    push_ascii_line(
        &mut buf,
        if is_z_report {
            "Z-HISOBOT (SMENA YOPILDI)"
        } else {
            "X-HISOBOT (JORIY SMENA)"
        },
    );
    buf.extend_from_slice(&[0x1B, 0x45, 0x00, 0x1B, 0x61, 0x00]);
    push_ascii_line(&mut buf, &dash);
    push_ascii_line(&mut buf, &format!("Smena: #{} | Kassir: {}", shift.shift_number, shift.cashier_name));
    push_ascii_line(&mut buf, &format!("Ochildi: {}", format_tashkent_time(&shift.opened_at, false)));
    if let Some(closed) = &shift.closed_at {
        push_ascii_line(&mut buf, &format!("Yopildi: {}", format_tashkent_time(closed, false)));
    }
    push_ascii_line(&mut buf, &dash);
    push_ascii_line(&mut buf, &pad_lr("Cheklar soni:", &shift.total_sales_count.to_string(), w));
    push_ascii_line(&mut buf, &pad_lr("Naqd sotuv:", &format!("{} so'm", format_uzs(shift.total_cash_sales)), w));
    push_ascii_line(&mut buf, &pad_lr("Karta/QR:", &format!("{} so'm", format_uzs(shift.total_card_sales)), w));
    push_ascii_line(&mut buf, &pad_lr("Nasiya:", &format!("{} so'm", format_uzs(shift.total_debt_sales)), w));
    push_ascii_line(&mut buf, &pad_lr("Vozvrat:", &format!("{} so'm", format_uzs(shift.total_refunds)), w));
    push_ascii_line(&mut buf, &dash);
    let grand_total = shift.totals().net_revenue;
    buf.extend_from_slice(&[0x1B, 0x45, 0x01]);
    push_ascii_line(&mut buf, &pad_lr("JAMI TUSHUM:", &format!("{} so'm", format_uzs(grand_total)), w));
    buf.extend_from_slice(&[0x1B, 0x45, 0x00]);
    push_ascii_line(&mut buf, &pad_lr("Boshlang'ich naqd:", &format!("{} so'm", format_uzs(shift.opening_cash)), w));
    push_ascii_line(&mut buf, &pad_lr("Kutilgan naqd:", &format!("{} so'm", format_uzs(shift.expected_cash)), w));
    if let Some(actual) = shift.actual_cash {
        push_ascii_line(&mut buf, &pad_lr("Haqiqiy naqd:", &format!("{} so'm", format_uzs(actual)), w));
    }
    if let Some(diff) = shift.cash_diff {
        push_ascii_line(&mut buf, &pad_lr("Farq:", &format!("{} so'm", format_uzs(diff)), w));
    }
    if !extra.is_empty() {
        push_ascii_line(&mut buf, &dash);
        for (label, value) in extra {
            if value.is_empty() {
                buf.extend_from_slice(&[0x1B, 0x45, 0x01]);
                push_ascii_line(&mut buf, label);
                buf.extend_from_slice(&[0x1B, 0x45, 0x00]);
            } else {
                push_ascii_line(&mut buf, &pad_lr(label, value, w));
            }
        }
    }
    push_ascii_line(&mut buf, &dash);
    buf.extend_from_slice(b"\n\n\n");
    // X/Z reports never open the till.
    finish_receipt(&mut buf, cfg, false);
    buf
}

/// What follows the price on a shelf tag: a `bool` (true = per kg, as before) or a unit code
/// (`"kg"` / `"litr"` / `"metr"` give `/kg`, `/litr`, `/metr`; `"dona"` gives nothing).
pub trait PerUnit {
    fn price_suffix(&self) -> String;
}

impl PerUnit for bool {
    fn price_suffix(&self) -> String {
        if *self { "/kg".to_string() } else { String::new() }
    }
}

impl PerUnit for &str {
    fn price_suffix(&self) -> String {
        crate::weight::price_suffix(self)
    }
}

/// Builds TSPL barcode label bytes for an Xprinter label printer (58x40mm).
pub fn build_price_tag_tspl(product_name: &str, barcode: &str, sale_price: i64, per_kg: impl PerUnit) -> Vec<u8> {
    build_price_tag_tspl_copies(product_name, barcode, sale_price, per_kg, 1)
}

/// Same label, printed `copies` times (1..=99).
pub fn build_price_tag_tspl_copies(product_name: &str, barcode: &str, sale_price: i64, per_kg: impl PerUnit, copies: u32) -> Vec<u8> {
    let copies = copies.clamp(1, 99);
    let clean_name: String = tspl_text(product_name).chars().take(28).collect();
    // Code128 payload: printable ASCII only, no quote/backslash that could break out of the TSPL string.
    let barcode: String = barcode.chars().filter(|c| c.is_ascii_graphic() && *c != '"' && *c != '\\').collect();
    let price_str = format!("{} so'm{}", format_uzs(sale_price), per_kg.price_suffix());
    let tspl = format!(
        "SIZE 58 mm, 40 mm\r\n\
         GAP 2 mm, 0 mm\r\n\
         DIRECTION 1\r\n\
         CLS\r\n\
         TEXT 20,20,\"3\",0,1,1,\"{clean_name}\"\r\n\
         TEXT 20,65,\"4\",0,1,1,\"{price_str}\"\r\n\
         BARCODE 20,120,\"128\",70,1,0,2,2,\"{barcode}\"\r\n\
         PRINT {copies},1\r\n"
    );
    tspl.into_bytes()
}

/// What goes on a shelf tag and how big the label is (the Teglar screen).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TagOptions {
    pub width_mm: u32,
    pub height_mm: u32,
    pub show_barcode: bool,
    pub show_block: bool,
}

impl TagOptions {
    /// 0 = 30x20, 1 = 40x30, anything else = 58x40.
    pub fn from_index(index: i32, show_barcode: bool, show_block: bool) -> Self {
        let (width_mm, height_mm) = match index {
            0 => (30, 20),
            1 => (40, 30),
            _ => (58, 40),
        };
        Self { width_mm, height_mm, show_barcode, show_block }
    }
}

/// True when `code` is a 13-digit EAN-13 whose check digit is right.
fn ean13_ok(code: &str) -> bool {
    if code.len() != 13 || !code.bytes().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let d: Vec<u32> = code.bytes().map(|c| (c - b'0') as u32).collect();
    let sum: u32 = d[..12].iter().enumerate().map(|(i, v)| if i % 2 == 0 { *v } else { v * 3 }).sum();
    (10 - sum % 10) % 10 == d[12]
}

/// Which TSPL symbology to print a shelf-tag barcode in, and its width in modules (one module = one narrow bar).
/// A valid EAN-13 prints as EAN-13 (95 modules, the shop scanner reads it everywhere); anything else is Code 128
/// (11 modules per symbol, digit pairs packed two to a symbol).
fn tag_barcode_kind(code: &str) -> (&'static str, i64) {
    if ean13_ok(code) {
        return ("EAN13", 95);
    }
    let n = code.chars().count() as i64;
    let digits = code.bytes().all(|c| c.is_ascii_digit());
    let symbols = if digits { n / 2 + n % 2 * 2 } else { n };
    ("128", 11 * (symbols + 3) + 2)
}

/// Shelf tag with a selectable label size, optional barcode and an optional "Blok (N dona): X so'm" line.
/// `pack` is `(pack_qty, price_of_one_pack)`; it is only printed when the product really has a pack.
pub fn build_price_tag_tspl_sized(
    product_name: &str,
    barcode: &str,
    sale_price: i64,
    per_kg: impl PerUnit,
    pack: Option<(i64, i64)>,
    copies: u32,
    opts: TagOptions,
) -> Vec<u8> {
    let copies = copies.clamp(1, 99);
    let w = (opts.width_mm * 8) as i64; // 203 dpi: 8 dots per mm
    let h = (opts.height_mm * 8) as i64;
    let margin = 12;
    let name_chars = ((w - 2 * margin) / 16).max(8) as usize;
    let clean_name: String = tspl_text(product_name).chars().take(name_chars).collect();
    let barcode: String = barcode.chars().filter(|c| c.is_ascii_graphic() && *c != '"' && *c != '\\').collect();
    let price_str = format!("{} so'm{}", format_uzs(sale_price), per_kg.price_suffix());
    // the biggest font whose line still fits the label (font 4 is 24 dots per character, 3 is 16, 2 is 12)
    let usable = w - 2 * margin;
    let chars = price_str.chars().count() as i64;
    let (price_font, price_h) = if chars * 24 <= usable {
        ("4", 42)
    } else if chars * 16 <= usable {
        ("3", 30)
    } else {
        ("2", 26)
    };
    let price_y = margin + 30;
    let mut y = price_y + price_h;
    let mut body = format!(
        "TEXT {margin},{margin},\"3\",0,1,1,\"{clean_name}\"\r\nTEXT {margin},{price_y},\"{price_font}\",0,1,1,\"{price_str}\"\r\n"
    );
    if let (true, Some((qty, price))) = (opts.show_block, pack) {
        if qty > 1 {
            // font 2 is 12 dots per character; a narrow label gets the short form
            let full = format!("Blok ({qty} dona): {} so'm", format_uzs(price));
            let short = format!("Blok {qty}: {}", format_uzs(price));
            let line = if full.chars().count() as i64 * 12 <= usable { full } else { short };
            let line: String = tspl_text(&line).chars().take((usable / 12).max(1) as usize).collect();
            body.push_str(&format!("TEXT {margin},{y},\"2\",0,1,1,\"{line}\"\r\n"));
            y += 26;
        }
    }
    if opts.show_barcode && !barcode.is_empty() {
        let bar_h = ((h - y - 36).clamp(30, 90)) as i64;
        let (symbology, modules) = tag_barcode_kind(&barcode);
        let narrow = if modules * 2 <= usable { 2 } else { 1 };
        // a code too long for the label even with the thinnest bars is left off: a cut-off barcode scans as nothing
        if modules * narrow <= usable {
            body.push_str(&format!("BARCODE {margin},{y},\"{symbology}\",{bar_h},1,0,{narrow},{narrow},\"{barcode}\"\r\n"));
        }
    }
    format!(
        "SIZE {} mm, {} mm\r\nGAP 2 mm, 0 mm\r\nDIRECTION 1\r\nCLS\r\n{body}PRINT {copies},1\r\n",
        opts.width_mm, opts.height_mm
    )
    .into_bytes()
}

/// Sends raw bytes to the configured Windows USB printer via `winspool.drv`,
/// never panicking if the printer is offline or not installed.
/// Printer transport. Default: the Windows print queue named in the settings (works for most printers with their
/// own driver). `usb`: write straight to the USB printer, for shops where the queue accepts jobs but nothing prints
/// (setting `printer_transport` = `usb`, set per shop, never the default).
static USB_DIRECT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_usb_direct(on: bool) {
    USB_DIRECT.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Label printers that only speak TSPL (setting `printer_language` = `tspl`): receipts are converted before sending.
static TSPL_RECEIPTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_tspl_receipts(on: bool) {
    TSPL_RECEIPTS.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// True when receipts are converted to TSPL (`printer_language` = `tspl`): such a printer drops ESC/POS QR codes.
pub fn tspl_receipts_enabled() -> bool {
    TSPL_RECEIPTS.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn usb_direct_enabled() -> bool {
    USB_DIRECT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Sends a job whose kind the caller did not name: TSPL bytes are logged as tags, anything else as "Boshqa".
pub fn send_raw_to_printer(printer_name: &str, data: &[u8]) -> PrintOutcome {
    let kind = if super::tspl_receipt::is_tspl(data) { PrintKind::Teg } else { PrintKind::Boshqa };
    send_raw_to_printer_as(printer_name, data, kind)
}

/// Sends a job to the receipt printer and records it in the "Chop etish jurnali" under `kind`.
pub fn send_raw_to_printer_as(printer_name: &str, data: &[u8], kind: PrintKind) -> PrintOutcome {
    let outcome = send_raw_impl(printer_name, data, true);
    super::print_log::record(kind, &outcome);
    outcome
}

/// Sends to a separate label printer through its own Windows queue: the USB-direct path belongs to the receipt
/// printer and must never receive the labels.
pub fn send_raw_to_queue_only(printer_name: &str, data: &[u8]) -> PrintOutcome {
    let outcome = send_raw_impl(printer_name, data, false);
    super::print_log::record(PrintKind::Teg, &outcome);
    outcome
}

fn send_raw_impl(printer_name: &str, data: &[u8], allow_usb_direct: bool) -> PrintOutcome {
    let outcome = send_raw_checked(printer_name, data, allow_usb_direct);
    // What really happened vouches for (or against) the printer on the next job, the status dot and telemetry.
    super::printer_health::record_job(printer_name, outcome.sent_to_hardware);
    outcome
}

fn send_raw_checked(printer_name: &str, data: &[u8], allow_usb_direct: bool) -> PrintOutcome {
    let converted;
    let data: &[u8] = if TSPL_RECEIPTS.load(std::sync::atomic::Ordering::Relaxed) && !super::tspl_receipt::is_tspl(data) {
        converted = super::tspl_receipt::escpos_to_tspl(data);
        &converted
    } else {
        data
    };
    #[cfg(target_os = "windows")]
    {
        // Opt-in per shop: straight to the USB printer, the Windows queue stays as the fallback.
        let mut usb_failed = false;
        if allow_usb_direct && usb_direct_enabled() {
            match send_raw_usb_direct(data) {
                Ok(written) => {
                    info!(bytes = written, "Chek USB orqali to'g'ridan-to'g'ri yuborildi");
                    // A plain USB write cannot tell paper-out (that needs a read-back): the job went out.
                    return PrintOutcome {
                        sent_to_hardware: true,
                        fallback_used: false,
                        message: format!("Xprinter (USB) ga yuborildi ({written} bayt)"),
                        status: PrinterStatus::Ready,
                    };
                }
                Err(err) => {
                    usb_failed = true;
                    warn!(error = %err, "USB to'g'ridan-to'g'ri yuborish ishlamadi, Windows navbatiga o'tildi");
                }
            }
        }
        // Read the queue's state BEFORE sending (a fault only adds a message: the job is still sent, never blocked).
        // Some drivers report a working USB queue as offline: a job that went out in the last 30 minutes overrules
        // that, and "Printer holatini tekshirish" = off skips the reading altogether (see printer_health).
        let health = super::printer_health::history_for(printer_name);
        let now = super::printer_health::now_secs();
        let check = super::printer_health::status_check_enabled();
        let trusted = health.recently_printed(now);
        let mut status = super::printer_health::pre_print_status(check, || spooler_status(printer_name), &health, now);
        if usb_failed && check && !trusted && !status.is_fault() {
            // the USB device itself could not be opened: it is unplugged or switched off
            status = PrinterStatus::Offline;
        }
        if status.is_fault() {
            warn!(printer = printer_name, ?status, "Printer holati: muammo");
        }
        match send_raw_windows(printer_name, data) {
            Ok(written) => {
                info!(printer = printer_name, bytes = written, usb_failed, trusted, "Chek printerga yuborildi");
                // The queue printed the last job too: the USB fallback is the working path, not a warning.
                let fallback_used = usb_failed && !trusted;
                let message = if fallback_used {
                    format!("USB ishlamadi, Windows navbati ({printer_name}) ga yuborildi ({written} bayt): chiqmasligi mumkin")
                } else if usb_failed {
                    format!("Windows navbati ({printer_name}) ga yuborildi ({written} bayt)")
                } else {
                    format!("Xprinter ({printer_name}) ga yuborildi ({written} bayt)")
                };
                PrintOutcome { sent_to_hardware: true, fallback_used, message: with_status_note(status, message), status }
            }
            Err(err) => {
                warn!(printer = printer_name, error = %err, "Printer topilmadi, mock rejimda saqlandi");
                let status = if status.is_fault() { status } else { PrinterStatus::Offline };
                PrintOutcome {
                    sent_to_hardware: false,
                    fallback_used: false,
                    message: with_status_note(status, format!("Printer ulanmagan ({printer_name}): {err}")),
                    status,
                }
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = allow_usb_direct;
        info!(printer = printer_name, bytes = data.len(), "Mock print (non-Windows)");
        // Mock: no spooler to ask, the status is always fine.
        PrintOutcome {
            sent_to_hardware: false,
            fallback_used: false,
            message: format!("Mock print: {} bayt ({})", data.len(), printer_name),
            status: PrinterStatus::Ready,
        }
    }
}

/// A second printer by its Windows queue name (the cafe kitchen printer). Unlike [`send_raw_to_printer`] it never
/// takes the USB-direct path (that writes to the first USB printer, i.e. the receipt printer) and sends the bytes
/// as they are (the caller picks ESC/POS or TSPL). Never panics.
pub fn send_raw_to_named_printer(printer_name: &str, data: &[u8]) -> PrintOutcome {
    #[cfg(target_os = "windows")]
    {
        match send_raw_windows(printer_name, data) {
            Ok(written) => PrintOutcome { status: crate::hardware::printer::PrinterStatus::Unknown,
                sent_to_hardware: true,
                fallback_used: false,
                message: format!("{printer_name} ga yuborildi ({written} bayt)"),
            },
            Err(err) => {
                warn!(printer = printer_name, error = %err, "Ikkinchi printerga yuborib bo'lmadi");
                PrintOutcome { status: crate::hardware::printer::PrinterStatus::Unknown, sent_to_hardware: false, fallback_used: false, message: format!("Printer ulanmagan ({printer_name}): {err}") }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        info!(printer = printer_name, bytes = data.len(), "Mock print (non-Windows)");
        PrintOutcome { status: crate::hardware::printer::PrinterStatus::Unknown, sent_to_hardware: false, fallback_used: false, message: format!("Mock print: {} bayt ({})", data.len(), printer_name) }
    }
}

/// Reads the Windows queue's state (`GetPrinterW` level 2, falling back to levels 5 + 6). `NotFound` when no printer
/// of that name is installed, `Unknown` when the spooler gives no answer. Outside Windows always `Ready` (mock).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn spooler_status(printer_name: &str) -> PrinterStatus {
    #[cfg(target_os = "windows")]
    {
        match spooler_raw_status(printer_name) {
            SpoolerRead::NotInstalled => PrinterStatus::NotFound,
            SpoolerRead::NoAnswer => PrinterStatus::Unknown,
            SpoolerRead::Flags { attributes, status } => status_from_spooler(attributes, status),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = printer_name;
        PrinterStatus::Ready
    }
}

#[cfg(target_os = "windows")]
enum SpoolerRead {
    NotInstalled,
    NoAnswer,
    Flags { attributes: u32, status: u32 },
}

/// `Attributes` and `Status` of a Windows printer. Never panics; buffers are sized from the spooler's own answer and
/// capped.
#[cfg(target_os = "windows")]
fn spooler_raw_status(printer_name: &str) -> SpoolerRead {
    use std::ffi::{c_void, OsStr};
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Graphics::Printing::{ClosePrinter, OpenPrinterW};

    /// `PRINTER_INFO_2W`: 13 pointers, then 8 DWORDs.
    #[repr(C)]
    #[allow(dead_code)]
    struct PrinterInfo2W {
        p_server_name: *mut u16,
        p_printer_name: *mut u16,
        p_share_name: *mut u16,
        p_port_name: *mut u16,
        p_driver_name: *mut u16,
        p_comment: *mut u16,
        p_location: *mut u16,
        p_dev_mode: *mut c_void,
        p_sep_file: *mut u16,
        p_print_processor: *mut u16,
        p_datatype: *mut u16,
        p_parameters: *mut u16,
        p_security_descriptor: *mut c_void,
        attributes: u32,
        priority: u32,
        default_priority: u32,
        start_time: u32,
        until_time: u32,
        status: u32,
        c_jobs: u32,
        average_ppm: u32,
    }

    #[repr(C)]
    #[allow(dead_code)]
    struct PrinterInfo5W {
        printer_name: *mut u16,
        port_name: *mut u16,
        attributes: u32,
        device_not_selected_timeout: u32,
        transmission_retry_timeout: u32,
    }

    #[repr(C)]
    struct PrinterInfo6 {
        dw_status: u32,
    }

    #[link(name = "winspool")]
    extern "system" {
        fn GetPrinterW(hprinter: HANDLE, level: u32, pprinter: *mut u8, cbbuf: u32, pcbneeded: *mut u32) -> i32;
    }

    /// Calls `GetPrinterW` for a variable-size level into a u64-aligned buffer; `None` on any failure.
    fn read_level(handle: HANDLE, level: u32, min_size: usize) -> Option<Vec<u64>> {
        let mut needed: u32 = 0;
        unsafe {
            GetPrinterW(handle, level, std::ptr::null_mut(), 0, &mut needed);
        }
        if (needed as usize) < min_size || needed > 1_048_576 {
            return None;
        }
        let mut buf = vec![0u64; (needed as usize + 7) / 8];
        let ok = unsafe {
            GetPrinterW(handle, level, buf.as_mut_ptr() as *mut u8, (buf.len() * std::mem::size_of::<u64>()) as u32, &mut needed) != 0
        };
        if ok {
            Some(buf)
        } else {
            None
        }
    }

    let wide: Vec<u16> = OsStr::new(printer_name).encode_wide().chain(std::iter::once(0)).collect();
    let mut handle = HANDLE::default();
    let opened = unsafe { OpenPrinterW(PCWSTR(wide.as_ptr()), &mut handle, None).is_ok() };
    if !opened {
        return SpoolerRead::NotInstalled;
    }

    let mut result = SpoolerRead::NoAnswer;
    if let Some(buf2) = read_level(handle, 2, std::mem::size_of::<PrinterInfo2W>()) {
        let info2 = unsafe { &*(buf2.as_ptr() as *const PrinterInfo2W) };
        result = SpoolerRead::Flags { attributes: info2.attributes, status: info2.status };
    } else {
        // Level 2 refused (rare): attributes from level 5, live status from level 6.
        let attributes = read_level(handle, 5, std::mem::size_of::<PrinterInfo5W>())
            .map(|buf5| unsafe { (*(buf5.as_ptr() as *const PrinterInfo5W)).attributes });
        let mut info6 = PrinterInfo6 { dw_status: 0 };
        let mut needed6: u32 = 0;
        let ok6 = unsafe {
            GetPrinterW(
                handle,
                6,
                (&mut info6 as *mut PrinterInfo6) as *mut u8,
                std::mem::size_of::<PrinterInfo6>() as u32,
                &mut needed6,
            ) != 0
        };
        if attributes.is_some() || ok6 {
            result = SpoolerRead::Flags { attributes: attributes.unwrap_or(0), status: if ok6 { info6.dw_status } else { 0 } };
        }
    }
    let _ = unsafe { ClosePrinter(handle) };
    result
}

/// Checks whether the configured Windows printer exists AND is actually online
/// (not marked `WORK_OFFLINE` / `PRINTER_STATUS_OFFLINE` / `ERROR` / `NOT_AVAILABLE`).
pub fn check_printer_online(printer_name: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        // Only for shops that print straight to USB: the plugged-in USB printer is what receipts go through.
        if usb_direct_enabled() && usb_printer_present() {
            return true;
        }
        match spooler_raw_status(printer_name) {
            SpoolerRead::NotInstalled => false,
            // the queue opened but gave no state: as before, it counts as online
            SpoolerRead::NoAnswer => true,
            SpoolerRead::Flags { attributes, status } => {
                attributes & PRINTER_ATTRIBUTE_WORK_OFFLINE == 0 && !spooler_status_is_fault(status)
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = printer_name;
        false
    }
}

#[cfg(target_os = "windows")]
/// Symbolic links of the USB printer-class devices Windows knows about (`\\?\usb#vid_...#{28d78fad-...}`).
#[cfg(target_os = "windows")]
fn usb_printer_device_paths() -> Vec<String> {
    use windows::core::{w, PWSTR};
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ};

    let mut out = Vec::new();
    unsafe {
        let mut hkey = HKEY::default();
        let opened = RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            w!("SYSTEM\\CurrentControlSet\\Control\\DeviceClasses\\{28d78fad-5a12-11d1-ae5b-0000f803a8c2}"),
            0,
            KEY_READ,
            &mut hkey,
        );
        if opened != ERROR_SUCCESS {
            return out;
        }
        for index in 0..64u32 {
            let mut name = [0u16; 512];
            let mut len = name.len() as u32;
            let rc = RegEnumKeyExW(hkey, index, PWSTR(name.as_mut_ptr()), &mut len, None, PWSTR::null(), None, None);
            if rc != ERROR_SUCCESS {
                break;
            }
            let key = String::from_utf16_lossy(&name[..(len as usize).min(name.len())]);
            if let Some(rest) = key.strip_prefix("##?#") {
                out.push(format!("\\\\?\\{rest}"));
            }
        }
        let _ = RegCloseKey(hkey);
    }
    out
}

/// Opens the first USB printer that is really plugged in (stale registry entries fail to open and are skipped).
#[cfg(target_os = "windows")]
fn open_usb_printer() -> Result<windows::Win32::Foundation::HANDLE, String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};

    const GENERIC_WRITE: u32 = 0x4000_0000;
    let paths = usb_printer_device_paths();
    if paths.is_empty() {
        return Err("USB printer topilmadi".into());
    }
    let mut last = String::from("USB printer ochilmadi");
    for path in paths {
        let wide: Vec<u16> = OsStr::new(&path).encode_wide().chain(std::iter::once(0)).collect();
        let opened = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                HANDLE::default(),
            )
        };
        match opened {
            Ok(handle) => return Ok(handle),
            Err(e) => last = format!("{path}: {e}"),
        }
    }
    Err(last)
}

/// Writes the bytes straight to the USB printer, bypassing the Windows print queue.
#[cfg(target_os = "windows")]
fn send_raw_usb_direct(data: &[u8]) -> Result<u32, String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Storage::FileSystem::WriteFile;

    let handle = open_usb_printer()?;
    let mut total: u32 = 0;
    let mut result = Ok(());
    for chunk in data.chunks(16 * 1024) {
        let mut written: u32 = 0;
        let ok = unsafe { WriteFile(handle, Some(chunk), Some(&mut written), None) };
        match ok {
            Ok(()) if written as usize == chunk.len() => total += written,
            Ok(()) => {
                result = Err(format!("USB: {written}/{} bayt yozildi", chunk.len()));
                break;
            }
            Err(e) => {
                result = Err(format!("USB WriteFile: {e}"));
                break;
            }
        }
    }
    let _ = unsafe { CloseHandle(handle) };
    result.map(|()| total)
}

#[cfg(target_os = "windows")]
fn usb_printer_present() -> bool {
    use windows::Win32::Foundation::CloseHandle;
    match open_usb_printer() {
        Ok(handle) => {
            let _ = unsafe { CloseHandle(handle) };
            true
        }
        Err(_) => false,
    }
}

#[cfg(target_os = "windows")]
fn send_raw_windows(printer_name: &str, data: &[u8]) -> Result<u32, String> {
    use std::ffi::{c_void, OsStr};
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Graphics::Printing::{
        ClosePrinter, EndDocPrinter, EndPagePrinter, OpenPrinterW, StartDocPrinterW,
        StartPagePrinter, WritePrinter, DOC_INFO_1W,
    };

    let printer_wide: Vec<u16> = OsStr::new(printer_name)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut doc_name: Vec<u16> = OsStr::new("Bari Biz! Receipt")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut data_type: Vec<u16> = OsStr::new("RAW")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut handle = HANDLE::default();
    unsafe {
        OpenPrinterW(PCWSTR(printer_wide.as_ptr()), &mut handle, None)
            .map_err(|e| format!("OpenPrinterW: {e}"))?;
    }

    let mut doc_info = DOC_INFO_1W {
        pDocName: PWSTR(doc_name.as_mut_ptr()),
        pOutputFile: PWSTR::null(),
        pDatatype: PWSTR(data_type.as_mut_ptr()),
    };

    let job_id = unsafe { StartDocPrinterW(handle, 1, &mut doc_info as *mut DOC_INFO_1W as *const _) };
    if job_id == 0 {
        let _ = unsafe { ClosePrinter(handle) };
        return Err("StartDocPrinterW xatosi".into());
    }

    let page_ok = unsafe { StartPagePrinter(handle).as_bool() };
    if !page_ok {
        let _ = unsafe { EndDocPrinter(handle) };
        let _ = unsafe { ClosePrinter(handle) };
        return Err("StartPagePrinter xatosi".into());
    }

    let mut written: u32 = 0;
    let write_ok = unsafe {
        WritePrinter(
            handle,
            data.as_ptr() as *const c_void,
            data.len() as u32,
            &mut written,
        )
        .as_bool()
    };

    let _ = unsafe { EndPagePrinter(handle) };
    let _ = unsafe { EndDocPrinter(handle) };
    let _ = unsafe { ClosePrinter(handle) };

    if !write_ok {
        return Err("WritePrinter xatosi".into());
    }
    if written as usize != data.len() {
        return Err(format!("WritePrinter: {written}/{} bayt yozildi", data.len()));
    }
    Ok(written)
}

/// Native ESC/POS QR code (GS ( k), centered by the caller. Skips URLs the printer cannot hold.
fn push_qr(buf: &mut Vec<u8>, data: &str) {
    push_qr_with_module(buf, data, 0);
}

/// Same QR command with an explicit module size (dots per module, 1..=16).
fn push_qr_module(buf: &mut Vec<u8>, data: &str, module: u8) {
    push_qr_with_module(buf, data, module);
}

/// [`push_qr`] with an explicit module size in dots (1..=16); 0 = by payload length.
fn push_qr_with_module(buf: &mut Vec<u8>, data: &str, module: u8) {
    let bytes = data.as_bytes();
    if bytes.is_empty() || bytes.len() > 700 {
        return;
    }
    let len = bytes.len() + 3;
    buf.extend_from_slice(&[0x1D, 0x28, 0x6B, 0x04, 0x00, 0x31, 0x41, 0x32, 0x00]); // model 2
    // Module size shrinks with the payload so the symbol stays within a 58 mm (384 dot) receipt.
    let module = if (1..=16).contains(&module) {
        module
    } else if bytes.len() <= 150 {
        6
    } else if bytes.len() <= 350 {
        4
    } else {
        3
    };
    buf.extend_from_slice(&[0x1D, 0x28, 0x6B, 0x03, 0x00, 0x31, 0x43, module]);
    buf.extend_from_slice(&[0x1D, 0x28, 0x6B, 0x03, 0x00, 0x31, 0x45, 0x31]); // error correction M
    buf.extend_from_slice(&[0x1D, 0x28, 0x6B, (len & 0xFF) as u8, (len >> 8) as u8, 0x31, 0x50, 0x30]);
    buf.extend_from_slice(bytes);
    buf.extend_from_slice(&[0x1D, 0x28, 0x6B, 0x03, 0x00, 0x31, 0x51, 0x30]); // print
    buf.push(b'\n');
}

fn push_ascii_line(buf: &mut Vec<u8>, line: &str) {
    buf.extend_from_slice(&text_enc::encode(line));
    buf.push(b'\n');
}

fn sanitize_ascii(s: &str) -> String {
    text_enc::fold(s)
}

/// Text for a quoted TSPL string: folded to ASCII, with the characters that end or escape it removed.
fn tspl_text(s: &str) -> String {
    sanitize_ascii(s).chars().filter(|c| *c != '"' && *c != '\\').collect()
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

#[cfg(test)]
mod basket_slip_tests {
    use super::*;
    use crate::hardware::text_enc::TextEnc;

    fn lines() -> Vec<BasketSlipLine> {
        vec![
            BasketSlipLine { name: "Coca-Cola 1.5L".into(), qty_label: "2 dona".into(), unit_price: 12_000, line_total: 24_000 },
            BasketSlipLine { name: "Olma".into(), qty_label: "1,250 kg".into(), unit_price: 8_000, line_total: 10_000 },
        ]
    }

    #[test]
    fn slip_lists_goods_total_and_cuts() {
        let cfg = ReceiptConfig { encoding: TextEnc::Translit, drawer: true, ..ReceiptConfig::default() };
        let bytes = build_basket_slip_escpos("BARI BIZ!", &lines(), 34_000, "Dilnoza", "2026-12-20 14:32:00", &cfg);
        let text = String::from_utf8_lossy(&bytes).to_string();
        for want in ["TOVARLAR RO'YXATI", "Bu chek emas", "Coca-Cola 1.5L", "2 dona x 12 000", "1,250 kg x 8 000", "34 000 so'm", "Dilnoza", "To'lov uchun kassaga murojaat qiling"] {
            assert!(text.contains(want), "missing {want:?}");
        }
        assert!(bytes.ends_with(&[0x1D, 0x56, 0x42, 0x00]), "ends with the cut command");
        assert!(!bytes.windows(2).any(|w| w == [0x1B, 0x70]), "never kicks the drawer");
    }

    #[test]
    fn slip_total_matches_the_screen_with_discount_and_service_lines() {
        let cfg = ReceiptConfig { encoding: TextEnc::Translit, ..ReceiptConfig::default() };
        // 34 000 - 4 000 discount = 30 000, + 10 % service = 33 000 (what the kassa screen shows)
        let extras = BasketSlipExtras { total: 33_000, discount: 4_000, service: 3_000, service_label: "Xizmat haqi 10%".into() };
        let text = String::from_utf8_lossy(&build_basket_slip_escpos_with_extras("K", &lines(), &extras, "A", "t", &cfg)).to_string();
        for want in ["Chegirma:", "-4 000 so'm", "Xizmat haqi 10%:", "3 000 so'm", "33 000 so'm"] {
            assert!(text.contains(want), "missing {want:?}: {text}");
        }
        let plain = String::from_utf8_lossy(&build_basket_slip_escpos("K", &lines(), 34_000, "A", "t", &cfg)).to_string();
        assert!(!plain.contains("Chegirma") && !plain.contains("Xizmat haqi"), "no extras -> no extra lines");
    }

    #[test]
    fn slip_honours_paper_width() {
        let longest = |paper_mm: u32| {
            let cfg = ReceiptConfig { paper_mm, encoding: TextEnc::Translit, ..ReceiptConfig::default() };
            let b = build_basket_slip_escpos("S", &lines(), 34_000, "K", "t", &cfg);
            String::from_utf8_lossy(&b).lines().filter(|l| l.starts_with("----")).map(|l| l.trim().len()).max().unwrap_or(0)
        };
        assert_eq!(longest(58), 32);
        assert_eq!(longest(80), 42);
    }
}

#[cfg(test)]
mod fiscal_tests {
    use super::*;

    #[test]
    fn qr_command_is_emitted_only_with_fiscal_receipt() {
        let f = FiscalReceipt { sale_id: "s".into(), provider: "mock".into(), fiscal_sign: "ABC123".into(), qr_url: "https://x.invalid/q".into(), registered_at: String::new() };
        let mut with = Vec::new();
        push_qr(&mut with, &f.qr_url);
        assert!(with.windows(3).any(|w| w == [0x1D, 0x28, 0x6B]));
        let mut none = Vec::new();
        push_qr(&mut none, "");
        assert!(none.is_empty());
    }
}

#[cfg(test)]
mod encoding_tests {
    use super::*;
    use crate::hardware::text_enc::TextEnc;

    fn cfg(enc: TextEnc, drawer: bool) -> ReceiptConfig {
        ReceiptConfig { encoding: enc, drawer, ..ReceiptConfig::default() }
    }

    #[test]
    fn tagline_is_printed_only_when_set() {
        let none = build_test_receipt_escpos("Dukon", "", &cfg(TextEnc::Translit, false));
        let text = String::from_utf8_lossy(&none).to_string();
        assert!(!text.contains("SAVDO TIZIMI"));
        assert!(!text.contains("BARI BIZ"));
        let with_cfg = ReceiptConfig { tagline: "Eng arzon narxlar".into(), ..cfg(TextEnc::Translit, false) };
        let with = String::from_utf8_lossy(&build_test_receipt_escpos("Dukon", "", &with_cfg)).to_string();
        assert!(with.contains("Eng arzon narxlar"));
        let basket = String::from_utf8_lossy(&build_basket_slip_escpos("Dukon", &[], 0, "K", "t", &with_cfg)).to_string();
        assert!(basket.contains("Eng arzon narxlar"));
    }

    #[test]
    fn test_receipt_modes_and_drawer() {
        let ascii = build_test_receipt_escpos("Дўкон Қулай", "", &cfg(TextEnc::Translit, false));
        assert!(ascii.iter().all(|b| b.is_ascii()));
        assert!(!ascii.windows(3).any(|w| w == [0x1B, 0x74, 0x11]));
        assert!(!ascii.windows(2).any(|w| w == [0x1B, 0x70]));

        let ru = build_test_receipt_escpos("Дўкон", "", &cfg(TextEnc::Cp866, true));
        assert!(ru.windows(3).any(|w| w == [0x1B, 0x74, 0x11]), "code page select");
        assert!(ru.contains(&0x84), "Д in PC866");
        assert!(ru.windows(5).any(|w| w == [0x1B, 0x70, 0x00, 0x19, 0xFA]), "drawer kick");
        // after the builder returns, the thread falls back to the default mode
        assert_eq!(text_enc::fold("я"), "ya");
    }
}

#[cfg(test)]
mod safety_tests {
    use super::*;
    use crate::hardware::text_enc::TextEnc;

    #[test]
    fn tspl_fields_cannot_break_out_of_their_quotes() {
        let t = String::from_utf8(build_price_tag_tspl("Cola\"\r\nPRINT 9,9\\", "123\"\r\nCLS\r\n45", 1000, false)).unwrap();
        // exactly the commands we wrote: one CRLF per template line, nothing injected
        assert_eq!(t.matches("\r\n").count(), 8, "{t:?}");
        assert!(t.contains("\"12345\"") || t.contains("\"123CLS45\""), "{t:?}");
        assert!(!t.contains("PRINT 9,9\r\n"));
    }

    #[test]
    fn drawer_kicks_once_for_multi_copy_sale_receipts_and_never_on_reports() {
        let cfg = ReceiptConfig { drawer: true, encoding: TextEnc::Translit, ..ReceiptConfig::default() };
        let one = build_test_receipt_escpos("S", "", &cfg);
        let kicks = |b: &[u8]| b.windows(5).filter(|w| *w == DRAWER_KICK).count();
        assert_eq!(kicks(&one), 1);
        assert_eq!(kicks(&repeat_copies(one, 3)), 1, "one kick for 3 copies");
        let shift = Shift { id: "s".into(), shift_number: 1, cashier_name: "k".into(), status: "open".into(), ..Default::default() };
        assert_eq!(kicks(&build_shift_report_escpos("S", &shift, false, &cfg)), 0);
    }

    #[test]
    fn price_tag_copies_are_clamped_and_one_by_default() {
        let one = String::from_utf8(build_price_tag_tspl("Cola", "123", 1000, false)).unwrap();
        assert!(one.contains("PRINT 1,1"));
        let many = String::from_utf8(build_price_tag_tspl_copies("Cola", "123", 1000, false, 5)).unwrap();
        assert!(many.contains("PRINT 5,1"));
        assert!(String::from_utf8(build_price_tag_tspl_copies("Cola", "123", 1000, false, 0)).unwrap().contains("PRINT 1,1"));
        assert!(String::from_utf8(build_price_tag_tspl_copies("Cola", "123", 1000, false, 500)).unwrap().contains("PRINT 99,1"));
    }

    #[test]
    fn sized_price_tag_follows_size_and_options_and_cannot_be_injected() {
        let full = TagOptions::from_index(1, true, true);
        let t = String::from_utf8(build_price_tag_tspl_sized("Cola\"\r\nPRINT 9,9", "4780000000011", 12_000, false, Some((6, 72_000)), 3, full)).unwrap();
        assert!(t.starts_with("SIZE 40 mm, 30 mm\r\n"), "{t:?}");
        assert!(t.contains("Blok 6: 72 000"), "narrow 40 mm label uses the short block line: {t:?}");
        assert!(t.contains("BARCODE") && t.contains("PRINT 3,1"));
        assert!(!t.contains("\r\nPRINT 9,9"), "{t:?}");
        let bare = String::from_utf8(build_price_tag_tspl_sized("Cola", "123", 1000, true, Some((6, 6000)), 1, TagOptions::from_index(0, false, false))).unwrap();
        assert!(bare.starts_with("SIZE 30 mm, 20 mm\r\n"));
        assert!(!bare.contains("BARCODE") && !bare.contains("Blok"));
        assert!(bare.contains("so'm/kg"));
        // a single-piece product never gets a block line
        let single = String::from_utf8(build_price_tag_tspl_sized("Non", "1", 4000, false, Some((1, 4000)), 1, full)).unwrap();
        assert!(!single.contains("Blok"));
        assert!(TagOptions::from_index(9, true, true).width_mm == 58);
    }

    /// Right edge (in dots) of every TEXT and BARCODE line of a label, from the font and module widths.
    fn right_edges(tspl: &str) -> Vec<i64> {
        let mut out = Vec::new();
        for line in tspl.split("\r\n") {
            let q: Vec<&str> = line.split('"').collect();
            if line.starts_with("TEXT ") && q.len() >= 4 {
                let x: i64 = line["TEXT ".len()..].split(',').next().and_then(|v| v.parse().ok()).unwrap_or(0);
                let per_char = match q[1] {
                    "4" => 24,
                    "3" => 16,
                    _ => 12,
                };
                out.push(x + per_char * q[3].chars().count() as i64);
            } else if line.starts_with("BARCODE ") && q.len() >= 4 {
                let x: i64 = line["BARCODE ".len()..].split(',').next().and_then(|v| v.parse().ok()).unwrap_or(0);
                let narrow: i64 = q[2].split(',').nth(4).and_then(|v| v.parse().ok()).unwrap_or(2);
                let modules = if q[1] == "EAN13" {
                    95
                } else {
                    let n = q[3].len() as i64;
                    let sym = if q[3].bytes().all(|c| c.is_ascii_digit()) { n / 2 + n % 2 * 2 } else { n };
                    11 * (sym + 3) + 2
                };
                out.push(x + modules * narrow);
            }
        }
        out
    }

    #[test]
    fn every_tag_size_keeps_long_prices_blocks_and_barcodes_inside_the_label() {
        for index in 0..3 {
            let opts = TagOptions::from_index(index, true, true);
            let width = (opts.width_mm * 8) as i64;
            for (price, per_kg) in [(900, false), (12_000, false), (1_250_000, false), (125_000_000, true)] {
                for barcode in ["4780000000011", "4006381333931", "12345678", "SKU-00042-LONG-CODE", "47800000000111234"] {
                    let t = String::from_utf8(build_price_tag_tspl_sized(
                        "Coca-Cola 1.5L juda uzun nomli tovar",
                        barcode,
                        price,
                        per_kg,
                        Some((24, price * 24)),
                        1,
                        opts,
                    ))
                    .unwrap();
                    for edge in right_edges(&t) {
                        assert!(edge <= width, "size {index}, price {price}, code {barcode}: {edge} > {width}\n{t}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_valid_ean13_prints_as_ean13_and_an_invalid_one_as_code128() {
        assert!(ean13_ok("4006381333931"));
        assert!(!ean13_ok("4006381333932"));
        assert!(!ean13_ok("400638133393"));
        let ok = String::from_utf8(build_price_tag_tspl_sized("Cola", "4006381333931", 1000, false, None, 1, TagOptions::from_index(0, true, false))).unwrap();
        assert!(ok.contains("\"EAN13\""), "{ok}");
        // the printer would recompute the check digit of a wrong EAN13 and print another number: use Code 128
        let bad = String::from_utf8(build_price_tag_tspl_sized("Cola", "4780000000012", 1000, false, None, 1, TagOptions::from_index(0, true, false))).unwrap();
        assert!(bad.contains("\"128\"") && bad.contains("\"4780000000012\""), "{bad}");
    }

    #[test]
    fn the_biggest_price_font_that_fits_is_used() {
        let t = |price, idx| String::from_utf8(build_price_tag_tspl_sized("Non", "1", price, false, None, 1, TagOptions::from_index(idx, false, false))).unwrap();
        assert!(t(12_000, 1).contains("\"4\",0,1,1,\"12 000 so'm\""));
        assert!(t(1_250_000, 1).contains("\"3\",0,1,1,\"1 250 000 so'm\""));
        assert!(t(12_000, 0).contains("\"3\",0,1,1,\"12 000 so'm\""));
    }

    #[test]
    fn qr_menu_card_has_store_name_big_qr_and_hint_without_drawer_kick() {
        let mut cfg = ReceiptConfig::default();
        cfg.drawer = true;
        let url = "https://pos.baribiz.uz/menu/0123456789abcdef0123456789abcdef";
        let b = build_qr_menu_card_escpos("Oqtepa", url, &cfg);
        let text = String::from_utf8_lossy(&b);
        assert!(text.contains("Oqtepa"));
        assert!(text.contains("Menyuni ko'rish uchun skanerlang"));
        assert!(text.contains(url));
        // module size 8 for a short URL, the URL itself is the QR payload (len + 3 in pL pH)
        assert!(b.windows(8).any(|w| w == [0x1D, 0x28, 0x6B, 0x03, 0x00, 0x31, 0x43, 8]));
        let n = url.len() + 3;
        assert!(b.windows(8).any(|w| w == [0x1D, 0x28, 0x6B, (n & 0xFF) as u8, (n >> 8) as u8, 0x31, 0x50, 0x30]));
        assert!(b.windows(8).any(|w| w == [0x1D, 0x28, 0x6B, 0x03, 0x00, 0x31, 0x51, 0x30]));
        assert!(!b.ends_with(&DRAWER_KICK));
    }

    #[test]
    fn qr_table_card_has_table_name_hint_and_one_cut_per_card() {
        let mut cfg = ReceiptConfig::default();
        cfg.drawer = true;
        cfg.cut = true;
        let url = "https://pos.baribiz.uz/menu/0123456789abcdef0123456789abcdef?t=6aff9a5f93";
        let b = build_qr_table_card_escpos("Oqtepa", " 5 ", url, true, &cfg);
        let text = String::from_utf8_lossy(&b);
        assert!(text.contains("Oqtepa"));
        assert!(text.contains("STOL 5"));
        assert!(text.contains("ofitsiantni chaqirish"));
        let n = url.len() + 3;
        assert!(b.windows(8).any(|w| w == [0x1D, 0x28, 0x6B, (n & 0xFF) as u8, (n >> 8) as u8, 0x31, 0x50, 0x30]));
        // ~70 chars: 8-dot modules
        assert!(b.windows(8).any(|w| w == [0x1D, 0x28, 0x6B, 0x03, 0x00, 0x31, 0x43, 8]));
        assert!(!b.ends_with(&DRAWER_KICK));
        assert_eq!(b.windows(4).filter(|w| *w == [0x1D, 0x56, 0x42, 0x00]).count(), 1);
        let plain = build_qr_table_card_escpos("Oqtepa", "5", url, false, &cfg);
        let plain_text = String::from_utf8_lossy(&plain);
        assert!(plain_text.contains("Menyuni ko'rish uchun skanerlang"));
        assert!(!plain_text.contains("chaqirish"));
    }

    #[test]
    fn qr_stays_narrow_for_long_urls() {
        let mut b = Vec::new();
        push_qr(&mut b, &"x".repeat(300));
        assert!(b.windows(8).any(|w| w == [0x1D, 0x28, 0x6B, 0x03, 0x00, 0x31, 0x43, 4]));
    }
}

#[cfg(test)]
mod spooler_status_tests {
    use super::spooler_status_is_fault;

    #[test]
    fn paper_out_jam_door_open_and_offline_are_faults() {
        assert!(!spooler_status_is_fault(0));
        assert!(spooler_status_is_fault(0x10), "paper out");
        assert!(spooler_status_is_fault(0x8), "paper jam");
        assert!(spooler_status_is_fault(0x40), "paper problem");
        assert!(spooler_status_is_fault(0x40_0000), "door open");
        assert!(spooler_status_is_fault(0x80), "offline");
        assert!(spooler_status_is_fault(0x2), "error");
        assert!(spooler_status_is_fault(0x1000), "not available");
        // printing / busy / waiting are normal states
        assert!(!spooler_status_is_fault(0x400), "printing");
        assert!(!spooler_status_is_fault(0x200), "busy");
    }
}

#[cfg(test)]
mod refund_qr_tests {
    use super::*;
    use crate::db::sales::PaymentMethod;
    use crate::hardware::text_enc::TextEnc;

    fn sale(id: &str, is_refund: bool) -> SaleRecord {
        SaleRecord {
            exchange_id: None,
            id: id.into(),
            cafe: None,
            price_list_id: String::new(),
            price_list_name: String::new(),
            receipt_number: 7,
            shift_id: "sh".into(),
            cashier_name: "Kassir".into(),
            payment_method: PaymentMethod::Cash,
            customer_name: String::new(),
            subtotal_uzs: 12_000,
            discount_uzs: 0,
            total_uzs: 12_000,
            paid_uzs: 12_000,
            change_uzs: 0,
            cash_uzs: 12_000,
            card_uzs: 0,
            debt_uzs: 0,
            total_cost_uzs: 9_000,
            net_profit_uzs: 3_000,
            is_refund,
            created_at: "2026-12-28T10:00:00+00:00".into(),
            items: Vec::new(),
            kassa_no: 1,
        }
    }

    const ID: &str = "0192f3a4-5b6c-7d8e-9f01-23456789abcd";
    const CODE: &[u8] = b"BBCHK0192F3A45B6C7D8E9F0123456789ABCD";

    fn has(bytes: &[u8], needle: &[u8]) -> bool {
        bytes.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn sale_receipts_carry_the_refund_qr_unless_turned_off() {
        let cfg = ReceiptConfig { encoding: TextEnc::Translit, ..ReceiptConfig::default() };
        let on = build_receipt_escpos("S", "", &sale(ID, false), &cfg, None);
        assert!(has(&on, CODE), "QR data present");
        assert!(has(&on, &[0x1D, 0x28, 0x6B, 0x03, 0x00, 0x31, 0x43, 4]), "small module size");
        assert!(has(&on, b"Vozvrat uchun kod:"));
        // the cut stays the last command
        assert!(on.ends_with(&[0x1D, 0x56, 0x42, 0x00]));

        let off = build_receipt_escpos("S", "", &sale(ID, false), &ReceiptConfig { refund_qr: false, ..cfg.clone() }, None);
        assert!(!has(&off, CODE) && !has(&off, &[0x1D, 0x28, 0x6B]));
        // a refund receipt cannot be refunded again, and a non-UUID id has nothing to encode
        assert!(!has(&build_receipt_escpos("S", "", &sale(ID, true), &cfg, None), CODE));
        assert!(!has(&build_receipt_escpos("S", "", &sale("legacy-1", false), &cfg, None), &[0x1D, 0x28, 0x6B]));
    }
}

#[cfg(test)]
mod printer_status_tests {
    use super::*;

    #[test]
    fn spooler_flags_map_to_the_most_useful_message() {
        assert_eq!(status_from_spooler(0, 0), PrinterStatus::Ready);
        assert_eq!(status_from_spooler(0, 0x10), PrinterStatus::PaperOut);
        assert_eq!(status_from_spooler(0, 0x10 | 0x80), PrinterStatus::PaperOut, "paper first: the cashier can fix it");
        assert_eq!(status_from_spooler(0, 0x8), PrinterStatus::PaperProblem);
        assert_eq!(status_from_spooler(0, 0x40), PrinterStatus::PaperProblem);
        assert_eq!(status_from_spooler(0, 0x40_0000), PrinterStatus::CoverOpen);
        assert_eq!(status_from_spooler(0, 0x80), PrinterStatus::Offline);
        assert_eq!(status_from_spooler(0, 0x1000), PrinterStatus::Offline);
        assert_eq!(status_from_spooler(0x400, 0), PrinterStatus::Offline, "WORK_OFFLINE attribute");
        assert_eq!(status_from_spooler(0, 0x1), PrinterStatus::Paused);
        assert_eq!(status_from_spooler(0, 0x2), PrinterStatus::Error);
        assert_eq!(status_from_spooler(0, 0x10_0000), PrinterStatus::Error);
        // printing / busy / other attributes are normal
        assert_eq!(status_from_spooler(0x40, 0x400 | 0x200), PrinterStatus::Ready);
    }

    #[test]
    fn messages_are_uzbek_and_only_for_faults() {
        assert_eq!(PrinterStatus::PaperOut.message(), Some("Printerda qog'oz tugadi"));
        assert_eq!(PrinterStatus::Offline.message(), Some("Printer o'chiq yoki ulanmagan"));
        assert_eq!(PrinterStatus::Ready.message(), None);
        assert_eq!(PrinterStatus::Unknown.message(), None);
        assert!(!PrinterStatus::Unknown.is_fault());
        for s in [PrinterStatus::PaperProblem, PrinterStatus::CoverOpen, PrinterStatus::Paused, PrinterStatus::Error, PrinterStatus::NotFound] {
            assert!(s.is_fault(), "{s:?}");
        }
        assert_eq!(with_status_note(PrinterStatus::PaperOut, "Xprinter ga yuborildi".into()), "Printerda qog'oz tugadi. Xprinter ga yuborildi");
        assert_eq!(with_status_note(PrinterStatus::Ready, "ok".into()), "ok");
    }

    #[test]
    fn the_mock_printer_outside_windows_reports_ready() {
        if cfg!(not(target_os = "windows")) {
            assert_eq!(spooler_status("XP-80C"), PrinterStatus::Ready);
            let out = send_raw_to_printer_as("XP-80C", b"x", PrintKind::Test);
            assert_eq!(out.status, PrinterStatus::Ready);
        }
    }
}
