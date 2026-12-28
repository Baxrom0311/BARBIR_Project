//! Remote health telemetry of the kassa (heartbeat v2 fields) and the PII-free diagnostics bundle the vendor can
//! request. Everything here is best effort and never panics: a missing log file, a locked database or an
//! unsupported OS only leaves a field empty. Nothing here runs on the UI thread or in a sale path.

use crate::db::Database;
use crate::hardware::printer::PrinterStatus;
use crate::license::LicenseState;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

/// `last_error` is cut to this many characters.
pub const LAST_ERROR_MAX_CHARS: usize = 300;
/// Log lines in a diagnostics bundle.
pub const DIAG_LOG_LINES: usize = 200;
/// One log line in a diagnostics bundle is cut to this many characters.
const DIAG_LINE_MAX_CHARS: usize = 400;
/// How much of the log file end is read for `last_error` (heartbeat) and for the diagnostics bundle.
const HEARTBEAT_LOG_BYTES: u64 = 64 * 1024;
const DIAG_LOG_BYTES: u64 = 256 * 1024;
/// Settings keys of the cached full `PRAGMA integrity_check` (run at most once a day, off the UI thread).
pub const SETTING_INTEGRITY_RESULT: &str = "integrity_check_result";
pub const SETTING_INTEGRITY_AT: &str = "integrity_check_at";
pub const INTEGRITY_EVERY_SECS: i64 = 86_400;

static PROCESS_START: OnceLock<Instant> = OnceLock::new();
static LAST_SYNC_OK_UNIX: AtomicI64 = AtomicI64::new(0);
static INTEGRITY_RUNNING: AtomicBool = AtomicBool::new(false);

const PRINTER_UNKNOWN: u8 = 0;
const PRINTER_OK: u8 = 1;
const PRINTER_OFFLINE: u8 = 2;
const PRINTER_PAPER_OUT: u8 = 3;
const PRINTER_ERROR: u8 = 4;
/// Last printer state seen by the hardware thread (`unknown` until its first check).
static PRINTER_CODE: AtomicU8 = AtomicU8::new(PRINTER_UNKNOWN);

// ---------------------------------------------------------------------------------------------------------------
// Process / sync / printer state fed by other threads
// ---------------------------------------------------------------------------------------------------------------

/// Call once at start-up so `uptime_sec` counts from the process start.
pub fn mark_process_start() {
    let _ = PROCESS_START.get_or_init(Instant::now);
}

/// Seconds since [`mark_process_start`] (or since the first call when it was never marked).
pub fn uptime_secs() -> i64 {
    let secs = PROCESS_START.get_or_init(Instant::now).elapsed().as_secs();
    i64::try_from(secs).unwrap_or(i64::MAX)
}

/// Called whenever the cloud accepted a sync call (push 200, heartbeat 200).
pub fn note_sync_ok() {
    LAST_SYNC_OK_UNIX.store(chrono::Utc::now().timestamp(), Ordering::Relaxed);
}

pub fn last_sync_ok_unix() -> i64 {
    LAST_SYNC_OK_UNIX.load(Ordering::Relaxed)
}

/// The telemetry word for a printer state: `ok`, `offline`, `paper_out`, `error` or `unknown`. In USB-direct mode
/// the spooler queue says nothing about the printer, so only "the USB printer answers" counts.
pub fn printer_label_for(status: PrinterStatus, usb_direct: bool, online: bool) -> &'static str {
    if usb_direct {
        return if online { "ok" } else { "offline" };
    }
    match status {
        PrinterStatus::Ready => "ok",
        PrinterStatus::Unknown => "unknown",
        PrinterStatus::PaperOut => "paper_out",
        PrinterStatus::Offline | PrinterStatus::NotFound => "offline",
        PrinterStatus::PaperProblem | PrinterStatus::CoverOpen | PrinterStatus::Paused | PrinterStatus::Error => {
            "error"
        }
    }
}

fn printer_code(label: &str) -> u8 {
    match label {
        "ok" => PRINTER_OK,
        "offline" => PRINTER_OFFLINE,
        "paper_out" => PRINTER_PAPER_OUT,
        "error" => PRINTER_ERROR,
        _ => PRINTER_UNKNOWN,
    }
}

fn printer_label_of(code: u8) -> &'static str {
    match code {
        PRINTER_OK => "ok",
        PRINTER_OFFLINE => "offline",
        PRINTER_PAPER_OUT => "paper_out",
        PRINTER_ERROR => "error",
        _ => "unknown",
    }
}

/// Stores the hardware thread's latest printer check.
pub fn record_printer(status: PrinterStatus, usb_direct: bool, online: bool) {
    PRINTER_CODE.store(printer_code(printer_label_for(status, usb_direct, online)), Ordering::Relaxed);
}

/// The latest printer state word (see [`printer_label_for`]).
pub fn printer_status() -> &'static str {
    printer_label_of(PRINTER_CODE.load(Ordering::Relaxed))
}

