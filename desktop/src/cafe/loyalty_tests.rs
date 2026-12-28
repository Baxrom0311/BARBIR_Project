//! Loyalty / cashback: earn and spend math, the cap, checkout as a discount, same-transaction outbox, refund
//! reversal, pulled entries applied once, receipt lines, shop / switch-off inertness.
use super::*;
use crate::cafe::features::CafeFeatures;
use crate::cafe::orders::CafeOrderMeta;
use crate::db::products::UpsertProductInput;
use crate::db::remote::{RemoteEvent, RemoteOutcome};
use crate::db::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod, PaymentSplit, SaleRecord};
use crate::db::{Database, DbError};
use crate::hardware::receipt_config::ReceiptConfig;
use crate::hardware::text_enc::TextEnc;

const PHONE: &str = "+998 90 123 45 67";

fn product(db: &Database, name: &str, barcode: &str, price: i64) -> String {
    db.upsert_product(UpsertProductInput {
        id: None,
        name: name.into(),
        barcode: barcode.into(),
        pack_barcode: None,
        category: "Taomlar".into(),
        pack_qty: 1,
        stock_qty: 1_000,
        min_stock_qty: 0,
        cost_price: price / 2,
        sale_price: price,
        pack_sale_price: None,
        is_marked: false,
    })
    .expect("product")
    .id
}

fn enable(db: &Database, pct: u32, min_sale: i64, share: u32) {
    let mut f = CafeFeatures::preset("fastfood");
    f.loyalty = true;
    f.loyalty_pct = pct;
    f.loyalty_min_sale = min_sale;
    f.loyalty_max_share_pct = share;
    f.save(db).expect("features");
}

fn use_(phone: &str, spend: i64) -> Option<CafeOrderMeta> {
    Some(CafeOrderMeta {
        order_type: "takeaway".into(),
        loyalty: Some(LoyaltyUse { phone: phone.into(), spend_uzs: spend }),
        ..CafeOrderMeta::default()
    })
}

fn sell_split(
    db: &Database,
    pid: &str,
    qty: i64,
    discount: i64,
    split: Option<PaymentSplit>,
    cafe: Option<CafeOrderMeta>,
) -> Result<SaleRecord, DbError> {
    let shift = db.ensure_open_shift("Ali", 0).expect("shift");
    db.complete_sale(CheckoutInput { price_list_id: String::new(),
        split,
        shift_id: shift.id,
        cashier_name: "Ali".into(),
        payment_method: PaymentMethod::Cash,
        customer_name: if split.is_some() { "Vali Aliyev".into() } else { String::new() },
        customer_phone: String::new(),
        discount_uzs: discount,
        paid_uzs: 0,
        items: vec![CheckoutItemInput { product_id: pid.into(), sold_as_pack: false, input_qty: qty, marking_code: None, variant_id: None }],
        cafe,
    })
}

fn sell(db: &Database, pid: &str, qty: i64, discount: i64, cafe: Option<CafeOrderMeta>) -> Result<SaleRecord, DbError> {
    sell_split(db, pid, qty, discount, None, cafe)
}

fn entries_count(db: &Database) -> i64 {
    db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM cafe_loyalty_entries", [], |r| r.get(0))?)).unwrap()
}

fn loyalty_events(db: &Database) -> Vec<serde_json::Value> {
    db.fetch_pending_outbox(1_000)
        .expect("outbox")
        .into_iter()
        .filter(|e| e.event_type == EVENT_TYPE)
        .map(|e| e.payload)
        .collect()
}

// ---- math ----

#[test]
fn earn_is_floored_percent_above_the_minimum() {
    assert_eq!(earn_amount(100_000, 5, 0), 5_000);
    assert_eq!(earn_amount(12_345, 5, 0), 617, "floor(617.25)");
    assert_eq!(earn_amount(19, 5, 0), 0, "less than one so'm");
    assert_eq!(earn_amount(49_999, 5, 50_000), 0, "below the minimum sale");
    assert_eq!(earn_amount(50_000, 5, 50_000), 2_500, "the minimum itself earns");
    assert_eq!(earn_amount(100_000, 0, 0), 0);
    assert_eq!(earn_amount(-5_000, 5, 0), 0);
    assert_eq!(earn_amount(i64::MAX, 20, 0), i64::MAX / 5, "no overflow");
}

