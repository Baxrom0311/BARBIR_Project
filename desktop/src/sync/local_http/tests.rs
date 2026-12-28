//! Embedded Wi-Fi server tests (moved out of local_http.rs).
use super::*;

#[test]
fn test_embedded_local_http_direct_sqlite_sync() {
    let db = Database::open_in_memory().expect("open mem db");
    let sync_state = SyncState::new(0);
    let started = Instant::now();

    // 1. Mobile pushes a brand-new product via /api/v1/sync/push
    let push_body = serde_json::json!({
        "device_id": "mob-test-1",
        "events": [{
            "id": "ev-mob-1",
            "event_type": "product_upsert",
            "entity_id": "prod-mob-1",
            "payload": {
                "id": "prod-mob-1",
                "name": "Chortoq 0.5L",
                "barcode": "4780011122233",
                "pack_barcode": null,
                "category": "Suv",
                "pack_qty": 12,
                "stock_qty": 24,
                "min_stock_qty": 6,
                "cost_price": 3500,
                "sale_price": 5000,
                "pack_sale_price": 58000,
                "is_marked": false,
                "is_active": true,
                "created_at": "2026-11-27T00:00:00Z",
                "updated_at": "2026-11-27T00:00:00Z"
            }
        }]
    })
    .to_string();

    let (code, _, resp) = route_protected_request(
        "POST",
        "/api/v1/sync/push",
        "",
        push_body.as_bytes(),
        &db,
        &sync_state,
        started,
    );
    assert_eq!(code, 200);
    assert!(resp.contains("ev-mob-1"));
    assert_eq!(sync_state.catalog_revision(), 1);

    // 2. Immediately visible in SQLite & GET /api/v1/products!
    let (code2, _, list_json) =
        route_protected_request("GET", "/api/v1/products", "", b"", &db, &sync_state, started);
    assert_eq!(code2, 200);
    assert!(list_json.contains("Chortoq 0.5L"));
    assert!(list_json.contains("4780011122233"));

    // 3. Replaying the same event ID is strictly idempotent
    let (code3, _, _) = route_protected_request(
        "POST",
        "/api/v1/sync/push",
        "",
        push_body.as_bytes(),
        &db,
        &sync_state,
        started,
    );
    assert_eq!(code3, 200);
    assert_eq!(sync_state.catalog_revision(), 1);
}

fn new_event(id: &str, kind: &str, payload: serde_json::Value) -> MobileOutboxEvent {
    MobileOutboxEvent {
        id: id.to_string(),
        event_type: kind.to_string(),
        payload,
    }
}

fn sample_product(db: &Database, stock: i64) -> Product {
    db.upsert_product(crate::db::products::UpsertProductInput {
        id: None,
        name: "Test Suv".into(),
        barcode: "4780055500011".into(),
        pack_barcode: None,
        category: "Ichimliklar".into(),
        pack_qty: 6,
        stock_qty: stock,
        min_stock_qty: 2,
        cost_price: 3_000,
        sale_price: 4_000,
        pack_sale_price: None,
        is_marked: false,
    })
    .expect("upsert")
}

#[test]
fn test_discovery_reply_never_contains_token() {
    let reply = discovery_reply("Bari Biz!", 8080);
    assert!(!reply.to_lowercase().contains("token"));
    assert!(reply.contains("baribiz-pos"));
}

#[test]
fn test_mobile_audit_is_applied_as_delta_not_absolute() {
    let db = Database::open_in_memory().expect("db");
    let p = sample_product(&db, 30);
    // Mobile counted 25 while it believed 20 were in stock -> +5, applied on top of the LIVE stock (30).
    let ev = new_event(
        "audit-1",
        "inventory_audit",
        serde_json::json!({"items": [{
            "product_id": p.id, "barcode": p.barcode,
            "expected_qty": 20, "counted_qty": 25
        }]}),
    );
    let mut changed = false;
    assert!(apply_mobile_event(&db, &ev, &mut changed));
    assert!(changed);
    assert_eq!(db.get_product_by_id(&p.id).unwrap().stock_qty, 35);
}

#[test]
fn test_mobile_event_error_handling_and_ack_semantics() {
    let db = Database::open_in_memory().expect("db");
    let p = sample_product(&db, 10);
    // Deterministic failure (writeoff more than stock) -> permanent: acknowledged and logged, stock untouched.
    let wo = new_event(
        "wo-1",
        "writeoff",
        serde_json::json!({"product_id": p.id, "qty_base": 999, "reason": "test"}),
    );
    let mut changed = false;
    assert!(apply_mobile_event(&db, &wo, &mut changed));
    assert_eq!(db.get_product_by_id(&p.id).unwrap().stock_qty, 10);
    // A valid intake is applied exactly once even if the same event id is pushed again.
    let intake = new_event(
        "in-1",
        "stock_intake",
        serde_json::json!({"product_id": p.id, "units_qty": 5, "packs_qty": 0, "unit_cost": 3000, "paid_uzs": 15000}),
    );
    let (code, _, _) = route_protected_request(
        "POST",
        "/api/v1/sync/push",
        "",
        serde_json::json!({"events": [{"id": intake.id, "event_type": intake.event_type, "payload": intake.payload}]})
            .to_string()
            .as_bytes(),
        &db,
        &SyncState::new(0),
        Instant::now(),
    );
    assert_eq!(code, 200);
    let again = route_protected_request(
        "POST",
        "/api/v1/sync/push",
        "",
        serde_json::json!({"events": [{"id": "in-1", "event_type": "stock_intake", "payload": {"product_id": p.id, "units_qty": 5, "unit_cost": 3000}}]})
            .to_string()
            .as_bytes(),
        &db,
        &SyncState::new(0),
        Instant::now(),
    );
    assert_eq!(again.0, 200);
    assert_eq!(db.get_product_by_id(&p.id).unwrap().stock_qty, 15);
    // Unknown event types are acknowledged (and logged), never retried forever.
    let mut c2 = false;
    assert!(apply_mobile_event(&db, &new_event("x-1", "from_the_future", serde_json::json!({})), &mut c2));
}

#[test]
fn test_auth_failure_throttle_per_ip() {
    let ip: IpAddr = "10.250.250.7".parse().unwrap();
    assert!(!auth_is_blocked(ip));
    for _ in 0..AUTH_FAIL_LIMIT {
        auth_record_failure(ip);
    }
    assert!(auth_is_blocked(ip));
    let other: IpAddr = "10.250.250.8".parse().unwrap();
    assert!(!auth_is_blocked(other), "limit is per IP");
    auth_record_success(ip);
    assert!(!auth_is_blocked(ip));
}

