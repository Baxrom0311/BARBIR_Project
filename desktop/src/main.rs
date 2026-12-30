#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod applog;
mod backup;
mod cafe;
mod calculator;
mod customer_display;
mod db;
mod fsutil;
mod startup;
mod diagnostics;
mod hardware;
mod pairing;
mod timers;
mod license;
mod modules;
mod fiscal;
mod profile;
mod sync;
mod updater;
mod validation;
mod weight;
mod wholesale;
mod app_state;
mod assistant;
mod bootstrap;
mod responsive;
#[cfg(debug_assertions)]
mod dev_preview;
mod callbacks;
mod cart_audit;
mod device_onboarding;
mod cart_logic;
mod view;

use crate::db::intake::IntakeInput;
use crate::db::products::{Product, ProductFilter, UpsertProductInput};
use crate::db::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod, SaleRecord};
use crate::db::{format_stock_packs, format_tashkent_time, format_uzs, Database};
use crate::hardware::keyboard::{
    disable_edge_gestures_for_current_app, enforce_frameless_window_for_current_app,
    kick_keyboard_guard, send_backspace, send_enter, send_select_all_and_delete, send_unicode_text,
    spawn_keyboard_guard,
};
use crate::hardware::printer::{
    build_price_tag_tspl, build_receipt_escpos, build_shift_report_escpos_with_extra, check_printer_online,
    send_raw_to_printer,
};
use crate::hardware::scanner::{list_serial_scanner_ports, parse_scanner_input};
use crate::sync::worker::{spawn_sync_worker, SyncState};
use crate::updater::{
    download_and_install_update, spawn_update_checker, startup_update_check, UpdaterState,
};
use app_state::*;
use bootstrap::*;
use cart_logic::*;
use view::*;
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{error, info};

slint::include_modules!();