#[test]
fn spend_cap_is_the_smaller_of_balance_and_share() {
    assert_eq!(spend_cap(5_000, 8_000, 50), 4_000);
    assert_eq!(spend_cap(3_000, 8_000, 50), 3_000);
    assert_eq!(spend_cap(5_000, 8_001, 50), 4_000, "floored");
    assert_eq!(spend_cap(5_000, 8_000, 100), 5_000);
    assert_eq!(spend_cap(5_000, 8_000, 0), 0);
    assert_eq!(spend_cap(-100, 8_000, 50), 0, "a negative balance spends nothing");
    assert_eq!(spend_cap(5_000, 0, 50), 0);
    assert_eq!(spend_cap(5_000, 8_000, 250), 5_000, "share above 100 % is 100 %");
}

#[test]
fn settings_only_in_cafe_with_the_switch() {
    let mut f = CafeFeatures::default();
    f.loyalty = true;
    assert!(LoyaltySettings::from_features(&f).is_none(), "shop");
    let mut ff = CafeFeatures::preset("fastfood");
    assert!(LoyaltySettings::from_features(&ff).is_none(), "switch off");
    ff.loyalty = true;
    assert_eq!(LoyaltySettings::from_features(&ff), Some(LoyaltySettings { pct: 5, min_sale: 0, max_share_pct: 50 }));
}

#[test]
fn untouched_features_json_has_no_loyalty_keys_and_bad_values_are_refused() {
    let raw = serde_json::to_string(&CafeFeatures::preset("cafe")).unwrap();
    assert!(!raw.contains("loyalty"), "{raw}");
    let mut f = CafeFeatures::preset("cafe");
    f.loyalty = true;
    let raw = serde_json::to_string(&f).unwrap();
    assert!(raw.contains("\"loyalty\":true") && !raw.contains("loyalty_pct"), "{raw}");
    let back: CafeFeatures = serde_json::from_str(&raw).unwrap();
    assert_eq!((back.loyalty_pct, back.loyalty_max_share_pct, back.loyalty_min_sale), (5, 50, 0));

    let db = Database::open_in_memory().unwrap();
    f.loyalty_pct = 21;
    assert!(f.save(&db).is_err());
    f.loyalty_pct = 5;
    f.loyalty_max_share_pct = 101;
    assert!(f.save(&db).is_err());
    f.loyalty_max_share_pct = 50;
    f.loyalty_min_sale = -1;
    assert!(f.save(&db).is_err());
}

// ---- checkout ----

#[test]
fn a_sale_earns_cashback_in_the_same_transaction_as_its_outbox() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, 5, 0, 50);
    let osh = product(&db, "Osh", "4780000000011", 50_000);
    let sale = sell(&db, &osh, 2, 0, use_("90 123 45 67", 0)).unwrap();
    assert_eq!((sale.discount_uzs, sale.total_uzs), (0, 100_000), "no bonus spent");
    let r = sale.cafe.as_ref().and_then(|o| o.loyalty.clone()).expect("loyalty receipt");
    assert_eq!(r, LoyaltyReceipt { phone: PHONE.into(), spent: 0, earned: 5_000, balance: 5_000 });
    assert_eq!(db.loyalty_balance("901234567").unwrap(), 5_000, "any phone format finds the same customer");

    let events = loyalty_events(&db);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["kind"], "earn");
    assert_eq!(events[0]["delta"], 5_000);
    assert_eq!(events[0]["sale_id"], sale.id.as_str());
    assert_eq!(events[0]["phone"], PHONE);
    assert_eq!(entries_count(&db), 1);

    // Reloaded sale (reprint) carries the same receipt lines.
    let again = db.get_sale_with_items(&sale.id).unwrap().unwrap();
    assert_eq!(again.cafe.and_then(|o| o.loyalty), Some(r));
    // The sale payload itself never carries loyalty (the ledger syncs as its own events).
    let payload = db
        .fetch_pending_outbox(100)
        .unwrap()
        .into_iter()
        .find(|e| e.event_type == "sale")
        .unwrap()
        .payload;
    assert!(!payload.to_string().contains("loyalty"), "{payload}");
}

