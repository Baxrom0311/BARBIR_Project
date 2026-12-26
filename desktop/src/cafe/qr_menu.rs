//! Public QR menu (module `qr_menu`, spec `docs/superpowers/specs/2026-12-27-cafe-qr-menu.md`): guests scan a QR code
//! on the table and open a read-only menu page served by the cloud server at `<sync_url>/menu/<token>`.
//!
//! The kassa owns the token: 32 random hex characters (UUID v4 randomness), stored in the `settings` row
//! [`KEY_QR_MENU`] as `{"token", "title"}` and synced as the `cafe_config` entity kind `qr_menu`, key `menu` (LWW like
//! every other cafe_config entity, so a second kassa of the shop shows the same URL). The server shows the page only
//! while the shop's feature profile is a fast-food / cafe with `qr_menu` on; "Yangi havola" replaces the token (old
//! printed QR codes stop working). Nothing here runs in shop mode: the settings panel is only reachable with the
//! module on, and the server never sees a token before the owner turned it on.
use super::config_sync::{self, KIND_QR_MENU};
use crate::db::{Database, DbError, DbResult};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// `settings` key of the local copy.
pub const KEY_QR_MENU: &str = "cafe_qr_menu";
/// The only key of the `qr_menu` kind (same as the server's `models.QRMenuKey`).
pub const QR_MENU_KEY: &str = "menu";
/// Length of a token this kassa makes.
pub const TOKEN_CHARS: usize = 32;
/// Server limits (`models.ValidQRMenuToken`, `maxQRMenuTitle`).
const TOKEN_MIN: usize = 22;
const TOKEN_MAX: usize = 64;
const MAX_TITLE_CHARS: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QrMenuSettings {
    pub token: String,
    pub title: String,
}

/// Same rule as the server: 22..64 characters of `A-Z a-z 0-9 _ -`.
pub fn valid_token(token: &str) -> bool {
    (TOKEN_MIN..=TOKEN_MAX).contains(&token.len())
        && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A fresh random token (32 lowercase hex characters).
pub fn new_token() -> String {
    crate::db::generate_secret().chars().take(TOKEN_CHARS).collect()
}

/// The guest menu address: `<server>/menu/<token>` (no trailing slash on the server part).
pub fn menu_url(server_base: &str, token: &str) -> String {
    format!("{}/menu/{}", server_base.trim().trim_end_matches('/'), token.trim())
}

/// Title shown on the page: the store name, clipped to the server's limit ("" = the server falls back).
pub fn clean_title(title: &str) -> String {
    title.trim().chars().take(MAX_TITLE_CHARS).collect::<String>().trim().to_string()
}

fn load_conn(conn: &Connection) -> DbResult<Option<QrMenuSettings>> {
    let raw: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", params![KEY_QR_MENU], |r| r.get(0))
        .optional()?;
    Ok(raw
        .and_then(|r| serde_json::from_str::<QrMenuSettings>(&r).ok())
        .filter(|s| valid_token(&s.token)))
}

fn store_conn(conn: &Connection, s: &QrMenuSettings) -> DbResult<()> {
    let raw = serde_json::to_string(s)?;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![KEY_QR_MENU, raw],
    )?;
    Ok(())
}

/// `cafe_config` data of the entity (for `config_sync::enqueue_current_tx`); `None` = no token.
pub(crate) fn qr_menu_data(conn: &Connection, key: &str) -> DbResult<Option<Value>> {
    if key != QR_MENU_KEY {
        return Ok(None);
    }
    Ok(load_conn(conn)?.map(|s| json!({"token": s.token, "title": s.title})))
}

/// Pulled `qr_menu` entity (another kassa made / rotated the token): stored locally, never queued again. A bad payload
/// is a validation error (reported as malformed). Never deferred.
pub(crate) fn apply_remote_qr_menu(conn: &Connection, key: &str, data: Option<&Map<String, Value>>) -> DbResult<bool> {
    if key != QR_MENU_KEY {
        return Err(DbError::Validation(format!("cafe_config: qr_menu key {key:?}")));
    }
    let Some(d) = data else {
        conn.execute("DELETE FROM settings WHERE key = ?1", params![KEY_QR_MENU])?;
        return Ok(true);
    };
    let token = d.get("token").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if !valid_token(token) {
        return Err(DbError::Validation("cafe_config: qr_menu token".into()));
    }
    let title = clean_title(d.get("title").and_then(Value::as_str).unwrap_or(""));
    store_conn(conn, &QrMenuSettings { token: token.to_string(), title })?;
    Ok(true)
}

impl Database {
    /// The stored QR menu settings (`None` = no token yet).
    pub fn cafe_qr_menu(&self) -> DbResult<Option<QrMenuSettings>> {
        self.with_conn(|conn| load_conn(conn))
    }

    /// Makes sure a token exists and carries `title`: creates one the first time, or updates the title when the store
    /// name changed. Only a change is stored and queued (`cafe_config` qr_menu, same transaction); otherwise nothing is
    /// written.
    pub fn cafe_qr_menu_ensure(&self, title: &str) -> DbResult<QrMenuSettings> {
        let title = clean_title(title);
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let current = load_conn(&tx)?;
            let next = match current {
                Some(s) if s.title == title => return Ok(s),
                Some(s) => QrMenuSettings { token: s.token, title },
                None => QrMenuSettings { token: new_token(), title },
            };
            save_and_queue(&tx, &next)?;
            tx.commit()?;
            Ok(next)
        })
    }

    /// "Yangi havola": a new token replaces the old one (old printed QR codes stop working once synced).
    pub fn cafe_qr_menu_rotate(&self, title: &str) -> DbResult<QrMenuSettings> {
        let next = QrMenuSettings { token: new_token(), title: clean_title(title) };
        if !valid_token(&next.token) {
            return Err(DbError::Validation("Havola yaratib bo'lmadi".into()));
        }
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            save_and_queue(&tx, &next)?;
            tx.commit()?;
            Ok(next)
        })
    }
}

