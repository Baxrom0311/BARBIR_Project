//! End-to-end sync tests against a LIVE Go server + PostgreSQL (CI job `e2e`, `.github/workflows/ci.yml`).
//!
//! Compiled only with `cargo test --features e2e`; the normal `cargo test` never sees this module. Each simulated
//! kassa is a real desktop SQLite database in a temp folder driven by the real sync worker cycle
//! ([`run_sync_cycle`]); there is no UI. The owner's web back-office is the real `/api/v1/web/*` API.
//!
//! Environment (see docs/SYNC_PROTOCOL.md, "End-to-end tests"):
//! - `E2E_SERVER_URL`   base URL of the running server (required), e.g. `http://127.0.0.1:18080`
//! - `E2E_DATABASE_URL` PostgreSQL URL of that server, used with `psql` for the epoch rotation and exact row counts
//! - `E2E_SERVER_CTL`   script that stops / starts the server (`<ctl> stop`, `<ctl> start`), for the offline scenario
//! - `E2E_WEB_ORIGIN`   an origin listed in the server's `WEB_ALLOWED_ORIGINS` (web CSRF guard)
//!
//! All scenarios run in ONE test, in order, because they share the server state (one shop, the server restart).
use super::worker::{run_sync_cycle, SyncState};
use crate::db::products::{Product, UpsertProductInput};
use crate::db::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod};
use crate::db::Database;
use crate::updater::UpdaterState;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const PASSWORD: &str = "e2e-parol-2026";

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set (see docs/SYNC_PROTOCOL.md, End-to-end tests)"))
}

fn step(msg: &str) {
    eprintln!("\n==== e2e: {msg}");
}

// ------------------------------------------------------------------------------------------------ server helpers

struct Server {
    url: String,
    db_url: String,
    ctl: String,
    origin: String,
    http: reqwest::Client,
}

impl Server {
    fn from_env() -> Self {
        Self {
            url: env("E2E_SERVER_URL").trim_end_matches('/').to_string(),
            db_url: env("E2E_DATABASE_URL"),
            ctl: env("E2E_SERVER_CTL"),
            origin: env("E2E_WEB_ORIGIN"),
            http: reqwest::Client::builder().timeout(Duration::from_secs(20)).build().expect("http client"),
        }
    }