/// Real TCP round-trip against the embedded server: token is mandatory, no CORS headers are sent.
#[test]
fn test_http_server_requires_bearer_token_and_sends_no_cors() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let db = Database::open_in_memory().expect("db");
        let token = db.get_setting("sync_token").unwrap().unwrap();
        let port = 38_471u16;
        spawn_embedded_local_server(db, SyncState::new(0), port);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;

        async fn get(port: u16, auth: Option<&str>) -> String {
            let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let hdr = auth.map(|a| format!("Authorization: Bearer {a}\r\n")).unwrap_or_default();
            let req = format!("GET /api/v1/products HTTP/1.1\r\nHost: x\r\n{hdr}Connection: close\r\n\r\n");
            s.write_all(req.as_bytes()).await.unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).await.unwrap();
            out
        }
        let no_auth = get(port, None).await;
        assert!(no_auth.starts_with("HTTP/1.1 401"), "{no_auth}");
        let wrong = get(port, Some("baribr-dev-token")).await;
        assert!(wrong.starts_with("HTTP/1.1 401"), "legacy default token must not work");
        let ok = get(port, Some(&token)).await;
        assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
        assert!(!ok.to_lowercase().contains("access-control"));
    });
}

#[test]
fn test_mobile_stale_clock_and_exact_blok_kirim_sync() {
    let db = Database::open_in_memory().expect("db");
    let sync_state = SyncState::new(0);
    let started = Instant::now();
    let prod = sample_product(&db, 10); // pack_qty = 6

    // 1. Mobile sends a product edit with a 2024 clock behind the PC's clock -> MUST NOT be dropped!
    let stale_edit = serde_json::json!({
        "events": [{
            "id": "ev-stale-clock-1",
            "event_type": "product_upsert",
            "payload": {
                "id": prod.id,
                "name": "Test Suv Yangi",
                "barcode": prod.barcode,
                "pack_barcode": null,
                "category": "Suv",
                "pack_qty": 6,
                "stock_qty": 999,
                "min_stock_qty": 4,
                "cost_price": 3500,
                "sale_price": 5500,
                "pack_sale_price": 32000,
                "is_marked": false,
                "is_active": true,
                "created_at": "2024-01-01T00:00:00Z",
                "updated_at": "2024-01-01T00:00:00Z"
            }
        }]
    })
    .to_string();
    let (code, _, _) = route_protected_request(
        "POST",
        "/api/v1/sync/push",
        "",
        stale_edit.as_bytes(),
        &db,
        &sync_state,
        started,
    );
    assert_eq!(code, 200);
    let after_edit = db.get_product_by_id(&prod.id).unwrap();
    assert_eq!(after_edit.name, "Test Suv Yangi");
    assert_eq!(after_edit.sale_price, 5500);
    // Live stock MUST remain 10 (overwrite_stock = false) even when mobile sent 999!
    assert_eq!(after_edit.stock_qty, 10);

    // 2. Mobile sends exact Blok Kirim (2 blok x 50_000 = 100_000, pack_qty=6, unit_cost=8_333, paid=100_000)
    // Previously unit_cost * 12 = 99_996 < 100_000 failed validation and dropped the intake!
    let blok_kirim = serde_json::json!({
        "events": [{
            "id": "ev-blok-kirim-1",
            "event_type": "stock_intake",
            "payload": {
                "product_id": prod.id,
                "barcode": prod.barcode,
                "packs_qty": 2,
                "units_qty": 0,
                "unit_cost": 8333,
                "pack_cost": 50000,
                "paid_uzs": 100000,
                "supplier_name": "Mobil Blok Test"
            }
        }]
    })
    .to_string();
    let (code2, _, _) = route_protected_request(
        "POST",
        "/api/v1/sync/push",
        "",
        blok_kirim.as_bytes(),
        &db,
        &sync_state,
        started,
    );
    assert_eq!(code2, 200);
    let after_kirim = db.get_product_by_id(&prod.id).unwrap();
    assert_eq!(after_kirim.stock_qty, 22, "10 + (2 x 6) = 22 dona");
}

#[test]
fn test_wifi_stocktake_and_product_edit_are_forwarded_to_the_cloud() {
    let db = Database::open_in_memory().expect("db");
    let p = sample_product(&db, 30);
    let before: Vec<String> = db.fetch_pending_outbox(50).unwrap().into_iter().map(|e| e.id).collect();
    db.mark_outbox_synced(&before).unwrap();

    let audit = new_event(
        "ev-audit",
        "inventory_audit",
        serde_json::json!({"id": "audit-9", "items": [
            {"product_id": p.id, "barcode": p.barcode, "expected_qty": 30, "counted_qty": 28},
            {"product_id": "gone", "barcode": "000", "product_name": "Yo'q tovar", "expected_qty": 1, "counted_qty": 0}
        ]}),
    );
    let mut changed = false;
    assert!(apply_mobile_event(&db, &audit, &mut changed));
    assert_eq!(db.get_product_by_id(&p.id).unwrap().stock_qty, 28);
    assert!(is_event_processed(&db, "ev-audit"));
    let queued = db.fetch_pending_outbox(50).unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].event_type, "inventory_audit");
    let deferred: i64 = db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM deferred_remote_events", [], |r| r.get(0))?)).unwrap();
    assert_eq!(deferred, 1, "unmatched product is deferred, not dropped");

    let mut edited = db.get_product_by_id(&p.id).unwrap();
    edited.sale_price += 500;
    let edit = new_event("ev-edit", "product_upsert", serde_json::to_value(&edited).unwrap());
    assert!(apply_mobile_event(&db, &edit, &mut changed));
    let kinds: Vec<String> = db.fetch_pending_outbox(50).unwrap().into_iter().map(|e| e.event_type).collect();
    assert!(kinds.contains(&"product_upsert".to_string()), "{kinds:?}");
}

#[test]
fn test_phone_product_edit_and_cloud_copy_commit_atomically() {
    let db = Database::open_in_memory().expect("db");
    let prod = sample_product(&db, 10);
    // Drain what creating the product queued so only the phone edit is visible below.
    let ids: Vec<String> = db.fetch_pending_outbox(50).unwrap().into_iter().map(|e| e.id).collect();
    db.mark_outbox_synced(&ids).unwrap();

    let edit = |name: &str| {
        new_event(
            "phone-ev-1",
            "product_upsert",
            serde_json::json!({
                "id": prod.id, "name": name, "barcode": prod.barcode, "pack_barcode": null, "category": "Suv",
                "pack_qty": 6, "min_stock_qty": 2, "cost_price": 3000, "sale_price": 4500, "pack_sale_price": null,
                "is_marked": false, "is_active": true, "created_at": "2024-01-01T00:00:00Z", "updated_at": "2024-01-01T00:00:00Z"
            }),
        )
    };

    // 1. The outbox insert fails (table missing): the whole edit rolls back, the phone gets no ack and retries.
    db.with_conn(|c| Ok(c.execute_batch("ALTER TABLE sync_outbox RENAME TO sync_outbox_gone")?)).unwrap();
    let mut changed = false;
    let acked = apply_mobile_event(&db, &edit("Yangi nom"), &mut changed);
    assert!(!acked, "a database failure is transient: not acknowledged");
    assert_eq!(db.get_product_by_id(&prod.id).unwrap().name, "Test Suv", "no local change without the cloud copy");
    db.with_conn(|c| Ok(c.execute_batch("ALTER TABLE sync_outbox_gone RENAME TO sync_outbox")?)).unwrap();

    // 2. Normal run: local merge AND the cloud copy under the phone's own event id, together.
    let acked = apply_mobile_event(&db, &edit("Yangi nom"), &mut changed);
    assert!(acked && changed);
    assert_eq!(db.get_product_by_id(&prod.id).unwrap().name, "Yangi nom");
    let pending = db.fetch_pending_outbox(50).unwrap();
    let copy = pending.iter().find(|e| e.id == "phone-ev-1").expect("cloud copy under the phone event id");
    assert_eq!(copy.event_type, "product_upsert");
    assert_eq!(copy.payload["name"], serde_json::json!("Yangi nom"));

    // 3. Re-sending the same phone event neither duplicates the outbox row nor fails.
    let before = db.fetch_pending_outbox(50).unwrap().len();
    let _ = apply_mobile_event(&db, &edit("Yangi nom 2"), &mut changed);
    assert_eq!(db.fetch_pending_outbox(50).unwrap().iter().filter(|e| e.id == "phone-ev-1").count(), 1);
    assert_eq!(db.fetch_pending_outbox(50).unwrap().len(), before);
}

