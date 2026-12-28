//! Per-cashier shifts: PIN sign-in, separate drawers, closing someone else's shift, cash operations, handover.
use super::products::UpsertProductInput;
use super::security::{PIN_GUARD, PIN_TEST_LOCK};
use super::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod, RefundSplit};
use super::staff::{OWNER_STAFF_ID, ROLE_CASHIER};
use super::*;

fn setup() -> (Database, super::staff::Staff, super::staff::Staff) {
    let db = Database::open_in_memory().unwrap();
    db.set_ombor_pin("1111").unwrap();
    let dilnoza = db.create_staff("Dilnoza", ROLE_CASHIER, "2222").unwrap();
    let jasur = db.create_staff("Jasur", ROLE_CASHIER, "3333").unwrap();
    (db, dilnoza, jasur)
}

fn product(db: &Database) -> String {
    db.upsert_product(UpsertProductInput {
        id: None,
        name: "Suv".into(),
        barcode: "4780000000099".into(),
        pack_barcode: None,
        category: "T".into(),
        pack_qty: 1,
        stock_qty: 100,
        min_stock_qty: 1,
        cost_price: 1_000,
        sale_price: 2_000,
        pack_sale_price: None,
        is_marked: false,
    })
    .unwrap()
    .id
}

fn sell_cash(db: &Database, pid: &str, shift: &Shift, name: &str, qty: i64) -> sales::SaleRecord {
    db.complete_sale(CheckoutInput { price_list_id: String::new(), cafe: None,
        split: None,
        shift_id: shift.id.clone(),
        cashier_name: name.into(),
        payment_method: PaymentMethod::Cash,
        customer_name: String::new(),
        customer_phone: String::new(),
        discount_uzs: 0,
        paid_uzs: 0,
        items: vec![CheckoutItemInput { product_id: pid.into(), sold_as_pack: false, input_qty: qty, marking_code: None, variant_id: None }],
    })
    .unwrap()
}

use super::sales::Shift;

#[test]
fn owner_pin_becomes_an_owner_staff_row_and_pins_are_unique() {
    let (db, _d, _j) = setup();
    let owner = db.get_staff(OWNER_STAFF_ID).unwrap().expect("owner row mirrors the app PIN");
    assert_eq!(owner.role, "egasi");
    // a second person cannot take an existing PIN, not even the owner's
    assert!(db.create_staff("Aziza", ROLE_CASHIER, "2222").is_err());
    assert!(db.create_staff("Aziza", ROLE_CASHIER, "1111").is_err());
    assert!(db.set_staff_pin(&_j.id, "2222").is_err());
    // and the owner cannot switch to a cashier's PIN
    assert!(db.set_ombor_pin("3333").is_err());
    // bad input is refused
    assert!(db.create_staff("Aziza", ROLE_CASHIER, "12").is_err());
    assert!(db.create_staff("Aziza", "boss", "4444").is_err());
    assert!(db.create_staff("Aziza", "egasi", "4444").is_err(), "only one owner");
}

#[test]
fn a_pin_identifies_the_person_and_wrong_pins_lock_the_screen() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    *PIN_GUARD.lock().unwrap() = (0, None);
    let (db, d, _j) = setup();
    assert_eq!(db.authenticate_pin("2222").unwrap().unwrap().id, d.id);
    assert_eq!(db.authenticate_pin("1111").unwrap().unwrap().id, OWNER_STAFF_ID);
    for _ in 0..5 {
        assert!(db.authenticate_pin("9999").unwrap().is_none());
    }
    assert!(db.pin_lock_remaining_secs() > 0);
    assert!(db.authenticate_pin("2222").unwrap().is_none(), "locked even for a right PIN");
    *PIN_GUARD.lock().unwrap() = (0, None);
    db.set_setting("pin_lock_until", "0").unwrap();
    db.set_setting("pin_fail_count", "0").unwrap();
    // a dismissed cashier can no longer sign in, and their PIN is free again
    db.set_staff_active(&d.id, false).unwrap();
    assert!(db.authenticate_pin("2222").unwrap().is_none());
    db.set_setting("pin_lock_until", "0").unwrap();
    assert!(db.create_staff("Aziza", ROLE_CASHIER, "2222").is_ok());
}

#[test]
fn every_cashier_works_in_their_own_shift_with_their_own_drawer() {
    let (db, d, j) = setup();
    let pid = product(&db);
    let sd = db.open_shift_for(&d.id, 500_000).unwrap();
    let sj = db.open_shift_for(&j.id, 200_000).unwrap();
    assert!(db.open_shift_for(&d.id, 0).is_err(), "one open shift per cashier");
    assert_eq!(db.open_shift_of(&d.id).unwrap().unwrap().id, sd.id);
    assert_eq!(db.list_open_shifts().unwrap().len(), 2);
    assert_ne!(sd.shift_number, sj.shift_number);
    assert_eq!((sd.staff_id.as_str(), sd.cashier_name.as_str()), (d.id.as_str(), "Dilnoza"));

    sell_cash(&db, &pid, &sd, "Dilnoza", 3); // 6 000
    sell_cash(&db, &pid, &sj, "Jasur", 1); // 2 000
    let (a, b) = (db.get_shift_by_id(&sd.id).unwrap().unwrap(), db.get_shift_by_id(&sj.id).unwrap().unwrap());
    assert_eq!((a.expected_cash, a.total_cash_sales, a.total_sales_count), (506_000, 6_000, 1));
    assert_eq!((b.expected_cash, b.total_cash_sales, b.total_sales_count), (202_000, 2_000, 1));
}

