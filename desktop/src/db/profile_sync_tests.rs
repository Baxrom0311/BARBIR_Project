use super::*;
use crate::db::products::UpsertProductInput;
use crate::db::remote::RemoteEvent;
use crate::db::{Database, OutboxEvent};
use serde_json::json;

fn ev(id: &str, kind: &str, payload: Value) -> RemoteEvent {
    RemoteEvent {
        seq: 0,
        event_id: id.into(),
        device_id: "web:acc-1".into(),
        event_type: kind.into(),
        entity_id: String::new(),
        payload,
        created_at: now_iso(),
    }
}

fn outbox(db: &Database, kind: &str) -> Vec<OutboxEvent> {
    db.fetch_pending_outbox(1_000).expect("outbox").into_iter().filter(|e| e.event_type == kind).collect()
}

fn product(db: &Database, name: &str, barcode: &str) -> String {
    db.upsert_product(UpsertProductInput {
        id: None,
        name: name.into(),
        barcode: barcode.into(),
        pack_barcode: None,
        category: "T".into(),
        pack_qty: 1,
        stock_qty: 0,
        min_stock_qty: 1,
        cost_price: 1_000,
        sale_price: 2_000,
        pack_sale_price: None,
        is_marked: false,
    })
    .expect("product")
    .id
}

