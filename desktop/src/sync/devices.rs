//! Connected devices of this shop: rotating pairing offer (`/auth/link/offer`), `/sessions`, legacy `/devices`
//! and new-device detection. All calls reuse the sync credentials/headers; nothing here ever panics or blocks the UI.

use crate::db::Database;
use chrono::{DateTime, NaiveDateTime, Utc};
use serde::Deserialize;
use std::collections::HashSet;
use std::time::Duration;

pub const SETTING_SEEN_SESSIONS: &str = "seen_session_ids";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(12);
/// Keeps the stored "seen" set bounded.
const MAX_SEEN: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DevicesError {
    NoCredentials,
    Offline,
    /// 401/403: legacy shop token (no session) or a revoked/blocked one.
    Unauthorized,
    NotFound,
    /// 402 `subscription_required` (or the local license says the subscription lapsed): linking a NEW phone is a
    /// cloud feature. Devices already linked keep working.
    SubscriptionRequired,
    Server(u16),
}

impl DevicesError {
    pub fn user_message(&self) -> String {
        match self {
            Self::NoCredentials => "Litsenziya faollashtirilmagan. Avval litsenziyani faollashtiring.".into(),
            Self::Offline => "Internet yo'q yoki server javob bermayapti. Keyinroq qayta urinib ko'ring.".into(),
            Self::Unauthorized => "Bu kassa eski kalit bilan ulangan, shuning uchun qurilmalarni uzib bo'lmaydi. Litsenziyani qayta faollashtiring.".into(),
            Self::NotFound => "Qurilma topilmadi (allaqachon uzilgan bo'lishi mumkin).".into(),
            Self::SubscriptionRequired => crate::license::CLOUD_LIMITED_MSG.into(),
            Self::Server(c) => format!("Server xatosi ({c}). Keyinroq qayta urinib ko'ring."),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LinkOffer {
    pub code: String,
    pub qr: String,
    #[serde(default = "default_ttl")]
    pub expires_in: u64,
}

fn default_ttl() -> u64 {
    45
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Session {
    pub id: String,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub last_seen: String,
    #[serde(default)]
    pub via: String,
    #[serde(default)]
    pub current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LegacyDevice {
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub kassa_no: i64,
    #[serde(default)]
    pub last_seen: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Phone,
    Pos,
    Unknown,
}

impl DeviceKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Phone => "Telefon",
            Self::Pos => "Kassa",
            Self::Unknown => "Noma'lum",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "phone" => Self::Phone,
            "pos" => Self::Pos,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceEntry {
    /// Session id; empty for legacy-only rows (they cannot be revoked).
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub last_seen: String,
    pub via: String,
    pub current: bool,
}

impl DeviceEntry {
    pub fn revocable(&self) -> bool {
        !self.id.is_empty()
    }
}

/// "ABCD2345" -> "ABCD-2345" (anything that is not 8 characters is shown as is).
pub fn format_code(code: &str) -> String {
    let c = code.trim();
    if c.chars().count() == 8 {
        let head: String = c.chars().take(4).collect();
        let tail: String = c.chars().skip(4).collect();
        format!("{head}-{tail}")
    } else {
        c.to_string()
    }
}

pub fn parse_time(s: &str) -> Option<DateTime<Utc>> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Some(t.with_timezone(&Utc));
    }
    for fmt in ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S%.f"] {
        if let Ok(n) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(n.and_utc());
        }
    }
    None
}

/// "oxirgi faollik: 3 daqiqa oldin".
pub fn last_seen_text(last_seen: &str, now: DateTime<Utc>) -> String {
    let Some(t) = parse_time(last_seen) else { return "oxirgi faollik: noma'lum".into() };
    let secs = (now - t).num_seconds().max(0);
    let ago = if secs < 60 {
        "hozirgina".to_string()
    } else if secs < 3600 {
        format!("{} daqiqa oldin", secs / 60)
    } else if secs < 86_400 {
        format!("{} soat oldin", secs / 3600)
    } else {
        format!("{} kun oldin", secs / 86_400)
    };
    format!("oxirgi faollik: {ago}")
}

fn sort_key(e: &DeviceEntry) -> (bool, i64) {
    (!e.current, -parse_time(&e.last_seen).map(|t| t.timestamp()).unwrap_or(i64::MIN / 2))
}

/// Merges sessions and legacy rows: current device first, then most recently active. A legacy row of THIS device is
/// dropped when a current session already represents it.
pub fn merge_devices(sessions: &[Session], legacy: &[LegacyDevice], own_device_id: &str) -> Vec<DeviceEntry> {
    let has_current = sessions.iter().any(|s| s.current);
    let mut out: Vec<DeviceEntry> = sessions
        .iter()
        .map(|s| DeviceEntry {
            id: s.id.clone(),
            name: if s.device_name.trim().is_empty() { "Qurilma".into() } else { s.device_name.trim().to_string() },
            kind: DeviceKind::parse(&s.kind),
            last_seen: s.last_seen.clone(),
            via: s.via.clone(),
            current: s.current,
        })
        .collect();
    for d in legacy {
        if has_current && !own_device_id.is_empty() && d.device_id == own_device_id {
            continue;
        }
        out.push(DeviceEntry {
            id: String::new(),
            name: if d.kassa_no > 0 { format!("Kassa {}", d.kassa_no) } else { "Kassa".into() },
            kind: DeviceKind::Pos,
            last_seen: d.last_seen.clone(),
            via: String::new(),
            current: false,
        });
    }
    out.sort_by_key(sort_key);
    out
}

/// Session ids not in `seen`. Empty `seen` + `baseline_done == false` is the first run: nothing is "new".
pub fn detect_new<'a>(seen: &HashSet<String>, baseline_done: bool, sessions: &'a [Session]) -> Vec<&'a Session> {
    if !baseline_done {
        return Vec::new();
    }
    sessions.iter().filter(|s| !s.id.is_empty() && !seen.contains(&s.id)).collect()
}

