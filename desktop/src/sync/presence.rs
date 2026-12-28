//! Cloud "presence" calls of the sync worker: the heartbeat (every 5 minutes, and at once on a notable change),
//! remote device commands carried in its reply, and the kassa number agreement.
//! All are best effort: any failure (offline, 401, 404/501 from an old or local server) is swallowed and never
//! touches the UI thread or the sale paths.

use super::telemetry::{self, DeviceCommand, HeartbeatReply};
use crate::db::remote::{MAX_KASSA_NO, SETTING_KASSA_NO};
use crate::db::Database;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use tracing::{debug, info, warn};

/// Heartbeat period.
const HEARTBEAT_SECS: i64 = 300;
/// Minimum spacing of the extra heartbeats sent on a notable change (printer fault, new failed events).
const EVENT_HEARTBEAT_GAP_SECS: i64 = 60;
/// Minimum spacing of diagnostics uploads (a repeated command is answered by the next one).
const DIAGNOSTICS_GAP_SECS: i64 = 60;
/// Retry spacing of the kassa number call while it keeps failing transiently.
const KASSA_NO_RETRY_SECS: i64 = 60;
/// Settings key written at startup with the `quick_check` outcome (`1` / `0`).
pub const SETTING_QUICK_CHECK_OK: &str = "quick_check_ok";

static LAST_HEARTBEAT_UNIX: AtomicI64 = AtomicI64::new(0);
/// What the last sent heartbeat said about the printer / failed events (the base of "notable change").
static SENT_PRINTER_FAULT: AtomicBool = AtomicBool::new(false);
static SENT_FAILED: AtomicI64 = AtomicI64::new(-1);
static LAST_DIAGNOSTICS_UNIX: AtomicI64 = AtomicI64::new(0);
static LAST_KASSA_NO_TRY_UNIX: AtomicI64 = AtomicI64::new(0);
static KASSA_NO_DONE: AtomicBool = AtomicBool::new(false);

/// Body of `POST /api/v1/heartbeat`. The first six fields are the original protocol; the rest (telemetry v2) are
/// additive, and old servers ignore unknown JSON fields.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct HeartbeatBody {
    pub version: String,
    pub pending: i64,
    pub failed: i64,
    pub last_backup_at: Option<String>,
    pub quick_check_ok: Option<bool>,
    pub kassa_no: i64,
    /// Plain semver (`version` carries the git sha as well).
    pub app_version: String,
    pub os_version: String,
    pub uptime_sec: i64,
    /// The kassa's own clock (RFC3339 UTC): the server computes the clock skew from it.
    pub client_time: String,
    pub outbox_pending: i64,
    pub outbox_failed: i64,
    pub oldest_pending_age_sec: Option<i64>,
    pub last_sync_ok_at: Option<String>,
    /// Newest ERROR line of the app log, PII-masked, at most 300 characters.
    pub last_error: Option<String>,
    pub db_size_bytes: Option<i64>,
    pub free_disk_bytes: Option<i64>,
    /// Cached daily `PRAGMA integrity_check`: `ok` or the first problem.
    pub integrity_check: Option<String>,
    /// `ok` / `offline` / `paper_out` / `error` / `unknown`.
    pub printer_status: String,
    /// `spooler` / `usb`.
    pub printer_transport: String,
    /// HID scanners cannot be detected; `None` = not known.
    pub scanner_connected: Option<bool>,
    pub license_state: String,
    pub license_days_left: Option<i64>,
    pub crash_count_24h: i64,
}

/// Everything the heartbeat needs that does not come from the database (injected so tests stay pure).
pub struct HeartbeatEnv {
    pub now: chrono::DateTime<chrono::Utc>,
    pub uptime_sec: i64,
    pub os_version: String,
    pub printer_status: &'static str,
    pub printer_transport: &'static str,
    pub scanner_connected: Option<bool>,
    pub license_state: &'static str,
    pub license_days_left: Option<i64>,
    /// Unix seconds of the last accepted cloud call this run (`0` = none yet).
    pub last_sync_ok_unix: i64,
    pub log_text: String,
    pub free_disk_bytes: Option<u64>,
}

