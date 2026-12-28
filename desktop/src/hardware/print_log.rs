//! "Chop etish jurnali": the last [`MAX_ENTRIES`] print jobs (time, kind, result, error text), newest last in memory
//! and on disk (`<data dir>/logs/print_jobs.log`, one tab-separated line per job, rewritten atomically). Shown in
//! Sozlamalar > Kassa va printer. Logging never fails a print job: every file error is ignored.
use super::printer::PrintOutcome;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const MAX_ENTRIES: usize = 200;
const FILE_NAME: &str = "print_jobs.log";
const MAX_DETAIL_CHARS: usize = 200;

/// What was printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintKind {
    Chek,
    Teg,
    XHisobot,
    ZHisobot,
    Test,
    Boshqa,
}

impl PrintKind {
    pub fn label(self) -> &'static str {
        match self {
            PrintKind::Chek => "Chek",
            PrintKind::Teg => "Teg",
            PrintKind::XHisobot => "X-hisobot",
            PrintKind::ZHisobot => "Z-hisobot",
            PrintKind::Test => "Test",
            PrintKind::Boshqa => "Boshqa",
        }
    }

    fn code(self) -> &'static str {
        match self {
            PrintKind::Chek => "chek",
            PrintKind::Teg => "teg",
            PrintKind::XHisobot => "x",
            PrintKind::ZHisobot => "z",
            PrintKind::Test => "test",
            PrintKind::Boshqa => "boshqa",
        }
    }

    fn from_code(code: &str) -> Self {
        match code {
            "chek" => PrintKind::Chek,
            "teg" => PrintKind::Teg,
            "x" => PrintKind::XHisobot,
            "z" => PrintKind::ZHisobot,
            "test" => PrintKind::Test,
            _ => PrintKind::Boshqa,
        }
    }
}

/// How the job ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintResult {
    /// Sent by the normal path and the printer looked fine.
    Ok,
    /// Sent, but the printer reported a problem or the USB fallback was used: the paper may not have come out.
    Warning,
    /// Not sent at all.
    Failed,
}

