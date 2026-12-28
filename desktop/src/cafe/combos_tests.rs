use super::*;
use crate::cafe::features::CafeFeatures;
use crate::cafe::orders::{CafeOrderLine, CafeOrderMeta};
use crate::cafe::recipes::RecipeLineInput;
use crate::db::products::{ProductExtras, UpsertProductInput};
use crate::db::remote::RemoteOutcome;
use crate::db::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod, SaleRecord};
use crate::hardware::receipt_config::ReceiptConfig;
use serde_json::{json, Value};
use std::collections::HashSet;

fn input(name: &str, barcode: &str, stock: i64, cost: i64, sale: i64) -> UpsertProductInput {
    UpsertProductInput {
        id: None,
        name: name.into(),
        barcode: barcode.into(),
        pack_barcode: None,
        category: "Taomlar".into(),
        pack_qty: 1,
        stock_qty: stock,
        min_stock_qty: 0,
        cost_price: cost,
        sale_price: sale,
        pack_sale_price: None,
        is_marked: false,
    }
}

fn product(db: &Database, name: &str, barcode: &str, unit: &str, stock: i64, cost: i64, sale: i64) -> String {
    db.upsert_product_with_unit(input(name, barcode, stock, cost, sale), ProductExtras::default(), unit).expect("product").id
}

fn enable(db: &Database, combos: bool) {
    let mut f = CafeFeatures::preset("fastfood");
    assert!(f.sell_without_stock, "the fast-food preset sells dishes without stock");
    f.recipes = true;
    f.combos = combos;
    f.save(db).expect("features");
}

struct Fx {
    kombo: String,
    burger: String,
    meat: String,
    fries: String,
    cola: String,
    fanta: String,
}

/// Kombo 1 = 45 000: Burger (stockless, recipe 100 g meat at 90 000/kg = 9 000) + Kartoshka fri (stock, cost 4 000)
/// + Cola (stock, cost 5 000) or Fanta (+3 000, cost 6 000).
fn setup(db: &Database) -> Fx {
    let meat = product(db, "Go'sht", "4780000200017", "kg", 10_000, 90_000, 120_000);
    let burger = product(db, "Burger", "4780000200024", "dona", 0, 0, 30_000);
    db.set_track_stock(&burger, false).expect("stockless");
    db.cafe_set_recipe(&burger, &[RecipeLineInput { ingredient_id: meat.clone(), qty_base: 100 }]).expect("recipe");
    let fries = product(db, "Kartoshka fri", "4780000200031", "dona", 20, 4_000, 12_000);
    let cola = product(db, "Cola", "4780000200048", "dona", 10, 5_000, 8_000);
    let fanta = product(db, "Fanta", "4780000200055", "dona", 10, 6_000, 9_000);
    let kombo = product(db, "Kombo 1", "4780000200062", "dona", 0, 0, 45_000);
    db.cafe_combo_save(&kombo, &slots(&burger, &fries, &cola, &fanta)).expect("combo");
    Fx { kombo, burger, meat, fries, cola, fanta }
}

fn slots(burger: &str, fries: &str, cola: &str, fanta: &str) -> Vec<ComboSlotInput> {
    vec![
        ComboSlotInput { name: String::new(), qty: 1, default_product_id: burger.into(), swaps: vec![] },
        ComboSlotInput { name: "Garnir".into(), qty: 1, default_product_id: fries.into(), swaps: vec![] },
        ComboSlotInput {
            name: "Ichimlik".into(),
            qty: 1,
            default_product_id: cola.into(),
            swaps: vec![ComboSwapInput { product_id: fanta.into(), surcharge: 3_000 }],
        },
    ]
}

fn try_sell(db: &Database, items: Vec<(&str, i64)>, cafe: Option<CafeOrderMeta>) -> DbResult<SaleRecord> {
    let shift = db.ensure_open_shift("Ali", 0).expect("shift");
    db.complete_sale(CheckoutInput { price_list_id: String::new(),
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
            .map(|(pid, qty)| CheckoutItemInput { product_id: pid.into(), sold_as_pack: false, input_qty: qty, marking_code: None, variant_id: None })
            .collect(),
        cafe,
    })
}

fn meta_with(picks: Vec<ComboLineInput>) -> CafeOrderMeta {
    CafeOrderMeta { order_type: "takeaway".into(), combos: picks, ..CafeOrderMeta::default() }
}

fn fanta_pick(fx: &Fx) -> ComboLineInput {
    ComboLineInput {
        item_index: 0,
        product_id: fx.kombo.clone(),
        picks: vec![ComboSlotPick { slot_no: 2, product_id: fx.fanta.clone(), surcharge: None }],
    }
}

fn stock(db: &Database, pid: &str) -> i64 {
    db.get_product_by_id(pid).expect("product").stock_qty
}