impl HeartbeatEnv {
    /// The live values of this process.
    pub fn live(db: &Database) -> Self {
        let (license_state, license_days_left) = telemetry::license_label(&crate::license::current_state(db));
        HeartbeatEnv {
            now: chrono::Utc::now(),
            uptime_sec: telemetry::uptime_secs(),
            os_version: telemetry::os_version(),
            printer_status: telemetry::printer_status(),
            printer_transport: telemetry::printer_transport(),
            scanner_connected: None,
            license_state,
            license_days_left,
            last_sync_ok_unix: telemetry::last_sync_ok_unix(),
            log_text: telemetry::heartbeat_log_text(),
            free_disk_bytes: telemetry::data_dir().and_then(|d| telemetry::free_disk_bytes(&d)),
        }
    }
}

/// True when 5 minutes have passed since the last attempt (`0` = never attempted).
pub fn heartbeat_due(last_unix: i64, now_unix: i64) -> bool {
    last_unix <= 0 || now_unix - last_unix >= HEARTBEAT_SECS || now_unix < last_unix
}

/// A change the vendor must see before the next periodic heartbeat: the printer just went into a fault, or more
/// events failed than the last heartbeat reported (`prev_failed < 0` = nothing sent yet).
pub fn notable_change(prev_printer_fault: bool, printer_fault: bool, prev_failed: i64, failed: i64) -> bool {
    (printer_fault && !prev_printer_fault) || (prev_failed >= 0 && failed > prev_failed)
}

/// The periodic heartbeat, or an extra one on a notable change, but never more often than once a minute.
pub fn should_send(last_unix: i64, now_unix: i64, notable: bool) -> bool {
    heartbeat_due(last_unix, now_unix)
        || (notable && (now_unix < last_unix || now_unix - last_unix >= EVENT_HEARTBEAT_GAP_SECS))
}

pub fn build_heartbeat(db: &Database) -> HeartbeatBody {
    build_heartbeat_with(db, &HeartbeatEnv::live(db))
}

pub fn build_heartbeat_with(db: &Database, env: &HeartbeatEnv) -> HeartbeatBody {
    let pending = db.pending_outbox_count().unwrap_or(0);
    let failed = db.failed_outbox_count().unwrap_or(0);
    let last_sync_ok_at = if env.last_sync_ok_unix > 0 {
        chrono::DateTime::from_timestamp(env.last_sync_ok_unix, 0).map(|t| t.to_rfc3339())
    } else {
        db.last_outbox_synced_at().ok().flatten()
    };
    HeartbeatBody {
        version: crate::diagnostics::app_version_text(),
        pending,
        failed,
        last_backup_at: db
            .get_setting(crate::backup::SETTING_LAST_BACKUP_AT)
            .ok()
            .flatten()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty()),
        quick_check_ok: match db.get_setting(SETTING_QUICK_CHECK_OK).ok().flatten().as_deref().map(str::trim) {
            Some("1") => Some(true),
            Some("0") => Some(false),
            _ => None,
        },
        kassa_no: db.kassa_no(),
        app_version: crate::diagnostics::APP_VERSION.to_string(),
        os_version: env.os_version.clone(),
        uptime_sec: env.uptime_sec.max(0),
        client_time: env.now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        outbox_pending: pending,
        outbox_failed: failed,
        oldest_pending_age_sec: telemetry::oldest_pending_created_at(db)
            .and_then(|t| telemetry::age_secs(&t, env.now)),
        last_sync_ok_at,
        last_error: telemetry::last_error_line(&env.log_text),
        db_size_bytes: telemetry::db_size_bytes(db),
        free_disk_bytes: env.free_disk_bytes.map(|v| i64::try_from(v).unwrap_or(i64::MAX)),
        integrity_check: telemetry::integrity_result(db),
        printer_status: env.printer_status.to_string(),
        printer_transport: env.printer_transport.to_string(),
        scanner_connected: env.scanner_connected,
        license_state: env.license_state.to_string(),
        license_days_left: env.license_days_left,
        crash_count_24h: telemetry::crash_count_24h(db, env.now),
    }
}

