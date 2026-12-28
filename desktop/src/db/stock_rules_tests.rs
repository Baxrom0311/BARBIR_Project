//! Stock rules v2.1 (docs/SYNC_PROTOCOL.md): stock moves only through events, no clamping, deferral of events for
//! unknown products, unit-switch refusal, party matching, kassa number on receipts, SKU details.
use super::intake::IntakeInput;
use super::products::{canonical_sku, normalize_sku, Product, ProductExtras, ProductFilter, UpsertProductInput};
use super::remote::{RemoteEvent, RemoteOutcome};
use super::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod, SaleRecord};
use super::*;
use crate::sync::local_http::mobile_events::{apply_mobile_event, is_event_processed, MobileOutboxEvent};
use serde_json::{json, Value};

fn input(name: &str, barcode: &str, stock: i64) -> UpsertProductInput {
    UpsertProductInput {
        id: None,
        name: name.into(),
        barcode: barcode.into(),
        pack_barcode: None,
        category: "Ichimliklar".into(),
        pack_qty: 6,
        stock_qty: stock,
        min_stock_qty: 1,
        cost_price: 100,
        sale_price: 150,
        pack_sale_price: None,
        is_marked: false,
    }
}

fn product(db: &Database, name: &str, barcode: &str, stock: i64) -> Product {
    db.upsert_product(input(name, barcode, stock)).expect("product")
}

fn weighed(db: &Database, name: &str, barcode: &str, stock_g: i64, cost: i64, sale: i64) -> Product {
    let mut i = input(name, barcode, stock_g);
    i.pack_qty = 1;
    i.cost_price = cost;
    i.sale_price = sale;
    db.upsert_product_with(i, ProductExtras { sku: None, is_weighed: Some(true) }).expect("weighed")
}

fn ev(seq: i64, id: &str, kind: &str, payload: Value) -> RemoteEvent {
    RemoteEvent {
        seq,
        event_id: id.into(),
        device_id: "other-kassa".into(),
        event_type: kind.into(),
        entity_id: String::new(),
        payload,
        created_at: now_iso(),
    }
}

fn apply(db: &Database, e: RemoteEvent) -> RemoteOutcome {
    db.apply_remote_event(&e, "me").expect("apply")
}

fn stock(db: &Database, id: &str) -> i64 {
    db.get_product_by_id(id).expect("product").stock_qty
}

fn outbox(db: &Database, kind: &str) -> Vec<crate::db::OutboxEvent> {
    db.fetch_pending_outbox(1000).expect("outbox").into_iter().filter(|e| e.event_type == kind).collect()
}

fn count(db: &Database, sql: &str) -> i64 {
    db.with_conn(|c| Ok(c.query_row(sql, [], |r| r.get(0))?)).expect("count")
}

fn sell(db: &Database, pid: &str, qty: i64) -> Result<SaleRecord, DbError> {
    let shift = db.ensure_open_shift("Kassir", 0).expect("shift");
    db.complete_sale(CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
        shift_id: shift.id,
        cashier_name: "Kassir".into(),
        payment_method: PaymentMethod::Card,
        customer_name: String::new(),
        customer_phone: String::new(),
        discount_uzs: 0,
        paid_uzs: 0,
        items: vec![CheckoutItemInput { product_id: pid.into(), sold_as_pack: false, input_qty: qty, marking_code: None, variant_id: None }],
    })
}

fn lan(id: &str, kind: &str, payload: Value) -> MobileOutboxEvent {
    MobileOutboxEvent { id: id.into(), event_type: kind.into(), payload }
}

// ---------------------------------------------------------------- A

#[test]
fn a_initial_stock_and_ombor_edits_travel_as_stock_adjust_and_upsert_carries_no_stock() {
    let db = Database::open_in_memory().unwrap();
    let p = product(&db, "Fanta", "1110001", 10);
    let adj = outbox(&db, "stock_adjust");
    assert_eq!(adj.len(), 1);
    assert_eq!(adj[0].payload["delta_base"], 10);
    assert_eq!(adj[0].payload["reason"], "initial");
    assert_eq!(adj[0].payload["product_id"], p.id.as_str());
    assert_eq!(adj[0].payload["barcode"], "1110001");
    assert_eq!(adj[0].payload["id"], adj[0].id.as_str(), "fresh event id is the payload id");
    let up = outbox(&db, "product_upsert");
    assert_eq!(up[0].payload["stock_qty"], 0, "product_upsert never carries stock");
    assert_eq!(stock(&db, &p.id), 10, "the local row keeps its real stock");

    // Ombor edit: 10 -> 7 is a -3 manual adjust; an unchanged stock emits nothing
    let mut edit = input("Fanta", "1110001", 7);
    edit.id = Some(p.id.clone());
    db.upsert_product(edit.clone()).unwrap();
    let adj = outbox(&db, "stock_adjust");
    assert_eq!(adj.len(), 2);
    assert_eq!(adj[1].payload["delta_base"], -3);
    assert_eq!(adj[1].payload["reason"], "manual");
    db.upsert_product(edit).unwrap();
    assert_eq!(outbox(&db, "stock_adjust").len(), 2);
    assert!(outbox(&db, "product_upsert").iter().all(|e| e.payload["stock_qty"] == 0));
}

