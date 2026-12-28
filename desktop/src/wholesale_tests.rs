//! Wholesale price lists: price selection (list, tiers, fallback), checkout totals, sync events, customers.
use super::*;
use crate::db::products::{ProductExtras, UpsertProductInput};
use crate::db::remote::RemoteEvent;
use crate::db::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod, SaleRecord};
use crate::modules::BusinessModules;

fn rule(price: Option<i64>, tiers: &[(i64, i64)]) -> PriceRule {
    PriceRule { price, tiers: tiers.iter().map(|&(min_qty, price)| PriceTier { min_qty, price }).collect() }
}

#[test]
fn select_uses_the_best_tier_then_the_list_price_then_sale_price() {
    let r = rule(Some(9_000), &[(10, 8_500), (100, 8_000)]);
    assert_eq!(select(10_000, None, 50), (10_000, false), "no rule: retail");
    assert_eq!(select(10_000, Some(&r), 1), (9_000, true), "list price");
    assert_eq!(select(10_000, Some(&r), 10), (8_500, true), "first tier from its min_qty");
    assert_eq!(select(10_000, Some(&r), 99), (8_500, true));
    assert_eq!(select(10_000, Some(&r), 100), (8_000, true), "best tier reached");
    let tiers_only = rule(None, &[(24, 9_500)]);
    assert_eq!(select(10_000, Some(&tiers_only), 23), (10_000, false), "below the tier: falls back to sale_price");
    assert_eq!(select(10_000, Some(&tiers_only), 24), (9_500, true));
    assert_eq!(select(10_000, Some(&PriceRule::default()), 5), (10_000, false));
}

#[test]
fn line_price_handles_packs_and_fallbacks() {
    let list = rule(Some(1_200), &[]);
    // retail pack: the pack price stays when the list does not price the product
    assert_eq!(line_unit_price(1_500, Some(8_400), 6, true, None, 6), 8_400);
    assert_eq!(line_unit_price(1_500, None, 6, true, None, 6), 9_000);
    // list price per unit x pack size (the retail pack price no longer applies)
    assert_eq!(line_unit_price(1_500, Some(8_400), 6, true, Some(&list), 6), 7_200);
    assert_eq!(line_unit_price(1_500, Some(8_400), 6, false, Some(&list), 1), 1_200);
    // a retail tier counts the whole receipt: 2 packs + 3 pieces = 15 pieces
    let tier = rule(None, &[(12, 1_300)]);
    assert_eq!(line_unit_price(1_500, Some(8_400), 6, false, Some(&tier), 15), 1_300);
    assert_eq!(line_unit_price(1_500, Some(8_400), 6, true, Some(&tier), 15), 7_800);
    assert_eq!(line_unit_price(1_500, Some(8_400), 6, true, Some(&tier), 6), 8_400, "tier not reached: pack price");
}

#[test]
fn price_book_prefers_the_list_rule_then_retail_tiers() {
    let book = PriceBook::from_rules(
        vec![("a", rule(Some(90), &[])), ("b", PriceRule::default())],
        vec![("a", rule(None, &[(10, 80)])), ("b", rule(None, &[(5, 70)])), ("c", rule(None, &[(2, 60)]))],
    );
    assert_eq!(book.rule("a"), Some(&rule(Some(90), &[])), "the list rule wins");
    assert_eq!(book.rule("b"), Some(&rule(None, &[(5, 70)])), "empty list rule: retail tiers");
    assert_eq!(book.rule("c"), Some(&rule(None, &[(2, 60)])));
    assert_eq!(book.rule("d"), None);
    assert!(PriceBook::default().is_empty());
}

#[test]
fn tiers_are_validated_and_sorted() {
    let t = normalize_tiers(&[PriceTier { min_qty: 100, price: 1 }, PriceTier { min_qty: 10, price: 2 }]).unwrap();
    assert_eq!(t[0].min_qty, 10);
    assert!(normalize_tiers(&[PriceTier { min_qty: 0, price: 1 }]).is_err());
    assert!(normalize_tiers(&[PriceTier { min_qty: 5, price: -1 }]).is_err());
    assert!(normalize_tiers(&[PriceTier { min_qty: 5, price: 1 }, PriceTier { min_qty: 5, price: 2 }]).is_err());
    let many: Vec<PriceTier> = (1..=6).map(|i| PriceTier { min_qty: i, price: 1 }).collect();
    assert!(normalize_tiers(&many).is_err());
}

// ---- database ----

fn input(name: &str, barcode: &str, pack_qty: i64, sale: i64, pack_sale: Option<i64>) -> UpsertProductInput {
    UpsertProductInput {
        id: None,
        name: name.into(),
        barcode: barcode.into(),
        pack_barcode: None,
        category: "Qurilish".into(),
        pack_qty,
        stock_qty: 10_000_000,
        min_stock_qty: 0,
        cost_price: sale / 2,
        sale_price: sale,
        pack_sale_price: pack_sale,
        is_marked: false,
    }
}