/// Sends the heartbeat when it is due (or a notable change happened). The attempt time is stored BEFORE sending,
/// so a failure simply waits for the next period. Commands in the reply are executed; anything else is ignored
/// (404/501 included).
pub async fn maybe_send_heartbeat(db: &Database, client: &reqwest::Client, base_url: &str, device_id: &str, token: &str) {
    let now = chrono::Utc::now().timestamp();
    let printer_fault = telemetry::printer_is_fault(telemetry::printer_status());
    let failed = db.failed_outbox_count().unwrap_or(0);
    let notable = notable_change(
        SENT_PRINTER_FAULT.load(Ordering::Relaxed),
        printer_fault,
        SENT_FAILED.load(Ordering::Relaxed),
        failed,
    );
    if !should_send(LAST_HEARTBEAT_UNIX.load(Ordering::Relaxed), now, notable) {
        return;
    }
    LAST_HEARTBEAT_UNIX.store(now, Ordering::Relaxed);
    SENT_PRINTER_FAULT.store(printer_fault, Ordering::Relaxed);
    SENT_FAILED.store(failed, Ordering::Relaxed);
    telemetry::maybe_start_integrity_check(db, now);
    let body = build_heartbeat(db);
    let url = format!("{base_url}/api/v1/heartbeat");
    match super::worker::identity(db, client.post(&url), device_id, token).json(&body).send().await {
        Ok(resp) if resp.status().is_success() => {
            telemetry::note_sync_ok();
            let reply = resp.json::<HeartbeatReply>().await.unwrap_or_default();
            debug!(commands = reply.commands.len(), notable, "Heartbeat yuborildi");
            for cmd in &reply.commands {
                run_command(db, client, base_url, device_id, token, cmd, &body).await;
            }
        }
        Ok(resp) => debug!(status = %resp.status(), "Heartbeat qabul qilinmadi"),
        Err(err) => debug!(error = %err, "Heartbeat yuborilmadi"),
    }
}

/// True when a diagnostics upload may run now (at most one per minute).
pub fn diagnostics_allowed(last_unix: i64, now_unix: i64) -> bool {
    last_unix <= 0 || now_unix < last_unix || now_unix - last_unix >= DIAGNOSTICS_GAP_SECS
}

/// Body of `POST /api/v1/devices/diagnostics`.
#[derive(Serialize)]
struct DiagnosticsUpload<'a> {
    command_id: &'a str,
    diagnostics: &'a telemetry::DiagnosticsBundle,
}

