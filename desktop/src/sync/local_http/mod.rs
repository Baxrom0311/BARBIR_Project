use crate::db::intake::IntakeInput;
use crate::db::products::{Product, ProductFilter};
use crate::db::{constant_time_eq, now_iso, Database, DbError};
use crate::sync::worker::SyncState;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tracing::{debug, info, warn};

mod auth;
mod cafe_calls;
mod cafe_screens;
mod cafe_waiter;
mod customer_display;
mod discovery;
mod http_util;
pub(crate) mod mobile_events;
mod queries;
#[cfg(test)]
mod tests;

#[allow(unused_imports)]
use auth::*;
#[allow(unused_imports)]
use cafe_waiter::*;
#[allow(unused_imports)]
use discovery::*;
#[allow(unused_imports)]
use http_util::*;
#[allow(unused_imports)]
use mobile_events::*;
#[allow(unused_imports)]
use queries::*;

pub const LOCAL_HTTP_PORT: u16 = 8080;
pub const LOCAL_DISCOVERY_UDP_PORT: u16 = 45880;
const MAX_HTTP_BODY_BYTES: usize = 4 * 1024 * 1024; // 4 MB safety cap
const MAX_CONCURRENT_CONNECTIONS: usize = 64;
const REQUEST_DEADLINE_SECS: u64 = 30; // whole request (headers + body + handling), defeats slowloris
 // failed Bearer attempts per IP per window

/// Spawns the built-in zero-dependency Local Wi-Fi Sync HTTP Server (`0.0.0.0:8080`)
/// AND UDP Auto-Discovery responder (`0.0.0.0:45880`) directly inside `BariBiz.exe`.
/// Reads and writes `baribiz.db` directly so Mobile <-> POS stays 100% live (< 0.25s)
/// with ZERO external server process and ZERO duplicate JSON files!
pub fn spawn_embedded_local_server(db: Database, sync_state: SyncState, port: u16) {
    let started_at = Instant::now();

    // 1. Direct-SQLite Local HTTP Server on 0.0.0.0:<port>
    let http_db = db.clone();
    let http_sync = sync_state.clone();
    tokio::spawn(async move {
        let addr = format!("0.0.0.0:{port}");
        match TcpListener::bind(&addr).await {
            Ok(listener) => {
                http_sync.local_server_ready.store(true, Ordering::Relaxed);
                info!(addr = %addr, "Ichki Bari Biz! Lokal Wi-Fi HTTP server ishga tushdi (direct SQLite)");
                let limiter = Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_CONNECTIONS));
                loop {
                    match listener.accept().await {
                        Ok((stream, peer)) => {
                            // Shed load instead of spawning unbounded tasks (connection-flood protection)
                            let Ok(permit) = limiter.clone().try_acquire_owned() else {
                                drop(stream);
                                continue;
                            };
                            let conn_db = http_db.clone();
                            let conn_sync = http_sync.clone();
                            tokio::spawn(async move {
                                let _permit = permit;
                                let work = handle_http_connection(
                                    stream,
                                    peer.ip(),
                                    conn_db,
                                    conn_sync,
                                    started_at,
                                );
                                match tokio::time::timeout(
                                    std::time::Duration::from_secs(REQUEST_DEADLINE_SECS),
                                    work,
                                )
                                .await
                                {
                                    Ok(Ok(())) => {}
                                    Ok(Err(err)) => {
                                        debug!(peer = %peer, error = %err, "Lokal HTTP ulanish yakunlandi");
                                    }
                                    Err(_) => {
                                        debug!(peer = %peer, "Lokal HTTP so'rov vaqti tugadi");
                                    }
                                }
                            });
                        }
                        Err(err) => {
                            warn!(error = %err, "Lokal HTTP accept xatosi");
                            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                        }
                    }
                }
            }
            Err(err) => {
                http_sync.local_server_ready.store(false, Ordering::Relaxed);
                warn!(addr = %addr, error = %err, "Lokal HTTP server portni egallay olmadi");
            }
        }
    });

    // 2. UDP Auto-Discovery Responder on 0.0.0.0:45880
    // When Mobile broadcasts "BARIBIZ_DISCOVER" on local Wi-Fi, we reply with port + store name ONLY.
    // SECURITY: the sync token is NEVER broadcast; the phone must receive it through the pairing QR.
    let udp_db = db;
    tokio::spawn(async move {
        let addr = format!("0.0.0.0:{LOCAL_DISCOVERY_UDP_PORT}");
        let Ok(sock) = UdpSocket::bind(&addr).await else {
            debug!(addr = %addr, "UDP discovery port band");
            return;
        };
        let _ = sock.set_broadcast(true);
        info!(addr = %addr, "Lokal Wi-Fi UDP Auto-Discovery (BARIBIZ_DISCOVER) faol");
        let mut buf = [0u8; 512];
        loop {
            match sock.recv_from(&mut buf).await {
                Ok((len, src)) => {
                    let msg = String::from_utf8_lossy(&buf[..len]);
                    if msg.trim().starts_with("BARIBIZ_DISCOVER") {
                        let store = udp_db
                            .get_setting("store_name")
                            .ok()
                            .flatten()
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| "Bari Biz!".to_string());
                        let reply = discovery_reply(&store, port);
                        let _ = sock.send_to(reply.as_bytes(), src).await;
                    }
                }
                Err(_) => {
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                }
            }
        }
    });
}