struct Ctx {
    base: String,
    token: String,
    device_id: String,
}

fn ctx(db: &Database, local_server_ready: bool) -> Result<Ctx, DevicesError> {
    let token = db.effective_sync_token();
    if token.is_empty() {
        return Err(DevicesError::NoCredentials);
    }
    let base = super::worker::cloud_base_url_with(db, local_server_ready);
    if base.is_empty() {
        return Err(DevicesError::Offline);
    }
    let device_id = db.get_setting("device_id").ok().flatten().unwrap_or_else(|| "pos-terminal-1".to_string());
    Ok(Ctx { base, token, device_id })
}

async fn call(
    db: &Database,
    client: &reqwest::Client,
    c: &Ctx,
    method: reqwest::Method,
    path: &str,
) -> Result<String, DevicesError> {
    let rb = client.request(method, format!("{}{path}", c.base));
    let resp = super::worker::identity(db, rb, &c.device_id, &c.token)
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(|_| DevicesError::Offline)?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    match status {
        200..=299 => Ok(text),
        401 | 403 => Err(DevicesError::Unauthorized),
        404 => Err(DevicesError::NotFound),
        402 if text.contains("subscription_required") => Err(DevicesError::SubscriptionRequired),
        other => Err(DevicesError::Server(other)),
    }
}

pub async fn fetch_offer(db: &Database, client: &reqwest::Client, local_ready: bool) -> Result<LinkOffer, DevicesError> {
    let c = ctx(db, local_ready)?;
    let text = call(db, client, &c, reqwest::Method::POST, "/api/v1/auth/link/offer").await?;
    let offer: LinkOffer = serde_json::from_str(&text).map_err(|_| DevicesError::Server(200))?;
    if offer.code.is_empty() || offer.qr.is_empty() {
        return Err(DevicesError::Server(200));
    }
    Ok(offer)
}

pub async fn fetch_sessions(db: &Database, client: &reqwest::Client, local_ready: bool) -> Result<Vec<Session>, DevicesError> {
    let c = ctx(db, local_ready)?;
    sessions_with(db, client, &c).await
}

async fn sessions_with(db: &Database, client: &reqwest::Client, c: &Ctx) -> Result<Vec<Session>, DevicesError> {
    #[derive(Deserialize)]
    struct R {
        #[serde(default)]
        sessions: Vec<Session>,
    }
    let text = call(db, client, c, reqwest::Method::GET, "/api/v1/sessions").await?;
    serde_json::from_str::<R>(&text).map(|r| r.sessions).map_err(|_| DevicesError::Server(200))
}

