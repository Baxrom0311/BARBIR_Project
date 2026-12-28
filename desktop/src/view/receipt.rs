//! Extracted from main.rs (pure move, no behaviour change).
#![allow(unused_imports)]
use crate::*;

/// Longest wait for a print thread before the receipt chip gives up and shows an error.
const PRINT_TIMEOUT_SECS: u64 = 20;

/// Id of the newest print job: a job that is no longer the newest cannot reach the chip any more, so it reports a
/// failure through its own toast.
static PRINT_JOB_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// What one print job tells the cashier.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrintReport {
    /// `true` only when the bytes really went to the printer by the normal path.
    pub(crate) ok: bool,
    pub(crate) message: String,
}

/// Turns the printer's answer into the text for the cashier. A USB-direct failure that fell back to the Windows queue
/// is never reported as plain success: the queue may be a dead end, so the cashier must check the paper.
pub(crate) fn print_report(res: &crate::hardware::printer::PrintOutcome, ok_msg: String, saved_msg: String) -> PrintReport {
    // The printer said what is wrong (paper out, off, cover open...): tell the cashier that, in plain words.
    if let Some(note) = res.status.message() {
        let message = if res.sent_to_hardware {
            format!("{note}: chek chiqmagan bo'lishi mumkin, tuzatib qayta chop eting")
        } else {
            format!("{note}. {saved_msg}")
        };
        return PrintReport { ok: false, message };
    }
    if res.sent_to_hardware && !res.fallback_used {
        PrintReport { ok: true, message: ok_msg }
    } else if res.sent_to_hardware {
        PrintReport {
            ok: false,
            message: "USB ishlamadi, chek Windows navbatiga yuborildi: chiqmasligi mumkin, qog'ozni tekshiring".to_string(),
        }
    } else {
        PrintReport { ok: false, message: saved_msg }
    }
}

/// `true` (with an error toast) while a receipt is still being printed: a second tap must not print it twice.
pub(crate) fn print_busy(ui: &MainWindow, state: &mut AppState) -> bool {
    if ui.get_receipt_print_state() == 1 {
        set_toast(ui, state, "Chek chiqmoqda, biroz kuting", true);
        return true;
    }
    false
}

/// Called by the print thread when it is done: stores the result for this job's own status timer and, when a newer
/// job has taken over the chip, shows a failure as an error toast instead of losing it.
fn finish_print_job(
    job_id: u64,
    report: PrintReport,
    slot: Arc<std::sync::Mutex<Option<PrintReport>>>,
    ui_weak: slint::Weak<MainWindow>,
) {
    let superseded = PRINT_JOB_SEQ.load(std::sync::atomic::Ordering::SeqCst) != job_id;
    if superseded && !report.ok {
        let msg = report.message.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_toast_is_error(true);
                ui.set_toast_sticky(true);
                ui.set_toast_message(msg.into());
            }
        });
    }
    if let Ok(mut guard) = slot.lock() {
        *guard = Some(report);
    }
}

/// A finished print job tells the cashier. A failure is a red toast that stays until tapped, and when it was the
/// receipt on the change card, that card shows "Chek chop etilmadi" with a retry button.
fn show_print_result(ui: &MainWindow, ok: bool, message: String, sale_id: &Option<String>) {
    ui.set_toast_is_error(!ok);
    ui.set_toast_sticky(!ok);
    ui.set_toast_message(message.into());
    if let Some(id) = sale_id {
        if ui.get_done_sale_id().as_str() == id.as_str() {
            ui.set_done_print_failed(!ok);
        }
    }
}

/// Starts the paper-feed animation and watches this job's own result slot (with a timeout). `sale_id` is the receipt
/// being printed (None for a shift report).
fn start_print_status_timer(
    ui: &MainWindow,
    state: &AppState,
    slot: Arc<std::sync::Mutex<Option<PrintReport>>>,
    sale_id: Option<String>,
) {
    ui.set_receipt_feed_progress(0.08);
    ui.set_receipt_print_state(1); // "CHEK CHIQYAPTI..."
    let ui_weak = ui.as_weak();
    let timer_ref = Rc::clone(&state.receipt_timer);
    let started = Instant::now();
    state.receipt_timer.start(TimerMode::Repeated, Duration::from_millis(32), move || {
        let Some(ui) = ui_weak.upgrade() else {
            timer_ref.stop();
            return;
        };
        if ui.get_receipt_print_state() != 1 {
            timer_ref.stop();
            return;
        }
        let cur = ui.get_receipt_feed_progress();
        if cur < 1.0 {
            ui.set_receipt_feed_progress((cur + 0.065).min(1.0));
        } else if let Some(report) = slot.lock().ok().and_then(|mut g| g.take()) {
            ui.set_receipt_print_state(if report.ok { 2 } else { 3 });
            show_print_result(&ui, report.ok, report.message, &sale_id);
            timer_ref.stop();
        } else if started.elapsed() >= Duration::from_secs(PRINT_TIMEOUT_SECS) {
            ui.set_receipt_print_state(3);
            show_print_result(&ui, false, "Printer javob bermadi: chek chiqmagan bo'lishi mumkin".to_string(), &sale_id);
            timer_ref.stop();
        }
    });
}