#[test]
fn a_stock_adjust_reaches_another_kassa_once_unclamped_and_without_echo() {
    let a = Database::open_in_memory().unwrap();
    let b = Database::open_in_memory().unwrap();
    let p = product(&a, "Cola", "1110002", 10);
    // b learns the product (master data only: stock 0) ...
    let up = outbox(&a, "product_upsert").remove(0);
    apply(&b, ev(1, &up.id, "product_upsert", up.payload.clone()));
    assert_eq!(stock(&b, &p.id), 0);
    // ... and the stock through the adjust event
    let adj = outbox(&a, "stock_adjust").remove(0);
    apply(&b, ev(2, &adj.id, "stock_adjust", adj.payload.clone()));
    assert_eq!(stock(&b, &p.id), stock(&a, &p.id));
    assert_eq!(apply(&b, ev(3, &adj.id, "stock_adjust", adj.payload.clone())), RemoteOutcome::Duplicate);
    assert_eq!(stock(&b, &p.id), 10);
    // negative deltas are applied as they are (no clamp, may go below zero)
    apply(&b, ev(4, "adj-neg", "stock_adjust", json!({"id": "adj-neg", "product_id": p.id, "delta_base": -25, "reason": "manual"})));
    assert_eq!(stock(&b, &p.id), -15);
    assert!(b.fetch_pending_outbox(100).unwrap().is_empty(), "remote events are never echoed");
    assert!(matches!(
        apply(&b, ev(5, "adj-bad", "stock_adjust", json!({"product_id": p.id}))),
        RemoteOutcome::Malformed(_)
    ));
}

// ---------------------------------------------------------------- B

fn updated_at(db: &Database, id: &str) -> String {
    db.get_product_by_id(id).unwrap().updated_at
}

#[test]
fn b_stock_only_changes_never_bump_updated_at_so_remote_catalog_edits_still_win() {
    let db = Database::open_in_memory().unwrap();
    let p = product(&db, "Suv", "1110003", 50);
    let t0 = updated_at(&db, &p.id);
    std::thread::sleep(std::time::Duration::from_millis(15));

    let s = sell(&db, &p.id, 2).unwrap();
    db.record_intake(IntakeInput {
        supplier_id: None, supplier_name: "Ta".into(), product_id: p.id.clone(), packs_qty: 0, units_qty: 5,
        entered_as_pack_cost: false, entered_price: 120, paid_uzs: 600, notes: String::new(), created_by: "E".into(),
    })
    .unwrap();
    db.record_writeoff(&p.id, 1, "singan", "E").unwrap();
    db.refund_sale(&s.id, "Kassir").unwrap();
    apply(&db, ev(1, "au", "inventory_audit", json!({"id": "au1", "items": [{"product_id": p.id, "expected_qty": 10, "counted_qty": 12}]})));
    apply(&db, ev(2, "sa", "sale", json!({"items": [{"product_id": p.id, "base_qty": 1}]})));
    apply(&db, ev(3, "wo", "writeoff", json!({"product_id": p.id, "qty_base": 1})));
    assert_eq!(updated_at(&db, &p.id), t0, "no stock-only change touches the catalog timestamp");

    // a remote catalog edit stamped just after the creation therefore still wins
    let mut remote = db.get_product_by_id(&p.id).unwrap();
    remote.name = "Suv yangi".into();
    remote.updated_at = (chrono::DateTime::parse_from_rfc3339(&t0).unwrap() + chrono::Duration::milliseconds(5)).to_rfc3339();
    apply(&db, ev(4, "pu", "product_upsert", serde_json::to_value(&remote).unwrap()));
    assert_eq!(db.get_product_by_id(&p.id).unwrap().name, "Suv yangi");
}

// ---------------------------------------------------------------- C