// ---- cafe mode over Wi-Fi (inert for shops) ----

#[test]
fn test_wifi_products_carry_track_stock_and_shop_features_route() {
    let db = Database::open_in_memory().expect("db");
    let sync_state = SyncState::new(0);
    let started = Instant::now();
    let shop_item = sample_product(&db, 10);

    // Shop: every product tracked, features document never saved -> {}.
    let (code, _, body) = route_protected_request("GET", "/api/v1/products", "", b"", &db, &sync_state, started);
    assert_eq!(code, 200);
    let list: serde_json::Value = serde_json::from_str(&body).expect("json list");
    assert_eq!(list[0]["id"].as_str(), Some(shop_item.id.as_str()));
    assert_eq!(list[0]["track_stock"], serde_json::json!(true));
    let (code, _, body) = route_protected_request("GET", "/api/v1/shop/features", "", b"", &db, &sync_state, started);
    assert_eq!(code, 200);
    let v: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(v, serde_json::json!({"features": {}, "updated_at": ""}));
    let (code, _, _) = route_protected_request("PUT", "/api/v1/shop/features", "", b"{}", &db, &sync_state, started);
    assert_eq!(code, 405);

    // Cafe: a stockless dish and saved features (the local kitchen printer name is never sent).
    db.set_track_stock(&shop_item.id, false).expect("track_stock");
    let mut f = crate::cafe::features::CafeFeatures::preset("fastfood");
    f.kitchen_printer_name = "Oshxona XP".into();
    f.save(&db).expect("save features");
    let (_, _, body) = route_protected_request("GET", "/api/v1/products", "", b"", &db, &sync_state, started);
    let list: serde_json::Value = serde_json::from_str(&body).expect("json list");
    assert_eq!(list[0]["track_stock"], serde_json::json!(false));
    let (_, _, body) = route_protected_request("GET", "/api/v1/shop/features", "", b"", &db, &sync_state, started);
    let v: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(v["features"]["business_type"], serde_json::json!("fastfood"));
    assert_eq!(v["features"]["sell_without_stock"], serde_json::json!(true));
    assert!(v["features"].get("kitchen_printer_name").is_none(), "{v}");
    assert_eq!(v["updated_at"], serde_json::json!(""));
}

#[test]
fn test_wifi_shop_modules_follow_the_profile() {
    let db = Database::open_in_memory().expect("db");
    let sync_state = SyncState::new(0);
    let started = Instant::now();
    let get = || {
        let (code, _, body) = route_protected_request("GET", "/api/v1/shop/modules", "", b"", &db, &sync_state, started);
        assert_eq!(code, 200);
        serde_json::from_str::<serde_json::Value>(&body).expect("json")
    };
    let v = get();
    assert_eq!(v["business_type"], "grocery");
    assert_eq!(v["configured"], false);
    assert_eq!(v["effective"].as_array().map(Vec::len), Some(8), "never configured = the grocery set (clothing modules off): {v}");

    let mut p = crate::modules::BusinessModules { business_type: "clothing".into(), ..Default::default() };
    p.modules.insert("nasiya".into(), false);
    p.save(&db).expect("save modules");
    let v = get();
    assert_eq!(v["business_type"], "clothing");
    assert_eq!(v["configured"], true);
    assert_eq!(v["effective"], serde_json::json!(["exchange", "price_tags", "seasonal_discounts", "variants"]));
    assert_eq!(v["modules"]["nasiya"], false);
}

#[test]
fn test_wifi_phone_product_edit_applies_and_forwards_track_stock() {
    let db = Database::open_in_memory().expect("db");
    let prod = sample_product(&db, 10);
    let ids: Vec<String> = db.fetch_pending_outbox(50).unwrap().into_iter().map(|e| e.id).collect();
    db.mark_outbox_synced(&ids).unwrap();
    let tracks = |db: &Database| db.product_tracks_stock(&prod.id).unwrap();

    let edit = |ev_id: &str, track: Option<bool>| {
        let mut payload = serde_json::to_value(db.get_product_by_id(&prod.id).unwrap()).unwrap();
        payload.as_object_mut().unwrap().remove("stock_qty");
        if let Some(t) = track {
            payload["track_stock"] = serde_json::Value::from(t);
        }
        new_event(ev_id, "product_upsert", payload)
    };

    // A shop edit (no field): stays tracked, the cloud copy has no `track_stock`.
    let mut changed = false;
    assert!(apply_mobile_event(&db, &edit("ph-1", None), &mut changed));
    assert!(tracks(&db));
    let pending = db.fetch_pending_outbox(50).unwrap();
    let copy = pending.iter().find(|e| e.id == "ph-1").expect("cloud copy");
    assert!(copy.payload.get("track_stock").is_none(), "{:?}", copy.payload);

    // The phone marks it as a dish: applied locally and forwarded (stock never travels).
    assert!(apply_mobile_event(&db, &edit("ph-2", Some(false)), &mut changed));
    assert!(!tracks(&db));
    assert_eq!(db.get_product_by_id(&prod.id).unwrap().stock_qty, 10, "stock untouched");
    let pending = db.fetch_pending_outbox(50).unwrap();
    let copy = pending.iter().find(|e| e.id == "ph-2").expect("cloud copy");
    assert_eq!(copy.event_type, "product_upsert");
    assert_eq!(copy.payload["track_stock"], serde_json::json!(false));
    assert_eq!(copy.payload["stock_qty"], serde_json::json!(0));

    // Absent field keeps the dish; an explicit true turns stock tracking back on.
    assert!(apply_mobile_event(&db, &edit("ph-3", None), &mut changed));
    assert!(!tracks(&db));
    assert!(apply_mobile_event(&db, &edit("ph-4", Some(true)), &mut changed));
    assert!(tracks(&db));
}

// ---- cafe phase 3: waiter phone API ----

struct WaiterFixture {
    db: Database,
    table_a: String,
    table_b: String,
    lavash: String,
    cola: String,
    pishloq: String,
    sous: String,
    group: String,
}

fn cafe_item(db: &Database, name: &str, barcode: &str, category: &str, stock: i64, price: i64) -> String {
    db.upsert_product(crate::db::products::UpsertProductInput {
        id: None,
        name: name.into(),
        barcode: barcode.into(),
        pack_barcode: None,
        category: category.into(),
        pack_qty: 1,
        stock_qty: stock,
        min_stock_qty: 0,
        cost_price: price / 2,
        sale_price: price,
        pack_sale_price: None,
        is_marked: false,
    })
    .expect("cafe item")
    .id
}