pub(crate) fn populate_receipt_preview(ui: &MainWindow, store_name: &str, store_phone: &str, sale: &SaleRecord, kassa_no: i64) {
    let number = sale.display_number(kassa_no);
    let title = if sale.is_refund {
        format!("VOZVRAT CHEKI {number}")
    } else {
        format!("SAVDO CHEKI {number}")
    };
    let date_clean = format_tashkent_time(&sale.created_at, false);

    let lines: Vec<ReceiptLineRow> = sale
        .items
        .iter()
        .enumerate()
        .map(|(idx, item)| {
            let marking = item
                .marking_code
                .as_deref()
                .map(|c| c.chars().take(22).collect::<String>())
                .unwrap_or_default();
            ReceiptLineRow {
                name: item.product_name.clone().into(),
                qty_price_text: match item.discount_label() {
                    Some(d) => format!("{} · {d}", item.qty_price_label()),
                    None => item.qty_price_label(),
                }
                .into(),
                total_text: format_uzs(item.line_total).into(),
                marking_text: marking.into(),
                components: component_rows(sale, idx, &item.product_id),
            }
        })
        .collect();

    ui.set_receipt_has_data(true);
    ui.set_receipt_store_name(store_name.to_uppercase().into());
    ui.set_receipt_store_phone(store_phone.into());
    ui.set_receipt_title(title.into());
    ui.set_receipt_date(date_clean.into());
    ui.set_receipt_cashier(sale.cashier_name.clone().into());
    ui.set_receipt_payment(sale.payment_summary().into());
    // Ulgurji narx ro'yxati chekda mijoz qatorida ko'rinadi ("Karim · Narx: Ulgurji").
    ui.set_receipt_customer(
        match (sale.customer_name.is_empty(), sale.price_list_name.is_empty()) {
            (_, true) => sale.customer_name.clone(),
            (true, false) => format!("Narx: {}", sale.price_list_name),
            (false, false) => format!("{} · Narx: {}", sale.customer_name, sale.price_list_name),
        }
        .into(),
    );
    ui.set_receipt_lines(ModelRc::new(VecModel::from(lines)));
    ui.set_receipt_subtotal(format!("{} so'm", format_uzs(sale.subtotal_uzs)).into());
    ui.set_receipt_discount(
        if sale.discount_uzs > 0 {
            format!("-{} so'm", format_uzs(sale.discount_uzs))
        } else {
            String::new()
        }
        .into(),
    );
    ui.set_receipt_total(format!("{} so'm", format_uzs(sale.total_uzs)).into());
    ui.set_receipt_paid(format!("{} so'm", format_uzs(sale.paid_uzs)).into());
    ui.set_receipt_change(
        if sale.change_uzs > 0 {
            format!("{} so'm", format_uzs(sale.change_uzs))
        } else {
            String::new()
        }
        .into(),
    );
    ui.set_receipt_is_refund(sale.is_refund);
    // Kafe: "BUYURTMA #N", buyurtma turi va "Xizmat haqi N%" (bosma chek bilan bir xil); do'kon chekida bo'sh.
    crate::callbacks::cafe::fill_receipt_preview(ui, Some(sale));
}

/// Combo components of sale item `idx` for an on-screen receipt (empty model for shops / other lines).
pub(crate) fn component_rows(sale: &SaleRecord, idx: usize, product_id: &str) -> ModelRc<SharedString> {
    let rows = crate::cafe::combos::screen_component_lines(crate::cafe::combos::sale_item_components(sale.cafe.as_ref(), idx, product_id));
    if rows.is_empty() {
        return ModelRc::default();
    }
    ModelRc::new(VecModel::from(rows.into_iter().map(SharedString::from).collect::<Vec<_>>()))
}