#[test]
fn c_customers_and_suppliers_are_matched_by_id_then_phone_and_a_bare_name_only_when_nobody_has_a_phone() {
    let db = Database::open_in_memory().unwrap();
    let tx = |id: &str, cid: &str, name: &str, phone: &str, kind: &str, amt: i64| {
        json!({"id": id, "customer_id": cid, "customer_name": name, "customer_phone": phone,
               "tx_type": kind, "payment_method": "debt", "amount_uzs": amt})
    };
    apply(&db, ev(1, "e1", "customer_debt_tx", tx("t1", "c-1", "Ali", "+998901110000", "debt", 100)));
    // same name, no phone on the event, existing one HAS a phone -> a separate customer under the remote id
    apply(&db, ev(2, "e2", "customer_debt_tx", tx("t2", "c-2", "Ali", "", "debt", 50)));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM customers"), 2);
    // same name, a DIFFERENT phone -> yet another customer
    apply(&db, ev(3, "e3", "customer_debt_tx", tx("t3", "c-3", "Ali", "+998902220000", "debt", 70)));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM customers"), 3);
    // phone match wins over an unknown id
    apply(&db, ev(4, "e4", "customer_debt_tx", tx("t4", "zzz", "Boshqa", "+998901110000", "payment", 40)));
    assert_eq!(count(&db, "SELECT debt_uzs FROM customers WHERE id = 'c-1'"), 60);
    // nobody has a phone: the name matches
    apply(&db, ev(5, "e5", "customer_debt_tx", tx("t5", "n-1", "Vali", "", "debt", 10)));
    apply(&db, ev(6, "e6", "customer_debt_tx", tx("t6", "n-2", "vali", "", "debt", 5)));
    assert_eq!(count(&db, "SELECT debt_uzs FROM customers WHERE id = 'n-1'"), 15);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM customers WHERE full_name LIKE 'vali'"), 1);

    let st = |id: &str, sid: &str, name: &str, phone: &str, amt: i64| {
        json!({"id": id, "supplier_id": sid, "supplier_name": name, "supplier_phone": phone, "tx_type": "debt", "amount_uzs": amt})
    };
    apply(&db, ev(7, "s1", "supplier_tx", st("x1", "s-1", "Distr", "+998711112222", 100)));
    apply(&db, ev(8, "s2", "supplier_tx", st("x2", "s-2", "Distr", "", 50)));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM suppliers"), 2, "name alone does not merge into a supplier that has a phone");
    apply(&db, ev(9, "s3", "supplier_tx", st("x3", "unknown", "Boshqa nom", "+998711112222", 25)));
    assert_eq!(count(&db, "SELECT debt_uzs FROM suppliers WHERE id = 's-1'"), 125, "phone match");
    apply(&db, ev(10, "s4", "supplier_tx", st("x4", "s-9", "Distr", "", 5)));
    assert_eq!(count(&db, "SELECT debt_uzs FROM suppliers WHERE id = 's-2'"), 55, "no phone on either side: by name");
}

// ---------------------------------------------------------------- D

#[test]
fn d_remote_intake_updates_cost_history_and_phone_style_supplier_debt_without_reemitting() {
    let db = Database::open_in_memory().unwrap();
    let p = product(&db, "Sok", "1110004", 0);
    let before = db.fetch_pending_outbox(1000).unwrap().len();
    // phone style (no supplier_tx exists for it): books the debt itself
    let payload = json!({"id": "in-1", "product_id": p.id, "supplier_name": "Mobil Ltd", "packs_qty": 2, "units_qty": 1,
        "pack_qty": 99, "total_base_qty": 13, "unit_cost": 120, "pack_cost": 720, "total_cost": 1560,
        "paid_uzs": 500, "debt_uzs": 1060, "notes": "x", "created_by": "tel", "created_at": now_iso()});
    apply(&db, ev(1, "ev-in-1", "stock_intake", payload.clone()));
    let got = db.get_product_by_id(&p.id).unwrap();
    assert_eq!((got.stock_qty, got.cost_price), (13, 120), "stock added and cost price refreshed like the LAN path");
    assert_eq!(count(&db, "SELECT COUNT(*) FROM stock_intakes WHERE id = 'in-1' AND total_cost = 1560 AND debt_uzs = 1060"), 1);
    assert_eq!(count(&db, "SELECT debt_uzs FROM suppliers WHERE name = 'Mobil Ltd'"), 1060);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM supplier_transactions"), 1);
    assert_eq!(db.fetch_pending_outbox(1000).unwrap().len(), before, "nothing re-emitted");
    // same intake under another event id (server re-log): row-level dedupe
    assert_eq!(apply(&db, ev(2, "ev-in-1b", "stock_intake", payload)), RemoteOutcome::Duplicate);
    assert_eq!(stock(&db, &p.id), 13);

    // desktop style: the supplier ledger is its own supplier_tx event, the intake must not book the debt again
    let a = Database::open_in_memory().unwrap();
    let pa = product(&a, "Non", "1110005", 0);
    a.record_intake(IntakeInput {
        supplier_id: None, supplier_name: "Kirim Ltd".into(), product_id: pa.id.clone(), packs_qty: 1, units_qty: 0,
        entered_as_pack_cost: false, entered_price: 100, paid_uzs: 200, notes: String::new(), created_by: "E".into(),
    })
    .unwrap();
    let out = a.fetch_pending_outbox(1000).unwrap();
    let b = Database::open_in_memory().unwrap();
    let mut seq = 0;
    for e in out.iter().filter(|e| matches!(e.event_type.as_str(), "product_upsert" | "stock_adjust" | "stock_intake" | "supplier_tx")) {
        seq += 1;
        apply(&b, ev(seq, &e.id, &e.event_type, e.payload.clone()));
    }
    let bal = |d: &Database| count(d, "SELECT debt_uzs FROM suppliers WHERE name = 'Kirim Ltd'");
    assert_eq!((bal(&a), bal(&b)), (400, 400), "debt counted exactly once");
    assert_eq!(count(&b, "SELECT COUNT(*) FROM supplier_transactions"), 1);
    assert_eq!(count(&b, "SELECT COUNT(*) FROM stock_intakes"), 1);
    assert_eq!(stock(&b, &pa.id), 6);
}