/// True for the states the vendor must hear about at once.
pub fn printer_is_fault(label: &str) -> bool {
    matches!(label, "offline" | "paper_out" | "error")
}

/// `usb` (direct USB writes) or `spooler` (the Windows print queue, the default).
pub fn printer_transport() -> &'static str {
    if crate::hardware::printer::usb_direct_enabled() {
        "usb"
    } else {
        "spooler"
    }
}

/// The license state word and the days left (when the state has a countdown).
pub fn license_label(state: &LicenseState) -> (&'static str, Option<i64>) {
    match state {
        LicenseState::Unregistered => ("unregistered", None),
        LicenseState::Trial { days_left } => ("trial", Some(*days_left)),
        LicenseState::TrialExpired => ("trial_expired", None),
        LicenseState::Licensed { days_left, .. } => ("licensed", Some(*days_left)),
        LicenseState::Grace { days_left, .. } => ("grace", Some(*days_left)),
        LicenseState::Expired { .. } => ("expired", None),
        LicenseState::Invalid(_) => ("invalid", None),
        LicenseState::ClockTampered => ("clock_tampered", None),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// OS / disk
// ---------------------------------------------------------------------------------------------------------------

/// Human readable OS version, e.g. `Windows 10 Pro 22H2 (build 19045)`. Cached for the process.
pub fn os_version() -> String {
    static CACHE: OnceLock<String> = OnceLock::new();
    CACHE.get_or_init(read_os_version).clone()
}

#[cfg(target_os = "windows")]
fn read_os_version() -> String {
    fn reg_sz(value: &str) -> Option<String> {
        #[link(name = "advapi32")]
        extern "system" {
            fn RegGetValueW(
                hkey: isize,
                lpsubkey: *const u16,
                lpvalue: *const u16,
                dwflags: u32,
                pdwtype: *mut u32,
                pvdata: *mut core::ffi::c_void,
                pcbdata: *mut u32,
            ) -> i32;
        }
        // HKEY_LOCAL_MACHINE is the sign-extended 0x80000002.
        const HKLM: isize = 0x8000_0002u32 as i32 as isize;
        const RRF_RT_REG_SZ: u32 = 0x0000_0002;
        let sub: Vec<u16> =
            "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion".encode_utf16().chain(std::iter::once(0)).collect();
        let name: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
        let mut buf = [0u16; 128];
        let mut len: u32 = (buf.len() * 2) as u32;
        // SAFETY: every pointer is valid for the call; `len` holds the buffer size in bytes.
        let rc = unsafe {
            RegGetValueW(
                HKLM,
                sub.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                &mut len,
            )
        };
        if rc != 0 {
            return None;
        }
        let chars = (len as usize / 2).min(buf.len());
        let text = String::from_utf16_lossy(&buf[..chars]);
        let text = text.trim_end_matches('\0').trim().to_string();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }
    let product = reg_sz("ProductName").unwrap_or_else(|| "Windows".to_string());
    let display = reg_sz("DisplayVersion").or_else(|| reg_sz("ReleaseId")).unwrap_or_default();
    let build = reg_sz("CurrentBuild").unwrap_or_default();
    compose_os_version(&product, &display, &build)
}

#[cfg(not(target_os = "windows"))]
fn read_os_version() -> String {
    crate::diagnostics::os_info()
}

/// `product display (build N)`; Windows 11 still reports "Windows 10" as ProductName, the build tells them apart.
pub fn compose_os_version(product: &str, display: &str, build: &str) -> String {
    let mut product = product.trim().to_string();
    let build_no = build.trim().parse::<u32>().unwrap_or(0);
    if build_no >= 22_000 && product.contains("Windows 10") {
        product = product.replace("Windows 10", "Windows 11");
    }
    let mut out = product;
    if !display.trim().is_empty() {
        out.push(' ');
        out.push_str(display.trim());
    }
    if !build.trim().is_empty() {
        out.push_str(&format!(" (build {})", build.trim()));
    }
    truncate_chars(&out, 80)
}

/// Free bytes for this user on the volume holding `dir` (`GetDiskFreeSpaceExW`).
#[cfg(target_os = "windows")]
pub fn free_disk_bytes(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            lpdirectoryname: *const u16,
            lpfreebytesavailabletocaller: *mut u64,
            lptotalnumberofbytes: *mut u64,
            lptotalnumberoffreebytes: *mut u64,
        ) -> i32;
    }
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut free: u64 = 0;
    // SAFETY: `wide` is NUL-terminated; the two unused out-pointers may be null.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    if ok != 0 {
        Some(free)
    } else {
        None
    }
}

/// Mock outside Windows (dev machines): not reported.
#[cfg(not(target_os = "windows"))]
pub fn free_disk_bytes(dir: &Path) -> Option<u64> {
    let _ = dir;
    None
}

