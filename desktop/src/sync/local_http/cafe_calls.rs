//! Embedded Wi-Fi server: guest calls for the waiter phone (cafe module `qr_call`, spec
//! `docs/superpowers/specs/2026-12-27-cafe-qr-call.md`). Served under the waiter API gate (cafe + `tables` +
//! `waiter_app`, see `cafe_waiter::route_cafe_request`).
//!
//! - `GET  /api/v1/cafe/calls`                -> `{"enabled": bool, "calls": [{id, table_id, table_label, kind, text, created_at}]}`
//!   (`enabled = false` and no calls while `qr_call` is off; `table_id` = the matching local table or "")
//! - `POST /api/v1/cafe/calls/{id}/dismiss`   -> `{"ok": true}`; unknown / already handled id -> 404
//!
//! The list is the kassa's in-memory board (`cafe/qr_call.rs`), filled by the sync worker from the cloud; a dismiss
//! here hides the call on the kassa too and is acked to the server on the next poll.
use crate::cafe::features::CafeFeatures;
use crate::cafe::qr_call;
use crate::db::Database;
use std::collections::HashMap;

pub(super) type CallsRoute = (u16, &'static str, String);

/// `Some` for the calls paths, `None` for every other `/api/v1/cafe/*` path.
pub(super) fn route_calls(method: &str, path: &str, db: &Database) -> Option<CallsRoute> {
    if path == "/api/v1/cafe/calls" {
        return Some(match method {
            "GET" => list(db),
            _ => not_found(),
        });
    }
    let rest = path.strip_prefix("/api/v1/cafe/calls/")?;
    let id = rest.strip_suffix("/dismiss")?;
    if method != "POST" || id.is_empty() || id.contains('/') || id.len() > 64 {
        return Some(not_found());
    }
    if !CafeFeatures::load(db).qr_call_on() || !qr_call::dismiss(id) {
        return Some(not_found());
    }
    Some((200, "OK", r#"{"ok":true}"#.to_string()))
}

fn not_found() -> CallsRoute {
    (404, "Not Found", r#"{"error":"not found"}"#.to_string())
}

fn list(db: &Database) -> CallsRoute {
    if !CafeFeatures::load(db).qr_call_on() {
        return (200, "OK", serde_json::json!({"enabled": false, "calls": []}).to_string());
    }
    // ref -> local table id (the phone highlights that table)
    let mut by_ref: HashMap<String, String> = HashMap::new();
    if let (Ok(Some(qr)), Ok(tables)) = (db.cafe_qr_menu(), db.cafe_tables(false)) {
        for t in tables {
            by_ref.insert(qr_call::table_ref(&qr.token, &t.id), t.id);
        }
    }
    let calls: Vec<serde_json::Value> = qr_call::live_calls()
        .into_iter()
        .map(|c| {
            serde_json::json!({
                "id": c.id,
                "table_id": by_ref.get(&c.table_ref).cloned().unwrap_or_default(),
                "table_label": c.table_label,
                "kind": c.kind,
                "text": qr_call::call_text(&c.table_label, &c.kind),
                "created_at": c.created_at,
            })
        })
        .collect();
    (200, "OK", serde_json::json!({"enabled": true, "calls": calls}).to_string())
}