#[test]
fn d_remote_intake_of_a_weighed_product_ignores_pack_fields() {
    let db = Database::open_in_memory().unwrap();
    let w = weighed(&db, "Olma", "1110006", 0, 1_000, 2_000);
    apply(&db, ev(1, "w-in", "stock_intake", json!({"product_id": w.id, "packs_qty": 5, "pack_qty": 12, "units_qty": 2_500, "unit_cost": 1_500})));
    let got = db.get_product_by_id(&w.id).unwrap();
    assert_eq!((got.stock_qty, got.cost_price), (2_500, 1_500), "grams only, packs ignored");
    assert_eq!(count(&db, "SELECT total_base_qty FROM stock_intakes"), 2_500);
}

// ---------------------------------------------------------------- E

#[test]
fn e_no_clamping_and_non_positive_remote_quantities_are_malformed() {
    let db = Database::open_in_memory().unwrap();
    let p = product(&db, "Chips", "1110007", 5);
    apply(&db, ev(1, "au", "inventory_audit", json!({"id": "a1", "items": [{"product_id": p.id, "expected_qty": 20, "counted_qty": 0}]})));
    assert_eq!(stock(&db, &p.id), -15, "audit delta is not clamped at zero");
    for (i, (kind, body)) in [
        ("writeoff", json!({"product_id": p.id, "qty_base": 0})),
        ("writeoff", json!({"product_id": p.id, "qty_base": -3})),
        ("stock_intake", json!({"product_id": p.id, "total_base_qty": 0})),
        ("stock_intake", json!({"product_id": p.id, "total_base_qty": -4})),
        ("inventory_audit", json!({"id": "neg", "items": [{"product_id": p.id, "expected_qty": 1, "counted_qty": -2}]})),
    ]
    .into_iter()
    .enumerate()
    {
        let out = apply(&db, ev(10 + i as i64, &format!("m{i}"), kind, body));
        assert!(matches!(out, RemoteOutcome::Malformed(_)), "{kind}: {out:?}");
    }
    assert_eq!(stock(&db, &p.id), -15, "malformed events change nothing");
    // a remote writeoff larger than the stock is applied, not clamped
    apply(&db, ev(30, "big", "writeoff", json!({"product_id": p.id, "qty_base": 10})));
    assert_eq!(stock(&db, &p.id), -25);

    // LOCAL entries stay validated against the local stock
    let q = product(&db, "Suv", "1110008", 3);
    assert!(db.record_writeoff(&q.id, 4, "x", "E").is_err());
    assert!(db.record_writeoff(&q.id, 0, "x", "E").is_err());
    assert!(sell(&db, &q.id, 4).is_err());
    assert_eq!(stock(&db, &q.id), 3);
}

// ---------------------------------------------------------------- F

fn kg(db: &Database, id: &str, weighed: bool) -> Result<Product, DbError> {
    let mut i = input("Tovar", "1110009", db.get_product_by_id(id).unwrap().stock_qty);
    i.id = Some(id.to_string());
    i.pack_qty = 1;
    db.upsert_product_with(i, ProductExtras { sku: None, is_weighed: Some(weighed) })
}

#[test]
fn f_changing_the_unit_is_refused_with_stock_or_history_but_allowed_on_an_empty_new_product() {
    let db = Database::open_in_memory().unwrap();
    let p = product(&db, "Tovar", "1110009", 4);
    let err = kg(&db, &p.id, true).unwrap_err().to_string();
    assert!(err.contains("o'lchov birligi"), "{err}");
    assert!(!db.get_product_by_id(&p.id).unwrap().is_weighed);

    // stock 0 but there is sales history: still refused
    sell(&db, &p.id, 4).unwrap();
    assert_eq!(stock(&db, &p.id), 0);
    assert!(kg(&db, &p.id, true).is_err());

    // a brand new product with no stock and no history may be switched
    let fresh = product(&db, "Yangi", "1110010", 0);
    let mut i = input("Yangi", "1110010", 0);
    i.id = Some(fresh.id.clone());
    i.pack_qty = 1;
    let flipped = db.upsert_product_with(i, ProductExtras { sku: None, is_weighed: Some(true) }).unwrap();
    assert!(flipped.is_weighed);
}