/// The app data folder (parent of `logs/`), `None` before start-up and in unit tests.
pub fn data_dir() -> Option<PathBuf> {
    crate::applog::log_dir().and_then(|d| d.parent().map(Path::to_path_buf))
}

// ---------------------------------------------------------------------------------------------------------------
// Database facts
// ---------------------------------------------------------------------------------------------------------------

/// Size of the main database file in bytes (page_count * page_size; the WAL is not included).
pub fn db_size_bytes(db: &Database) -> Option<i64> {
    db.with_conn(|conn| {
        let n: i64 =
            conn.query_row("SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()", [], |r| {
                r.get(0)
            })?;
        Ok(n)
    })
    .ok()
}

/// `created_at` of the oldest pending outbox row (insertion order), `None` when the queue is empty.
pub fn oldest_pending_created_at(db: &Database) -> Option<String> {
    db.with_conn(|conn| {
        let v: Option<String> = conn.query_row(
            "SELECT (SELECT created_at FROM sync_outbox WHERE status = 'pending' ORDER BY rowid ASC LIMIT 1)",
            [],
            |r| r.get(0),
        )?;
        Ok(v)
    })
    .ok()
    .flatten()
}

/// Seconds between an RFC3339 time and `now` (never negative); `None` when it does not parse.
pub fn age_secs(created_at: &str, now: chrono::DateTime<chrono::Utc>) -> Option<i64> {
    let t = chrono::DateTime::parse_from_rfc3339(created_at.trim()).ok()?;
    Some((now - t.with_timezone(&chrono::Utc)).num_seconds().max(0))
}

/// Crashes (panics) recorded in the last 24 hours.
pub fn crash_count_24h(db: &Database, now: chrono::DateTime<chrono::Utc>) -> i64 {
    let cutoff = (now - chrono::Duration::hours(24)).to_rfc3339();
    db.with_conn(|conn| {
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM crash_logs WHERE level = 'crash' AND occurred_at >= ?1",
            rusqlite::params![cutoff],
            |r| r.get(0),
        )?;
        Ok(n)
    })
    .unwrap_or(0)
}

/// The cached daily integrity verdict: `ok` or the first problem SQLite reported; `None` before the first run.
pub fn integrity_result(db: &Database) -> Option<String> {
    db.get_setting(SETTING_INTEGRITY_RESULT)
        .ok()
        .flatten()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// True when the daily integrity check should run (never ran, a day passed, or the clock moved back).
pub fn integrity_due(last_unix: Option<i64>, now_unix: i64) -> bool {
    match last_unix {
        None => true,
        Some(t) => now_unix < t || now_unix - t >= INTEGRITY_EVERY_SECS,
    }
}

/// `ok` stays `ok`; anything else is the first reported problem, cut short.
pub fn integrity_text(raw: &str) -> String {
    let t = raw.trim();
    if t.eq_ignore_ascii_case("ok") {
        "ok".to_string()
    } else if t.is_empty() {
        "unknown".to_string()
    } else {
        truncate_chars(t, 200)
    }
}

/// Path of the main database file; `None` for an in-memory database.
fn db_file_path(db: &Database) -> Option<PathBuf> {
    db.with_conn(|conn| {
        let p: String =
            conn.query_row("SELECT file FROM pragma_database_list WHERE name = 'main'", [], |r| r.get(0))?;
        Ok(p)
    })
    .ok()
    .map(|p| p.trim().to_string())
    .filter(|p| !p.is_empty())
    .map(PathBuf::from)
}

/// Full `PRAGMA integrity_check` on a separate read-only connection, so the app's connection mutex (and with it
/// every sale) is never held for the seconds the check can take.
fn run_integrity_check(path: &Path) -> String {
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = match rusqlite::Connection::open_with_flags(path, flags) {
        Ok(c) => c,
        Err(err) => return integrity_text(&format!("open failed: {err}")),
    };
    let _ = conn.busy_timeout(std::time::Duration::from_secs(5));
    match conn.query_row("PRAGMA integrity_check(1)", [], |r| r.get::<_, String>(0)) {
        Ok(s) => integrity_text(&s),
        Err(err) => integrity_text(&format!("check failed: {err}")),
    }
}

/// Starts the daily integrity check in the background when it is due (needs a Tokio runtime; a no-op otherwise).
/// The result lands in the settings and is reported by the next heartbeat.
pub fn maybe_start_integrity_check(db: &Database, now_unix: i64) {
    let last = db
        .get_setting(SETTING_INTEGRITY_AT)
        .ok()
        .flatten()
        .and_then(|v| v.trim().parse::<i64>().ok());
    if !integrity_due(last, now_unix) {
        return;
    }
    let Some(path) = db_file_path(db) else {
        return;
    };
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    if INTEGRITY_RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    // Stored before running: a check that hangs or crashes is not retried in a loop.
    let _ = db.set_setting(SETTING_INTEGRITY_AT, &now_unix.to_string());
    let db = db.clone();
    drop(handle.spawn_blocking(move || {
        let result = run_integrity_check(&path);
        if result != "ok" {
            tracing::error!(result = %result, "PRAGMA integrity_check muammo topdi");
        }
        let _ = db.set_setting(SETTING_INTEGRITY_RESULT, &result);
        INTEGRITY_RUNNING.store(false, Ordering::Release);
    }));
}

// ---------------------------------------------------------------------------------------------------------------
// Log reading and PII masking
// ---------------------------------------------------------------------------------------------------------------

/// The last `max_bytes` of a file as text (lossy UTF-8; a partial first line is dropped).
fn read_tail(path: &Path, max_bytes: u64) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(max_bytes);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.take(max_bytes).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    if start == 0 {
        return Some(text);
    }
    Some(match text.find('\n') {
        Some(i) => text[i + 1..].to_string(),
        None => String::new(),
    })
}