fn building(db: &Database) {
    BusinessModules { business_type: "building".into(), ..Default::default() }.save(db).unwrap();
}

fn sell(db: &Database, list: &str, items: Vec<(&str, bool, i64)>) -> Result<SaleRecord, DbError> {
    let shift = db.ensure_open_shift("Ali", 0).unwrap();
    db.complete_sale(CheckoutInput {
        price_list_id: list.into(),
        split: None,
        shift_id: shift.id,
        cashier_name: "Ali".into(),
        payment_method: PaymentMethod::Cash,
        customer_name: String::new(),
        customer_phone: String::new(),
        discount_uzs: 0,
        paid_uzs: 0,
        items: items
            .into_iter()
            .map(|(pid, pack, qty)| CheckoutItemInput { product_id: pid.into(), sold_as_pack: pack, input_qty: qty, marking_code: None, variant_id: None })
            .collect(),
        cafe: None,
    })
}

fn sale_payload(db: &Database, sale_id: &str) -> serde_json::Value {
    db.fetch_pending_outbox(1_000)
        .unwrap()
        .into_iter()
        .find(|e| e.event_type == "sale" && e.entity_id == sale_id)
        .map(|e| e.payload)
        .expect("sale event")
}

#[test]
fn checkout_totals_follow_the_list_and_tiers() {
    let db = Database::open_in_memory().unwrap();
    building(&db);
    let cement = db.upsert_product(input("Sement", "4780000000101", 1, 60_000, None)).unwrap();
    let tile = db.upsert_product(input("Kafel", "4780000000102", 10, 5_000, Some(48_000))).unwrap();
    let cable = db
        .upsert_product_with_unit(input("Kabel", "4780000000103", 1, 4_000, None), ProductExtras::default(), "metr")
        .unwrap();
    let ulgurji = db.save_price_list(None, "  Ulgurji ").unwrap();
    assert_eq!(ulgurji.name, "Ulgurji");
    db.set_product_price(&cement.id, &ulgurji.id, Some(55_000), &[PriceTier { min_qty: 50, price: 52_000 }]).unwrap();
    // retail tier on the tile: from 30 pieces 4 500 each
    db.set_product_price(&tile.id, RETAIL_LIST, None, &[PriceTier { min_qty: 30, price: 4_500 }]).unwrap();
    // cable in metres: from 100 m (100 000 thousandths) 3 500 per metre in Ulgurji
    db.set_product_price(&cable.id, &ulgurji.id, None, &[PriceTier { min_qty: 100_000, price: 3_500 }]).unwrap();

    // Chakana: retail prices, the retail tile tier applies (2 packs + 15 pieces = 35 pieces >= 30)
    let s = sell(&db, "", vec![(cement.id.as_str(), false, 2), (tile.id.as_str(), true, 2), (tile.id.as_str(), false, 15)]).unwrap();
    assert_eq!(s.items[0].unit_price, 60_000);
    assert_eq!(s.items[1].unit_price, 45_000, "tier per piece x 10");
    assert_eq!(s.items[2].unit_price, 4_500);
    assert_eq!(s.total_uzs, 120_000 + 90_000 + 67_500);
    assert!(s.price_list_id.is_empty() && s.price_list_name.is_empty());
    assert!(sale_payload(&db, &s.id).get("price_list_id").is_none(), "Chakana payloads are unchanged");

    // Ulgurji: list price, its tier from 50 bags, metres priced by the tier from 100 m
    let s = sell(&db, &ulgurji.id, vec![(cement.id.as_str(), false, 10), (cable.id.as_str(), false, 150_000)]).unwrap();
    assert_eq!(s.items[0].unit_price, 55_000);
    assert_eq!(s.items[1].unit_price, 3_500);
    assert_eq!(s.items[1].line_total, 525_000);
    assert_eq!(s.total_uzs, 550_000 + 525_000);
    assert_eq!(s.price_list_name, "Ulgurji");
    let p = sale_payload(&db, &s.id);
    assert_eq!(p["price_list_id"], ulgurji.id.as_str());
    assert_eq!(p["price_list_name"], "Ulgurji");
    // unit cost snapshot unchanged: profit is still right
    assert_eq!(s.items[0].unit_cost, 30_000);
    let s = sell(&db, &ulgurji.id, vec![(cement.id.as_str(), false, 50), (cable.id.as_str(), false, 10_000)]).unwrap();
    assert_eq!(s.items[0].unit_price, 52_000);
    assert_eq!(s.items[1].unit_price, 4_000, "below the tier: sale_price");
    // reprint keeps the list name
    let back = db.get_sale_with_items(&s.id).unwrap().unwrap();
    assert_eq!(back.price_list_name, "Ulgurji");

    // a deleted list is refused (the cashier re-chooses), Chakana still sells
    db.delete_price_list(&ulgurji.id).unwrap();
    let err = sell(&db, &ulgurji.id, vec![(cement.id.as_str(), false, 1)]).unwrap_err();
    assert!(err.to_string().contains("o'chirilgan"), "{err}");
    assert_eq!(sell(&db, "", vec![(cement.id.as_str(), false, 1)]).unwrap().total_uzs, 60_000);
}