#[test]
fn closing_your_own_shift_needs_a_count_and_waits_for_the_owner() {
    let (db, d, _j) = setup();
    let pid = product(&db);
    let sd = db.open_shift_for(&d.id, 100_000).unwrap();
    sell_cash(&db, &pid, &sd, "Dilnoza", 5); // +10 000 -> expected 110 000
    assert!(db.close_shift_as(&sd.id, None, &d.id).is_err(), "must count the drawer");
    assert!(db.close_shift_as(&sd.id, Some(-1), &d.id).is_err());
    let closed = db.close_shift_as(&sd.id, Some(108_000), &d.id).unwrap();
    assert_eq!((closed.status.as_str(), closed.cash_diff, closed.counted), ("closed", Some(-2_000), true));
    assert_eq!((closed.close_kind.as_str(), closed.closed_by.as_str()), ("normal", "Dilnoza"));
    assert_eq!(closed.handover_status, "pending");
    assert_eq!(db.pending_handovers().unwrap().len(), 1);
    // the cashier is free to open a new shift afterwards
    assert!(db.open_shift_for(&d.id, 108_000).is_ok());

    // only the owner accepts, once; afterwards the shift is final
    assert!(db.accept_handover(&sd.id, 108_000, &d.id).is_err());
    let acc = db.accept_handover(&sd.id, 107_500, OWNER_STAFF_ID).unwrap();
    assert_eq!((acc.handover_status.as_str(), acc.handover_cash), ("accepted", Some(107_500)));
    assert!(db.accept_handover(&sd.id, 108_000, OWNER_STAFF_ID).is_err());
    assert!(db.pending_handovers().unwrap().is_empty());
    assert!(db.record_cash_op(&sd.id, "out", 1, "x", "", "x").is_err(), "closed shifts do not move cash");
}

#[test]
fn another_cashier_can_close_a_forgotten_shift_but_it_stays_uncounted() {
    let (db, d, j) = setup();
    let sj = db.open_shift_for(&j.id, 50_000).unwrap();
    // Dilnoza closes Jasur's shift without counting
    let closed = db.close_shift_as(&sj.id, None, &d.id).unwrap();
    assert_eq!((closed.close_kind.as_str(), closed.closed_by.as_str()), ("by_other", "Dilnoza"));
    assert_eq!((closed.counted, closed.cash_diff, closed.actual_cash), (false, Some(0), Some(50_000)));
    assert_eq!(closed.cashier_name, "Jasur");
    // and the owner can do the same: it is recorded as forced
    let sj2 = db.open_shift_for(&j.id, 10_000).unwrap();
    let forced = db.close_shift_as(&sj2.id, Some(9_000), OWNER_STAFF_ID).unwrap();
    assert_eq!((forced.close_kind.as_str(), forced.counted, forced.cash_diff), ("forced", true, Some(-1_000)));
}

#[test]
fn stale_shifts_are_found_by_age() {
    let (db, d, j) = setup();
    let sd = db.open_shift_for(&d.id, 0).unwrap();
    let sj = db.open_shift_for(&j.id, 0).unwrap();
    assert!(db.stale_open_shifts(14).unwrap().is_empty());
    let old = (chrono::Utc::now() - chrono::Duration::hours(30)).to_rfc3339();
    db.with_conn(|c| Ok(c.execute("UPDATE shifts SET opened_at = ?1 WHERE id = ?2", params![old, sj.id])?)).unwrap();
    let stale = db.stale_open_shifts(14).unwrap();
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].id, sj.id);
    assert_ne!(stale[0].id, sd.id);
}

#[test]
fn cash_out_in_and_transfers_keep_both_drawers_straight() {
    let (db, d, j) = setup();
    let sd = db.open_shift_for(&d.id, 100_000).unwrap();
    let sj = db.open_shift_for(&j.id, 20_000).unwrap();
    db.record_cash_op(&sd.id, "out", 30_000, "Inkassatsiya", "", "Dilnoza").unwrap();
    assert_eq!(db.get_shift_by_id(&sd.id).unwrap().unwrap().expected_cash, 70_000);
    assert!(db.record_cash_op(&sd.id, "out", 70_001, "x", "", "Dilnoza").is_err(), "cannot take more than the drawer holds");
    assert!(db.record_cash_op(&sd.id, "out", 0, "x", "", "Dilnoza").is_err());
    assert!(db.record_cash_op(&sd.id, "steal", 1, "x", "", "Dilnoza").is_err());
    db.record_cash_op(&sd.id, "in", 5_000, "Mayda pul", "", "Dilnoza").unwrap();

    db.transfer_cash(&sd.id, &sj.id, 50_000, "Mayda pul", "Dilnoza").unwrap();
    let (a, b) = (db.get_shift_by_id(&sd.id).unwrap().unwrap(), db.get_shift_by_id(&sj.id).unwrap().unwrap());
    assert_eq!((a.expected_cash, b.expected_cash), (25_000, 70_000));
    // all-or-nothing: too much, same shift, closed shift
    assert!(db.transfer_cash(&sd.id, &sj.id, 25_001, "x", "D").is_err());
    assert!(db.transfer_cash(&sd.id, &sd.id, 1, "x", "D").is_err());
    db.close_shift_as(&sj.id, Some(70_000), &j.id).unwrap();
    assert!(db.transfer_cash(&sd.id, &sj.id, 1, "x", "D").is_err());
    assert_eq!(db.get_shift_by_id(&sd.id).unwrap().unwrap().expected_cash, 25_000, "failed transfer changed nothing");

    let ops = db.list_cash_ops(&sd.id).unwrap();
    assert_eq!(ops.iter().map(|o| o.kind.as_str()).collect::<Vec<_>>(), ["out", "in", "transfer_out"]);
    let into = db.list_cash_ops(&sj.id).unwrap();
    assert_eq!((into[0].kind.as_str(), into[0].counterpart_shift_id.as_deref()), ("transfer_in", Some(sd.id.as_str())));
}