/// End of the rotating app log (`logs/baribiz.log`), with the previous file prepended when the live one is short.
pub fn read_log_text(logs_dir: &Path, max_bytes: u64, want_lines: usize) -> String {
    let live = read_tail(&logs_dir.join(crate::applog::LOG_FILE), max_bytes).unwrap_or_default();
    if live.lines().count() >= want_lines {
        return live;
    }
    let prev_name = format!("{}.1", crate::applog::LOG_FILE);
    match read_tail(&logs_dir.join(prev_name), max_bytes) {
        Some(prev) if !prev.is_empty() => {
            let mut out = prev;
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&live);
            out
        }
        _ => live,
    }
}

/// Log text for the heartbeat's `last_error` (empty before start-up / in tests).
pub fn heartbeat_log_text() -> String {
    match crate::applog::log_dir() {
        Some(dir) => read_log_text(&dir, HEARTBEAT_LOG_BYTES, 1),
        None => String::new(),
    }
}

fn is_error_line(line: &str) -> bool {
    line.contains(" ERROR ") || line.contains("[ERROR]") || line.contains("[CRASH]")
}

/// The newest ERROR / CRASH line of the log, PII-masked and cut to [`LAST_ERROR_MAX_CHARS`].
pub fn last_error_line(log_text: &str) -> Option<String> {
    log_text
        .lines()
        .rev()
        .find(|l| is_error_line(l))
        .map(|l| truncate_chars(mask_pii(l.trim()).as_str(), LAST_ERROR_MAX_CHARS))
        .filter(|l| !l.is_empty())
}

/// The last `n` non-empty lines, each PII-masked and cut short.
pub fn log_tail_lines(log_text: &str, n: usize) -> Vec<String> {
    let lines: Vec<&str> = log_text.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(n);
    lines[start..]
        .iter()
        .map(|l| truncate_chars(mask_pii(l.trim_end()).as_str(), DIAG_LINE_MAX_CHARS))
        .collect()
}

pub fn truncate_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Best-effort removal of personal data from a log line: phone numbers, e-mails, values of name/phone/token-like
/// `key=value` / `"key":"value"` pairs, bearer and other long opaque tokens, and the user name in profile paths.
/// Free-text names that are not behind such a key cannot be detected and stay.
pub fn mask_pii(input: &str) -> String {
    let s = mask_user_paths(input);
    let s = mask_key_values(&s);
    let s = mask_words(&s);
    mask_phone_runs(&s)
}

const SENSITIVE_KEYS: &[&str] = &[
    "name", "mijoz", "customer", "ism", "familiya", "phone", "tel", "telefon", "cashier", "kassir", "token",
    "password", "parol", "pin", "secret", "authorization", "address", "manzil", "card", "karta", "email", "inn",
    "stir", "passport", "pasport",
];

fn key_is_sensitive(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    SENSITIVE_KEYS.iter().any(|s| {
        k == *s || k.ends_with(&format!("_{s}")) || k.starts_with(&format!("{s}_"))
    })
}

fn is_ident_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// `C:\Users\<name>\...`, `/Users/<name>/...`, `/home/<name>/...` -> the name becomes `***`.
fn mask_user_paths(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let rest = &lower[i..];
        let marker = ["\\users\\", "/users/", "/home/"].iter().find(|m| rest.starts_with(**m)).copied();
        if let Some(m) = marker {
            out.push_str(&s[i..i + m.len()]);
            i += m.len();
            let mut j = i;
            while j < b.len() && !matches!(b[j], b'\\' | b'/' | b' ' | b'"' | b'\'') {
                j += 1;
            }
            if j > i {
                out.push_str("***");
            }
            i = j;
        } else {
            match s[i..].chars().next() {
                Some(c) => {
                    out.push(c);
                    i += c.len_utf8();
                }
                None => break,
            }
        }
    }
    out
}

