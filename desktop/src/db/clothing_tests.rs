//! Clothing modules: variant stock (sale, refund, intake, sync), exchanges and seasonal discounts at checkout.
use super::discounts::DiscountRule;
use super::products::UpsertProductInput;
use super::remote::{RemoteEvent, RemoteOutcome};
use super::sales::{exchange_difference, prorated_refund, CheckoutInput, CheckoutItemInput, ExchangeInput, PaymentMethod};
use super::*;

fn shirt(db: &Database, barcode: &str, category: &str) -> String {
    db.upsert_product(UpsertProductInput {
        id: None,
        name: "Ko'ylak".into(),
        barcode: barcode.into(),
        pack_barcode: None,
        category: category.into(),
        pack_qty: 1,
        stock_qty: 0,
        min_stock_qty: 0,
        cost_price: 60_000,
        sale_price: 120_000,
        pack_sale_price: None,
        is_marked: false,
    })
    .unwrap()
    .id
}

fn clothing_shop(db: &Database) {
    crate::modules::BusinessModules { business_type: "clothing".into(), ..Default::default() }.save(db).unwrap();
}

fn item(pid: &str, variant: Option<&str>, qty: i64) -> CheckoutItemInput {
    CheckoutItemInput {
        product_id: pid.into(),
        sold_as_pack: false,
        input_qty: qty,
        marking_code: None,
        variant_id: variant.map(str::to_string),
    }
}

fn sell(db: &Database, shift: &str, items: Vec<CheckoutItemInput>) -> Result<sales::SaleRecord, DbError> {
    sell_at(db, shift, "", items)
}

/// A sale rung up at wholesale price list `list` ("" = Chakana).
fn sell_at(db: &Database, shift: &str, list: &str, items: Vec<CheckoutItemInput>) -> Result<sales::SaleRecord, DbError> {
    db.complete_sale(CheckoutInput {
        price_list_id: list.into(),
        split: None,
        shift_id: shift.into(),
        cashier_name: "Dilnoza".into(),
        payment_method: PaymentMethod::Cash,
        customer_name: String::new(),
        customer_phone: String::new(),
        discount_uzs: 0,
        paid_uzs: 0,
        items,
        cafe: None,
    })
}

fn variant_stock(db: &Database, id: &str) -> i64 {
    db.get_variant(id).unwrap().unwrap().stock_qty
}

fn product_stock(db: &Database, id: &str) -> i64 {
    db.get_product_by_id(id).unwrap().stock_qty
}

fn outbox(db: &Database, kind: &str) -> Vec<serde_json::Value> {
    db.fetch_pending_outbox(1_000).unwrap().into_iter().filter(|e| e.event_type == kind).map(|e| e.payload).collect()
}

fn remote(kind: &str, payload: serde_json::Value) -> RemoteEvent {
    RemoteEvent {
        seq: 0,
        event_id: new_id(),
        device_id: "kassa-2".into(),
        event_type: kind.into(),
        entity_id: String::new(),
        payload,
        created_at: now_iso(),
    }
}

/// (product id, M·Qora id, L·Qora id) with 5 + 3 dona received.
fn stocked(db: &Database) -> (String, String, String) {
    let pid = shirt(db, "4780000100001", "Ko'ylaklar");
    let n = db.generate_variants(&pid, &["M".into(), "L".into()], &["Qora".into()]).unwrap();
    assert_eq!(n, 2);
    let vs = db.list_variants(&pid, false).unwrap();
    let (m, l) = (vs[0].id.clone(), vs[1].id.clone());
    assert_eq!((vs[0].short_label(), vs[1].short_label()), ("M · Qora".to_string(), "L · Qora".to_string()));
    db.record_variant_intake(&m, 5, 60_000, "", "Egasi").unwrap();
    db.record_variant_intake(&l, 3, 60_000, "", "Egasi").unwrap();
    (pid, m, l)
}