/// Cafe with two tables, a stockless "Lavash" (modifier group "Qo'shimcha": 0..1 of Pishloq / Sous) and a
/// sold-out tracked "Cola". No kitchen printer name (kitchen rounds are `skipped`).
fn waiter_fixture(waiter_app: bool) -> WaiterFixture {
    use crate::cafe::modifiers::ModifierGroupInput;
    use crate::cafe::open_orders::CafeTableInput;
    let db = Database::open_in_memory().expect("db");
    let lavash = cafe_item(&db, "Lavash katta", "2000000000011", "Taomlar", 0, 32_000);
    db.set_track_stock(&lavash, false).expect("stockless");
    let cola = cafe_item(&db, "Cola 0.5", "2000000000028", "Ichimlik", 0, 9_000);
    let pishloq = cafe_item(&db, "Pishloq", "2000000000035", "Qo'shimcha", 0, 3_000);
    db.set_track_stock(&pishloq, false).expect("stockless");
    let sous = cafe_item(&db, "Sous", "2000000000042", "Qo'shimcha", 0, 1_000);
    db.set_track_stock(&sous, false).expect("stockless");
    let group = db
        .cafe_modifier_group_save(
            &ModifierGroupInput { id: None, name: "Qo'shimcha".into(), min_select: 0, max_select: 1, sort_order: 0 },
            &[pishloq.clone(), sous.clone()],
        )
        .expect("group");
    db.cafe_set_product_modifier_groups(&lavash, std::slice::from_ref(&group)).expect("attach");
    let table_a = db
        .cafe_table_upsert(&CafeTableInput { label: "5".into(), zone: "Zal".into(), seats: 4, ..Default::default() })
        .expect("table")
        .id;
    let table_b = db
        .cafe_table_upsert(&CafeTableInput { label: "6".into(), zone: "Zal".into(), seats: 2, ..Default::default() })
        .expect("table")
        .id;
    let mut f = crate::cafe::features::CafeFeatures::preset("cafe");
    f.tables = true;
    f.waiter_app = waiter_app;
    f.save(&db).expect("features");
    WaiterFixture { db, table_a, table_b, lavash, cola, pishloq, sous, group }
}

fn call_json(db: &Database, method: &str, path: &str, body: &serde_json::Value) -> (u16, serde_json::Value) {
    let raw = if body.is_null() { String::new() } else { body.to_string() };
    let (code, _, resp) = route_protected_request(method, path, "", raw.as_bytes(), db, &SyncState::new(0), Instant::now());
    let v = serde_json::from_str(&resp).unwrap_or(serde_json::Value::Null);
    (code, v)
}

fn order_body(req: &str, table: &str, lines: serde_json::Value, guests: i64, kitchen: bool) -> serde_json::Value {
    serde_json::json!({
        "client_request_id": req, "table_id": table, "waiter": "Ali", "guests": guests, "note": "",
        "lines": lines, "send_to_kitchen": kitchen
    })
}

#[test]
fn test_cafe_waiter_routes_are_404_unless_cafe_tables_and_waiter_app() {
    let none = serde_json::Value::Null;
    // A shop (features never saved).
    let shop = Database::open_in_memory().expect("db");
    assert_eq!(call_json(&shop, "GET", "/api/v1/cafe/menu", &none).0, 404);
    assert_eq!(call_json(&shop, "GET", "/api/v1/cafe/tables", &none).0, 404);

    // Cafe with tables but the waiter module off.
    let fx = waiter_fixture(false);
    assert_eq!(call_json(&fx.db, "GET", "/api/v1/cafe/menu", &none).0, 404);
    assert_eq!(call_json(&fx.db, "GET", "/api/v1/cafe/tables", &none).0, 404);
    let body = order_body("off-1", &fx.table_a, serde_json::json!([{"product_id": fx.lavash, "qty": 1}]), 0, false);
    assert_eq!(call_json(&fx.db, "POST", "/api/v1/cafe/orders", &body).0, 404);
    assert!(fx.db.cafe_open_order_for_table(&fx.table_a).unwrap().is_none(), "nothing written");

    // Waiter module on but tables off.
    let mut f = crate::cafe::features::CafeFeatures::load(&fx.db);
    f.waiter_app = true;
    f.tables = false;
    f.save(&fx.db).unwrap();
    assert_eq!(call_json(&fx.db, "GET", "/api/v1/cafe/tables", &none).0, 404);

    // Enabled: the routes answer, unknown cafe paths stay 404.
    f.tables = true;
    f.save(&fx.db).unwrap();
    assert_eq!(call_json(&fx.db, "GET", "/api/v1/cafe/tables", &none).0, 200);
    assert_eq!(call_json(&fx.db, "GET", "/api/v1/cafe/nope", &none).0, 404);
    assert_eq!(call_json(&fx.db, "DELETE", "/api/v1/cafe/orders", &none).0, 404);
    assert_eq!(call_json(&fx.db, "GET", "/api/v1/cafe/orders/", &none).0, 404);
}

#[test]
fn test_cafe_waiter_menu_json_shape() {
    let fx = waiter_fixture(true);
    let (code, menu) = call_json(&fx.db, "GET", "/api/v1/cafe/menu", &serde_json::Value::Null);
    assert_eq!(code, 200, "{menu}");
    let cats = menu["categories"].as_array().expect("categories");
    let find = |id: &str| {
        cats.iter()
            .flat_map(|c| c["items"].as_array().cloned().unwrap_or_default().into_iter().map(move |i| (c["name"].clone(), i)))
            .find(|(_, i)| i["product_id"].as_str() == Some(id))
    };
    let (cat, lavash) = find(&fx.lavash).expect("lavash in the menu");
    assert_eq!(cat, serde_json::json!("Taomlar"));
    assert_eq!(lavash["name"], serde_json::json!("Lavash katta"));
    assert_eq!(lavash["price"], serde_json::json!(32_000));
    assert_eq!(lavash["available"], serde_json::json!(true), "a stockless dish is always available");
    assert_eq!(lavash["modifier_group_ids"], serde_json::json!([fx.group]));
    let (_, cola) = find(&fx.cola).expect("sold-out items are listed");
    assert_eq!(cola["available"], serde_json::json!(false));
    assert_eq!(cola["modifier_group_ids"], serde_json::json!([]));
    assert!(find(&fx.pishloq).is_none(), "modifier options are hidden from the menu");

    let groups = menu["modifier_groups"].as_array().expect("groups");
    assert_eq!(groups.len(), 1);
    let g = &groups[0];
    assert_eq!(g["id"], serde_json::json!(fx.group));
    assert_eq!(g["name"], serde_json::json!("Qo'shimcha"));
    assert_eq!((g["min_select"].as_i64(), g["max_select"].as_i64()), (Some(0), Some(1)));
    let opts = g["options"].as_array().expect("options");
    assert_eq!(opts.len(), 2);
    let cheese = opts.iter().find(|o| o["product_id"].as_str() == Some(fx.pishloq.as_str())).expect("pishloq");
    assert_eq!(cheese["name"], serde_json::json!("Pishloq"));
    assert_eq!(cheese["price"], serde_json::json!(3_000));
}

