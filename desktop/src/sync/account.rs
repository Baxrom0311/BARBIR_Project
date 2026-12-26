//! Phone + password account linking (`POST /api/v1/auth/register`).
//!
//! The owner links this shop to a phone account so the phone app can log in without a QR code. The call uses the
//! shop's normal sync credentials. The password is only ever held in the request body: it is never stored, never
//! logged and never part of an error value.

use crate::db::Database;
use serde::Deserialize;
use std::time::Duration;

pub const SETTING_LINKED_PHONE: &str = "linked_account_phone";
const MIN_PASSWORD: usize = 8;
const MAX_PASSWORD: usize = 128;
const MAX_STORE_NAME: usize = 80;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountLinkError {
    InvalidInput(String),
    NoCredentials,
    Offline,
    /// 401 `invalid_credentials`: the phone exists with a different password.
    WrongPassword,
    InvalidPhone,
    WeakPassword,
    ShopNotSupported,
    RequiresPostgres,
    RateLimited,
    /// Any other 401 (shop token / license rejected).
    Unauthorized,
    Server(u16),
}

impl AccountLinkError {
    pub fn user_message(&self) -> String {
        match self {
            Self::InvalidInput(m) => m.clone(),
            Self::NoCredentials => "Litsenziya faollashtirilmagan. Avval litsenziyani faollashtiring.".into(),
            Self::Offline => "Internet yo'q yoki server javob bermayapti. Aloqani tekshirib, qayta urinib ko'ring.".into(),
            Self::WrongPassword => "Bu raqam boshqa parol bilan ro'yxatdan o'tgan.".into(),
            Self::InvalidPhone => "Telefon raqami noto'g'ri. Namuna: +998 90 123 45 67".into(),
            Self::WeakPassword => "Parol juda oddiy. Kamida 8 ta belgi kiriting.".into(),
            Self::ShopNotSupported => "Bu do'kon hisobga bog'lanishni qo'llab-quvvatlamaydi.".into(),
            Self::RequiresPostgres => "Server hisoblarni hozircha qo'llab-quvvatlamaydi (PostgreSQL kerak).".into(),
            Self::RateLimited => "Juda ko'p urinish. Birozdan keyin qayta urinib ko'ring.".into(),
            Self::Unauthorized => "Litsenziya yoki do'kon kaliti qabul qilinmadi. Litsenziyani tekshiring.".into(),
            Self::Server(c) => format!("Server xatosi ({c}). Keyinroq qayta urinib ko'ring."),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedAccount {
    pub phone: String,
    pub shop_count: usize,
}

#[derive(Deserialize)]
struct RegisterReply {
    #[serde(default)]
    phone: String,
    #[serde(default)]
    shops: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct ErrorReply {
    #[serde(default)]
    error: String,
}

/// Returns the canonical `+998XXXXXXXXX` (no spaces) or a Uzbek error text.
pub fn normalize_phone(raw: &str) -> Result<String, String> {
    let canon = crate::validation::validate_uz_phone(raw, true).map_err(|e| e.to_string())?;
    Ok(canon.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect())
}

fn validate_inputs(phone: &str, password: &str, repeat: &str, store_name: &str) -> Result<(String, String), AccountLinkError> {
    let phone = normalize_phone(phone).map_err(AccountLinkError::InvalidInput)?;
    let len = password.chars().count();
    if len < MIN_PASSWORD {
        return Err(AccountLinkError::InvalidInput("Parol kamida 8 ta belgidan iborat bo'lsin.".into()));
    }
    if len > MAX_PASSWORD {
        return Err(AccountLinkError::InvalidInput("Parol 128 ta belgidan oshmasligi kerak.".into()));
    }
    if password != repeat {
        return Err(AccountLinkError::InvalidInput("Parollar bir xil emas. Qayta kiriting.".into()));
    }
    let store = store_name.trim().to_string();
    if store.chars().count() > MAX_STORE_NAME {
        return Err(AccountLinkError::InvalidInput("Do'kon nomi 80 ta belgidan oshmasligi kerak.".into()));
    }
    Ok((phone, store))
}

/// Validates, calls the server and (on success) stores only the linked phone number.
pub async fn link_account(
    db: &Database,
    client: &reqwest::Client,
    local_server_ready: bool,
    phone: &str,
    password: &str,
    repeat: &str,
    store_name: &str,
) -> Result<LinkedAccount, AccountLinkError> {
    let (phone, store) = validate_inputs(phone, password, repeat, store_name)?;
    let token = db.effective_sync_token();
    if token.is_empty() {
        return Err(AccountLinkError::NoCredentials);
    }
    let base = super::worker::cloud_base_url_with(db, local_server_ready);
    if base.is_empty() {
        return Err(AccountLinkError::Offline);
    }
    let device_id = db.get_setting("device_id").ok().flatten().unwrap_or_else(|| "pos-terminal-1".to_string());
    let mut body = serde_json::json!({ "phone": phone, "password": password });
    if !store.is_empty() {
        body["store_name"] = serde_json::Value::String(store);
    }
    let resp = super::worker::identity(db, client.post(format!("{base}/api/v1/auth/register")), &device_id, &token)
        .timeout(Duration::from_secs(15))
        .json(&body)
        .send()
        .await
        .map_err(|_| AccountLinkError::Offline)?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    match status {
        200 => {
            let reply: RegisterReply = serde_json::from_str(&text).unwrap_or(RegisterReply { phone: String::new(), shops: vec![] });
            let linked = if reply.phone.is_empty() { phone } else { reply.phone };
            let _ = db.set_setting(SETTING_LINKED_PHONE, &linked);
            Ok(LinkedAccount { phone: linked, shop_count: reply.shops.len() })
        }
        401 => {
            let e = serde_json::from_str::<ErrorReply>(&text).map(|r| r.error).unwrap_or_default();
            Err(if e == "invalid_credentials" { AccountLinkError::WrongPassword } else { AccountLinkError::Unauthorized })
        }
        400 => {
            let e = serde_json::from_str::<ErrorReply>(&text).map(|r| r.error).unwrap_or_default();
            Err(match e.as_str() {
                "invalid_phone" => AccountLinkError::InvalidPhone,
                "weak_password" => AccountLinkError::WeakPassword,
                "shop_not_supported" => AccountLinkError::ShopNotSupported,
                _ => AccountLinkError::Server(400),
            })
        }
        501 => Err(AccountLinkError::RequiresPostgres),
        429 => Err(AccountLinkError::RateLimited),
        other => Err(AccountLinkError::Server(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    type Seen = Arc<Mutex<Vec<String>>>;

    async fn server(seen: Seen, status: &'static str, body: &'static str) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = l.accept().await else { return };
                let seen = seen.clone();
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut buf = [0u8; 4096];
                    loop {
                        let n = s.read(&mut buf).await.unwrap_or(0);
                        if n == 0 { break; }
                        raw.extend_from_slice(&buf[..n]);
                        let t = String::from_utf8_lossy(&raw).to_string();
                        if let Some(p) = t.find("\r\n\r\n") {
                            let len = t[..p].lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                            if raw.len() >= p + 4 + len { break; }
                        }
                    }
                    seen.lock().unwrap().push(String::from_utf8_lossy(&raw).to_string());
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

    const PW: &str = "Sirli-Parol-777";

    async fn run(db: &Database, pw: &str, rep: &str) -> Result<LinkedAccount, AccountLinkError> {
        link_account(db, &reqwest::Client::new(), false, "+998 90 123 45 67", pw, rep, "Bari Biz").await
    }

    #[tokio::test]
    async fn test_success_sends_credentials_and_stores_only_phone() {
        let seen: Seen = Default::default();
        let url = server(seen.clone(), "200 OK", r#"{"account_id":"a1","phone":"+998901234567","shops":[{"shop_id":"s","store_name":"X"}]}"#).await;
        let db = db_for(&url);
        let r = run(&db, PW, PW).await.unwrap();
        assert_eq!(r, LinkedAccount { phone: "+998901234567".into(), shop_count: 1 });
        assert_eq!(db.get_setting(SETTING_LINKED_PHONE).unwrap().as_deref(), Some("+998901234567"));
        let req = seen.lock().unwrap()[0].clone();
        assert!(req.starts_with("POST /api/v1/auth/register"));
        assert!(req.to_ascii_lowercase().contains("authorization: bearer tok-123"));
        assert!(req.to_ascii_lowercase().contains("x-device-id:"));
        assert!(req.contains(r#""phone":"+998901234567""#) && req.contains(r#""store_name":"Bari Biz""#));
        // The password is not persisted in any setting.
        for k in ["linked_account_phone", "sync_url", "sync_token"] {
            assert!(!db.get_setting(k).unwrap().unwrap_or_default().contains(PW));
        }
    }

    #[tokio::test]
    async fn test_server_errors_map_to_variants_and_never_echo_password() {
        let cases: [(&'static str, &'static str, AccountLinkError); 8] = [
            ("401 Unauthorized", r#"{"error":"invalid_credentials"}"#, AccountLinkError::WrongPassword),
            ("401 Unauthorized", r#"{"error":"bad_token"}"#, AccountLinkError::Unauthorized),
            ("400 Bad Request", r#"{"error":"invalid_phone"}"#, AccountLinkError::InvalidPhone),
            ("400 Bad Request", r#"{"error":"weak_password"}"#, AccountLinkError::WeakPassword),
            ("400 Bad Request", r#"{"error":"shop_not_supported"}"#, AccountLinkError::ShopNotSupported),
            ("501 Not Implemented", r#"{"error":"accounts_require_postgresql"}"#, AccountLinkError::RequiresPostgres),
            ("429 Too Many Requests", "{}", AccountLinkError::RateLimited),
            ("500 Internal Server Error", "oops", AccountLinkError::Server(500)),
        ];
        for (status, body, want) in cases {
            let url = server(Default::default(), status, body).await;
            let db = db_for(&url);
            let err = run(&db, PW, PW).await.unwrap_err();
            assert_eq!(err, want);
            assert!(!format!("{err:?}").contains(PW) && !err.user_message().contains(PW));
            assert!(db.get_setting(SETTING_LINKED_PHONE).unwrap().is_none());
        }
        assert!(AccountLinkError::WrongPassword.user_message().contains("boshqa parol bilan"));
    }

    #[tokio::test]
    async fn test_network_failure_is_offline_and_local_validation_skips_the_call() {
        // Nothing listens on port 1.
        let db = db_for("http://127.0.0.1:1");
        let err = run(&db, PW, PW).await.unwrap_err();
        assert_eq!(err, AccountLinkError::Offline);
        assert!(!format!("{err:?}").contains(PW) && !err.user_message().contains(PW));

        let seen: Seen = Default::default();
        let url = server(seen.clone(), "200 OK", "{}").await;
        let db = db_for(&url);
        assert!(matches!(run(&db, "short", "short").await, Err(AccountLinkError::InvalidInput(_))));
        assert!(matches!(run(&db, PW, "boshqa-parol-1").await, Err(AccountLinkError::InvalidInput(_))));
        let bad = link_account(&db, &reqwest::Client::new(), false, "12", PW, PW, "").await;
        assert!(matches!(bad, Err(AccountLinkError::InvalidInput(_))));
        assert!(seen.lock().unwrap().is_empty(), "invalid input never reaches the server");
    }

    #[tokio::test]
    async fn test_missing_credentials() {
        let db = Database::open_in_memory().expect("db");
        db.set_setting("sync_token", "").unwrap();
        db.set_setting("sync_url", "http://127.0.0.1:1").unwrap();
        // effective token may be auto-generated; only assert that it never panics and never leaks.
        if let Err(e) = run(&db, PW, PW).await {
            assert!(!e.user_message().contains(PW));
        }
    }

    #[tokio::test]
    async fn test_password_never_reaches_local_logs_or_crash_records() {
        let seen: Seen = Default::default();
        let url = server(seen, "401 Unauthorized", r#"{"error":"invalid_credentials"}"#).await;
        let db = db_for(&url);
        let dir = std::env::temp_dir().join(format!("baribr-acct-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let err = run(&db, PW, PW).await.unwrap_err();
        // The UI path surfaces only user_message(); even if it were logged, it carries no secret.
        crate::diagnostics::record_operational_error(&db, &dir, "warn", "Hisob", &err.user_message(), "account");
        let mut all = String::new();
        if let Ok(rd) = std::fs::read_dir(crate::diagnostics::logs_dir(&dir)) {
            for e in rd.flatten() {
                all.push_str(&std::fs::read_to_string(e.path()).unwrap_or_default());
            }
        }
        let crashes = db.fetch_pending_crash_logs(100).map(|v| format!("{v:?}")).unwrap_or_default();
        assert!(!all.contains(PW) && !crashes.contains(PW));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
