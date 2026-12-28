//! Snapshot bootstrap (network side). A brand-new kassa, or the owner's "Serverdan tiklash", downloads the shop's
//! state from `GET /api/v1/restore/snapshot` and imports it in one transaction (`db::snapshot_import`), then the
//! normal pull continues from the stock section's `log_seq`. No replay of `sync_log` from seq 0 is needed, so the
//! server may prune old log rows (`SYNC_LOG_RETENTION_DAYS`).
//!
//! Order matters for exactness: `stock` is read first and must come from ONE consistent snapshot (every page with the
//! same `log_seq`; a whole shop normally fits one 20 000-row page, and the read is retried when pushes move it between
//! pages). The other sections are read after it and are idempotent under the replay that follows.
use super::worker::{identity, snapshot_unsupported, urlencode_cursor, MAX_SNAPSHOT_PAGES};
use crate::db::snapshot_import::{ImportReport, SnapshotBundle, BOOTSTRAP_SECTIONS};
use crate::db::{Database, DbError};
use serde::Deserialize;
use std::future::Future;
use tracing::{debug, info, warn};

/// Rows per page of the stock section (the server's maximum for it).
pub const STOCK_PAGE_LIMIT: usize = 20_000;
/// Rows per page of every other section (the server's maximum).
pub const SECTION_PAGE_LIMIT: usize = 500;
/// How often the stock read is retried when the pages came from different snapshots.
const STOCK_ATTEMPTS: usize = 3;

#[derive(Debug, PartialEq)]
pub enum BootstrapOutcome {
    /// Imported; the pull continues from the snapshot cursor.
    Done(ImportReport),
    /// The server has no bootstrap sections (older server, JSON store, LAN server): keep the legacy replay.
    Unsupported,
    /// Transient (network, server busy, local events still unsent, pages kept moving): retry on the next cycle.
    /// The pull waits meanwhile, so the log is never replayed from 0 underneath a pending bootstrap.
    Retry(String),
}

#[derive(Debug, PartialEq)]
pub enum FetchError {
    Unsupported,
    Transient(String),
}

#[derive(Debug, Default, Deserialize)]
pub struct SnapshotPage {
    #[serde(default)]
    pub items: Vec<serde_json::Value>,
    #[serde(default)]
    pub next_cursor: String,
    #[serde(default)]
    pub more: bool,
    /// Absent on servers that predate the bootstrap: such a server cannot bootstrap exactly.
    #[serde(default)]
    pub log_seq: Option<i64>,
}

pub fn snapshot_url(base_url: &str, section: &str, limit: usize, cursor: &str) -> String {
    let mut url = format!("{base_url}/api/v1/restore/snapshot?section={section}&limit={limit}");
    if !cursor.is_empty() {
        url.push_str("&cursor=");
        url.push_str(&urlencode_cursor(cursor));
    }
    url
}

/// Pages through one section. Returns its items and the `log_seq` of every page.
pub async fn collect_section<F, Fut>(mut fetch: F) -> Result<(Vec<serde_json::Value>, Vec<Option<i64>>), FetchError>
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Result<SnapshotPage, FetchError>>,
{
    let mut items = Vec::new();
    let mut seqs = Vec::new();
    let mut cursor = String::new();
    for _ in 0..MAX_SNAPSHOT_PAGES {
        let page = fetch(cursor.clone()).await?;
        seqs.push(page.log_seq);
        items.extend(page.items);
        if !page.more || page.next_cursor.is_empty() || page.next_cursor == cursor {
            return Ok((items, seqs));
        }
        cursor = page.next_cursor;
    }
    // A shop this large (or a server repeating itself) cannot be bootstrapped completely: never import half of it.
    Err(FetchError::Transient(format!("snapshot: {MAX_SNAPSHOT_PAGES} sahifadan oshdi")))
}

