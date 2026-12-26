//! Cloud "presence" calls of the sync worker: the 5-minute heartbeat and the kassa number agreement.
//! Both are best effort: any failure (offline, 401, 404/501 from an old or local server) is swallowed and never
//! touches the UI thread or the sale paths.

use crate::db::remote::{MAX_KASSA_NO, SETTING_KASSA_NO};
use crate::db::Database;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use tracing::{debug, warn};

/// Heartbeat period.
const HEARTBEAT_SECS: i64 = 300;
/// Retry spacing of the kassa number call while it keeps failing transiently.
const KASSA_NO_RETRY_SECS: i64 = 60;
/// Settings key written at startup with the `quick_check` outcome (`1` / `0`).
pub const SETTING_QUICK_CHECK_OK: &str = "quick_check_ok";

static LAST_HEARTBEAT_UNIX: AtomicI64 = AtomicI64::new(0);
static LAST_KASSA_NO_TRY_UNIX: AtomicI64 = AtomicI64::new(0);
static KASSA_NO_DONE: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct HeartbeatBody {
    pub version: String,
    pub pending: i64,
    pub failed: i64,
    pub last_backup_at: Option<String>,
    pub quick_check_ok: Option<bool>,
    pub kassa_no: i64,
}

/// True when 5 minutes have passed since the last attempt (`0` = never attempted).
pub fn heartbeat_due(last_unix: i64, now_unix: i64) -> bool {
    last_unix <= 0 || now_unix - last_unix >= HEARTBEAT_SECS || now_unix < last_unix
}

pub fn build_heartbeat(db: &Database) -> HeartbeatBody {
    HeartbeatBody {
        version: crate::diagnostics::app_version_text(),
        pending: db.pending_outbox_count().unwrap_or(0),
        failed: db.failed_outbox_count().unwrap_or(0),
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
    }
}

/// Sends the heartbeat when it is due. The attempt time is stored BEFORE sending, so a failure simply waits for
/// the next period. The reply is ignored (404/501 included).
pub async fn maybe_send_heartbeat(db: &Database, client: &reqwest::Client, base_url: &str, device_id: &str, token: &str) {
    let now = chrono::Utc::now().timestamp();
    if !heartbeat_due(LAST_HEARTBEAT_UNIX.load(Ordering::Relaxed), now) {
        return;
    }
    LAST_HEARTBEAT_UNIX.store(now, Ordering::Relaxed);
    let body = build_heartbeat(db);
    let url = format!("{base_url}/api/v1/heartbeat");
    match super::worker::identity(db, client.post(&url), device_id, token).json(&body).send().await {
        Ok(resp) => debug!(status = %resp.status(), "Heartbeat yuborildi"),
        Err(err) => debug!(error = %err, "Heartbeat yuborilmadi"),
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

    #[test]
    fn heartbeat_body_uses_local_sources() {
        let db = Database::open_in_memory().unwrap();
        let b = build_heartbeat(&db);
        assert_eq!(b.kassa_no, 1);
        assert_eq!(b.quick_check_ok, None);
        assert_eq!(b.last_backup_at, None);
        assert_eq!(b.failed, 0);
        db.set_setting(SETTING_QUICK_CHECK_OK, "0").unwrap();
        db.set_setting(crate::backup::SETTING_LAST_BACKUP_AT, "2026-12-26T10:00:00+00:00").unwrap();
        db.set_setting(SETTING_KASSA_NO, "3").unwrap();
        let b = build_heartbeat(&db);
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