#[test]
fn variants_have_their_own_stock_barcode_and_price() {
    let db = Database::open_in_memory().unwrap();
    let (pid, m, l) = stocked(&db);
    assert_eq!((variant_stock(&db, &m), variant_stock(&db, &l), product_stock(&db, &pid)), (5, 3, 8));
    // generating the same grid again creates nothing; a new color adds two
    assert_eq!(db.generate_variants(&pid, &["M".into(), "L".into()], &["qora".into()]).unwrap(), 0);
    assert_eq!(db.generate_variants(&pid, &["M".into(), "L".into()], &["Qora".into(), "Oq".into()]).unwrap(), 2);
    // own barcode + price override; a barcode of another product is refused
    let v = db.update_variant(&m, "2900000000017", Some(130_000), true).unwrap();
    assert_eq!(v.barcode, "2900000000017");
    assert!(db.update_variant(&l, "4780000100001", None, true).is_err(), "the product's own barcode");
    let (p, found) = db.variant_by_barcode("2900000000017").unwrap().unwrap();
    assert_eq!((p.id.as_str(), found.id.as_str()), (pid.as_str(), m.as_str()));
    let line = db.get_line_product(&pid, Some(&m)).unwrap();
    assert_eq!((line.name.as_str(), line.sale_price, line.stock_qty, line.pack_qty), ("Ko'ylak · M · Qora", 130_000, 5, 1));
    // every change queued for the cloud, stock never in a way a receiver applies
    let ups = outbox(&db, "product_variant_upsert");
    assert!(ups.len() >= 5);
    let intakes = outbox(&db, "stock_intake");
    assert_eq!(intakes.len(), 2);
    assert_eq!(intakes[0]["variant_id"], serde_json::json!(m));
    assert_eq!(intakes[0]["product_name"], "Ko'ylak · M · Qora");
}

#[test]
fn a_variant_sale_moves_the_variant_and_the_product_and_a_refund_puts_it_back() {
    let db = Database::open_in_memory().unwrap();
    let shift = db.ensure_open_shift("Dilnoza", 0).unwrap();
    let (pid, m, l) = stocked(&db);
    db.update_variant(&m, "", Some(130_000), true).unwrap();
    let sale = sell(&db, &shift.id, vec![item(&pid, Some(&m), 2), item(&pid, Some(&l), 1)]).unwrap();
    assert_eq!(sale.total_uzs, 2 * 130_000 + 120_000);
    assert_eq!(sale.items[0].product_name, "Ko'ylak · M · Qora");
    assert_eq!(sale.items[0].extra.variant_label, "M · Qora");
    assert_eq!((variant_stock(&db, &m), variant_stock(&db, &l), product_stock(&db, &pid)), (3, 2, 5));
    // the payload carries the variant (receivers move the same variant)
    let payload = outbox(&db, "sale").pop().unwrap();
    assert_eq!(payload["items"][0]["variant_id"], serde_json::json!(m));
    assert!(payload.get("exchange_id").is_none(), "an ordinary sale has no exchange id");
    // more than the variant has: refused without the owner
    assert!(sell(&db, &shift.id, vec![item(&pid, Some(&l), 3)]).is_err());
    // a variant of another product is refused
    let other = shirt(&db, "4780000100002", "Shimlar");
    assert!(sell(&db, &shift.id, vec![item(&other, Some(&m), 1)]).is_err());

    db.refund_sale(&sale.id, "Dilnoza").unwrap();
    assert_eq!((variant_stock(&db, &m), variant_stock(&db, &l), product_stock(&db, &pid)), (5, 3, 8));
    let again = db.get_sale_with_items(&sale.id).unwrap().unwrap();
    assert_eq!(again.items[0].extra.variant_id.as_deref(), Some(m.as_str()));
}