#[test]
fn test_cafe_waiter_tables_post_creates_appends_and_is_idempotent() {
    let fx = waiter_fixture(true);
    let none = serde_json::Value::Null;

    // Free tables.
    let (code, tables) = call_json(&fx.db, "GET", "/api/v1/cafe/tables", &none);
    assert_eq!(code, 200);
    let list = tables["tables"].as_array().expect("tables");
    assert_eq!(list.len(), 2);
    let a = list.iter().find(|t| t["id"].as_str() == Some(fx.table_a.as_str())).expect("table a");
    assert_eq!((a["label"].as_str(), a["zone"].as_str(), a["seats"].as_i64()), (Some("5"), Some("Zal"), Some(4)));
    assert!(a["open_order_id"].is_null());
    assert_eq!(a["total"], serde_json::json!(0));

    // First POST opens the order on the free table.
    let v0 = crate::cafe::waiter::version();
    let lines = serde_json::json!([{"product_id": fx.lavash, "qty": 2, "note": "piyozsiz", "modifier_product_ids": [fx.pishloq]}]);
    let (code, order) = call_json(&fx.db, "POST", "/api/v1/cafe/orders", &order_body("req-1", &fx.table_a, lines.clone(), 2, false));
    assert_eq!(code, 200, "{order}");
    assert!(crate::cafe::waiter::version() > v0, "the kassa UI is told to refresh");
    let order_id = order["id"].as_str().expect("order id").to_string();
    assert_eq!(order["kitchen"], serde_json::json!("skipped"));
    assert_eq!(order["table_id"], serde_json::json!(fx.table_a));
    assert_eq!(order["table_label"], serde_json::json!("5"));
    assert_eq!(order["waiter"], serde_json::json!("Ali"));
    assert_eq!(order["guests"], serde_json::json!(2));
    assert!(order["opened_at"].as_str().unwrap_or("").ends_with("+05:00"), "{order}");
    assert_eq!(order["total"], serde_json::json!(2 * 32_000 + 2 * 3_000));
    let ls = order["lines"].as_array().expect("lines");
    assert_eq!(ls.len(), 2);
    assert_eq!(ls[0]["product_id"], serde_json::json!(fx.lavash));
    assert_eq!(ls[0]["name"], serde_json::json!("Lavash katta"));
    assert_eq!((ls[0]["qty"].as_i64(), ls[0]["price"].as_i64()), (Some(2), Some(32_000)));
    assert_eq!(ls[0]["note"], serde_json::json!("piyozsiz"));
    assert_eq!(ls[0]["is_modifier"], serde_json::json!(false));
    assert_eq!(ls[0]["kitchen_sent_qty"], serde_json::json!(0));
    assert_eq!(ls[1]["product_id"], serde_json::json!(fx.pishloq));
    assert_eq!(ls[1]["qty"], serde_json::json!(2), "a modifier line has the dish quantity");
    assert_eq!(ls[1]["is_modifier"], serde_json::json!(true));

    // The kassa sees the very same open order on the table.
    let kassa = fx.db.cafe_open_order_for_table(&fx.table_a).unwrap().expect("open order on the table");
    assert_eq!(kassa.id, order_id);
    assert_eq!(kassa.lines.len(), 2);

    // Tables: busy with total and waiter; the other table is still free.
    let (_, tables) = call_json(&fx.db, "GET", "/api/v1/cafe/tables", &none);
    let list = tables["tables"].as_array().expect("tables");
    let a = list.iter().find(|t| t["id"].as_str() == Some(fx.table_a.as_str())).expect("table a");
    assert_eq!(a["open_order_id"], serde_json::json!(order_id));
    assert_eq!(a["total"], serde_json::json!(70_000));
    assert_eq!(a["waiter"], serde_json::json!("Ali"));
    assert!(a["opened_at"].as_str().unwrap_or("").ends_with("+05:00"));
    let b = list.iter().find(|t| t["id"].as_str() == Some(fx.table_b.as_str())).expect("table b");
    assert!(b["open_order_id"].is_null());

    // A retried POST (same client_request_id) adds nothing and answers with the current order.
    let (code, again) = call_json(&fx.db, "POST", "/api/v1/cafe/orders", &order_body("req-1", &fx.table_a, lines, 2, false));
    assert_eq!(code, 200);
    assert_eq!(again["id"], serde_json::json!(order_id));
    assert_eq!(again["lines"].as_array().map(Vec::len), Some(2));
    assert_eq!(again["kitchen"], serde_json::json!("skipped"));

    // A new request appends to the same order; guests 0 keeps the stored count.
    let more = serde_json::json!([{"product_id": fx.lavash, "qty": 1}]);
    let (code, appended) = call_json(&fx.db, "POST", "/api/v1/cafe/orders", &order_body("req-2", &fx.table_a, more, 0, false));
    assert_eq!(code, 200, "{appended}");
    assert_eq!(appended["id"], serde_json::json!(order_id));
    assert_eq!(appended["lines"].as_array().map(Vec::len), Some(3));
    assert_eq!(appended["guests"], serde_json::json!(2));
    assert_eq!(appended["total"], serde_json::json!(70_000 + 32_000));
    let more = serde_json::json!([{"product_id": fx.lavash, "qty": 1, "modifier_product_ids": [fx.sous]}]);
    let (_, appended) = call_json(&fx.db, "POST", "/api/v1/cafe/orders", &order_body("req-3", &fx.table_a, more, 4, false));
    assert_eq!(appended["guests"], serde_json::json!(4), "guests > 0 overwrites");
    assert_eq!(appended["lines"].as_array().map(Vec::len), Some(5));

    // GET the order; once it is closed it is gone for the waiter and the table is free again.
    let path = format!("/api/v1/cafe/orders/{order_id}");
    let (code, got) = call_json(&fx.db, "GET", &path, &none);
    assert_eq!(code, 200);
    assert_eq!(got["lines"].as_array().map(Vec::len), Some(5));
    assert!(got.get("kitchen").is_none(), "kitchen is only in the POST answer");
    fx.db.cafe_open_order_cancel(&order_id, "test").unwrap();
    assert_eq!(call_json(&fx.db, "GET", &path, &none).0, 404);
    assert_eq!(call_json(&fx.db, "GET", "/api/v1/cafe/orders/unknown-id", &none).0, 404);
    let (_, tables) = call_json(&fx.db, "GET", "/api/v1/cafe/tables", &none);
    let a = tables["tables"]
        .as_array()
        .and_then(|l| l.iter().find(|t| t["id"].as_str() == Some(fx.table_a.as_str())).cloned())
        .expect("table a");
    assert!(a["open_order_id"].is_null());
}

