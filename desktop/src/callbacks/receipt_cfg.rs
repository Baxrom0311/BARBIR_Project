//! Receipt (chek) settings: load into the UI, save, and the "Test chek" print.
#![allow(unused_imports)]
use crate::hardware::printer::{build_test_receipt_escpos, repeat_copies};
use crate::hardware::receipt_config::ReceiptConfig;
use crate::*;

fn printer_name(db: &Database) -> String {
    db.get_setting("printer_name").ok().flatten().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "XP-80C".into())
}

/// Refreshes the read-only shop profile line (profile is set by the vendor via the license token).
pub(crate) fn refresh_profile_summary(ui: &MainWindow, db: &Database) {
    ui.global::<ReceiptCfg>().set_profile_summary(crate::profile::ShopProfile::load(db).settings_summary(db).into());
}

pub(crate) fn load_into_ui(ui: &MainWindow, db: &Database) {
    let cfg = ReceiptConfig::load(db);
    let g = ui.global::<ReceiptCfg>();
    g.set_paper(cfg.paper_mm.to_string().into());
    g.set_footer(cfg.footer.into());
    g.set_address(cfg.address.into());
    g.set_tagline(cfg.tagline.into());
    g.set_copies(cfg.copies.to_string().into());
    g.set_cut(cfg.cut);
    g.set_encoding(cfg.encoding.as_setting().into());
    g.set_drawer(cfg.drawer);
    g.set_auto_print(cfg.auto_print);
    g.set_scale_barcodes(db.scale_barcodes_enabled());
    g.set_blind_z(db.z_blind_close_enabled());
    g.set_kassa_no(cfg.kassa_no as i32);
    g.set_refund_qr(cfg.refund_qr);
    g.set_status_check(crate::hardware::printer_health::status_check_from_setting(
        db.get_setting(crate::hardware::printer_health::SETTING_STATUS_CHECK).ok().flatten().as_deref(),
    ));
    g.set_printer(printer_name(db).into());
    refresh_profile_summary(ui, db);
}