#[test]
fn paying_with_bonus_is_a_discount_capped_by_balance_and_share() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, 5, 0, 50);
    let osh = product(&db, "Osh", "4780000000011", 50_000);
    let lavash = product(&db, "Lavash", "4780000000028", 8_000);
    sell(&db, &osh, 2, 0, use_(PHONE, 0)).unwrap(); // balance 5 000

    // Cap = min(5 000, 50 % of 8 000) = 4 000: one so'm more is refused and nothing is written.
    let before = (entries_count(&db), loyalty_events(&db).len());
    let err = sell(&db, &lavash, 1, 0, use_(PHONE, 4_001)).unwrap_err();
    assert!(err.to_string().contains("4 000"), "{err}");
    assert_eq!((entries_count(&db), loyalty_events(&db).len()), before, "rolled back with the sale");

    let sale = sell(&db, &lavash, 1, 0, use_(PHONE, 4_000)).unwrap();
    assert_eq!((sale.subtotal_uzs, sale.discount_uzs, sale.total_uzs), (8_000, 4_000, 4_000));
    assert_eq!(sale.cash_uzs, 4_000, "only real money reaches the drawer");
    let r = sale.cafe.as_ref().and_then(|o| o.loyalty.clone()).unwrap();
    // Earned on what was paid (4 000), not on the subtotal: 200.
    assert_eq!((r.spent, r.earned, r.balance), (4_000, 200, 1_200));
    assert_eq!(db.loyalty_balance(PHONE).unwrap(), 1_200);
    let kinds: Vec<String> = loyalty_events(&db).iter().map(|e| e["kind"].as_str().unwrap_or("").to_string()).collect();
    assert_eq!(kinds, vec!["earn", "spend", "earn"]);
}

#[test]
fn the_cap_uses_the_receipt_after_the_manual_discount_and_the_staff_ceiling_ignores_bonus() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, 10, 0, 50);
    let osh = product(&db, "Osh", "4780000000011", 100_000);
    sell(&db, &osh, 1, 0, use_(PHONE, 0)).unwrap(); // balance 10 000
    let lavash = product(&db, "Lavash", "4780000000028", 20_000);
    // 20 000 - 4 000 manual = 16 000 -> cap 8 000.
    assert!(sell(&db, &lavash, 1, 4_000, use_(PHONE, 8_001)).is_err());
    let sale = sell(&db, &lavash, 1, 4_000, use_(PHONE, 8_000)).unwrap();
    assert_eq!((sale.discount_uzs, sale.total_uzs), (12_000, 8_000), "manual 4 000 + bonus 8 000");
}

#[test]
fn nasiya_part_and_small_receipts_do_not_earn() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, 5, 30_000, 50);
    let osh = product(&db, "Osh", "4780000000011", 20_000);
    let small = sell(&db, &osh, 1, 0, use_(PHONE, 0)).unwrap();
    assert_eq!(small.cafe.and_then(|o| o.loyalty).map(|r| r.earned), Some(0), "below the minimum sale");
    assert_eq!(entries_count(&db), 0);

    // 60 000: 40 000 cash + 20 000 nasiya -> earns on 40 000 only.
    let split = PaymentSplit { cash_tendered: 40_000, card: 0, debt: 20_000 };
    let sale = sell_split(&db, &osh, 3, 0, Some(split), use_(PHONE, 0)).unwrap();
    assert_eq!(sale.cafe.and_then(|o| o.loyalty).map(|r| r.earned), Some(2_000));
}

