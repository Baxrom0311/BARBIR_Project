//! Rotating log file for release builds (they have no console): `<data dir>/logs/baribiz.log`, at most 5 files of
//! 2 MB (`baribiz.log`, `baribiz.log.1` .. `baribiz.log.4`). Both `tracing` output and `append_local_log` go here.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub const LOG_FILE: &str = "baribiz.log";
pub const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
pub const KEEP_FILES: usize = 5;

static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// Remembers the logs folder; call once at start-up, before the tracing subscriber is installed.
pub fn init(data_dir: &Path) {
    let _ = LOG_DIR.set(data_dir.join("logs"));
}

/// The logs folder set by [`init`] (`None` before start-up and in unit tests).
pub fn log_dir() -> Option<PathBuf> {
    LOG_DIR.get().cloned()
}

fn numbered(dir: &Path, base: &str, n: usize) -> PathBuf {
    dir.join(format!("{base}.{n}"))
}

/// Shifts `base` -> `base.1` -> ... -> `base.<keep-1>`; the oldest file is dropped.
pub(crate) fn rotate(dir: &Path, base: &str, keep: usize) {
    if keep < 2 {
        let _ = std::fs::remove_file(dir.join(base));
        return;
    }
    let _ = std::fs::remove_file(numbered(dir, base, keep - 1));
    for i in (1..keep - 1).rev() {
        let from = numbered(dir, base, i);
        if from.exists() {
            let _ = std::fs::rename(&from, numbered(dir, base, i + 1));
        }
    }
    let _ = std::fs::rename(dir.join(base), numbered(dir, base, 1));
}

/// Appends raw bytes to `base` in `dir`, rotating first when the file reached `max_bytes`. Never panics.
pub(crate) fn append_with(dir: &Path, base: &str, bytes: &[u8], max_bytes: u64, keep: usize) {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _ = std::fs::create_dir_all(dir);
    let path = dir.join(base);
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() >= max_bytes {
            rotate(dir, base, keep);
        }
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = file.write_all(bytes);
    }
}

/// One text line (a newline is added) into `<dir>/baribiz.log`.
pub fn append_line(dir: &Path, line: &str) {
    let mut bytes = Vec::with_capacity(line.len() + 1);
    bytes.extend_from_slice(line.as_bytes());
    bytes.push(b'\n');
    append_with(dir, LOG_FILE, &bytes, MAX_LOG_BYTES, KEEP_FILES);
}

/// `tracing` writer: the rotating file (and stderr in debug builds). Before [`init`] it only writes to stderr.
#[derive(Clone, Copy, Default)]
pub struct LogWriter;

pub struct LogSink;

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogWriter {
    type Writer = LogSink;
    fn make_writer(&'a self) -> LogSink {
        LogSink
    }
}

impl Write for LogSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Some(dir) = LOG_DIR.get() {
            append_with(dir, LOG_FILE, buf, MAX_LOG_BYTES, KEEP_FILES);
            if cfg!(debug_assertions) {
                let _ = std::io::stderr().write_all(buf);
            }
        } else {
            let _ = std::io::stderr().write_all(buf);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::test_dir;

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .expect("dir")
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn the_log_rotates_at_the_size_cap_and_keeps_five_files() {
        let dir = test_dir("applog");
        // 10-byte cap: every second 6-byte line triggers a rotation.
        for i in 0..40 {
            append_with(&dir, "baribiz.log", format!("line{i:02}\n").as_bytes(), 10, 5);
        }
        assert_eq!(
            names(&dir),
            vec!["baribiz.log", "baribiz.log.1", "baribiz.log.2", "baribiz.log.3", "baribiz.log.4"]
        );
        // The newest line is in the live file, the oldest kept ones in the higher numbers.
        let live = std::fs::read_to_string(dir.join("baribiz.log")).expect("live");
        assert!(live.contains("line39"), "{live}");
        let oldest = std::fs::read_to_string(dir.join("baribiz.log.4")).expect("oldest");
        assert!(!oldest.contains("line00"), "the oldest content was dropped: {oldest}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotate_shifts_every_file_up_by_one() {
        let dir = test_dir("applog-rotate");
        for (name, body) in [("b.log", "live"), ("b.log.1", "one"), ("b.log.2", "two"), ("b.log.3", "three")] {
            std::fs::write(dir.join(name), body).expect("write");
        }
        rotate(&dir, "b.log", 4);
        assert!(!dir.join("b.log").exists());
        assert_eq!(std::fs::read_to_string(dir.join("b.log.1")).expect("1"), "live");
        assert_eq!(std::fs::read_to_string(dir.join("b.log.2")).expect("2"), "one");
        assert_eq!(std::fs::read_to_string(dir.join("b.log.3")).expect("3"), "two");
        assert!(!dir.join("b.log.4").exists(), "never more files than the cap");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
