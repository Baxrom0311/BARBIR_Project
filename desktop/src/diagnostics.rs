use crate::db::{new_id, now_iso, CrashLogRecord, Database};
use std::backtrace::Backtrace;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use tracing::{info, warn};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Short git sha of the build (`unknown` when built without git); stamped by build.rs.
pub const GIT_SHA: &str = env!("BARIBIZ_GIT_SHA");
/// UTC build date `YYYY-MM-DD`; stamped by build.rs.
#[allow(dead_code)]
pub const BUILD_DATE: &str = env!("BARIBIZ_BUILD_DATE");

/// The one place that formats the app version for people and for the `X-App-Version` header: `v1.1.0 (abc1234)`.
pub fn app_version_text() -> String {
    format!("v{APP_VERSION} ({GIT_SHA})")
}

pub fn os_info() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

pub(crate) fn logs_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("logs")
}

/// Appends a single timestamped line to `<data_dir>/logs/baribiz.log` (rotating: 5 files of 2 MB, see `applog`).
pub fn append_local_log(data_dir: &Path, level: &str, title: &str, message: &str) {
    let line = format!("[{}][{}] {} — {}", now_iso(), level.to_uppercase(), title, message);
    crate::applog::append_line(&logs_dir(data_dir), &line);
}

/// Installs a global Rust panic hook that persists crashes offline to `<data_dir>/logs/crashes.jsonl`
/// even if SQLite is locked or the terminal has no internet connection.
pub fn install_panic_hook(data_dir: PathBuf, device_id: String, store_name: String) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "Noma'lum panic xatosi".to_string()
        };

        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_string());

        let bt = Backtrace::force_capture().to_string();
        let truncated_bt: String = bt.chars().take(4000).collect();

        let rec = CrashLogRecord {
            id: new_id(),
            device_id: device_id.clone(),
            store_name: store_name.clone(),
            app_version: APP_VERSION.to_string(),
            os_info: os_info(),
            level: "crash".to_string(),
            title: format!("POS Panic ({location})"),
            message: payload.clone(),
            stack_trace: truncated_bt,
            context: format!("location={location}"),
            occurred_at: now_iso(),
        };

        append_local_log(&data_dir, "crash", &rec.title, &rec.message);

        let dir = logs_dir(&data_dir);
        let _ = fs::create_dir_all(&dir);
        let jsonl_path = dir.join("crashes.jsonl");
        if let Ok(line) = serde_json::to_string(&rec) {
            if let Ok(mut file) = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&jsonl_path)
            {
                let _ = writeln!(file, "{line}");
                let _ = file.flush();
            }
        }

        previous(info);
    }));
}

/// Imports any offline panic records written to `<data_dir>/logs/crashes.jsonl` on a prior crash
/// into SQLite `crash_logs` so the background sync worker uploads them the moment internet returns.
pub fn import_pending_crash_files(data_dir: &Path, db: &Database) -> usize {
    let jsonl_path = logs_dir(data_dir).join("crashes.jsonl");
    let Ok(raw) = fs::read_to_string(&jsonl_path) else {
        return 0;
    };
    if raw.trim().is_empty() {
        return 0;
    }

    let mut imported = 0usize;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(rec) = serde_json::from_str::<CrashLogRecord>(trimmed) {
            if db.record_crash_log(&rec).is_ok() {
                imported += 1;
            }
        }
    }

    if imported > 0 {
        let _ = fs::remove_file(&jsonl_path);
        info!(count = imported, "Oldingi crash hisobotlari sinxronizatsiya navbatiga yuklandi");
    }
    imported
}

/// Persists a non-fatal operational error (e.g. printer fault, DB error, OTA failure)
/// both into local rolling logs and into SQLite `crash_logs` for automatic remote reporting.
pub fn record_operational_error(
    db: &Database,
    data_dir: &Path,
    level: &str,
    title: &str,
    message: &str,
    context: &str,
) {
    append_local_log(data_dir, level, title, message);

    let device_id = db
        .get_setting("device_id")
        .ok()
        .flatten()
        .unwrap_or_else(|| "pos-terminal-1".to_string());
    let store_name = db
        .get_setting("store_name")
        .ok()
        .flatten()
        .unwrap_or_else(|| "Bari Biz!".to_string());

    let rec = CrashLogRecord {
        id: new_id(),
        device_id,
        store_name,
        app_version: APP_VERSION.to_string(),
        os_info: os_info(),
        level: level.to_string(),
        title: title.to_string(),
        message: message.to_string(),
        stack_trace: String::new(),
        context: context.to_string(),
        occurred_at: now_iso(),
    };

    if let Err(err) = db.record_crash_log(&rec) {
        warn!(error = %err, "Crash log SQLite ga yozilmadi");
    }
}