#[test]
fn variants_from_another_kassa_never_bring_stock_and_their_sales_move_it() {
    let db = Database::open_in_memory().unwrap();
    let pid = shirt(&db, "4780000100003", "Ko'ylaklar");
    let vid = new_id();
    let up = |ts: &str, stock: i64| {
        serde_json::json!({"id": vid, "product_id": pid, "size": "XL", "color": "Ko'k", "barcode": "2911111111116",
            "sale_price": null, "stock_qty": stock, "is_active": true, "updated_at": ts})
    };
    let out = db.apply_remote_event(&remote("product_variant_upsert", up("2026-01-02T00:00:00Z", 40)), "me").unwrap();
    assert!(matches!(out, RemoteOutcome::Applied { .. }), "{out:?}");
    assert_eq!(variant_stock(&db, &vid), 0, "the payload's stock is never applied");
    // a stale edit is ignored
    assert_eq!(db.apply_remote_event(&remote("product_variant_upsert", up("2026-01-01T00:00:00Z", 0)), "me").unwrap(), RemoteOutcome::Ignored);
    // the other kassa's intake and sale of that variant
    let intake = serde_json::json!({"id": new_id(), "product_id": pid, "variant_id": vid, "total_base_qty": 6, "unit_cost": 50_000});
    db.apply_remote_event(&remote("stock_intake", intake), "me").unwrap();
    let sale = serde_json::json!({"id": new_id(), "is_refund": false, "items": [{"product_id": pid, "variant_id": vid, "base_qty": 2}]});
    db.apply_remote_event(&remote("sale", sale), "me").unwrap();
    assert_eq!((variant_stock(&db, &vid), product_stock(&db, &pid)), (4, 4));
    // missing ids: malformed, nothing stored
    let bad = serde_json::json!({"id": "", "product_id": pid, "updated_at": "2026-02-01T00:00:00Z"});
    assert!(matches!(db.apply_remote_event(&remote("product_variant_upsert", bad), "me").unwrap(), RemoteOutcome::Malformed(_)));
}

#[test]
fn exchange_math() {
    assert_eq!(prorated_refund(100_000, 150_000, 15_000), 90_000);
    assert_eq!(prorated_refund(100_000, 100_000, 0), 100_000);
    assert_eq!(prorated_refund(33_333, 100_000, 10_000), 29_999, "the discount share is rounded up");
    assert_eq!(prorated_refund(0, 100_000, 10_000), 0);
    assert_eq!(exchange_difference(150_000, 120_000, true), (30_000, 30_000));
    assert_eq!(exchange_difference(150_000, 120_000, false), (0, 30_000));
    assert_eq!(exchange_difference(100_000, 120_000, true), (0, -20_000), "money back is always cash");
}

#[test]
fn an_exchange_is_a_linked_refund_and_sale_in_one_transaction() {
    let db = Database::open_in_memory().unwrap();
    let shift = db.ensure_open_shift("Dilnoza", 100_000).unwrap();
    let (pid, m, l) = stocked(&db);
    let pants = shirt(&db, "4780000100004", "Shimlar");
    db.record_intake(crate::db::intake::IntakeInput {
        supplier_id: None,
        supplier_name: String::new(),
        product_id: pants.clone(),
        packs_qty: 0,
        units_qty: 4,
        entered_as_pack_cost: false,
        entered_price: 60_000,
        paid_uzs: 240_000,
        notes: String::new(),
        created_by: "Egasi".into(),
    })
    .unwrap();
    // bought M + pants; brings back M, takes L and a second pants by card
    let sale = sell(&db, &shift.id, vec![item(&pid, Some(&m), 1), item(&pants, None, 1)]).unwrap();
    let m_line = sale.items[0].id.clone();
    let before = db.get_shift_by_id(&shift.id).unwrap().unwrap();
    let res = db
        .complete_exchange(ExchangeInput {
            original_sale_id: sale.id.clone(),
            return_item_ids: vec![m_line],
            new_items: vec![item(&pid, Some(&l), 1), item(&pants, None, 1)],
            shift_id: shift.id.clone(),
            cashier_name: "Dilnoza".into(),
            pay_by_card: true,
            approved_by: Some("Egasi".into()),
            allow_oversell: false,
        })
        .unwrap();
    assert_eq!(res.difference, 240_000 - 120_000);
    assert_eq!(res.refund.total_uzs, -120_000);
    assert_eq!((res.sale.total_uzs, res.sale.card_uzs, res.sale.cash_uzs), (240_000, 120_000, 120_000));
    assert_eq!(res.refund.exchange_id.as_deref(), Some(res.exchange_id.as_str()));
    assert_eq!(res.sale.exchange_id.as_deref(), Some(res.exchange_id.as_str()));
    // stock: M back, L out, pants out once more
    assert_eq!((variant_stock(&db, &m), variant_stock(&db, &l)), (5, 2));
    assert_eq!(product_stock(&db, &pants), 2);
    // the drawer only moved by the cash part of the difference (refund -120 000 cash, sale +120 000 cash)
    let after = db.get_shift_by_id(&shift.id).unwrap().unwrap();
    assert_eq!(after.expected_cash, before.expected_cash);
    assert_eq!(after.total_card_sales - before.total_card_sales, 120_000);
    // X / Z see the exchange
    let x = db.shift_exchanges(&shift.id).unwrap();
    assert_eq!((x.count, x.returned, x.new_sales), (1, 120_000, 240_000));
    assert_eq!(db.shift_exchange_print_lines(&shift.id).len(), 5);
    // both payloads carry the exchange id; the refund names the receipt it reverses
    let sales = outbox(&db, "sale");
    let linked: Vec<_> = sales.iter().filter(|p| p["exchange_id"] == serde_json::json!(res.exchange_id)).collect();
    assert_eq!(linked.len(), 2);
    assert!(linked.iter().any(|p| p["is_refund"] == true && p["refund_of_sale_id"] == serde_json::json!(sale.id)));
    // a receipt is reversed only once
    assert!(db.refund_sale(&sale.id, "Dilnoza").is_err());
}