fn adjusts(db: &Database, reason: &str) -> Vec<Value> {
    db.fetch_pending_outbox(1000)
        .expect("outbox")
        .into_iter()
        .filter(|e| e.event_type == "stock_adjust" && e.payload["reason"] == reason)
        .map(|e| e.payload)
        .collect()
}

fn choice(id: &str, surcharge: i64, active: bool) -> ComboChoice {
    ComboChoice {
        product_id: id.into(),
        name: id.to_uppercase(),
        surcharge,
        barcode: String::new(),
        cost_price: 0,
        track_stock: true,
        stock_qty: 5,
        is_active: active,
    }
}

fn def() -> ComboDef {
    ComboDef {
        combo_id: "k".into(),
        slots: vec![
            ComboSlot { slot_no: 0, name: String::new(), qty: 1, choices: vec![choice("burger", 0, true)] },
            ComboSlot {
                slot_no: 1,
                name: "Ichimlik".into(),
                qty: 2,
                choices: vec![choice("cola", 0, true), choice("fanta", 3_000, true), choice("choy", 1_000, false)],
            },
        ],
    }
}

#[test]
fn price_with_surcharges_and_pick_fallbacks() {
    let d = def();
    let defaults = resolve_pick(&d, &[]);
    assert_eq!(defaults.items.iter().map(|i| i.product_id.as_str()).collect::<Vec<_>>(), ["burger", "cola"]);
    assert_eq!(combo_unit_price(45_000, &defaults), 45_000);

    let fanta = resolve_pick(&d, &[ComboSlotPick { slot_no: 1, product_id: "fanta".into(), surcharge: None }]);
    assert_eq!(fanta.surcharge(), 3_000);
    assert_eq!(combo_unit_price(45_000, &fanta), 48_000);
    assert_eq!(fanta.items[1].qty, 2, "slot quantity per combo");
    // only the swap is stored, with its add-time surcharge; the default slot is never stored
    assert_eq!(fanta.slot_picks(), vec![ComboSlotPick { slot_no: 1, product_id: "fanta".into(), surcharge: Some(3_000) }]);
    assert!(defaults.slot_picks().is_empty());
    // every slot explicitly on its default (till picker confirmed as is, phone sheet) keys as "" like no picks
    let all_default = [
        ComboSlotPick { slot_no: 0, product_id: "burger".into(), surcharge: None },
        ComboSlotPick { slot_no: 1, product_id: "cola".into(), surcharge: Some(0) },
    ];
    let p = resolve_pick(&d, &all_default);
    assert_eq!(p, defaults);
    assert_eq!(picks_key(&p.slot_picks()), "");
    // a default next to a swap: only the swap is kept
    let mixed = [all_default[0].clone(), ComboSlotPick { slot_no: 1, product_id: "fanta".into(), surcharge: None }];
    assert_eq!(resolve_pick(&d, &mixed).slot_picks(), fanta.slot_picks());

    // a swap of another slot, an inactive swap or an unknown product fall back to the default (no surcharge)
    for bad in ["burger", "choy", "nope"] {
        let p = resolve_pick(&d, &[ComboSlotPick { slot_no: 1, product_id: bad.into(), surcharge: None }]);
        assert_eq!(p.items[1].product_id, "cola", "{bad}");
        assert_eq!(combo_unit_price(45_000, &p), 45_000, "{bad}");
    }

    // picker: radio per slot, inactive / sold-out swaps refused, the default always allowed
    let mut picks = Vec::new();
    pick_choice(&d, &mut picks, 1, 1, |_| true).expect("fanta");
    pick_choice(&d, &mut picks, 1, 1, |_| true).expect("again");
    assert_eq!(picks.len(), 1);
    assert!(pick_choice(&d, &mut picks, 1, 2, |_| true).is_err(), "inactive");
    assert!(pick_choice(&d, &mut picks, 1, 1, |_| false).is_err(), "sold out");
    pick_choice(&d, &mut picks, 1, 0, |_| false).expect("default always");
    assert_eq!(picks, vec![ComboSlotPick { slot_no: 1, product_id: "cola".into(), surcharge: None }]);
    pick_choice(&d, &mut picks, 9, 0, |_| true).expect("unknown slot ignored");

    assert_eq!(combo_unit_cost([(9_000, 1), (4_000, 1), (6_000, 2)]), 25_000);
    assert_eq!(combo_unit_cost([(-5, 1), (100, -1)]), 0);
}

