//! Database backups: file naming, validation, retention by date, secondary copy, restore and the 4-hour timer.
//!
//! A backup is written as `<name>.db.part`, checked with `PRAGMA integrity_check` and only then renamed to
//! `<name>.db`. Partial files therefore never carry the final name and never count towards the retention.
use crate::db::Database;
use chrono::{DateTime, Duration as ChronoDuration, NaiveDate, NaiveDateTime, Utc};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

pub const BACKUP_PREFIX: &str = "baribr_backup_";
pub const BACKUP_EXT: &str = ".db";
pub const PART_EXT: &str = ".part";
/// Setting: optional second backup folder (for example a USB drive), copied to after every backup.
pub const SETTING_BACKUP_DIR2: &str = "backup_dir2";
pub const SETTING_LAST_BACKUP_AT: &str = "last_backup_at";
pub const SETTING_LAST_BACKUP2_ERROR: &str = "last_backup2_error";
/// A running till makes a backup at least this often.
pub const BACKUP_INTERVAL_HOURS: i64 = 4;
/// Retention: every backup of the last 24 hours, plus the newest one of each of the 7 latest days.
pub const KEEP_RECENT_HOURS: i64 = 24;
pub const KEEP_DAILY: usize = 7;

/// Backups never run at the same time (Z-close, timer, "Zaxira" button, update).
static BACKUP_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn lock_backups() -> std::sync::MutexGuard<'static, ()> {
    BACKUP_LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

pub fn backup_file_name(now: DateTime<Utc>) -> String {
    format!("{BACKUP_PREFIX}{}{BACKUP_EXT}", now.format("%Y%m%d_%H%M%S"))
}

/// The UTC time encoded in a backup file name; `None` for any other name (never touched by the retention).
pub fn parse_backup_time(name: &str) -> Option<NaiveDateTime> {
    let stamp = name.strip_prefix(BACKUP_PREFIX)?.strip_suffix(BACKUP_EXT)?;
    NaiveDateTime::parse_from_str(stamp, "%Y%m%d_%H%M%S").ok()
}

/// Which backup file names to delete. Kept: everything newer than 24 hours, and the newest file of each of the 7
/// most recent days that have backups. Names that are not backups (including `.part` leftovers) are ignored.
pub fn retention_deletions(names: &[String], now: NaiveDateTime) -> Vec<String> {
    let parsed: Vec<(&String, NaiveDateTime)> =
        names.iter().filter_map(|n| parse_backup_time(n).map(|t| (n, t))).collect();
    let recent_cut = now - ChronoDuration::hours(KEEP_RECENT_HOURS);
    let mut keep: HashSet<&String> = HashSet::new();
    for (name, t) in &parsed {
        if *t >= recent_cut {
            keep.insert(*name);
        }
    }
    let mut days: Vec<NaiveDate> = parsed.iter().map(|(_, t)| t.date()).collect();
    days.sort();
    days.dedup();
    days.reverse();
    for day in days.into_iter().take(KEEP_DAILY) {
        if let Some((name, _)) = parsed.iter().filter(|(_, t)| t.date() == day).max_by_key(|(_, t)| *t) {
            keep.insert(*name);
        }
    }
    let mut out: Vec<String> = parsed.iter().filter(|(n, _)| !keep.contains(*n)).map(|(n, _)| (*n).clone()).collect();
    out.sort();
    out
}

fn list_names(dir: &Path) -> Vec<String> {
    match std::fs::read_dir(dir) {
        Ok(entries) => entries.filter_map(|e| e.ok()).filter_map(|e| e.file_name().into_string().ok()).collect(),
        Err(_) => Vec::new(),
    }
}