/// Executes one remote command. Unknown kinds are ignored (a newer server; this build cannot do them).
async fn run_command(
    db: &Database,
    client: &reqwest::Client,
    base_url: &str,
    device_id: &str,
    token: &str,
    cmd: &DeviceCommand,
    heartbeat: &HeartbeatBody,
) {
    if cmd.kind != telemetry::CMD_SEND_DIAGNOSTICS {
        debug!(kind = %cmd.kind, "Noma'lum qurilma buyrug'i e'tiborsiz qoldirildi");
        return;
    }
    let now = chrono::Utc::now();
    if !diagnostics_allowed(LAST_DIAGNOSTICS_UNIX.load(Ordering::Relaxed), now.timestamp()) {
        return;
    }
    LAST_DIAGNOSTICS_UNIX.store(now.timestamp(), Ordering::Relaxed);
    let telemetry_json = serde_json::to_value(heartbeat).unwrap_or_default();
    let bundle = telemetry::build_diagnostics(db, telemetry_json, &telemetry::diagnostics_log_text(), now);
    let body = DiagnosticsUpload { command_id: &cmd.id, diagnostics: &bundle };
    let url = format!("{base_url}/api/v1/devices/diagnostics");
    match super::worker::identity(db, client.post(&url), device_id, token).json(&body).send().await {
        Ok(resp) if resp.status().is_success() => info!("Diagnostika paketi serverga yuborildi"),
        Ok(resp) => debug!(status = %resp.status(), "Diagnostika paketi qabul qilinmadi"),
        Err(err) => debug!(error = %err, "Diagnostika paketi yuborilmadi"),
    }
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct KassaNoAnswer {
    pub kassa_no: i64,
    #[serde(default)]
    pub conflict: bool,
    #[serde(default)]
    pub suggested: Option<i64>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum KassaNoReply {
    Answer(KassaNoAnswer),
    /// 404/501: old or local server; nothing to agree on.
    Unsupported,
    /// Offline, 401, 5xx, bad JSON: try again later.
    Retry,
}

#[derive(Debug, PartialEq, Eq)]
pub enum KassaNoAction {
    /// The local number was unset: take the server's.
    Adopt(i64),
    /// Conflict: warn the owner, change nothing.
    Warn { preferred: i64, suggested: Option<i64> },
    Nothing,
}

/// The locally stored preferred number; `None` when unset or unusable.
fn local_preferred(db: &Database) -> Option<i64> {
    db.get_setting(SETTING_KASSA_NO)
        .ok()
        .flatten()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|n| (1..=MAX_KASSA_NO).contains(n))
}

/// Pure decision on a server answer.
pub fn decide_kassa_no(local: Option<i64>, answer: &KassaNoAnswer) -> KassaNoAction {
    match local {
        None => {
            if (1..=MAX_KASSA_NO).contains(&answer.kassa_no) {
                KassaNoAction::Adopt(answer.kassa_no)
            } else {
                KassaNoAction::Nothing
            }
        }
        Some(preferred) if answer.conflict => KassaNoAction::Warn { preferred, suggested: answer.suggested },
        Some(_) => KassaNoAction::Nothing,
    }
}

/// One kassa number agreement round with an injected `fetch(preferred)`. Returns true when finished (do not call
/// again this run); false when it should be retried (transient failure).
pub async fn sync_kassa_no<F, Fut>(db: &Database, fetch: F) -> bool
where
    F: FnOnce(Option<i64>) -> Fut,
    Fut: Future<Output = KassaNoReply>,
{
    let local = local_preferred(db);
    match fetch(local).await {
        KassaNoReply::Unsupported => true,
        KassaNoReply::Retry => false,
        KassaNoReply::Answer(answer) => {
            match decide_kassa_no(local, &answer) {
                KassaNoAction::Adopt(n) => {
                    if let Err(err) = db.set_setting(SETTING_KASSA_NO, &n.to_string()) {
                        warn!(error = %err, "Kassa raqamini saqlab bo'lmadi");
                    }
                }
                KassaNoAction::Warn { preferred, suggested } => {
                    let hint = match suggested {
                        Some(s) => format!("Bo'sh raqam: K{s}. Sozlamalarda kassa raqamini o'zgartiring"),
                        None => "Sozlamalarda kassa raqamini o'zgartiring".to_string(),
                    };
                    db.record_warn(
                        "Kassa raqami band",
                        &format!("K{preferred} raqami boshqa kassada ham ishlatilmoqda. {hint}"),
                        "kassa-no",
                    );
                }
                KassaNoAction::Nothing => {}
            }
            true
        }
    }
}

/// Runs the kassa number round once per run (after the first healthy cloud answer), retrying no faster than
/// every minute while it fails transiently.
pub async fn maybe_sync_kassa_no(db: &Database, client: &reqwest::Client, base_url: &str, device_id: &str, token: &str) {
    if KASSA_NO_DONE.load(Ordering::Relaxed) {
        return;
    }
    let now = chrono::Utc::now().timestamp();
    let last = LAST_KASSA_NO_TRY_UNIX.load(Ordering::Relaxed);
    if last > 0 && now >= last && now - last < KASSA_NO_RETRY_SECS {
        return;
    }
    LAST_KASSA_NO_TRY_UNIX.store(now, Ordering::Relaxed);
    let url = format!("{base_url}/api/v1/devices/kassa-no");
    let done = sync_kassa_no(db, |preferred| async move {
        let body = match preferred {
            Some(n) => serde_json::json!({ "preferred": n }),
            None => serde_json::json!({}),
        };
        match super::worker::identity(db, client.post(&url), device_id, token).json(&body).send().await {
            Ok(resp) if resp.status().is_success() => match resp.json::<KassaNoAnswer>().await {
                Ok(a) => KassaNoReply::Answer(a),
                Err(_) => KassaNoReply::Retry,
            },
            Ok(resp) if matches!(resp.status().as_u16(), 404 | 501) => KassaNoReply::Unsupported,
            _ => KassaNoReply::Retry,
        }
    })
    .await;
    if done {
        KASSA_NO_DONE.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run<T>(f: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(f)
    }

    fn answer(n: i64, conflict: bool, suggested: Option<i64>) -> KassaNoAnswer {
        KassaNoAnswer { kassa_no: n, conflict, suggested }
    }

    #[test]
    fn heartbeat_is_due_every_five_minutes() {
        assert!(heartbeat_due(0, 1000));
        assert!(!heartbeat_due(1000, 1299));
        assert!(heartbeat_due(1000, 1300));
        assert!(heartbeat_due(1000, 500), "clock moved back: send");
    }

    fn env() -> HeartbeatEnv {
        HeartbeatEnv {
            now: chrono::DateTime::parse_from_rfc3339("2026-12-28T10:00:00Z").unwrap().with_timezone(&chrono::Utc),
            uptime_sec: 3600,
            os_version: "Windows 10 Pro 22H2 (build 19045)".into(),
            printer_status: "paper_out",
            printer_transport: "spooler",
            scanner_connected: None,
            license_state: "trial",
            license_days_left: Some(5),
            last_sync_ok_unix: 0,
            log_text: "2026-12-28T09:00:00Z ERROR a: mijoz tel 901234567\n2026-12-28T09:01:00Z  INFO a: ok\n".into(),
            free_disk_bytes: Some(10_000_000_000),
        }
    }

    #[test]
    fn heartbeat_v2_fields_come_from_env_and_database() {
        let db = Database::open_in_memory().unwrap();
        let b = build_heartbeat_with(&db, &env());
        assert_eq!(b.app_version, crate::diagnostics::APP_VERSION);
        assert_eq!(b.client_time, "2026-12-28T10:00:00Z");
        assert_eq!(b.uptime_sec, 3600);
        assert_eq!(b.os_version, "Windows 10 Pro 22H2 (build 19045)");
        assert_eq!(b.printer_status, "paper_out");
        assert_eq!(b.printer_transport, "spooler");
        assert_eq!(b.scanner_connected, None);
        assert_eq!(b.license_state, "trial");
        assert_eq!(b.license_days_left, Some(5));
        assert_eq!(b.free_disk_bytes, Some(10_000_000_000));
        assert_eq!(b.last_error.as_deref(), Some("2026-12-28T09:00:00Z ERROR a: mijoz tel ***"));
        assert_eq!(b.integrity_check, None);
        assert_eq!(b.crash_count_24h, 0);
        assert_eq!(b.outbox_pending, b.pending);
        assert_eq!(b.outbox_failed, b.failed);
        assert_eq!(b.oldest_pending_age_sec.is_some(), b.outbox_pending > 0);
        assert!(b.db_size_bytes.unwrap_or(0) > 0);

        db.set_setting(telemetry::SETTING_INTEGRITY_RESULT, "ok").unwrap();
        let mut e = env();
        e.last_sync_ok_unix = 1_798_452_000;
        let b = build_heartbeat_with(&db, &e);
        assert_eq!(b.integrity_check.as_deref(), Some("ok"));
        assert_eq!(b.last_sync_ok_at.as_deref(), Some("2026-12-28T10:00:00+00:00"));
        let json = serde_json::to_value(&b).unwrap();
        for k in ["version", "pending", "failed", "kassa_no", "client_time", "printer_status", "crash_count_24h"] {
            assert!(json.get(k).is_some(), "{k}");
        }
    }

    #[test]
    fn crashes_of_the_last_day_and_oldest_pending_age_are_counted() {
        let db = Database::open_in_memory().unwrap();
        let e = env();
        let recent = (e.now - chrono::Duration::hours(2)).to_rfc3339();
        let old = (e.now - chrono::Duration::hours(30)).to_rfc3339();
        let queued = (e.now - chrono::Duration::minutes(10)).to_rfc3339();
        db.with_conn(|conn| {
            conn.execute("DELETE FROM sync_outbox", [])?;
            for (id, at, level) in [("c1", &recent, "crash"), ("c2", &old, "crash"), ("c3", &recent, "error")] {
                conn.execute(
                    "INSERT INTO crash_logs (id, device_id, title, message, occurred_at, level)
                     VALUES (?1, 'd', 't', 'm', ?2, ?3)",
                    rusqlite::params![id, at, level],
                )?;
            }
            conn.execute(
                "INSERT INTO sync_outbox (id, event_type, entity_id, payload, created_at, status)
                 VALUES ('o1', 'sale', 's1', '{}', ?1, 'pending')",
                rusqlite::params![queued],
            )?;
            Ok(())
        })
        .unwrap();
        let b = build_heartbeat_with(&db, &e);
        assert_eq!(b.crash_count_24h, 1);
        assert_eq!(b.outbox_pending, 1);
        assert_eq!(b.oldest_pending_age_sec, Some(600));
    }

    #[test]
    fn notable_changes_trigger_rate_limited_heartbeats() {
        assert!(notable_change(false, true, 0, 0), "printer went into a fault");
        assert!(!notable_change(true, true, 0, 0), "still faulty: already reported");
        assert!(notable_change(false, false, 1, 2), "more failed events");
        assert!(!notable_change(false, false, 2, 2));
        assert!(!notable_change(false, false, -1, 5), "nothing sent yet: the periodic beat covers it");
        assert!(should_send(0, 1000, false), "first beat");
        assert!(!should_send(1000, 1030, true), "within a minute: wait");
        assert!(should_send(1000, 1060, true));
        assert!(!should_send(1000, 1200, false));
        assert!(should_send(1000, 1300, false), "periodic");
        assert!(diagnostics_allowed(0, 10));
        assert!(!diagnostics_allowed(100, 130));
        assert!(diagnostics_allowed(100, 160));
    }

    #[test]
    fn heartbeat_body_uses_local_sources() {
        let db = Database::open_in_memory().unwrap();
        let b = build_heartbeat_with(&db, &env());
        assert_eq!(b.kassa_no, 1);
        assert_eq!(b.quick_check_ok, None);
        assert_eq!(b.last_backup_at, None);
        assert_eq!(b.failed, 0);
        db.set_setting(SETTING_QUICK_CHECK_OK, "0").unwrap();
        db.set_setting(crate::backup::SETTING_LAST_BACKUP_AT, "2026-12-26T10:00:00+00:00").unwrap();
        db.set_setting(SETTING_KASSA_NO, "3").unwrap();
        let b = build_heartbeat_with(&db, &env());
        assert_eq!(b.quick_check_ok, Some(false));
        assert_eq!(b.last_backup_at.as_deref(), Some("2026-12-26T10:00:00+00:00"));
        assert_eq!(b.kassa_no, 3);
        let json = serde_json::to_value(&b).unwrap();
        assert!(json.get("version").is_some() && json.get("pending").is_some());
    }

    #[test]
    fn decision_adopts_only_when_unset_and_warns_only_on_conflict() {
        assert_eq!(decide_kassa_no(None, &answer(4, false, None)), KassaNoAction::Adopt(4));
        assert_eq!(decide_kassa_no(None, &answer(0, false, None)), KassaNoAction::Nothing);
        assert_eq!(decide_kassa_no(Some(2), &answer(2, false, None)), KassaNoAction::Nothing);
        assert_eq!(
            decide_kassa_no(Some(2), &answer(2, true, Some(5))),
            KassaNoAction::Warn { preferred: 2, suggested: Some(5) }
        );
    }

    #[test]
    fn unset_local_number_adopts_the_servers() {
        let db = Database::open_in_memory().unwrap();
        let seen = std::sync::Mutex::new(Vec::<Option<i64>>::new());
        let done = run(sync_kassa_no(&db, |p| {
            seen.lock().unwrap().push(p);
            async { KassaNoReply::Answer(answer(3, false, None)) }
        }));
        assert!(done);
        assert_eq!(*seen.lock().unwrap(), vec![None]);
        assert_eq!(db.kassa_no(), 3);
    }

    #[test]
    fn conflict_warns_and_keeps_the_local_number() {
        let db = Database::open_in_memory().unwrap();
        db.set_setting(SETTING_KASSA_NO, "2").unwrap();
        let base = db.pending_crash_log_count().unwrap();
        let done = run(sync_kassa_no(&db, |p| {
            assert_eq!(p, Some(2));
            async { KassaNoReply::Answer(answer(2, true, Some(4))) }
        }));
        assert!(done);
        assert_eq!(db.kassa_no(), 2, "never changed automatically");
        assert_eq!(db.pending_crash_log_count().unwrap(), base + 1);
    }

    #[test]
    fn unsupported_finishes_and_failure_retries_without_changes() {
        let db = Database::open_in_memory().unwrap();
        db.set_setting(SETTING_KASSA_NO, "6").unwrap();
        let base = db.pending_crash_log_count().unwrap();
        assert!(run(sync_kassa_no(&db, |_| async { KassaNoReply::Unsupported })));
        assert!(!run(sync_kassa_no(&db, |_| async { KassaNoReply::Retry })));
        assert_eq!(db.kassa_no(), 6);
        assert_eq!(db.pending_crash_log_count().unwrap(), base);
    }
}