#[test]
fn receipt_and_kitchen_lines() {
    let c = ComboComponentLine { product_id: "c".into(), name: " Cola ".into(), qty: 2 };
    assert_eq!(receipt_component_line(&c), "     - Cola x2");
    let b = ComboComponentLine { product_id: "b".into(), name: "Burger".into(), qty: 1 };
    assert_eq!(receipt_component_line(&b), "     - Burger");
    assert_eq!(kitchen_component_line(&c, 3), "      - Cola x6");
    assert_eq!(components_from_db(&components_to_db(&[c.clone(), b.clone()])), vec![c, b]);
    assert_eq!(components_to_db(&[]), "");
    assert!(components_from_db("not json").is_empty());
}

#[test]
fn on_screen_receipt_components_match_the_printed_receipt_rule() {
    let c = ComboComponentLine { product_id: "c".into(), name: "Cola".into(), qty: 2 };
    let b = ComboComponentLine { product_id: "b".into(), name: "Burger".into(), qty: 1 };
    assert_eq!(screen_component_lines(&[b.clone(), c.clone()]), vec!["   - Burger".to_string(), "   - Cola x2".to_string()]);
    let combo = CafeOrderLine { product_id: "kombo".into(), name: "Kombo".into(), qty: 1, components: vec![b.clone(), c], ..Default::default() };
    let plain = CafeOrderLine { product_id: "lavash".into(), name: "Lavash".into(), qty: 1, ..Default::default() };
    let order = crate::cafe::orders::CafeOrderRecord {
        id: "o".into(),
        sale_id: "s".into(),
        order_no: 1,
        order_day: "2030-01-02".into(),
        order_type: "takeaway".into(),
        table_label: String::new(),
        note: String::new(),
        service_charge_uzs: 0,
        kitchen_status: "pending".into(),
        created_at: "2030-01-02T08:00:00Z".into(),
        lines: vec![combo, plain],
        loyalty: None,
        delivery: None,
    };
    assert_eq!(sale_item_components(Some(&order), 0, "kombo").len(), 2);
    assert!(sale_item_components(Some(&order), 1, "lavash").is_empty());
    assert!(sale_item_components(Some(&order), 0, "other").is_empty(), "different product at that position");
    assert!(sale_item_components(Some(&order), 5, "kombo").is_empty());
    assert!(sale_item_components(None, 0, "kombo").is_empty(), "shop sale");
}