#[test]
fn a_refund_reverses_both_earn_and_spend() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, 5, 0, 50);
    let osh = product(&db, "Osh", "4780000000011", 50_000);
    let lavash = product(&db, "Lavash", "4780000000028", 8_000);
    sell(&db, &osh, 2, 0, use_(PHONE, 0)).unwrap(); // +5 000
    let sale = sell(&db, &lavash, 1, 0, use_(PHONE, 4_000)).unwrap(); // -4 000 +200
    assert_eq!(db.loyalty_balance(PHONE).unwrap(), 1_200);

    db.refund_sale(&sale.id, "Ali").unwrap();
    assert_eq!(db.loyalty_balance(PHONE).unwrap(), 5_000, "spent bonus back, earned bonus gone");
    let last = loyalty_events(&db).pop().unwrap();
    assert_eq!((last["kind"].as_str(), last["delta"].as_i64(), last["sale_id"].as_str()), (Some(KIND_REFUND), Some(3_800), Some(sale.id.as_str())));
    assert!(db.refund_sale(&sale.id, "Ali").is_err(), "a receipt is refunded once");
    assert_eq!(db.loyalty_balance(PHONE).unwrap(), 5_000);
    // A second reversal of the same sale (if ever asked) writes nothing.
    db.with_conn(|c| refund_tx(c, &sale.id, &crate::db::now_iso())).unwrap();
    assert_eq!(db.loyalty_balance(PHONE).unwrap(), 5_000);
}

#[test]
fn shop_and_switch_off_are_inert() {
    let db = Database::open_in_memory().unwrap();
    let osh = product(&db, "Osh", "4780000000011", 50_000);
    // Shop: no cafe meta at all -> no entries, no events, refund is a no-op.
    let plain = sell(&db, &osh, 1, 0, None).unwrap();
    db.refund_sale(&plain.id, "Ali").unwrap();
    assert_eq!(entries_count(&db), 0);
    assert!(loyalty_events(&db).is_empty());

    // Fast-food with the switch off: a phone alone is ignored, spending is refused.
    CafeFeatures::preset("fastfood").save(&db).unwrap();
    let s = sell(&db, &osh, 1, 0, use_(PHONE, 0)).unwrap();
    assert!(s.cafe.and_then(|o| o.loyalty).is_none());
    assert!(sell(&db, &osh, 1, 0, use_(PHONE, 1_000)).is_err());
    assert_eq!(entries_count(&db), 0);
}

#[test]
fn bad_phone_or_negative_spend_is_refused() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, 5, 0, 50);
    let osh = product(&db, "Osh", "4780000000011", 50_000);
    assert!(sell(&db, &osh, 1, 0, use_("12345", 0)).is_err());
    assert!(sell(&db, &osh, 1, 0, use_(PHONE, -1)).is_err());
    assert!(sell(&db, &osh, 1, 0, use_("", 0)).is_ok(), "no phone = no loyalty");
    assert_eq!(entries_count(&db), 0);
}

// ---- sync ----

fn remote(event_id: &str, payload: serde_json::Value) -> RemoteEvent {
    RemoteEvent {
        seq: 1,
        event_id: event_id.into(),
        device_id: "kassa-b".into(),
        event_type: EVENT_TYPE.into(),
        entity_id: payload["id"].as_str().unwrap_or("").into(),
        payload,
        created_at: crate::db::now_iso(),
    }
}

