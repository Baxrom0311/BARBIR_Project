//! Printer health from real outcomes. Some USB receipt printers (the XP-80C queue on the shop's monoblok) are
//! reported "offline" by the Windows spooler while their receipts print fine. What the last print jobs actually did
//! is more reliable than that flag, so:
//!
//! - when the last job sent to a printer went out (USB write done / spooler accepted the job) within
//!   [`TRUST_WINDOW_SECS`] and nothing failed after it, a spooler "offline / paused / error" is ignored: no red
//!   "Printer o'chiq" note before printing, `ok` in telemetry and a green printer dot;
//! - the setting "Printer holatini tekshirish" ([`SETTING_STATUS_CHECK`], default on) turns the pre-print spooler
//!   check off entirely, for drivers that always lie.
//!
//! Paper out / jam / cover open are specific readings of the printer itself and are never overridden. All decisions
//! are pure functions of a [`JobHistory`] so they are unit tested; the history itself lives in memory (a restart
//! starts with no history, i.e. the spooler is believed until the first job goes out).
use super::printer::PrinterStatus;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// How long a job that went out vouches for the printer.
pub const TRUST_WINDOW_SECS: i64 = 30 * 60;

/// `settings` key of "Printer holatini tekshirish": `false` disables the pre-print spooler check. Device-local
/// (like `printer_name`), never synced.
pub const SETTING_STATUS_CHECK: &str = "printer_status_check";

static STATUS_CHECK: AtomicBool = AtomicBool::new(true);

/// Applies the saved setting (startup and Sozlamalar save).
pub fn set_status_check(on: bool) {
    STATUS_CHECK.store(on, Ordering::Relaxed);
}

/// `true` unless the shop turned "Printer holatini tekshirish" off.
pub fn status_check_enabled() -> bool {
    STATUS_CHECK.load(Ordering::Relaxed)
}

/// The setting's value: on unless explicitly `false` / `0` / `off` (missing or garbage keeps the check on).
pub fn status_check_from_setting(value: Option<&str>) -> bool {
    !matches!(value.map(|v| v.trim().to_ascii_lowercase()).as_deref(), Some("false" | "0" | "off"))
}

/// What the jobs sent to one printer did, newest outcome wins.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JobHistory {
    /// When (seconds on the monotonic process clock, see [`now_secs`]) a job last went out.
    pub last_ok: Option<i64>,
    /// `Some(true)` when the newest job went out, `Some(false)` when it failed, `None` before any job.
    pub last_was_ok: Option<bool>,
}

impl JobHistory {
    pub fn record(&mut self, sent: bool, now: i64) {
        if sent {
            self.last_ok = Some(now);
        }
        self.last_was_ok = Some(sent);
    }

    /// The newest job went out within [`TRUST_WINDOW_SECS`] (a clock that went backwards is not trusted).
    pub fn recently_printed(&self, now: i64) -> bool {
        match (self.last_was_ok, self.last_ok) {
            (Some(true), Some(ok)) => now >= ok && now - ok <= TRUST_WINDOW_SECS,
            _ => false,
        }
    }

    /// The newest job did not reach the printer.
    pub fn last_failed(&self) -> bool {
        self.last_was_ok == Some(false)
    }
}

/// Spooler readings a recent successful job outweighs. The paper / cover states are real sensor readings.
fn spooler_may_lie(status: PrinterStatus) -> bool {
    matches!(
        status,
        PrinterStatus::Offline
            | PrinterStatus::Paused
            | PrinterStatus::Error
            | PrinterStatus::NotFound
            | PrinterStatus::Unknown
    )
}

/// The status to believe: `Ready` when the spooler claims a generic fault but the last job just went out.
pub fn trusted_status(raw: PrinterStatus, history: &JobHistory, now: i64) -> PrinterStatus {
    if spooler_may_lie(raw) && history.recently_printed(now) {
        PrinterStatus::Ready
    } else {
        raw
    }
}