/// Applies the retention to `dir` and removes leftover `.part` files. The caller holds [`lock_backups`] (or knows
/// that no backup is running, as at start-up).
pub(crate) fn prune_dir_unlocked(dir: &Path, now: DateTime<Utc>) {
    let names = list_names(dir);
    for name in &names {
        if name.starts_with(BACKUP_PREFIX) && name.contains(PART_EXT) {
            let _ = std::fs::remove_file(dir.join(name));
        }
    }
    for name in retention_deletions(&names, now.naive_utc()) {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

/// Prunes a backup folder (start-up).
pub fn prune_dir(dir: &Path) {
    let _guard = lock_backups();
    prune_dir_unlocked(dir, Utc::now());
}

/// Opens a SQLite file and runs `PRAGMA integrity_check`. `Err` carries a short reason.
pub fn verify_db_file(path: &Path) -> Result<(), String> {
    let result = (|| -> Result<String, rusqlite::Error> {
        let conn = rusqlite::Connection::open(path)?;
        conn.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
    })();
    // Opening may have created WAL side files next to a copy; they vanish with the last connection, but make sure.
    for suffix in ["-wal", "-shm"] {
        let mut side = path.as_os_str().to_os_string();
        side.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(side));
    }
    match result {
        Ok(r) if r.eq_ignore_ascii_case("ok") => Ok(()),
        Ok(r) => Err(r),
        Err(e) => Err(e.to_string()),
    }
}

/// The backups of `dir` (final names only), newest first.
pub fn list_backups_newest_first(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<(NaiveDateTime, PathBuf)> = list_names(dir)
        .into_iter()
        .filter_map(|n| parse_backup_time(&n).map(|t| (t, dir.join(n))))
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, p)| p).collect()
}

/// The newest backup that passes `integrity_check` (older ones are tried when the newest is damaged).
pub fn newest_valid_backup(dir: &Path) -> Option<PathBuf> {
    list_backups_newest_first(dir).into_iter().find(|p| verify_db_file(p).is_ok())
}

/// Copies a finished backup into the second folder (`.part` first, then renamed) and prunes that folder too.
pub fn copy_to_secondary(src: &Path, dir2: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir2)?;
    let name = src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad backup name"))?;
    let part = dir2.join(format!("{name}{PART_EXT}"));
    let target = dir2.join(name);
    let copied = std::fs::copy(src, &part).and_then(|_| crate::fsutil::sync_file(&part)).and_then(|_| std::fs::rename(&part, &target));
    if copied.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    copied?;
    prune_dir_unlocked(dir2, Utc::now());
    Ok(())
}

/// Replaces the damaged database by `backup`. The damaged file (and its `-wal` / `-shm`) is MOVED to
/// `<data dir>/damaged/<timestamp>/`, never deleted. Returns that folder.
pub fn restore_from_backup(db_path: &Path, backup: &Path, now: DateTime<Utc>) -> Result<PathBuf, String> {
    verify_db_file(backup).map_err(|e| format!("Zaxira fayli yaroqsiz: {e}"))?;
    let parent = db_path.parent().ok_or_else(|| "Baza papkasi topilmadi".to_string())?;
    let damaged_dir = parent.join("damaged").join(now.format("%Y%m%d_%H%M%S").to_string());
    std::fs::create_dir_all(&damaged_dir).map_err(|e| format!("Papka yaratilmadi: {e}"))?;
    let base = db_path.file_name().and_then(|n| n.to_str()).unwrap_or("baribiz.db").to_string();
    for suffix in ["", "-wal", "-shm"] {
        let name = format!("{base}{suffix}");
        let src = parent.join(&name);
        if src.exists() {
            std::fs::rename(&src, damaged_dir.join(&name)).map_err(|e| format!("Buzilgan faylni saqlab bo'lmadi: {e}"))?;
        }
    }
    let staging = parent.join(format!("{base}.restoring"));
    let copied = std::fs::copy(backup, &staging)
        .and_then(|_| crate::fsutil::sync_file(&staging))
        .and_then(|_| std::fs::rename(&staging, db_path));
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&staging);
        // Put the damaged file back so the folder is as it was.
        for suffix in ["", "-wal", "-shm"] {
            let name = format!("{base}{suffix}");
            let _ = std::fs::rename(damaged_dir.join(&name), parent.join(&name));
        }
        return Err(format!("Zaxirani tiklab bo'lmadi: {e}"));
    }
    Ok(damaged_dir)
}

/// True when a periodic backup is due (never made one, the last one is older than `interval`, or its time lies in the
/// future because the clock was set back).
pub fn backup_due(last: Option<DateTime<Utc>>, now: DateTime<Utc>, interval: ChronoDuration) -> bool {
    match last {
        None => true,
        Some(t) => now - t >= interval || t - now > ChronoDuration::hours(1),
    }
}