#[test]
fn new_fields_are_invisible_without_combos() {
    let meta = serde_json::to_value(CafeOrderMeta::default()).unwrap();
    assert!(meta.get("combos").is_none());
    let line = serde_json::to_value(CafeOrderLine::default()).unwrap();
    assert!(line.get("components").is_none());
    let held = serde_json::to_value(crate::db::staff::HeldLine::default()).unwrap();
    assert!(held.get("combo").is_none());
    // older payloads load
    let l: CafeOrderLine = serde_json::from_str(r#"{"product_id":"p","name":"n","qty":1,"note":"","to_kitchen":true}"#).unwrap();
    assert!(l.components.is_empty());
}

#[test]
fn definition_validation_save_and_candidates() {
    assert!(validate_slots("k", &[]).is_ok(), "empty = not a combo");
    let ok = ComboSlotInput { name: "A".into(), qty: 1, default_product_id: "a".into(), swaps: vec![] };
    assert!(validate_slots("k", &[ok.clone()]).is_ok());
    assert!(validate_slots("k", &[ComboSlotInput { qty: 0, ..ok.clone() }]).is_err());
    assert!(validate_slots("k", &[ComboSlotInput { qty: MAX_SLOT_QTY + 1, ..ok.clone() }]).is_err());
    assert!(validate_slots("k", &[ComboSlotInput { default_product_id: " ".into(), ..ok.clone() }]).is_err());
    assert!(validate_slots("a", &[ok.clone()]).is_err(), "own component");
    let dup = ComboSlotInput { swaps: vec![ComboSwapInput { product_id: "a".into(), surcharge: 0 }], ..ok.clone() };
    assert!(validate_slots("k", &[dup]).is_err());
    let neg = ComboSlotInput { swaps: vec![ComboSwapInput { product_id: "b".into(), surcharge: -1 }], ..ok.clone() };
    assert!(validate_slots("k", &[neg]).is_err());
    assert!(validate_slots("k", &vec![ok; MAX_SLOTS + 1]).is_err());

    let db = Database::open_in_memory().unwrap();
    let fx = setup(&db);
    let d = db.cafe_combo(&fx.kombo).unwrap().expect("combo");
    assert_eq!(d.slots.len(), 3);
    assert_eq!(d.slots[0].label(), "Burger", "unnamed slot shows its default");
    assert_eq!(d.slots[2].label(), "Ichimlik");
    assert_eq!(d.slots[2].choices[1].surcharge, 3_000);
    assert!(d.has_swaps());
    assert!(!db.product_tracks_stock(&fx.kombo).unwrap(), "the combo product became stockless");
    assert_eq!(db.cafe_combo_ids().unwrap(), HashSet::from([fx.kombo.clone()]));
    assert!(db.cafe_combo(&fx.burger).unwrap().is_none());

    // weighed component, nested combo: refused, the stored definition stays
    let bad = vec![ComboSlotInput { name: String::new(), qty: 1, default_product_id: fx.meat.clone(), swaps: vec![] }];
    assert!(db.cafe_combo_save(&fx.kombo, &bad).is_err());
    let kombo2 = product(&db, "Kombo 2", "4780000200079", "dona", 0, 0, 60_000);
    let nested = vec![ComboSlotInput { name: String::new(), qty: 1, default_product_id: fx.kombo.clone(), swaps: vec![] }];
    assert!(db.cafe_combo_save(&kombo2, &nested).is_err());
    assert_eq!(db.cafe_combo(&fx.kombo).unwrap().expect("kept").slots.len(), 3);

    let c = db.cafe_combo_candidates("", &kombo2, 50).unwrap();
    assert!(c.iter().any(|x| x.product_id == fx.fries));
    assert!(!c.iter().any(|x| x.product_id == fx.meat || x.product_id == fx.kombo || x.product_id == kombo2));

    // empty = no longer a combo
    db.cafe_combo_save(&fx.kombo, &[]).unwrap();
    assert!(db.cafe_combo(&fx.kombo).unwrap().is_none());
}

#[test]
fn combo_sale_one_line_components_stock_recipe_cost_and_refund_symmetry() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, true);
    let fx = setup(&db);
    let sale = try_sell(&db, vec![(&fx.kombo, 2)], Some(meta_with(vec![fanta_pick(&fx)]))).expect("sale");

    // ONE priced line (fiscal: one item with the combo's MXIK)
    assert_eq!(sale.items.len(), 1);
    let it = &sale.items[0];
    assert_eq!(it.product_id, fx.kombo);
    assert_eq!(it.unit_price, 48_000, "45 000 + Fanta 3 000");
    assert_eq!(it.line_total, 96_000);
    assert_eq!(it.unit_cost, 9_000 + 4_000 + 6_000, "burger portion + fries + fanta");
    assert_eq!(it.line_profit, 96_000 - 38_000);
    assert_eq!(sale.total_uzs, 96_000);
    assert_eq!(sale.net_profit_uzs, 96_000 - 38_000);

    // stock: tracked components exactly, the burger through its recipe, the combo itself not at all
    assert_eq!(stock(&db, &fx.fries), 18);
    assert_eq!(stock(&db, &fx.fanta), 8);
    assert_eq!(stock(&db, &fx.cola), 10, "swapped out");
    assert_eq!(stock(&db, &fx.meat), 10_000 - 200);
    assert_eq!(stock(&db, &fx.kombo), 0);
    let k = adjusts(&db, REASON_COMBO);
    assert_eq!(k.len(), 2);
    assert!(k.iter().any(|a| a["product_id"] == fx.fries.as_str() && a["delta_base"] == -2 && a["sale_id"] == sale.id.as_str()));
    assert!(k.iter().any(|a| a["product_id"] == fx.fanta.as_str() && a["delta_base"] == -2));
    let r = adjusts(&db, crate::cafe::recipes::REASON_RECIPE);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0]["delta_base"], -200);

    // order line carries the components (receipt + kitchen), also after a reload
    let order = sale.cafe.clone().expect("order");
    let names: Vec<&str> = order.lines[0].components.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Burger", "Kartoshka fri", "Fanta"]);
    let stored = db.cafe_order_by_sale(&sale.id).unwrap().expect("stored");
    assert_eq!(stored.lines[0].components, order.lines[0].components);

    let receipt = String::from_utf8_lossy(&crate::hardware::printer::build_receipt_escpos(
        "Kafe",
        "",
        &sale,
        &ReceiptConfig::default(),
        None,
    ))
    .to_string();
    assert!(receipt.contains("1. Kombo 1"), "{receipt}");
    assert!(receipt.contains("     - Burger"), "{receipt}");
    assert!(receipt.contains("     - Fanta"), "{receipt}");
    let ticket = String::from_utf8_lossy(&crate::cafe::kitchen::build_kitchen_ticket_escpos(
        "Kafe",
        &order,
        "Ali",
        &ReceiptConfig::default(),
    ))
    .to_string();
    assert!(ticket.contains("Kombo 1"), "{ticket}");
    assert!(ticket.contains("- Kartoshka fri x2"), "{ticket}");

    // refund: everything back, every component movement nets to zero, profit reversed
    db.cafe_combo_save(&fx.kombo, &[]).unwrap(); // the definition changing later does not matter
    let refund = db.refund_sale(&sale.id, "Vali").expect("refund");
    assert_eq!(refund.net_profit_uzs, -sale.net_profit_uzs);
    assert_eq!((stock(&db, &fx.fries), stock(&db, &fx.fanta), stock(&db, &fx.meat)), (20, 10, 10_000));
    for id in [&fx.fries, &fx.fanta] {
        let sum: i64 = adjusts(&db, REASON_COMBO)
            .iter()
            .filter(|a| a["product_id"] == id.as_str())
            .filter_map(|a| a["delta_base"].as_i64())
            .sum();
        assert_eq!(sum, 0);
    }
    assert!(adjusts(&db, REASON_COMBO).iter().any(|a| a["sale_id"] == refund.id.as_str() && a["created_by"] == "Vali"));
}