#[test]
fn f_remote_and_phone_merges_never_flip_the_unit_of_a_product_with_stock() {
    let db = Database::open_in_memory().unwrap();
    let p = product(&db, "Lokal", "1110011", 8);
    // phone edit path (LAN): stamped with the kassa clock, so it wins on time but must not flip the unit
    let mut phone = db.get_product_by_id(&p.id).unwrap();
    phone.is_weighed = true;
    phone.sku = "5".into();
    phone.name = "Telefon".into();
    let mut changed = false;
    assert!(apply_mobile_event(&db, &lan("ph-1", "product_upsert", serde_json::to_value(&phone).unwrap()), &mut changed));
    let got = db.get_product_by_id(&p.id).unwrap();
    assert_eq!((got.name.as_str(), got.is_weighed), ("Telefon", false));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM crash_logs WHERE level = 'WARN'"), 1, "the kept unit is logged as WARN");

    // pull path
    let later = |s: i64| (chrono::Utc::now() + chrono::Duration::seconds(s)).to_rfc3339();
    let mut m = serde_json::to_value(&p).unwrap();
    m["is_weighed"] = json!(true);
    m["updated_at"] = json!(later(60));
    let out = apply(&db, ev(1, "pu", "product_upsert", m));
    assert!(matches!(&out, RemoteOutcome::Applied { warnings, .. } if warnings.len() == 1), "{out:?}");
    assert!(!db.get_product_by_id(&p.id).unwrap().is_weighed);
}

// ---------------------------------------------------------------- H

#[test]
fn h_events_for_unknown_products_are_deferred_and_applied_when_the_product_arrives() {
    let db = Database::open_in_memory().unwrap();
    let ghost = json!({"id": "ghost", "name": "Kelgan", "barcode": "1110012", "pack_barcode": null, "category": "Ichimliklar",
        "pack_qty": 6, "stock_qty": 0, "min_stock_qty": 1, "cost_price": 100, "sale_price": 150, "pack_sale_price": null,
        "is_marked": false, "is_active": true, "created_at": now_iso(), "updated_at": now_iso()});
    assert_eq!(apply(&db, ev(1, "d-in", "stock_intake", json!({"product_id": "ghost", "total_base_qty": 10}))), RemoteOutcome::Deferred);
    assert_eq!(apply(&db, ev(2, "d-wo", "writeoff", json!({"product_id": "ghost", "qty_base": 2}))), RemoteOutcome::Deferred);
    assert_eq!(apply(&db, ev(3, "d-ad", "stock_adjust", json!({"product_id": "ghost", "delta_base": 5}))), RemoteOutcome::Deferred);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM deferred_remote_events"), 3);
    assert_eq!(db.pull_cursor(), 3, "the cursor moves on");
    // a replay of a deferred event is a duplicate, not a second deferral
    assert_eq!(apply(&db, ev(1, "d-in", "stock_intake", json!({"product_id": "ghost", "total_base_qty": 10}))), RemoteOutcome::Duplicate);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM deferred_remote_events"), 3);

    apply(&db, ev(4, "pu", "product_upsert", ghost));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM deferred_remote_events"), 0, "retried right after the product arrived");
    assert_eq!(stock(&db, "ghost"), 10 - 2 + 5);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM stock_intakes WHERE product_id = 'ghost'"), 1);
}

#[test]
fn h_partial_sale_and_audit_defer_only_the_unknown_items_and_apply_the_rest_once() {
    let db = Database::open_in_memory().unwrap();
    let p = product(&db, "Bor", "1110013", 20);
    let sale = json!({"items": [{"product_id": p.id, "base_qty": 3}, {"product_id": "late", "barcode": "1110014", "base_qty": 4}]});
    assert!(matches!(apply(&db, ev(1, "s1", "sale", sale)), RemoteOutcome::Applied { .. }));
    assert_eq!(stock(&db, &p.id), 17);
    let audit = json!({"id": "au-late", "items": [{"product_id": p.id, "expected_qty": 17, "counted_qty": 18},
                                                   {"product_id": "late", "barcode": "1110014", "expected_qty": 0, "counted_qty": 6}]});
    apply(&db, ev(2, "a1", "inventory_audit", audit));
    assert_eq!(stock(&db, &p.id), 18);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM deferred_remote_events"), 2);

    // the product shows up under its BARCODE (different id): both residues resolve
    let late = Product { id: "late".into(), barcode: "1110014".into(), name: "Kech".into(), ..p.clone() };
    apply(&db, ev(3, "pu", "product_upsert", serde_json::to_value(&late).unwrap()));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM deferred_remote_events"), 0);
    assert_eq!(stock(&db, "late"), -4 + 6);
    assert_eq!(stock(&db, &p.id), 18, "known items were not applied a second time");
    assert!(!db.retry_deferred_remote_events());
}