/// Background thread: a backup every 4 hours while the till is running (first check 2 minutes after start).
pub fn spawn_periodic(db: Database, backup_dir: PathBuf, data_dir: PathBuf) {
    let spawned = std::thread::Builder::new().name("backup-timer".into()).spawn(move || {
        std::thread::sleep(Duration::from_secs(120));
        loop {
            let last = db
                .get_setting(SETTING_LAST_BACKUP_AT)
                .ok()
                .flatten()
                .and_then(|v| DateTime::parse_from_rfc3339(v.trim()).ok())
                .map(|t| t.with_timezone(&Utc));
            if backup_due(last, Utc::now(), ChronoDuration::hours(BACKUP_INTERVAL_HOURS)) {
                if let Err(err) = db.backup_database(&backup_dir) {
                    crate::diagnostics::record_operational_error(
                        &db,
                        &data_dir,
                        "error",
                        "Zaxira xatosi",
                        &err.to_string(),
                        "backup-timer",
                    );
                }
            }
            std::thread::sleep(Duration::from_secs(300));
        }
    });
    if let Err(err) = spawned {
        tracing::warn!(error = %err, "Zaxira taymeri ishga tushmadi");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::test_dir;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").expect("time")
    }

    fn name(s: &str) -> String {
        backup_file_name(DateTime::<Utc>::from_naive_utc_and_offset(at(s), Utc))
    }

    #[test]
    fn names_round_trip_and_foreign_names_are_not_backups() {
        let n = name("2026-12-20 08:30:05");
        assert_eq!(n, "baribr_backup_20261220_083005.db");
        assert_eq!(parse_backup_time(&n), Some(at("2026-12-20 08:30:05")));
        assert_eq!(parse_backup_time("baribr_backup_20261220_083005.db.part"), None);
        assert_eq!(parse_backup_time("notes.txt"), None);
        assert_eq!(parse_backup_time("baribr_backup_garbage.db"), None);
    }

    #[test]
    fn retention_keeps_the_last_24_hours_and_one_per_day_for_7_days() {
        let now = at("2026-12-20 12:00:00");
        let mut names: Vec<String> = Vec::new();
        // Three backups in the last 24 hours: all kept.
        for t in ["2026-12-20 11:00:00", "2026-12-20 07:00:00", "2026-12-19 13:00:00"] {
            names.push(name(t));
        }
        // Two on an older day: only the newest survives.
        names.push(name("2026-12-18 09:00:00"));
        names.push(name("2026-12-18 21:00:00"));
        // One per day for 5 more days (total of 7 distinct days kept with the days above).
        for d in ["2026-12-17", "2026-12-16", "2026-12-15", "2026-12-14"] {
            names.push(name(&format!("{d} 10:00:00")));
        }
        // 8th and 9th day: removed.
        names.push(name("2026-12-13 10:00:00"));
        names.push(name("2026-12-01 10:00:00"));
        // Junk is never listed for deletion.
        names.push("readme.txt".to_string());
        names.push(format!("{}.part", name("2026-11-01 10:00:00")));

        let del = retention_deletions(&names, now);
        assert_eq!(
            del,
            vec![
                name("2026-12-01 10:00:00"),
                name("2026-12-13 10:00:00"),
                name("2026-12-18 09:00:00"),
            ]
        );
    }

    #[test]
    fn retention_with_few_files_deletes_nothing() {
        let now = at("2026-12-20 12:00:00");
        let names = vec![name("2026-12-20 11:00:00"), name("2026-12-20 03:00:00")];
        assert!(retention_deletions(&names, now).is_empty());
        assert!(retention_deletions(&[], now).is_empty());
    }

    #[test]
    fn partial_files_never_count_and_are_cleaned_up() {
        let dir = test_dir("retention-part");
        let now = Utc::now();
        let good = backup_file_name(now);
        std::fs::write(dir.join(&good), b"x").expect("write");
        let part = format!("{}.part", backup_file_name(now - ChronoDuration::days(30)));
        std::fs::write(dir.join(&part), b"partial").expect("write");
        prune_dir_unlocked(&dir, now);
        assert!(dir.join(&good).exists());
        assert!(!dir.join(&part).exists(), "leftover .part is removed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn periodic_backup_is_due_after_four_hours_or_when_never_made() {
        let now = Utc::now();
        let four = ChronoDuration::hours(BACKUP_INTERVAL_HOURS);
        assert!(backup_due(None, now, four));
        assert!(!backup_due(Some(now - ChronoDuration::hours(1)), now, four));
        assert!(backup_due(Some(now - ChronoDuration::hours(4)), now, four));
        assert!(backup_due(Some(now + ChronoDuration::hours(5)), now, four), "clock set back");
    }

    #[test]
    fn backup_database_writes_a_validated_file_and_records_the_time() {
        let dir = test_dir("backup-db");
        let db = Database::open_in_memory().expect("db");
        db.set_setting("store_name", "Zaxira Do'koni").expect("setting");
        let path = db.backup_database(&dir).expect("backup");
        assert!(path.exists());
        assert!(verify_db_file(&path).is_ok());
        assert!(!list_names(&dir).iter().any(|n| n.contains(PART_EXT)), "no partial file left");
        assert!(db.get_setting(SETTING_LAST_BACKUP_AT).expect("get").is_some());
        let conn = rusqlite::Connection::open(&path).expect("open backup");
        let v: String = conn
            .query_row("SELECT value FROM settings WHERE key = 'store_name'", [], |r| r.get(0))
            .expect("row");
        assert_eq!(v, "Zaxira Do'koni");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_is_copied_to_the_second_folder_when_configured() {
        let dir = test_dir("backup-main");
        let dir2 = test_dir("backup-usb");
        let db = Database::open_in_memory().expect("db");
        db.set_setting(SETTING_BACKUP_DIR2, &dir2.to_string_lossy()).expect("setting");
        let path = db.backup_database(&dir).expect("backup");
        let copy = dir2.join(path.file_name().expect("name"));
        assert!(copy.exists(), "second copy exists");
        assert!(verify_db_file(&copy).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
    }

    #[test]
    fn a_broken_second_folder_does_not_fail_the_backup() {
        let dir = test_dir("backup-main2");
        let blocker = test_dir("backup-blocker").join("file.txt");
        std::fs::write(&blocker, b"x").expect("write");
        let db = Database::open_in_memory().expect("db");
        // A path below a regular file can never be created.
        db.set_setting(SETTING_BACKUP_DIR2, &blocker.join("sub").to_string_lossy()).expect("setting");
        assert!(db.backup_database(&dir).is_ok());
        assert!(db.get_setting(SETTING_LAST_BACKUP2_ERROR).expect("get").is_some_and(|v| !v.is_empty()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_file_does_not_pass_verification_and_is_skipped_by_newest_valid() {
        let dir = test_dir("backup-valid");
        let db = Database::open_in_memory().expect("db");
        let good = db.backup_database(&dir).expect("backup");
        // A newer but garbage "backup".
        let newer = dir.join(backup_file_name(Utc::now() + ChronoDuration::minutes(5)));
        std::fs::write(&newer, vec![0x41u8; 4096]).expect("write");
        assert!(verify_db_file(&newer).is_err());
        assert_eq!(newest_valid_backup(&dir), Some(good));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_keeps_a_copy_of_the_damaged_file_and_installs_the_backup() {
        let dir = test_dir("restore");
        let backups = dir.join("backups");
        let source = Database::open_in_memory().expect("db");
        source.set_setting("store_name", "Tiklangan").expect("setting");
        let backup = source.backup_database(&backups).expect("backup");

        let db_path = dir.join("baribiz.db");
        std::fs::write(&db_path, b"this is not a database").expect("damaged");
        std::fs::write(dir.join("baribiz.db-wal"), b"stale wal").expect("wal");
        let damaged = restore_from_backup(&db_path, &backup, Utc::now()).expect("restore");

        assert_eq!(std::fs::read(damaged.join("baribiz.db")).expect("kept"), b"this is not a database");
        assert!(damaged.join("baribiz.db-wal").exists(), "the stale WAL is kept aside, not replayed");
        assert!(!dir.join("baribiz.db-wal").exists());
        assert!(verify_db_file(&db_path).is_ok());
        let reopened = Database::open(&db_path).expect("open restored");
        assert_eq!(reopened.get_setting("store_name").expect("get").as_deref(), Some("Tiklangan"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_refuses_a_damaged_backup_and_touches_nothing() {
        let dir = test_dir("restore-bad");
        let db_path = dir.join("baribiz.db");
        std::fs::write(&db_path, b"current").expect("current");
        let bad = dir.join(backup_file_name(Utc::now()));
        std::fs::write(&bad, vec![0u8; 2048]).expect("bad");
        assert!(restore_from_backup(&db_path, &bad, Utc::now()).is_err());
        assert_eq!(std::fs::read(&db_path).expect("read"), b"current");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