#[test]
fn test_cafe_waiter_post_validation_is_422_and_never_cached() {
    let fx = waiter_fixture(true);
    let post = |req: &str, table: &str, lines: serde_json::Value| {
        call_json(&fx.db, "POST", "/api/v1/cafe/orders", &order_body(req, table, lines, 1, false))
    };
    let expect_422 = |res: (u16, serde_json::Value), needle: &str| {
        assert_eq!(res.0, 422, "{}", res.1);
        assert_eq!(res.1["error"], serde_json::json!("validation"));
        let msg = res.1["message"].as_str().unwrap_or("").to_string();
        assert!(msg.contains(needle), "{msg}");
    };

    // Two options in a group of at most 1.
    expect_422(
        post("bad-1", &fx.table_a, serde_json::json!([{"product_id": fx.lavash, "qty": 1, "modifier_product_ids": [fx.pishloq, fx.sous]}])),
        "ko'pi bilan 1",
    );
    // An option that is not in the dish's groups.
    expect_422(
        post("bad-1", &fx.table_a, serde_json::json!([{"product_id": fx.lavash, "qty": 1, "modifier_product_ids": [fx.cola]}])),
        "tegishli emas",
    );
    expect_422(post("bad-1", &fx.table_a, serde_json::json!([{"product_id": fx.lavash, "qty": 0}])), "miqdor");
    expect_422(post("bad-1", &fx.table_a, serde_json::json!([{"product_id": "no-such", "qty": 1}])), "topilmadi");
    expect_422(post("bad-1", &fx.table_a, serde_json::json!([])), "taom yo'q");
    let (code, _) = post("bad-1", "no-such-table", serde_json::json!([{"product_id": fx.lavash, "qty": 1}]));
    assert_eq!(code, 404, "unknown table");
    let (code, _) = call_json(&fx.db, "POST", "/api/v1/cafe/orders", &serde_json::json!({"table_id": fx.table_a, "lines": []}));
    assert_eq!(code, 422, "client_request_id is required");

    // Nothing was written or remembered: the same request id now succeeds.
    assert!(fx.db.cafe_open_order_for_table(&fx.table_a).unwrap().is_none());
    assert!(fx.db.cafe_waiter_request("bad-1").unwrap().is_none());
    let (code, ok) = post("bad-1", &fx.table_a, serde_json::json!([{"product_id": fx.lavash, "qty": 1, "modifier_product_ids": [fx.sous]}]));
    assert_eq!(code, 200, "{ok}");
    assert_eq!(ok["lines"].as_array().map(Vec::len), Some(2));
}

#[test]
fn test_cafe_waiter_modifier_rules_match_the_phone_app() {
    use crate::cafe::modifiers::{ModifierGroup, ModifierGroupWithOptions, ModifierOption};
    let opt = |id: &str| ModifierOption {
        product_id: id.into(),
        name: id.into(),
        price: 0,
        sort_order: 0,
        track_stock: false,
        stock_qty: 0,
        stopped: false,
    };
    let group = |min: i64, max: i64| ModifierGroupWithOptions {
        group: ModifierGroup {
            id: "g".into(),
            name: "Hajmi".into(),
            min_select: min,
            max_select: max,
            sort_order: 0,
            is_active: true,
            option_count: 2,
        },
        options: vec![opt("a"), opt("b")],
    };
    let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    // max <= 0 = no limit (capped at the option count); min above that is lowered to it.
    let g = [group(3, 0)];
    assert!(validate_waiter_modifiers("Lavash", &g, &ids(&["a"])).unwrap_err().contains("kamida 2"));
    assert!(validate_waiter_modifiers("Lavash", &g, &ids(&["a", "b"])).is_ok());
    // A required single choice.
    let g = [group(1, 1)];
    assert!(validate_waiter_modifiers("Lavash", &g, &ids(&[])).unwrap_err().contains("bittasini tanlang"));
    assert!(validate_waiter_modifiers("Lavash", &g, &ids(&["b"])).is_ok());
    assert!(validate_waiter_modifiers("Lavash", &g, &ids(&["a", "b"])).unwrap_err().contains("ko'pi bilan 1"));
    assert!(validate_waiter_modifiers("Lavash", &g, &ids(&["b", "b"])).unwrap_err().contains("ikki marta"));
    // A dish without groups accepts no options.
    assert!(validate_waiter_modifiers("Lavash", &[], &ids(&[])).is_ok());
    assert!(validate_waiter_modifiers("Lavash", &[], &ids(&["a"])).is_err());
}

#[test]
fn test_cafe_waiter_send_to_kitchen_marks_sent_only_when_printed() {
    let fx = waiter_fixture(true);
    let lines = serde_json::json!([{"product_id": fx.lavash, "qty": 1, "modifier_product_ids": [fx.pishloq]}]);

    // No kitchen printer configured: skipped, the lines stay unsent (the kassa can still send them).
    let (code, order) = call_json(&fx.db, "POST", "/api/v1/cafe/orders", &order_body("k-1", &fx.table_a, lines.clone(), 2, true));
    assert_eq!(code, 200, "{order}");
    assert_eq!(order["kitchen"], serde_json::json!("skipped"));
    let order_id = order["id"].as_str().unwrap_or("").to_string();
    let stored = fx.db.cafe_open_order(&order_id).unwrap().expect("order");
    assert!(stored.lines.iter().all(|l| l.kitchen_sent_qty == 0), "{:?}", stored.lines);

    // A printer name that does not exist (or the non-Windows mock): failed, still nothing marked sent.
    let mut f = crate::cafe::features::CafeFeatures::load(&fx.db);
    f.kitchen_printer = true;
    f.kitchen_printer_name = "Bari Biz test - yo'q printer".into();
    f.save(&fx.db).unwrap();
    let more = serde_json::json!([{"product_id": fx.lavash, "qty": 1}]);
    let (code, order) = call_json(&fx.db, "POST", "/api/v1/cafe/orders", &order_body("k-2", &fx.table_a, more.clone(), 0, true));
    assert_eq!(code, 200, "{order}");
    assert_eq!(order["kitchen"], serde_json::json!("failed"));
    assert!(order["lines"].as_array().map_or(false, |ls| ls.iter().all(|l| l["kitchen_sent_qty"] == serde_json::json!(0))), "{order}");
    let stored = fx.db.cafe_open_order(&order_id).unwrap().expect("order");
    assert_eq!(stored.lines.len(), 3);
    assert!(stored.lines.iter().all(|l| l.kitchen_sent_qty == 0));

    // The retry answers with the originally recorded result and prints / adds nothing.
    let (code, again) = call_json(&fx.db, "POST", "/api/v1/cafe/orders", &order_body("k-2", &fx.table_a, more, 0, true));
    assert_eq!(code, 200);
    assert_eq!(again["kitchen"], serde_json::json!("failed"));
    assert_eq!(again["lines"].as_array().map(Vec::len), Some(3));
}