#[test]
fn h_deferred_events_older_than_30_days_are_dropped_with_a_warn_entry() {
    let db = Database::open_in_memory().unwrap();
    apply(&db, ev(1, "old", "stock_adjust", json!({"product_id": "never", "delta_base": 1})));
    apply(&db, ev(2, "young", "stock_adjust", json!({"product_id": "never2", "delta_base": 1})));
    let old = (chrono::Utc::now() - chrono::Duration::days(31)).to_rfc3339();
    db.with_conn(|c| Ok(c.execute("UPDATE deferred_remote_events SET received_at = ?1 WHERE event_id = 'old'", params![old])?)).unwrap();
    db.retry_deferred_remote_events();
    assert_eq!(count(&db, "SELECT COUNT(*) FROM deferred_remote_events"), 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM deferred_remote_events WHERE event_id = 'young'"), 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM crash_logs WHERE level = 'WARN' AND context = 'old'"), 1);
}

#[test]
fn h_lan_events_for_unknown_products_are_deferred_acknowledged_and_retried() {
    let db = Database::open_in_memory().unwrap();
    let mut changed = false;
    let intake = lan("ph-in", "stock_intake", json!({"product_id": "nope", "barcode": "1110015", "packs_qty": 1, "units_qty": 0, "unit_cost": 100, "paid_uzs": 600}));
    assert!(apply_mobile_event(&db, &intake, &mut changed), "acknowledged (the phone stops resending)");
    assert!(is_event_processed(&db, "ph-in"));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM deferred_remote_events WHERE source = 'lan'"), 1);
    let audit = lan("ph-au", "inventory_audit", json!({"id": "au-x", "items": [{"product_id": "nope", "barcode": "1110015", "expected_qty": 0, "counted_qty": 3}]}));
    assert!(apply_mobile_event(&db, &audit, &mut changed));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM deferred_remote_events"), 2);

    let mut newp = input("Yangi", "1110015", 0);
    newp.id = Some("nope".into());
    db.upsert_product(newp).unwrap();
    assert!(db.retry_deferred_remote_events());
    assert_eq!(count(&db, "SELECT COUNT(*) FROM deferred_remote_events"), 0);
    assert_eq!(stock(&db, "nope"), 6 + 3);
    assert_eq!(outbox(&db, "stock_intake").iter().filter(|e| e.id == "ph-in").count(), 1, "republished under the phone's id");
}

// ---------------------------------------------------------------- I

#[test]
fn i_phone_event_effect_and_processed_mark_commit_together() {
    let db = Database::open_in_memory().unwrap();
    let p = product(&db, "Suv", "1110016", 10);
    // the mark cannot be written -> the effect must roll back too and the phone must retry
    db.with_conn(|c| {
        Ok(c.execute_batch(
            "CREATE TRIGGER no_mark BEFORE INSERT ON processed_mobile_events BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
        )?)
    })
    .unwrap();
    let before = db.fetch_pending_outbox(1000).unwrap().len();
    let e = lan("ph-1", "stock_intake", json!({"product_id": p.id, "units_qty": 5, "unit_cost": 100}));
    let mut changed = false;
    assert!(!apply_mobile_event(&db, &e, &mut changed), "not acknowledged");
    assert_eq!(stock(&db, &p.id), 10, "stock unchanged");
    assert_eq!(db.fetch_pending_outbox(1000).unwrap().len(), before, "nothing queued");
    assert_eq!(count(&db, "SELECT COUNT(*) FROM stock_intakes"), 0);
    assert!(!changed);

    db.with_conn(|c| Ok(c.execute_batch("DROP TRIGGER no_mark")?)).unwrap();
    assert!(apply_mobile_event(&db, &e, &mut changed));
    assert_eq!(stock(&db, &p.id), 15);
    assert!(is_event_processed(&db, "ph-1"));
    // the same event again: the known check inside the transaction stops it
    assert!(apply_mobile_event(&db, &e, &mut changed));
    assert_eq!(stock(&db, &p.id), 15);
}

#[test]
fn i_permanently_bad_phone_events_are_marked_and_acknowledged_without_effect() {
    let db = Database::open_in_memory().unwrap();
    let p = product(&db, "Suv", "1110017", 3);
    let mut changed = false;
    let e = lan("ph-wo", "writeoff", json!({"product_id": p.id, "qty_base": 99}));
    assert!(apply_mobile_event(&db, &e, &mut changed));
    assert!(is_event_processed(&db, "ph-wo"));
    assert_eq!(stock(&db, &p.id), 3);
}

// ---------------------------------------------------------------- J

