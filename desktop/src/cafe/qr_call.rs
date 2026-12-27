//! Per-table QR cards and guest calls (module `qr_call`, spec `docs/superpowers/specs/2026-12-27-cafe-qr-call.md`).
//!
//! - **Table ref**: a table card opens `<server>/menu/<token>?t=<ref>`, `ref` = first 10 hex characters of
//!   `sha256("qrt1:" + token + ":" + table_id)` — the server derives the same value (`models.QRTableRef`), so nothing
//!   new is stored or synced. "Yangi havola" (a new token) changes every ref.
//! - **Calls**: a guest taps "Ofitsiantni chaqirish" / "Hisobni so'rash" on the page; the server stores the call. The
//!   sync worker polls `GET /api/v1/cafe/calls` every ~10 s (only while `qr_call_on`) into the in-memory
//!   [`CallBoard`]; the kassa banner and the waiter phone API (`/api/v1/cafe/calls` on the Wi-Fi server) read it, and
//!   "OK" dismisses a call here at once and acks it to the server (`POST /api/v1/cafe/calls/ack`) on the next poll, so
//!   the other kassas / phones drop it too. Calls are ephemeral: nothing is written to SQLite or the outbox.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

/// Length of a table ref (lowercase hex), same as the server's `models.QRTableRefLen`.
pub const TABLE_REF_CHARS: usize = 10;
/// A call nobody acknowledged disappears after this long (server: `models.QRCallTTL`).
pub const CALL_TTL_SECS: i64 = 15 * 60;
/// Poll interval of the sync worker while the module is on.
pub const POLL_EVERY_SECS: i64 = 10;
/// Calls kept on the board (server caps a shop at 200 live calls).
const MAX_CALLS: usize = 200;

pub const KIND_WAITER: &str = "waiter";
pub const KIND_BILL: &str = "bill";

/// The opaque ref of a table for a menu token (see the module docs).
pub fn table_ref(token: &str, table_id: &str) -> String {
    let digest = Sha256::digest(format!("qrt1:{}:{}", token.trim(), table_id.trim()).as_bytes());
    let mut hex = String::with_capacity(64);
    for b in digest.iter() {
        hex.push_str(&format!("{b:02x}"));
    }
    hex.chars().take(TABLE_REF_CHARS).collect()
}

/// `<server>/menu/<token>?t=<ref>`: the URL printed on a table card.
pub fn table_menu_url(server_base: &str, token: &str, table_id: &str) -> String {
    format!("{}?t={}", super::qr_menu::menu_url(server_base, token), table_ref(token, table_id))
}

/// "Stol 5: ofitsiant chaqirilmoqda" / "Stol 5: hisob so'ralmoqda".
pub fn call_text(table_label: &str, kind: &str) -> String {
    let label = table_label.trim();
    let what = if kind == KIND_BILL { "hisob so'ralmoqda" } else { "ofitsiant chaqirilmoqda" };
    if label.is_empty() {
        format!("Stol: {what}")
    } else {
        format!("Stol {label}: {what}")
    }
}

/// One call as the server sends it (`models.QRCall`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct QrCall {
    pub id: String,
    pub table_ref: String,
    pub table_label: String,
    pub kind: String,
    pub created_at: String,
}

/// `GET /api/v1/cafe/calls` body.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct CallsResponse {
    pub calls: Vec<QrCall>,
    pub server_time: String,
}

/// A call on the board plus when it expires on THIS computer's clock (server age folded in, so a wrong kassa clock
/// still expires it after 15 minutes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardCall {
    pub call: QrCall,
    pub expires_at: i64,
}

fn unix(rfc3339: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(rfc3339.trim()).ok().map(|d| d.timestamp())
}

/// The live calls of this kassa (pure state, unit tested; the process-wide instance is [`board`]).
#[derive(Debug, Default)]
pub struct CallBoard {
    calls: Vec<BoardCall>,
    /// Dismissed here ("OK"), hidden at once even while the server still lists them (ack not yet delivered).
    dismissed: HashSet<String>,
    /// Dismissed ids whose ack still has to reach the server.
    pending_acks: Vec<String>,
    /// Ids seen before (a new id = alert + sound).
    seen: HashSet<String>,
}