#[test]
fn combo_without_picks_sells_defaults_and_short_components_block() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, true);
    let fx = setup(&db);
    // scanner / table / waiter phone: no picks -> default components, plain combo price
    let sale = try_sell(&db, vec![(&fx.kombo, 1)], None).expect("sale");
    assert_eq!(sale.items[0].unit_price, 45_000);
    assert_eq!(sale.items[0].unit_cost, 9_000 + 4_000 + 5_000);
    assert_eq!((stock(&db, &fx.cola), stock(&db, &fx.fanta)), (9, 10));

    // a combo and a plain cola together need more cola than there is: refused like any cart line
    let err = try_sell(&db, vec![(&fx.kombo, 2), (&fx.cola, 8)], None).expect_err("not enough cola");
    assert!(matches!(err, DbError::Validation(ref m) if m.contains("Cola")), "{err:?}");
    assert_eq!(stock(&db, &fx.fries), 19, "nothing moved");

    // picks of an item index that is not this combo are ignored (defaults)
    let wrong = ComboLineInput { item_index: 1, ..fanta_pick(&fx) };
    let s = try_sell(&db, vec![(&fx.kombo, 1)], Some(meta_with(vec![wrong]))).expect("sale");
    assert_eq!(s.items[0].unit_price, 45_000);
}

#[test]
fn module_off_sells_the_combo_product_plainly() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, false);
    let fx = setup(&db);
    let s = try_sell(&db, vec![(&fx.kombo, 1)], Some(meta_with(vec![fanta_pick(&fx)]))).expect("sale");
    assert_eq!(s.items[0].unit_price, 45_000, "no surcharge");
    assert_eq!(s.items[0].unit_cost, 0, "the product's own cost");
    assert!(s.cafe.expect("order").lines[0].components.is_empty());
    assert_eq!((stock(&db, &fx.fries), stock(&db, &fx.fanta), stock(&db, &fx.meat)), (20, 10, 10_000));
    assert!(adjusts(&db, REASON_COMBO).is_empty());
    let refund = db.refund_sale(&s.id, "Ali").expect("refund");
    assert_eq!(refund.total_uzs, -45_000);
}

#[test]
fn definitions_sync_as_cafe_config_combo() {
    let db = Database::open_in_memory().unwrap();
    let fx = setup(&db);
    let ev = db
        .fetch_pending_outbox(1000)
        .unwrap()
        .into_iter()
        .filter(|e| e.event_type == "cafe_config" && e.payload["kind"] == "combo")
        .last()
        .expect("combo event");
    assert_eq!(ev.payload["key"], fx.kombo.as_str());
    let data = ev.payload["data"].clone();
    assert_eq!(data["slots"].as_array().map(Vec::len), Some(3));
    assert_eq!(data["slots"][2]["swaps"][0]["surcharge"], 3_000);
    let before = db.cafe_combo(&fx.kombo).unwrap();

    // deleted remotely (data null), then re-created from the payload
    db.with_conn(|conn| apply_remote_combo(conn, &fx.kombo, None)).unwrap();
    assert!(db.cafe_combo(&fx.kombo).unwrap().is_none());
    let map = data.as_object().cloned().expect("object");
    assert!(db.with_conn(|conn| apply_remote_combo(conn, &fx.kombo, Some(&map))).unwrap());
    assert_eq!(db.cafe_combo(&fx.kombo).unwrap(), before);

    // a component this kassa does not know yet: deferred, nothing written
    let mut unknown = map.clone();
    unknown.insert("slots".into(), json!([{"name": "", "qty": 1, "default_product_id": "nope", "swaps": []}]));
    assert!(!db.with_conn(|conn| apply_remote_combo(conn, &fx.kombo, Some(&unknown))).unwrap());
    assert_eq!(db.cafe_combo(&fx.kombo).unwrap(), before);
    // invalid data is a validation error
    let mut bad = map.clone();
    bad.insert("slots".into(), json!([{"name": "", "qty": 0, "default_product_id": fx.cola, "swaps": []}]));
    assert!(db.with_conn(|conn| apply_remote_combo(conn, &fx.kombo, Some(&bad))).is_err());

    // through the generic pull path (newer than the local version): applied, no echo queued
    let pending = db.pending_outbox_count().unwrap();
    let payload = json!({"kind": "combo", "key": fx.kombo, "data": Value::Null, "updated_at": "2099-01-01T00:00:00Z"});
    let out = db
        .with_conn(|conn| {
            let mut defer = Vec::new();
            super::super::config_sync::apply_remote(conn, &payload, &mut defer)
        })
        .unwrap();
    assert!(matches!(out, RemoteOutcome::Applied { .. }), "{out:?}");
    assert!(db.cafe_combo(&fx.kombo).unwrap().is_none());
    assert_eq!(db.pending_outbox_count().unwrap(), pending);
}