#[test]
fn j_the_local_lan_server_url_never_replaces_the_cloud_sync_url() {
    use crate::sync::worker::cloud_base_url_with;
    let db = Database::open_in_memory().unwrap();
    // nothing changes while a custom cloud URL is configured, with or without our LAN server
    db.set_setting("sync_url", "https://my.cloud/").unwrap();
    assert_eq!(cloud_base_url_with(&db, true), "https://my.cloud");
    assert_eq!(db.get_setting("sync_url").unwrap().unwrap(), "https://my.cloud/");
    // a loopback value (left by an old QR run) is healed once the app's own server is the one listening
    db.set_setting("sync_url", "http://127.0.0.1:8080").unwrap();
    assert_eq!(cloud_base_url_with(&db, true), DEFAULT_SERVER_URL);
    assert_eq!(db.get_setting("sync_url").unwrap().unwrap(), DEFAULT_SERVER_URL);
    // a deliberate dev server on loopback is kept when our LAN server is not running
    db.set_setting("sync_url", "http://localhost:9000").unwrap();
    assert_eq!(cloud_base_url_with(&db, false), "http://localhost:9000");
    // the pairing QR reads the cloud URL without writing the setting
    db.set_setting("sync_url", "http://127.0.0.1:8080").unwrap();
    assert_eq!(crate::bootstrap::pairing_cloud_url(&db), DEFAULT_SERVER_URL);
    assert_eq!(db.get_setting("sync_url").unwrap().unwrap(), "http://127.0.0.1:8080");
}

// ---------------------------------------------------------------- K

#[test]
fn k_numeric_skus_lose_leading_zeros_are_unique_and_capped_at_six_digits() {
    assert_eq!(normalize_sku("007").unwrap(), "7");
    assert_eq!(normalize_sku("000").unwrap(), "0");
    assert_eq!(normalize_sku("A01").unwrap(), "A01", "only all-digit codes are touched");
    assert_eq!(canonical_sku("01"), "1");
    assert_eq!(normalize_sku("999999").unwrap(), "999999");
    assert!(normalize_sku("1234567").unwrap_err().to_string().contains("6"));
    assert_eq!(normalize_sku("0000012").unwrap(), "12", "padding does not count towards the cap");

    let db = Database::open_in_memory().unwrap();
    let a = db.upsert_product_with(input("Aaa", "1110018", 0), ProductExtras { sku: Some("1".into()), is_weighed: None }).unwrap();
    let err = db
        .upsert_product_with(input("Bbb", "1110019", 0), ProductExtras { sku: Some("01".into()), is_weighed: None })
        .unwrap_err();
    assert!(err.to_string().contains("SKU"), "{err}");
    assert_eq!(a.sku, "1");
    // an old stored "02" collides with a new "2" too
    let old = product(&db, "Eski", "1110020", 0);
    db.with_conn(|c| Ok(c.execute("UPDATE products SET sku = '02' WHERE id = ?1", params![old.id])?)).unwrap();
    assert!(db.upsert_product_with(input("Ccc", "1110021", 0), ProductExtras { sku: Some("2".into()), is_weighed: None }).is_err());
    // typing the padded code on the kassa still finds the product
    assert_eq!(db.find_by_sku("001").unwrap().map(|p| p.id), Some(a.id));
}

#[test]
fn k_weighed_products_arriving_without_a_sku_get_the_next_number_in_every_merge_path() {
    let db = Database::open_in_memory().unwrap();
    weighed(&db, "Olma", "2000000000011", 0, 1_000, 2_000); // sku 1
    let base = |id: &str, bc: &str| Product {
        id: id.into(), name: format!("W {id}"), barcode: bc.into(), pack_barcode: None, category: "Mevalar".into(),
        pack_qty: 1, stock_qty: 0, min_stock_qty: 0, cost_price: 1, sale_price: 2, pack_sale_price: None, is_marked: false,
        is_active: true, created_at: now_iso(), updated_at: now_iso(), sku: String::new(), is_weighed: true, unit: String::new(),
        min_qty: 0, max_qty: 0,
    };
    // snapshot merge (insert)
    db.merge_remote_products(&[base("m1", "2000000000028")]).unwrap();
    assert_eq!(db.get_product_by_id("m1").unwrap().sku, "2");
    // pull apply (insert)
    apply(&db, ev(1, "pu", "product_upsert", serde_json::to_value(base("m2", "2000000000035")).unwrap()));
    assert_eq!(db.get_product_by_id("m2").unwrap().sku, "3");
    // snapshot merge (update of a local product that is weighed and has no code)
    db.with_conn(|c| Ok(c.execute("UPDATE products SET sku = '' WHERE id = 'm1'", [])?)).unwrap();
    let mut upd = base("m1", "2000000000028");
    upd.updated_at = (chrono::Utc::now() + chrono::Duration::seconds(30)).to_rfc3339();
    db.merge_remote_products(&[upd]).unwrap();
    assert_eq!(db.get_product_by_id("m1").unwrap().sku, "4");
}

#[test]
fn k_like_fallback_treats_percent_and_underscore_literally() {
    let db = Database::open_in_memory().unwrap();
    product(&db, "Sok 100% tabiiy", "1110022", 1);
    product(&db, "Sok 1000 xil", "1110023", 1);
    product(&db, "A_B choy", "1110024", 1);
    product(&db, "AXB choy", "1110025", 1);
    let names = |q: &str| -> Vec<String> {
        db.search_products(q, ProductFilter::All, None, 50).unwrap().into_iter().map(|p| p.name).collect()
    };
    // "0%" is not an FTS hit, so the LIKE fallback runs: only the literal percent sign matches
    assert_eq!(names("0% t"), vec!["Sok 100% tabiiy".to_string()]);
    assert_eq!(names("_B c"), vec!["A_B choy".to_string()]);
}