#[test]
fn a_refund_is_paid_from_the_drawer_of_whoever_handles_it() {
    let (db, d, j) = setup();
    let pid = product(&db);
    let sd = db.open_shift_for(&d.id, 100_000).unwrap();
    let sj = db.open_shift_for(&j.id, 100_000).unwrap();
    let sale = sell_cash(&db, &pid, &sd, "Dilnoza", 5); // 10 000, sold in Dilnoza's shift
    let rf = db
        .refund_sale_in_shift(&sale.id, "Jasur", Some(RefundSplit { cash: 10_000, card: 0, debt: 0 }), Some(&sj.id))
        .unwrap();
    assert_eq!(rf.shift_id, sj.id);
    let (a, b) = (db.get_shift_by_id(&sd.id).unwrap().unwrap(), db.get_shift_by_id(&sj.id).unwrap().unwrap());
    assert_eq!(a.expected_cash, 110_000, "the sale stays in the seller's shift");
    assert_eq!(b.expected_cash, 90_000, "the refund leaves the refunding cashier's drawer");
    assert_eq!(b.total_refunds, 10_000);
}

#[test]
fn old_databases_and_the_wipe_keep_working() {
    let (db, d, _j) = setup();
    let sd = db.open_shift_for(&d.id, 1_000).unwrap();
    db.record_cash_op(&sd.id, "in", 500, "x", "", "D").unwrap();
    // the legacy single-shift API still works for shifts without an owner
    let legacy = db.close_shift(&sd.id, 1_500).unwrap();
    assert_eq!(legacy.cash_diff, Some(0));
    db.reset_all_business_data(None).expect("wipe must not trip over cash_ops / staff");
    assert!(db.list_cash_ops(&sd.id).unwrap().is_empty());
    assert!(db.get_staff(&d.id).unwrap().is_some(), "accounts survive a data wipe");
}

// ---------------------------------------------------------------- sync events