#[test]
fn a_pulled_entry_is_applied_once_and_not_queued_again() {
    let db = Database::open_in_memory().unwrap();
    let payload = serde_json::json!({
        "id": "0190a0b0-0000-7000-8000-000000000001", "phone": "901234567", "delta": 7_000,
        "sale_id": "sale-on-b", "kind": "earn", "created_at": "2026-12-26T10:00:00+00:00"
    });
    let ev = remote("ev-1", payload.clone());
    assert!(matches!(db.apply_remote_event(&ev, "kassa-a").unwrap(), RemoteOutcome::Applied { .. }));
    assert!(matches!(db.apply_remote_event(&ev, "kassa-a").unwrap(), RemoteOutcome::Duplicate));
    // The same entry relayed under another event id (LAN + cloud) is still counted once.
    db.apply_remote_event(&remote("ev-2", payload), "kassa-a").unwrap();
    assert_eq!(db.loyalty_balance(PHONE).unwrap(), 7_000);
    assert!(loyalty_events(&db).is_empty(), "pulled entries are never pushed back");

    // Own events are ignored (the kassa already has them).
    let own = remote("ev-3", serde_json::json!({
        "id": "0190a0b0-0000-7000-8000-000000000002", "phone": PHONE, "delta": 1, "sale_id": "x", "kind": "earn",
        "created_at": "2026-12-26T10:00:00+00:00"
    }));
    assert!(matches!(db.apply_remote_event(&own, "kassa-b").unwrap(), RemoteOutcome::Ignored));
    assert_eq!(db.loyalty_balance(PHONE).unwrap(), 7_000);
}

#[test]
fn malformed_pulled_entries_never_block_the_cursor() {
    let db = Database::open_in_memory().unwrap();
    for (i, bad) in [
        serde_json::json!({"id": "", "phone": PHONE, "delta": 1, "kind": "earn", "created_at": ""}),
        serde_json::json!({"id": "a", "phone": "123", "delta": 1, "kind": "earn", "created_at": ""}),
        serde_json::json!({"id": "b", "phone": PHONE, "delta": -1, "kind": "earn", "created_at": ""}),
        serde_json::json!({"id": "c", "phone": PHONE, "delta": 1, "kind": "spend", "created_at": ""}),
        serde_json::json!({"id": "d", "phone": PHONE, "delta": 1, "kind": "gift", "created_at": ""}),
        serde_json::json!({"phone": PHONE}),
    ]
    .into_iter()
    .enumerate()
    {
        let out = db.apply_remote_event(&remote(&format!("bad-{i}"), bad), "kassa-a").unwrap();
        assert!(matches!(out, RemoteOutcome::Malformed(_)), "{i}: {out:?}");
    }
    assert_eq!(entries_count(&db), 0);
}

#[test]
fn balances_converge_across_two_kassas() {
    let a = Database::open_in_memory().unwrap();
    let b = Database::open_in_memory().unwrap();
    for db in [&a, &b] {
        enable(db, 5, 0, 50);
    }
    let osh_a = product(&a, "Osh", "4780000000011", 50_000);
    sell(&a, &osh_a, 2, 0, use_(PHONE, 0)).unwrap(); // +5 000 on A
    for (i, e) in a.fetch_pending_outbox(100).unwrap().into_iter().filter(|e| e.event_type == EVENT_TYPE).enumerate() {
        let ev = RemoteEvent {
            seq: i64::try_from(i).unwrap_or(0) + 1,
            event_id: e.id,
            device_id: "kassa-a".into(),
            event_type: e.event_type,
            entity_id: e.entity_id,
            payload: e.payload,
            created_at: e.created_at,
        };
        b.apply_remote_event(&ev, "kassa-b").unwrap();
    }
    assert_eq!(b.loyalty_balance(PHONE).unwrap(), 5_000, "B sees the bonus earned on A");
    let lavash_b = product(&b, "Lavash", "4780000000028", 8_000);
    let s = sell(&b, &lavash_b, 1, 0, use_(PHONE, 4_000)).unwrap();
    assert_eq!(s.total_uzs, 4_000, "and the customer can spend it on B");
}

// ---- receipt ----

