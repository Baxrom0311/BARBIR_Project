//! First-run device onboarding ("Telefoningizda skanerlang"), the kassa side of the OAuth-device-flow-like protocol in
//! `backend/internal/handlers/device_codes.go`:
//!
//! 1. `POST /api/v1/device/codes` (device id + hashed hardware fingerprint) gives a secret `device_code`, a 6-character
//!    `user_code` and the URL the QR code opens (`https://baribiz.uz/ulash?code=XXXXXX`).
//! 2. The owner approves on the website (phone). Meanwhile [`Flow`] polls `POST /api/v1/device/token` every
//!    `interval` seconds, renews an expired code by itself and backs off while the internet is down.
//! 3. `approved` carries the shop credentials; [`apply_approval`] stores them in the same settings the license /
//!    pairing code already uses, then the UI continues to the owner's PIN setup.
//!
//! Everything here except the two HTTP calls is pure and unit tested; the UI wiring is in
//! `callbacks/onboarding.rs`. Nothing in this module may panic: no internet only means "try again later".
use crate::db::remote::{SETTING_DEMO_MODE, SETTING_SHOP_BINDING};
use crate::db::Database;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub(crate) const DEFAULT_INTERVAL_SECS: u64 = 5;
const MIN_INTERVAL_SECS: u64 = 2;
const MAX_INTERVAL_SECS: u64 = 60;
const MAX_BACKOFF_SECS: u64 = 60;

#[derive(Debug, Clone, Deserialize, Default, PartialEq)]
pub(crate) struct CodeReply {
    #[serde(default)]
    pub(crate) device_code: String,
    #[serde(default)]
    pub(crate) user_code: String,
    #[serde(default)]
    pub(crate) verification_url: String,
    #[serde(default)]
    pub(crate) verification_url_complete: String,
    #[serde(default)]
    pub(crate) expires_in: u64,
    #[serde(default)]
    pub(crate) interval: u64,
}