/// The one `log_seq` all pages share, `Err(true)` when a page has none (old server), `Err(false)` when they differ.
pub fn consistent_seq(seqs: &[Option<i64>]) -> Result<i64, bool> {
    let mut out: Option<i64> = None;
    for s in seqs {
        let Some(s) = *s else { return Err(true) };
        match out {
            None => out = Some(s),
            Some(prev) if prev != s => return Err(false),
            _ => {}
        }
    }
    out.ok_or(true)
}

/// Who is asking: the same identity headers as push / pull.
#[derive(Clone, Copy)]
struct Ctx<'a> {
    db: &'a Database,
    client: &'a reqwest::Client,
    base_url: &'a str,
    device_id: &'a str,
    sync_token: &'a str,
}

async fn fetch_page(c: Ctx<'_>, section: &str, limit: usize, cursor: String) -> Result<SnapshotPage, FetchError> {
    let url = snapshot_url(c.base_url, section, limit, &cursor);
    let resp = identity(c.db, c.client.get(&url), c.device_id, c.sync_token)
        .send()
        .await
        .map_err(|e| FetchError::Transient(format!("tarmoq: {e}")))?;
    let status = resp.status();
    if !status.is_success() {
        let code = status.as_u16();
        let body = if matches!(code, 400 | 404 | 501) { resp.text().await.unwrap_or_default() } else { String::new() };
        if snapshot_unsupported(code, &body) {
            return Err(FetchError::Unsupported);
        }
        return Err(FetchError::Transient(format!("{section}: HTTP {code}")));
    }
    resp.json::<SnapshotPage>().await.map_err(|e| FetchError::Transient(format!("{section}: noto'g'ri JSON: {e}")))
}

/// Downloads every bootstrap section and imports it. Never panics; every failure is `Retry` or `Unsupported`.
pub async fn run(
    db: &Database,
    client: &reqwest::Client,
    base_url: &str,
    device_id: &str,
    sync_token: &str,
) -> BootstrapOutcome {
    let ctx = Ctx { db, client, base_url, device_id, sync_token };
    let fetch = move |section: &'static str, limit: usize| move |cursor: String| fetch_page(ctx, section, limit, cursor);
    let mut stock = None;
    for attempt in 0..STOCK_ATTEMPTS {
        match collect_section(fetch("stock", STOCK_PAGE_LIMIT)).await {
            Ok((items, seqs)) => match consistent_seq(&seqs) {
                Ok(seq) => {
                    stock = Some((items, seq));
                    break;
                }
                Err(true) => return BootstrapOutcome::Unsupported,
                Err(false) => debug!(attempt, "Snapshot: zaxira sahifalari turli paytda o'qildi — qayta o'qiladi"),
            },
            Err(FetchError::Unsupported) => return BootstrapOutcome::Unsupported,
            Err(FetchError::Transient(m)) => return BootstrapOutcome::Retry(m),
        }
    }
    let Some((stock, cursor)) = stock else {
        return BootstrapOutcome::Retry("snapshot: zaxira sahifalari doim o'zgarmoqda".into());
    };
    let mut bundle = SnapshotBundle { cursor, stock, sections: Vec::with_capacity(BOOTSTRAP_SECTIONS.len()) };
    for section in BOOTSTRAP_SECTIONS {
        match collect_section(fetch(section, SECTION_PAGE_LIMIT)).await {
            Ok((items, _)) => bundle.sections.push((section.to_string(), items)),
            Err(FetchError::Unsupported) => return BootstrapOutcome::Unsupported,
            Err(FetchError::Transient(m)) => return BootstrapOutcome::Retry(m),
        }
    }
    match db.import_snapshot(&bundle) {
        Ok(report) => BootstrapOutcome::Done(report),
        Err(DbError::Validation(m)) => BootstrapOutcome::Retry(m),
        Err(e) => BootstrapOutcome::Retry(e.to_string()),
    }
}