/// Masks the value of every sensitive `key=value`, `key: value` or `"key":"value"` pair.
fn mask_key_values(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut last = 0usize;
    let mut i = 0usize;
    while i < b.len() {
        if !(is_ident_byte(b[i]) && (i == 0 || !is_ident_byte(b[i - 1]))) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < b.len() && is_ident_byte(b[j]) {
            j += 1;
        }
        let key = &s[i..j];
        let mut k = j;
        if k < b.len() && b[k] == b'"' {
            k += 1;
        }
        if k < b.len() && (b[k] == b'=' || b[k] == b':') && key_is_sensitive(key) {
            k += 1;
            while k < b.len() && b[k] == b' ' {
                k += 1;
            }
            let vstart = k;
            let vend = if k < b.len() && (b[k] == b'"' || b[k] == b'\'') {
                let q = b[k];
                let mut e = k + 1;
                while e < b.len() && b[e] != q {
                    e += 1;
                }
                (e + 1).min(b.len())
            } else {
                let mut e = unquoted_end(b, k);
                // `Authorization: Bearer <token>`: the scheme word alone is not the secret, the next word is.
                let v = &s[k..e];
                if v.eq_ignore_ascii_case("bearer") || v.eq_ignore_ascii_case("basic") {
                    let mut next = e;
                    while next < b.len() && b[next] == b' ' {
                        next += 1;
                    }
                    if next < b.len() {
                        e = unquoted_end(b, next);
                    }
                }
                e
            };
            if vend > vstart {
                out.push_str(&s[last..vstart]);
                out.push_str("***");
                last = vend;
            }
            i = vend.max(j);
            continue;
        }
        i = j;
    }
    out.push_str(&s[last..]);
    out
}

/// End of an unquoted value starting at `k`: the next space, tab or `,;&)}]`.
fn unquoted_end(b: &[u8], k: usize) -> usize {
    let mut e = k;
    while e < b.len() && !matches!(b[e], b' ' | b'\t' | b',' | b';' | b'&' | b')' | b'}' | b']') {
        e += 1;
    }
    e
}

fn is_uuid_like(w: &str) -> bool {
    let b = w.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

fn is_opaque_token(w: &str) -> bool {
    w.chars().count() >= 32
        && !is_uuid_like(w)
        && w.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '_' | '-' | '.'))
        && w.chars().any(|c| c.is_ascii_digit())
        && w.chars().any(|c| c.is_ascii_alphabetic())
}

/// E-mails, `Bearer <token>` and long opaque tokens (license / sync tokens, hashes) become `***`.
fn mask_words(s: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut mask_next = false;
    for piece in s.split(' ') {
        let core = piece.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}'));
        if core.is_empty() {
            out.push(piece.to_string());
            continue;
        }
        let masked = if mask_next {
            mask_next = false;
            true
        } else if core.eq_ignore_ascii_case("bearer") {
            mask_next = true;
            false
        } else {
            match core.find('@') {
                Some(at) => core[at + 1..].contains('.') && at > 0,
                None => is_opaque_token(core),
            }
        };
        if masked {
            out.push(piece.replacen(core, "***", 1));
        } else {
            out.push(piece.to_string());
        }
    }
    out.join(" ")
}

/// `dddd-dd-dd` at `i` (an ISO date: never a phone number).
fn date_at(chars: &[char], i: usize) -> bool {
    const SHAPE: &[u8; 10] = b"dddd-dd-dd";
    if i + SHAPE.len() > chars.len() {
        return false;
    }
    SHAPE.iter().enumerate().all(|(k, want)| {
        let c = chars[i + k];
        if *want == b'd' {
            c.is_ascii_digit()
        } else {
            c == '-'
        }
    })
}