fn main() {
    crate::sync::telemetry::mark_process_start();
    let data_dir = resolve_permanent_data_dir();
    // Release builds have no console: everything `tracing` prints goes to logs/baribiz.log (5 files of 2 MB).
    applog::init(&data_dir);
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_ansi(false)
        .with_writer(applog::LogWriter)
        .init();

    // A crash-looping fresh update is rolled back to BariBiz_prev.exe here (before anything else can fail).
    if startup_update_check() {
        return;
    }

    // One process per data folder: a second launch exits quietly. It waits a little first, because right after an
    // update the old process may still be shutting down.
    let Some(_single_instance) = startup::acquire_with_retry(&data_dir, Duration::from_secs(12)) else {
        info!("Bari Biz! allaqachon ishlayapti — ikkinchi nusxa yopildi");
        return;
    };


    let db_path = data_dir.join("baribiz.db");
    license::set_data_dir(data_dir.clone());

    // `seed_demo.flag` in the data folder: fill the shop with demo data once (and remove the flag).
    let demo_flag = data_dir.join("seed_demo.flag");
    let want_demo = demo_flag.exists();

    // Opens the database; when it is damaged a native Uzbek dialog offers the newest valid backup (after confirmation).
    let Some(opened) = startup::open_or_recover(&data_dir, &db_path) else {
        return;
    };
    let startup::Opened { db, restored, integrity_ok } = opened;
    // After a restore (or on a database that is younger than the server history) this kassa's own events are pulled
    // back from the server once. A normal run is unchanged.
    // Last startup `quick_check` result, reported in the heartbeat.
    let _ = db.set_setting("quick_check_ok", if integrity_ok { "1" } else { "0" });
    if restored {
        let _ = db.begin_own_recovery();
    } else {
        let _ = db.arm_own_recovery_if_young();
    }
    // A young database bootstraps from the server's restore snapshot (no replay of the whole log from seq 0, so the
    // server may prune old log rows). Evaluated once per database; an existing install keeps its incremental pull.
    let _ = db.arm_snapshot_bootstrap_if_young();
    // Daily-ish housekeeping of the backup folders, then the 4-hourly backup timer.
    backup::prune_dir(&data_dir.join("backups"));
    if let Some(dir2) = db.get_setting(backup::SETTING_BACKUP_DIR2).ok().flatten().filter(|d| !d.trim().is_empty()) {
        backup::prune_dir(std::path::Path::new(dir2.trim()));
    }
    backup::spawn_periodic(db.clone(), data_dir.join("backups"), data_dir.clone());

    // Install offline panic hook & import any prior crash reports so they ship automatically when online
    let boot_device_id = db
        .get_setting("device_id")
        .ok()
        .flatten()
        .unwrap_or_else(|| "pos-terminal-1".to_string());
    let boot_store_name = db
        .get_setting("store_name")
        .ok()
        .flatten()
        .unwrap_or_else(|| "Bari Biz!".to_string());
    diagnostics::install_panic_hook(data_dir.clone(), boot_device_id, boot_store_name);
    diagnostics::import_pending_crash_files(&data_dir, &db);

    if !integrity_ok {
        diagnostics::record_operational_error(
            &db,
            &data_dir,
            "error",
            "SQLite Integrity Warning",
            "PRAGMA quick_check ok qaytarmadi (zaxiradan tiklash rad etildi yoki iloji bo'lmadi)",
            "startup",
        );
    }

    // Per-shop printer transport: `printer_transport.txt` in the data folder (content `usb` or `spooler`) is stored in
    // the settings once and removed. Default stays the Windows print queue.
    let transport_file = data_dir.join("printer_transport.txt");
    if let Ok(raw) = std::fs::read_to_string(&transport_file) {
        let value = raw.trim().to_lowercase();
        if value == "usb" || value == "spooler" {
            let _ = db.set_setting("printer_transport", &value);
        }
        let _ = std::fs::remove_file(&transport_file);
    }
    let language_file = data_dir.join("printer_language.txt");
    if let Ok(raw) = std::fs::read_to_string(&language_file) {
        let value = raw.trim().to_lowercase();
        if value == "tspl" || value == "escpos" {
            let _ = db.set_setting("printer_language", &value);
        }
        let _ = std::fs::remove_file(&language_file);
    }
    // Optional second backup folder (for example a USB drive): `backup_dir2.txt` holds the folder path; it is stored in
    // the settings (`backup_dir2`) once and the file is removed.
    let backup2_file = data_dir.join("backup_dir2.txt");
    if let Ok(raw) = std::fs::read_to_string(&backup2_file) {
        let value = raw.trim();
        if !value.is_empty() {
            let _ = db.set_setting(backup::SETTING_BACKUP_DIR2, value);
        }
        let _ = std::fs::remove_file(&backup2_file);
    }
    hardware::printer::set_tspl_receipts(db.get_setting("printer_language").ok().flatten().as_deref() == Some("tspl"));
    hardware::printer::set_usb_direct(db.get_setting("printer_transport").ok().flatten().as_deref() == Some("usb"));
    hardware::printer_health::set_status_check(hardware::printer_health::status_check_from_setting(
        db.get_setting(hardware::printer_health::SETTING_STATUS_CHECK).ok().flatten().as_deref(),
    ));

    if want_demo {
        let _ = std::fs::remove_file(&demo_flag);
        match db.seed_demo_shop(Some(&data_dir.join("backups"))) {
            Ok(summary) => {
                let mut lines = summary.lines();
                info!("{}", lines.next().unwrap_or_default());
                // The random demo PINs are shown once, in a file the owner deletes: never in the log.
                let pins: Vec<&str> = lines.collect();
                if !pins.is_empty() {
                    let note = format!(
                        "Demo xodimlar PIN-kodlari (o'qib bo'lgach bu faylni o'chiring):\r\n{}\r\n",
                        pins.join("\r\n")
                    );
                    let _ = fsutil::atomic_write(&data_dir.join("demo_pins.txt"), note.as_bytes());
                }
            }
            Err(err) => error!(error = %err, "Demo ma'lumotlarni yuklab bo'lmadi"),
        }
    }

    // First-run activation: hand the owner the per-install code via a file in the data folder
    // (there is no shared built-in password). The file is deleted right after successful activation.
    if db.get_setting("shop_activated").ok().flatten().as_deref() != Some("true") {
        let _ = write_activation_code_file(&db, &data_dir);
    }

    // Shifts belong to cashiers now: nothing opens one automatically. A shift left over from before staff
    // accounts existed (it belongs to nobody) is closed quietly; its sales stay in the reports.
    match db.close_legacy_shifts() {
        Ok(n) if n > 0 => info!(count = n, "Eski smena yopildi (egasiz)"),
        Ok(_) => {}
        Err(err) => {
            error!(error = %err, "Eski smenani yopishda xato");
            diagnostics::record_operational_error(&db, &data_dir, "error", "Shift Init Error", &err.to_string(), "startup");
        }
    }

    // Ensure no legacy external baribiz-server.exe holds port 8080; BariBiz.exe now runs its own
    // built-in Direct-SQLite Wi-Fi Sync Server + UDP Auto-Discovery on 0.0.0.0:8080 & 45880!
    stop_legacy_external_server();

    let initial_pending = db.pending_outbox_count().unwrap_or(0);
    let sync_state = SyncState::new(initial_pending);
    let hw_state = HardwareState::new();
    let updater_state = UpdaterState::default();

    // Background thread for blocking Win32 printer/serial hardware checks (NEVER blocks UI!)
    {
        let hw_db = db.clone();
        let hw = hw_state.clone();
        std::thread::spawn(move || loop {
            let printer_name = hw_db
                .get_setting("printer_name")
                .ok()
                .flatten()
                .unwrap_or_else(|| "XP-80C".to_string());
            // A job that just went out outweighs a spooler that calls the printer offline (printer_health).
            let health = hardware::printer_health::history_for(&printer_name);
            let now = hardware::printer_health::now_secs();
            let check = hardware::printer_health::status_check_enabled();
            let online = hardware::printer_health::trusted_online(check_printer_online(&printer_name), check, &health, now);
            hw.printer_online.store(online, Ordering::Relaxed);
            // Remote telemetry: the exact state (paper out / offline / error) for the vendor's device list.
            let usb_direct = hardware::printer::usb_direct_enabled();
            let raw = if usb_direct || !check {
                hardware::printer::PrinterStatus::Unknown
            } else {
                hardware::printer::spooler_status(&printer_name)
            };
            let status = hardware::printer_health::telemetry_status(raw, check, &health, now);
            crate::sync::telemetry::record_printer(status, usb_direct, online);
            let _ports = list_serial_scanner_ports();
            hw.scanner_online.store(true, Ordering::Relaxed);
            std::thread::sleep(Duration::from_secs(15));
        });
    }

    // Start Tokio runtime on background thread for Direct-SQLite Local Wi-Fi Server, Outbox sync & Auto-Updater
    let rt_db = db.clone();
    let rt_sync = sync_state.clone();
    let rt_updater = updater_state.clone();
    let license_handle = license::manager::LicenseHandle::new(db.clone());
    let rt_license = license_handle.clone();
    let _rt_handle = std::thread::spawn(move || {
        match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => {
                rt.block_on(async move {
                    sync::local_http::spawn_embedded_local_server(
                        rt_db.clone(),
                        rt_sync.clone(),
                        sync::local_http::LOCAL_HTTP_PORT,
                    );
                    spawn_sync_worker(rt_db.clone(), rt_sync, rt_updater.clone());
                    let fiscal_db = rt_db.clone();
                    spawn_update_checker(rt_db, rt_updater);
                    license::manager::spawn(rt_license);
                    tokio::spawn(async move {
                        loop {
                            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                            let db = fiscal_db.clone();
                            let _ = tokio::task::spawn_blocking(move || fiscal::retry_pending(&db)).await;
                        }
                    });
                    std::future::pending::<()>().await;
                });
            }
            Err(err) => {
                error!(error = %err, "Tokio runtime ishga tushmadi");
            }
        }
    });

    let ui = match MainWindow::new() {
        Ok(w) => w,
        Err(err) => {
            error!(error = %err, "Slint oynasini yaratib bo'lmadi");
            return;
        }
    };

    // Restore user's saved Light / Dark mode preference from SQLite
    let saved_dark = db
        .get_setting("dark_mode")
        .ok()
        .flatten()
        .map(|v| v == "true")
        .unwrap_or(false);
    ui.global::<Theme>().set_dark_mode(saved_dark);

    // Determine onboarding / quick-PIN unlock stage:
    //   0 = First-time Login (Ism + Telefon + Parol)
    //   1 = Create personal 4-digit Security PIN (used for BOTH App Unlock & Ombor!)
    //   2 = Returning Quick 4-digit PIN Unlock
    let shop_activated = db
        .get_setting("shop_activated")
        .ok()
        .flatten()
        .map(|v| v == "true")
        .unwrap_or(false)
        || db
            .get_setting("auth_logged_in")
            .ok()
            .flatten()
            .map(|v| v == "true")
            .unwrap_or(false);
    let pin_configured = db
        .get_setting("pin_configured")
        .ok()
        .flatten()
        .map(|v| v == "true")
        .unwrap_or(false);

    ui.set_is_authenticated(false);
    // A shop that is not activated yet starts on the onboarding screen (QR + code, Demo rejim, Usta rejimi); the
    // activation-code form (stage 0) stays reachable from there for offline installs.
    ui.set_auth_stage(if !shop_activated {
        3
    } else if !pin_configured {
        1
    } else {
        2
    });
    ui.set_auth_pin_length(0);
    ui.set_auth_pin_confirm_step(false);
    ui.global::<OnboardState>().set_demo_mode(db.demo_mode());
    // First run only: the activation code is shown on the activation screen itself (nobody has a PIN yet and the
    // person at the monoblok is the owner). It is gone for good once the shop is activated.
    ui.set_activation_code_hint(
        activation_code_to_show(shop_activated, db.get_setting("shop_password").ok().flatten()).into(),
    );

    let owner_name = db
        .get_setting("owner_name")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Do'kon egasi".to_string());
    ui.set_active_user(owner_name.clone().into());
    if owner_name != "Do'kon egasi" {
        ui.set_login_owner_name(owner_name.into());
    }
    if let Ok(Some(ph)) = db.get_setting("owner_phone") {
        let digits: String = ph.chars().filter(|c| c.is_ascii_digit()).collect();
        let local = digits.strip_prefix("998").unwrap_or(&digits);
        if !local.is_empty() {
            ui.set_login_phone(local.chars().take(9).collect::<String>().into());
        }
    }

    let state = Rc::new(RefCell::new(AppState {
        current_staff: None,
        ombor_actor: None,
        db,
        sync_state,
        hw_state,
        updater_state,
        carts: vec![Vec::new()],
        active_slot: 0,
        last_scanned_idx: None,
        pin_buffer: String::new(),
        auth_pin_buffer: String::new(),
        auth_pin_first: String::new(),
        ombor_filter: ProductFilter::All,
        last_activity: Instant::now(),
        toast_expires_at: None,
        data_dir,
        last_printed_sale: None,
        last_printed_shift: None,
        last_checkout_at: None,
        done_card_sig: std::cell::Cell::new(None),
        tags_printed: Arc::new(AtomicBool::new(false)),
        receipt_timer: Rc::new(Timer::default()),
        last_auto_intake_total: 0,
        kirim_batch: Vec::new(),
        calc: calculator::CalcEngine::default(),
        calendar_target: 0,
        calendar_year: {
            use chrono::Datelike;
            chrono::Utc::now().with_timezone(&db::tashkent_offset()).date_naive().year()
        },
        calendar_month: {
            use chrono::Datelike;
            chrono::Utc::now().with_timezone(&db::tashkent_offset()).date_naive().month()
        },
        license: license_handle,
        profile_seen: 0,
        pending_refund: None,
        pending_oversell: false,
        oversell_approved: false,
        oversell_approver: None,
        pending_cashop_owner: false,
        pending_z_owner: false,
        z_cod_approver: None,
        cashop_approver: None,
        shift_cash_digits: String::new(),
        quick_selected: String::new(),
        assistant_history: Vec::new(),
        price_filter: None,
        dead_only: false,
        expiry_only: false,
        held_at: std::collections::HashMap::new(),
        assistant_actions: Vec::new(),
        no_receipt: false,
        tag_selection: std::collections::HashMap::new(),
        scan_buf: String::new(),
        scan_times: None,
        cashop_digits: String::new(),
        cashop_pin: String::new(),
        cashop_receivers: Vec::new(),
        cashop_pending: None,
        refund_draft: None,
        refund_authorized_until: None,
        refund_approver: None,
        weight_target: None,
        weight_guard: Default::default(),
    }));

    // Register global Validation callbacks used by UzPhoneInput & PIN FocusScope key-capture
    {
        let val_global = ui.global::<Validation>();
        val_global.on_digits_count(|s| {
            s.chars().filter(|c| c.is_ascii_digit()).count() as i32
        });
        val_global.on_is_digit_key(|s| {
            s.len() == 1 && s.as_bytes()[0].is_ascii_digit()
        });
        val_global.on_is_valid_uz_phone(|s| {
            validation::validate_uz_phone(s.as_str(), true).is_ok()
        });
        val_global.on_extract_local_phone(|s| {
            validation::extract_uz_local_digits(s.as_str()).into()
        });
    }

    // Initial UI data load
    ui.set_app_version(diagnostics::app_version_text().into());
    ui.set_db_path_text(db_path.to_string_lossy().to_string().into());
    {
        let st = state.borrow();
        load_settings_into_ui(&ui, &st.db);
        ui.set_account_linked_phone(
            st.db.get_setting(crate::sync::account::SETTING_LINKED_PHONE).ok().flatten().unwrap_or_default().into(),
        );
        refresh_cart_ui(&ui, &st);
        refresh_products_and_kpis(&ui, &st, "");
        refresh_shift_and_receipts(&ui, &st);
        refresh_nasiya_customers(&ui, &st);
        refresh_analytics_and_suppliers(&ui, &st);
        refresh_recent_intakes(&ui, &st);
    }
    callbacks::register_all(&ui, &state);


    // Developer-only layout preview (compiled out of release builds):
    // BARIBIZ_DEV_PREVIEW="WIDTH,HEIGHT,kassa|ombor,TAB" opens that screen with sample data.
    #[cfg(debug_assertions)]
    {
        dev_preview::apply(&ui, &state);
        dev_preview::snapshot_if_requested(&ui, &state);
    }

    // Pulled settings / quick products / modules / cafe state reach the screen at once (sync::remote_refresh).
    crate::sync::remote_refresh::install(&ui, &state);

    // Splash animation + status timer (kept alive until the event loop ends)
    let _ui_timers = timers::start(&ui, &state);

    // Frameless sizing to `rcWork` is enforced by `enforce_frameless_window_for_current_app(false)`
    // (avoiding `set_maximized(true)` which causes Windows DWM to re-attach a white caption bar!).
    if let Err(err) = ui.run() {
        error!(error = %err, "Slint event loop xatosi");
    }
}