/// Runs a pending bootstrap (one sync cycle). Returns `(pull_allowed, catalog_changed)`: the pull must wait while a
/// bootstrap is still pending, so the log is never replayed from 0 underneath it.
pub async fn maybe_run(
    db: &Database,
    client: &reqwest::Client,
    base_url: &str,
    device_id: &str,
    sync_token: &str,
) -> (bool, bool) {
    if !db.snapshot_bootstrap_pending() {
        return (true, false);
    }
    match run(db, client, base_url, device_id, sync_token).await {
        BootstrapOutcome::Done(report) => {
            info!(
                applied = report.applied,
                skipped = report.skipped,
                stock_rows = report.stock_rows,
                cursor = db.pull_cursor(),
                "Do'kon ma'lumotlari serverdagi snapshotdan tiklandi"
            );
            for w in report.warnings.iter().take(20) {
                warn!("Snapshot: {w}");
            }
            (true, true)
        }
        BootstrapOutcome::Unsupported => {
            warn!("Server snapshot bootstrapni qo'llamaydi — jurnal boshidan o'qiladi (eski usul)");
            let _ = db.set_snapshot_bootstrap_state("unsupported");
            (true, false)
        }
        BootstrapOutcome::Retry(reason) => {
            debug!(reason = %reason, "Snapshot bootstrap keyingi siklda qayta uriniladi");
            (false, false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn urls_carry_section_limit_and_the_encoded_cursor() {
        assert_eq!(snapshot_url("https://x", "stock", 20000, ""), "https://x/api/v1/restore/snapshot?section=stock&limit=20000");
        assert_eq!(
            snapshot_url("https://x", "price_lists", 500, "a+b"),
            "https://x/api/v1/restore/snapshot?section=price_lists&limit=500&cursor=a%2Bb"
        );
    }

    #[test]
    fn stock_is_exact_only_when_every_page_shares_one_log_seq() {
        assert_eq!(consistent_seq(&[Some(7)]), Ok(7));
        assert_eq!(consistent_seq(&[Some(7), Some(7)]), Ok(7));
        assert_eq!(consistent_seq(&[Some(7), Some(8)]), Err(false), "pages from two snapshots");
        assert_eq!(consistent_seq(&[None]), Err(true), "old server without log_seq");
        assert_eq!(consistent_seq(&[]), Err(true));
    }

    #[test]
    fn collect_section_follows_the_cursor_and_stops_on_a_repeat() {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        rt.block_on(async {
            let calls = Arc::new(Mutex::new(Vec::<String>::new()));
            let c2 = calls.clone();
            let (items, seqs) = collect_section(move |cursor: String| {
                c2.lock().unwrap().push(cursor.clone());
                async move {
                    Ok(match cursor.as_str() {
                        "" => SnapshotPage { items: vec![json!(1)], next_cursor: "c1".into(), more: true, log_seq: Some(4) },
                        _ => SnapshotPage { items: vec![json!(2)], next_cursor: String::new(), more: false, log_seq: Some(4) },
                    })
                }
            })
            .await
            .unwrap();
            assert_eq!((items.len(), seqs), (2, vec![Some(4), Some(4)]));
            assert_eq!(*calls.lock().unwrap(), vec!["".to_string(), "c1".to_string()]);
            // a server repeating its cursor cannot loop us
            let r = collect_section(|_c: String| async {
                Ok(SnapshotPage { items: vec![], next_cursor: "same".into(), more: true, log_seq: Some(1) })
            })
            .await;
            assert!(r.is_ok());
            let e = collect_section(|_c: String| async { Err::<SnapshotPage, _>(FetchError::Transient("x".into())) }).await;
            assert_eq!(e, Err(FetchError::Transient("x".into())));
        });
    }

    type Seen = Arc<Mutex<Vec<String>>>;

    /// Fake server: `route(first request line)` answers every request.
    async fn spawn_server(seen: Seen, route: impl Fn(&str) -> (u16, String) + Send + Sync + 'static) -> String {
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
                    let line = text.lines().next().unwrap_or("").to_string();
                    seen.lock().unwrap().push(line.clone());
                    let (status, body) = route(&line);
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

    fn page(items: serde_json::Value, log_seq: i64) -> (u16, String) {
        (200, json!({"section": "x", "items": items, "next_cursor": "", "more": false, "log_seq": log_seq}).to_string())
    }

    /// A shop as the server holds it at log_seq 40: two products, one with a variant, a cashier, a customer with a
    /// debt line, a wholesale price list, a discount rule and the module profile.
    fn shop_route(line: &str) -> (u16, String) {
        let section = line.split("section=").nth(1).and_then(|r| r.split('&').next()).unwrap_or("");
        match section {
            "stock" => page(
                json!([
                    {"record": "product", "id": "p-cola", "stock_qty": 17},
                    {"record": "product", "id": "p-shirt", "stock_qty": 5},
                    {"record": "variant", "id": "v-m", "product_id": "p-shirt", "stock_qty": 5}
                ]),
                40,
            ),
            "products" => page(
                json!([
                    {"id": "p-cola", "name": "Cola", "barcode": "4780001", "pack_barcode": null, "category": "Ichimliklar",
                     "pack_qty": 12, "min_stock_qty": 0, "cost_price": 6000, "sale_price": 8000, "pack_sale_price": null,
                     "is_marked": false, "stock_qty": 999, "is_active": true,
                     "created_at": "2026-12-01T00:00:00Z", "updated_at": "2026-12-01T00:00:00Z"},
                    {"id": "p-shirt", "name": "Ko'ylak", "barcode": "4780002", "pack_barcode": null, "category": "Kiyim",
                     "pack_qty": 1, "min_stock_qty": 0, "cost_price": 50000, "sale_price": 100000, "pack_sale_price": null,
                     "is_marked": false, "stock_qty": 999, "is_active": true,
                     "created_at": "2026-12-01T00:00:00Z", "updated_at": "2026-12-01T00:00:00Z"}
                ]),
                41,
            ),
            "variants" => page(
                json!([{"id": "v-m", "product_id": "p-shirt", "size": "M", "color": "Qora", "sku": "", "barcode": "4780003",
                        "sale_price": null, "stock_qty": 999, "is_active": true, "created_at": "2026-12-01T00:00:00Z",
                        "updated_at": "2026-12-01T00:00:00Z"}]),
                41,
            ),
            "staff" => page(
                json!([{"id": "st-1", "full_name": "Kassir Ali", "role": "kassir", "pin_hash": "pbkdf2-sha256$100000$c2FsdA$aGFzaA", "active": true,
                        "updated_at": "2026-12-01T00:00:00Z"}]),
                41,
            ),
            "customers" => page(
                json!([
                    {"record": "customer", "id": "c-1", "full_name": "Vali", "phone": "+998901234567", "debt_uzs": 30000,
                     "created_at": "2026-12-01T00:00:00Z", "updated_at": "2026-12-01T00:00:00Z"},
                    {"record": "customer_debt_tx", "id": "t-1", "customer_id": "c-1", "customer_name": "Vali",
                     "customer_phone": "+998901234567", "tx_type": "debt", "payment_method": "cash", "amount_uzs": 30000,
                     "delta_uzs": 30000, "created_at": "2026-12-01T00:00:00Z"}
                ]),
                41,
            ),
            "price_lists" => page(
                json!([
                    {"record": "price_list", "id": "pl-u", "name": "Ulgurji", "sort_order": 1, "deleted": false,
                     "updated_at": "2026-12-28T10:00:00Z"},
                    {"record": "product_price", "product_id": "p-cola", "price_list_id": "pl-u", "price": 7000, "tiers": [],
                     "updated_at": "2026-12-28T10:00:00Z"}
                ]),
                41,
            ),
            _ => page(json!([]), 41),
        }
    }

    fn fresh_db(url: &str) -> Database {
        let db = Database::open_in_memory().expect("db");
        db.set_setting("sync_url", url).unwrap();
        db.store_shop_credentials(Some("trial-1"), Some("shop-token"));
        db
    }

    #[test]
    fn a_young_kassa_bootstraps_from_the_snapshot_and_pulls_on_from_its_cursor() {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let seen = Seen::default();
            let url = spawn_server(seen.clone(), shop_route).await;
            let db = fresh_db(&url);
            assert!(db.arm_snapshot_bootstrap_if_young().unwrap());
            assert!(db.snapshot_bootstrap_pending());
            let client = reqwest::Client::new();
            let (pull_ok, changed) = maybe_run(&db, &client, &url, "kassa-new", "shop-token").await;
            assert!(pull_ok && changed);
            assert_eq!(db.snapshot_bootstrap_state(), "done");
            assert!(!db.own_recovery_pending(), "the snapshot holds the own events: no replay from 0");
            assert_eq!(db.pull_cursor(), 40, "pull continues from the STOCK page's log_seq");

            // stock from the stock section, never from the products section (999)
            let cola = db.get_product_by_id("p-cola").unwrap();
            assert_eq!((cola.name.as_str(), cola.stock_qty), ("Cola", 17));
            assert_eq!(db.get_product_by_id("p-shirt").unwrap().stock_qty, 5);
            let v_stock: i64 = db
                .with_conn(|c| Ok(c.query_row("SELECT stock_qty FROM product_variants WHERE id = 'v-m'", [], |r| r.get(0))?))
                .unwrap();
            assert_eq!(v_stock, 5);
            // customers: balance rebuilt from the ledger line; staff, price list imported
            let debt: i64 =
                db.with_conn(|c| Ok(c.query_row("SELECT debt_uzs FROM customers WHERE id = 'c-1'", [], |r| r.get(0))?)).unwrap();
            assert_eq!(debt, 30000);
            let staff: i64 =
                db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM staff WHERE id = 'st-1'", [], |r| r.get(0))?)).unwrap();
            assert_eq!(staff, 1);
            let price: i64 = db
                .with_conn(|c| {
                    Ok(c.query_row("SELECT price FROM product_prices WHERE product_id = 'p-cola' AND price_list_id = 'pl-u'", [], |r| {
                        r.get(0)
                    })?)
                })
                .unwrap();
            assert_eq!(price, 7000);
            // stock first, then every other section
            let lines = seen.lock().unwrap().clone();
            assert!(lines[0].contains("section=stock&limit=20000"), "{lines:?}");
            assert_eq!(lines.len(), 1 + BOOTSTRAP_SECTIONS.len());

            // The pull after the cursor: a sale at seq 41 moves stock once; the snapshot ledger line replayed under a
            // new event id (seq 41 too) is not booked twice.
            let sale = crate::db::remote::RemoteEvent {
                seq: 41,
                event_id: "ev-41".into(),
                device_id: "kassa-2".into(),
                event_type: "sale".into(),
                entity_id: "s-41".into(),
                payload: json!({"id": "s-41", "receipt_number": 9, "kassa_no": 2, "total_uzs": 16000, "created_at": "2026-12-29T10:00:00Z",
                    "items": [{"id": "i-41", "product_id": "p-cola", "barcode": "4780001", "base_qty": 2, "unit_price": 8000}]}),
                created_at: "2026-12-29T10:00:00Z".into(),
            };
            db.apply_remote_event(&sale, "kassa-new").unwrap();
            assert_eq!(db.get_product_by_id("p-cola").unwrap().stock_qty, 15);
            let line = crate::db::remote::RemoteEvent {
                seq: 42,
                event_id: "ev-42".into(),
                device_id: "kassa-2".into(),
                event_type: "customer_debt_tx".into(),
                entity_id: "t-1".into(),
                payload: json!({"id": "t-1", "customer_id": "c-1", "tx_type": "debt", "amount_uzs": 30000}),
                created_at: String::new(),
            };
            db.apply_remote_event(&line, "kassa-new").unwrap();
            let debt: i64 =
                db.with_conn(|c| Ok(c.query_row("SELECT debt_uzs FROM customers WHERE id = 'c-1'", [], |r| r.get(0))?)).unwrap();
            assert_eq!(debt, 30000);
            assert_eq!(db.pull_cursor(), 42);
        });
    }

    #[test]
    fn an_old_server_keeps_the_legacy_replay_and_trouble_keeps_the_pull_waiting() {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let client = reqwest::Client::new();
            // old server: invalid_section
            let old = spawn_server(Seen::default(), |_| (400, r#"{"error":"invalid_section"}"#.into())).await;
            let db = fresh_db(&old);
            db.set_snapshot_bootstrap_state("pending").unwrap();
            assert_eq!(maybe_run(&db, &client, &old, "k", "shop-token").await, (true, false));
            assert_eq!(db.snapshot_bootstrap_state(), "unsupported");

            // a server without log_seq cannot bootstrap exactly either
            let no_seq = spawn_server(Seen::default(), |_| (200, r#"{"items":[],"more":false}"#.into())).await;
            let db = fresh_db(&no_seq);
            db.set_snapshot_bootstrap_state("pending").unwrap();
            assert_eq!(run(&db, &client, &no_seq, "k", "shop-token").await, BootstrapOutcome::Unsupported);

            // outage: stays pending, the pull waits
            let down = spawn_server(Seen::default(), |_| (503, "{}".into())).await;
            let db = fresh_db(&down);
            db.set_snapshot_bootstrap_state("pending").unwrap();
            assert_eq!(maybe_run(&db, &client, &down, "k", "shop-token").await, (false, false));
            assert!(db.snapshot_bootstrap_pending());

            // stock pages from two snapshots (a push between them) are never imported
            let moving = spawn_server(Seen::default(), |line: &str| {
                if line.contains("cursor=") {
                    page(json!([{"record": "product", "id": "b", "stock_qty": 1}]), 9)
                } else {
                    (200, json!({"items": [{"record": "product", "id": "a", "stock_qty": 1}], "next_cursor": "n", "more": true, "log_seq": 8}).to_string())
                }
            })
            .await;
            let db = fresh_db(&moving);
            db.set_snapshot_bootstrap_state("pending").unwrap();
            assert!(matches!(run(&db, &client, &moving, "k", "shop-token").await, BootstrapOutcome::Retry(_)));
            assert!(db.snapshot_bootstrap_pending());
            assert_eq!(db.pull_cursor(), 0);
        });
    }

    #[test]
    fn unsent_local_events_block_the_import_and_nothing_changes() {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let url = spawn_server(Seen::default(), shop_route).await;
            let db = fresh_db(&url);
            db.upsert_product(crate::db::products::UpsertProductInput {
                id: None, name: "Mahalliy".into(), barcode: "111".into(), pack_barcode: None, category: "".into(),
                pack_qty: 1, stock_qty: 3, min_stock_qty: 0, cost_price: 1, sale_price: 2, pack_sale_price: None, is_marked: false,
            })
            .unwrap();
            assert!(db.pending_outbox_count().unwrap() > 0);
            assert!(db.request_snapshot_restore().is_err(), "the owner is told to send the queue first");
            db.set_snapshot_bootstrap_state("pending").unwrap();
            let out = run(&db, &reqwest::Client::new(), &url, "k", "shop-token").await;
            assert!(matches!(out, BootstrapOutcome::Retry(_)), "{out:?}");
            assert!(db.get_product_by_id("p-cola").is_err(), "nothing imported");
            assert!(db.snapshot_bootstrap_pending());
        });
    }

    #[test]
    fn only_a_young_database_is_armed_and_only_once() {
        let db = Database::open_in_memory().unwrap();
        assert!(db.arm_snapshot_bootstrap_if_young().unwrap());
        db.set_snapshot_bootstrap_state("done").unwrap();
        assert!(!db.arm_snapshot_bootstrap_if_young().unwrap(), "evaluated once");

        let old = Database::open_in_memory().unwrap();
        old.upsert_product(crate::db::products::UpsertProductInput {
            id: None, name: "Bor".into(), barcode: "222".into(), pack_barcode: None, category: "".into(),
            pack_qty: 1, stock_qty: 1, min_stock_qty: 0, cost_price: 1, sale_price: 2, pack_sale_price: None, is_marked: false,
        })
        .unwrap();
        assert!(!old.arm_snapshot_bootstrap_if_young().unwrap());
        assert_eq!(old.snapshot_bootstrap_state(), "legacy", "an existing install keeps its incremental pull");
    }
}