/// The credentials of an approved code.
#[derive(Debug, Clone, Deserialize, Default, PartialEq)]
pub(crate) struct Approval {
    #[serde(default)]
    pub(crate) shop_id: String,
    #[serde(default)]
    pub(crate) store_name: String,
    #[serde(default)]
    pub(crate) sync_url: String,
    #[serde(default)]
    pub(crate) sync_token: String,
    #[serde(default)]
    pub(crate) business_type: String,
    #[serde(default)]
    pub(crate) plan: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PollStatus {
    Pending,
    /// Polling too fast: wait at least this many seconds.
    SlowDown(u64),
    Approved(Approval),
    Denied,
    /// Unknown, expired or already delivered: a new code is needed.
    Expired,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum OnboardError {
    /// No internet / server unreachable: retried automatically.
    Network,
    /// The server answered with an error code.
    Server { http: u16, code: String },
}

impl OnboardError {
    pub(crate) fn user_message(&self) -> String {
        match self {
            OnboardError::Network => "Internet yo'q yoki server javob bermayapti. Kassa o'zi qayta urinadi.".into(),
            OnboardError::Server { http, code } => match code.as_str() {
                "too_many_attempts" => "Juda ko'p urinish. Bir daqiqadan keyin o'zi qayta urinadi.".into(),
                "fingerprint_invalid" => {
                    "Kompyuter ma'lumotlarini o'qib bo'lmadi. Aktivatsiya kodi bilan kiring yoki sotuvchiga murojaat qiling."
                        .into()
                }
                "too_many_devices" => "Do'konda qurilmalar soni chegarasiga yetildi. Kabinetda keraksiz qurilmani uzing.".into(),
                "shop_unavailable" => "Tanlangan do'kon litsenziyasi faol emas. Sotuvchi bilan bog'laning.".into(),
                "accounts_require_postgresql" | "license_not_configured" => {
                    "Server hali ulanishga tayyor emas. Aktivatsiya kodi bilan kiring.".into()
                }
                "" => format!("Server xatosi (HTTP {http})."),
                other => format!("Server xatosi: {other}"),
            },
        }
    }
}

/// "K7MQ2P" -> "K7M Q2P" (easier to read aloud and to type); anything else is shown as it came.
pub(crate) fn format_user_code(code: &str) -> String {
    let c = code.trim().to_uppercase();
    if c.chars().count() == 6 && c.is_ascii() {
        format!("{} {}", &c[..3], &c[3..])
    } else {
        c
    }
}

/// "https://baribiz.uz/ulash" -> "baribiz.uz/ulash" (what the installer types in Usta rejimi).
pub(crate) fn display_url(url: &str) -> String {
    let u = url.trim();
    let u = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://")).unwrap_or(u);
    u.trim_end_matches('/').to_string()
}

/// "14:05" for the code countdown.
pub(crate) fn countdown_text(secs: u64) -> String {
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

/// The module registry code chosen on the website -> the kassa's own feature preset (`shop` | `cafe` | `fastfood`).
pub(crate) fn business_kind(code: &str) -> &'static str {
    match code.trim() {
        "cafe" => "cafe",
        "fastfood" => "fastfood",
        _ => "shop", // grocery, clothing, building and anything newer use the shop screens
    }
}

/// An approval is only usable with a shop and a token (never store half a credential).
pub(crate) fn approval_usable(a: &Approval) -> bool {
    !a.shop_id.trim().is_empty() && !a.sync_token.trim().is_empty()
}

fn backoff(failures: u32) -> Duration {
    let exp = failures.saturating_sub(1).min(4);
    Duration::from_secs((5u64 << exp).min(MAX_BACKOFF_SECS))
}

/// Maps a `/device/token` reply to a status.
pub(crate) fn parse_poll(http: u16, body: &str) -> Result<PollStatus, OnboardError> {
    #[derive(Deserialize, Default)]
    struct Raw {
        #[serde(default)]
        status: String,
        #[serde(default)]
        interval: u64,
        #[serde(default)]
        error: String,
        #[serde(flatten)]
        approval: Approval,
    }
    let raw: Raw = serde_json::from_str(body).unwrap_or_default();
    if !(200..300).contains(&http) {
        if http >= 500 && raw.error.is_empty() {
            return Err(OnboardError::Network);
        }
        return Err(OnboardError::Server { http, code: raw.error });
    }
    Ok(match raw.status.as_str() {
        "pending" => PollStatus::Pending,
        "slow_down" => PollStatus::SlowDown(raw.interval.max(DEFAULT_INTERVAL_SECS)),
        "approved" if approval_usable(&raw.approval) => PollStatus::Approved(raw.approval),
        "denied" => PollStatus::Denied,
        // "expired", an approval without credentials or anything unknown: start over with a new code
        _ => PollStatus::Expired,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Phase {
    /// A code must be requested (now, or at `retry_at` after a failure).
    NeedCode,
    /// Code request in flight.
    Requesting,
    /// Code shown; the next poll is due at `next_poll`.
    Waiting,
    /// Poll in flight.
    Polling,
    /// Approved: nothing more to do.
    Done,
}

#[derive(Debug, Clone)]
struct ActiveCode {
    device_code: String,
    expires_at: Instant,
    ttl: Duration,
}

/// What the UI timer must do now.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Step {
    Idle,
    RequestCode,
    /// Poll with this device_code; the generation must be handed back to [`Flow::on_poll`].
    Poll { device_code: String, generation: u64 },
}

/// What a poll result means for the screen.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Outcome {
    Approved(Approval),
    Denied,
    Expired,
}

/// The kassa's onboarding state machine (pure: the caller passes `now`).
#[derive(Debug, Clone)]
pub(crate) struct Flow {
    phase: Phase,
    code: Option<ActiveCode>,
    interval: Duration,
    next_poll: Option<Instant>,
    retry_at: Option<Instant>,
    failures: u32,
    generation: u64,
}

impl Default for Flow {
    fn default() -> Self {
        Self::new()
    }
}

impl Flow {
    pub(crate) fn new() -> Self {
        Self {
            phase: Phase::NeedCode,
            code: None,
            interval: Duration::from_secs(DEFAULT_INTERVAL_SECS),
            next_poll: None,
            retry_at: None,
            failures: 0,
            generation: 0,
        }
    }

    #[allow(dead_code)] // tests and diagnostics
    pub(crate) fn phase(&self) -> Phase {
        self.phase
    }

    #[allow(dead_code)]
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Decides the next action. A code that ran out is dropped and a new one requested.
    pub(crate) fn step(&mut self, now: Instant) -> Step {
        if self.phase == Phase::Waiting && self.code.as_ref().is_some_and(|c| now >= c.expires_at) {
            self.drop_code();
        }
        match self.phase {
            Phase::Done | Phase::Requesting | Phase::Polling => Step::Idle,
            Phase::NeedCode => {
                if self.retry_at.is_some_and(|t| now < t) {
                    return Step::Idle;
                }
                self.phase = Phase::Requesting;
                Step::RequestCode
            }
            Phase::Waiting => match (&self.code, self.next_poll) {
                (Some(c), Some(t)) if now >= t => {
                    let device_code = c.device_code.clone();
                    self.phase = Phase::Polling;
                    Step::Poll { device_code, generation: self.generation }
                }
                (None, _) => {
                    self.phase = Phase::NeedCode;
                    Step::Idle
                }
                _ => Step::Idle,
            },
        }
    }

    fn drop_code(&mut self) {
        self.code = None;
        self.next_poll = None;
        self.retry_at = None;
        self.phase = Phase::NeedCode;
        self.generation += 1;
    }

    /// A new code arrived: show it and poll after `interval`.
    pub(crate) fn on_code(&mut self, now: Instant, reply: &CodeReply) {
        if self.phase == Phase::Done {
            return;
        }
        let ttl = Duration::from_secs(reply.expires_in.clamp(60, 3600));
        self.interval = Duration::from_secs(if reply.interval == 0 {
            DEFAULT_INTERVAL_SECS
        } else {
            reply.interval.clamp(MIN_INTERVAL_SECS, MAX_INTERVAL_SECS)
        });
        self.generation += 1;
        self.code = Some(ActiveCode { device_code: reply.device_code.clone(), expires_at: now + ttl, ttl });
        self.next_poll = Some(now + self.interval);
        self.retry_at = None;
        self.failures = 0;
        self.phase = Phase::Waiting;
    }

    /// The code request failed: try again with a growing pause (5 s, 10 s, ... 60 s).
    pub(crate) fn on_code_error(&mut self, now: Instant) {
        if self.phase == Phase::Done {
            return;
        }
        self.failures = self.failures.saturating_add(1);
        self.phase = Phase::NeedCode;
        self.retry_at = Some(now + backoff(self.failures));
    }

    /// A poll answered. Results of an older code are ignored, except an approval (never lose one).
    pub(crate) fn on_poll(&mut self, now: Instant, generation: u64, status: PollStatus) -> Option<Outcome> {
        if self.phase == Phase::Done {
            return None;
        }
        if let PollStatus::Approved(a) = status {
            self.phase = Phase::Done;
            self.code = None;
            return Some(Outcome::Approved(a));
        }
        if generation != self.generation {
            return None;
        }
        self.failures = 0;
        match status {
            PollStatus::Pending => {
                self.phase = Phase::Waiting;
                self.next_poll = Some(now + self.interval);
                None
            }
            PollStatus::SlowDown(secs) => {
                self.interval = Duration::from_secs(secs.clamp(MIN_INTERVAL_SECS, MAX_INTERVAL_SECS)).max(self.interval);
                self.phase = Phase::Waiting;
                self.next_poll = Some(now + self.interval);
                None
            }
            PollStatus::Denied => {
                self.drop_code();
                Some(Outcome::Denied)
            }
            PollStatus::Expired => {
                self.drop_code();
                Some(Outcome::Expired)
            }
            PollStatus::Approved(_) => None, // handled above
        }
    }

    /// The poll failed (network / server): keep the code, poll again after a pause.
    pub(crate) fn on_poll_error(&mut self, now: Instant, generation: u64) {
        if self.phase == Phase::Done || generation != self.generation {
            return;
        }
        self.failures = self.failures.saturating_add(1);
        self.phase = Phase::Waiting;
        self.next_poll = Some(now + backoff(self.failures).max(self.interval));
    }

    /// "Yangi kod": forget the current code and request another one (not while a request is in flight).
    pub(crate) fn renew(&mut self) {
        if matches!(self.phase, Phase::Done | Phase::Requesting) {
            return;
        }
        self.drop_code();
    }

    /// Seconds left and the fraction (1.0 fresh, 0.0 expired) of the shown code.
    pub(crate) fn remaining(&self, now: Instant) -> Option<(u64, f32)> {
        let c = self.code.as_ref()?;
        let left = c.expires_at.saturating_duration_since(now);
        let frac = (left.as_secs_f32() / c.ttl.as_secs_f32().max(1.0)).clamp(0.0, 1.0);
        Some((left.as_secs_f32().ceil() as u64, frac))
    }
}

/// Stores an approval: the shop credentials (same settings the license / pairing code uses), the cloud address,
/// the account binding (so license replies never replace the shop), the store name and the business type (with the
/// kassa's matching feature preset), and marks the shop activated. The caller then opens the owner's PIN setup.
pub(crate) fn apply_approval(db: &Database, a: &Approval) -> Result<(), String> {
    if !approval_usable(a) {
        return Err("Serverdan to'liq ma'lumot kelmadi".into());
    }
    db.store_shop_credentials(Some(a.shop_id.trim()), Some(a.sync_token.trim()));
    db.set_setting(SETTING_SHOP_BINDING, "account").map_err(|e| e.to_string())?;
    let url = a.sync_url.trim().trim_end_matches('/');
    if url.starts_with("https://") || url.starts_with("http://") {
        db.set_setting("sync_url", url).map_err(|e| e.to_string())?;
    }
    let name = a.store_name.trim();
    if !name.is_empty() {
        db.set_setting("store_name", name).map_err(|e| e.to_string())?;
    }
    let code = a.business_type.trim();
    if !code.is_empty() {
        db.set_setting("business_type", code).map_err(|e| e.to_string())?;
        let kind = business_kind(code);
        if kind != "shop" && !crate::cafe::CafeFeatures::load(db).is_cafe() {
            if let Err(e) = crate::cafe::CafeFeatures::preset(kind).save(db) {
                tracing::warn!(error = %e, "biznes turi sozlamalari saqlanmadi");
            }
        }
    }
    if !a.plan.trim().is_empty() {
        db.set_setting("plan_choice", a.plan.trim()).map_err(|e| e.to_string())?;
    }
    db.set_setting(SETTING_DEMO_MODE, "false").map_err(|e| e.to_string())?;
    db.set_setting("shop_activated", "true").map_err(|e| e.to_string())?;
    db.set_setting("auth_logged_in", "true").map_err(|e| e.to_string())?;
    Ok(())
}

fn client() -> Result<reqwest::Client, OnboardError> {
    reqwest::Client::builder().timeout(Duration::from_secs(12)).build().map_err(|_| OnboardError::Network)
}

/// `POST /api/v1/device/codes`.
pub(crate) async fn request_code(
    base: &str,
    device_id: &str,
    device_name: &str,
    fingerprint: &BTreeMap<String, String>,
) -> Result<CodeReply, OnboardError> {
    let body = serde_json::json!({ "device_id": device_id, "device_name": device_name, "fingerprint": fingerprint });
    let resp = client()?
        .post(format!("{}/api/v1/device/codes", base.trim_end_matches('/')))
        .json(&body)
        .send()
        .await
        .map_err(|_| OnboardError::Network)?;
    let http = resp.status().as_u16();
    let text = resp.text().await.map_err(|_| OnboardError::Network)?;
    if (200..300).contains(&http) {
        let reply: CodeReply = serde_json::from_str(&text).map_err(|_| OnboardError::Server { http, code: String::new() })?;
        if reply.device_code.is_empty() || reply.user_code.is_empty() {
            return Err(OnboardError::Server { http, code: String::new() });
        }
        return Ok(reply);
    }
    let code = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
        .unwrap_or_default();
    if http >= 500 && code.is_empty() {
        return Err(OnboardError::Network);
    }
    Err(OnboardError::Server { http, code })
}

/// `POST /api/v1/device/token`.
pub(crate) async fn poll(
    base: &str,
    device_code: &str,
    device_id: &str,
    fingerprint: &BTreeMap<String, String>,
) -> Result<PollStatus, OnboardError> {
    let body = serde_json::json!({ "device_code": device_code, "device_id": device_id, "fingerprint": fingerprint });
    let resp = client()?
        .post(format!("{}/api/v1/device/token", base.trim_end_matches('/')))
        .json(&body)
        .send()
        .await
        .map_err(|_| OnboardError::Network)?;
    let http = resp.status().as_u16();
    let text = resp.text().await.map_err(|_| OnboardError::Network)?;
    parse_poll(http, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(code: &str, ttl: u64, interval: u64) -> CodeReply {
        CodeReply {
            device_code: format!("secret-{code}"),
            user_code: code.into(),
            verification_url: "https://baribiz.uz/ulash".into(),
            verification_url_complete: format!("https://baribiz.uz/ulash?code={code}"),
            expires_in: ttl,
            interval,
        }
    }

    fn approval() -> Approval {
        Approval {
            shop_id: "trial-abc".into(),
            store_name: "Baraka Kafe".into(),
            sync_url: "https://pos.baribiz.uz/".into(),
            sync_token: "bd1.x.y".into(),
            business_type: "cafe".into(),
            plan: "biznes".into(),
        }
    }

    #[test]
    fn formats_code_url_and_countdown() {
        assert_eq!(format_user_code("k7mq2p"), "K7M Q2P");
        assert_eq!(format_user_code("ABCD"), "ABCD");
        assert_eq!(display_url("https://baribiz.uz/ulash/"), "baribiz.uz/ulash");
        assert_eq!(display_url("http://localhost:5173/ulash"), "localhost:5173/ulash");
        assert_eq!(countdown_text(900), "15:00");
        assert_eq!(countdown_text(65), "01:05");
        assert_eq!(countdown_text(0), "00:00");
        assert_eq!(business_kind("cafe"), "cafe");
        assert_eq!(business_kind("fastfood"), "fastfood");
        for shop in ["grocery", "clothing", "building", "", "pharmacy"] {
            assert_eq!(business_kind(shop), "shop");
        }
    }

    #[test]
    fn parses_poll_replies() {
        assert_eq!(parse_poll(200, r#"{"status":"pending","interval":5}"#), Ok(PollStatus::Pending));
        assert_eq!(parse_poll(200, r#"{"status":"slow_down","interval":10}"#), Ok(PollStatus::SlowDown(10)));
        assert_eq!(parse_poll(200, r#"{"status":"slow_down"}"#), Ok(PollStatus::SlowDown(DEFAULT_INTERVAL_SECS)));
        assert_eq!(parse_poll(200, r#"{"status":"denied"}"#), Ok(PollStatus::Denied));
        assert_eq!(parse_poll(200, r#"{"status":"expired"}"#), Ok(PollStatus::Expired));
        assert_eq!(parse_poll(200, "garbage"), Ok(PollStatus::Expired));
        // an approval without a token is never stored
        assert_eq!(parse_poll(200, r#"{"status":"approved","shop_id":"s1"}"#), Ok(PollStatus::Expired));
        let ok = parse_poll(
            200,
            r#"{"status":"approved","shop_id":"trial-abc","store_name":"Baraka Kafe","sync_url":"https://pos.baribiz.uz/","sync_token":"bd1.x.y","business_type":"cafe","plan":"biznes","license":{"state":"trial"}}"#,
        );
        assert_eq!(ok, Ok(PollStatus::Approved(approval())));
        assert_eq!(parse_poll(429, r#"{"error":"too_many_attempts"}"#), Err(OnboardError::Server { http: 429, code: "too_many_attempts".into() }));
        assert_eq!(parse_poll(502, "<html>"), Err(OnboardError::Network));
        assert!(OnboardError::Network.user_message().contains("Internet"));
        assert!(OnboardError::Server { http: 409, code: "too_many_devices".into() }.user_message().contains("qurilma"));
    }

    #[test]
    fn flow_requests_polls_and_finishes() {
        let t0 = Instant::now();
        let mut f = Flow::new();
        assert_eq!(f.step(t0), Step::RequestCode);
        assert_eq!(f.step(t0), Step::Idle, "one request at a time");
        f.on_code(t0, &reply("K7MQ2P", 900, 5));
        assert_eq!(f.phase(), Phase::Waiting);
        assert_eq!(f.remaining(t0), Some((900, 1.0)));
        assert_eq!(f.step(t0 + Duration::from_secs(4)), Step::Idle, "not before the interval");
        let g = f.generation();
        let step = f.step(t0 + Duration::from_secs(5));
        assert_eq!(step, Step::Poll { device_code: "secret-K7MQ2P".into(), generation: g });
        assert_eq!(f.step(t0 + Duration::from_secs(6)), Step::Idle, "one poll at a time");
        assert_eq!(f.on_poll(t0 + Duration::from_secs(6), g, PollStatus::Pending), None);
        assert_eq!(f.step(t0 + Duration::from_secs(10)), Step::Idle);
        assert!(matches!(f.step(t0 + Duration::from_secs(11)), Step::Poll { .. }));
        assert_eq!(
            f.on_poll(t0 + Duration::from_secs(12), g, PollStatus::Approved(approval())),
            Some(Outcome::Approved(approval()))
        );
        assert_eq!(f.phase(), Phase::Done);
        assert_eq!(f.step(t0 + Duration::from_secs(60)), Step::Idle);
        f.renew();
        assert_eq!(f.phase(), Phase::Done, "an approved kassa never asks again");
    }

    #[test]
    fn flow_renews_expired_and_denied_codes() {
        let t0 = Instant::now();
        let mut f = Flow::new();
        f.step(t0);
        f.on_code(t0, &reply("AAAAAA", 60, 5));
        // the code runs out while waiting: a new one is requested by itself
        assert_eq!(f.step(t0 + Duration::from_secs(61)), Step::RequestCode);
        f.on_code(t0 + Duration::from_secs(62), &reply("BBBBBB", 900, 5));
        let g = f.generation();
        assert!(matches!(f.step(t0 + Duration::from_secs(67)), Step::Poll { .. }));
        assert_eq!(f.on_poll(t0 + Duration::from_secs(68), g, PollStatus::Denied), Some(Outcome::Denied));
        assert_eq!(f.step(t0 + Duration::from_secs(68)), Step::RequestCode);
        f.on_code(t0 + Duration::from_secs(69), &reply("CCCCCC", 900, 5));
        let g = f.generation();
        assert!(matches!(f.step(t0 + Duration::from_secs(74)), Step::Poll { .. }));
        assert_eq!(f.on_poll(t0 + Duration::from_secs(75), g, PollStatus::Expired), Some(Outcome::Expired));
        assert_eq!(f.step(t0 + Duration::from_secs(75)), Step::RequestCode);
    }

    #[test]
    fn flow_backs_off_and_ignores_stale_results() {
        let t0 = Instant::now();
        let mut f = Flow::new();
        f.step(t0);
        f.on_code_error(t0);
        assert_eq!(f.step(t0 + Duration::from_secs(4)), Step::Idle);
        assert_eq!(f.step(t0 + Duration::from_secs(5)), Step::RequestCode);
        f.on_code_error(t0 + Duration::from_secs(5));
        assert_eq!(f.step(t0 + Duration::from_secs(14)), Step::Idle, "second failure waits 10 s");
        assert_eq!(f.step(t0 + Duration::from_secs(15)), Step::RequestCode);
        f.on_code(t0 + Duration::from_secs(15), &reply("DDDDDD", 900, 1));
        let old = f.generation();
        assert!(matches!(f.step(t0 + Duration::from_secs(17)), Step::Poll { .. }), "interval clamped to 2 s");
        // the owner asks for a new code while the poll of the old one is in flight
        f.renew();
        assert_eq!(f.on_poll(t0 + Duration::from_secs(18), old, PollStatus::Expired), None, "stale result ignored");
        assert_eq!(f.step(t0 + Duration::from_secs(18)), Step::RequestCode);
        // ... but an approval of the old code is never lost
        assert_eq!(
            f.on_poll(t0 + Duration::from_secs(19), old, PollStatus::Approved(approval())),
            Some(Outcome::Approved(approval()))
        );
        // poll errors keep the code and slow down; slow_down raises the interval
        let mut f = Flow::new();
        f.step(t0);
        f.on_code(t0, &reply("EEEEEE", 900, 5));
        let g = f.generation();
        assert!(matches!(f.step(t0 + Duration::from_secs(5)), Step::Poll { .. }));
        f.on_poll_error(t0 + Duration::from_secs(5), g);
        assert_eq!(f.step(t0 + Duration::from_secs(9)), Step::Idle);
        assert!(matches!(f.step(t0 + Duration::from_secs(10)), Step::Poll { .. }));
        assert_eq!(f.on_poll(t0 + Duration::from_secs(10), g, PollStatus::SlowDown(10)), None);
        assert_eq!(f.step(t0 + Duration::from_secs(19)), Step::Idle);
        assert!(matches!(f.step(t0 + Duration::from_secs(20)), Step::Poll { .. }));
    }

    #[test]
    fn approval_is_stored_and_survives_license_replies() {
        let db = Database::open_in_memory().expect("in-memory db");
        assert!(apply_approval(&db, &Approval { sync_token: String::new(), ..approval() }).is_err());
        apply_approval(&db, &approval()).expect("apply");
        assert_eq!(db.effective_sync_token(), "bd1.x.y");
        assert_eq!(db.get_setting("shop_id").ok().flatten().as_deref(), Some("trial-abc"));
        assert_eq!(db.get_setting("sync_url").ok().flatten().as_deref(), Some("https://pos.baribiz.uz"));
        assert_eq!(db.get_setting("store_name").ok().flatten().as_deref(), Some("Baraka Kafe"));
        assert_eq!(db.get_setting("business_type").ok().flatten().as_deref(), Some("cafe"));
        assert_eq!(db.get_setting("shop_activated").ok().flatten().as_deref(), Some("true"));
        assert!(db.shop_bound_to_account());
        assert!(!db.demo_mode());
        assert!(crate::cafe::CafeFeatures::load(&db).is_cafe());
    }
}