impl CallBoard {
    /// Replaces the board with the server's list (the server is the truth: a call acked by another kassa / phone is no
    /// longer listed and disappears here). Returns the calls not seen before (for the alert sound).
    pub fn apply_fetch(&mut self, resp: &CallsResponse, now: i64) -> Vec<QrCall> {
        let server_now = unix(&resp.server_time).unwrap_or(now);
        let listed: HashSet<&str> = resp.calls.iter().map(|c| c.id.as_str()).collect();
        // a dismissed id the server no longer lists (and whose ack went out) needs no memory any more
        let pending: HashSet<String> = self.pending_acks.iter().cloned().collect();
        self.dismissed.retain(|id| listed.contains(id.as_str()) || pending.contains(id));
        let mut fresh = Vec::new();
        let mut next = Vec::with_capacity(resp.calls.len().min(MAX_CALLS));
        for c in resp.calls.iter().take(MAX_CALLS) {
            if c.id.trim().is_empty() || self.dismissed.contains(&c.id) {
                continue;
            }
            let age = unix(&c.created_at).map(|t| (server_now - t).max(0)).unwrap_or(0);
            if age >= CALL_TTL_SECS {
                continue;
            }
            if self.seen.insert(c.id.clone()) {
                fresh.push(c.clone());
            }
            next.push(BoardCall { call: c.clone(), expires_at: now + (CALL_TTL_SECS - age) });
        }
        self.calls = next;
        // bound the memory of seen ids to what the server still lists
        if self.seen.len() > 4 * MAX_CALLS {
            self.seen.retain(|id| listed.contains(id.as_str()));
        }
        fresh
    }

    /// "OK" on the kassa or the waiter phone: hidden at once, acked on the next poll. `false` = unknown id.
    pub fn dismiss(&mut self, id: &str) -> bool {
        let before = self.calls.len();
        self.calls.retain(|c| c.call.id != id);
        if self.calls.len() == before {
            return false;
        }
        self.dismissed.insert(id.to_string());
        if !self.pending_acks.iter().any(|p| p == id) {
            self.pending_acks.push(id.to_string());
        }
        true
    }

    /// The ids to ack now (removed from the queue; give them back with [`CallBoard::requeue_acks`] on failure).
    pub fn take_acks(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_acks)
    }

    pub fn requeue_acks(&mut self, ids: Vec<String>) {
        for id in ids {
            if !self.pending_acks.contains(&id) {
                self.pending_acks.push(id);
            }
        }
    }

    /// Live calls (oldest first), expired ones dropped.
    pub fn live(&mut self, now: i64) -> Vec<QrCall> {
        self.calls.retain(|c| c.expires_at > now);
        self.calls.iter().map(|c| c.call.clone()).collect()
    }

    /// Module switched off: forget everything (pending acks too: the server expires them).
    pub fn clear(&mut self) -> bool {
        let had = !self.calls.is_empty() || !self.pending_acks.is_empty();
        *self = CallBoard::default();
        had
    }
}

static BOARD: OnceLock<Mutex<CallBoard>> = OnceLock::new();
/// Bumped whenever the board changes (the UI timer redraws on a change only).
static VERSION: AtomicU64 = AtomicU64::new(1);
/// Set when a new call arrived (the UI timer beeps once and clears it).
static NEW_CALL: AtomicBool = AtomicBool::new(false);
static LAST_POLL_UNIX: AtomicI64 = AtomicI64::new(0);