fn outbox_types(db: &Database) -> Vec<String> {
    db.with_conn(|c| {
        let mut st = c.prepare("SELECT event_type FROM sync_outbox ORDER BY rowid")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .unwrap()
}

fn remote(seq: i64, id: &str, kind: &str, payload: serde_json::Value) -> super::remote::RemoteEvent {
    super::remote::RemoteEvent {
        seq,
        event_id: id.into(),
        device_id: "other-kassa".into(),
        event_type: kind.into(),
        entity_id: String::new(),
        payload,
        created_at: now_iso(),
    }
}

#[test]
fn every_staff_shift_and_cash_change_is_queued_for_the_server() {
    let (db, d, j) = setup();
    db.set_staff_pin(&d.id, "4444").unwrap();
    db.set_staff_active(&j.id, false).unwrap();
    let sd = db.open_shift_for(&d.id, 1_000).unwrap();
    db.record_cash_op(&sd.id, "in", 500, "x", "", "D").unwrap();
    db.close_shift_as(&sd.id, Some(1_500), &d.id).unwrap();
    db.accept_handover(&sd.id, 1_500, OWNER_STAFF_ID).unwrap();
    let t = outbox_types(&db);
    let count = |k: &str| t.iter().filter(|x| x.as_str() == k).count();
    assert_eq!(count("staff_upsert"), 1 + 2 + 1 + 1, "owner + two created + pin change + deactivation");
    assert_eq!((count("shift_open"), count("cash_op"), count("shift_close"), count("handover_accept")), (1, 1, 1, 1));
    // the owner row is not re-queued on every start
    db.sync_owner_staff().unwrap();
    assert_eq!(outbox_types(&db).iter().filter(|x| x.as_str() == "staff_upsert").count(), 5);
    // and a payload never carries a plain PIN
    let payloads: Vec<String> = db
        .with_conn(|c| {
            let mut st = c.prepare("SELECT payload FROM sync_outbox WHERE event_type = 'staff_upsert'")?;
            let rows = st.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .unwrap();
    assert!(payloads.iter().all(|p| p.contains("pbkdf2-sha256$") && !p.contains("\"2222\"") && !p.contains("\"4444\"")));
}

#[test]
fn staff_from_another_kassa_can_sign_in_here_and_stale_updates_are_ignored() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    *PIN_GUARD.lock().unwrap() = (0, None);
    let (kassa1, d, _j) = setup();
    let hash: String = kassa1
        .with_conn(|c| Ok(c.query_row("SELECT pin_hash FROM staff WHERE id = ?1", params![d.id], |r| r.get(0))?))
        .unwrap();
    let kassa2 = Database::open_in_memory().unwrap();
    let payload = |name: &str, active: bool, at: &str| {
        serde_json::json!({"id": d.id, "full_name": name, "role": "kassir", "pin_hash": hash, "active": active, "updated_at": at})
    };
    let out = kassa2.apply_remote_event(&remote(1, "e1", "staff_upsert", payload("Dilnoza", true, "2026-12-20T10:00:00Z")), "me").unwrap();
    assert!(matches!(out, super::remote::RemoteOutcome::Applied { .. }));
    assert_eq!(kassa2.authenticate_pin("2222").unwrap().unwrap().full_name, "Dilnoza");
    // an older edit does not undo a newer one
    kassa2.apply_remote_event(&remote(2, "e2", "staff_upsert", payload("Dilnoza K.", false, "2026-12-20T12:00:00Z")), "me").unwrap();
    let out = kassa2.apply_remote_event(&remote(3, "e3", "staff_upsert", payload("Eski", true, "2026-12-20T11:00:00Z")), "me").unwrap();
    assert_eq!(out, super::remote::RemoteOutcome::Ignored);
    assert!(kassa2.authenticate_pin("2222").unwrap().is_none(), "deactivated by the newer event");
    // garbage never gets in and never blocks the cursor
    let bad = serde_json::json!({"id": "x", "full_name": "Y", "role": "kassir", "pin_hash": "1234", "updated_at": "2026-12-20T10:00:00Z"});
    assert!(matches!(
        kassa2.apply_remote_event(&remote(4, "e4", "staff_upsert", bad), "me").unwrap(),
        super::remote::RemoteOutcome::Malformed(_)
    ));
    assert!(kassa2.get_staff("x").unwrap().is_none());
}

#[test]
fn a_remote_event_never_replaces_the_owner_pin_of_a_kassa_that_has_one() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    *PIN_GUARD.lock().unwrap() = (0, None);
    let (a, d, _j) = setup();
    let b = Database::open_in_memory().unwrap();
    b.set_ombor_pin("1111").unwrap();
    a.set_ombor_pin("5555").unwrap();
    let (hash, name, at): (String, String, String) = a
        .with_conn(|c| {
            Ok(c.query_row("SELECT pin_hash, full_name, updated_at FROM staff WHERE id = 'owner'", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?)
        })
        .unwrap();
    let payload = serde_json::json!({"id": "owner", "full_name": name, "role": "egasi", "pin_hash": hash, "active": true, "updated_at": at});
    b.apply_remote_event(&remote(1, "o1", "staff_upsert", payload.clone()), "me").unwrap();
    assert!(!b.verify_ombor_pin("5555").unwrap(), "a remote event cannot take over the owner PIN");
    assert!(b.verify_ombor_pin("1111").unwrap());
    assert_eq!(b.authenticate_pin("1111").unwrap().unwrap().id, OWNER_STAFF_ID);
    // nor deactivate the owner
    let mut off = payload.clone();
    off["active"] = false.into();
    off["updated_at"] = "2099-01-01T00:00:00Z".into();
    b.apply_remote_event(&remote(2, "o2", "staff_upsert", off), "me").unwrap();
    assert!(b.get_staff(OWNER_STAFF_ID).unwrap().unwrap().active);
    // no second owner can be created, and a cashier cannot be promoted to owner
    let evil = serde_json::json!({"id": "evil", "full_name": "X", "role": "egasi", "pin_hash": hash, "active": true, "updated_at": "2099-01-01T00:00:00Z"});
    assert_eq!(b.apply_remote_event(&remote(3, "o3", "staff_upsert", evil), "me").unwrap(), super::remote::RemoteOutcome::Ignored);
    assert!(b.get_staff("evil").unwrap().is_none());
    let promote = serde_json::json!({"id": d.id, "full_name": "D", "role": "egasi", "pin_hash": hash, "active": true, "updated_at": "2099-01-01T00:00:00Z"});
    b.apply_remote_event(&remote(4, "o4", "staff_upsert", promote), "me").unwrap();
    assert!(b.get_staff(&d.id).unwrap().is_none());
}

#[test]
fn a_fresh_kassa_without_an_owner_pin_takes_the_first_owner_hash() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    *PIN_GUARD.lock().unwrap() = (0, None);
    let (a, _d, _j) = setup();
    let (hash, name, at): (String, String, String) = a
        .with_conn(|c| {
            Ok(c.query_row("SELECT pin_hash, full_name, updated_at FROM staff WHERE id = 'owner'", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?)
        })
        .unwrap();
    let fresh = Database::open_in_memory().unwrap();
    let payload = serde_json::json!({"id": "owner", "full_name": name, "role": "egasi", "pin_hash": hash, "active": true, "updated_at": at});
    fresh.apply_remote_event(&remote(1, "f1", "staff_upsert", payload), "me").unwrap();
    assert!(fresh.verify_ombor_pin("1111").unwrap(), "a kassa joining the shop gets the owner PIN once");
}

#[test]
fn handover_accepted_on_the_phone_is_applied_once() {
    let (db, d, _j) = setup();
    let sd = db.open_shift_for(&d.id, 100).unwrap();
    db.close_shift_as(&sd.id, Some(100), &d.id).unwrap();
    let ev = |seq: i64, id: &str, cash: i64| {
        remote(seq, id, "handover_accept", serde_json::json!({"shift_id": sd.id, "received_cash": cash, "accepted_by": "baxrom", "accepted_at": "2026-12-20T18:00:00Z", "source": "mobile"}))
    };
    assert!(matches!(db.apply_remote_event(&ev(1, "h1", 100), "me").unwrap(), super::remote::RemoteOutcome::Applied { .. }));
    let s = db.get_shift_by_id(&sd.id).unwrap().unwrap();
    assert_eq!((s.handover_status.as_str(), s.handover_cash), ("accepted", Some(100)));
    // a second (different) acceptance cannot rewrite it
    db.apply_remote_event(&ev(2, "h2", 999), "me").unwrap();
    assert_eq!(db.get_shift_by_id(&sd.id).unwrap().unwrap().handover_cash, Some(100));
    assert!(db.accept_handover(&sd.id, 5, OWNER_STAFF_ID).is_err());
}

#[test]
fn held_receipts_survive_and_block_closing_the_shift() {
    let (db, d, j) = setup();
    let sd = db.open_shift_for(&d.id, 1_000).unwrap();
    let line = |id: &str, q: i64| super::staff::HeldLine { product_id: id.into(), qty: q, ..Default::default() };
    db.save_held_carts(&sd.id, &[vec![line("a", 2)], vec![], vec![line("b", 1), line("c", 5)]]).unwrap();
    let back = db.load_held_carts(&sd.id).unwrap();
    assert_eq!(back.len(), 2, "empty receipts are not stored");
    assert_eq!(back[1][1], line("c", 5));
    // nobody can close a shift that still has receipts on hold...
    assert!(db.close_shift_as(&sd.id, Some(1_000), &d.id).is_err());
    assert!(db.close_shift_as(&sd.id, None, &j.id).is_err(), "not even another cashier");
    // ...except the owner, who discards them
    let closed = db.close_shift_as(&sd.id, None, OWNER_STAFF_ID).unwrap();
    assert_eq!(closed.close_kind, "forced");
    assert!(db.load_held_carts(&sd.id).unwrap().is_empty());
    // paying / cancelling everything (an empty list) lets the cashier close normally
    let s2 = db.open_shift_for(&d.id, 0).unwrap();
    db.save_held_carts(&s2.id, &[vec![line("a", 1)]]).unwrap();
    db.save_held_carts(&s2.id, &[vec![]]).unwrap();
    assert!(db.close_shift_as(&s2.id, Some(0), &d.id).is_ok());
}

#[test]
fn held_receipts_keep_cafe_notes_and_order_type_but_shop_json_is_unchanged() {
    use super::staff::HeldLine;
    // A shop line (no note, no order type) serializes exactly as before the cafe fields existed.
    let shop = HeldLine { product_id: "a".into(), sold_as_pack: true, qty: 2, marking_code: None, ..Default::default() };
    assert_eq!(
        serde_json::to_string(&shop).unwrap(),
        r#"{"product_id":"a","sold_as_pack":true,"qty":2,"marking_code":null}"#
    );
    // Files written by older builds still load.
    let old: Vec<HeldLine> = serde_json::from_str(r#"[{"product_id":"a","sold_as_pack":false,"qty":1,"marking_code":null}]"#).unwrap();
    assert_eq!(old[0].note, "");
    assert_eq!(old[0].order_type, "");

    // Cafe: per-line notes and the receipt's order type survive a save / load (an app restart).
    let (db, d, _j) = setup();
    let sd = db.open_shift_for(&d.id, 0).unwrap();
    let noted = HeldLine { product_id: "l".into(), qty: 1, note: "piyozsiz".into(), order_type: "takeaway".into(), ..Default::default() };
    let plain = HeldLine { product_id: "l".into(), qty: 1, ..Default::default() };
    let cola = HeldLine { product_id: "c".into(), qty: 1, note: "muzsiz".into(), ..Default::default() };
    db.save_held_carts(&sd.id, &[vec![noted.clone(), plain.clone()], vec![], vec![cola.clone()]]).unwrap();
    let back = db.load_held_carts(&sd.id).unwrap();
    assert_eq!(back, vec![vec![noted, plain], vec![cola]]);

    // Delivery details ride on the first line of a delivery receipt (additive JSON key).
    let delivery = crate::cafe::delivery::DeliveryInfo {
        phone: "+998 90 123 45 67".into(),
        address: "Chilonzor 9".into(),
        fee_uzs: 10_000,
        payment: "cod".into(),
        ..Default::default()
    };
    let first = HeldLine { product_id: "l".into(), qty: 1, order_type: "delivery".into(), delivery: Some(delivery), ..Default::default() };
    db.save_held_carts(&sd.id, &[vec![first.clone()]]).unwrap();
    assert_eq!(db.load_held_carts(&sd.id).unwrap(), vec![vec![first]]);
    assert!(!serde_json::to_string(&shop).unwrap().contains("delivery"), "no key without delivery");
}

#[test]
fn the_daily_journal_lists_intakes_writeoffs_and_refunds_with_who_did_them() {
    let (db, d, _j) = setup();
    let pid = product(&db);
    db.record_intake(super::intake::IntakeInput {
        supplier_id: None,
        supplier_name: "Coca-Cola".into(),
        product_id: pid.clone(),
        packs_qty: 0,
        units_qty: 10,
        entered_as_pack_cost: false,
        entered_price: 1_000,
        paid_uzs: 10_000,
        notes: String::new(),
        created_by: "baxrom".into(),
    })
    .unwrap();
    db.record_writeoff(&pid, 3, "Singan", "baxrom").unwrap();
    let sd = db.open_shift_for(&d.id, 0).unwrap();
    let sale = sell_cash(&db, &pid, &sd, "Dilnoza", 2);
    db.refund_sale_in_shift(&sale.id, "Dilnoza", None, Some(&sd.id)).unwrap();
    let from = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    let to = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    let j = db.list_journal(&from, &to, 50).unwrap();
    let kinds: Vec<i32> = j.iter().map(|e| e.kind).collect();
    assert!(kinds.contains(&0) && kinds.contains(&1) && kinds.contains(&2), "{kinds:?}");
    assert!(j.iter().any(|e| e.kind == 1 && e.who == "baxrom" && e.detail.contains("Singan")));
    assert!(j.iter().any(|e| e.kind == 2 && e.who == "Dilnoza"));
    assert!(db.list_journal(&to, &to, 50).unwrap().is_empty());
}

#[test]
fn staff_phone_and_discount_limit_are_saved_synced_and_checked() {
    use super::staff::{discount_within_limit, DEFAULT_MAX_DISCOUNT_PCT};
    let (db, d, _j) = setup();
    // a new cashier starts at 5%, the owner has no limit
    assert_eq!(db.staff_max_discount(&d.id), DEFAULT_MAX_DISCOUNT_PCT);
    assert_eq!(db.staff_max_discount(OWNER_STAFF_ID), 100);
    assert_eq!(db.staff_profile(&d.id).unwrap().0, "");
    db.update_staff_profile(&d.id, "Dilnoza Karimova", "901234567", 8).unwrap();
    assert_eq!(db.staff_profile(&d.id).unwrap(), ("+998 90 123 45 67".to_string(), 8));
    assert_eq!(db.get_staff(&d.id).unwrap().unwrap().full_name, "Dilnoza Karimova");
    assert!(db.update_staff_profile(&d.id, "Dilnoza", "12", 8).is_err());
    assert!(db.update_staff_profile(&d.id, "Dilnoza", "", 101).is_err());
    assert!(db.update_staff_profile("nope", "Dilnoza", "", 5).is_err());
    // the owner's name and phone go through the shop settings
    db.update_staff_profile(OWNER_STAFF_ID, "Baxrom Aka", "", 100).unwrap();
    assert_eq!(db.get_setting("owner_name").unwrap().as_deref(), Some("Baxrom Aka"));
    assert_eq!(db.get_staff(OWNER_STAFF_ID).unwrap().unwrap().full_name, "Baxrom Aka");
    // the outbox payload carries both new fields
    let last: String = db
        .with_conn(|c| Ok(c.query_row(
            "SELECT payload FROM sync_outbox WHERE event_type = 'staff_upsert' AND entity_id = ?1 ORDER BY rowid DESC LIMIT 1",
            [&d.id],
            |r| r.get(0),
        )?))
        .unwrap();
    assert!(last.contains("\"max_discount_pct\":8") && last.contains("+998 90 123 45 67"), "{last}");
    // the limit itself
    assert!(discount_within_limit(100_000, 5_000, 5));
    assert!(!discount_within_limit(100_000, 5_001, 5));
    assert!(!discount_within_limit(100_000, 1, 0));
    assert!(discount_within_limit(100_000, 0, 0));
    assert!(discount_within_limit(100_000, 100_000, 100));
}

#[test]
fn remote_staff_events_carry_phone_and_limit_but_old_ones_keep_the_local_values() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    *PIN_GUARD.lock().unwrap() = (0, None);
    let (kassa1, d, _j) = setup();
    let hash: String = kassa1
        .with_conn(|c| Ok(c.query_row("SELECT pin_hash FROM staff WHERE id = ?1", params![d.id], |r| r.get(0))?))
        .unwrap();
    let kassa2 = Database::open_in_memory().unwrap();
    let base = |at: &str| serde_json::json!({"id": d.id, "full_name": "Dilnoza", "role": "kassir", "pin_hash": hash, "active": true, "updated_at": at});
    let mut full = base("2026-12-20T10:00:00Z");
    full["phone"] = "+998 90 123 45 67".into();
    full["max_discount_pct"] = 12.into();
    kassa2.apply_remote_event(&remote(1, "p1", "staff_upsert", full), "me").unwrap();
    assert_eq!(kassa2.staff_profile(&d.id).unwrap(), ("+998 90 123 45 67".to_string(), 12));
    // an older app version sends neither field: nothing is lost
    kassa2.apply_remote_event(&remote(2, "p2", "staff_upsert", base("2026-12-20T11:00:00Z")), "me").unwrap();
    assert_eq!(kassa2.staff_profile(&d.id).unwrap(), ("+998 90 123 45 67".to_string(), 12));
}

#[test]
fn a_shift_remembers_the_kassa_it_ran_on_even_after_the_kassa_number_changes() {
    let (db, d, _j) = setup();
    db.set_setting("kassa_no", "2").unwrap();
    let first = db.open_shift_for(&d.id, 1_000).unwrap();
    assert_eq!(first.kassa_no, 2);
    db.close_shift_as(&first.id, Some(1_000), &d.id).unwrap();
    // the owner renumbers this kassa later: old shifts keep the number they were opened under
    db.set_setting("kassa_no", "3").unwrap();
    let second = db.open_shift_for(&d.id, 1_000).unwrap();
    let list = db.list_recent_shifts(10).unwrap();
    assert_eq!(list.iter().map(|s| (s.id.as_str(), s.kassa_no)).collect::<Vec<_>>(), [(second.id.as_str(), 3), (first.id.as_str(), 2)]);
    // closing never rewrites it, and the queued events carry the stored number
    let closed = db.close_shift_as(&second.id, Some(1_000), &d.id).unwrap();
    assert_eq!(closed.kassa_no, 3);
    let payloads: Vec<serde_json::Value> = db.with_conn(|c| {
        let mut st = c.prepare("SELECT payload FROM sync_outbox WHERE event_type = 'shift_close' ORDER BY rowid")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows.into_iter().filter_map(|p| serde_json::from_str(&p).ok()).collect())
    }).unwrap();
    assert_eq!(payloads.iter().map(|p| p["kassa_no"].as_i64().unwrap_or(-1)).collect::<Vec<_>>(), [2, 3]);
}

#[test]
fn a_cashier_login_does_not_reset_the_guess_counter_of_the_owner_pin() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    *PIN_GUARD.lock().unwrap() = (0, None);
    let (db, _d, _j) = setup();
    for _ in 0..4 {
        assert!(!db.verify_ombor_pin("0000").unwrap());
    }
    // a cashier signs in with their own PIN in between: this proves nothing about the owner-PIN guesser
    assert!(db.authenticate_pin("2222").unwrap().is_some());
    assert!(!db.verify_ombor_pin("0000").unwrap());
    assert!(db.pin_lock_remaining_secs() > 0, "the fifth wrong owner guess locks despite the login");
    *PIN_GUARD.lock().unwrap() = (0, None);
    db.set_setting("pin_lock_until", "0").unwrap();
}

#[test]
fn successful_logins_do_not_clear_failed_logins_but_the_owner_pin_does_end_guessing() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    *PIN_GUARD.lock().unwrap() = (0, None);
    let (db, _d, _j) = setup();
    for _ in 0..4 {
        assert!(db.authenticate_pin("9999").unwrap().is_none());
    }
    assert!(db.authenticate_pin("2222").unwrap().is_some());
    assert!(db.authenticate_pin("9999").unwrap().is_none());
    assert!(db.pin_lock_remaining_secs() > 0, "login success did not reset the counter");
    *PIN_GUARD.lock().unwrap() = (0, None);
    db.set_setting("pin_lock_until", "0").unwrap();
    // the single owner PIN: a correct entry ends the guessing
    for _ in 0..3 {
        assert!(!db.verify_ombor_pin("0000").unwrap());
    }
    assert!(db.verify_ombor_pin("1111").unwrap());
    for _ in 0..4 {
        assert!(!db.verify_ombor_pin("0000").unwrap());
    }
    assert_eq!(db.pin_lock_remaining_secs(), 0);
    // failures age out: an old count is not held against the person
    db.set_setting("pin_fail_count_login", "4").unwrap();
    db.set_setting("pin_fail_at_login", "1").unwrap();
    assert!(db.authenticate_pin("9999").unwrap().is_none());
    assert_eq!(db.pin_lock_remaining_secs(), 0);
    *PIN_GUARD.lock().unwrap() = (0, None);
}