#[test]
fn test_cafe_waiter_stop_list_menu_and_order_rejection() {
    let fx = waiter_fixture(true);
    let none = serde_json::Value::Null;
    let find = |menu: &serde_json::Value, id: &str| -> serde_json::Value {
        menu["categories"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|c| c["items"].as_array().cloned().unwrap_or_default())
            .find(|i| i["product_id"] == serde_json::json!(id))
            .unwrap_or(serde_json::Value::Null)
    };
    let post = |req: &str, lines: serde_json::Value| {
        call_json(&fx.db, "POST", "/api/v1/cafe/orders", &order_body(req, &fx.table_a, lines, 1, false))
    };

    // Module off: a stored stop changes nothing (no extra fields, the order goes through).
    fx.db.cafe_stop_set(&fx.lavash, true, "Ali").expect("stop");
    let (_, menu) = call_json(&fx.db, "GET", "/api/v1/cafe/menu", &none);
    let item = find(&menu, &fx.lavash);
    assert_eq!(item["available"], serde_json::json!(true), "{item}");
    assert!(item.get("stop_reason").is_none(), "{item}");

    let mut f = crate::cafe::features::CafeFeatures::load(&fx.db);
    f.stop_list = true;
    f.save(&fx.db).expect("features");

    let (_, menu) = call_json(&fx.db, "GET", "/api/v1/cafe/menu", &none);
    let item = find(&menu, &fx.lavash);
    assert_eq!(item["available"], serde_json::json!(false), "{item}");
    assert_eq!(item["stop_reason"], serde_json::json!("manual"));
    assert_eq!(item["stop_label"], serde_json::json!("TUGADI"));

    let (code, resp) = post("stop-1", serde_json::json!([{"product_id": fx.lavash, "qty": 1}]));
    assert_eq!(code, 422, "{resp}");
    assert!(resp["message"].as_str().unwrap_or("").contains("tugadi"), "{resp}");
    assert!(fx.db.cafe_waiter_request("stop-1").unwrap().is_none(), "a refused order is not remembered");

    // A stopped option is refused too, and shown unavailable in its group.
    fx.db.cafe_stop_set(&fx.lavash, false, "Ali").expect("resume");
    fx.db.cafe_stop_set(&fx.sous, true, "Ali").expect("stop option");
    let (_, menu) = call_json(&fx.db, "GET", "/api/v1/cafe/menu", &none);
    let sous = menu["modifier_groups"][0]["options"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|o| o["product_id"] == serde_json::json!(fx.sous))
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    assert_eq!(sous["available"], serde_json::json!(false), "{sous}");
    let (code, resp) = post("stop-2", serde_json::json!([{"product_id": fx.lavash, "qty": 1, "modifier_product_ids": [fx.sous]}]));
    assert_eq!(code, 422, "{resp}");
    assert!(resp["message"].as_str().unwrap_or("").contains("qo'shimchasi"), "{resp}");

    // Resumed dish without the stopped option: accepted (same request id is still free).
    let (code, ok) = post("stop-1", serde_json::json!([{"product_id": fx.lavash, "qty": 1}]));
    assert_eq!(code, 200, "{ok}");
}

/// Waiter fixture + combos: "Kombo 1" (45 000) = Lavash (stockless) + Ichimlik: Cola 1L (default) | Fanta (+3 000)
/// | Sprite (+1 000, sold out). Returns (fixture, kombo, cola1l, fanta, sprite).
fn waiter_combo_fixture() -> (WaiterFixture, String, String, String, String) {
    use crate::cafe::combos::{ComboSlotInput, ComboSwapInput};
    let fx = waiter_fixture(true);
    let cola1 = cafe_item(&fx.db, "Cola 1L", "2000000000053", "Ichimlik", 10, 12_000);
    let fanta = cafe_item(&fx.db, "Fanta", "2000000000060", "Ichimlik", 10, 12_000);
    let sprite = cafe_item(&fx.db, "Sprite", "2000000000077", "Ichimlik", 0, 12_000);
    let kombo = cafe_item(&fx.db, "Kombo 1", "2000000000084", "Kombo", 0, 45_000);
    let mut f = crate::cafe::features::CafeFeatures::load(&fx.db);
    f.combos = true;
    f.sell_without_stock = true;
    f.save(&fx.db).expect("features");
    fx.db
        .cafe_combo_save(
            &kombo,
            &[
                ComboSlotInput { name: String::new(), qty: 1, default_product_id: fx.lavash.clone(), swaps: vec![] },
                ComboSlotInput {
                    name: "Ichimlik".into(),
                    qty: 1,
                    default_product_id: cola1.clone(),
                    swaps: vec![
                        ComboSwapInput { product_id: fanta.clone(), surcharge: 3_000 },
                        ComboSwapInput { product_id: sprite.clone(), surcharge: 1_000 },
                    ],
                },
            ],
        )
        .expect("combo");
    (fx, kombo, cola1, fanta, sprite)
}

#[test]
fn test_cafe_waiter_combo_with_a_stopped_default_part_is_refused_with_or_without_picks() {
    let (fx, kombo, cola1, fanta, _sprite) = waiter_combo_fixture();
    let def = fx.db.cafe_combo(&kombo).unwrap().expect("def");
    let s1 = def.slots[1].slot_no;
    let mut f = crate::cafe::features::CafeFeatures::load(&fx.db);
    f.stop_list = true;
    f.save(&fx.db).expect("features");
    fx.db.cafe_stop_set(&cola1, true, "Ali").expect("stop");
    let post = |req: &str, line: serde_json::Value| {
        call_json(&fx.db, "POST", "/api/v1/cafe/orders", &order_body(req, &fx.table_a, serde_json::json!([line]), 0, false))
    };

    // Old phone (no picks): the stopped default drink would be sold -> 422, with an Uzbek hint.
    let (code, resp) = post("st-1", serde_json::json!({"product_id": kombo, "qty": 1}));
    assert_eq!(code, 422, "{resp}");
    let msg = resp["message"].as_str().unwrap_or("").to_string();
    assert!(msg.contains("Cola 1L") && msg.contains("tarkibi") && msg.contains("ilovani yangilang"), "{msg}");
    // New phone picking the stopped default explicitly: same refusal.
    let (code, _) = post("st-2", serde_json::json!({"product_id": kombo, "qty": 1, "combo_picks": [{"slot_no": s1, "product_id": cola1}]}));
    assert_eq!(code, 422);
    // Picks for another slot only: the drink slot still resolves to the stopped default -> refused too.
    let (code, _) = post("st-3", serde_json::json!({"product_id": kombo, "qty": 1, "combo_picks": [{"slot_no": def.slots[0].slot_no, "product_id": fx.lavash}]}));
    assert_eq!(code, 422);
    // Swapped to Fanta: accepted.
    let (code, resp) = post("st-4", serde_json::json!({"product_id": kombo, "qty": 1, "combo_picks": [{"slot_no": s1, "product_id": fanta}]}));
    assert_eq!(code, 200, "{resp}");
    // Stop lifted: the old phone's combo goes through again.
    fx.db.cafe_stop_set(&cola1, false, "Ali").expect("resume");
    let (code, resp) = post("st-1", serde_json::json!({"product_id": kombo, "qty": 1}));
    assert_eq!(code, 200, "{resp}");
}

#[test]
fn test_cafe_waiter_all_default_combo_picks_are_stored_like_no_picks() {
    let (fx, kombo, cola1, _fanta, _sprite) = waiter_combo_fixture();
    let def = fx.db.cafe_combo(&kombo).unwrap().expect("def");
    let (s0, s1) = (def.slots[0].slot_no, def.slots[1].slot_no);
    let picks = serde_json::json!([{"slot_no": s0, "product_id": fx.lavash}, {"slot_no": s1, "product_id": cola1}]);
    let body = order_body("d-1", &fx.table_a, serde_json::json!([{"product_id": kombo, "qty": 1, "combo_picks": picks}]), 0, false);
    let (code, order) = call_json(&fx.db, "POST", "/api/v1/cafe/orders", &body);
    assert_eq!(code, 200, "{order}");
    assert_eq!(order["total"], serde_json::json!(45_000));
    let stored = fx.db.cafe_open_order_for_table(&fx.table_a).unwrap().expect("order");
    assert!(stored.lines[0].combo_picks.is_empty(), "same key as a till default combo / an old phone: one table line");
}