/// Sessions + legacy rows merged. A legacy token (401/403 on `/sessions`) still shows the legacy list.
pub async fn fetch_connected(db: &Database, client: &reqwest::Client, local_ready: bool) -> Result<Vec<DeviceEntry>, DevicesError> {
    #[derive(Deserialize)]
    struct L {
        #[serde(default)]
        devices: Vec<LegacyDevice>,
    }
    let c = ctx(db, local_ready)?;
    let sessions = match sessions_with(db, client, &c).await {
        Ok(s) => s,
        Err(DevicesError::Unauthorized) => Vec::new(),
        Err(e) => return Err(e),
    };
    let legacy = match call(db, client, &c, reqwest::Method::GET, "/api/v1/devices").await {
        Ok(t) => serde_json::from_str::<L>(&t).map(|l| l.devices).unwrap_or_default(),
        Err(DevicesError::Offline) if sessions.is_empty() => return Err(DevicesError::Offline),
        Err(DevicesError::Unauthorized) if sessions.is_empty() => return Err(DevicesError::Unauthorized),
        Err(_) => Vec::new(),
    };
    Ok(merge_devices(&sessions, &legacy, &c.device_id))
}

pub async fn revoke(db: &Database, client: &reqwest::Client, local_ready: bool, id: &str) -> Result<(), DevicesError> {
    let safe: String = id.chars().filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_').collect();
    if safe.is_empty() || safe != id {
        return Err(DevicesError::NotFound);
    }
    let c = ctx(db, local_ready)?;
    call(db, client, &c, reqwest::Method::DELETE, &format!("/api/v1/sessions/{safe}")).await.map(|_| ())
}

pub async fn revoke_others(db: &Database, client: &reqwest::Client, local_ready: bool) -> Result<(), DevicesError> {
    let c = ctx(db, local_ready)?;
    call(db, client, &c, reqwest::Method::POST, "/api/v1/sessions/revoke-others").await.map(|_| ())
}

fn load_seen(db: &Database) -> Option<HashSet<String>> {
    let raw = db.get_setting(SETTING_SEEN_SESSIONS).ok().flatten()?;
    serde_json::from_str::<Vec<String>>(&raw).ok().map(|v| v.into_iter().collect())
}

/// One poll step: records the baseline on the first run, afterwards returns the names of sessions not seen before.
pub async fn poll_new_devices(db: &Database, client: &reqwest::Client, local_ready: bool) -> Result<Vec<String>, DevicesError> {
    let sessions = fetch_sessions(db, client, local_ready).await?;
    Ok(apply_poll(db, &sessions))
}