fn sell_with_discount(db: &Database, pid: &str, shift: &Shift, discount: i64) -> Result<sales::SaleRecord, DbError> {
    db.complete_sale(CheckoutInput { price_list_id: String::new(),
        split: None,
        shift_id: shift.id.clone(),
        cashier_name: "Dilnoza".into(),
        payment_method: PaymentMethod::Cash,
        customer_name: String::new(),
        customer_phone: String::new(),
        discount_uzs: discount,
        paid_uzs: 0,
        items: vec![CheckoutItemInput { product_id: pid.into(), sold_as_pack: false, input_qty: 10, marking_code: None, variant_id: None }],
        cafe: None,
    })
}

#[test]
fn the_discount_ceiling_is_enforced_inside_complete_sale() {
    let (db, d, _j) = setup();
    let pid = product(&db);
    let sd = db.open_shift_for(&d.id, 0).unwrap();
    // 10 x 2 000 = 20 000; a new cashier may give 5% = 1 000
    assert!(sell_with_discount(&db, &pid, &sd, 1_001).is_err());
    assert!(sell_with_discount(&db, &pid, &sd, 1_000).is_ok());
    // the owner's own limit is 100%
    db.update_staff_profile(&d.id, "Dilnoza", "", 0).unwrap();
    assert!(sell_with_discount(&db, &pid, &sd, 1).is_err(), "limit 0 = no discount at all");
    db.update_staff_profile(&d.id, "Dilnoza", "", 100).unwrap();
    assert!(sell_with_discount(&db, &pid, &sd, 5_000).is_ok());
}