async fn handle_http_connection(
    mut stream: TcpStream,
    peer_ip: IpAddr,
    db: Database,
    sync_state: SyncState,
    started_at: Instant,
) -> std::io::Result<()> {
    let mut raw = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];

    // Read HTTP headers
    let header_end = loop {
        let n = tokio::time::timeout(std::time::Duration::from_secs(10), stream.read(&mut chunk))
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "header timeout"))??;
        if n == 0 {
            return Ok(());
        }
        raw.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_subsequence(&raw, b"\r\n\r\n") {
            break pos + 4;
        }
        if raw.len() > 64 * 1024 {
            write_json_response(&mut stream, 431, "Request Header Fields Too Large", r#"{"error":"headers too large"}"#).await?;
            return Ok(());
        }
    };

    let header_str = String::from_utf8_lossy(&raw[..header_end]);
    let mut lines = header_str.lines();
    let Some(request_line) = lines.next() else {
        return Ok(());
    };
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_target = parts.next().unwrap_or("/");

    let mut headers: HashMap<String, String> = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_length: usize = headers
        .get("content-length")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    if content_length > MAX_HTTP_BODY_BYTES {
        write_json_response(&mut stream, 413, "Payload Too Large", r#"{"error":"payload too large"}"#).await?;
        return Ok(());
    }

    // Read remaining HTTP body
    let mut body = raw[header_end..].to_vec();
    while body.len() < content_length {
        let n = tokio::time::timeout(std::time::Duration::from_secs(15), stream.read(&mut chunk))
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "body timeout"))??;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    if body.len() > content_length && content_length > 0 {
        body.truncate(content_length);
    }

    // Handle CORS preflight
    if method.eq_ignore_ascii_case("OPTIONS") {
        // No CORS headers: the API is for the native mobile app only, never for browser pages.
        let resp = "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n";
        stream.write_all(resp.as_bytes()).await?;
        return Ok(());
    }

    let (path, query) = match raw_target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (raw_target, ""),
    };

    // Public endpoints
    if method.eq_ignore_ascii_case("GET") && (path == "/health" || path == "/") {
        let store_name = db
            .get_setting("store_name")
            .ok()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Bari Biz!".to_string());
        let body_json = serde_json::json!({
            "status": "ok",
            "service": "baribiz-pos-local",
            "storage": "sqlite",
            "db_status": "ok",
            "store_name": store_name,
            "uptime_sec": started_at.elapsed().as_secs(),
            "version": env!("CARGO_PKG_VERSION"),
        })
        .to_string();
        write_json_response(&mut stream, 200, "OK", &body_json).await?;
        return Ok(());
    }

    // Kitchen screen / order board browser pages (cafe phase 4): their own per-shop key in the URL, never the
    // phone's Bearer token. 404 while the module is off.
    // "Mijoz ekrani" (customer display) page: its own key in the URL; 404 while the setting is off or the key is wrong.
    if customer_display::is_display_path(path) {
        return customer_display::serve_display_request(&mut stream, peer_ip, method, path, query, &db).await;
    }
    if path.starts_with("/cafe/") {
        return cafe_screens::serve_screen_request(&mut stream, peer_ip, method, path, query, &db).await;
    }

    // Protected `/api/v1/*` endpoints: validate Bearer token
    if auth_is_blocked(peer_ip) {
        write_json_response(&mut stream, 429, "Too Many Requests", r#"{"error":"too many failed attempts"}"#).await?;
        return Ok(());
    }
    // Fail closed: with no configured token nobody is authorized (there is no built-in default token).
    // Phones hold the shop token (from the pairing QR); the legacy per-install token keeps working too.
    let expected_token = db
        .get_setting("sync_token")
        .ok()
        .flatten()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let shop_token = db
        .get_setting(crate::db::remote::SETTING_SHOP_TOKEN)
        .ok()
        .flatten()
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let auth_header = headers.get("authorization").map(|s| s.as_str()).unwrap_or("");
    let bearer = auth_header
        .strip_prefix("Bearer ")
        .or_else(|| auth_header.strip_prefix("bearer "))
        .unwrap_or("")
        .trim();
    let matches_token = |t: &str| !t.is_empty() && constant_time_eq(bearer.as_bytes(), t.as_bytes());
    if !(matches_token(&expected_token) || matches_token(&shop_token)) {
        auth_record_failure(peer_ip);
        write_json_response(&mut stream, 401, "Unauthorized", r#"{"error":"unauthorized"}"#).await?;
        return Ok(());
    }
    auth_record_success(peer_ip);

    // Handlers are synchronous SQLite work (and the waiter API may print a kitchen ticket: blocking spooler I/O),
    // so they run on tokio's blocking pool instead of stalling an async worker thread.
    let (method_owned, path_owned, query_owned) = (method.to_string(), path.to_string(), query.to_string());
    let (route_db, route_sync) = (db.clone(), sync_state.clone());
    let routed = tokio::task::spawn_blocking(move || {
        route_protected_request(&method_owned, &path_owned, &query_owned, &body, &route_db, &route_sync, started_at)
    })
    .await;
    let (status_code, status_text, resp_json) = match routed {
        Ok(r) => r,
        Err(err) => {
            warn!(error = %err, "Lokal HTTP so'rovini qayta ishlashda xato");
            (500, "Internal Server Error", r#"{"error":"internal"}"#.to_string())
        }
    };
    let license_token = crate::license::stored_token(&db);
    write_json_response_licensed(&mut stream, status_code, status_text, &resp_json, &license_token).await
}

fn route_protected_request(
    method: &str,
    path: &str,
    query: &str,
    body: &[u8],
    db: &Database,
    sync_state: &SyncState,
    started_at: Instant,
) -> (u16, &'static str, String) {
    let qparams = parse_query_params(query);

    // Waiter phone API (cafe phase 3): 404 for every path while the module is off.
    if path.starts_with("/api/v1/cafe/") {
        return route_cafe_request(method, path, body, db);
    }

    match (method, path) {
        ("GET", "/api/v1/products") => {
            let q = qparams.get("q").map(|s| s.as_str()).unwrap_or("");
            let limit: i64 = qparams
                .get("limit")
                .and_then(|s| s.parse().ok())
                .unwrap_or(2000)
                .clamp(1, 5000);
            match db.search_products(q, ProductFilter::All, None, limit) {
                Ok(list) => (200, "OK", products_json_with_track_stock(db, &list)),
                Err(err) => (500, "Internal Server Error", serde_json::json!({"error": err.to_string()}).to_string()),
            }
        }
        ("POST", "/api/v1/products") => match serde_json::from_slice::<Product>(body) {
            Ok(mut prod) => {
                // Stamp with POS server's authoritative clock so PC vs Android clock skew
                // never causes mobile product edits/deletes to be silently dropped.
                prod.updated_at = now_iso();
                if prod.created_at.trim().is_empty() {
                    prod.created_at = prod.updated_at.clone();
                }
                match db.merge_remote_products_with(std::slice::from_ref(&prod), false) {
                    Ok(_) => {
                        sync_state.catalog_revision.fetch_add(1, Ordering::Relaxed);
                        (200, "OK", serde_json::json!({"status": "ok", "product": prod}).to_string())
                    }
                    Err(err) => (400, "Bad Request", serde_json::json!({"error": err.to_string()}).to_string()),
                }
            }
            Err(err) => (400, "Bad Request", serde_json::json!({"error": err.to_string()}).to_string()),
        },
        ("POST", "/api/v1/sync/push") => {
            let req: MobileSyncPushRequest = match serde_json::from_slice(body) {
                Ok(r) => r,
                Err(err) => {
                    return (400, "Bad Request", serde_json::json!({"error": err.to_string()}).to_string());
                }
            };
            let mut accepted = Vec::with_capacity(req.events.len());
            let mut catalog_changed = false;

            for ev in req.events {
                if ev.id.trim().is_empty() {
                    continue;
                }
                if is_event_processed(db, &ev.id) {
                    accepted.push(ev.id);
                    continue;
                }
                // The effect and the "processed" mark commit together inside apply_mobile_event.
                if apply_mobile_event(db, &ev, &mut catalog_changed) {
                    accepted.push(ev.id);
                }
            }

            if catalog_changed {
                sync_state.catalog_revision.fetch_add(1, Ordering::Relaxed);
            }
            (
                200,
                "OK",
                serde_json::json!({
                    "status": "ok",
                    "accepted_ids": accepted,
                })
                .to_string(),
            )
        }
        ("GET", "/api/v1/shop/features") => (200, "OK", shop_features_json(db)),
        ("GET", "/api/v1/shop/modules") => (200, "OK", shop_modules_json(db)),
        ("PUT", "/api/v1/shop/features") => {
            (405, "Method Not Allowed", r#"{"error":"method not allowed"}"#.to_string())
        }
        ("GET", "/api/v1/movements") => {
            let limit: i64 = qparams
                .get("limit")
                .and_then(|s| s.parse().ok())
                .unwrap_or(60)
                .clamp(1, 300);
            let movs = build_local_movements(db, limit);
            (200, "OK", serde_json::to_string(&movs).unwrap_or_else(|_| "[]".into()))
        }
        ("GET", "/api/v1/dashboard/today") => {
            let summary = db.get_analytics_summary();
            let (cash, card, debt) = query_today_payment_breakdown(db);
            match summary {
                Ok(s) => (
                    200,
                    "OK",
                    serde_json::json!({
                        "revenue_uzs": s.today_revenue,
                        "profit_uzs": s.today_profit,
                        "cash_uzs": cash,
                        "card_uzs": card,
                        "debt_uzs": debt,
                        "sales_count": s.today_sales_count,
                    })
                    .to_string(),
                ),
                Err(_) => (
                    200,
                    "OK",
                    serde_json::json!({
                        "revenue_uzs": 0, "profit_uzs": 0, "cash_uzs": 0,
                        "card_uzs": 0, "debt_uzs": 0, "sales_count": 0
                    })
                    .to_string(),
                ),
            }
        }
        ("GET", "/api/v1/dashboard/debts") => {
            let (sup_debt, cust_debt) = query_debts(db);
            (
                200,
                "OK",
                serde_json::json!({
                    "supplier_debt_uzs": sup_debt,
                    "customer_debt_uzs": cust_debt,
                })
                .to_string(),
            )
        }
        ("GET", "/api/v1/dashboard/low-stock") => {
            let low = db
                .search_products("", ProductFilter::LowStock, None, 200)
                .unwrap_or_default();
            (200, "OK", serde_json::to_string(&low).unwrap_or_else(|_| "[]".into()))
        }
        ("GET", "/api/v1/dashboard/stats") => {
            let kpis = db.get_warehouse_kpis().ok();
            let sales_count = db
                .with_conn(|c| {
                    let n: i64 = c.query_row("SELECT COUNT(*) FROM sales", [], |r| r.get(0))?;
                    Ok(n)
                })
                .unwrap_or(0);
            (
                200,
                "OK",
                serde_json::json!({
                    "products_count": kpis.map(|k| k.total_products).unwrap_or(0),
                    "sales_count": sales_count,
                    "storage": "sqlite",
                    "uptime_sec": started_at.elapsed().as_secs(),
                })
                .to_string(),
            )
        }
        _ => (404, "Not Found", r#"{"error":"not found"}"#.to_string()),
    }
}

