use crate::db::products::Product;
use crate::db::{CrashLogRecord, Database, OutboxEvent};
use crate::updater::UpdaterState;
use super::remote_refresh::RemoteChanges;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use tracing::{debug, info, warn};

#[derive(Clone)]
pub struct SyncState {
    pub is_online: Arc<AtomicBool>,
    pub local_server_ready: Arc<AtomicBool>,
    pub pending_count: Arc<AtomicI64>,
    pub pending_crashes: Arc<AtomicI64>,
    pub catalog_revision: Arc<AtomicU64>,
    /// Unix seconds of the last cycle in which the server answered (0 = never).
    pub last_ok_unix: Arc<AtomicI64>,
    /// Outbox events parked as `failed` (need the owner's attention; see Sozlamalar > Sinxronizatsiya).
    pub failed_count: Arc<AtomicI64>,
    /// Push backoff: no push attempts before this unix second (0 = none). Pull and health checks are unaffected.
    push_backoff_until: Arc<AtomicI64>,
    push_backoff_streak: Arc<AtomicU32>,
    /// Unix seconds of the last push the server answered healthily (0 = never in this run).
    last_push_ok_unix: Arc<AtomicI64>,
    /// Events re-queued because the server's data epoch changed (server restored), not yet announced on screen.
    restore_resent: Arc<AtomicI64>,
    notify: Arc<Notify>,
}

impl SyncState {
    pub fn new(initial_pending: i64) -> Self {
        Self {
            is_online: Arc::new(AtomicBool::new(false)),
            local_server_ready: Arc::new(AtomicBool::new(false)),
            pending_count: Arc::new(AtomicI64::new(initial_pending)),
            pending_crashes: Arc::new(AtomicI64::new(0)),
            catalog_revision: Arc::new(AtomicU64::new(0)),
            last_ok_unix: Arc::new(AtomicI64::new(0)),
            failed_count: Arc::new(AtomicI64::new(0)),
            push_backoff_until: Arc::new(AtomicI64::new(0)),
            push_backoff_streak: Arc::new(AtomicU32::new(0)),
            last_push_ok_unix: Arc::new(AtomicI64::new(0)),
            restore_resent: Arc::new(AtomicI64::new(0)),
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn is_online(&self) -> bool {
        self.is_online.load(Ordering::Relaxed)
    }

    pub fn is_local_server_ready(&self) -> bool {
        self.local_server_ready.load(Ordering::Relaxed)
    }

    pub fn pending_count(&self) -> i64 {
        self.pending_count.load(Ordering::Relaxed)
    }

    /// "14:31" (Tashkent time) of the last successful sync, empty when none happened yet.
    pub fn last_ok_text(&self) -> String {
        let ts = self.last_ok_unix.load(Ordering::Relaxed);
        if ts <= 0 {
            return String::new();
        }
        chrono::DateTime::from_timestamp(ts, 0)
            .map(|d| d.with_timezone(&crate::db::tashkent_offset()).format("%H:%M").to_string())
            .unwrap_or_default()
    }

    /// Clears any push backoff and wakes the worker (owner pressed "Qayta urinish").
    pub fn retry_now(&self) {
        self.push_backoff_streak.store(0, Ordering::Relaxed);
        self.push_backoff_until.store(0, Ordering::Relaxed);
        self.trigger_now();
    }

    pub fn failed_count(&self) -> i64 {
        self.failed_count.load(Ordering::Relaxed)
    }

    fn push_backoff_active(&self) -> bool {
        chrono::Utc::now().timestamp() < self.push_backoff_until.load(Ordering::Relaxed)
    }

    /// A transient push failure (429/408/5xx/401/network): back off exponentially (3 s .. 5 min), honouring a
    /// longer `Retry-After`. Never counts against any event.
    fn note_push_transient(&self, retry_after: Option<i64>) {
        let streak = self.push_backoff_streak.fetch_add(1, Ordering::Relaxed).saturating_add(1);
        let secs = push_backoff_secs(streak).max(retry_after.unwrap_or(0).clamp(0, 600));
        self.push_backoff_until
            .store(chrono::Utc::now().timestamp() + secs, Ordering::Relaxed);
    }

    fn note_push_ok(&self) {
        self.push_backoff_streak.store(0, Ordering::Relaxed);
        self.push_backoff_until.store(0, Ordering::Relaxed);
        self.last_push_ok_unix
            .store(chrono::Utc::now().timestamp(), Ordering::Relaxed);
        super::telemetry::note_sync_ok();
    }

    /// True when the server answered a push healthily in the last 30 minutes (so a lone 5xx is the event's fault,
    /// not an outage).
    fn recent_push_ok(&self) -> bool {
        let last = self.last_push_ok_unix.load(Ordering::Relaxed);
        last > 0 && chrono::Utc::now().timestamp() - last <= 30 * 60
    }

    /// Takes the number of events re-queued after a server restore that the UI has not announced yet (0 = none).
    pub fn take_restore_resent(&self) -> i64 {
        self.restore_resent.swap(0, Ordering::Relaxed)
    }

    pub fn catalog_revision(&self) -> u64 {
        self.catalog_revision.load(Ordering::Relaxed)
    }

    /// Wakes the sync worker immediately (after sale, intake, shift close, or crash).
    pub fn trigger_now(&self) {
        self.notify.notify_one();
    }
}

/// Backoff after `streak` consecutive transient push failures: 3, 6, 12 ... capped at 300 seconds.
fn push_backoff_secs(streak: u32) -> i64 {
    let exp = streak.saturating_sub(1).min(7);
    (3i64 << exp).min(300)
}

/// Only these statuses say "this event itself is bad". Everything else (429, 408, 425, 404, 409, 401/402/403,
/// 5xx ...) is transient or a credentials problem and must never consume an event's attempts.
fn event_rejection_is_permanent(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 400 | 413 | 422)
}

fn retry_after_secs(resp: &reqwest::Response) -> Option<i64> {
    resp.headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<i64>().ok())
}

#[derive(Debug, Serialize)]
struct SyncPushRequest {
    device_id: String,
    events: Vec<OutboxEvent>,
}

#[derive(Debug, Deserialize)]
struct SyncPushResponse {
    #[serde(default)]
    accepted_ids: Vec<String>,
    /// Permanently malformed events the server refused (parked locally as `failed`).
    #[serde(default)]
    rejected_ids: Vec<String>,
    /// Server data epoch (see [`note_server_epoch`]); empty from servers that do not send one.
    #[serde(default)]
    data_epoch: String,
}

/// The part of the `/health` reply the kassa reads.
#[derive(Debug, Deserialize)]
struct HealthReply {
    #[serde(default)]
    data_epoch: String,
}

/// Header carrying the server data epoch on `/health` and push replies (same value as `data_epoch`).
const DATA_EPOCH_HEADER: &str = "X-Data-Epoch";

fn epoch_header(headers: &reqwest::header::HeaderMap) -> String {
    headers
        .get(DATA_EPOCH_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().to_string())
        .unwrap_or_default()
}

/// Applies a data epoch the server reported. When the server was restored from a backup (the epoch changed), the
/// outbox rows synced in the last 30 days are re-queued so the cloud gets them back, and the UI announces how many.
/// Never fails the sync cycle: a database error is only logged.
fn note_server_epoch(db: &Database, state: &SyncState, seen: &str) {
    if seen.trim().is_empty() {
        return;
    }
    match db.apply_server_epoch(seen) {
        Ok(0) => {}
        Ok(n) => {
            warn!(
                count = n,
                epoch = %seen.trim(),
                "Server ma'lumotlari tiklangan (data epoch o'zgardi): oxirgi 30 kunlik hodisalar qayta yuboriladi"
            );
            state.restore_resent.fetch_add(n, Ordering::Relaxed);
            if let Ok(pending) = db.pending_outbox_count() {
                state.pending_count.store(pending, Ordering::Relaxed);
            }
        }
        Err(err) => warn!(error = %err, "Server data epoch saqlanmadi"),
    }
}

#[derive(Debug, Serialize)]
struct CrashBatchRequest {
    device_id: String,
    reports: Vec<CrashLogRecord>,
}

#[derive(Debug, Deserialize)]
struct CrashBatchResponse {
    accepted_ids: Vec<String>,
}