fn deactivate(db: &Database, pid: &str) {
    db.with_conn(|c| {
        c.execute("UPDATE products SET is_active = 0 WHERE id = ?1", rusqlite::params![pid])?;
        Ok(())
    })
    .expect("deactivate");
}

#[test]
fn inactive_component_names_the_dead_pick_or_default() {
    let d = def();
    assert!(inactive_component(&d, &[]).is_none());
    assert!(inactive_component(&d, &[ComboSlotPick { slot_no: 1, product_id: "fanta".into(), surcharge: None }]).is_none());
    // an explicitly picked swap that was deactivated is refused (never silently swapped)
    let off = inactive_component(&d, &[ComboSlotPick { slot_no: 1, product_id: "choy".into(), surcharge: None }]);
    assert_eq!(off.map(|c| c.product_id.as_str()), Some("choy"));
    assert_eq!(inactive_names(&d), vec!["CHOY".to_string()]);
    // a deactivated default: refused when the pick resolves to it, fine when an active swap is picked
    let mut d2 = def();
    d2.slots[1].choices[0].is_active = false;
    assert_eq!(inactive_component(&d2, &[]).map(|c| c.product_id.as_str()), Some("cola"));
    assert!(inactive_component(&d2, &[ComboSlotPick { slot_no: 1, product_id: "fanta".into(), surcharge: None }]).is_none());
}

#[test]
fn checkout_refuses_a_combo_with_a_deactivated_component() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, true);
    let fx = setup(&db);
    deactivate(&db, &fx.fries);
    let err = try_sell(&db, vec![(&fx.kombo, 1)], None).expect_err("fries deactivated");
    assert!(matches!(err, DbError::Validation(ref m) if m.contains("Kartoshka fri") && m.contains("o'chirilgan")), "{err:?}");
    assert_eq!((stock(&db, &fx.fries), stock(&db, &fx.cola)), (20, 10), "nothing moved");
    assert_eq!(inactive_names(&db.cafe_combo(&fx.kombo).unwrap().expect("combo")), vec!["Kartoshka fri".to_string()], "editor warning");

    // a deactivated picked swap is refused too (not sold as the default behind the cashier's back)
    let db = Database::open_in_memory().unwrap();
    enable(&db, true);
    let fx = setup(&db);
    deactivate(&db, &fx.fanta);
    let err = try_sell(&db, vec![(&fx.kombo, 1)], Some(meta_with(vec![fanta_pick(&fx)]))).expect_err("fanta deactivated");
    assert!(matches!(err, DbError::Validation(ref m) if m.contains("Fanta")), "{err:?}");
    // without the pick the default cola is still fine
    try_sell(&db, vec![(&fx.kombo, 1)], None).expect("defaults sell");
}

#[test]
fn short_components_sell_with_the_owner_approval() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, true);
    let fx = setup(&db);
    // 11 combos need 11 cola, there are 10: refused without approval, sold (cola at -1) with it
    assert!(try_sell(&db, vec![(&fx.kombo, 11)], None).is_err());
    let shift = db.ensure_open_shift("Ali", 0).expect("shift");
    let sale = db
        .complete_sale_oversell_approved(
            CheckoutInput { price_list_id: String::new(),
                split: None,
                shift_id: shift.id,
                cashier_name: "Ali".into(),
                payment_method: PaymentMethod::Cash,
                customer_name: String::new(),
                customer_phone: String::new(),
                discount_uzs: 0,
                paid_uzs: 0,
                items: vec![CheckoutItemInput { product_id: fx.kombo.clone(), sold_as_pack: false, input_qty: 11, marking_code: None, variant_id: None }],
                cafe: None,
            },
            Some("Egasi"),
        )
        .expect("approved");
    assert_eq!(sale.items.len(), 1);
    assert_eq!(stock(&db, &fx.cola), -1);
    assert_eq!(stock(&db, &fx.fries), 9);
}