/// Fills the "Chop etish jurnali" list (newest job first).
pub(crate) fn refresh_print_log(ui: &MainWindow) {
    let rows: Vec<PrintLogRow> = crate::hardware::print_log::entries_newest_first()
        .into_iter()
        .map(|e| PrintLogRow {
            time: format_tashkent_time(&e.at, false).into(),
            kind: e.kind.label().into(),
            result: e.result.label().into(),
            detail: e.detail.into(),
            tone: e.result.tone(),
        })
        .collect();
    ui.global::<ReceiptCfg>().set_print_log(ModelRc::new(VecModel::from(rows)));
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    load_into_ui(ui, &state.borrow().db);

    {
        let ui_weak = ui.as_weak();
        ui.global::<ReceiptCfg>().on_refresh_print_log(move || {
            if let Some(ui) = ui_weak.upgrade() {
                refresh_print_log(&ui);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.global::<ReceiptCfg>().on_save(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let g = ui.global::<ReceiptCfg>();
            let st = st_rc.borrow();
            let result = ReceiptConfig::validate(
                g.get_paper().as_str(),
                g.get_footer().as_str(),
                g.get_address().as_str(),
                g.get_copies().as_str(),
                g.get_cut(),
                g.get_encoding().as_str(),
                g.get_drawer(),
                g.get_auto_print(),
            )
            .and_then(|cfg| cfg.with_kassa_no(i64::from(g.get_kassa_no())))
            .and_then(|cfg| {
                let printer = crate::hardware::receipt_config::validate_printer_name(g.get_printer().as_str())?;
                cfg.store(&st.db, Some(&printer))
            });
            match result {
                Ok(_) => {
                    if let Err(err) = st.db.set_setting("scale_barcodes", if g.get_scale_barcodes() { "true" } else { "false" }) {
                        g.set_status_error(true);
                        g.set_status(format!("Tarozi sozlamasi saqlanmadi: {err}").into());
                        return;
                    }
                    if let Err(err) = st.db.set_z_blind_close(g.get_blind_z()) {
                        g.set_status_error(true);
                        g.set_status(format!("Ko'r sanash sozlamasi saqlanmadi: {err}").into());
                        return;
                    }
                    let refund_qr = if g.get_refund_qr() { "true" } else { "false" };
                    if let Err(err) = st.db.set_setting(crate::hardware::receipt_config::KEY_REFUND_QR, refund_qr) {
                        g.set_status_error(true);
                        g.set_status(format!("Vozvrat QR sozlamasi saqlanmadi: {err}").into());
                        return;
                    }
                    let status_check = g.get_status_check();
                    let value = if status_check { "true" } else { "false" };
                    if let Err(err) = st.db.set_setting(crate::hardware::printer_health::SETTING_STATUS_CHECK, value) {
                        g.set_status_error(true);
                        g.set_status(format!("Printer holati sozlamasi saqlanmadi: {err}").into());
                        return;
                    }
                    crate::hardware::printer_health::set_status_check(status_check);
                    g.set_status_error(false);
                    g.set_status("Chek sozlamalari saqlandi".into());
                }
                Err(msg) => {
                    g.set_status_error(true);
                    g.set_status(msg.into());
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.global::<ReceiptCfg>().on_refresh_printers(move || {
            let ui_weak = ui_weak.clone();
            std::thread::spawn(move || {
                let names = crate::hardware::printer::list_printers();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_weak.upgrade() {
                        let g = ui.global::<ReceiptCfg>();
                        g.set_status_error(names.is_empty());
                        g.set_status(if names.is_empty() { "O'rnatilgan printer topilmadi".into() } else { format!("{} ta printer topildi", names.len()).into() });
                        let rows: Vec<SharedString> = names.into_iter().map(Into::into).collect();
                        g.set_printers(ModelRc::new(VecModel::from(rows)));
                    }
                });
            });
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.global::<ReceiptCfg>().on_print_test(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let g = ui.global::<ReceiptCfg>();
            let st = st_rc.borrow();
            // Preview what is on screen WITHOUT saving it: validate only, nothing is written.
            let cfg = match ReceiptConfig::validate(
                g.get_paper().as_str(),
                g.get_footer().as_str(),
                g.get_address().as_str(),
                g.get_copies().as_str(),
                g.get_cut(),
                g.get_encoding().as_str(),
                g.get_drawer(),
                g.get_auto_print(),
            ) {
                Ok(c) => c,
                Err(msg) => {
                    g.set_status_error(true);
                    g.set_status(msg.into());
                    return;
                }
            };
            let printer_name = match crate::hardware::receipt_config::validate_printer_name(g.get_printer().as_str()) {
                Ok(n) => n,
                Err(msg) => {
                    g.set_status_error(true);
                    g.set_status(msg.into());
                    return;
                }
            };
            let store_name = st.db.get_setting("store_name").ok().flatten().unwrap_or_else(|| "Bari Biz!".into());
            let store_phone = st.db.receipt_phone();
            let bytes = repeat_copies(build_test_receipt_escpos(&store_name, &store_phone, &cfg), cfg.copies);
            let ui_weak2 = ui.as_weak();
            g.set_status_error(false);
            g.set_status(format!("Test chek yuborilmoqda ({printer_name})...").into());
            std::thread::spawn(move || {
                let res = crate::hardware::printer::send_raw_to_printer_as(&printer_name, &bytes, crate::hardware::printer::PrintKind::Test);
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_weak2.upgrade() {
                        let g = ui.global::<ReceiptCfg>();
                        let failed = !res.sent_to_hardware || res.status.is_fault();
                        g.set_status_error(failed);
                        let msg = match res.status.message() {
                            Some(note) if res.sent_to_hardware => format!("{note}: test chek chiqmagan bo'lishi mumkin"),
                            Some(note) => format!("{note} — chek chiqmadi"),
                            None if res.sent_to_hardware => "Test chek printerdan chiqarildi".to_string(),
                            None => "Printer ulanmagan yoki nomi noto'g'ri — chek chiqmadi".to_string(),
                        };
                        g.set_status(msg.clone().into());
                        // also as a toast: the test can be started from the start card, away from this text
                        ui.set_toast_is_error(failed);
                        ui.set_toast_message(msg.into());
                        refresh_print_log(&ui);
                    }
                });
            });
        });
    }
}