#[test]
fn k_fts_migration_is_idempotent_and_keeps_search_working() {
    let db = Database::open_in_memory().unwrap();
    product(&db, "Qaymoqli muzqaymoq", "1110026", 1);
    db.with_conn(|c| {
        Database::migrate_product_search(c)?;
        Database::migrate_product_search(c)?;
        Ok(())
    })
    .unwrap();
    assert_eq!(db.search_products("muzqay", ProductFilter::All, None, 10).unwrap().len(), 1);
}

#[test]
fn k_a_weighed_line_that_rounds_to_zero_som_is_rejected() {
    let db = Database::open_in_memory().unwrap();
    let w = weighed(&db, "Tuz", "2000000000042", 10_000, 0, 1); // 1 so'm per kg
    let err = sell(&db, &w.id, 1).unwrap_err().to_string();
    assert!(err.contains("0 so'm"), "{err}");
    assert_eq!(stock(&db, &w.id), 10_000);
    assert_eq!(sell(&db, &w.id, 600).unwrap().total_uzs, 1, "600 g still rounds to 1 so'm");
}

// ---------------------------------------------------------------- L

#[test]
fn l_receipts_keep_the_kassa_number_they_were_issued_under() {
    let db = Database::open_in_memory().unwrap();
    db.set_setting("kassa_no", "2").unwrap();
    let p = product(&db, "Suv", "1110027", 50);
    let s = sell(&db, &p.id, 1).unwrap();
    assert_eq!((s.kassa_no, s.display_number(9)), (2, "K2-1".to_string()));
    assert_eq!(outbox(&db, "sale")[0].payload["kassa_no"], 2);

    db.set_setting("kassa_no", "5").unwrap();
    let s2 = sell(&db, &p.id, 1).unwrap();
    assert_eq!(s2.display_number(5), "K5-2");
    let again = db.get_sale_with_items(&s.id).unwrap().unwrap();
    assert_eq!(again.display_number(db.kassa_no()), "K2-1", "changing the setting does not relabel the old receipt");
    let listed = db.list_recent_sales(10).unwrap();
    assert!(listed.iter().any(|r| r.display_number(5) == "K2-1"));
    let refund = db.refund_sale(&s.id, "Kassir").unwrap();
    assert_eq!(refund.kassa_no, 5, "a refund is a new receipt of the current kassa number");

    // a row from before the column existed (kassa_no = 0) falls back to the current setting
    db.with_conn(|c| Ok(c.execute("UPDATE sales SET kassa_no = 0 WHERE id = ?1", params![s.id])?)).unwrap();
    let old = db.get_sale_with_items(&s.id).unwrap().unwrap();
    assert_eq!(old.display_number(db.kassa_no()), "K5-1");
}

// ---------------------------------------------------------------- G

#[test]
fn g_scanner_bursts_never_reach_the_weight_dialog_and_enter_waits_for_a_quiet_moment() {
    use crate::weight::{KeyGuard, KeyVerdict};
    use std::time::{Duration, Instant};
    let t0 = Instant::now();
    let at = |ms: u64| t0 + Duration::from_millis(ms);

    // a human typing "12" with 150 ms between keys, then Enter 400 ms later
    let mut g = KeyGuard::default();
    g.open(at(0));
    assert_eq!(g.on_key(at(500), ""), KeyVerdict::Apply);
    assert_eq!(g.on_key(at(650), "1"), KeyVerdict::Apply);
    assert!(!g.confirm_allowed(at(700)), "Enter 50 ms after a key is not a decision");
    assert!(g.confirm_allowed(at(1050)));

    // a scanner: digits 5 ms apart, then Enter 5 ms after the last digit
    let mut g = KeyGuard::default();
    g.open(at(0));
    assert_eq!(g.on_key(at(500), ""), KeyVerdict::Apply, "the first digit looks harmless");
    assert_eq!(g.on_key(at(505), "4"), KeyVerdict::Revert(String::new()), "burst recognised: the input is restored");
    assert_eq!(g.on_key(at(510), ""), KeyVerdict::Ignore);
    assert_eq!(g.on_key(at(515), ""), KeyVerdict::Ignore);
    assert!(!g.confirm_allowed(at(520)), "the scanner's Enter does not commit");
    // after the scanner is done a human can continue normally
    assert_eq!(g.on_key(at(900), ""), KeyVerdict::Apply);

    // the Enter of the scan that opened the dialog is swallowed
    let mut g = KeyGuard::default();
    g.open(at(1000));
    assert!(!g.confirm_allowed(at(1010)));
    assert!(g.confirm_allowed(at(1100)));
}