#[test]
fn live_pick_follows_the_definition_and_the_module() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, true);
    let fx = setup(&db);
    let fanta = vec![ComboSlotPick { slot_no: 2, product_id: fx.fanta.clone(), surcharge: None }];
    let p = db.cafe_combo_live_pick(&fx.kombo, &fanta, false).unwrap().expect("combo");
    assert_eq!(p.surcharge(), 3_000);
    assert!(db.cafe_combo_live_pick(&fx.kombo, &fanta, true).unwrap().is_none(), "a pack line is no combo at checkout");
    assert!(db.cafe_combo_live_pick(&fx.cola, &[], false).unwrap().is_none(), "not a combo");

    // the surcharge changes on another kassa: the live pick has the new one (what checkout charges)
    let mut s = slots(&fx.burger, &fx.fries, &fx.cola, &fx.fanta);
    s[2].swaps[0].surcharge = 5_000;
    db.cafe_combo_save(&fx.kombo, &s).unwrap();
    let p = db.cafe_combo_live_pick(&fx.kombo, &fanta, false).unwrap().expect("combo");
    assert_eq!(p.surcharge(), 5_000);
    let sale = try_sell(&db, vec![(&fx.kombo, 1)], Some(meta_with(vec![fanta_pick(&fx)]))).expect("sale");
    assert_eq!(sale.items[0].unit_price, combo_unit_price(45_000, &p), "screen price = checkout price");

    // module off: checkout sells the product plainly, so the live pick is gone
    enable(&db, false);
    assert!(!db.cafe_combos_active());
    assert!(db.cafe_combo_live_pick(&fx.kombo, &fanta, false).unwrap().is_none());
}

#[test]
fn a_combo_can_not_be_made_stock_tracked_and_a_refused_save_keeps_track_stock() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, true);
    let fx = setup(&db);
    let err = db.set_track_stock(&fx.kombo, true).expect_err("combo stays stockless");
    assert!(matches!(err, DbError::Validation(ref m) if m.contains("Kombo")), "{err:?}");
    assert!(!db.product_tracks_stock(&fx.kombo).unwrap());
    db.set_track_stock(&fx.cola, true).expect("a plain product may");

    // a refused definition (weighed component) must not flip the product to stockless on its own
    let kombo2 = product(&db, "Kombo 2", "4780000200086", "dona", 0, 0, 60_000);
    assert!(db.product_tracks_stock(&kombo2).unwrap());
    let upserts_before = db
        .fetch_pending_outbox(1000)
        .unwrap()
        .into_iter()
        .filter(|e| e.event_type == "product_upsert" && e.payload["id"] == kombo2.as_str())
        .count();
    let bad = vec![ComboSlotInput { name: String::new(), qty: 1, default_product_id: fx.meat.clone(), swaps: vec![] }];
    assert!(db.cafe_combo_save(&kombo2, &bad).is_err());
    assert!(db.product_tracks_stock(&kombo2).unwrap(), "unchanged");
    let upserts_after = db
        .fetch_pending_outbox(1000)
        .unwrap()
        .into_iter()
        .filter(|e| e.event_type == "product_upsert" && e.payload["id"] == kombo2.as_str())
        .count();
    assert_eq!(upserts_before, upserts_after, "no track_stock upsert queued");
    // a valid definition flips it in the same transaction
    let ok = vec![ComboSlotInput { name: String::new(), qty: 1, default_product_id: fx.cola.clone(), swaps: vec![] }];
    db.cafe_combo_save(&kombo2, &ok).unwrap();
    assert!(!db.product_tracks_stock(&kombo2).unwrap());
}

#[test]
fn pulled_combo_with_a_weighed_or_nested_component_is_refused_or_deferred() {
    let db = Database::open_in_memory().unwrap();
    let fx = setup(&db);
    let before = db.cafe_combo(&fx.kombo).unwrap();
    let data = |pid: &str| {
        json!({"product_id": fx.kombo, "slots": [{"name": "", "qty": 1, "default_product_id": pid, "swaps": []}]})
            .as_object()
            .cloned()
            .expect("object")
    };
    // weighed component (the editor never allows it): a validation error (reported as malformed), nothing written
    let weighed = data(&fx.meat);
    assert!(matches!(db.with_conn(|c| apply_remote_combo(c, &fx.kombo, Some(&weighed))), Err(DbError::Validation(_))));
    assert_eq!(db.cafe_combo(&fx.kombo).unwrap(), before);
    // a component that is a combo here: deferred (its own "no longer a combo" event may still come)
    let kombo2 = product(&db, "Kombo 2", "4780000200093", "dona", 0, 0, 60_000);
    db.cafe_combo_save(&kombo2, &[ComboSlotInput { name: String::new(), qty: 1, default_product_id: fx.cola.clone(), swaps: vec![] }]).unwrap();
    let nested = data(&kombo2);
    assert!(!db.with_conn(|c| apply_remote_combo(c, &fx.kombo, Some(&nested))).unwrap());
    assert_eq!(db.cafe_combo(&fx.kombo).unwrap(), before);
    // a deactivated component is accepted (checkout refuses to sell it)
    deactivate(&db, &fx.fries);
    let inactive = data(&fx.fries);
    assert!(db.with_conn(|c| apply_remote_combo(c, &fx.kombo, Some(&inactive))).unwrap());
}