#[test]
fn a_failed_exchange_changes_nothing() {
    let db = Database::open_in_memory().unwrap();
    let shift = db.ensure_open_shift("Dilnoza", 0).unwrap();
    let (pid, m, l) = stocked(&db);
    let sale = sell(&db, &shift.id, vec![item(&pid, Some(&m), 1)]).unwrap();
    let pending = db.fetch_pending_outbox(1_000).unwrap().len();
    // L has 3: asking 9 without the owner fails AFTER the refund half ran in the same transaction
    let err = db.complete_exchange(ExchangeInput {
        original_sale_id: sale.id.clone(),
        return_item_ids: vec![sale.items[0].id.clone()],
        new_items: vec![item(&pid, Some(&l), 9)],
        shift_id: shift.id.clone(),
        cashier_name: "Dilnoza".into(),
        pay_by_card: false,
        approved_by: None,
        allow_oversell: false,
    });
    assert!(err.is_err());
    assert_eq!((variant_stock(&db, &m), variant_stock(&db, &l)), (4, 3));
    assert_eq!(db.fetch_pending_outbox(1_000).unwrap().len(), pending);
    assert!(!db.sale_already_refunded(&sale.id).unwrap());
    // no lines picked / no new goods
    let mut input = ExchangeInput {
        original_sale_id: sale.id.clone(),
        return_item_ids: Vec::new(),
        new_items: vec![item(&pid, Some(&l), 1)],
        shift_id: shift.id.clone(),
        cashier_name: "Dilnoza".into(),
        pay_by_card: false,
        approved_by: None,
        allow_oversell: false,
    };
    assert!(db.complete_exchange(input.clone()).is_err());
    input.return_item_ids = vec![sale.items[0].id.clone()];
    input.new_items.clear();
    assert!(db.complete_exchange(input).is_err());
}