    /// One SQL statement through `psql`; returns the trimmed unaligned output.
    fn psql(&self, sql: &str) -> String {
        let out = std::process::Command::new("psql")
            .arg(&self.db_url)
            .args(["-v", "ON_ERROR_STOP=1", "-tA", "-c", sql])
            .output()
            .expect("psql could not be started");
        assert!(out.status.success(), "psql failed for `{sql}`: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn count(&self, sql: &str) -> i64 {
        let raw = self.psql(sql);
        raw.parse().unwrap_or_else(|_| panic!("not a number from `{sql}`: {raw:?}"))
    }

    fn ctl(&self, action: &str) {
        let out = std::process::Command::new("bash").arg(&self.ctl).arg(action).output().expect("server ctl");
        assert!(
            out.status.success(),
            "server ctl {action} failed:\n{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    async fn health_ok(&self) -> bool {
        matches!(self.http.get(format!("{}/health", self.url)).send().await, Ok(r) if r.status().is_success())
    }
}

/// The owner's website session (cookie `bz_web`), for the shop created at registration.
struct Web<'a> {
    srv: &'a Server,
    cookie: String,
    shop_id: String,
    phone: String,
}

fn session_cookie(resp: &reqwest::Response) -> Option<String> {
    resp.headers().get_all(reqwest::header::SET_COOKIE).iter().find_map(|v| {
        let s = v.to_str().ok()?;
        let first = s.split(';').next()?.trim();
        let (k, val) = first.split_once('=')?;
        (k == "bz_web" && !val.is_empty()).then(|| first.to_string())
    })
}

impl<'a> Web<'a> {
    async fn register(srv: &'a Server) -> Web<'a> {
        // A unique phone per run (the job's database is fresh, but a local re-run against the same server is not).
        let tail = (chrono::Utc::now().timestamp_millis() % 10_000_000).abs();
        let phone = format!("+99890{tail:07}");
        let resp = srv
            .http
            .post(format!("{}/api/v1/web/auth/register", srv.url))
            .header("Origin", &srv.origin)
            .json(&json!({"phone": phone, "password": PASSWORD, "store_name": "E2E Do'kon"}))
            .send()
            .await
            .expect("web register");
        let status = resp.status();
        let cookie = session_cookie(&resp);
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        assert!(status.is_success(), "web register: HTTP {status} {body}");
        let shop_id = body["shops"][0]["shop_id"].as_str().expect("shop_id in register reply").to_string();
        assert!(
            !shop_id.is_empty() && shop_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            "unexpected shop id {shop_id:?}"
        );
        Web { srv, cookie: cookie.expect("bz_web cookie"), shop_id, phone }
    }

    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Value {
        let url = format!("{}/api/v1/web/shops/{}{}", self.srv.url, self.shop_id, path);
        let mut rb = self.srv.http.request(method.clone(), &url).header("Cookie", &self.cookie);
        if let Some(b) = body {
            rb = rb.header("Origin", &self.srv.origin).json(&b);
        }
        let resp = rb.send().await.unwrap_or_else(|e| panic!("{method} {path}: {e}"));
        let status = resp.status();
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        assert!(status.is_success(), "{method} {path}: HTTP {status} {v}");
        v
    }

    async fn product(&self, id: &str) -> Value {
        self.call(reqwest::Method::GET, &format!("/products/{id}"), None).await
    }

    async fn stock(&self, id: &str) -> i64 {
        self.product(id).await["stock_qty"].as_i64().expect("stock_qty")
    }

    fn sales_count(&self) -> i64 {
        self.srv.count(&format!("SELECT count(*) FROM sales WHERE shop_id = '{}'", self.shop_id))
    }

    fn log_count(&self) -> i64 {
        self.srv.count(&format!("SELECT count(*) FROM sync_log WHERE shop_id = '{}'", self.shop_id))
    }
}

// ------------------------------------------------------------------------------------------------ kassa helpers

struct Kassa {
    name: &'static str,
    db: Database,
    state: SyncState,
    dir: PathBuf,
}

impl Kassa {
    /// A brand-new kassa database, signed in to the owner's shop exactly like device onboarding does
    /// (`POST /api/v1/auth/login` -> per-device session token).
    async fn new(name: &'static str, kassa_no: i64, web: &Web<'_>) -> Kassa {
        let dir = std::env::temp_dir().join(format!("baribiz-e2e-{name}-{}", uuid::Uuid::now_v7()));
        let db = Database::open(dir.join("baribiz.db")).expect("open kassa db");
        let device_id = format!("e2e-{name}-{}", uuid::Uuid::now_v7());
        db.set_setting("device_id", &device_id).expect("device_id");
        db.set_setting("kassa_no", &kassa_no.to_string()).expect("kassa_no");
        db.set_setting("sync_url", &web.srv.url).expect("sync_url");
        let resp = web
            .srv
            .http
            .post(format!("{}/api/v1/auth/login", web.srv.url))
            .json(&json!({"phone": web.phone, "password": PASSWORD, "device_id": device_id,
                "device_name": format!("E2E kassa {name}"), "kind": "pos"}))
            .send()
            .await
            .expect("kassa login");
        let status = resp.status();
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        assert!(status.is_success(), "kassa {name} login: HTTP {status} {body}");
        let shop = body["shops"]
            .as_array()
            .and_then(|l| l.iter().find(|s| s["shop_id"] == web.shop_id.as_str()))
            .unwrap_or_else(|| panic!("login reply has no token for the shop: {body}"));
        let token = shop["sync_token"].as_str().expect("sync_token");
        db.store_shop_credentials(Some(&web.shop_id), Some(token));
        Kassa { name, db, state: SyncState::new(0), dir }
    }