/// Called right after a sale: fiscalizes it (even if it is never printed), shows the receipt in the
/// preview panel and prints only when "Avtomatik" is on; otherwise the cashier presses "Chop".
pub(crate) fn finish_sale_receipt(ui: &MainWindow, state: &mut AppState, sale: SaleRecord) {
    if std::mem::take(&mut state.no_receipt) {
        // The customer did not want a receipt: nothing is printed, the sale is stored and reported as usual.
        ui.set_no_receipt(false);
        let db = state.db.clone();
        let fiscal_sale = sale.clone();
        std::thread::spawn(move || {
            let _ = crate::fiscal::register_sale(&db, &fiscal_sale);
        });
        state.last_printed_sale = Some(sale);
        state.last_printed_shift = None;
        set_toast(ui, state, "Sotuv saqlandi (chek chop etilmadi)", false);
        return;
    }
    if crate::hardware::receipt_config::ReceiptConfig::load(&state.db).auto_print {
        // The print thread fiscalizes and prints in one go.
        start_synchronized_receipt_print(ui, state, sale);
        return;
    }
    // A real provider is a network call: never run it on the UI thread. Offline it simply stays queued.
    {
        let db = state.db.clone();
        let sale = sale.clone();
        std::thread::spawn(move || {
            let _ = crate::fiscal::register_sale(&db, &sale);
        });
    }
    let store_name = state
        .db
        .get_setting("store_name")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "BARI BIZ!".to_string());
    let store_phone = state.db.get_setting("owner_phone").ok().flatten().unwrap_or_default();
    populate_receipt_preview(ui, &store_name, &store_phone, &sale, state.db.kassa_no());
    state.last_printed_sale = Some(sale);
    state.last_printed_shift = None;
    ui.set_receipt_print_state(0);
    set_toast(ui, state, "Chek tayyor — «Chop» tugmasini bosing", false);
}

pub(crate) fn start_synchronized_receipt_print(
    ui: &MainWindow,
    state: &mut AppState,
    sale: SaleRecord,
) {
    let store_name = state
        .db
        .get_setting("store_name")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "BARI BIZ!".to_string());
    let store_phone = state
        .db
        .get_setting("owner_phone")
        .ok()
        .flatten()
        .unwrap_or_default();
    let printer_name = state
        .db
        .get_setting("printer_name")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "XP-80C".to_string());

    populate_receipt_preview(ui, &store_name, &store_phone, &sale, state.db.kassa_no());
    state.last_printed_sale = Some(sale.clone());
    state.last_printed_shift = None;

    let job_id = PRINT_JOB_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    let slot: Arc<std::sync::Mutex<Option<PrintReport>>> = Arc::new(std::sync::Mutex::new(None));
    start_print_status_timer(ui, state, Arc::clone(&slot), Some(sale.id.clone()));
    let ui_bg = ui.as_weak();

    let receipt_cfg = crate::hardware::receipt_config::ReceiptConfig::load(&state.db);
    let db = state.db.clone();
    let receipt_num = sale.display_number(receipt_cfg.kassa_no);
    let total_uzs = sale.total_uzs;
    let change_uzs = sale.change_uzs;

    std::thread::spawn(move || {
        // Fiscalize off the UI thread (idempotent: reprints get the stored receipt back).
        let fiscal = crate::fiscal::register_sale(&db, &sale);
        let escpos_bytes = crate::hardware::printer::repeat_copies(
            build_receipt_escpos(&store_name, &store_phone, &sale, &receipt_cfg, fiscal.as_ref()),
            receipt_cfg.copies,
        );
        let res = crate::hardware::printer::send_raw_to_printer_as(&printer_name, &escpos_bytes, crate::hardware::printer::PrintKind::Chek);
        let ok_msg = format!(
            "Chek {} chiqarildi! Jami: {} so'm | Qaytim: {} so'm",
            receipt_num,
            format_uzs(total_uzs),
            format_uzs(change_uzs)
        );
        let saved_msg = format!("Chek {} saqlandi ({} so'm). Printer ulanmagan.", receipt_num, format_uzs(total_uzs));
        finish_print_job(job_id, print_report(&res, ok_msg, saved_msg), slot, ui_bg);
    });
}

