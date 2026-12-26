//! Start-up guards: one running instance per data folder, and the database recovery dialog (an Uzbek message box
//! with the reason and the option to restore the newest valid backup) instead of exiting silently.
use crate::db::Database;
use std::path::Path;
use std::time::{Duration, Instant};

const APP_TITLE: &str = "Bari Biz!";

/// Name of the per-data-folder named mutex (`Local\` = per Windows session). A stable hash of the folder path keeps
/// two different data folders independent and avoids characters a mutex name may not contain.
pub fn mutex_name(data_dir: &Path) -> String {
    let normalized = data_dir.to_string_lossy().to_lowercase().replace('/', "\\");
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in normalized.trim_end_matches('\\').bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("Local\\BariBizPOS_{hash:016x}")
}

/// Proof that this process is the only one using the data folder (kept for the life of the process).
pub struct SingleInstance;

/// True when no other process holds the named mutex (and this one now does).
#[cfg(windows)]
fn try_acquire(data_dir: &Path) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;
    let wide: Vec<u16> = mutex_name(data_dir).encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call; the handle is either closed below
    // or intentionally kept open for the life of the process (that is what holds the mutex).
    unsafe {
        match CreateMutexW(None, false, PCWSTR(wide.as_ptr())) {
            Ok(handle) => {
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    // Close our extra handle, otherwise it would keep the mutex alive after the other process exits.
                    let _ = CloseHandle(handle);
                    false
                } else {
                    true
                }
            }
            // Could not even ask (should not happen): never refuse to start because of the guard itself.
            Err(_) => true,
        }
    }
}

#[cfg(not(windows))]
fn try_acquire(_data_dir: &Path) -> bool {
    true
}