#[test]
fn a_line_keeps_its_add_time_surcharge_through_checkout() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, true);
    let fx = setup(&db);
    let raw = vec![ComboSlotPick { slot_no: 2, product_id: fx.fanta.clone(), surcharge: None }];
    // added to a table / cart now: the pick snapshots the 3 000 surcharge
    let added = db.cafe_combo_live_pick(&fx.kombo, &raw, false).unwrap().expect("combo");
    let stored = added.slot_picks();
    assert_eq!(stored, vec![ComboSlotPick { slot_no: 2, product_id: fx.fanta.clone(), surcharge: Some(3_000) }]);
    // the owner raises it to 5 000 afterwards
    let mut s = slots(&fx.burger, &fx.fries, &fx.cola, &fx.fanta);
    s[2].swaps[0].surcharge = 5_000;
    db.cafe_combo_save(&fx.kombo, &s).unwrap();
    let again = db.cafe_combo_live_pick(&fx.kombo, &stored, false).unwrap().expect("combo");
    assert_eq!(again, added, "rebuilt from the stored picks: same price, same picks");
    let line = ComboLineInput { item_index: 0, product_id: fx.kombo.clone(), picks: stored };
    let sale = try_sell(&db, vec![(&fx.kombo, 1)], Some(meta_with(vec![line]))).expect("sale");
    assert_eq!(sale.items[0].unit_price, 45_000 + 3_000, "checkout charges the snapshot too");
    // a pick without a snapshot (raw input) pays today's surcharge
    let sale = try_sell(&db, vec![(&fx.kombo, 1)], Some(meta_with(vec![fanta_pick(&fx)]))).expect("sale");
    assert_eq!(sale.items[0].unit_price, 45_000 + 5_000);
}

#[test]
fn unresolved_picks_are_kept_verbatim_without_a_surcharge() {
    let picks = vec![
        ComboSlotPick { slot_no: 1, product_id: "fanta".into(), surcharge: Some(3_000) },
        ComboSlotPick { slot_no: 0, product_id: "burger".into(), surcharge: None },
    ];
    let p = unresolved_pick(&picks, |id| (id == "fanta").then(|| "Fanta".to_string())).expect("pick");
    assert_eq!(p.surcharge(), 0, "checkout sells the product plainly");
    assert_eq!(picks_key(&p.slot_picks()), picks_key(&picks), "saved back unchanged");
    assert_eq!(p.items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["burger", "Fanta"]);
    assert!(unresolved_pick(&[], |_| None).is_none());
}

#[test]
fn picks_key_is_canonical_and_round_trips() {
    let p = |slot: i64, id: &str| ComboSlotPick { slot_no: slot, product_id: id.into(), surcharge: None };
    assert_eq!(picks_key(&[]), "");
    assert_eq!(picks_key(&[p(1, "  ")]), "", "blank picks are no picks");
    // order-independent, one pick per slot (first wins), trimmed
    let a = picks_key(&[p(1, "fanta"), p(0, " burger ")]);
    let b = picks_key(&[p(0, "burger"), p(1, "fanta"), p(1, "cola")]);
    assert_eq!(a, b);
    assert_eq!(picks_from_key(&a), vec![p(0, "burger"), p(1, "fanta")]);
    assert!(picks_from_key("").is_empty());
    assert!(picks_from_key("{not json").is_empty(), "broken text = default components");
}

#[test]
fn waiter_picks_are_checked_against_the_definition() {
    let d = def();
    let p = |slot: i64, id: &str| ComboSlotPick { slot_no: slot, product_id: id.into(), surcharge: None };
    assert_eq!(validate_picks("Kombo", &d, &[], |_| true), Ok(vec![]));
    assert_eq!(validate_picks("Kombo", &d, &[p(1, "fanta")], |_| true), Ok(vec![p(1, "fanta")]));
    assert_eq!(validate_picks("Kombo", &d, &[p(1, "cola"), p(0, "burger")], |_| false), Ok(vec![p(0, "burger"), p(1, "cola")]), "defaults always");
    for (bad, why) in [
        (vec![p(7, "cola")], "unknown slot"),
        (vec![p(1, "burger")], "product of another slot"),
        (vec![p(1, "choy")], "inactive swap"),
        (vec![p(1, "fanta"), p(1, "cola")], "slot twice"),
    ] {
        assert!(validate_picks("Kombo", &d, &bad, |_| true).is_err(), "{why}");
    }
    assert!(validate_picks("Kombo", &d, &[p(1, "fanta")], |_| false).is_err(), "sold-out swap");
}