/// Digit runs of 9..=15 digits (separators ` -()+` allowed between groups) become `***`: Uzbek phone numbers
/// in any common spelling (`+998 90 123 45 67`, `901234567`, `(90) 123-45-67`). ISO dates are kept.
fn mask_phone_runs(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    let is_sep = |c: char| matches!(c, ' ' | '-' | '(' | ')' | '+');
    while i < n {
        let c = chars[i];
        let boundary = i == 0 || !chars[i - 1].is_ascii_alphanumeric();
        let starts = c.is_ascii_digit() || ((c == '+' || c == '(') && i + 1 < n && chars[i + 1].is_ascii_digit());
        if !(boundary && starts) {
            out.push(c);
            i += 1;
            continue;
        }
        if date_at(&chars, i) {
            out.extend(chars[i..i + 10].iter());
            i += 10;
            continue;
        }
        let mut j = i;
        let mut digits = 0usize;
        let mut end = i;
        while j < n {
            let d = chars[j];
            if d.is_ascii_digit() {
                digits += 1;
                j += 1;
                end = j;
            } else if is_sep(d)
                && ((j + 1 < n && chars[j + 1].is_ascii_digit())
                    || (j + 2 < n && is_sep(chars[j + 1]) && chars[j + 2].is_ascii_digit()))
            {
                j += 1;
            } else {
                break;
            }
        }
        if end <= i {
            out.push(c);
            i += 1;
            continue;
        }
        let clean_end = end == n || !chars[end].is_ascii_alphanumeric();
        if (9..=15).contains(&digits) && clean_end {
            out.push_str("***");
        } else {
            out.extend(chars[i..end].iter());
        }
        i = end;
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Device commands and the diagnostics bundle
// ---------------------------------------------------------------------------------------------------------------

/// What the server answers to a heartbeat. Old servers send no `commands`.
#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
pub struct HeartbeatReply {
    #[serde(default)]
    pub commands: Vec<DeviceCommand>,
}

/// A queued remote command (currently only `send_diagnostics`).
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct DeviceCommand {
    pub id: String,
    pub kind: String,
}

pub const CMD_SEND_DIAGNOSTICS: &str = "send_diagnostics";

#[derive(Debug, Default, Serialize, PartialEq, Eq)]
pub struct OutboxStats {
    pub pending: i64,
    pub failed: i64,
    pub synced: i64,
    pub oldest_pending_age_sec: Option<i64>,
    /// Masked error text of the newest failed event.
    pub last_failed_reason: String,
    /// `status:event_type` -> count, for the rows not yet synced.
    pub by_type: BTreeMap<String, i64>,
}

#[derive(Debug, Serialize)]
pub struct DiagnosticsBundle {
    pub generated_at: String,
    pub app_version: String,
    pub version_text: String,
    pub os: String,
    pub os_version: String,
    pub uptime_sec: i64,
    /// The heartbeat body built at the same moment.
    pub telemetry: serde_json::Value,
    pub outbox: OutboxStats,
    /// Settings without secrets or personal data (see [`setting_is_safe`]).
    pub settings: BTreeMap<String, String>,
    pub log_tail: Vec<String>,
}

/// True for settings that may leave the shop: everything that looks like a secret, a credential or personal data
/// is refused.
pub fn setting_is_safe(key: &str) -> bool {
    const ALLOW: &[&str] = &["printer_name", "printer_transport", "printer_language", "kassa_no"];
    const DENY: &[&str] = &[
        "pin", "token", "secret", "pass", "key", "hash", "salt", "phone", "name", "address", "inn", "stir", "card",
        "owner", "customer", "email", "telegram", "chat", "guard", "fingerprint", "otp", "cert", "login", "user",
        "account", "fiscal", "auth", "cookie", "session",
    ];
    let k = key.trim().to_ascii_lowercase();
    if ALLOW.contains(&k.as_str()) {
        return true;
    }
    !DENY.iter().any(|d| k.contains(d))
}

/// Settings that pass [`setting_is_safe`], values masked and cut to 200 characters.
pub fn safe_settings(db: &Database) -> BTreeMap<String, String> {
    let rows = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT key, value FROM settings ORDER BY key")?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .unwrap_or_default();
    rows.into_iter()
        .filter(|(k, _)| setting_is_safe(k))
        .map(|(k, v)| (k, truncate_chars(&mask_pii(&v), 200)))
        .collect()
}

pub fn outbox_stats(db: &Database, now: chrono::DateTime<chrono::Utc>) -> OutboxStats {
    let by_type = db
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT status, event_type, COUNT(*) FROM sync_outbox WHERE status <> 'synced'
                 GROUP BY status, event_type ORDER BY status, event_type",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((format!("{}:{}", r.get::<_, String>(0)?, r.get::<_, String>(1)?), r.get::<_, i64>(2)?))
                })?
                .collect::<Result<BTreeMap<_, _>, _>>()?;
            Ok(rows)
        })
        .unwrap_or_default();
    let synced = db
        .with_conn(|conn| {
            let n: i64 = conn.query_row("SELECT COUNT(*) FROM sync_outbox WHERE status = 'synced'", [], |r| r.get(0))?;
            Ok(n)
        })
        .unwrap_or(0);
    OutboxStats {
        pending: db.pending_outbox_count().unwrap_or(0),
        failed: db.failed_outbox_count().unwrap_or(0),
        synced,
        oldest_pending_age_sec: oldest_pending_created_at(db).and_then(|t| age_secs(&t, now)),
        last_failed_reason: truncate_chars(&mask_pii(&db.failed_outbox_reason().unwrap_or_default()), 300),
        by_type,
    }
}