#[test]
fn receipt_shows_bonus_discount_earned_and_balance_and_shop_receipt_is_unchanged() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, 5, 0, 50);
    let osh = product(&db, "Osh", "4780000000011", 50_000);
    let lavash = product(&db, "Lavash", "4780000000028", 8_000);
    sell(&db, &osh, 2, 0, use_(PHONE, 0)).unwrap();
    let sale = sell(&db, &lavash, 1, 1_000, use_(PHONE, 3_500)).unwrap();
    let cfg = ReceiptConfig { encoding: TextEnc::Translit, ..ReceiptConfig::default() };
    let text = String::from_utf8_lossy(&crate::hardware::printer::build_receipt_escpos("Kafe", "", &sale, &cfg, None)).to_string();
    for want in ["Chegirma:", "-1 000 so'm", "Bonus:", "-3 500 so'm", "Bonus +", "175 so'm", "Bonus qoldig"] {
        assert!(text.contains(want), "missing {want:?}: {text}");
    }

    let mut plain = sale.clone();
    plain.cafe = None;
    let shop = String::from_utf8_lossy(&crate::hardware::printer::build_receipt_escpos("Kafe", "", &plain, &cfg, None)).to_string();
    assert!(!shop.contains("Bonus"), "{shop}");
    assert!(shop.contains("-4 500 so'm"), "without loyalty info the whole discount is one line: {shop}");
}

// ---- restore snapshot ----

#[test]
fn restore_snapshot_brings_balances_back_idempotently_and_is_never_queued() {
    let db = Database::open_in_memory().unwrap();
    let items = vec![
        serde_json::json!({"id": "l1", "phone": "+998 90 123 45 67", "delta": 5_000, "sale_id": "sA", "kind": "earn",
            "created_at": "2026-12-26T10:00:00Z"}),
        serde_json::json!({"id": "l2", "phone": PHONE, "delta": -4_000, "sale_id": "sB", "kind": "spend",
            "created_at": "2026-12-26T11:00:00Z"}),
        serde_json::json!({"id": "l3", "phone": PHONE, "delta": 200, "sale_id": "sB", "kind": "earn",
            "created_at": "2026-12-26T11:00:00Z"}),
        // malformed: kind/sign mismatch and a bad phone are skipped, the rest still lands
        serde_json::json!({"id": "l4", "phone": PHONE, "delta": 9, "sale_id": "sC", "kind": "spend", "created_at": ""}),
        serde_json::json!({"id": "l5", "phone": "123", "delta": 9, "sale_id": "sD", "kind": "earn", "created_at": ""}),
    ];
    let first = db.import_loyalty_snapshot(&items).unwrap();
    assert_eq!(first, SnapshotImport { inserted: 3, known: 0, skipped: 2 });
    assert_eq!(db.loyalty_balance(PHONE).unwrap(), 1_200);
    // Second import (retry / second recovery) changes nothing.
    let again = db.import_loyalty_snapshot(&items).unwrap();
    assert_eq!(again, SnapshotImport { inserted: 0, known: 3, skipped: 2 });
    assert_eq!(db.loyalty_balance(PHONE).unwrap(), 1_200);
    // The same line pulled later as an event (other id spelling impossible: same sale/kind/phone) is not doubled.
    db.apply_remote_event(
        &remote("ev-late", serde_json::json!({"id": "l1-relay", "phone": PHONE, "delta": 5_000, "sale_id": "sA",
            "kind": "earn", "created_at": "2026-12-26T10:00:00Z"})),
        "kassa-a",
    )
    .unwrap();
    assert_eq!(db.loyalty_balance(PHONE).unwrap(), 1_200);
    assert!(loyalty_events(&db).is_empty(), "imported lines are never pushed back");
    // Empty section (loyalty never used): inert.
    assert_eq!(db.import_loyalty_snapshot(&[]).unwrap(), SnapshotImport::default());
}

// ---- plain kassa screen (menu tiles off) ----