impl PrintResult {
    pub fn label(self) -> &'static str {
        match self {
            PrintResult::Ok => "Chiqdi",
            PrintResult::Warning => "Noaniq",
            PrintResult::Failed => "Xato",
        }
    }

    /// 0 green, 1 amber, 2 red (the row colour in the UI).
    pub fn tone(self) -> i32 {
        match self {
            PrintResult::Ok => 0,
            PrintResult::Warning => 1,
            PrintResult::Failed => 2,
        }
    }

    fn code(self) -> &'static str {
        match self {
            PrintResult::Ok => "ok",
            PrintResult::Warning => "warn",
            PrintResult::Failed => "fail",
        }
    }

    fn from_code(code: &str) -> Self {
        match code {
            "ok" => PrintResult::Ok,
            "warn" => PrintResult::Warning,
            _ => PrintResult::Failed,
        }
    }

    pub fn from_outcome(o: &PrintOutcome) -> Self {
        if !o.sent_to_hardware {
            PrintResult::Failed
        } else if o.fallback_used || o.status.is_fault() {
            PrintResult::Warning
        } else {
            PrintResult::Ok
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintLogEntry {
    /// RFC 3339 time of the job.
    pub at: String,
    pub kind: PrintKind,
    pub result: PrintResult,
    /// Error / status text; empty on plain success.
    pub detail: String,
}

impl PrintLogEntry {
    fn to_line(&self) -> String {
        format!("{}\t{}\t{}\t{}", clean_field(&self.at), self.kind.code(), self.result.code(), clean_field(&self.detail))
    }

    fn from_line(line: &str) -> Option<Self> {
        let mut parts = line.splitn(4, '\t');
        let at = parts.next()?.trim().to_string();
        if at.is_empty() {
            return None;
        }
        let kind = PrintKind::from_code(parts.next()?);
        let result = PrintResult::from_code(parts.next()?);
        let detail = parts.next().unwrap_or("").to_string();
        Some(Self { at, kind, result, detail })
    }
}

/// One line of the file: no tabs or line breaks inside a field, and a bounded length.
fn clean_field(s: &str) -> String {
    s.chars()
        .map(|c| if c == '\t' || c == '\r' || c == '\n' || c.is_control() { ' ' } else { c })
        .take(MAX_DETAIL_CHARS)
        .collect()
}

/// Appends `entry` and drops the oldest entries beyond `max` (the log never grows past it).
pub fn push_pruned(log: &mut VecDeque<PrintLogEntry>, entry: PrintLogEntry, max: usize) {
    log.push_back(entry);
    while log.len() > max.max(1) {
        log.pop_front();
    }
}

/// Reads the saved log (at most `max` newest entries); unreadable lines are skipped.
fn parse_file(text: &str, max: usize) -> VecDeque<PrintLogEntry> {
    let mut log = VecDeque::new();
    for line in text.lines() {
        if let Some(e) = PrintLogEntry::from_line(line) {
            push_pruned(&mut log, e, max);
        }
    }
    log
}

fn render_file(log: &VecDeque<PrintLogEntry>) -> String {
    let mut out = String::new();
    for e in log {
        out.push_str(&e.to_line());
        out.push('\n');
    }
    out
}

/// In-memory log; `None` until first use, then loaded from disk once.
static LOG: Mutex<Option<VecDeque<PrintLogEntry>>> = Mutex::new(None);

fn log_path() -> Option<PathBuf> {
    crate::applog::log_dir().map(|d| d.join(FILE_NAME))
}

fn load(path: Option<&Path>) -> VecDeque<PrintLogEntry> {
    path.and_then(|p| std::fs::read_to_string(p).ok()).map(|t| parse_file(&t, MAX_ENTRIES)).unwrap_or_default()
}

/// Records one finished job. Called from print threads; never panics (a poisoned lock is recovered).
pub fn record(kind: PrintKind, outcome: &PrintOutcome) {
    let result = PrintResult::from_outcome(outcome);
    let detail = if result == PrintResult::Ok { String::new() } else { outcome.message.clone() };
    let entry = PrintLogEntry { at: crate::db::now_iso(), kind, result, detail: clean_field(&detail) };
    let path = log_path();
    let mut guard = LOG.lock().unwrap_or_else(|p| p.into_inner());
    let log = guard.get_or_insert_with(|| load(path.as_deref()));
    push_pruned(log, entry, MAX_ENTRIES);
    if let Some(p) = path {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = crate::fsutil::atomic_write(&p, render_file(log).as_bytes());
    }
}

/// The log, newest first (for the Sozlamalar list).
pub fn entries_newest_first() -> Vec<PrintLogEntry> {
    let path = log_path();
    let mut guard = LOG.lock().unwrap_or_else(|p| p.into_inner());
    let log = guard.get_or_insert_with(|| load(path.as_deref()));
    log.iter().rev().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::printer::PrinterStatus;

    fn entry(i: usize) -> PrintLogEntry {
        PrintLogEntry { at: format!("2026-12-28T10:00:{:02}+00:00", i % 60), kind: PrintKind::Chek, result: PrintResult::Ok, detail: format!("#{i}") }
    }

    #[test]
    fn the_log_keeps_only_the_newest_200() {
        let mut log = VecDeque::new();
        for i in 0..250 {
            push_pruned(&mut log, entry(i), MAX_ENTRIES);
        }
        assert_eq!(log.len(), 200);
        assert_eq!(log.front().map(|e| e.detail.as_str()), Some("#50"), "the 50 oldest were dropped");
        assert_eq!(log.back().map(|e| e.detail.as_str()), Some("#249"));
        let mut tiny = VecDeque::new();
        push_pruned(&mut tiny, entry(1), 0);
        push_pruned(&mut tiny, entry(2), 0);
        assert_eq!(tiny.len(), 1, "a zero limit still keeps the last job");
    }

    #[test]
    fn lines_round_trip_and_cannot_be_split_by_the_error_text() {
        let e = PrintLogEntry {
            at: "2026-12-28T10:00:00+00:00".into(),
            kind: PrintKind::ZHisobot,
            result: PrintResult::Failed,
            detail: "Printer ulanmagan\tOpenPrinterW:\r\nxato".into(),
        };
        let line = e.to_line();
        assert!(!line.contains('\n') && line.matches('\t').count() == 3, "{line:?}");
        let back = PrintLogEntry::from_line(&line);
        assert_eq!(back.as_ref().map(|b| (b.kind, b.result)), Some((PrintKind::ZHisobot, PrintResult::Failed)));
        assert_eq!(back.map(|b| b.detail), Some("Printer ulanmagan OpenPrinterW:  xato".to_string()));
    }

    #[test]
    fn a_saved_file_loads_pruned_and_skips_garbage() {
        let mut text = String::from("garbage\n\n");
        for i in 0..230 {
            text.push_str(&entry(i).to_line());
            text.push('\n');
        }
        let log = parse_file(&text, MAX_ENTRIES);
        assert_eq!(log.len(), 200);
        assert_eq!(log.back().map(|e| e.detail.as_str()), Some("#229"));
        assert_eq!(parse_file(&render_file(&log), MAX_ENTRIES), log);
    }

    #[test]
    fn outcome_maps_to_ok_warning_or_failed() {
        let o = |sent, fallback, status| PrintOutcome { sent_to_hardware: sent, fallback_used: fallback, message: String::new(), status };
        assert_eq!(PrintResult::from_outcome(&o(true, false, PrinterStatus::Ready)), PrintResult::Ok);
        assert_eq!(PrintResult::from_outcome(&o(true, false, PrinterStatus::Unknown)), PrintResult::Ok);
        assert_eq!(PrintResult::from_outcome(&o(true, true, PrinterStatus::Ready)), PrintResult::Warning);
        assert_eq!(PrintResult::from_outcome(&o(true, false, PrinterStatus::PaperOut)), PrintResult::Warning);
        assert_eq!(PrintResult::from_outcome(&o(false, false, PrinterStatus::Offline)), PrintResult::Failed);
    }
}