/// Spawns the Offline-First -> Auto-Online background worker:
/// - Operates 100% offline without ever blocking Kassa or Ombor UI.
/// - Probes server health every 5s while offline/pending (10s when idle online) AND wakes immediately on local writes.
/// - The instant connectivity returns (Offline -> Online transition):
///   1. Drains ALL pending `sync_outbox` batches idempotently (up to 500 events/cycle).
///   2. Ships all offline-queued `crash_logs` & error telemetry to `/api/v1/telemetry/crash`.
///   3. Wakes the OTA Updater to check for remote POS updates right away!
pub fn spawn_sync_worker(db: Database, state: SyncState, updater: UpdaterState) {
    tokio::spawn(async move {
        let client = match reqwest::Client::builder()
            .timeout(Duration::from_secs(6))
            .build()
        {
            Ok(c) => c,
            Err(err) => {
                warn!(error = %err, "HTTP sync client yaratilmadi");
                return;
            }
        };

        loop {
            let used_local = run_sync_cycle(&db, &state, &updater, &client).await;

            // Fast 3s cadence when synced with local LAN server or pending items; 4s offline; 8s cloud idle
            let wait_secs = if state.pending_count() > 0
                || state.pending_crashes.load(Ordering::Relaxed) > 0
                || (state.is_online() && used_local)
            {
                3
            } else if !state.is_online() {
                4
            } else {
                8
            };

            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(wait_secs)) => {}
                _ = state.notify.notified() => {
                    debug!("Sync worker tezkor ishga tushdi");
                }
            }
        }
    });
}

fn is_loopback_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u.starts_with("http://127.0.0.1") || u.starts_with("http://localhost")
}

/// The cloud sync URL (no trailing slash). The embedded LAN server lives in the same process and is NOT a sync
/// target: when the stored `sync_url` is a loopback address and our LAN server is the one answering there, the
/// setting is healed back to the default cloud URL (once) so the push/pull loop is never silently switched off.
/// A loopback URL is kept only when it is a deliberately configured development server (nothing of ours listens).
pub(crate) fn cloud_base_url_with(db: &Database, local_server_ready: bool) -> String {
    let stored = db
        .get_setting("sync_url")
        .ok()
        .flatten()
        .unwrap_or_else(|| crate::db::DEFAULT_SERVER_URL.to_string());
    let trimmed = stored.trim().trim_end_matches('/').to_string();
    if is_loopback_url(&trimmed) && local_server_ready {
        let _ = db.set_setting("sync_url", crate::db::DEFAULT_SERVER_URL);
        return crate::db::DEFAULT_SERVER_URL.to_string();
    }
    trimmed
}