#[test]
fn loyalty_works_the_same_on_the_plain_kassa_screen() {
    // The "Bonus" button is shown on both kassa screens (menu tiles and the plain barcode screen) whenever the
    // module is on in a cafe / fast-food; the rules never look at `menu_grid`.
    let mut f = CafeFeatures::preset("fastfood");
    f.loyalty = true;
    f.menu_grid = false;
    assert!(f.loyalty_on() && LoyaltySettings::from_features(&f).is_some());
    let mut shop = CafeFeatures::preset("shop");
    shop.loyalty = true;
    assert!(!shop.loyalty_on(), "never in shop mode");

    let db = Database::open_in_memory().unwrap();
    f.save(&db).expect("features");
    let osh = product(&db, "Osh", "4780000000011", 50_000);
    sell(&db, &osh, 2, 0, use_(PHONE, 0)).unwrap();
    let sale = sell(&db, &osh, 1, 0, use_(PHONE, 5_000)).unwrap();
    assert_eq!((sale.discount_uzs, sale.total_uzs), (5_000, 45_000));
}

// ---- offline double-spend guard ----

#[test]
fn offline_spendable_is_the_smaller_of_balance_and_confirmed_minus_unsynced_spends() {
    assert_eq!(offline_spendable(10_000, 10_000, 0), 10_000);
    // 4 000 earned here offline: balance 10 000, confirmed 6 000
    assert_eq!(offline_spendable(10_000, 6_000, 0), 6_000);
    // a 2 000 unsynced spend is in the balance already (8 000) and not in the confirmed 10 000
    assert_eq!(offline_spendable(8_000, 10_000, 2_000), 8_000);
    assert_eq!(offline_spendable(3_000, 1_000, 4_000), 0, "never negative");
    assert_eq!(offline_spendable(-500, 0, 0), 0);
    assert_eq!(offline_spendable(10_000, 10_000, -1), 10_000, "a bad pending sum never raises the balance");
}

/// A pulled event of another device (kind decides whether it proves a second selling kassa).
fn peer_event(db: &Database, event_id: &str, event_type: &str, device: &str) {
    let ev = RemoteEvent {
        seq: 1,
        event_id: event_id.into(),
        device_id: device.into(),
        event_type: event_type.into(),
        entity_id: event_id.into(),
        payload: serde_json::json!({}),
        created_at: crate::db::now_iso(),
    };
    db.apply_remote_event(&ev, "kassa-a").unwrap();
}

fn mark_multi_kassa(db: &Database) {
    peer_event(db, "peer-shift", "shift_open", "kassa-b");
}

fn loyalty_outbox_ids(db: &Database) -> Vec<String> {
    db.fetch_pending_outbox(1_000)
        .unwrap()
        .into_iter()
        .filter(|e| e.event_type == EVENT_TYPE)
        .map(|e| e.id)
        .collect()
}

#[test]
fn only_a_selling_peer_device_makes_the_shop_multi_kassa() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, 10, 0, 100);
    let osh = product(&db, "Osh", "4780000000011", 50_000);
    sell(&db, &osh, 2, 0, use_(PHONE, 0)).unwrap();
    // every licensed kassa has a shop token: it is NOT a multi-kassa signal
    db.set_setting(crate::db::remote::SETTING_SHOP_TOKEN, "shop-token").unwrap();
    // phone / web events (stock, catalog) and this kassa's own events do not count either
    peer_event(&db, "p1", "stock_intake", "phone-1");
    peer_event(&db, "p2", "product_upsert", "web");
    peer_event(&db, "p3", "sale", "kassa-a");
    peer_event(&db, "p4", "sale", "");
    assert_eq!(db.loyalty_balance_spendable(PHONE).unwrap(), (10_000, 10_000));
    assert_eq!(db.get_setting(SETTING_PEER_KASSA).unwrap(), None);
    // another device's sale does
    peer_event(&db, "p5", "sale", "kassa-b");
    assert_eq!(db.get_setting(SETTING_PEER_KASSA).unwrap().as_deref(), Some("kassa-b"));
    assert_eq!(db.loyalty_balance_spendable(PHONE).unwrap(), (10_000, 0));
    // the first device id is kept
    peer_event(&db, "p6", EVENT_TYPE, "kassa-c");
    assert_eq!(db.get_setting(SETTING_PEER_KASSA).unwrap().as_deref(), Some("kassa-b"));
}