/// Builds the PII-free diagnostics bundle from the database, the log text and the heartbeat body.
pub fn build_diagnostics(
    db: &Database,
    telemetry: serde_json::Value,
    log_text: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> DiagnosticsBundle {
    DiagnosticsBundle {
        generated_at: now.to_rfc3339(),
        app_version: crate::diagnostics::APP_VERSION.to_string(),
        version_text: crate::diagnostics::app_version_text(),
        os: crate::diagnostics::os_info(),
        os_version: os_version(),
        uptime_sec: uptime_secs(),
        telemetry,
        outbox: outbox_stats(db, now),
        settings: safe_settings(db),
        log_tail: log_tail_lines(log_text, DIAG_LOG_LINES),
    }
}

/// Log text for a diagnostics bundle (empty before start-up / in tests).
pub fn diagnostics_log_text() -> String {
    match crate::applog::log_dir() {
        Some(dir) => read_log_text(&dir, DIAG_LOG_BYTES, DIAG_LOG_LINES),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_numbers_are_masked_in_every_common_spelling() {
        assert_eq!(mask_pii("mijozga qo'ng'iroq +998 90 123 45 67 tez"), "mijozga qo'ng'iroq *** tez");
        assert_eq!(mask_pii("tel 901234567 ok"), "tel *** ok");
        assert_eq!(mask_pii("raqam (90) 123-45-67."), "raqam ***.");
        assert_eq!(mask_pii("+998901234567"), "***");
    }

    #[test]
    fn dates_times_amounts_and_versions_survive() {
        let line = "2026-12-28T10:00:00.123Z ERROR baribr_pos::sync: HTTP 500 v1.1.0 summa 1 500 000";
        assert_eq!(mask_pii(line), line);
        let line2 = "[2026-12-28 10:00:00][ERROR] Printer — 42 bayt";
        assert_eq!(mask_pii(line2), line2);
    }

    #[test]
    fn key_values_emails_tokens_and_paths_are_masked() {
        assert_eq!(mask_pii("customer_name=Alisher qarz=5000"), "customer_name=*** qarz=5000");
        assert_eq!(mask_pii(r#"{"cashier":"Dilnoza Karimova","total":100}"#), r#"{"cashier":***,"total":100}"#);
        assert_eq!(mask_pii("yuborildi ali@example.uz ga"), "yuborildi *** ga");
        assert_eq!(mask_pii("Authorization: Bearer abc"), "Authorization: ***");
        assert_eq!(mask_pii("header Bearer abc"), "header Bearer ***");
        let tok = "eyJhbGciOiJFZERTQSJ9eyJrZXkiOiJCQVJJLTEyMzQifQ0123456789";
        assert_eq!(mask_pii(&format!("token yaroqsiz {tok}")), "token yaroqsiz ***");
        assert_eq!(mask_pii(r"C:\Users\Alisher\AppData\Roaming\BariBiz"), r"C:\Users\***\AppData\Roaming\BariBiz");
        let id = "0193f5a2-7b1c-7d2e-8f00-123456789abc";
        assert_eq!(mask_pii(&format!("device {id}")), format!("device {id}"), "uuids are not personal data");
        assert_eq!(mask_pii("Kassir ism=Bobur, pin=1234"), "Kassir ism=***, pin=***");
    }

    #[test]
    fn last_error_is_the_newest_error_line_masked_and_short() {
        let log = "2026-12-28T09:00:00Z  INFO a: hi\n\
                   2026-12-28T09:01:00Z ERROR a: eski xato\n\
                   [2026-12-28T09:02:00+00:00][ERROR] Printer Error — tel 901234567\n\
                   2026-12-28T09:03:00Z  WARN a: ogohlantirish\n";
        assert_eq!(
            last_error_line(log).as_deref(),
            Some("[2026-12-28T09:02:00+00:00][ERROR] Printer Error — tel ***")
        );
        assert_eq!(last_error_line("2026-12-28T09:00:00Z  INFO a: hi\n"), None);
        let long = format!("2026-12-28T09:00:00Z ERROR a: {}", "x ".repeat(400));
        assert_eq!(last_error_line(&long).map(|s| s.chars().count()), Some(LAST_ERROR_MAX_CHARS));
    }

    #[test]
    fn log_tail_keeps_the_last_lines() {
        let log: String = (0..250).map(|i| format!("line {i}\n")).collect();
        let tail = log_tail_lines(&log, DIAG_LOG_LINES);
        assert_eq!(tail.len(), 200);
        assert_eq!(tail.first().map(String::as_str), Some("line 50"));
        assert_eq!(tail.last().map(String::as_str), Some("line 249"));
    }

    #[test]
    fn read_log_text_prepends_the_rotated_file_when_short() {
        let dir = crate::fsutil::test_dir("telemetry-log");
        std::fs::write(dir.join("baribiz.log.1"), "old1\nold2\n").expect("write");
        std::fs::write(dir.join("baribiz.log"), "new1\n").expect("write");
        let text = read_log_text(&dir, 1024, 10);
        assert_eq!(text, "old1\nold2\nnew1\n");
        let only_live = read_log_text(&dir, 1024, 1);
        assert_eq!(only_live, "new1\n");
        // A tail that starts mid-file drops the partial first line.
        std::fs::write(dir.join("baribiz.log"), "aaaaaaaaaa\nbbb\nccc\n").expect("write");
        assert_eq!(read_tail(&dir.join("baribiz.log"), 8).as_deref(), Some("ccc\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn printer_labels() {
        assert_eq!(printer_label_for(PrinterStatus::Ready, false, true), "ok");
        assert_eq!(printer_label_for(PrinterStatus::Unknown, false, true), "unknown");
        assert_eq!(printer_label_for(PrinterStatus::PaperOut, false, false), "paper_out");
        assert_eq!(printer_label_for(PrinterStatus::NotFound, false, false), "offline");
        assert_eq!(printer_label_for(PrinterStatus::CoverOpen, false, false), "error");
        assert_eq!(printer_label_for(PrinterStatus::Offline, true, true), "ok", "usb mode: the usb check decides");
        assert_eq!(printer_label_for(PrinterStatus::Ready, true, false), "offline");
        for l in ["ok", "offline", "paper_out", "error", "unknown"] {
            assert_eq!(printer_label_of(printer_code(l)), l);
        }
        assert!(printer_is_fault("paper_out") && !printer_is_fault("ok") && !printer_is_fault("unknown"));
    }

    #[test]
    fn license_labels() {
        assert_eq!(license_label(&LicenseState::Trial { days_left: 3 }), ("trial", Some(3)));
        assert_eq!(
            license_label(&LicenseState::Grace { days_left: 2, customer: "x".into() }),
            ("grace", Some(2))
        );
        assert_eq!(license_label(&LicenseState::ClockTampered), ("clock_tampered", None));
        assert_eq!(license_label(&LicenseState::Invalid("fp")), ("invalid", None));
    }

    #[test]
    fn integrity_scheduling_and_text() {
        assert!(integrity_due(None, 100));
        assert!(!integrity_due(Some(100), 100 + INTEGRITY_EVERY_SECS - 1));
        assert!(integrity_due(Some(100), 100 + INTEGRITY_EVERY_SECS));
        assert!(integrity_due(Some(100), 50), "clock moved back");
        assert_eq!(integrity_text(" OK "), "ok");
        assert_eq!(integrity_text("*** in database main ***\nPage 5: never used"), "*** in database main ***\nPage 5: never used");
        assert_eq!(integrity_text(""), "unknown");
    }

    #[test]
    fn os_version_text() {
        assert_eq!(compose_os_version("Windows 10 Pro", "22H2", "19045"), "Windows 10 Pro 22H2 (build 19045)");
        assert_eq!(compose_os_version("Windows 10 Pro", "23H2", "22631"), "Windows 11 Pro 23H2 (build 22631)");
        assert_eq!(compose_os_version("Windows", "", ""), "Windows");
    }

    #[test]
    fn settings_filter_refuses_secrets_and_personal_data() {
        for k in ["sync_token", "license_key", "owner_pin_hash", "store_phone", "store_name", "telegram_chat_id", "fiscal_password"] {
            assert!(!setting_is_safe(k), "{k}");
        }
        for k in ["printer_name", "printer_transport", "kassa_no", "scale_barcodes", "receipt_width"] {
            assert!(setting_is_safe(k), "{k}");
        }
    }

    #[test]
    fn age_and_db_facts() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-28T10:00:00Z").expect("t").with_timezone(&chrono::Utc);
        assert_eq!(age_secs("2026-12-28T09:59:00+00:00", now), Some(60));
        assert_eq!(age_secs("2026-12-28T11:00:00Z", now), Some(0), "future: never negative");
        assert_eq!(age_secs("bad", now), None);
        let db = Database::open_in_memory().expect("db");
        assert!(db_size_bytes(&db).unwrap_or(0) > 0);
        assert_eq!(db_file_path(&db), None, "in-memory: no integrity check");
        assert_eq!(crash_count_24h(&db, now), 0);
    }

    #[test]
    fn diagnostics_bundle_has_no_secrets() {
        let db = Database::open_in_memory().expect("db");
        db.set_setting("sync_token", "super-secret-value").expect("set");
        db.set_setting("printer_name", "XP-80C").expect("set");
        let now = chrono::Utc::now();
        let log = "2026-12-28T09:00:00Z ERROR a: mijoz tel +998 90 123 45 67\n";
        let b = build_diagnostics(&db, serde_json::json!({"kassa_no": 1}), log, now);
        let json = serde_json::to_string(&b).expect("json");
        assert!(!json.contains("super-secret-value"), "{json}");
        assert!(!json.contains("123 45 67"), "{json}");
        assert_eq!(b.settings.get("printer_name").map(String::as_str), Some("XP-80C"));
        assert_eq!(b.log_tail.len(), 1);
        assert_eq!(b.telemetry["kassa_no"], 1);
    }

    #[test]
    fn heartbeat_reply_parses_old_and_new_servers() {
        let old: HeartbeatReply = serde_json::from_str(r#"{"ok":true,"server_time":"2026-12-28T10:00:00Z"}"#).expect("old");
        assert!(old.commands.is_empty());
        let new: HeartbeatReply =
            serde_json::from_str(r#"{"ok":true,"commands":[{"id":"c1","kind":"send_diagnostics"}]}"#).expect("new");
        assert_eq!(new.commands, vec![DeviceCommand { id: "c1".into(), kind: CMD_SEND_DIAGNOSTICS.into() }]);
    }
}