/// The status shown with a new job (read just before sending). With the check off nothing is read (`Unknown`, no
/// note); otherwise the spooler's reading, overruled by a recent successful job.
pub fn pre_print_status(
    check_enabled: bool,
    read_spooler: impl FnOnce() -> PrinterStatus,
    history: &JobHistory,
    now: i64,
) -> PrinterStatus {
    if !check_enabled {
        return PrinterStatus::Unknown;
    }
    trusted_status(read_spooler(), history, now)
}

/// "Is the printer online" for the kassa's status dot and telemetry: a recent successful job says yes; with the
/// check off only a failed last job says no; otherwise the hardware check decides.
pub fn trusted_online(raw_online: bool, check_enabled: bool, history: &JobHistory, now: i64) -> bool {
    if history.recently_printed(now) {
        true
    } else if !check_enabled {
        !history.last_failed()
    } else {
        raw_online
    }
}

/// The status the hardware thread reports to telemetry (see `telemetry::printer_label_for`).
pub fn telemetry_status(raw: PrinterStatus, check_enabled: bool, history: &JobHistory, now: i64) -> PrinterStatus {
    let raw = if check_enabled { raw } else { PrinterStatus::Unknown };
    let trusted = trusted_status(raw, history, now);
    if trusted == PrinterStatus::Unknown && history.last_failed() {
        PrinterStatus::Offline
    } else {
        trusted
    }
}

// ---------------------------------------------------------------------------------------------------------------
// process-wide history
// ---------------------------------------------------------------------------------------------------------------

static HISTORY: Mutex<Option<HashMap<String, JobHistory>>> = Mutex::new(None);
static START: OnceLock<Instant> = OnceLock::new();

/// Seconds on a monotonic clock (immune to the Windows clock being changed).
pub fn now_secs() -> i64 {
    i64::try_from(START.get_or_init(Instant::now).elapsed().as_secs()).unwrap_or(i64::MAX)
}

fn key(printer_name: &str) -> String {
    printer_name.trim().to_lowercase()
}

/// The history of one printer (empty before its first job). Never panics (a poisoned lock is recovered).
pub fn history_for(printer_name: &str) -> JobHistory {
    let guard = HISTORY.lock().unwrap_or_else(|p| p.into_inner());
    guard.as_ref().and_then(|m| m.get(&key(printer_name)).copied()).unwrap_or_default()
}