#[test]
fn grocery_and_switched_off_shops_are_unchanged() {
    let db = Database::open_in_memory().unwrap();
    let tile = db.upsert_product(input("Suv", "4780000000201", 6, 1_500, Some(8_400))).unwrap();
    // rows written while the module was on (or pulled) are ignored while it is off
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO product_prices (product_id, price_list_id, price, tiers, updated_at) VALUES (?1, 'chakana', NULL, ?2, '')",
            params![tile.id, r#"[{"min_qty":1,"price":1}]"#],
        )?;
        Ok(())
    })
    .unwrap();
    let s = sell(&db, "", vec![(tile.id.as_str(), true, 1), (tile.id.as_str(), false, 2)]).unwrap();
    assert_eq!(s.items[0].unit_price, 8_400);
    assert_eq!(s.items[1].unit_price, 1_500);
    let err = sell(&db, "pl-x", vec![(tile.id.as_str(), false, 1)]).unwrap_err();
    assert!(err.to_string().contains("moduli o'chiq"), "{err}");
    // a grocery profile without the override: still off
    BusinessModules { business_type: "grocery".into(), ..Default::default() }.save(&db).unwrap();
    assert!(!db.with_conn(|c| Ok(module_on_conn(c))).unwrap());
}

#[test]
fn lists_validate_and_queue_their_events() {
    let db = Database::open_in_memory().unwrap();
    building(&db);
    let p = db.upsert_product(input("Sement", "4780000000301", 1, 60_000, None)).unwrap();
    assert!(db.save_price_list(None, "  ").is_err());
    assert!(db.save_price_list(None, "Chakana").is_err());
    let u = db.save_price_list(None, "Ulgurji").unwrap();
    assert!(db.save_price_list(None, "ulgurji").is_err(), "duplicate name");
    let usta = db.save_price_list(None, "Usta").unwrap();
    assert!(usta.sort_order > u.sort_order);
    let renamed = db.save_price_list(Some(&usta.id), "Ustalar").unwrap();
    assert_eq!(renamed.id, usta.id);
    assert!(db.set_product_price(&p.id, RETAIL_LIST, Some(1), &[]).is_err(), "retail price is the product's");
    assert!(db.set_product_price(&p.id, "nope", Some(1), &[]).is_err());
    db.set_product_price(&p.id, &u.id, Some(55_000), &[]).unwrap();
    assert_eq!(db.product_price(&p.id, &u.id).unwrap().unwrap().price, Some(55_000));
    assert_eq!(db.price_list_counts().unwrap().get(&u.id), Some(&1));
    db.set_product_price(&p.id, &u.id, None, &[]).unwrap();
    assert_eq!(db.product_price(&p.id, &u.id).unwrap(), None, "both empty = removed");
    let names: Vec<String> = db.price_lists().unwrap().into_iter().map(|l| l.name).collect();
    assert_eq!(names, ["Ulgurji", "Ustalar"]);

    let outbox = db.fetch_pending_outbox(1_000).unwrap();
    let lists: Vec<_> = outbox.iter().filter(|e| e.event_type == "price_list_upsert").collect();
    assert_eq!(lists.len(), 3);
    assert_eq!(lists[2].payload["name"], "Ustalar");
    let prices: Vec<_> = outbox.iter().filter(|e| e.event_type == "product_price_upsert").collect();
    assert_eq!(prices.len(), 2);
    assert_eq!(prices[0].payload["price"], 55_000);
    assert!(prices[1].payload["price"].is_null());
}

fn remote(event_type: &str, payload: serde_json::Value) -> RemoteEvent {
    RemoteEvent {
        seq: 0,
        event_id: crate::db::new_id(),
        device_id: "other-kassa".into(),
        event_type: event_type.into(),
        entity_id: String::new(),
        payload,
        created_at: now_iso(),
    }
}