pub(crate) async fn run_sync_cycle(
    db: &Database,
    state: &SyncState,
    updater: &UpdaterState,
    client: &reqwest::Client,
) -> bool {
    // Demo rejim: the demo data stays on this computer (no push, pull or telemetry).
    if db.demo_mode() {
        state.is_online.store(false, Ordering::Relaxed);
        return false;
    }
    let was_online = state.is_online();
    let pending_outbox = db.pending_outbox_count().unwrap_or(0);
    let pending_crashes = db.pending_crash_log_count().unwrap_or(0);
    state.pending_count.store(pending_outbox, Ordering::Relaxed);
    state
        .pending_crashes
        .store(pending_crashes, Ordering::Relaxed);
    state
        .failed_count
        .store(db.failed_outbox_count().unwrap_or(0), Ordering::Relaxed);

    // The cloud address. A loopback address (an old Wi-Fi QR run stored one) means "this app's own LAN server",
    // never the cloud: it is replaced by the default cloud URL so push/pull keep running.
    let base_url = cloud_base_url_with(db, state.is_local_server_ready());
    if base_url.is_empty() {
        state.is_online.store(false, Ordering::Relaxed);
        return false;
    }

    // Shop token from the license server (re-read every cycle, so a rotated token applies at once);
    // the legacy per-install token is the fallback when no shop token exists.
    let sync_token = db.effective_sync_token();
    let device_id = db
        .get_setting("device_id")
        .ok()
        .flatten()
        .unwrap_or_else(|| "pos-terminal-1".to_string());
    let is_local_url = is_loopback_url(&base_url);

    // Step 1: Fast health check for external/cloud Go server
    let health_url = format!("{base_url}/health");
    let (reachable, health_epoch) = match client.get(&health_url).send().await {
        Ok(resp) if resp.status().is_success() => {
            // The epoch comes in a header and in the body; the body is only read when the header is missing.
            let from_header = epoch_header(resp.headers());
            let epoch = if from_header.is_empty() {
                resp.json::<HealthReply>().await.map(|h| h.data_epoch).unwrap_or_default()
            } else {
                from_header
            };
            (true, epoch)
        }
        _ => (false, String::new()),
    };

    if !reachable {
        // The "online" light means the CLOUD answers. The built-in Wi-Fi server keeps the phones synced while the
        // cloud is down, but that must never turn the light green: the owner would not see the cloud stopped
        // receiving. (The local server is always up, so it says nothing about the cloud.)
        if was_online {
            info!("Aloqa uzildi — POS avtonom OFLAYN rejimda ishlashda davom etmoqda");
        }
        state.is_online.store(false, Ordering::Relaxed);
        return state.is_local_server_ready();
    }

    let used_local = is_local_url;

    state.is_online.store(true, Ordering::Relaxed);
    state.last_ok_unix.store(chrono::Utc::now().timestamp(), Ordering::Relaxed);
    if !was_online {
        info!(
            url = %base_url,
            pending_outbox = pending_outbox,
            pending_crashes = pending_crashes,
            "Internet/Server ulandi — Oflayn -> Onlayn rejimiga o'tildi!"
        );
        // Trigger immediate OTA update check as soon as we come online
        updater.trigger_check();
    }
    // Before pushing: a restored server gets the recent events back first (they keep their original order).
    note_server_epoch(db, state, &health_epoch);

    // Step 2: Drain all pending sync_outbox batches (up to 10 batches * 50 = 500 events per cycle)
    let push_rounds = if state.push_backoff_active() { 0 } else { 10 };
    for _ in 0..push_rounds {
        let batch = match db.fetch_pending_outbox(50) {
            Ok(b) if !b.is_empty() => b,
            Ok(_) => break,
            Err(err) => {
                warn!(error = %err, "Outbox paketini o'qishda xato");
                break;
            }
        };

        let batch_ids: Vec<String> = batch.iter().map(|e| e.id.clone()).collect();
        let batch_events = batch.clone();
        let push_url = format!("{base_url}/api/v1/sync/push");
        let payload = SyncPushRequest {
            device_id: device_id.clone(),
            events: batch,
        };

        match push_request(db, client, &push_url, &device_id, &sync_token, &payload)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                // Only ids the server explicitly accepted are marked synced. A 200 whose body is not our
                // server's JSON (captive portal, transparent proxy) or lists nothing is NOT a success:
                // the queue stays intact and is retried next cycle.
                let header_epoch = epoch_header(resp.headers());
                let (accepted, rejected, push_epoch) = match resp.json::<SyncPushResponse>().await {
                    Ok(body) if !(body.accepted_ids.is_empty() && body.rejected_ids.is_empty()) => {
                        let epoch = if body.data_epoch.trim().is_empty() { header_epoch } else { body.data_epoch };
                        (body.accepted_ids, body.rejected_ids, epoch)
                    }
                    _ => {
                        warn!("Server javobi noto'g'ri (accepted_ids yo'q) — navbat saqlandi, keyin qayta uriniladi");
                        let _ = db.note_outbox_error(&batch_ids, "noto'g'ri server javobi");
                        state.is_online.store(false, Ordering::Relaxed);
                        break;
                    }
                };
                state.note_push_ok();
                if let Err(err) = db.mark_outbox_synced(&accepted) {
                    warn!(error = %err, "Outbox synced belgilashda xato");
                    break;
                }
                if !rejected.is_empty() {
                    warn!(count = rejected.len(), "Server noto'g'ri hodisalarni rad etdi — 'failed' holatiga o'tkazildi");
                    let _ = db.mark_outbox_rejected(&rejected, "Server rad etdi (noto'g'ri payload)");
                }
                info!(count = accepted.len(), "Outbox muvaffaqiyatli sinxronlandi");
                // The server may have been restored between the health check and this push.
                note_server_epoch(db, state, &push_epoch);
            }
            Ok(resp) => {
                let status = resp.status();
                let retry_after = retry_after_secs(&resp);
                warn!(status = %status, "Sync server xato qaytardi");
                if event_rejection_is_permanent(status) {
                    // 400/413/422: deterministic rejection of an event. Isolate the poison event so healthy
                    // events still sync and only the offending one consumes attempts (parked after
                    // MAX_OUTBOX_ATTEMPTS, visible and retryable in Sozlamalar > Sinxronizatsiya).
                    if batch_events.len() > 1 {
                        let out = isolate_failed_batch(db, state, client, &push_url, &device_id, &sync_token, batch_events).await;
                        if out.transient_stop {
                            state.note_push_transient(None);
                        }
                    } else {
                        let _ = db.mark_outbox_attempt_failed(&batch_ids, &format!("HTTP {status}"));
                    }
                } else if status.is_server_error() && batch_events.len() > 1 {
                    // A 5xx may come from ONE bad event (a server-side bug on its payload): isolate so the
                    // rest keeps flowing. Events are only charged an attempt when others succeed meanwhile.
                    let out = isolate_failed_batch(db, state, client, &push_url, &device_id, &sync_token, batch_events).await;
                    if out.transient_stop {
                        state.is_online.store(false, Ordering::Relaxed);
                        state.note_push_transient(retry_after);
                    }
                } else if status.is_server_error() && state.recent_push_ok() {
                    // A lone event answered 5xx while the server was healthy a moment ago: count an attempt.
                    let _ = db.mark_outbox_attempt_failed(&batch_ids, &format!("HTTP {status}"));
                    state.note_push_transient(retry_after);
                } else {
                    // 401/402/403, 429, 408, 425, 404, 409, 5xx during an outage ...: not the events' fault.
                    // Keep them pending, back off, never count an attempt.
                    let _ = db.note_outbox_error(&batch_ids, &format!("HTTP {status}"));
                    state.is_online.store(false, Ordering::Relaxed);
                    state.note_push_transient(retry_after);
                }
                break;
            }
            Err(err) => {
                state.is_online.store(false, Ordering::Relaxed);
                // Network trouble is transient: keep the queue intact WITHOUT counting an attempt.
                let _ = db.note_outbox_error(&batch_ids, &err.to_string());
                state.note_push_transient(None);
                debug!(error = %err, "Sinxronlash uzildi — navbat saqlanib turibdi");
                return used_local;
            }
        }
    }

    if let Ok(rem) = db.pending_outbox_count() {
        state.pending_count.store(rem, Ordering::Relaxed);
    }
    if let Ok(failed) = db.failed_outbox_count() {
        state.failed_count.store(failed, Ordering::Relaxed);
        if failed > 0 {
            warn!(failed = failed, "Sync navbatida qo'lda ko'rib chiqishni talab qiladigan 'failed' hodisalar bor");
        }
    }

    // Step 3: Ship offline-captured crash reports & error logs to `/api/v1/telemetry/crash`
    if let Ok(crashes) = db.fetch_pending_crash_logs(25) {
        if !crashes.is_empty() {
            let crash_ids: Vec<String> = crashes.iter().map(|c| c.id.clone()).collect();
            let crash_url = format!("{base_url}/api/v1/telemetry/crash");
            let req_body = CrashBatchRequest {
                device_id: device_id.clone(),
                reports: crashes,
            };
            match identity(db, client.post(&crash_url), &device_id, &sync_token)
                .json(&req_body)
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    let accepted = match resp.json::<CrashBatchResponse>().await {
                        Ok(body) if !body.accepted_ids.is_empty() => body.accepted_ids,
                        _ => crash_ids,
                    };
                    let _ = db.mark_crash_logs_synced(&accepted);
                    info!(count = accepted.len(), "Crash/log telemetriyasi serverga yuborildi");
                }
                Ok(resp) => {
                    let _ = db.mark_crash_logs_attempt_failed(&crash_ids);
                    debug!(status = %resp.status(), "Crash telemetry yuborilmadi");
                }
                Err(err) => {
                    let _ = db.mark_crash_logs_attempt_failed(&crash_ids);
                    debug!(error = %err, "Crash telemetry tarmoq xatosi");
                }
            }
        }
    }

    if let Ok(rem_crashes) = db.pending_crash_log_count() {
        state.pending_crashes.store(rem_crashes, Ordering::Relaxed);
    }

    // Step 3a: a young kassa (or the owner's "Serverdan tiklash") imports the shop from the restore snapshot first;
    // the pull then continues from the snapshot's cursor instead of replaying the server log from 0. While the
    // bootstrap is still pending (network trouble, unsent local events) the pull waits.
    let (pull_allowed, bootstrapped) = super::bootstrap::maybe_run(db, client, &base_url, &device_id, &sync_token).await;
    // What the snapshot / pull changed, for the live UI refresh (signalled once, after everything committed).
    let mut remote = RemoteChanges::NONE;
    if bootstrapped {
        remote.add(RemoteChanges::ALL);
    }

    // Step 3b (sync protocol v2): pull the other kassas'/phones' events and apply them to this database.
    if pull_allowed && pull_remote_events(db, client, &base_url, &device_id, &sync_token, &mut remote).await {
        remote.add(RemoteChanges::PRODUCTS);
    }
    if remote.contains(RemoteChanges::PRODUCTS) {
        state.catalog_revision.fetch_add(1, Ordering::Relaxed);
    }
    super::remote_refresh::signal(remote);

    // Step 3c: kassa number agreement (once after the first successful auth) and the 5-minute heartbeat.
    // Both swallow every error; neither touches the UI thread.
    super::presence::maybe_sync_kassa_no(db, client, &base_url, &device_id, &sync_token).await;
    super::presence::maybe_send_heartbeat(db, client, &base_url, &device_id, &sync_token).await;
    // Step 3d (cafe module qr_call): guest calls from table QR cards, every ~10 s only while the module is on.
    crate::cafe::qr_call::maybe_poll(db, client, &base_url, &device_id, &sync_token).await;

    // Step 4: Bidirectional Catalog Pull (ONLY when local outbox is empty so local sales are never overwritten!)
    // Pulls new products, Kirim (intake), Spisaniye, and Inventarizatsiya updates made from Mobile immediately!
    if state.pending_count() == 0 {
        let unauthorized = Arc::new(AtomicBool::new(false));
        let fetched = fetch_all_catalog_pages(|after| {
            let url = catalog_page_url(&base_url, after.as_deref());
            let req = identity(db, client.get(&url), &device_id, &sync_token);
            let unauthorized = Arc::clone(&unauthorized);
            async move {
                match req.send().await {
                    Ok(resp) if resp.status().is_success() => {
                        let next = resp
                            .headers()
                            .get("X-Next-Cursor")
                            .and_then(|v| v.to_str().ok())
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        let items = resp.json::<Vec<Product>>().await.ok()?;
                        Some((items, next))
                    }
                    Ok(resp) => {
                        let status = resp.status();
                        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
                            unauthorized.store(true, Ordering::Relaxed);
                            warn!(status = %status, "Sync token mos kelmadi — remote katalog pull rad etildi");
                        } else {
                            debug!(status = %status, "Remote katalog pull javobi");
                        }
                        None
                    }
                    Err(err) => {
                        debug!(error = %err, "Remote katalog pull tarmoq xatosi");
                        None
                    }
                }
            }
        })
        .await;
        if unauthorized.load(Ordering::Relaxed) {
            state.is_online.store(false, Ordering::Relaxed);
        }
        {
            {
                if let Some(remote_products) = fetched {
                    if remote_products.is_empty() {
                        // First-time bootstrap: if the cloud/LAN server has 0 products while this POS
                        // already has local products in SQLite, publish them once so Mobile sees the
                        // entire POS catalog immediately!
                        if let Ok(local_products) =
                            db.search_products("", crate::db::products::ProductFilter::All, None, 2000)
                        {
                            if !local_products.is_empty() {
                                let seed_events: Vec<OutboxEvent> = local_products
                                    .into_iter()
                                    .filter_map(|p| {
                                        serde_json::to_value(&p).ok().map(|payload| OutboxEvent {
                                            id: format!("seed-{}-{}", device_id, p.id),
                                            event_type: "product_upsert".to_string(),
                                            entity_id: p.id.clone(),
                                            payload,
                                            created_at: p.updated_at,
                                        })
                                    })
                                    .collect();
                                if !seed_events.is_empty() {
                                    let push_url = format!("{base_url}/api/v1/sync/push");
                                    let req_body = SyncPushRequest {
                                        device_id: device_id.clone(),
                                        events: seed_events,
                                    };
                                    if let Ok(r) = push_request(db, client, &push_url, &device_id, &sync_token, &req_body)
                                        .send()
                                        .await
                                    {
                                        if r.status().is_success() {
                                            info!("Boshlang'ich POS katalogi serverga muvaffaqiyatli yuklandi");
                                        }
                                    }
                                }
                            }
                        }
                    } else if db.pending_outbox_count().unwrap_or(1) > 0 {
                        // A sale/intake was enqueued while the GET was in flight: the remote snapshot is
                        // stale for it, so skip this merge (next cycle pulls again once the queue is empty).
                        debug!("Katalog pull o'tkazib yuborildi — GET paytida yangi mahalliy o'zgarish paydo bo'ldi");
                    } else {
                        match db.merge_catalog_snapshot(&remote_products) {
                            Ok(changed) if changed > 0 => {
                                state.catalog_revision.fetch_add(1, Ordering::Relaxed);
                                info!(
                                    changed = changed,
                                    total = remote_products.len(),
                                    "Server/Mobildan ombor katalogi yangilandi"
                                );
                            }
                            Ok(_) => {}
                            Err(err) => {
                                warn!(error = %err, "Remote katalog birlashtirishda xato");
                            }
                        }
                    }
                }
            }
        }
    }
    used_local
}

/// Safety stop for the catalog paging loop (200 pages x 2000 products is far above any shop).
const CATALOG_MAX_PAGES: usize = 200;

