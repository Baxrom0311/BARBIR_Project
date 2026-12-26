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