#[test]
fn on_a_multi_kassa_shop_bonus_earned_offline_waits_for_the_cloud() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, 10, 0, 100);
    mark_multi_kassa(&db);
    let osh = product(&db, "Osh", "4780000000011", 50_000);
    // earn 10 000 here; the outbox row is still pending (offline)
    sell(&db, &osh, 2, 0, use_(PHONE, 0)).unwrap();
    assert_eq!(db.loyalty_balance_spendable(PHONE).unwrap(), (10_000, 0));
    let refused = sell(&db, &osh, 1, 0, use_(PHONE, 1_000));
    assert!(matches!(refused, Err(DbError::Validation(_))), "{refused:?}");

    // a line pulled from another kassa is confirmed by definition: spendable at once
    db.apply_remote_event(
        &remote("ev-b", serde_json::json!({"id": "remote-1", "phone": PHONE, "delta": 3_000, "sale_id": "sale-b",
            "kind": "earn", "created_at": "2026-12-26T10:00:00Z"})),
        "kassa-a",
    )
    .unwrap();
    assert_eq!(db.loyalty_balance_spendable(PHONE).unwrap(), (13_000, 3_000));

    // back online: the push marks the rows synced, the whole balance is spendable
    db.mark_outbox_synced(&loyalty_outbox_ids(&db)).unwrap();
    assert_eq!(db.loyalty_balance_spendable(PHONE).unwrap(), (13_000, 13_000));
    let sale = sell(&db, &osh, 1, 0, use_(PHONE, 13_000)).unwrap();
    assert_eq!(sale.discount_uzs, 13_000);
    // the new earn of that sale (10% of 37 000) is pending again; the pending 13 000 spend is already in the balance
    assert_eq!(db.loyalty_balance_spendable(PHONE).unwrap(), (3_700, 0));
}

#[test]
fn an_unsynced_spend_is_deducted_once_not_twice() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, 10, 0, 100);
    mark_multi_kassa(&db);
    db.apply_remote_event(
        &remote("ev-b", serde_json::json!({"id": "remote-1", "phone": PHONE, "delta": 20_000, "sale_id": "sale-b",
            "kind": "earn", "created_at": "2026-12-26T10:00:00Z"})),
        "kassa-a",
    )
    .unwrap();
    let osh = product(&db, "Osh", "4780000000011", 50_000);
    // spend 5 000 offline on a 50 000 receipt: +4 500 earned (pending), -5 000 spent (pending)
    sell(&db, &osh, 1, 0, use_(PHONE, 5_000)).unwrap();
    // balance 19 500; confirmed 20 000; spendable = min(19 500, 20 000 - 5 000) = 15 000
    assert_eq!(db.loyalty_balance_spendable(PHONE).unwrap(), (19_500, 15_000));
}

#[test]
fn a_server_rejected_earn_does_not_stay_unspendable_forever() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, 10, 0, 100);
    mark_multi_kassa(&db);
    let osh = product(&db, "Osh", "4780000000011", 50_000);
    sell(&db, &osh, 2, 0, use_(PHONE, 0)).unwrap();
    assert_eq!(db.loyalty_balance_spendable(PHONE).unwrap(), (10_000, 0));
    db.mark_outbox_rejected(&loyalty_outbox_ids(&db), "400 bad request").unwrap();
    assert_eq!(db.loyalty_balance_spendable(PHONE).unwrap(), (10_000, 10_000), "failed rows wait for nothing");
}

#[test]
fn a_single_kassa_spends_what_it_earned_even_without_the_cloud() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, 10, 0, 100);
    db.set_setting(crate::db::remote::SETTING_SHOP_TOKEN, "shop-token").unwrap();
    let osh = product(&db, "Osh", "4780000000011", 50_000);
    sell(&db, &osh, 2, 0, use_(PHONE, 0)).unwrap();
    assert_eq!(db.loyalty_balance_spendable(PHONE).unwrap(), (10_000, 10_000), "single kassa: plain balance");
    assert_eq!(sell(&db, &osh, 1, 0, use_(PHONE, 10_000)).unwrap().discount_uzs, 10_000);
}