#[test]
fn a_remote_cashier_without_a_discount_field_gets_the_cashier_default() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    *PIN_GUARD.lock().unwrap() = (0, None);
    let (kassa1, d, _j) = setup();
    let hash: String = kassa1
        .with_conn(|c| Ok(c.query_row("SELECT pin_hash FROM staff WHERE id = ?1", params![d.id], |r| r.get(0))?))
        .unwrap();
    let kassa2 = Database::open_in_memory().unwrap();
    let old = serde_json::json!({"id": d.id, "full_name": "Dilnoza", "role": "kassir", "pin_hash": hash, "active": true, "updated_at": "2026-12-20T10:00:00Z"});
    kassa2.apply_remote_event(&remote(1, "dd1", "staff_upsert", old), "me").unwrap();
    assert_eq!(kassa2.staff_max_discount(&d.id), super::staff::DEFAULT_MAX_DISCOUNT_PCT);
}

fn last_sale_payload(db: &Database, sale_id: &str) -> String {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT payload FROM sync_outbox WHERE event_type = 'sale' AND entity_id = ?1",
            [sale_id],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

#[test]
fn a_refund_remembers_the_owner_who_approved_it() {
    let (db, d, _j) = setup();
    let pid = product(&db);
    let sd = db.open_shift_for(&d.id, 100_000).unwrap();
    let s1 = sell_cash(&db, &pid, &sd, "Dilnoza", 5);
    let s2 = sell_cash(&db, &pid, &sd, "Dilnoza", 5);
    let r1 = db.refund_sale_approved(&s1.id, "Dilnoza", None, Some(&sd.id), Some("Baxrom Aka")).unwrap();
    let stored: String = db
        .with_conn(|c| Ok(c.query_row("SELECT approved_by FROM sales WHERE id = ?1", [&r1.id], |r| r.get(0))?))
        .unwrap();
    assert_eq!(stored, "Baxrom Aka");
    assert!(last_sale_payload(&db, &r1.id).contains("\"approved_by\":\"Baxrom Aka\""));
    // without an approver the payload has no such key (old readers see exactly what they used to)
    let r2 = db.refund_sale_in_shift(&s2.id, "Dilnoza", None, Some(&sd.id)).unwrap();
    assert!(!last_sale_payload(&db, &r2.id).contains("approved_by"));
}

#[test]
fn a_huge_cash_out_needs_the_owner() {
    let (db, d, _j) = setup();
    let sd = db.open_shift_for(&d.id, 100_000_000).unwrap();
    assert_eq!(db.cashop_owner_limit(), super::staff::DEFAULT_CASHOP_OWNER_LIMIT_UZS);
    assert!(db.record_cash_op_approved(&sd.id, "out", 60_000_000, "Inkassatsiya", "", "Dilnoza", None).is_err());
    assert!(db.record_cash_op_approved(&sd.id, "out", 1_000_000, "Inkassatsiya", "", "Dilnoza", None).is_ok());
    let op = db
        .record_cash_op_approved(&sd.id, "out", 60_000_000, "Inkassatsiya", "bank", "Dilnoza", Some("Baxrom Aka"))
        .unwrap();
    assert!(op.note.contains("Baxrom Aka") && op.note.contains("bank"), "{}", op.note);
    // the owner can move the limit (0 = off) through the setting
    db.set_setting("cashop_owner_limit_uzs", "1000").unwrap();
    assert!(db.record_cash_op_approved(&sd.id, "in", 5_000, "Mayda pul", "", "Dilnoza", None).is_err());
    db.set_setting("cashop_owner_limit_uzs", "0").unwrap();
    assert!(db.record_cash_op_approved(&sd.id, "in", 5_000, "Mayda pul", "", "Dilnoza", None).is_ok());
}

#[test]
fn the_cash_operation_limit_decision_is_exact() {
    use super::staff::cashop_needs_owner;
    let limit = super::staff::DEFAULT_CASHOP_OWNER_LIMIT_UZS;
    assert!(!cashop_needs_owner(limit, limit), "exactly the limit is still the cashier's");
    assert!(cashop_needs_owner(limit, limit + 1));
    assert!(!cashop_needs_owner(limit, 1_000));
    assert!(!cashop_needs_owner(0, i64::MAX), "limit 0 = off");
}

#[test]
fn forgotten_pin_recovery_also_needs_the_owner_phone() {
    let db = Database::open_in_memory().unwrap();
    // first activation: nothing stored yet, nothing to compare
    assert!(db.owner_phone_matches("+998 90 111 22 33"));
    db.set_setting("shop_activated", "true").unwrap();
    db.set_setting("owner_phone", "+998 90 123 45 67").unwrap();
    assert!(db.owner_phone_matches("+998901234567"));
    assert!(!db.owner_phone_matches("+998 90 999 99 99"));
    // an activated shop without any stored phone cannot be locked out by this check
    db.set_setting("owner_phone", "").unwrap();
    assert!(db.owner_phone_matches("+998 90 999 99 99"));
}