pub(crate) fn populate_shift_report_preview(
    ui: &MainWindow,
    store_name: &str,
    store_phone: &str,
    shift: &crate::db::sales::Shift,
    is_z_report: bool,
) {
    let title = if is_z_report {
        format!("Z-HISOBOT (SMENA #{} YOPILDI)", shift.shift_number)
    } else {
        format!("X-HISOBOT (JORIY SMENA #{})", shift.shift_number)
    };
    let date_clean = if let Some(ref closed) = shift.closed_at {
        format_tashkent_time(closed, false)
    } else {
        format_tashkent_time(&db::now_iso(), false)
    };
    let grand = shift.totals().net_revenue;

    let mut lines: Vec<ReceiptLineRow> = vec![
        ReceiptLineRow {
            name: "Smena ochilgan vaqt".into(),
            qty_price_text: format_tashkent_time(&shift.opened_at, false).into(),
            total_text: format!("{} chek", shift.total_sales_count).into(),
            marking_text: "".into(),
            components: ModelRc::default(),
        },
        ReceiptLineRow {
            name: "Naqd sotuv".into(),
            qty_price_text: "Kassa naqd tushumi".into(),
            total_text: format!("{} so'm", format_uzs(shift.total_cash_sales)).into(),
            marking_text: "".into(),
            components: ModelRc::default(),
        },
        ReceiptLineRow {
            name: "Karta / QR sotuv".into(),
            qty_price_text: "Terminal / o'tkazma".into(),
            total_text: format!("{} so'm", format_uzs(shift.total_card_sales)).into(),
            marking_text: "".into(),
            components: ModelRc::default(),
        },
        ReceiptLineRow {
            name: "Nasiya (Qarzga sotuv)".into(),
            qty_price_text: "Mijozlar qarzi".into(),
            total_text: format!("{} so'm", format_uzs(shift.total_debt_sales)).into(),
            marking_text: "".into(),
            components: ModelRc::default(),
        },
        ReceiptLineRow {
            name: "Vozvrat (Qaytarilgan)".into(),
            qty_price_text: "Chek qaytarishlar".into(),
            total_text: format!("-{} so'm", format_uzs(shift.total_refunds)).into(),
            marking_text: "".into(),
            components: ModelRc::default(),
        },
        ReceiptLineRow {
            name: "Kassadagi kutilgan naqd".into(),
            qty_price_text: format!("Boshlang'ich: {}", format_uzs(shift.opening_cash)).into(),
            total_text: format!("{} so'm", format_uzs(shift.expected_cash)).into(),
            marking_text: "".into(),
            components: ModelRc::default(),
        },
    ];
    if let Some(actual) = shift.actual_cash {
        let diff = shift.cash_diff.unwrap_or(actual - shift.expected_cash);
        let diff_str = if diff > 0 {
            format!("+{} so'm", format_uzs(diff))
        } else if diff < 0 {
            format!("-{} so'm", format_uzs(-diff))
        } else {
            "0 so'm".to_string()
        };
        lines.push(ReceiptLineRow {
            name: "Haqiqiy sanalgan naqd".into(),
            qty_price_text: format!("Kassa farqi: {diff_str}").into(),
            total_text: format!("{} so'm", format_uzs(actual)).into(),
            marking_text: "".into(),
            components: ModelRc::default(),
        });
    }

    ui.set_receipt_has_data(true);
    ui.set_receipt_store_name(store_name.to_uppercase().into());
    ui.set_receipt_store_phone(store_phone.into());
    ui.set_receipt_title(title.into());
    ui.set_receipt_date(date_clean.into());
    ui.set_receipt_cashier(shift.cashier_name.clone().into());
    ui.set_receipt_payment(if is_z_report { "Z-Hisobot" } else { "X-Hisobot" }.into());
    ui.set_receipt_customer("".into());
    ui.set_receipt_lines(ModelRc::new(VecModel::from(lines)));
    ui.set_receipt_subtotal(format!("{} so'm", format_uzs(grand)).into());
    ui.set_receipt_discount("".into());
    ui.set_receipt_total(format!("{} so'm", format_uzs(grand)).into());
    ui.set_receipt_paid(format!("{} so'm", format_uzs(shift.actual_cash.unwrap_or(shift.expected_cash))).into());
    ui.set_receipt_change("".into());
    ui.set_receipt_is_refund(is_z_report);
    crate::callbacks::cafe::fill_receipt_preview(ui, None);
}

