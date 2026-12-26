//! Third copy of the clock guard, in `HKCU` (Windows only). Best effort: every failure is ignored.
//!
//! `reg.exe` is slow to spawn and the guard is read on every cart add, so the value is read once per
//! process and written only when it moved by a few minutes (or went down after a server repair).
use std::sync::Mutex;

const WRITE_EVERY_SECS: i64 = 5 * 60;

struct Cache {
    value: Option<String>,
    /// Mark known to be in the registry.
    written: Option<i64>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn mark_of(value: &str) -> Option<i64> {
    value.split_once(':')?.0.parse().ok()
}

fn with_cache<T>(f: impl FnOnce(&mut Cache) -> T) -> T {
    let mut lock = match CACHE.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    let cache = lock.get_or_insert_with(|| {
        let value = os::read();
        let written = value.as_deref().and_then(mark_of);
        Cache { value, written }
    });
    f(cache)
}

pub(crate) fn read() -> Option<String> {
    with_cache(|c| c.value.clone())
}

fn due(written: Option<i64>, mark: i64) -> bool {
    written.is_none_or(|w| mark < w || mark >= w.saturating_add(WRITE_EVERY_SECS))
}

pub(crate) fn write(mark: i64, encoded: &str) {
    with_cache(|c| {
        c.value = Some(encoded.to_string());
        if due(c.written, mark) && os::write(encoded) {
            c.written = Some(mark);
        }
    })
}

/// Extracts the data column from `reg query` output (`    LicenseGuard    REG_SZ    123:abc`).
#[cfg(any(windows, test))]
fn parse_query(output: &str) -> Option<String> {
    let line = output.lines().find(|l| l.contains("REG_SZ"))?;
    line.split_whitespace().last().filter(|v| v.contains(':')).map(str::to_string)
}

#[cfg(all(windows, not(test)))]
mod os {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const KEY: &str = r"HKCU\Software\BariBiz";
    const NAME: &str = "LicenseGuard";

    pub(super) fn read() -> Option<String> {
        let out = Command::new("reg")
            .args(["query", KEY, "/v", NAME])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        super::parse_query(&String::from_utf8_lossy(&out.stdout))
    }

    pub(super) fn write(value: &str) -> bool {
        Command::new("reg")
            .args(["add", KEY, "/v", NAME, "/t", "REG_SZ", "/d", value, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .is_ok_and(|o| o.status.success())
    }
}

/// Non-Windows (and tests, which must not touch the developer's real registry).
#[cfg(not(all(windows, not(test))))]
mod os {
    pub(super) fn read() -> Option<String> {
        None
    }

    pub(super) fn write(_value: &str) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_reg_query_output() {
        let out = "\r\nHKEY_CURRENT_USER\\Software\\BariBiz\r\n    LicenseGuard    REG_SZ    1700000000:ab12\r\n\r\n";
        assert_eq!(parse_query(out).as_deref(), Some("1700000000:ab12"));
        assert_eq!(parse_query("ERROR: The system was unable to find the key"), None);
    }

    #[test]
    fn writes_are_throttled_but_a_repair_is_immediate() {
        assert!(due(None, 10));
        assert!(!due(Some(1000), 1030));
        assert!(due(Some(1000), 1000 + WRITE_EVERY_SECS));
        assert!(due(Some(1000), 999));
    }
}