#[test]
fn test_cafe_waiter_combo_picks_are_validated_priced_and_optional() {
    let (fx, kombo, cola1, fanta, sprite) = waiter_combo_fixture();
    let none = serde_json::Value::Null;
    let def = fx.db.cafe_combo(&kombo).unwrap().expect("def");
    let s1 = def.slots[1].slot_no;

    // Menu: swappable slots for new phones (old phones only read combo_items).
    let (_, menu) = call_json(&fx.db, "GET", "/api/v1/cafe/menu", &none);
    let item = menu["categories"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|c| c["items"].as_array().cloned().unwrap_or_default())
        .find(|i| i["product_id"].as_str() == Some(kombo.as_str()))
        .expect("kombo in the menu");
    let slots = item["combo_slots"].as_array().expect("combo_slots");
    assert_eq!(slots.len(), 2);
    let drinks = slots[1]["choices"].as_array().unwrap();
    assert_eq!(drinks.len(), 3);
    assert_eq!(drinks[0]["is_default"], serde_json::json!(true));
    assert_eq!(drinks[1]["surcharge"], serde_json::json!(3_000));
    assert_eq!(drinks[2]["available"], serde_json::json!(false), "sold-out swap");

    // Old phone: no picks -> default components, combo price.
    let body = order_body("c-1", &fx.table_a, serde_json::json!([{"product_id": kombo, "qty": 1}]), 0, false);
    let (code, order) = call_json(&fx.db, "POST", "/api/v1/cafe/orders", &body);
    assert_eq!(code, 200, "{order}");
    assert_eq!(order["total"], serde_json::json!(45_000));
    assert!(order["lines"][0].get("combo_picks").is_none(), "plain shape for lines without picks");

    // New phone: Fanta picked -> stored canonically (only the swap, with its add-time surcharge), priced with it.
    let picks = serde_json::json!([{"slot_no": s1, "product_id": fanta}]);
    let body = order_body("c-2", &fx.table_a, serde_json::json!([{"product_id": kombo, "qty": 2, "combo_picks": picks}]), 0, false);
    let (code, order) = call_json(&fx.db, "POST", "/api/v1/cafe/orders", &body);
    assert_eq!(code, 200, "{order}");
    assert_eq!(order["total"], serde_json::json!(45_000 + 2 * 48_000));
    let stored = fx.db.cafe_open_order_for_table(&fx.table_a).unwrap().expect("order");
    assert!(stored.lines[0].combo_picks.is_empty());
    assert_eq!(
        stored.lines[1].combo_picks,
        vec![crate::cafe::combos::ComboSlotPick { slot_no: s1, product_id: fanta.clone(), surcharge: Some(3_000) }]
    );
    assert_eq!(order["lines"][1]["combo_items"], serde_json::json!(["Lavash katta", "Fanta"]));
    // The kitchen round shows the picked drink.
    let round = fx.db.cafe_open_order_kitchen_round(&stored).unwrap();
    assert_eq!(round.lines[1].components.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Lavash katta", "Fanta"]);
    assert_eq!(round.lines[0].components.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Lavash katta", "Cola 1L"]);

    // Refused (422, nothing written): sold-out swap, a product of another slot, an unknown slot, picks on a
    // non-combo dish.
    for (i, (pid, lines)) in [
        (kombo.clone(), serde_json::json!([{"slot_no": s1, "product_id": sprite}])),
        (kombo.clone(), serde_json::json!([{"slot_no": s1, "product_id": fx.lavash}])),
        (kombo.clone(), serde_json::json!([{"slot_no": 99, "product_id": cola1}])),
        (cola1.clone(), serde_json::json!([{"slot_no": s1, "product_id": fanta}])),
    ]
    .into_iter()
    .enumerate()
    {
        let body = order_body(&format!("bad-{i}"), &fx.table_a, serde_json::json!([{"product_id": pid, "qty": 1, "combo_picks": lines}]), 0, false);
        let (code, resp) = call_json(&fx.db, "POST", "/api/v1/cafe/orders", &body);
        assert_eq!(code, 422, "{i}: {resp}");
    }
    assert_eq!(fx.db.cafe_open_order_for_table(&fx.table_a).unwrap().expect("order").lines.len(), 2);
}

#[test]
fn test_cafe_waiter_guest_calls_list_and_dismiss() {
    use crate::cafe::qr_call::{self, CallsResponse, QrCall};
    let none = serde_json::Value::Null;
    let fx = waiter_fixture(true);
    // qr_call off: the list answers but is empty and disabled; dismiss is 404
    let (code, v) = call_json(&fx.db, "GET", "/api/v1/cafe/calls", &none);
    assert_eq!(code, 200);
    assert_eq!(v["enabled"], false);
    assert_eq!(v["calls"].as_array().map(Vec::len), Some(0));

    let qr = fx.db.cafe_qr_menu_rotate("Kafe").expect("token");
    let mut f = crate::cafe::features::CafeFeatures::load(&fx.db);
    f.qr_menu = true;
    f.qr_call = true;
    f.save(&fx.db).expect("features");
    // ids unique to this test: the board is process-wide
    let id = "lh-test-call-1";
    let now = chrono::Utc::now();
    qr_call::board().apply_fetch(
        &CallsResponse {
            calls: vec![QrCall {
                id: id.into(),
                table_ref: qr_call::table_ref(&qr.token, &fx.table_a),
                table_label: "5".into(),
                kind: "bill".into(),
                created_at: now.to_rfc3339(),
            }],
            server_time: now.to_rfc3339(),
        },
        now.timestamp(),
    );
    let (code, v) = call_json(&fx.db, "GET", "/api/v1/cafe/calls", &none);
    assert_eq!(code, 200);
    assert_eq!(v["enabled"], true);
    let mine: Vec<&serde_json::Value> = v["calls"].as_array().expect("calls").iter().filter(|c| c["id"] == id).collect();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0]["table_id"], fx.table_a.as_str());
    assert_eq!(mine[0]["text"], "Stol 5: hisob so'ralmoqda");
    assert!(mine[0].get("table_ref").is_none());

    assert_eq!(call_json(&fx.db, "GET", &format!("/api/v1/cafe/calls/{id}/dismiss"), &none).0, 404);
    assert_eq!(call_json(&fx.db, "POST", &format!("/api/v1/cafe/calls/{id}/dismiss"), &none).0, 200);
    assert_eq!(call_json(&fx.db, "POST", &format!("/api/v1/cafe/calls/{id}/dismiss"), &none).0, 404, "already handled");
    let (_, v) = call_json(&fx.db, "GET", "/api/v1/cafe/calls", &none);
    assert!(v["calls"].as_array().expect("calls").iter().all(|c| c["id"] != id));
    assert!(qr_call::board().take_acks().contains(&id.to_string()), "ack queued for the server");
    assert_eq!(call_json(&fx.db, "POST", "/api/v1/cafe/calls/x/y/dismiss", &none).0, 404);
}