#[test]
fn pulled_events_apply_last_writer_wins() {
    let db = Database::open_in_memory().unwrap();
    building(&db);
    let p = db.upsert_product(input("Sement", "4780000000401", 1, 60_000, None)).unwrap();
    let ev = |t: &str, v: serde_json::Value| db.apply_remote_event(&remote(t, v), "me").unwrap();
    assert!(matches!(
        ev("price_list_upsert", serde_json::json!({"id": "pl-u", "name": "Ulgurji", "updated_at": "2026-12-28T10:00:00Z"})),
        RemoteOutcome::Applied { .. }
    ));
    assert_eq!(
        ev("price_list_upsert", serde_json::json!({"id": "pl-u", "name": "Eski", "updated_at": "2026-12-27T10:00:00Z"})),
        RemoteOutcome::Ignored
    );
    assert_eq!(db.price_lists().unwrap()[0].name, "Ulgurji");
    ev(
        "product_price_upsert",
        serde_json::json!({"product_id": p.id, "price_list_id": "pl-u", "price": 50_000,
                           "tiers": [{"min_qty": 20, "price": 48_000}], "updated_at": "2026-12-28T10:00:00Z"}),
    );
    let s = sell(&db, "pl-u", vec![(p.id.as_str(), false, 20)]).unwrap();
    assert_eq!(s.items[0].unit_price, 48_000);
    assert!(matches!(
        ev("product_price_upsert", serde_json::json!({"product_id": p.id, "price_list_id": "pl-u", "price": -1})),
        RemoteOutcome::Malformed(_)
    ));
    assert!(matches!(ev("price_list_upsert", serde_json::json!({"id": "chakana", "name": "x"})), RemoteOutcome::Malformed(_)));

    // a customer of another kassa arrives with its list; a newer assignment wins
    ev(
        "customer_price_list",
        serde_json::json!({"customer_id": "c-9", "customer_name": "Usta Karim", "phone": "+998 90 111 22 33",
                           "price_list_id": "pl-u", "updated_at": "2026-12-28T10:00:00Z"}),
    );
    let c = db.price_list_customers("karim", 10).unwrap();
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].price_list_id, "pl-u");
    ev(
        "customer_price_list",
        serde_json::json!({"customer_id": "c-9", "price_list_id": "", "updated_at": "2026-12-27T10:00:00Z"}),
    );
    assert_eq!(db.price_list_customers("karim", 10).unwrap()[0].price_list_id, "pl-u", "older assignment ignored");
    // pulled rows are not pushed back
    let pushed = db
        .fetch_pending_outbox(1_000)
        .unwrap()
        .into_iter()
        .filter(|e| matches!(e.event_type.as_str(), "price_list_upsert" | "product_price_upsert" | "customer_price_list"))
        .count();
    assert_eq!(pushed, 0);
}

#[test]
fn customers_get_a_list_and_queue_it() {
    let db = Database::open_in_memory().unwrap();
    building(&db);
    let u = db.save_price_list(None, "Usta").unwrap();
    let c = db.create_customer("Karim Usta", "90 123 45 67", 0, "", "Ali").unwrap();
    db.assign_customer_price_list(&c.id, &u.id).unwrap();
    assert!(db.assign_customer_price_list(&c.id, "nope").is_err());
    let found = db.price_list_customers("", 10).unwrap();
    assert_eq!(found[0].id, c.id);
    assert_eq!(found[0].price_list_id, u.id);
    let ev = db.fetch_pending_outbox(1_000).unwrap().into_iter().find(|e| e.event_type == "customer_price_list").unwrap();
    assert_eq!(ev.payload["customer_name"], "Karim Usta");
    assert_eq!(ev.payload["price_list_id"], u.id.as_str());
    db.assign_customer_price_list(&c.id, RETAIL_LIST).unwrap();
    assert_eq!(db.price_list_customers("karim", 10).unwrap()[0].price_list_id, "");
}

#[test]
fn receipt_prints_the_price_list_name() {
    use crate::hardware::receipt_config::ReceiptConfig;
    use crate::hardware::text_enc::TextEnc;
    let db = Database::open_in_memory().unwrap();
    building(&db);
    let p = db.upsert_product(input("Sement", "4780000000501", 1, 60_000, None)).unwrap();
    let u = db.save_price_list(None, "Ulgurji").unwrap();
    db.set_product_price(&p.id, &u.id, Some(55_000), &[]).unwrap();
    let cfg = ReceiptConfig { encoding: TextEnc::Translit, ..ReceiptConfig::default() };
    let sale = sell(&db, &u.id, vec![(p.id.as_str(), false, 1)]).unwrap();
    let text = String::from_utf8_lossy(&crate::hardware::printer::build_receipt_escpos("Do'kon", "", &sale, &cfg, None)).to_string();
    assert!(text.contains("Narx:") && text.contains("Ulgurji"), "{text}");
    let retail = sell(&db, "", vec![(p.id.as_str(), false, 1)]).unwrap();
    let text = String::from_utf8_lossy(&crate::hardware::printer::build_receipt_escpos("Do'kon", "", &retail, &cfg, None)).to_string();
    assert!(!text.contains("Narx:"), "Chakana receipts are unchanged");
}