pub fn apply_poll(db: &Database, sessions: &[Session]) -> Vec<String> {
    let stored = load_seen(db);
    let baseline_done = stored.is_some();
    let mut seen = stored.unwrap_or_default();
    let names: Vec<String> = detect_new(&seen, baseline_done, sessions)
        .into_iter()
        .map(|s| if s.device_name.trim().is_empty() { "Qurilma".to_string() } else { s.device_name.trim().to_string() })
        .collect();
    // Keep ids still alive first so the bounded set never forgets a live session.
    let mut ids: Vec<String> = sessions.iter().map(|s| s.id.clone()).filter(|i| !i.is_empty()).collect();
    for old in seen.drain() {
        if ids.len() >= MAX_SEEN {
            break;
        }
        if !ids.contains(&old) {
            ids.push(old);
        }
    }
    if let Ok(json) = serde_json::to_string(&ids) {
        let _ = db.set_setting(SETTING_SEEN_SESSIONS, &json);
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    type Seen = Arc<Mutex<Vec<String>>>;

    /// Routes by "METHOD /path" prefix; unknown routes answer 404.
    async fn server(seen: Seen, routes: Vec<(&'static str, &'static str, &'static str)>) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = l.accept().await else { return };
                let seen = seen.clone();
                let routes = routes.clone();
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
                    let req = String::from_utf8_lossy(&raw).to_string();
                    let line = req.lines().next().unwrap_or("").to_string();
                    seen.lock().unwrap().push(req.clone());
                    let (status, body) = routes
                        .iter()
                        .find(|(p, _, _)| line.starts_with(p))
                        .map(|(_, st, b)| (*st, *b))
                        .unwrap_or(("404 Not Found", "{}"));
                    let resp = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                    let _ = s.write_all(resp.as_bytes()).await;
                });
            }
        });
        format!("http://{addr}")
    }

    fn db_for(url: &str) -> Database {
        let db = Database::open_in_memory().expect("db");
        db.set_setting("sync_url", url).unwrap();
        db.set_setting("sync_token", "tok-123").unwrap();
        db
    }

    fn sess(id: &str, name: &str, kind: &str, last: &str, current: bool) -> Session {
        Session { id: id.into(), device_name: name.into(), kind: kind.into(), created_at: String::new(), last_seen: last.into(), via: "qr".into(), current }
    }

    #[tokio::test]
    async fn test_offer_parsing_and_headers() {
        let seen: Seen = Default::default();
        let url = server(seen.clone(), vec![("POST /api/v1/auth/link/offer", "200 OK", r#"{"code":"ABCD2345","qr":"baribiz://link?c=ABCD2345&u=https%3A%2F%2Fx","expires_in":45}"#)]).await;
        let db = db_for(&url);
        let o = fetch_offer(&db, &reqwest::Client::new(), false).await.unwrap();
        assert_eq!(o.code, "ABCD2345");
        assert_eq!(o.expires_in, 45);
        assert!(o.qr.starts_with("baribiz://link?c=ABCD2345"));
        assert_eq!(format_code(&o.code), "ABCD-2345");
        let req = seen.lock().unwrap()[0].to_ascii_lowercase();
        assert!(req.contains("authorization: bearer tok-123") && req.contains("x-device-id:"));
        // The rotating offer never carries the permanent token inside the QR.
        assert!(!o.qr.contains("tok-123"));
    }

    #[tokio::test]
    async fn test_expired_or_broken_offer_is_an_error_not_a_panic() {
        let url = server(Default::default(), vec![("POST /api/v1/auth/link/offer", "200 OK", r#"{"code":"","qr":""}"#)]).await;
        assert_eq!(fetch_offer(&db_for(&url), &reqwest::Client::new(), false).await.unwrap_err(), DevicesError::Server(200));
        let url = server(Default::default(), vec![("POST /api/v1/auth/link/offer", "401 Unauthorized", r#"{"error":"x"}"#)]).await;
        assert_eq!(fetch_offer(&db_for(&url), &reqwest::Client::new(), false).await.unwrap_err(), DevicesError::Unauthorized);
        assert_eq!(fetch_offer(&db_for("http://127.0.0.1:1"), &reqwest::Client::new(), false).await.unwrap_err(), DevicesError::Offline);
        assert_eq!(format_code("abc"), "abc");
    }

    #[test]
    fn test_merge_ordering_and_fallback_names() {
        let sessions = vec![
            sess("s1", "Telefon A", "phone", "2026-12-18T10:00:00Z", false),
            sess("s2", "Kassa 1", "pos", "2026-12-18T09:00:00Z", true),
            sess("s3", "", "weird", "2026-12-18T11:00:00Z", false),
        ];
        let legacy = vec![
            LegacyDevice { device_id: "old-2".into(), kassa_no: 2, last_seen: "2026-12-18 10:30:00".into() },
            LegacyDevice { device_id: "me".into(), kassa_no: 1, last_seen: "2026-12-18 10:59:00".into() },
        ];
        let m = merge_devices(&sessions, &legacy, "me");
        let names: Vec<_> = m.iter().map(|e| e.name.as_str()).collect();
        // current first, then newest first; own legacy row dropped
        assert_eq!(names, vec!["Kassa 1", "Qurilma", "Kassa 2", "Telefon A"]);
        assert_eq!(m[1].kind, DeviceKind::Unknown);
        assert!(!m[2].revocable() && m[3].revocable());
        assert_eq!(m[3].kind.label(), "Telefon");
    }

    #[test]
    fn test_last_seen_text() {
        let now = parse_time("2026-12-18T12:00:00Z").unwrap();
        assert_eq!(last_seen_text("2026-12-18T11:57:00Z", now), "oxirgi faollik: 3 daqiqa oldin");
        assert_eq!(last_seen_text("2026-12-18T09:00:00Z", now), "oxirgi faollik: 3 soat oldin");
        assert_eq!(last_seen_text("2026-12-16T12:00:00Z", now), "oxirgi faollik: 2 kun oldin");
        assert_eq!(last_seen_text("garbage", now), "oxirgi faollik: noma'lum");
    }

    #[test]
    fn test_new_session_detection_baseline_then_new() {
        let db = Database::open_in_memory().expect("db");
        let a = vec![sess("s1", "Kassa", "pos", "", true), sess("s2", "Telefon A", "phone", "", false)];
        // first run: baseline only, no toast
        assert!(apply_poll(&db, &a).is_empty());
        // same set again: nothing new
        assert!(apply_poll(&db, &a).is_empty());
        let mut b = a.clone();
        b.push(sess("s3", "Telefon B", "phone", "", false));
        assert_eq!(apply_poll(&db, &b), vec!["Telefon B".to_string()]);
        // reported once only
        assert!(apply_poll(&db, &b).is_empty());
        // an empty first list still counts as a baseline
        let db2 = Database::open_in_memory().expect("db");
        assert!(apply_poll(&db2, &[]).is_empty());
        assert_eq!(apply_poll(&db2, &a).len(), 2);
    }

    #[tokio::test]
    async fn test_connected_list_over_http_and_legacy_token_fallback() {
        let url = server(Default::default(), vec![
            ("GET /api/v1/sessions", "200 OK", r#"{"sessions":[{"id":"s1","device_name":"Telefon A","kind":"phone","last_seen":"2026-12-18T10:00:00Z","via":"qr","current":false}]}"#),
            ("GET /api/v1/devices", "200 OK", r#"{"devices":[{"device_id":"d9","kassa_no":3,"last_seen":"2026-12-18T10:30:00Z"}]}"#),
        ]).await;
        let list = fetch_connected(&db_for(&url), &reqwest::Client::new(), false).await.unwrap();
        assert_eq!(list.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["Kassa 3", "Telefon A"]);

        // Legacy token: /sessions is 401 but the legacy list still shows.
        let url = server(Default::default(), vec![
            ("GET /api/v1/sessions", "401 Unauthorized", "{}"),
            ("GET /api/v1/devices", "200 OK", r#"{"devices":[{"device_id":"d9","kassa_no":3,"last_seen":""}]}"#),
        ]).await;
        let list = fetch_connected(&db_for(&url), &reqwest::Client::new(), false).await.unwrap();
        assert_eq!(list.len(), 1);
        assert!(!list[0].revocable());
        assert_eq!(fetch_connected(&db_for("http://127.0.0.1:1"), &reqwest::Client::new(), false).await.unwrap_err(), DevicesError::Offline);
    }

    #[tokio::test]
    async fn test_revoke_status_mapping() {
        let seen: Seen = Default::default();
        let url = server(seen.clone(), vec![
            ("DELETE /api/v1/sessions/ok1", "200 OK", r#"{"ok":true}"#),
            ("DELETE /api/v1/sessions/old1", "401 Unauthorized", "{}"),
            ("DELETE /api/v1/sessions/gone", "404 Not Found", "{}"),
            ("DELETE /api/v1/sessions/boom", "500 Internal Server Error", "x"),
            ("POST /api/v1/sessions/revoke-others", "200 OK", r#"{"ok":true,"revoked":2}"#),
        ]).await;
        let db = db_for(&url);
        let c = reqwest::Client::new();
        assert_eq!(revoke(&db, &c, false, "ok1").await, Ok(()));
        assert_eq!(revoke(&db, &c, false, "old1").await, Err(DevicesError::Unauthorized));
        assert_eq!(revoke(&db, &c, false, "gone").await, Err(DevicesError::NotFound));
        assert_eq!(revoke(&db, &c, false, "boom").await, Err(DevicesError::Server(500)));
        assert_eq!(revoke(&db, &c, false, "../x").await, Err(DevicesError::NotFound));
        assert_eq!(revoke_others(&db, &c, false).await, Ok(()));
        let off = db_for("http://127.0.0.1:1");
        assert_eq!(revoke(&off, &c, false, "ok1").await, Err(DevicesError::Offline));
        assert_eq!(revoke_others(&off, &c, false).await, Err(DevicesError::Offline));
        assert!(DevicesError::Unauthorized.user_message().contains("eski kalit"));
    }
}