/// Records how a job to `printer_name` ended (`sent` = USB write done / spooler accepted it).
pub fn record_job(printer_name: &str, sent: bool) {
    let now = now_secs();
    let mut guard = HISTORY.lock().unwrap_or_else(|p| p.into_inner());
    guard.get_or_insert_with(HashMap::new).entry(key(printer_name)).or_default().record(sent, now);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn printed_at(t: i64) -> JobHistory {
        let mut h = JobHistory::default();
        h.record(true, t);
        h
    }

    #[test]
    fn no_history_believes_the_spooler() {
        let h = JobHistory::default();
        assert!(!h.recently_printed(100));
        assert_eq!(trusted_status(PrinterStatus::Offline, &h, 100), PrinterStatus::Offline);
        assert_eq!(pre_print_status(true, || PrinterStatus::Offline, &h, 100), PrinterStatus::Offline);
        assert!(!trusted_online(false, true, &h, 100));
        assert_eq!(telemetry_status(PrinterStatus::Offline, true, &h, 100), PrinterStatus::Offline);
    }

    #[test]
    fn a_job_that_just_went_out_overrules_a_spooler_offline() {
        let h = printed_at(1_000);
        for raw in [PrinterStatus::Offline, PrinterStatus::Paused, PrinterStatus::Error, PrinterStatus::NotFound] {
            assert_eq!(trusted_status(raw, &h, 1_060), PrinterStatus::Ready, "{raw:?}");
            assert_eq!(pre_print_status(true, || raw, &h, 1_060), PrinterStatus::Ready, "{raw:?}");
            assert_eq!(telemetry_status(raw, true, &h, 1_060), PrinterStatus::Ready, "{raw:?}");
        }
        assert!(trusted_online(false, true, &h, 1_060));
        // no red note for the next receipt
        assert!(pre_print_status(true, || PrinterStatus::Offline, &h, 1_060).message().is_none());
    }

    #[test]
    fn paper_and_cover_readings_are_never_overruled() {
        let h = printed_at(1_000);
        for raw in [PrinterStatus::PaperOut, PrinterStatus::PaperProblem, PrinterStatus::CoverOpen] {
            assert_eq!(trusted_status(raw, &h, 1_010), raw);
            assert_eq!(pre_print_status(true, || raw, &h, 1_010), raw);
        }
    }

    #[test]
    fn the_trust_expires_after_30_minutes() {
        let h = printed_at(1_000);
        assert!(h.recently_printed(1_000 + TRUST_WINDOW_SECS));
        assert!(!h.recently_printed(1_000 + TRUST_WINDOW_SECS + 1));
        assert_eq!(trusted_status(PrinterStatus::Offline, &h, 1_000 + TRUST_WINDOW_SECS + 1), PrinterStatus::Offline);
        // a clock that went backwards proves nothing
        assert!(!h.recently_printed(999));
    }

    #[test]
    fn a_newer_failure_cancels_the_trust() {
        let mut h = printed_at(1_000);
        h.record(false, 1_000); // same second, but recorded after the success
        assert!(!h.recently_printed(1_001));
        assert!(h.last_failed());
        assert_eq!(trusted_status(PrinterStatus::Offline, &h, 1_001), PrinterStatus::Offline);
        assert!(!trusted_online(false, true, &h, 1_001));
        // ... until a job goes out again
        h.record(true, 1_100);
        assert!(h.recently_printed(1_101));
        assert_eq!(h.last_ok, Some(1_100));
    }

    #[test]
    fn the_check_can_be_turned_off_for_lying_drivers() {
        let h = JobHistory::default();
        let mut read = false;
        let s = pre_print_status(false, || { read = true; PrinterStatus::Offline }, &h, 10);
        assert_eq!(s, PrinterStatus::Unknown);
        assert!(s.message().is_none());
        assert!(!read, "the spooler is not even asked");
        assert!(trusted_online(false, false, &h, 10), "no evidence of a failure: not shown as unplugged");
        assert_eq!(telemetry_status(PrinterStatus::Offline, false, &h, 10), PrinterStatus::Unknown);
        let mut failed = JobHistory::default();
        failed.record(false, 5);
        assert!(!trusted_online(true, false, &failed, 10), "a failed job still shows");
        assert_eq!(telemetry_status(PrinterStatus::Ready, false, &failed, 10), PrinterStatus::Offline);
        assert_eq!(telemetry_status(PrinterStatus::Offline, false, &printed_at(5), 10), PrinterStatus::Ready);
    }

    #[test]
    fn the_setting_defaults_to_on() {
        assert!(status_check_from_setting(None));
        assert!(status_check_from_setting(Some("")));
        assert!(status_check_from_setting(Some("true")));
        assert!(status_check_from_setting(Some("junk")));
        assert!(!status_check_from_setting(Some("false")));
        assert!(!status_check_from_setting(Some(" FALSE ")));
        assert!(!status_check_from_setting(Some("0")));
        assert!(!status_check_from_setting(Some("off")));
    }

    #[test]
    fn the_history_is_kept_per_printer() {
        let name = "Test-Printer-Health-Unique";
        assert_eq!(history_for(name), JobHistory::default());
        record_job(name, true);
        assert!(history_for(&format!("  {} ", name.to_uppercase())).recently_printed(now_secs()));
        assert_eq!(history_for("another-health-printer"), JobHistory::default());
        record_job(name, false);
        assert!(history_for(name).last_failed());
    }
}