/// The process-wide board (a poisoned lock is recovered: the board is plain data).
pub fn board() -> MutexGuard<'static, CallBoard> {
    BOARD
        .get_or_init(|| Mutex::new(CallBoard::default()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

pub fn version() -> u64 {
    VERSION.load(Ordering::Relaxed)
}

fn bump() {
    VERSION.fetch_add(1, Ordering::Relaxed);
}

/// `true` once after a new call arrived.
pub fn take_new_call_alert() -> bool {
    NEW_CALL.swap(false, Ordering::Relaxed)
}

/// Live calls now (kassa banner, waiter phone).
pub fn live_calls() -> Vec<QrCall> {
    let now = chrono::Utc::now().timestamp();
    let mut b = board();
    let before = b.calls.len();
    let out = b.live(now);
    if out.len() != before {
        bump();
    }
    out
}

/// "OK": hides the call everywhere on this kassa now; the ack goes to the server on the next poll.
pub fn dismiss(id: &str) -> bool {
    let ok = board().dismiss(id.trim());
    if ok {
        bump();
        // poll again soon so the ack (and other kassas' view) follows quickly
        LAST_POLL_UNIX.store(0, Ordering::Relaxed);
    }
    ok
}

fn poll_due(last: i64, now: i64) -> bool {
    now - last >= POLL_EVERY_SECS || now < last
}

/// Sync worker step (every cycle, ~3-8 s): with `qr_call` on, at most every 10 s, deliver pending acks and fetch the
/// live calls. Swallows every error (offline = the board keeps what it has and expires it locally). With the module
/// off nothing is sent and the board is emptied.
pub async fn maybe_poll(db: &crate::db::Database, client: &reqwest::Client, base_url: &str, device_id: &str, token: &str) {
    if !super::CafeFeatures::load(db).qr_call_on() {
        if board().clear() {
            bump();
        }
        return;
    }
    let now = chrono::Utc::now().timestamp();
    if !poll_due(LAST_POLL_UNIX.load(Ordering::Relaxed), now) {
        return;
    }
    LAST_POLL_UNIX.store(now, Ordering::Relaxed);

    let acks = board().take_acks();
    if !acks.is_empty() {
        let url = format!("{base_url}/api/v1/cafe/calls/ack");
        let req = crate::sync::worker::identity(db, client.post(&url), device_id, token)
            .json(&serde_json::json!({ "ids": acks }));
        match req.send().await {
            Ok(resp) if resp.status().is_success() => {}
            Ok(resp) if resp.status().as_u16() == 404 || resp.status().as_u16() == 501 => {
                tracing::debug!(status = %resp.status(), "Server mehmon chaqiruvlarini bilmaydi");
            }
            Ok(resp) => {
                tracing::debug!(status = %resp.status(), "Chaqiruv tasdig'i yuborilmadi");
                board().requeue_acks(acks);
            }
            Err(err) => {
                tracing::debug!(error = %err, "Chaqiruv tasdig'i yuborilmadi");
                board().requeue_acks(acks);
            }
        }
    }

    let url = format!("{base_url}/api/v1/cafe/calls");
    let resp = match crate::sync::worker::identity(db, client.get(&url), device_id, token).send().await {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            tracing::debug!(status = %r.status(), "Mehmon chaqiruvlari olinmadi");
            return;
        }
        Err(err) => {
            tracing::debug!(error = %err, "Mehmon chaqiruvlari olinmadi");
            return;
        }
    };
    let body: CallsResponse = match resp.json().await {
        Ok(b) => b,
        Err(err) => {
            tracing::debug!(error = %err, "Mehmon chaqiruvlari javobi noto'g'ri");
            return;
        }
    };
    let fresh = board().apply_fetch(&body, chrono::Utc::now().timestamp());
    if !fresh.is_empty() {
        NEW_CALL.store(true, Ordering::Relaxed);
    }
    bump();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(id: &str, label: &str, kind: &str, created: &str) -> QrCall {
        QrCall { id: id.into(), table_ref: "0123456789".into(), table_label: label.into(), kind: kind.into(), created_at: created.into() }
    }

    fn resp(calls: Vec<QrCall>, server_time: &str) -> CallsResponse {
        CallsResponse { calls, server_time: server_time.into() }
    }

    fn ts(s: &str) -> i64 {
        unix(s).expect("ts")
    }

    #[test]
    fn table_ref_matches_the_server_golden_value_and_depends_on_the_token() {
        // backend/internal/models/qrcall_test.go golden value
        assert_eq!(table_ref("AbCdEfGhIjKlMnOpQrStUvWx12345678", "t-5"), "6aff9a5f93");
        assert_eq!(table_ref(" AbCdEfGhIjKlMnOpQrStUvWx12345678 ", "t-5"), "6aff9a5f93");
        let r = table_ref(&"a".repeat(32), "t-5");
        assert_eq!(r.len(), TABLE_REF_CHARS);
        assert!(r.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
        assert_ne!(r, table_ref(&"b".repeat(32), "t-5"));
        assert_eq!(
            table_menu_url("https://pos.baribiz.uz/", "AbCdEfGhIjKlMnOpQrStUvWx12345678", "t-5"),
            "https://pos.baribiz.uz/menu/AbCdEfGhIjKlMnOpQrStUvWx12345678?t=6aff9a5f93"
        );
    }

    #[test]
    fn call_texts_are_uzbek() {
        assert_eq!(call_text("5", KIND_WAITER), "Stol 5: ofitsiant chaqirilmoqda");
        assert_eq!(call_text(" Ayvon-1 ", KIND_BILL), "Stol Ayvon-1: hisob so'ralmoqda");
        assert_eq!(call_text("", KIND_WAITER), "Stol: ofitsiant chaqirilmoqda");
    }

    #[test]
    fn fetch_reports_new_calls_once_and_server_list_is_the_truth() {
        let mut b = CallBoard::default();
        let now = ts("2026-12-27T12:00:00Z");
        let r1 = resp(vec![call("a", "5", KIND_WAITER, "2026-12-27T11:59:00Z")], "2026-12-27T12:00:00Z");
        assert_eq!(b.apply_fetch(&r1, now).len(), 1);
        assert_eq!(b.apply_fetch(&r1, now + 10).len(), 0, "same call is not new again");
        let r2 = resp(
            vec![call("a", "5", KIND_WAITER, "2026-12-27T11:59:00Z"), call("b", "7", KIND_BILL, "2026-12-27T12:00:05Z")],
            "2026-12-27T12:00:10Z",
        );
        let fresh = b.apply_fetch(&r2, now + 10);
        assert_eq!(fresh.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec!["b"]);
        assert_eq!(b.live(now + 10).len(), 2);
        // another kassa acked "a": the server no longer lists it
        let r3 = resp(vec![call("b", "7", KIND_BILL, "2026-12-27T12:00:05Z")], "2026-12-27T12:00:20Z");
        b.apply_fetch(&r3, now + 20);
        let live = b.live(now + 20);
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].id, "b");
    }

    #[test]
    fn dismiss_hides_at_once_queues_one_ack_and_survives_a_stale_fetch() {
        let mut b = CallBoard::default();
        let now = ts("2026-12-27T12:00:00Z");
        let r = resp(vec![call("a", "5", KIND_WAITER, "2026-12-27T12:00:00Z")], "2026-12-27T12:00:00Z");
        b.apply_fetch(&r, now);
        assert!(b.dismiss("a"));
        assert!(!b.dismiss("a"));
        assert!(!b.dismiss("zzz"));
        assert!(b.live(now).is_empty());
        // the ack has not reached the server yet: the server still lists it, it stays hidden
        b.apply_fetch(&r, now + 5);
        assert!(b.live(now + 5).is_empty());
        let acks = b.take_acks();
        assert_eq!(acks, vec!["a".to_string()]);
        assert!(b.take_acks().is_empty());
        // ack failed: back in the queue, still hidden
        b.requeue_acks(acks);
        b.apply_fetch(&r, now + 10);
        assert!(b.live(now + 10).is_empty());
        assert_eq!(b.take_acks().len(), 1);
        // server stopped listing it: forgotten
        b.apply_fetch(&resp(vec![], "2026-12-27T12:00:20Z"), now + 20);
        assert!(b.dismissed.is_empty());
    }

    #[test]
    fn calls_expire_after_15_minutes_by_server_age_even_with_a_wrong_local_clock() {
        let mut b = CallBoard::default();
        // local clock 3 hours behind the server
        let local_now = ts("2026-12-27T09:00:00Z");
        let r = resp(
            vec![
                call("old", "1", KIND_WAITER, "2026-12-27T11:44:00Z"),  // 16 min old on the server
                call("young", "2", KIND_WAITER, "2026-12-27T11:50:00Z"), // 10 min old
            ],
            "2026-12-27T12:00:00Z",
        );
        let fresh = b.apply_fetch(&r, local_now);
        assert_eq!(fresh.len(), 1);
        assert_eq!(b.live(local_now + 4 * 60).len(), 1);
        assert!(b.live(local_now + 5 * 60).is_empty(), "young call expires 5 local minutes later");
    }

    #[test]
    fn clear_forgets_everything_and_poll_cadence() {
        let mut b = CallBoard::default();
        assert!(!b.clear());
        b.apply_fetch(&resp(vec![call("a", "5", KIND_WAITER, "2026-12-27T12:00:00Z")], "2026-12-27T12:00:00Z"), ts("2026-12-27T12:00:00Z"));
        assert!(b.clear());
        assert!(b.live(0).is_empty());
        assert!(poll_due(0, 100));
        assert!(!poll_due(100, 105));
        assert!(poll_due(100, 110));
        assert!(poll_due(100, 50), "clock moved back");
    }

    #[test]
    fn features_flag_is_inert_in_shop_mode_and_absent_from_old_payloads() {
        use crate::cafe::CafeFeatures;
        let raw = serde_json::to_string(&CafeFeatures::default()).expect("json");
        assert!(!raw.contains("qr_call"), "{raw}");
        let mut f = CafeFeatures { qr_call: true, qr_menu: true, ..CafeFeatures::default() };
        assert!(!f.qr_call_on(), "shop mode");
        f.business_type = "cafe".into();
        assert!(f.qr_call_on());
        f.qr_menu = false;
        assert!(!f.qr_call_on(), "needs the QR menu");
        assert!(serde_json::to_string(&f).expect("json").contains("\"qr_call\":true"));
    }
}