#[test]
fn seasonal_discount_is_a_line_discount_only_with_the_module_on() {
    let db = Database::open_in_memory().unwrap();
    let shift = db.ensure_open_shift("Dilnoza", 0).unwrap();
    let (pid, m, _) = stocked(&db);
    let today = discounts::today_tashkent();
    let rule = DiscountRule {
        id: String::new(),
        name: "Yozgi".into(),
        percent: 20,
        starts_on: today.clone(),
        ends_on: today.clone(),
        scope: "category".into(),
        categories: vec!["ko'ylaklar".into()],
        product_ids: Vec::new(),
        is_active: true,
        created_at: String::new(),
        updated_at: String::new(),
    };
    let saved = db.save_discount_rule(&rule).unwrap();
    assert_eq!(outbox(&db, "discount_rule_upsert").len(), 1);

    // grocery shop (never configured): the module is off, nothing changes
    let plain = sell(&db, &shift.id, vec![item(&pid, Some(&m), 1)]).unwrap();
    assert_eq!((plain.total_uzs, plain.items[0].extra.discount_uzs), (120_000, 0));

    clothing_shop(&db);
    let sale = sell(&db, &shift.id, vec![item(&pid, Some(&m), 2)]).unwrap();
    assert_eq!(sale.items[0].extra.discount_uzs, 48_000);
    assert_eq!(sale.items[0].extra.discount_name, "Yozgi");
    assert_eq!((sale.items[0].line_total, sale.total_uzs), (192_000, 192_000));
    assert_eq!(sale.items[0].line_profit, 192_000 - 120_000, "profit after the discount");
    assert_eq!(sale.items[0].discount_label().as_deref(), Some("Chegirma (Yozgi): -48 000"));
    let payload = outbox(&db, "sale").pop().unwrap();
    assert_eq!(payload["items"][0]["discount_uzs"], 48_000);

    // the rule is switched off: no discount any more
    db.delete_discount_rule(&saved.id).unwrap();
    let after = sell(&db, &shift.id, vec![item(&pid, Some(&m), 1)]).unwrap();
    assert_eq!(after.total_uzs, 120_000);
    assert!(db.list_discount_rules().unwrap().is_empty());

    // a rule from another kassa (newer) is applied, a malformed one is not
    let pulled = serde_json::json!({"id": "r-remote", "name": "Kuz", "percent": 10, "starts_on": today, "ends_on": today,
        "scope": "all", "is_active": true, "updated_at": "2100-01-01T00:00:00Z"});
    assert!(matches!(db.apply_remote_event(&remote("discount_rule_upsert", pulled), "me").unwrap(), RemoteOutcome::Applied { .. }));
    let bad = serde_json::json!({"id": "r-bad", "name": "X", "percent": 95, "starts_on": today, "ends_on": today, "scope": "all"});
    assert!(matches!(db.apply_remote_event(&remote("discount_rule_upsert", bad), "me").unwrap(), RemoteOutcome::Malformed(_)));
    let last = sell(&db, &shift.id, vec![item(&pid, Some(&m), 1)]).unwrap();
    assert_eq!(last.total_uzs, 108_000);
}

