//! HTTP calls to the license server (`/api/v1/license/*`).
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Debug, Clone, Deserialize, Default)]
pub(crate) struct ServerReply {
    #[serde(default)]
    pub(crate) status: String,
    #[serde(default)]
    pub(crate) token: Option<String>,
    #[serde(default)]
    pub(crate) server_time: i64,
    /// Sync protocol v2: the shop this license belongs to and its sync bearer token.
    #[serde(default)]
    pub(crate) shop_id: Option<String>,
    #[serde(default)]
    pub(crate) sync_token: Option<String>,
    #[serde(default)]
    pub(crate) error: String,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) enum ClientError {
    /// No internet / server unreachable (retry later, never a verdict about the license).
    Network(String),
    /// The server answered with a definite error code.
    Server { http: u16, code: String },
}

impl ClientError {
    pub(crate) fn user_message(&self) -> String {
        match self {
            ClientError::Network(_) => "Internet yo'q yoki server javob bermayapti. Aloqani tekshirib, qayta urining.".into(),
            ClientError::Server { code, .. } => match code.as_str() {
                "license_invalid" => "Litsenziya kaliti noto'g'ri. Kalitni qayta tekshiring.".into(),
                "license_revoked" => "Bu litsenziya bekor qilingan. Sotuvchi bilan bog'laning.".into(),
                "license_expired" => "Litsenziya muddati tugagan. Uzaytirish uchun sotuvchi bilan bog'laning.".into(),
                "device_limit" => "Bu kalit allaqachon boshqa kompyuter(lar)da ishlatilgan. Sotuvchi bilan bog'laning.".into(),
                "not_activated" => "Bu kompyuterda litsenziya faollashtirilmagan. Kalitni kiriting.".into(),
                "trial_limit" => "Bu tarmoqdan juda ko'p sinov so'rovi bo'ldi. Sotuvchi bilan bog'laning.".into(),
                "device_blocked" => "Bu kompyuter bloklangan. Sotuvchi bilan bog'laning.".into(),
                "rate_limited" => "Juda ko'p urinish. Bir daqiqadan keyin qayta urining.".into(),
                "fingerprint_invalid" => "Kompyuter ma'lumotlarini o'qib bo'lmadi. Ilovani administrator sifatida ishga tushiring.".into(),
                "license_not_configured" | "license_admin_disabled" => "Litsenziya serveri hali sozlanmagan.".into(),
                other => format!("Server xatosi: {other}"),
            },
        }
    }
}

/// `path` is e.g. `trial`, `activate`, `refresh`.
pub(crate) async fn call(
    path: &str,
    key: Option<&str>,
    device_id: &str,
    fingerprint: &BTreeMap<String, String>,
) -> Result<ServerReply, ClientError> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| ClientError::Network(e.to_string()))?;
    let url = format!("{}/api/v1/license/{path}", super::server_url());
    let mut body = serde_json::json!({ "device_id": device_id, "fingerprint": fingerprint });
    if let Some(k) = key {
        body["key"] = serde_json::Value::String(k.to_string());
    }
    let resp = client
        .post(&url)
        .json(&body)
        .send()
        .await
        .map_err(|e| ClientError::Network(e.to_string()))?;
    let http = resp.status().as_u16();
    let text = resp.text().await.map_err(|e| ClientError::Network(e.to_string()))?;
    let parsed: ServerReply = serde_json::from_str(&text).unwrap_or_default();
    if (200..300).contains(&http) {
        Ok(parsed)
    } else if http >= 500 && parsed.error.is_empty() {
        Err(ClientError::Network(format!("HTTP {http}")))
    } else {
        Err(ClientError::Server { http, code: if parsed.error.is_empty() { format!("http_{http}") } else { parsed.error } })
    }
}