fn save_and_queue(tx: &Connection, s: &QrMenuSettings) -> DbResult<()> {
    if !valid_token(&s.token) {
        return Err(DbError::Validation("Havola yaratib bo'lmadi".into()));
    }
    store_conn(tx, s)?;
    config_sync::enqueue_current_tx(tx, KIND_QR_MENU, QR_MENU_KEY)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Database {
        Database::open_in_memory().expect("db")
    }

    fn qr_events(db: &Database) -> Vec<Value> {
        db.fetch_pending_outbox(1000)
            .expect("outbox")
            .into_iter()
            .filter(|e| e.event_type == config_sync::EVENT_TYPE && e.payload["kind"] == KIND_QR_MENU)
            .map(|e| e.payload)
            .collect()
    }

    #[test]
    fn tokens_are_random_server_valid_and_urls_are_clean() {
        let (a, b) = (new_token(), new_token());
        assert_eq!(a.len(), TOKEN_CHARS);
        assert!(valid_token(&a) && valid_token(&b));
        assert_ne!(a, b);
        assert!(!valid_token("short"));
        assert!(!valid_token(&"a".repeat(65)));
        assert!(!valid_token(&format!("{}/x", "a".repeat(30))));
        assert_eq!(menu_url("https://pos.baribiz.uz/ ", "abc"), "https://pos.baribiz.uz/menu/abc");
        assert_eq!(clean_title(&"x".repeat(150)).chars().count(), 100);
    }

    #[test]
    fn ensure_creates_once_updates_title_and_rotate_replaces() {
        let db = db();
        assert!(db.cafe_qr_menu().expect("read").is_none());
        let first = db.cafe_qr_menu_ensure(" Oqtepa ").expect("ensure");
        assert!(valid_token(&first.token));
        assert_eq!(first.title, "Oqtepa");
        assert_eq!(qr_events(&db).len(), 1);
        // same title: nothing new queued, same token
        assert_eq!(db.cafe_qr_menu_ensure("Oqtepa").expect("again"), first);
        assert_eq!(qr_events(&db).len(), 1);
        // store renamed: same token, new title, one more event
        let renamed = db.cafe_qr_menu_ensure("Oqtepa Lavash").expect("rename");
        assert_eq!(renamed.token, first.token);
        assert_eq!(qr_events(&db).len(), 2);
        let rotated = db.cafe_qr_menu_rotate("Oqtepa Lavash").expect("rotate");
        assert_ne!(rotated.token, first.token);
        let evs = qr_events(&db);
        assert_eq!(evs.len(), 3);
        let last = &evs[2];
        assert_eq!(last["key"], QR_MENU_KEY);
        assert_eq!(last["data"]["token"], rotated.token.as_str());
        assert_eq!(last["data"]["title"], "Oqtepa Lavash");
        assert_eq!(db.cafe_qr_menu().expect("read"), Some(rotated));
    }

    #[test]
    fn pulled_entity_is_stored_and_bad_ones_are_rejected() {
        let db = db();
        let tok = "b".repeat(32);
        db.with_conn(|conn| {
            let ok = json!({"token": tok, "title": "Kafe"});
            assert!(apply_remote_qr_menu(conn, QR_MENU_KEY, ok.as_object()).expect("apply"));
            assert!(apply_remote_qr_menu(conn, "other", ok.as_object()).is_err());
            let bad = json!({"token": "short"});
            assert!(apply_remote_qr_menu(conn, QR_MENU_KEY, bad.as_object()).is_err());
            Ok(())
        })
        .expect("conn");
        assert_eq!(db.cafe_qr_menu().expect("read"), Some(QrMenuSettings { token: tok, title: "Kafe".into() }));
        // nothing queued by applying a pulled entity
        assert!(qr_events(&db).is_empty());
        db.with_conn(|conn| apply_remote_qr_menu(conn, QR_MENU_KEY, None)).expect("delete");
        assert!(db.cafe_qr_menu().expect("read").is_none());
    }

    #[test]
    fn feature_flag_is_inert_in_shop_mode_and_absent_from_old_payloads() {
        use crate::cafe::CafeFeatures;
        let shop = CafeFeatures::default();
        let raw = serde_json::to_string(&shop).expect("json");
        assert!(!raw.contains("qr_menu"), "{raw}");
        let mut f = CafeFeatures { qr_menu: true, ..CafeFeatures::default() };
        assert!(!f.qr_menu_on(), "shop + switch = off");
        f.business_type = "cafe".into();
        assert!(f.qr_menu_on());
        assert!(serde_json::to_string(&f).expect("json").contains("\"qr_menu\":true"));
        let back: CafeFeatures = serde_json::from_str(r#"{"business_type":"fastfood"}"#).expect("parse");
        assert!(!back.qr_menu);
    }

    #[test]
    fn full_pull_path_through_config_sync() {
        let db = db();
        let tok = "c".repeat(32);
        let payload = json!({"kind": "qr_menu", "key": "menu", "data": {"token": tok, "title": "T"}, "updated_at": "2026-12-27T08:00:00Z"});
        let mut defer = Vec::new();
        db.with_conn(|conn| config_sync::apply_remote(conn, &payload, &mut defer)).expect("apply");
        assert!(defer.is_empty());
        assert_eq!(db.cafe_qr_menu().expect("read").map(|s| s.token), Some(tok));
    }
}