/// Clothing + wholesale together (integration rule, docs/design/business-types.md "Narx qoidasi"): the variant's own
/// price is the base, a price list price / tier for the PRODUCT wins over it for every variant (tiers count all
/// variants together), the seasonal discount comes off the result; refunds and exchanges keep the list snapshot.
#[test]
fn variant_price_is_the_base_a_price_list_wins_and_the_seasonal_discount_comes_off_last() {
    use crate::wholesale::PriceTier;
    let db = Database::open_in_memory().unwrap();
    crate::modules::BusinessModules {
        business_type: "clothing".into(),
        modules: [("wholesale".to_string(), true)].into_iter().collect(),
        ..Default::default()
    }
    .save(&db)
    .unwrap();
    let shift = db.ensure_open_shift("Dilnoza", 0).unwrap();
    let (pid, m, l) = stocked(&db); // M 5, L 3
    db.update_variant(&m, "", Some(130_000), true).unwrap();

    // Chakana: M at its own price, L at the product price
    let retail = sell_at(&db, &shift.id, "", vec![item(&pid, Some(&m), 1), item(&pid, Some(&l), 1)]).unwrap();
    assert_eq!((retail.items[0].unit_price, retail.items[1].unit_price), (130_000, 120_000));
    assert!(retail.price_list_id.is_empty());

    // a list price of the product wins over both variants
    let ulgurji = db.save_price_list(None, "Ulgurji").unwrap();
    db.set_product_price(&pid, &ulgurji.id, Some(100_000), &[]).unwrap();
    let whole = sell_at(&db, &shift.id, &ulgurji.id, vec![item(&pid, Some(&m), 1), item(&pid, Some(&l), 1)]).unwrap();
    assert_eq!((whole.items[0].unit_price, whole.items[1].unit_price), (100_000, 100_000));
    assert_eq!((whole.price_list_id.as_str(), whole.price_list_name.as_str()), (ulgurji.id.as_str(), "Ulgurji"));
    assert_eq!(whole.items[0].extra.variant_label, "M · Qora");

    // a tier counts every variant of the product: 1 M + 1 L = 2 dona reach "from 2"
    db.set_product_price(&pid, &ulgurji.id, Some(100_000), &[PriceTier { min_qty: 2, price: 90_000 }]).unwrap();
    let tier = sell_at(&db, &shift.id, &ulgurji.id, vec![item(&pid, Some(&m), 1), item(&pid, Some(&l), 1)]).unwrap();
    assert_eq!(tier.total_uzs, 2 * 90_000);
    assert_eq!((variant_stock(&db, &m), variant_stock(&db, &l)), (2, 0));

    // the seasonal discount comes off the list price
    let today = discounts::today_tashkent();
    db.save_discount_rule(&DiscountRule {
        id: String::new(),
        name: "Yozgi".into(),
        percent: 20,
        starts_on: today.clone(),
        ends_on: today,
        scope: "all".into(),
        categories: Vec::new(),
        product_ids: Vec::new(),
        is_active: true,
        created_at: String::new(),
        updated_at: String::new(),
    })
    .unwrap();
    let disc = sell_at(&db, &shift.id, &ulgurji.id, vec![item(&pid, Some(&m), 1)]).unwrap();
    assert_eq!((disc.items[0].unit_price, disc.items[0].extra.discount_uzs, disc.total_uzs), (100_000, 20_000, 80_000));

    // exchange: the refund half keeps the list snapshot, the new goods are priced at the same list
    let res = db
        .complete_exchange(ExchangeInput {
            original_sale_id: disc.id.clone(),
            return_item_ids: vec![disc.items[0].id.clone()],
            new_items: vec![item(&pid, Some(&m), 1)],
            shift_id: shift.id.clone(),
            cashier_name: "Dilnoza".into(),
            pay_by_card: false,
            approved_by: Some("Egasi".into()),
            allow_oversell: false,
        })
        .unwrap();
    assert_eq!((res.refund.total_uzs, res.sale.total_uzs, res.difference), (-80_000, 80_000, 0));
    assert_eq!(res.refund.price_list_name, "Ulgurji");
    assert_eq!(res.sale.price_list_id, ulgurji.id);

    // a full refund keeps it too (stored, synced and reprinted)
    let refund = db.refund_sale(&whole.id, "Dilnoza").unwrap();
    assert_eq!((refund.total_uzs, refund.price_list_name.as_str()), (-200_000, "Ulgurji"));
    let stored = db.get_sale_with_items(&refund.id).unwrap().unwrap();
    assert_eq!(stored.price_list_name, "Ulgurji");
    let payload = outbox(&db, "sale").into_iter().find(|p| p["id"] == serde_json::json!(refund.id)).unwrap();
    assert_eq!(payload["price_list_name"], "Ulgurji");

    // the list is deleted: an exchange of a list receipt falls back to Chakana instead of failing
    db.delete_price_list(&ulgurji.id).unwrap();
    let back = db
        .complete_exchange(ExchangeInput {
            original_sale_id: res.sale.id.clone(),
            return_item_ids: vec![res.sale.items[0].id.clone()],
            new_items: vec![item(&pid, Some(&m), 1)],
            shift_id: shift.id.clone(),
            cashier_name: "Dilnoza".into(),
            pay_by_card: true,
            approved_by: Some("Egasi".into()),
            allow_oversell: false,
        })
        .unwrap();
    assert!(back.sale.price_list_id.is_empty());
    assert_eq!(back.sale.total_uzs, 130_000 - 26_000, "M at its own price minus 20%");
}