    async fn cycle(&self, client: &reqwest::Client) {
        run_sync_cycle(&self.db, &self.state, &UpdaterState::default(), client).await;
    }

    fn pending(&self) -> i64 {
        self.db.pending_outbox_count().expect("pending count")
    }

    fn failed(&self) -> i64 {
        self.db.failed_outbox_count().expect("failed count")
    }

    fn product(&self, id: &str) -> Product {
        self.db.get_product_by_id(id).unwrap_or_else(|e| panic!("kassa {}: product {id}: {e}", self.name))
    }

    fn stock(&self, id: &str) -> i64 {
        self.product(id).stock_qty
    }

    fn setting(&self, key: &str) -> String {
        self.db.get_setting(key).ok().flatten().unwrap_or_default()
    }

    /// `(full_name, phone, notes)` of a local customer, if the kassa has it.
    fn customer(&self, id: &str) -> Option<(String, String, String)> {
        self.db
            .with_conn(|c| {
                use rusqlite::OptionalExtension;
                Ok(c.query_row("SELECT full_name, phone, notes FROM customers WHERE id = ?1", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .optional()?)
            })
            .expect("customer query")
    }

    /// Every product as `(id, name, sale_price, stock_qty, is_active)`, ordered by id (for whole-catalog equality).
    fn catalog(&self) -> Vec<(String, String, i64, i64, bool)> {
        self.db
            .with_conn(|c| {
                let mut st = c.prepare("SELECT id, name, sale_price, stock_qty, is_active FROM products ORDER BY id")?;
                let rows = st
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            })
            .expect("catalog query")
    }

    fn create_product(&self, name: &str, barcode: &str, pack_qty: i64, stock: i64, cost: i64, sale: i64) -> Product {
        self.db
            .upsert_product(UpsertProductInput {
                id: None,
                name: name.into(),
                barcode: barcode.into(),
                pack_barcode: None,
                category: "Ichimliklar".into(),
                pack_qty,
                stock_qty: stock,
                min_stock_qty: 1,
                cost_price: cost,
                sale_price: sale,
                pack_sale_price: None,
                is_marked: false,
            })
            .unwrap_or_else(|e| panic!("kassa {}: create product: {e}", self.name))
    }

    /// The Ombor edit form: new name / price, stock left as it is (so no `stock_adjust`).
    fn edit_product(&self, id: &str, name: &str, sale: i64) -> Product {
        let p = self.product(id);
        self.db
            .upsert_product(UpsertProductInput {
                id: Some(p.id.clone()),
                name: name.into(),
                barcode: p.barcode.clone(),
                pack_barcode: p.pack_barcode.clone(),
                category: p.category.clone(),
                pack_qty: p.pack_qty,
                stock_qty: p.stock_qty,
                min_stock_qty: p.min_stock_qty,
                cost_price: p.cost_price,
                sale_price: sale,
                pack_sale_price: p.pack_sale_price,
                is_marked: p.is_marked,
            })
            .unwrap_or_else(|e| panic!("kassa {}: edit product: {e}", self.name))
    }

    fn sell(&self, product_id: &str, qty: i64) -> String {
        let shift = self.db.ensure_open_shift("E2E Kassir", 0).expect("open shift");
        self.db
            .complete_sale(CheckoutInput {
                split: None,
                shift_id: shift.id,
                cashier_name: "E2E Kassir".into(),
                payment_method: PaymentMethod::Card,
                customer_name: String::new(),
                customer_phone: String::new(),
                discount_uzs: 0,
                paid_uzs: 0,
                items: vec![CheckoutItemInput {
                    product_id: product_id.into(),
                    sold_as_pack: false,
                    input_qty: qty,
                    marking_code: None,
                    variant_id: None,
                }],
                cafe: None,
                price_list_id: String::new(),
            })
            .unwrap_or_else(|e| panic!("kassa {}: sale: {e}", self.name))
            .id
    }
}

impl Drop for Kassa {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Runs sync cycles on every kassa until each outbox is empty (push backoff after an outage included), then two more
/// rounds so every kassa has pulled what the others pushed.
async fn settle(kassas: &[&Kassa], client: &reqwest::Client) {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        for k in kassas {
            k.cycle(client).await;
        }
        if kassas.iter().all(|k| k.pending() == 0) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "outboxes did not drain: {:?}",
            kassas.iter().map(|k| (k.name, k.pending(), k.failed())).collect::<Vec<_>>()
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    for _ in 0..2 {
        for k in kassas {
            k.cycle(client).await;
        }
    }
    for k in kassas {
        assert_eq!(k.failed(), 0, "kassa {} has events the server refused", k.name);
    }
}

// ------------------------------------------------------------------------------------------------ the scenarios

#[test]
fn e2e_two_kassas_web_and_server_restore() {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio runtime");
    rt.block_on(run_all());
}

async fn run_all() {
    let srv = Server::from_env();
    assert!(srv.health_ok().await, "server at {} is not healthy", srv.url);
    let client = reqwest::Client::builder().timeout(Duration::from_secs(10)).build().expect("sync client");

    step("setup: web account + shop, kassas A and B signed in");
    let web = Web::register(&srv).await;
    let a = Kassa::new("a", 1, &web).await;
    let b = Kassa::new("b", 2, &web).await;
    settle(&[&a, &b], &client).await;

    // ---------------------------------------------------------------- 1. sale on A reaches B exactly once
    step("1: kassa A sells -> push -> kassa B pulls, stock moves exactly once");
    let cola = a.create_product("E2E Cola", "4780000000011", 6, 24, 5_000, 7_000);
    settle(&[&a, &b], &client).await;
    assert_eq!(b.product(&cola.id).name, "E2E Cola", "product created on A reached B");
    assert_eq!(b.stock(&cola.id), 24, "initial stock (stock_adjust) reached B");
    assert_eq!(web.stock(&cola.id).await, 24);

    let sale_id = a.sell(&cola.id, 5);
    assert_eq!(a.stock(&cola.id), 19);
    settle(&[&a, &b], &client).await;
    assert_eq!(b.stock(&cola.id), 19, "B applied A's sale");
    for _ in 0..3 {
        b.cycle(&client).await;
        a.cycle(&client).await;
    }
    assert_eq!(b.stock(&cola.id), 19, "replayed pulls never apply the sale twice");
    assert_eq!(a.stock(&cola.id), 19, "A never applies its own sale twice");
    assert_eq!(web.stock(&cola.id).await, 19, "server stock");
    assert_eq!(web.sales_count(), 1);
    assert_eq!(
        srv.count(&format!("SELECT count(*) FROM sales WHERE shop_id = '{}' AND id = '{sale_id}'", web.shop_id)),
        1
    );

    // ---------------------------------------------------------------- 2. newer edit wins, stale edit loses
    step("2: product edit on B reaches A; A's older offline edit loses");
    a.edit_product(&cola.id, "E2E Cola Eski", 7_100); // A edits first, still offline (no sync)
    tokio::time::sleep(Duration::from_millis(30)).await;
    b.edit_product(&cola.id, "E2E Cola Yangi", 7_500); // B edits later: newer updated_at
    b.cycle(&client).await; // B pushes first
    settle(&[&a, &b], &client).await; // A pushes its stale edit, then pulls B's
    for k in [&a, &b] {
        let p = k.product(&cola.id);
        assert_eq!((p.name.as_str(), p.sale_price), ("E2E Cola Yangi", 7_500), "kassa {} keeps the newer edit", k.name);
        assert_eq!(p.stock_qty, 19, "an edit never moves stock (kassa {})", k.name);
    }
    let sp = web.product(&cola.id).await;
    assert_eq!(sp["name"], "E2E Cola Yangi", "server keeps the newer edit: {sp}");
    assert_eq!(sp["sale_price"], 7_500);

    // ---------------------------------------------------------------- 3. web back-office edits reach the kassas
    step("3: web back-office product_upsert / stock_adjust reach the kassas");
    web.call(reqwest::Method::PATCH, &format!("/products/{}/price", cola.id), Some(json!({"sale_price": 8_000}))).await;
    web.call(
        reqwest::Method::POST,
        &format!("/products/{}/stock-adjust", cola.id),
        Some(json!({"delta": 10, "reason": "E2E topildi"})),
    )
    .await;
    let created = web
        .call(
            reqwest::Method::POST,
            "/products",
            Some(json!({"name": "E2E Suv", "barcode": "4780000000028", "category": "Ichimliklar", "pack_qty": 12,
                "sale_price": 3_000, "cost_price": 2_000})),
        )
        .await;
    let suv_id = created["product"]["id"].as_str().expect("web product id").to_string();
    web.call(
        reqwest::Method::POST,
        &format!("/products/{suv_id}/stock-adjust"),
        Some(json!({"delta": 48, "reason": "E2E kirim"})),
    )
    .await;
    settle(&[&a, &b], &client).await;
    for k in [&a, &b] {
        let p = k.product(&cola.id);
        assert_eq!((p.sale_price, p.stock_qty), (8_000, 29), "kassa {}: web price and +10 applied", k.name);
        let s = k.product(&suv_id);
        assert_eq!((s.name.as_str(), s.pack_qty, s.sale_price, s.stock_qty), ("E2E Suv", 12, 3_000, 48), "kassa {}", k.name);
    }
    assert_eq!(web.stock(&cola.id).await, 29);
    assert_eq!(web.stock(&suv_id).await, 48);

    // ---------------------------------------------------------------- 7. customer_upsert / shop_settings from web
    step("7: customer_upsert and shop_settings from the web reach the kassas");
    let cust = web
        .call(
            reqwest::Method::POST,
            "/customers",
            Some(json!({"name": "Aziz Karimov", "phone": "+998901112233", "notes": "E2E mijoz"})),
        )
        .await;
    let cust_id = cust["party"]["id"].as_str().expect("customer id").to_string();
    web.call(
        reqwest::Method::PUT,
        "/settings",
        Some(json!({"settings": {"store_name": "E2E Market", "receipt_footer": "Xaridingiz uchun rahmat"}})),
    )
    .await;
    settle(&[&a, &b], &client).await;
    for k in [&a, &b] {
        let (name, phone, notes) = k.customer(&cust_id).unwrap_or_else(|| panic!("kassa {} has no web customer", k.name));
        assert_eq!(name, "Aziz Karimov", "kassa {}", k.name);
        assert_eq!(phone.chars().filter(char::is_ascii_digit).collect::<String>(), "998901112233", "kassa {}", k.name);
        assert_eq!(notes, "E2E mijoz", "kassa {}", k.name);
        assert_eq!(k.setting("store_name"), "E2E Market", "kassa {}", k.name);
        assert_eq!(k.setting("receipt_footer"), "Xaridingiz uchun rahmat", "kassa {}", k.name);
    }
    web.call(reqwest::Method::PUT, &format!("/customers/{cust_id}"), Some(json!({"name": "Aziz Karimov VIP"}))).await;
    settle(&[&a, &b], &client).await;
    for k in [&a, &b] {
        assert_eq!(k.customer(&cust_id).map(|c| c.0).as_deref(), Some("Aziz Karimov VIP"), "kassa {}: rename", k.name);
    }

    // ---------------------------------------------------------------- 4. epoch rotation: re-push, no duplicates
    step("4: server data epoch rotated -> kassas re-push the last 30 days, server stays idempotent");
    let sales_before = web.sales_count();
    let log_before = web.log_count();
    let stock_before = (web.stock(&cola.id).await, web.stock(&suv_id).await);
    let epoch_before = srv.psql("SELECT epoch FROM server_epoch WHERE id = 1");
    srv.psql("UPDATE server_epoch SET epoch = gen_random_uuid()::text, created_at = NOW()");
    let epoch_after = srv.psql("SELECT epoch FROM server_epoch WHERE id = 1");
    assert_ne!(epoch_before, epoch_after, "epoch rotated");
    a.cycle(&client).await;
    b.cycle(&client).await;
    let resent_a = a.state.take_restore_resent();
    let resent_b = b.state.take_restore_resent();
    eprintln!("re-queued after the epoch change: A={resent_a} B={resent_b}");
    assert!(resent_a > 0, "kassa A re-queued its synced events");
    assert!(resent_b > 0, "kassa B re-queued its synced events");
    settle(&[&a, &b], &client).await;
    assert_eq!(web.sales_count(), sales_before, "no duplicate sales after the re-push");
    assert_eq!(web.log_count(), log_before, "re-pushed events add no sync_log rows");
    assert_eq!((web.stock(&cola.id).await, web.stock(&suv_id).await), stock_before, "server stock unchanged");
    for k in [&a, &b] {
        assert_eq!((k.stock(&cola.id), k.stock(&suv_id)), (29, 48), "kassa {} stock unchanged", k.name);
    }
    // The new epoch is remembered: another cycle re-queues nothing.
    a.cycle(&client).await;
    assert_eq!(a.state.take_restore_resent(), 0);

    // ---------------------------------------------------------------- 5. fresh kassa C bootstraps from the snapshot
    step("5: fresh kassa C bootstraps from /restore/snapshot and matches A and B");
    let c = Kassa::new("c", 3, &web).await;
    assert!(c.db.arm_snapshot_bootstrap_if_young().expect("arm bootstrap"), "a new database is young");
    settle(&[&c], &client).await;
    assert_ne!(c.db.snapshot_bootstrap_state(), "pending", "bootstrap finished");
    assert_ne!(c.db.snapshot_bootstrap_state(), "unsupported", "the server offers the snapshot sections");
    assert_eq!(c.catalog(), a.catalog(), "C's catalog and stock equal A's");
    assert_eq!(c.catalog(), b.catalog(), "C's catalog and stock equal B's");
    assert_eq!(c.customer(&cust_id).map(|x| x.0).as_deref(), Some("Aziz Karimov VIP"), "customers come with the snapshot");

    // ---------------------------------------------------------------- 6. offline queue drains after a restart
    step("6: server stopped -> kassas queue sales offline -> server restarted -> queues drain without loss");
    srv.ctl("stop");
    assert!(!srv.health_ok().await, "server is down");
    a.sell(&cola.id, 1);
    a.sell(&cola.id, 1);
    b.sell(&cola.id, 1);
    b.sell(&suv_id, 2);
    a.cycle(&client).await;
    b.cycle(&client).await;
    assert!(!a.state.is_online() && !b.state.is_online(), "kassas see the server offline");
    assert!(a.pending() >= 2 && b.pending() >= 2, "sales wait in the outbox: A={} B={}", a.pending(), b.pending());
    assert_eq!((a.failed(), b.failed()), (0, 0), "an outage never parks events");
    srv.ctl("start");
    settle(&[&a, &b, &c], &client).await;
    assert_eq!((a.state.take_restore_resent(), b.state.take_restore_resent()), (0, 0), "a plain restart is not a restore");
    assert_eq!(web.sales_count(), sales_before + 4, "every offline sale reached the server exactly once");
    assert_eq!(web.stock(&cola.id).await, 26);
    assert_eq!(web.stock(&suv_id).await, 46);
    for k in [&a, &b, &c] {
        assert_eq!((k.stock(&cola.id), k.stock(&suv_id)), (26, 46), "kassa {} after the drain", k.name);
    }
    assert_eq!(a.catalog(), b.catalog());
    assert_eq!(a.catalog(), c.catalog());
    step("all scenarios passed");
}