fn customer_row(db: &Database, id: &str) -> (String, String, String, i64) {
    db.with_conn(|c| {
        Ok(c.query_row("SELECT full_name, phone, notes, debt_uzs FROM customers WHERE id = ?1", params![id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?)
    })
    .expect("customer")
}

fn supplier_row(db: &Database, id: &str) -> (String, String, String, String, i64) {
    db.with_conn(|c| {
        Ok(c.query_row("SELECT name, phone, notes, deadline_at, debt_uzs FROM suppliers WHERE id = ?1", params![id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?)
    })
    .expect("supplier")
}

#[test]
fn stamps_newest_wins_and_local_edits_are_always_newer() {
    assert!(stamp_wins("2026-12-02T00:00:00Z", "2026-12-01T00:00:00Z"));
    assert!(!stamp_wins("2026-12-01T00:00:00Z", "2026-12-01T00:00:00Z"));
    assert!(!stamp_wins("2026-12-01T00:00:00Z", "2026-12-01T05:00:00+05:00"), "same instant, other zone");
    assert!(stamp_wins("2026-12-01T00:00:00Z", ""));
    assert!(!stamp_wins("", ""), "an unstamped seed never wins");
    // a remote clock far ahead never makes the next local edit lose
    let future = "2099-01-01T00:00:00+00:00";
    let next = local_stamp(future);
    assert!(stamp_wins(&next, future));
    assert!(stamp_wins(&local_stamp(""), "2026-01-01T00:00:00Z"));
}

#[test]
fn creating_a_customer_or_supplier_queues_its_profile_in_the_same_transaction() {
    let db = Database::open_in_memory().unwrap();
    let c = db.create_customer("Ali Valiyev", "+998901234567", 0, "Doimiy", "Kassir").unwrap();
    let evs = outbox(&db, "customer_upsert");
    assert_eq!(evs.len(), 1, "a customer without a ledger line still reaches the cloud");
    let p = &evs[0].payload;
    assert_eq!(p["id"], json!(c.id));
    assert_eq!(p["full_name"], json!("Ali Valiyev"));
    assert_eq!(p["notes"], json!("Doimiy"));
    assert!(p.get("debt_uzs").is_none() && p.get("balance_uzs").is_none(), "never the debt");
    assert!(!p["updated_at"].as_str().unwrap_or("").is_empty());

    let s = db.create_supplier_with_deadline("Coca-Cola", "+998711234567", "Har dushanba", 0, "15.01.2027").unwrap();
    let sup = outbox(&db, "supplier_upsert");
    assert_eq!(sup.len(), 1);
    assert_eq!(sup[0].payload["deadline_at"], json!("2027-01-15"));
    // a deadline change sends only the deadline
    db.update_supplier_deadline(&s.id, "").unwrap();
    let sup = outbox(&db, "supplier_upsert");
    assert_eq!(sup.len(), 2);
    let last = &sup[1].payload;
    assert_eq!(last["deadline_at"], json!(""));
    assert!(last.get("name").is_none() && last.get("phone").is_none(), "only the changed field travels: {last}");
    // the same deadline again is no change
    db.update_supplier_deadline(&s.id, "").unwrap();
    assert_eq!(outbox(&db, "supplier_upsert").len(), 2);
    // clearing the debt clears a stale deadline: that change travels too
    db.update_supplier_deadline(&s.id, "2027-02-01").unwrap();
    db.record_supplier_transaction(&s.id, "advance", 1_000, None, "", "Egasi").unwrap();
    let sup = outbox(&db, "supplier_upsert");
    assert_eq!(sup.last().unwrap().payload["deadline_at"], json!(""));
    // a supplier created on the fly by Kirim
    let auto = db.ensure_supplier_by_name("Yangi Ltd").unwrap().unwrap();
    assert!(outbox(&db, "supplier_upsert").iter().any(|e| e.entity_id == auto));
}

#[test]
fn remote_profile_edits_newest_wins_absent_fields_kept_debt_untouched() {
    let db = Database::open_in_memory().unwrap();
    let c = db.create_customer("Ali", "+998901234567", 5_000, "Doimiy", "Kassir").unwrap();
    let pending = db.fetch_pending_outbox(1_000).unwrap().len();

    // a partial web edit: only notes; name and phone stay
    db.apply_remote_event(&ev("w1", "customer_upsert", json!({"id": c.id, "notes": "VIP", "updated_at": "2099-01-01T00:00:00Z"})), "me")
        .unwrap();
    assert_eq!(customer_row(&db, &c.id), ("Ali".into(), "+998 90 123 45 67".into(), "VIP".into(), 5_000));
    // an older edit loses entirely
    db.apply_remote_event(&ev("w0", "customer_upsert", json!({"id": c.id, "full_name": "Eski", "updated_at": "2026-01-01T00:00:00Z"})), "me")
        .unwrap();
    assert_eq!(customer_row(&db, &c.id).0, "Ali");
    // an empty name never blanks the customer; a debt in the payload is ignored
    db.apply_remote_event(
        &ev("w2", "customer_upsert", json!({"id": c.id, "full_name": "", "debt_uzs": 1, "updated_at": "2099-01-02T00:00:00Z"})),
        "me",
    )
    .unwrap();
    assert_eq!(customer_row(&db, &c.id), ("Ali".into(), "+998 90 123 45 67".into(), "VIP".into(), 5_000));
    // applying never queues anything (no echo)
    assert_eq!(db.fetch_pending_outbox(1_000).unwrap().len(), pending);

    // an unknown customer is created with zero debt
    db.apply_remote_event(&ev("w3", "customer_upsert", json!({"id": "c-web", "full_name": "Vali", "phone": "+998 91 000 00 01", "updated_at": "2099-01-01T00:00:00Z"})), "me")
        .unwrap();
    assert_eq!(customer_row(&db, "c-web"), ("Vali".into(), "+998 91 000 00 01".into(), String::new(), 0));
    // a phone that another customer has stays where it is (warning), the rest applies
    let out = db
        .apply_remote_event(&ev("w4", "customer_upsert", json!({"id": "c-web", "phone": "+998 90 123 45 67", "notes": "x", "updated_at": "2099-01-03T00:00:00Z"})), "me")
        .unwrap();
    assert!(matches!(out, RemoteOutcome::Applied { ref warnings, .. } if !warnings.is_empty()));
    assert_eq!(customer_row(&db, "c-web").1, "+998 91 000 00 01");
    assert_eq!(customer_row(&db, "c-web").2, "x");

    // supplier: the deadline can be cleared; a malformed one is refused
    db.apply_remote_event(&ev("s1", "supplier_upsert", json!({"id": "s-web", "name": "Pepsi", "deadline_at": "2027-01-15", "updated_at": "2099-01-01T00:00:00Z"})), "me")
        .unwrap();
    db.apply_remote_event(&ev("s2", "supplier_upsert", json!({"id": "s-web", "deadline_at": "", "updated_at": "2099-01-02T00:00:00Z"})), "me")
        .unwrap();
    assert_eq!(supplier_row(&db, "s-web"), ("Pepsi".into(), String::new(), String::new(), String::new(), 0));
    let bad = db
        .apply_remote_event(&ev("s3", "supplier_upsert", json!({"id": "s-web", "deadline_at": "15.01.2027", "updated_at": "2099-01-03T00:00:00Z"})), "me")
        .unwrap();
    assert!(matches!(bad, RemoteOutcome::Malformed(_)));
    assert!(matches!(db.apply_remote_event(&ev("s4", "supplier_upsert", json!({"name": "x"})), "me").unwrap(), RemoteOutcome::Malformed(_)));
}

#[test]
fn an_unstamped_seed_only_fills_gaps() {
    let db = Database::open_in_memory().unwrap();
    let c = db.create_customer("Ali", "", 0, "", "Kassir").unwrap();
    db.apply_remote_event(&ev("seed1", "customer_upsert", json!({"id": c.id, "full_name": "Boshqa", "phone": "+998 90 111 22 33", "notes": "seed"})), "me")
        .unwrap();
    assert_eq!(customer_row(&db, &c.id), ("Ali".into(), "+998 90 111 22 33".into(), "seed".into(), 0));
    let out = db
        .apply_remote_event(&ev("seed2", "customer_upsert", json!({"id": c.id, "full_name": "X", "notes": "boshqa"})), "me")
        .unwrap();
    assert_eq!(out, RemoteOutcome::Ignored);
    assert_eq!(customer_row(&db, &c.id).2, "seed");
    // a seed of the store name fills only the built-in default, never a real name
    db.apply_remote_event(&ev("seed3", "shop_settings", json!({"settings": {"store_name": "Baraka", "receipt_footer": "Rahmat"}})), "me").unwrap();
    assert_eq!(db.get_setting("store_name").unwrap().as_deref(), Some("Baraka"));
    db.apply_remote_event(&ev("seed4", "shop_settings", json!({"settings": {"store_name": "Boshqa"}})), "me").unwrap();
    assert_eq!(db.get_setting("store_name").unwrap().as_deref(), Some("Baraka"));
}

#[test]
fn shop_settings_sync_per_key_and_device_settings_stay_local() {
    let db = Database::open_in_memory().unwrap();
    // a local receipt save queues only the shop-wide keys that changed
    crate::hardware::receipt_config::ReceiptConfig::save(&db, "80", "Rahmat!", "Chilonzor 5", "2", true, "translit", false, true).unwrap();
    let evs = outbox(&db, "shop_settings");
    assert_eq!(evs.len(), 1);
    let s = evs[0].payload["settings"].as_object().unwrap();
    assert_eq!(s.len(), 2, "footer and address only: {s:?}");
    assert_eq!(s["receipt_footer"], json!("Rahmat!"));
    assert!(s.get("receipt_copies").is_none() && s.get("printer_name").is_none() && s.get("kassa_no").is_none());
    // saving the same values again queues nothing
    crate::hardware::receipt_config::ReceiptConfig::save(&db, "58", "Rahmat!", "Chilonzor 5", "1", true, "translit", false, true).unwrap();
    assert_eq!(outbox(&db, "shop_settings").len(), 1);
    db.save_shop_settings(&[("store_name", "Baraka".into()), ("receipt_tagline", "Eng arzon".into())]).unwrap();
    let evs = outbox(&db, "shop_settings");
    assert_eq!(evs.len(), 2);
    assert_eq!(evs[1].payload["settings"].as_object().unwrap().len(), 2);

    // remote: newer key wins, older key loses, device-local keys are never applied
    let pending = db.fetch_pending_outbox(1_000).unwrap().len();
    db.apply_remote_event(
        &ev("r1", "shop_settings", json!({"settings": {"receipt_footer": "Web footer", "printer_name": "HACK", "sync_token": "x", "ombor_pin": "1"}, "updated_at": "2099-01-01T00:00:00Z"})),
        "me",
    )
    .unwrap();
    db.apply_remote_event(&ev("r0", "shop_settings", json!({"settings": {"store_name": "Eski"}, "updated_at": "2020-01-01T00:00:00Z"})), "me")
        .unwrap();
    assert_eq!(db.get_setting("receipt_footer").unwrap().as_deref(), Some("Web footer"));
    assert_eq!(db.get_setting("store_name").unwrap().as_deref(), Some("Baraka"));
    assert_eq!(db.get_setting("printer_name").unwrap().as_deref(), Some("XP-80C"));
    assert_ne!(db.get_setting("sync_token").unwrap().as_deref(), Some("x"));
    assert_eq!(db.fetch_pending_outbox(1_000).unwrap().len(), pending, "no echo");
    // the shop phone set on the web is what receipts print
    assert_eq!(db.receipt_phone(), db.get_setting("owner_phone").unwrap().unwrap_or_default());
    db.apply_remote_event(&ev("r2", "shop_settings", json!({"settings": {"store_phone": "+998 71 200 00 00"}, "updated_at": "2099-01-02T00:00:00Z"})), "me")
        .unwrap();
    assert_eq!(db.receipt_phone(), "+998 71 200 00 00");
    // the next local save is stamped after the remote one, so it wins everywhere
    db.save_shop_settings(&[("receipt_footer", "Kassa footer".into())]).unwrap();
    let last = outbox(&db, "shop_settings").pop().unwrap();
    assert!(stamp_wins(last.payload["updated_at"].as_str().unwrap(), "2099-01-01T00:00:00Z"));
}

#[test]
fn quick_layout_is_queued_on_every_change_and_replaced_by_a_newer_remote_one() {
    let db = Database::open_in_memory().unwrap();
    let (a, b) = (product(&db, "Qora non", "4780000000101"), product(&db, "Oq non", "4780000000102"));
    let g = db.create_quick_group("Non mahsulotlari").unwrap();
    db.add_quick_item(&g, &a).unwrap();
    db.add_quick_item(&g, &b).unwrap();
    db.add_quick_item(&g, &a).unwrap(); // no change, nothing queued
    db.move_quick_item_to(&g, &b, 0).unwrap();
    let evs = outbox(&db, "quick_products");
    assert_eq!(evs.len(), 4);
    let last = &evs[3].payload;
    assert_eq!(last["groups"][0]["name"], json!("Non mahsulotlari"));
    assert_eq!(last["groups"][0]["items"], json!([b, a]));

    // a newer remote layout replaces the local one (products unknown here are kept for later)
    let pending = db.fetch_pending_outbox(1_000).unwrap().len();
    db.apply_remote_event(
        &ev("q1", "quick_products", json!({"groups": [{"id": "g-web", "name": "Sut", "position": 0, "items": [a, "p-unknown"]}], "updated_at": "2099-01-01T00:00:00Z"})),
        "me",
    )
    .unwrap();
    let groups = db.list_quick_groups().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].name, "Sut");
    assert_eq!(db.list_quick_items("g-web").unwrap().len(), 1, "the unknown product shows up once it arrives");
    assert_eq!(db.fetch_pending_outbox(1_000).unwrap().len(), pending, "no echo");
    // an older one, a seed over an existing layout and a payload without groups change nothing
    for (id, payload) in [
        ("q0", json!({"groups": [], "updated_at": "2020-01-01T00:00:00Z"})),
        ("qs", json!({"groups": []})),
        ("qx", json!({"updated_at": "2099-02-01T00:00:00Z"})),
    ] {
        db.apply_remote_event(&ev(id, "quick_products", payload), "me").unwrap();
        assert_eq!(db.list_quick_groups().unwrap().len(), 1, "{id}");
    }
    // a malformed layout is refused
    let bad = db
        .apply_remote_event(&ev("qb", "quick_products", json!({"groups": [{"id": "x", "name": "N", "items": []}], "updated_at": "2099-03-01T00:00:00Z"})), "me")
        .unwrap();
    assert!(matches!(bad, RemoteOutcome::Malformed(_)));
}

#[test]
fn tax_codes_travel_in_product_upsert_and_absent_ones_are_kept() {
    let db = Database::open_in_memory().unwrap();
    let id = product(&db, "Non", "4780000000201");
    assert!(outbox(&db, "product_upsert").iter().all(|e| e.payload.get("mxik").is_none()), "no tax row: no tax fields");
    let tax = crate::db::product_tax::ProductTax::parse("02202001001000000", "7", "12").unwrap();
    db.set_product_tax(&id, &tax).unwrap();
    let ups = outbox(&db, "product_upsert");
    let last = &ups.last().unwrap().payload;
    assert_eq!(last["mxik"], json!("02202001001000000"));
    assert_eq!(last["package_code"], json!("7"));
    assert_eq!(last["vat_percent"], json!(12));
    assert!(stamp_wins(last["updated_at"].as_str().unwrap(), ups[0].payload["updated_at"].as_str().unwrap()), "stamped newer");
    // the same codes again: no new event
    db.set_product_tax(&id, &tax).unwrap();
    assert_eq!(outbox(&db, "product_upsert").len(), ups.len());

    // remote: a newer product_upsert with only the VAT keeps the MXIK; an invalid MXIK is dropped with a warning
    let mut p = serde_json::to_value(db.get_product_by_id(&id).unwrap()).unwrap();
    p["updated_at"] = json!("2099-01-01T00:00:00Z");
    p["vat_percent"] = json!(0);
    p["mxik"] = json!("123");
    let out = db.apply_remote_event(&ev("t1", "product_upsert", p), "me").unwrap();
    assert!(matches!(out, RemoteOutcome::Applied { ref warnings, .. } if warnings.iter().any(|w| w.contains("MXIK"))));
    let t = db.get_product_tax(&id).unwrap().unwrap();
    assert_eq!((t.mxik.as_str(), t.package_code.as_str(), t.vat_percent), ("02202001001000000", "7", 0));
    // a product that arrives with codes gets them on this kassa
    let mut fresh = serde_json::to_value(db.get_product_by_id(&id).unwrap()).unwrap();
    fresh["id"] = json!("p-remote");
    fresh["barcode"] = json!("4780000000999");
    fresh["mxik"] = json!("11111111111111111");
    db.apply_remote_event(&ev("t2", "product_upsert", fresh), "me").unwrap();
    let t = db.get_product_tax("p-remote").unwrap().unwrap();
    assert_eq!((t.mxik.as_str(), t.vat_percent), ("11111111111111111", crate::db::product_tax::DEFAULT_VAT_PERCENT));
}

#[test]
fn seed_queues_existing_profiles_once_without_stamps() {
    let db = Database::open_in_memory().unwrap();
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO customers (id, full_name, phone, debt_uzs, notes, created_at, updated_at) VALUES ('c-old', 'Eski mijoz', '', 0, 'izoh', 'x', 'x')",
            [],
        )?;
        c.execute("INSERT INTO settings (key, value) VALUES ('receipt_footer', 'Rahmat') ON CONFLICT(key) DO UPDATE SET value = excluded.value", [])?;
        c.execute("INSERT INTO quick_groups (id, name, position) VALUES ('g1', 'Non', 0)", [])?;
        c.execute("DELETE FROM settings WHERE key = 'profile_sync_seeded'", [])?;
        Ok(())
    })
    .unwrap();
    db.with_conn(seed_once).unwrap();
    db.with_conn(seed_once).unwrap(); // second run: nothing more
    let cu = outbox(&db, "customer_upsert");
    assert_eq!(cu.iter().filter(|e| e.entity_id == "c-old").count(), 1);
    assert!(cu.iter().all(|e| e.payload.get("updated_at").is_none()), "seed events carry no stamp");
    let ss = outbox(&db, "shop_settings");
    assert_eq!(ss.len(), 1);
    assert!(ss[0].payload["settings"].get("store_name").is_none(), "the built-in default name is not seeded");
    assert_eq!(ss[0].payload["settings"]["receipt_footer"], json!("Rahmat"));
    assert_eq!(outbox(&db, "quick_products").len(), 1);
}