pub(crate) fn start_synchronized_shift_report_print(
    ui: &MainWindow,
    state: &mut AppState,
    shift: crate::db::sales::Shift,
    is_z_report: bool,
    extra_note: Option<String>,
) {
    let store_name = state
        .db
        .get_setting("store_name")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "BARI BIZ!".to_string());
    let store_phone = state
        .db
        .get_setting("owner_phone")
        .ok()
        .flatten()
        .unwrap_or_default();
    let printer_name = state
        .db
        .get_setting("printer_name")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "XP-80C".to_string());

    populate_shift_report_preview(ui, &store_name, &store_phone, &shift, is_z_report);
    state.last_printed_sale = None;
    state.last_printed_shift = Some((shift.clone(), is_z_report));
    ui.set_receipt_modal_open(true);

    let job_id = PRINT_JOB_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    let slot: Arc<std::sync::Mutex<Option<PrintReport>>> = Arc::new(std::sync::Mutex::new(None));
    start_print_status_timer(ui, state, Arc::clone(&slot), None);
    let ui_bg = ui.as_weak();

    let receipt_cfg = crate::hardware::receipt_config::ReceiptConfig::load(&state.db);
    // Kafe yetkazish: kuryerlar bo'yicha blok (do'konda / yetkazmasiz bo'sh -> hisobot o'zgarmaydi).
    let mut delivery_lines = crate::cafe::delivery::print_lines(&state.db, &shift.id);
    // Almashtirishlar (bo'lmasa bo'sh).
    delivery_lines.extend(state.db.shift_exchange_print_lines(&shift.id));
    let escpos_bytes = build_shift_report_escpos_with_extra(
        &store_name,
        &shift,
        is_z_report,
        &receipt_cfg,
        &delivery_lines,
    );
    let shift_num = shift.shift_number;
    let label = if is_z_report { "Z-Hisobot" } else { "X-Hisobot" };

    let kind = if is_z_report { crate::hardware::printer::PrintKind::ZHisobot } else { crate::hardware::printer::PrintKind::XHisobot };

    std::thread::spawn(move || {
        let res = crate::hardware::printer::send_raw_to_printer_as(&printer_name, &escpos_bytes, kind);
        let suffix = extra_note
            .map(|n| format!(" | {n}"))
            .unwrap_or_default();
        let ok_msg = format!("{label} (Smena #{shift_num}) printerdan chiqarildi{suffix}");
        let saved_msg = format!("{label} (Smena #{shift_num}) tayyor. Printer ulanmagan.{suffix}");
        finish_print_job(job_id, print_report(&res, ok_msg, saved_msg), slot, ui_bg);
    });
}

#[cfg(test)]
mod print_report_tests {
    use super::*;
    use crate::hardware::printer::{PrintOutcome, PrinterStatus};

    fn outcome(sent: bool, fallback: bool) -> PrintOutcome {
        PrintOutcome { sent_to_hardware: sent, fallback_used: fallback, message: String::new(), status: PrinterStatus::Ready }
    }

    #[test]
    fn a_printer_fault_is_told_in_plain_words_even_when_the_job_was_sent() {
        let sent = PrintOutcome { status: PrinterStatus::PaperOut, ..outcome(true, false) };
        let r = print_report(&sent, "chiqdi".into(), "saqlandi".into());
        assert!(!r.ok);
        assert!(r.message.starts_with("Printerda qog'oz tugadi"), "{}", r.message);
        let off = PrintOutcome { status: PrinterStatus::Offline, ..outcome(false, false) };
        let r = print_report(&off, "chiqdi".into(), "Chek K1-0007 saqlandi".into());
        assert_eq!(r.message, "Printer o'chiq yoki ulanmagan. Chek K1-0007 saqlandi");
    }

    #[test]
    fn plain_success_is_ok() {
        let r = print_report(&outcome(true, false), "chiqdi".into(), "saqlandi".into());
        assert!(r.ok);
        assert_eq!(r.message, "chiqdi");
    }

    #[test]
    fn a_usb_fallback_is_never_plain_success() {
        let r = print_report(&outcome(true, true), "chiqdi".into(), "saqlandi".into());
        assert!(!r.ok);
        assert!(r.message.contains("USB ishlamadi"), "{}", r.message);
        assert!(r.message.contains("Windows navbati"), "{}", r.message);
    }

    #[test]
    fn a_failure_is_not_ok_and_keeps_the_saved_text() {
        let r = print_report(&outcome(false, false), "chiqdi".into(), "saqlandi".into());
        assert!(!r.ok);
        assert_eq!(r.message, "saqlandi");
    }
}