/// Takes the single-instance lock, retrying for up to `wait`: after an update the old process may still be shutting
/// down when the new one starts. `None` = another instance really is running; the caller exits quietly.
pub fn acquire_with_retry(data_dir: &Path, wait: Duration) -> Option<SingleInstance> {
    let started = Instant::now();
    loop {
        if try_acquire(data_dir) {
            return Some(SingleInstance);
        }
        if started.elapsed() >= wait {
            return None;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Shows a native message box. `yes_no` asks a question and returns true for "Ha"; otherwise it is a plain notice
/// (always false). Non-Windows builds (development) only print.
#[cfg(windows)]
fn message_box(title: &str, text: &str, yes_no: bool) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDYES, MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO,
    };
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let (t, c) = (wide(text), wide(title));
    let style = if yes_no {
        MB_YESNO | MB_ICONERROR | MB_SETFOREGROUND | MB_TOPMOST
    } else {
        MB_OK | MB_ICONERROR | MB_SETFOREGROUND | MB_TOPMOST
    };
    // SAFETY: both buffers are NUL-terminated UTF-16 and live until the call returns.
    let answer = unsafe { MessageBoxW(None, PCWSTR(t.as_ptr()), PCWSTR(c.as_ptr()), style) };
    yes_no && answer == IDYES
}

#[cfg(not(windows))]
fn message_box(title: &str, text: &str, _yes_no: bool) -> bool {
    eprintln!("[{title}] {text}");
    false
}

/// A dialog function: `(title, text, yes_no) -> answered yes`. Tests pass their own.
pub type Dialog<'a> = &'a dyn Fn(&str, &str, bool) -> bool;

/// "05.12.2026 14:30" (Tashkent time) for a backup file, from the time encoded in its name.
fn backup_label(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .and_then(crate::backup::parse_backup_time)
        .map(|t| {
            chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(t, chrono::Utc)
                .with_timezone(&crate::db::tashkent_offset())
                .format("%d.%m.%Y %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "noma'lum vaqt".to_string())
}

/// Tells the owner the database is unusable and offers the newest VALID backup. Returns true when the backup was
/// restored (the damaged files were moved to `<data dir>/damaged/<time>/`, never deleted).
fn offer_restore(data_dir: &Path, db_path: &Path, reason: &str, dialog: Dialog<'_>) -> bool {
    let backups = data_dir.join("backups");
    let Some(backup) = crate::backup::newest_valid_backup(&backups) else {
        dialog(
            APP_TITLE,
            &format!(
                "Ma'lumotlar bazasi buzilgan yoki ochilmadi.\n\nSabab: {reason}\n\nYaroqli zaxira nusxa topilmadi ({}).\nIltimos, qo'llab-quvvatlashga murojaat qiling. Fayllaringiz o'chirilmadi.",
                backups.display()
            ),
            false,
        );
        return false;
    };
    let question = format!(
        "Ma'lumotlar bazasi buzilgan yoki ochilmadi.\n\nSabab: {reason}\n\nEng so'nggi yaroqli zaxira: {}.\nShu zaxiradan tiklansinmi? (Zaxiradan keyingi sotuvlar serverdan qayta tiklanishga uriniladi. Buzilgan fayl alohida papkada saqlab qo'yiladi.)",
        backup_label(&backup)
    );
    if !dialog(APP_TITLE, &question, true) {
        return false;
    }
    match crate::backup::restore_from_backup(db_path, &backup, chrono::Utc::now()) {
        Ok(kept) => {
            crate::diagnostics::append_local_log(
                data_dir,
                "crash",
                "Baza zaxiradan tiklandi",
                &format!("{} -> {}; buzilgani: {}; sabab: {reason}", backup.display(), db_path.display(), kept.display()),
            );
            true
        }
        Err(err) => {
            dialog(APP_TITLE, &format!("Tiklab bo'lmadi: {err}\n\nFayllaringiz o'zgartirilmadi."), false);
            false
        }
    }
}

/// The database opened by [`open_or_recover`].
pub struct Opened {
    pub db: Database,
    /// The database was replaced by a backup during this start (own-event recovery must be armed).
    pub restored: bool,
    /// `PRAGMA quick_check` passed (false only when the owner declined or could not restore).
    pub integrity_ok: bool,
}

/// Opens the database. If it cannot be opened, or `quick_check` fails, a native dialog explains why and offers to
/// restore the newest valid backup (after confirmation). `None` = the app cannot continue (the owner was told why).
pub fn open_or_recover(data_dir: &Path, db_path: &Path) -> Option<Opened> {
    open_or_recover_with(data_dir, db_path, &message_box)
}

pub fn open_or_recover_with(data_dir: &Path, db_path: &Path, dialog: Dialog<'_>) -> Option<Opened> {
    let mut restored = false;
    for attempt in 0..2 {
        let first = attempt == 0;
        match Database::open(db_path) {
            Ok(db) => {
                let reason = match db.check_integrity() {
                    Ok(true) => return Some(Opened { db, restored, integrity_ok: true }),
                    Ok(false) => "PRAGMA quick_check muammo topdi".to_string(),
                    Err(err) => err.to_string(),
                };
                if first && offer_restore(data_dir, db_path, &reason, dialog) {
                    drop(db); // release the file before it is replaced
                    restored = true;
                    continue;
                }
                return Some(Opened { db, restored, integrity_ok: false });
            }
            Err(err) => {
                let reason = err.to_string();
                crate::diagnostics::append_local_log(data_dir, "crash", "SQLite bazani ochishda xato", &reason);
                tracing::error!(error = %reason, "SQLite bazani ochib bo'lmadi");
                if first && offer_restore(data_dir, db_path, &reason, dialog) {
                    restored = true;
                    continue;
                }
                if !first {
                    dialog(
                        APP_TITLE,
                        &format!("Zaxiradan tiklangan baza ham ochilmadi.\n\nSabab: {reason}\n\nQo'llab-quvvatlashga murojaat qiling."),
                        false,
                    );
                }
                return None;
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::test_dir;
    use std::cell::{Cell, RefCell};

    #[test]
    fn mutex_name_is_stable_per_folder_and_valid() {
        let a = mutex_name(Path::new("C:\\Users\\Kassa\\AppData\\Local\\BariBiz"));
        let same = mutex_name(Path::new("c:/users/kassa/appdata/local/baribiz/"));
        let other = mutex_name(Path::new("D:\\Other\\BariBiz"));
        assert_eq!(a, same, "case, slash style and a trailing separator do not matter");
        assert_ne!(a, other);
        assert!(a.starts_with("Local\\BariBizPOS_"));
        assert!(!a[6..].contains('\\'), "a mutex name has no backslash after the namespace prefix");
        assert_eq!(a.len(), "Local\\BariBizPOS_".len() + 16);
    }

    #[test]
    fn the_first_instance_gets_the_lock() {
        // Distinct folder per test run so parallel tests never fight over one name.
        let dir = test_dir("single-instance");
        let first = acquire_with_retry(&dir, Duration::from_millis(0));
        assert!(first.is_some());
        #[cfg(windows)]
        {
            // A second attempt in the same process is "another instance": refused after the wait.
            assert!(acquire_with_retry(&dir, Duration::from_millis(300)).is_none());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn make_backup(data_dir: &Path) -> std::path::PathBuf {
        let source = Database::open_in_memory().expect("db");
        source.set_setting("store_name", "Zaxiradagi Do'kon").expect("setting");
        source.backup_database(data_dir.join("backups")).expect("backup")
    }

    #[test]
    fn a_healthy_database_opens_without_any_dialog() {
        let dir = test_dir("open-ok");
        let asked = Cell::new(0);
        let dialog = |_: &str, _: &str, _: bool| {
            asked.set(asked.get() + 1);
            false
        };
        let opened = open_or_recover_with(&dir, &dir.join("baribiz.db"), &dialog).expect("opens");
        assert!(opened.integrity_ok && !opened.restored);
        assert_eq!(asked.get(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_corrupt_database_is_restored_after_the_owner_confirms() {
        let dir = test_dir("open-corrupt");
        make_backup(&dir);
        let db_path = dir.join("baribiz.db");
        std::fs::write(&db_path, vec![0x42u8; 8192]).expect("corrupt");
        let shown: RefCell<Vec<(String, bool)>> = RefCell::new(Vec::new());
        let dialog = |_: &str, text: &str, yes_no: bool| {
            shown.borrow_mut().push((text.to_string(), yes_no));
            true
        };
        let opened = open_or_recover_with(&dir, &db_path, &dialog).expect("recovered");
        assert!(opened.restored && opened.integrity_ok);
        assert_eq!(opened.db.get_setting("store_name").expect("get").as_deref(), Some("Zaxiradagi Do'kon"));
        let shown = shown.borrow();
        assert_eq!(shown.len(), 1, "one question, nothing else");
        assert!(shown[0].1 && shown[0].0.contains("Sabab:"), "the question names the reason: {}", shown[0].0);
        // The damaged file is kept.
        let kept: Vec<_> = std::fs::read_dir(dir.join("damaged")).expect("damaged dir").collect();
        assert_eq!(kept.len(), 1);
        drop(opened);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn declining_the_restore_leaves_the_damaged_file_alone_and_stops() {
        let dir = test_dir("open-decline");
        make_backup(&dir);
        let db_path = dir.join("baribiz.db");
        std::fs::write(&db_path, vec![0x42u8; 8192]).expect("corrupt");
        let dialog = |_: &str, _: &str, _: bool| false;
        assert!(open_or_recover_with(&dir, &db_path, &dialog).is_none());
        assert_eq!(std::fs::read(&db_path).expect("read"), vec![0x42u8; 8192], "untouched");
        assert!(!dir.join("damaged").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_a_valid_backup_the_owner_is_told_and_nothing_is_deleted() {
        let dir = test_dir("open-nobackup");
        let db_path = dir.join("baribiz.db");
        std::fs::write(&db_path, vec![0x42u8; 8192]).expect("corrupt");
        let notices = RefCell::new(Vec::<String>::new());
        let dialog = |_: &str, text: &str, yes_no: bool| {
            assert!(!yes_no, "no question when there is nothing to restore");
            notices.borrow_mut().push(text.to_string());
            false
        };
        assert!(open_or_recover_with(&dir, &db_path, &dialog).is_none());
        assert_eq!(notices.borrow().len(), 1);
        assert!(notices.borrow()[0].contains("zaxira nusxa topilmadi"));
        assert!(db_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