/// Percent-encodes an opaque server cursor for use as a query value.
fn encode_query_value(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for b in v.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// One page of the server catalog: `limit=2000`, plus `after=<cursor>` from the previous page's `X-Next-Cursor`.
fn catalog_page_url(base_url: &str, after: Option<&str>) -> String {
    match after {
        Some(c) if !c.is_empty() => format!("{base_url}/api/v1/products?limit=2000&after={}", encode_query_value(c)),
        _ => format!("{base_url}/api/v1/products?limit=2000"),
    }
}

/// Follows `X-Next-Cursor` until the server stops sending it. `fetch(after)` returns the page and the next cursor,
/// or `None` on any failure: then nothing is returned, because merging a partial catalog could hide products.
/// A repeated cursor or more than `CATALOG_MAX_PAGES` pages also gives `None` (a misbehaving server must not loop us).
async fn fetch_all_catalog_pages<F, Fut>(mut fetch: F) -> Option<Vec<Product>>
where
    F: FnMut(Option<String>) -> Fut,
    Fut: std::future::Future<Output = Option<(Vec<Product>, Option<String>)>>,
{
    let mut all: Vec<Product> = Vec::new();
    let mut after: Option<String> = None;
    for _ in 0..CATALOG_MAX_PAGES {
        let (mut items, next) = fetch(after.clone()).await?;
        all.append(&mut items);
        match next {
            None => return Some(all),
            Some(c) => {
                if after.as_deref() == Some(c.as_str()) {
                    return None;
                }
                after = Some(c);
            }
        }
    }
    None
}

/// Every `/sync/push` carries the same identity headers (the cloud checks them when licensing is enforced).
fn push_request(
    db: &Database,
    client: &reqwest::Client,
    push_url: &str,
    device_id: &str,
    sync_token: &str,
    body: &SyncPushRequest,
) -> reqwest::RequestBuilder {
    identity(db, client.post(push_url), device_id, sync_token).json(body)
}

/// Identity headers every sync call carries (the cloud checks them when licensing is enforced).
pub(crate) fn identity(db: &Database, rb: reqwest::RequestBuilder, device_id: &str, sync_token: &str) -> reqwest::RequestBuilder {
    // `X-App-Version` is optional on the server (it records it per device for the owner's device list).
    rb.header("X-Device-ID", device_id)
        .header("X-App-Version", crate::diagnostics::app_version_text())
        .header("X-Kassa-No", db.kassa_no().to_string())
        .header("X-License-Token", crate::license::stored_token(db))
        .header("X-Device-Fingerprint", crate::license::fingerprint_header())
        .bearer_auth(sync_token)
}

const PULL_PAGE_LIMIT: i64 = 200;
/// Upper bound of pages per cycle so one very long history cannot starve the push loop.
const MAX_PULL_PAGES: usize = 50;

/// The pull request URL. `include_self=1` is sent ONLY in own-event recovery mode, never in a normal run.
fn pull_url(base_url: &str, cursor: i64, recover: bool) -> String {
    let mut url = format!("{base_url}/api/v1/sync/pull?cursor={cursor}&limit={PULL_PAGE_LIMIT}");
    if recover {
        url.push_str("&include_self=1");
    }
    url
}

#[derive(Debug, Deserialize)]
struct PullPage {
    events: Vec<serde_json::Value>,
    next_cursor: i64,
    #[serde(default)]
    more: bool,
    /// Highest seq of the shop's server log; absent on older servers (no reset detection then).
    #[serde(default)]
    latest_seq: Option<i64>,
}

/// `GET /api/v1/sync/pull` until `more` is false. Each event is applied in its own transaction (together with its
/// id and the cursor); the page cursor moves only after the whole page is committed. Network errors, 5xx and replies
/// that are not our JSON are transient: the cursor stays and the next tick retries. Returns true when the catalog
/// (stock/products) changed; `changes` collects what the applied events touched (see `remote_refresh`).
async fn pull_remote_events(
    db: &Database,
    client: &reqwest::Client,
    base_url: &str,
    device_id: &str,
    sync_token: &str,
    changes: &mut RemoteChanges,
) -> bool {
    // Deferred stock events (product unknown when they arrived) get another chance first.
    let mut catalog_changed = db.retry_deferred_remote_events();
    // Own-event recovery (restore from backup / power loss / reinstall): ask for this kassa's own events too and
    // re-apply the ones whose record is missing locally. A normal run is unchanged (`recover == false`).
    let recover = db.own_recovery_pending();
    let mut recovered = 0usize;
    let mut reached_end = false;
    for _ in 0..MAX_PULL_PAGES {
        let cursor = db.pull_cursor();
        let url = pull_url(base_url, cursor, recover);
        let resp = match identity(db, client.get(&url), device_id, sync_token).send().await {
            Ok(r) => r,
            Err(err) => {
                debug!(error = %err, "Sync pull tarmoq xatosi");
                break;
            }
        };
        if !resp.status().is_success() {
            debug!(status = %resp.status(), "Sync pull javobi muvaffaqiyatsiz — keyingi urinishda");
            break;
        }
        let page = match resp.json::<PullPage>().await {
            Ok(p) => p,
            Err(err) => {
                warn!(error = %err, "Sync pull javobi noto'g'ri JSON — kursor saqlandi");
                break;
            }
        };
        // The server log was reset (restored/recreated): a stored cursor beyond its latest seq would wait forever.
        // Restart from 0; `applied_remote_events` is kept, so replayed events are skipped, never applied twice.
        if let Some(latest) = page.latest_seq {
            if cursor > latest {
                warn!(cursor, latest_seq = latest, "Sync pull: server jurnali qayta tiklangan — kursor 0 ga qaytarildi");
                db.record_warn(
                    "Sync pull: kursor qayta o'rnatildi",
                    &format!("kursor {cursor} > server latest_seq {latest}"),
                    "",
                );
                if let Err(err) = db.reset_pull_cursor() {
                    warn!(error = %err, "Sync pull kursorini 0 ga qaytarib bo'lmadi");
                    break;
                }
                continue;
            }
        }
        for raw in &page.events {
            let ev: crate::db::remote::RemoteEvent = match serde_json::from_value(raw.clone()) {
                Ok(ev) => ev,
                Err(err) => {
                    warn!(error = %err, "Sync pull: buzilgan hodisa o'tkazib yuborildi");
                    db.record_warn("Sync pull: buzilgan hodisa", &err.to_string(), "");
                    if let Some(seq) = raw.get("seq").and_then(serde_json::Value::as_i64) {
                        let _ = db.advance_pull_cursor(seq);
                    }
                    continue;
                }
            };
            match db.apply_remote_event_mode(&ev, device_id, recover) {
                Ok(crate::db::remote::RemoteOutcome::Applied { catalog_changed: c, warnings }) => {
                    catalog_changed |= c;
                    changes.add(super::remote_refresh::changes_for(&ev.event_type, c));
                    if recover && ev.device_id == device_id {
                        recovered += 1;
                    }
                    for w in warnings {
                        warn!(event = %ev.event_id, "{w}");
                        db.record_warn("Sync pull ogohlantirishi", &w, &ev.event_id);
                    }
                }
                Ok(crate::db::remote::RemoteOutcome::Malformed(reason)) => {
                    warn!(event = %ev.event_id, event_type = %ev.event_type, "Sync pull: hodisa o'tkazib yuborildi: {reason}");
                    db.record_warn(
                        "Sync pull: noto'g'ri hodisa o'tkazib yuborildi",
                        &format!("{}: {reason}", ev.event_type),
                        &ev.event_id,
                    );
                }
                Ok(_) => {}
                Err(err) => {
                    // Transient database trouble: the cursor stays right before this event.
                    warn!(error = %err, event = %ev.event_id, "Sync pull hodisasini qo'llashda xato — keyin qayta uriniladi");
                    return catalog_changed;
                }
            }
        }
        if let Err(err) = db.advance_pull_cursor(page.next_cursor) {
            warn!(error = %err, "Sync pull kursorini saqlab bo'lmadi");
            break;
        }
        if !page.more || page.next_cursor <= cursor {
            reached_end = !page.more;
            break;
        }
    }
    if recover && reached_end {
        // The loyalty ledger also comes back from the restore snapshot (lines whose events are gone from the server
        // log, other kassas included). A transient failure keeps the recovery armed, so the next tick retries.
        if !restore_loyalty_snapshot(db, client, base_url, device_id, sync_token).await {
            return catalog_changed;
        }
        if recovered > 0 {
            db.record_warn(
                "O'z hodisalari serverdan tiklandi",
                &format!("{recovered} ta hodisa (sotuv/kirim/chiqim) mahalliy bazada yo'q edi va serverdan tiklandi"),
                "own-recovery",
            );
        }
        let _ = db.finish_own_recovery();
    }
    catalog_changed
}

/// Pages of the loyalty restore snapshot read per recovery (500 lines each).
pub(super) const MAX_SNAPSHOT_PAGES: usize = 400;

/// `GET /api/v1/restore/snapshot?section=loyalty` URL of one page.
fn loyalty_snapshot_url(base_url: &str, cursor: &str) -> String {
    let mut url = format!("{base_url}/api/v1/restore/snapshot?section=loyalty&limit=500");
    if !cursor.is_empty() {
        url.push_str("&cursor=");
        url.push_str(&urlencode_cursor(cursor));
    }
    url
}

/// The snapshot cursor is base64url (`A-Z a-z 0-9 - _`), safe as is; anything else is percent-encoded.
pub(super) fn urlencode_cursor(c: &str) -> String {
    c.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A reply that means "this server has no loyalty snapshot": an older server answers 400 with exactly
/// `{"error":"invalid_section"}` (backend handlers/restore.go), the JSON store 501, a very old server 404. Nothing to
/// import then: the recovery is complete. Any OTHER 400 (`invalid_cursor`, `invalid_limit`, a proxy page...) is a
/// real problem: the recovery stays armed and retries.
pub(super) fn snapshot_unsupported(status: u16, body: &str) -> bool {
    match status {
        404 | 501 => true,
        400 => serde_json::from_str::<serde_json::Value>(body)
            .ok()
            .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(|e| e == "invalid_section"))
            .unwrap_or(false),
        _ => false,
    }
}

#[derive(Debug, Deserialize)]
struct SnapshotPageDto {
    #[serde(default)]
    items: Vec<serde_json::Value>,
    #[serde(default)]
    next_cursor: String,
    #[serde(default)]
    more: bool,
}

/// Imports the shop's loyalty ledger from the restore snapshot (idempotent `INSERT OR IGNORE`, never queued). True =
/// done (imported, empty, or the server does not offer the section); false = transient trouble, retry later.
async fn restore_loyalty_snapshot(
    db: &Database,
    client: &reqwest::Client,
    base_url: &str,
    device_id: &str,
    sync_token: &str,
) -> bool {
    let mut cursor = String::new();
    let mut inserted = 0usize;
    let mut reached_end = false;
    for _ in 0..MAX_SNAPSHOT_PAGES {
        let url = loyalty_snapshot_url(base_url, &cursor);
        let resp = match identity(db, client.get(&url), device_id, sync_token).send().await {
            Ok(r) => r,
            Err(err) => {
                debug!(error = %err, "Bonus snapshot: tarmoq xatosi");
                return false;
            }
        };
        let status = resp.status();
        if !status.is_success() {
            let code = status.as_u16();
            // Only the small error bodies matter; a failed read is just "not the unsupported answer".
            let body = if matches!(code, 400 | 404 | 501) { resp.text().await.unwrap_or_default() } else { String::new() };
            if snapshot_unsupported(code, &body) {
                return true;
            }
            if code == 400 {
                let head: String = body.chars().take(200).collect();
                warn!(status = %status, body = %head, "Bonus snapshot: server so'rovni rad etdi — keyingi urinishda");
            } else {
                debug!(status = %status, "Bonus snapshot javobi muvaffaqiyatsiz — keyingi urinishda");
            }
            return false;
        }
        let page = match resp.json::<SnapshotPageDto>().await {
            Ok(p) => p,
            Err(err) => {
                warn!(error = %err, "Bonus snapshot: noto'g'ri JSON");
                return false;
            }
        };
        match db.import_loyalty_snapshot(&page.items) {
            Ok(r) => {
                inserted += r.inserted;
                if r.skipped > 0 {
                    warn!(skipped = r.skipped, "Bonus snapshot: noto'g'ri yozuvlar o'tkazib yuborildi");
                }
            }
            Err(err) => {
                warn!(error = %err, "Bonus snapshot yozuvlarini saqlab bo'lmadi");
                return false;
            }
        }
        if !page.more || page.next_cursor.is_empty() || page.next_cursor == cursor {
            reached_end = true;
            break;
        }
        cursor = page.next_cursor;
    }
    if !reached_end {
        // Retrying would read the same first pages again: finish, but say the ledger may be incomplete.
        warn!(
            pages = MAX_SNAPSHOT_PAGES,
            inserted, "Bonus snapshot: sahifalar chegarasiga yetildi — bonus tarixi to'liq tiklanmagan bo'lishi mumkin"
        );
    }
    if inserted > 0 {
        info!(inserted, "Bonus yozuvlari serverdan tiklandi");
    }
    true
}

struct IsolateOutcome {
    /// Events the server answered healthily (accepted or explicitly rejected).
    synced: usize,
    /// Isolation stopped because the trouble looks transient (rate limit, outage, credentials).
    transient_stop: bool,
}

/// Re-sends a failed batch one event at a time so a single poison event cannot block the queue.
/// Only a permanent rejection (400/413/422) consumes an attempt at once. A 5xx on a single event consumes an
/// attempt only if other events of the same round succeeded (otherwise it is an outage). Rate limits and
/// credential errors stop the round without touching any attempt counter.
async fn isolate_failed_batch(
    db: &Database,
    state: &SyncState,
    client: &reqwest::Client,
    push_url: &str,
    device_id: &str,
    sync_token: &str,
    events: Vec<OutboxEvent>,
) -> IsolateOutcome {
    let mut out = IsolateOutcome { synced: 0, transient_stop: false };
    let mut server_errors: Vec<(String, String)> = Vec::new();
    let mut consecutive_5xx = 0usize;
    for ev in events {
        let id = ev.id.clone();
        let body = SyncPushRequest {
            device_id: device_id.to_string(),
            events: vec![ev],
        };
        match push_request(db, client, push_url, device_id, sync_token, &body)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                match resp.json::<SyncPushResponse>().await {
                    Ok(b) if b.rejected_ids.contains(&id) => {
                        let _ = db.mark_outbox_rejected(&[id], "Server rad etdi (noto'g'ri payload)");
                        out.synced += 1;
                        consecutive_5xx = 0;
                    }
                    Ok(b) if b.accepted_ids.contains(&id) => {
                        let _ = db.mark_outbox_synced(&[id]);
                        out.synced += 1;
                        consecutive_5xx = 0;
                    }
                    _ => {
                        let _ = db.note_outbox_error(&[id], "noto'g'ri server javobi");
                    }
                }
            }
            Ok(resp) => {
                let status = resp.status();
                let msg = format!("HTTP {status}");
                if event_rejection_is_permanent(status) {
                    let _ = db.mark_outbox_attempt_failed(&[id], &msg);
                } else if status.is_server_error() {
                    server_errors.push((id, msg));
                    consecutive_5xx += 1;
                    if consecutive_5xx >= 3 && out.synced == 0 {
                        out.transient_stop = true; // looks like an outage, stop multiplying requests
                        break;
                    }
                } else {
                    let _ = db.note_outbox_error(&[id], &msg);
                    out.transient_stop = true; // 429/408/401/404 ...: back off
                    break;
                }
            }
            Err(err) => {
                // Connectivity lost mid-isolation: stop, nothing is counted against the events.
                let _ = db.note_outbox_error(&[id], &err.to_string());
                out.transient_stop = true;
                break;
            }
        }
    }
    for (id, msg) in server_errors {
        if out.synced > 0 {
            let _ = db.mark_outbox_attempt_failed(&[id], &msg);
        } else {
            let _ = db.note_outbox_error(&[id], &msg);
        }
    }
    if out.synced > 0 {
        state.note_push_ok();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn data_epoch_is_read_from_the_header_and_the_bodies() {
        let mut headers = reqwest::header::HeaderMap::new();
        assert_eq!(epoch_header(&headers), "");
        headers.insert("x-data-epoch", reqwest::header::HeaderValue::from_static(" e1 "));
        assert_eq!(epoch_header(&headers), "e1", "header name is case-insensitive, value trimmed");

        let old: SyncPushResponse = serde_json::from_str(r#"{"accepted_ids":["a"],"processed":1}"#).expect("old reply");
        assert_eq!(old.data_epoch, "", "servers without an epoch still parse");
        let new: SyncPushResponse =
            serde_json::from_str(r#"{"accepted_ids":["a"],"processed":1,"data_epoch":"e2"}"#).expect("new reply");
        assert_eq!(new.data_epoch, "e2");
        let health: HealthReply = serde_json::from_str(r#"{"status":"ok","data_epoch":"e3"}"#).expect("health");
        assert_eq!(health.data_epoch, "e3");
        let old_health: HealthReply = serde_json::from_str(r#"{"status":"ok"}"#).expect("old health");
        assert_eq!(old_health.data_epoch, "");
    }

    #[test]
    fn a_new_server_epoch_requeues_synced_events_and_is_announced_once() {
        let db = Database::open_in_memory().expect("db");
        let state = SyncState::new(0);
        db.with_conn(|conn| {
            conn.execute("DELETE FROM sync_outbox", [])?;
            conn.execute(
                "INSERT INTO sync_outbox (id, event_type, entity_id, payload, status, created_at, synced_at)
                 VALUES ('e1', 'sale', 'e1', '{}', 'synced', ?1, ?1)",
                rusqlite::params![chrono::Utc::now().to_rfc3339()],
            )?;
            Ok(())
        })
        .expect("seed");

        note_server_epoch(&db, &state, ""); // a server without an epoch: nothing
        note_server_epoch(&db, &state, "epoch-a"); // first contact: only remembered
        assert_eq!(state.take_restore_resent(), 0);
        assert_eq!(db.pending_outbox_count().expect("count"), 0);

        note_server_epoch(&db, &state, "epoch-b"); // restored server
        assert_eq!(state.pending_count(), 1);
        assert_eq!(state.take_restore_resent(), 1);
        assert_eq!(state.take_restore_resent(), 0, "the toast is shown once");
        note_server_epoch(&db, &state, "epoch-b");
        assert_eq!(state.take_restore_resent(), 0);
    }

    fn page_product(id: &str) -> Product {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": id, "barcode": id, "pack_barcode": null, "category": "x", "pack_qty": 1,
            "min_stock_qty": 0, "cost_price": 0, "sale_price": 1, "pack_sale_price": null,
            "is_marked": false, "is_active": true, "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"
        }))
        .unwrap()
    }

    #[test]
    fn loyalty_snapshot_url_pages_with_the_opaque_cursor() {
        assert_eq!(loyalty_snapshot_url("https://x", ""), "https://x/api/v1/restore/snapshot?section=loyalty&limit=500");
        assert_eq!(
            loyalty_snapshot_url("https://x", "eyJvIjowfQ"),
            "https://x/api/v1/restore/snapshot?section=loyalty&limit=500&cursor=eyJvIjowfQ"
        );
        assert_eq!(urlencode_cursor("a+b/="), "a%2Bb%2F%3D");
        // Old servers (invalid_section), the JSON store and unknown routes: nothing to import, recovery completes.
        assert!(snapshot_unsupported(400, r#"{"error":"invalid_section"}"#));
        assert!(snapshot_unsupported(501, "") && snapshot_unsupported(404, "not found"));
        // Any other 400 keeps the recovery armed (bad cursor / limit, a proxy page, an empty body).
        for body in [r#"{"error":"invalid_cursor"}"#, r#"{"error":"invalid_limit"}"#, "<html>Bad Request</html>", "", r#"{"error":5}"#] {
            assert!(!snapshot_unsupported(400, body), "{body}");
        }
        assert!(!snapshot_unsupported(500, "") && !snapshot_unsupported(401, "") && !snapshot_unsupported(429, ""));
        assert!(!snapshot_unsupported(200, r#"{"error":"invalid_section"}"#));
    }

    #[test]
    fn include_self_is_sent_only_in_recovery_mode() {
        let normal = pull_url("https://x", 12, false);
        assert_eq!(normal, "https://x/api/v1/sync/pull?cursor=12&limit=200");
        assert!(!normal.contains("include_self"));
        let rec = pull_url("https://x", 0, true);
        assert_eq!(rec, "https://x/api/v1/sync/pull?cursor=0&limit=200&include_self=1");
    }

    #[test]
    fn catalog_paging_follows_the_cursor_until_it_is_absent() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let seen = std::sync::Mutex::new(Vec::<Option<String>>::new());
            let got = fetch_all_catalog_pages(|after| {
                seen.lock().unwrap().push(after.clone());
                let page = match after.as_deref() {
                    None => Some((vec![page_product("a"), page_product("b")], Some("c1".to_string()))),
                    Some("c1") => Some((vec![page_product("c")], Some("c2".to_string()))),
                    Some("c2") => Some((vec![page_product("d")], None)),
                    _ => None,
                };
                async move { page }
            })
            .await
            .unwrap();
            let ids: Vec<&str> = got.iter().map(|p| p.id.as_str()).collect();
            assert_eq!(ids, ["a", "b", "c", "d"]);
            assert_eq!(*seen.lock().unwrap(), vec![None, Some("c1".to_string()), Some("c2".to_string())]);

            // a failing page gives nothing (no partial catalog)
            let none = fetch_all_catalog_pages(|after| {
                let page = if after.is_none() { Some((vec![page_product("a")], Some("x".to_string()))) } else { None };
                async move { page }
            })
            .await;
            assert!(none.is_none());

            // a server that repeats its cursor cannot loop us
            let looped = fetch_all_catalog_pages(|_| async { Some((vec![page_product("a")], Some("same".to_string()))) }).await;
            assert!(looped.is_none());
        });
    }

    #[test]
    fn catalog_page_url_keeps_limit_and_encodes_the_cursor() {
        assert_eq!(catalog_page_url("http://s", None), "http://s/api/v1/products?limit=2000");
        assert_eq!(catalog_page_url("http://s", Some("")), "http://s/api/v1/products?limit=2000");
        assert_eq!(catalog_page_url("http://s", Some("ab+/=1")), "http://s/api/v1/products?limit=2000&after=ab%2B%2F%3D1");
    }

    /// Minimal fake sync server: answers 400 to any push whose body contains "poison", 200 otherwise.
    async fn spawn_fake_server() -> String {
        spawn_recording_server(Default::default()).await
    }

    type Requests = Arc<std::sync::Mutex<Vec<String>>>;

    async fn spawn_recording_server(seen: Requests) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else { return };
                let seen = seen.clone();
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut buf = [0u8; 4096];
                    loop {
                        let n = s.read(&mut buf).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        raw.extend_from_slice(&buf[..n]);
                        let text = String::from_utf8_lossy(&raw).to_string();
                        if let Some(pos) = text.find("\r\n\r\n") {
                            let len = text[..pos]
                                .lines()
                                .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                                .unwrap_or(0);
                            if raw.len() >= pos + 4 + len {
                                break;
                            }
                        }
                    }
                    let text = String::from_utf8_lossy(&raw).to_string();
                    seen.lock().unwrap().push(text.clone());
                    let ids: Vec<String> = text
                        .split_once("\r\n\r\n")
                        .and_then(|(_, b)| serde_json::from_str::<serde_json::Value>(b).ok())
                        .and_then(|v| v["events"].as_array().cloned())
                        .map(|a| a.iter().filter_map(|e| e["id"].as_str().map(String::from)).collect())
                        .unwrap_or_default();
                    let accepted_body = serde_json::json!({"accepted_ids": ids, "processed": ids.len()}).to_string();
                    let (status, body) = if text.contains("poison") {
                        ("400 Bad Request", r#"{"error":"bad"}"#)
                    } else {
                        ("200 OK", accepted_body.as_str())
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                });
            }
        });
        format!("http://{addr}/api/v1/sync/push")
    }

    /// Fake server for the pull loop: `/health` is 200, `/api/v1/sync/pull?...` answers via `route`, the rest 404.
    async fn spawn_pull_server(
        seen: Requests,
        route: impl Fn(&str) -> (u16, String) + Send + Sync + 'static,
    ) -> String {
        let route = Arc::new(route);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else { return };
                let (seen, route) = (seen.clone(), route.clone());
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut buf = [0u8; 4096];
                    loop {
                        let n = s.read(&mut buf).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        raw.extend_from_slice(&buf[..n]);
                        if String::from_utf8_lossy(&raw).contains("\r\n\r\n") {
                            break;
                        }
                    }
                    let text = String::from_utf8_lossy(&raw).to_string();
                    seen.lock().unwrap().push(text.clone());
                    let line = text.lines().next().unwrap_or("").to_string();
                    let (status, body) = if line.contains("/health") {
                        (200, "{}".to_string())
                    } else if line.contains("/api/v1/sync/pull") {
                        route(&line)
                    } else {
                        (404, "{}".to_string())
                    };
                    let resp = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                });
            }
        });
        format!("http://{addr}")
    }

    fn pull_event(seq: i64, id: &str, kind: &str, payload: serde_json::Value) -> serde_json::Value {
        serde_json::json!({"seq": seq, "event_id": id, "device_id": "kassa-2", "event_type": kind,
            "entity_id": id, "payload": payload, "created_at": "2026-12-16T10:00:00+00:00"})
    }

    fn stocked_db(url: &str) -> (Database, String) {
        let db = Database::open_in_memory().expect("db");
        db.set_setting("sync_url", url).unwrap();
        let p = db
            .upsert_product(crate::db::products::UpsertProductInput {
                id: None, name: "Fanta".into(), barcode: "900".into(), pack_barcode: None, category: "Ichimliklar".into(),
                pack_qty: 6, stock_qty: 10, min_stock_qty: 1, cost_price: 100, sale_price: 150, pack_sale_price: None, is_marked: false,
            })
            .unwrap();
        let outbox: Vec<String> = db.fetch_pending_outbox(50).unwrap().into_iter().map(|e| e.id).collect();
        db.mark_outbox_synced(&outbox).unwrap();
        (db, p.id)
    }

    #[test]
    fn test_pull_pages_are_applied_with_shop_token_headers_and_cursor_advances() {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let seen = Requests::default();
            let pid = Arc::new(std::sync::Mutex::new(String::new()));
            let pid2 = pid.clone();
            let url = spawn_pull_server(seen.clone(), move |line| {
                let pid = pid2.lock().unwrap().clone();
                if line.contains("cursor=0&") {
                    let events = vec![
                        pull_event(1, "a", "stock_intake", serde_json::json!({"product_id": pid, "total_base_qty": 5})),
                        pull_event(2, "b", "future_type", serde_json::json!({})),
                    ];
                    (200, serde_json::json!({"events": events, "next_cursor": 2, "more": true}).to_string())
                } else if line.contains("cursor=2&") {
                    // a malformed event (no payload fields) between good ones must not block the cursor
                    let events = vec![
                        pull_event(3, "c", "stock_intake", serde_json::json!({"product_id": pid})),
                        pull_event(4, "d", "sale", serde_json::json!({"items": [{"product_id": pid, "base_qty": 3}]})),
                    ];
                    (200, serde_json::json!({"events": events, "next_cursor": 4, "more": false}).to_string())
                } else {
                    (200, serde_json::json!({"events": [], "next_cursor": 4, "more": false}).to_string())
                }
            })
            .await;
            let (db, id) = stocked_db(&url);
            *pid.lock().unwrap() = id.clone();
            db.set_setting("kassa_no", "4").unwrap();
            db.store_shop_credentials(Some("shop-9"), Some("shop-secret"));

            run_sync_cycle(&db, &SyncState::new(0), &UpdaterState::default(), &reqwest::Client::new()).await;

            assert_eq!(db.get_product_by_id(&id).unwrap().stock_qty, 10 + 5 - 3);
            assert_eq!(db.pull_cursor(), 4);
            assert_eq!(db.pending_outbox_count().unwrap(), 0, "no echo of applied events");
            let pulls: Vec<String> = seen.lock().unwrap().iter().filter(|r| r.contains("/api/v1/sync/pull")).cloned().collect();
            assert_eq!(pulls.len(), 2, "pages are fetched while more=true");
            assert!(pulls[0].starts_with("GET /api/v1/sync/pull?cursor=0&limit=200"));
            let lower = pulls[0].to_ascii_lowercase();
            assert!(lower.contains("authorization: bearer shop-secret"), "{}", pulls[0]);
            assert!(lower.contains("x-kassa-no: 4"));
            assert!(lower.contains("x-device-id:"));
            assert!(lower.contains("x-device-fingerprint:"));
            // a second cycle replays nothing (cursor persisted, ids recorded)
            run_sync_cycle(&db, &SyncState::new(0), &UpdaterState::default(), &reqwest::Client::new()).await;
            assert_eq!(db.get_product_by_id(&id).unwrap().stock_qty, 12);
        });
    }

    #[test]
    fn test_cursor_beyond_latest_seq_is_reset_and_replay_never_double_applies() {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let seen = Requests::default();
            let pid = Arc::new(std::sync::Mutex::new(String::new()));
            let pid2 = pid.clone();
            let url = spawn_pull_server(seen.clone(), move |line| {
                let pid = pid2.lock().unwrap().clone();
                if line.contains("cursor=0&") {
                    // The recreated server log replays event "a" (already applied here) and a new one.
                    let events = vec![
                        pull_event(1, "a", "stock_intake", serde_json::json!({"product_id": pid, "total_base_qty": 5})),
                        pull_event(2, "b", "stock_intake", serde_json::json!({"product_id": pid, "total_base_qty": 7})),
                    ];
                    (200, serde_json::json!({"events": events, "next_cursor": 2, "more": false, "latest_seq": 2}).to_string())
                } else if line.contains("cursor=40&") {
                    // Our old cursor (40) is beyond the reset log.
                    (200, serde_json::json!({"events": [], "next_cursor": 40, "more": false, "latest_seq": 2}).to_string())
                } else {
                    (200, serde_json::json!({"events": [], "next_cursor": 2, "more": false, "latest_seq": 2}).to_string())
                }
            })
            .await;
            let (db, id) = stocked_db(&url);
            *pid.lock().unwrap() = id.clone();
            db.store_shop_credentials(Some("shop-9"), Some("shop-secret"));
            // "a" was applied before the server log was reset.
            let a = crate::db::remote::RemoteEvent {
                seq: 40,
                event_id: "a".into(),
                device_id: "kassa-2".into(),
                event_type: "stock_intake".into(),
                entity_id: String::new(),
                payload: serde_json::json!({"product_id": id, "total_base_qty": 5}),
                created_at: String::new(),
            };
            db.apply_remote_event(&a, "me").unwrap();
            assert_eq!((db.pull_cursor(), db.get_product_by_id(&id).unwrap().stock_qty), (40, 15));

            run_sync_cycle(&db, &SyncState::new(0), &UpdaterState::default(), &reqwest::Client::new()).await;

            assert_eq!(db.pull_cursor(), 2, "cursor was reset to 0 and moved on to the new log");
            assert_eq!(db.get_product_by_id(&id).unwrap().stock_qty, 15 + 7, "a is not applied twice, b once");
            let pulls: Vec<String> = seen.lock().unwrap().iter().filter(|r| r.contains("/api/v1/sync/pull")).cloned().collect();
            assert!(pulls[0].contains("cursor=40&") && pulls[1].contains("cursor=0&"), "{pulls:?}");
            let warns: i64 = db
                .with_conn(|c| Ok(c.query_row(
                    "SELECT COUNT(*) FROM crash_logs WHERE level = 'WARN' AND title LIKE 'Sync pull: kursor%'",
                    [],
                    |r| r.get(0),
                )?))
                .unwrap();
            assert_eq!(warns, 1, "the reset is logged as WARN");

            // A cursor that is NOT beyond latest_seq is left alone.
            run_sync_cycle(&db, &SyncState::new(0), &UpdaterState::default(), &reqwest::Client::new()).await;
            assert_eq!(db.pull_cursor(), 2);
            assert_eq!(db.get_product_by_id(&id).unwrap().stock_qty, 22);
        });
    }

    #[test]
    fn test_bad_pull_replies_keep_the_cursor_and_apply_nothing() {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        rt.block_on(async {
            for (status, body) in [(200u16, "<html>captive portal</html>"), (500, "{\"error\":\"boom\"}"), (200, "{\"events\": 5}")] {
                let url = spawn_pull_server(Requests::default(), move |_| (status, body.to_string())).await;
                let (db, id) = stocked_db(&url);
                db.advance_pull_cursor(7).unwrap();
                run_sync_cycle(&db, &SyncState::new(0), &UpdaterState::default(), &reqwest::Client::new()).await;
                assert_eq!(db.pull_cursor(), 7, "status {status} body {body}");
                assert_eq!(db.get_product_by_id(&id).unwrap().stock_qty, 10);
            }
        });
    }

    #[test]
    fn test_legacy_token_is_used_when_there_is_no_shop_token() {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let seen = Requests::default();
            let url = spawn_pull_server(seen.clone(), |_| (200, serde_json::json!({"events": [], "next_cursor": 0, "more": false}).to_string())).await;
            let (db, _) = stocked_db(&url);
            let legacy = db.get_setting("sync_token").unwrap().unwrap();
            run_sync_cycle(&db, &SyncState::new(0), &UpdaterState::default(), &reqwest::Client::new()).await;
            let pull = seen.lock().unwrap().iter().find(|r| r.contains("/api/v1/sync/pull")).cloned().unwrap();
            assert!(pull.to_ascii_lowercase().contains(&format!("authorization: bearer {}", legacy.to_ascii_lowercase())));
        });
    }

    #[test]
    fn test_batch_and_isolated_pushes_send_the_device_fingerprint() {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let seen = Requests::default();
            let url = spawn_recording_server(seen.clone()).await;
            let db = Database::open_in_memory().expect("db");
            db.set_setting("sync_url", url.trim_end_matches("/api/v1/sync/push")).unwrap();
            db.with_conn(|conn| {
                let tx = conn.transaction()?;
                crate::db::enqueue_outbox(&tx, "sale", "good-1", &serde_json::json!({"ok": 1}))?;
                crate::db::enqueue_outbox(&tx, "sale", "bad-1", &serde_json::json!({"x": "poison"}))?;
                tx.commit()?;
                Ok(())
            })
            .unwrap();

            // The batch is rejected with 400, so it is pushed once as a batch and then one by one.
            run_sync_cycle(&db, &SyncState::new(2), &UpdaterState::default(), &reqwest::Client::new()).await;

            let expected = format!("x-device-fingerprint: {}\r\n", crate::license::fingerprint_header());
            let pushes: Vec<String> = seen
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.starts_with("POST /api/v1/sync/push"))
                .cloned()
                .collect();
            assert_eq!(pushes.len(), 3);
            for p in pushes {
                assert!(p.contains(&expected), "push without fingerprint: {p}");
            }
        });
    }

    #[test]
    fn test_poison_event_is_isolated_and_parked_without_blocking_queue() {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let url = spawn_fake_server().await;
            let db = Database::open_in_memory().expect("db");
            db.with_conn(|conn| {
                let tx = conn.transaction()?;
                crate::db::enqueue_outbox(&tx, "sale", "good-1", &serde_json::json!({"ok": 1}))?;
                crate::db::enqueue_outbox(&tx, "sale", "bad-1", &serde_json::json!({"x": "poison"}))?;
                crate::db::enqueue_outbox(&tx, "sale", "good-2", &serde_json::json!({"ok": 2}))?;
                tx.commit()?;
                Ok(())
            })
            .unwrap();
            let client = reqwest::Client::new();
            assert_eq!(db.pending_outbox_count().unwrap(), 3);

            // One isolation round: both healthy events sync, only the poison one stays pending.
            let batch = db.fetch_pending_outbox(50).unwrap();
            isolate_failed_batch(&db, &SyncState::new(0), &client, &url, "dev-1", "tok", batch).await;
            assert_eq!(db.pending_outbox_count().unwrap(), 1);

            // The poison event is parked after MAX_OUTBOX_ATTEMPTS and the queue becomes empty.
            for _ in 0..crate::db::MAX_OUTBOX_ATTEMPTS {
                let batch = db.fetch_pending_outbox(50).unwrap();
                if batch.is_empty() {
                    break;
                }
                isolate_failed_batch(&db, &SyncState::new(0), &client, &url, "dev-1", "tok", batch).await;
            }
            assert_eq!(db.pending_outbox_count().unwrap(), 0);
            assert_eq!(db.failed_outbox_count().unwrap(), 1);
        });
    }

    /// Fake cloud: `/health` is 200, `POST .../sync/push` is answered by `route(body)` (status, json body),
    /// everything else is 404. Every request is recorded.
    async fn spawn_push_server(seen: Requests, route: impl Fn(&str) -> (u16, String) + Send + Sync + 'static) -> String {
        let route = Arc::new(route);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else { return };
                let (seen, route) = (seen.clone(), route.clone());
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut buf = [0u8; 4096];
                    loop {
                        let n = s.read(&mut buf).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        raw.extend_from_slice(&buf[..n]);
                        let text = String::from_utf8_lossy(&raw).to_string();
                        if let Some(pos) = text.find("\r\n\r\n") {
                            let len = text[..pos]
                                .lines()
                                .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                                .unwrap_or(0);
                            if raw.len() >= pos + 4 + len {
                                break;
                            }
                        }
                    }
                    let text = String::from_utf8_lossy(&raw).to_string();
                    seen.lock().unwrap().push(text.clone());
                    let line = text.lines().next().unwrap_or("").to_string();
                    let body_in = text.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
                    let (status, body) = if line.contains("/health") {
                        (200, "{}".to_string())
                    } else if line.starts_with("POST /api/v1/sync/push") {
                        route(&body_in)
                    } else {
                        (404, "{}".to_string())
                    };
                    let resp = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                });
            }
        });
        format!("http://{addr}")
    }

    fn accepted_all(body: &str) -> (u16, String) {
        let ids: Vec<String> = serde_json::from_str::<serde_json::Value>(body)
            .ok()
            .and_then(|v| v["events"].as_array().cloned())
            .map(|a| a.iter().filter_map(|e| e["id"].as_str().map(String::from)).collect())
            .unwrap_or_default();
        (200, serde_json::json!({"accepted_ids": ids, "processed": ids.len()}).to_string())
    }

    fn queue_events(db: &Database, ids: &[(&str, serde_json::Value)]) {
        db.with_conn(|conn| {
            let tx = conn.transaction()?;
            for (entity, payload) in ids {
                crate::db::enqueue_outbox(&tx, "sale", entity, payload)?;
            }
            tx.commit()?;
            Ok(())
        })
        .unwrap();
    }

    fn outbox_attempts(db: &Database) -> i64 {
        db.with_conn(|c| Ok(c.query_row("SELECT COALESCE(SUM(attempts), 0) FROM sync_outbox", [], |r| r.get(0))?))
            .unwrap()
    }

    #[test]
    fn test_push_status_classification_and_backoff_curve() {
        for s in [400u16, 413, 422] {
            assert!(event_rejection_is_permanent(reqwest::StatusCode::from_u16(s).unwrap()), "{s}");
        }
        for s in [401u16, 402, 403, 404, 408, 409, 425, 429, 500, 502, 503] {
            assert!(!event_rejection_is_permanent(reqwest::StatusCode::from_u16(s).unwrap()), "{s}");
        }
        assert_eq!(
            (1..=10).map(push_backoff_secs).collect::<Vec<_>>(),
            vec![3, 6, 12, 24, 48, 96, 192, 300, 300, 300]
        );
    }

    #[test]
    fn test_rate_limit_keeps_every_event_pending_without_attempts_and_backs_off() {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let seen = Requests::default();
            let url = spawn_push_server(seen.clone(), |_| (429, "{}".to_string())).await;
            let db = Database::open_in_memory().expect("db");
            db.set_setting("sync_url", &url).unwrap();
            queue_events(&db, &[("a", serde_json::json!({"n": 1})), ("b", serde_json::json!({"n": 2})), ("c", serde_json::json!({"n": 3}))]);
            let state = SyncState::new(3);
            let client = reqwest::Client::new();
            let pushes = |seen: &Requests| seen.lock().unwrap().iter().filter(|r| r.starts_with("POST /api/v1/sync/push")).count();

            for _ in 0..3 {
                run_sync_cycle(&db, &state, &UpdaterState::default(), &client).await;
            }
            assert_eq!(pushes(&seen), 1, "one batch push, no one-by-one isolation, then backoff skips the next cycles");
            assert_eq!(db.pending_outbox_count().unwrap(), 3);
            assert_eq!(db.failed_outbox_count().unwrap(), 0);
            assert_eq!(outbox_attempts(&db), 0);
            assert!(state.push_backoff_active());

            // After "Qayta urinish" / backoff expiry the push is tried again.
            state.retry_now();
            run_sync_cycle(&db, &state, &UpdaterState::default(), &client).await;
            assert_eq!(pushes(&seen), 2);
            assert_eq!(outbox_attempts(&db), 0);
        });
    }

    #[test]
    fn test_server_outage_never_parks_events() {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let url = spawn_push_server(Requests::default(), |_| (503, "{}".to_string())).await;
            let db = Database::open_in_memory().expect("db");
            db.set_setting("sync_url", &url).unwrap();
            queue_events(&db, &[("a", serde_json::json!({"n": 1})), ("b", serde_json::json!({"n": 2})), ("c", serde_json::json!({"n": 3}))]);
            let state = SyncState::new(3);
            for _ in 0..12 {
                state.retry_now();
                run_sync_cycle(&db, &state, &UpdaterState::default(), &reqwest::Client::new()).await;
            }
            assert_eq!((db.pending_outbox_count().unwrap(), db.failed_outbox_count().unwrap()), (3, 0));
            assert_eq!(outbox_attempts(&db), 0, "an outage never consumes attempts");
        });
    }

    #[test]
    fn test_one_event_causing_5xx_is_isolated_parked_and_newer_events_keep_flowing() {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let url = spawn_push_server(Requests::default(), |body| {
                if body.contains("poison") {
                    (500, "{}".to_string())
                } else {
                    accepted_all(body)
                }
            })
            .await;
            let db = Database::open_in_memory().expect("db");
            db.set_setting("sync_url", &url).unwrap();
            queue_events(
                &db,
                &[("good-1", serde_json::json!({"ok": 1})), ("bad-1", serde_json::json!({"x": "poison"})), ("good-2", serde_json::json!({"ok": 2}))],
            );
            let state = SyncState::new(3);
            let client = reqwest::Client::new();
            state.retry_now();
            run_sync_cycle(&db, &state, &UpdaterState::default(), &client).await;
            assert_eq!(db.pending_outbox_count().unwrap(), 1, "both healthy events synced in the first cycle");
            assert_eq!(db.failed_outbox_count().unwrap(), 0);

            // A newer event arrives while the poison one is still being retried: it is not blocked.
            queue_events(&db, &[("good-3", serde_json::json!({"ok": 3}))]);
            for _ in 0..12 {
                state.retry_now();
                run_sync_cycle(&db, &state, &UpdaterState::default(), &client).await;
            }
            assert_eq!(db.pending_outbox_count().unwrap(), 0);
            assert_eq!(db.failed_outbox_count().unwrap(), 1, "only the poison event is parked");
            assert_eq!(state.failed_count(), 1);
            let synced: i64 = db
                .with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM sync_outbox WHERE status = 'synced'", [], |r| r.get(0))?))
                .unwrap();
            assert_eq!(synced, 3);

            // The owner re-queues it: it is pending again with a fresh attempt counter.
            assert_eq!(db.requeue_failed_outbox().unwrap(), 1);
            assert_eq!((db.pending_outbox_count().unwrap(), db.failed_outbox_count().unwrap(), outbox_attempts(&db)), (1, 0, 0));
        });
    }
}
