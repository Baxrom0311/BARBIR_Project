//! Cafe / fast-food core: features, schema, stockless dishes, order numbers, service charge, kitchen ticket.
use super::features::{CafeFeatures, KEY_CAFE_FEATURES};
use super::kitchen::{build_kitchen_ticket_escpos, build_kitchen_ticket_tspl, print_kitchen_ticket};
use super::menu::CafeMenuItemInput;
use super::orders::{insert_order_tx, order_day_of, CafeLineMeta, CafeOrderLine, CafeOrderMeta, CafeOrderRecord};
use crate::db::products::UpsertProductInput;
use crate::db::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod, SaleRecord};
use crate::db::{Database, DbError};
use crate::hardware::receipt_config::ReceiptConfig;

fn product(db: &Database, name: &str, barcode: &str, price: i64, cost: i64, stock: i64) -> String {
    db.upsert_product(UpsertProductInput {
        id: None,
        name: name.into(),
        barcode: barcode.into(),
        pack_barcode: None,
        category: "Taomlar".into(),
        pack_qty: 1,
        stock_qty: stock,
        min_stock_qty: 0,
        cost_price: cost,
        sale_price: price,
        pack_sale_price: None,
        is_marked: false,
    })
    .expect("product")
    .id
}

fn item(pid: &str, qty: i64) -> CheckoutItemInput {
    CheckoutItemInput { product_id: pid.into(), sold_as_pack: false, input_qty: qty, marking_code: None, variant_id: None }
}

fn sell(db: &Database, items: Vec<CheckoutItemInput>, discount: i64, cafe: Option<CafeOrderMeta>) -> Result<SaleRecord, DbError> {
    let shift = db.ensure_open_shift("Ali", 0).expect("shift");
    db.complete_sale(CheckoutInput { price_list_id: String::new(),
        split: None,
        shift_id: shift.id,
        cashier_name: "Ali".into(),
        payment_method: PaymentMethod::Cash,
        customer_name: String::new(),
        customer_phone: String::new(),
        discount_uzs: discount,
        paid_uzs: 0,
        items,
        cafe,
    })
}

fn meta(order_type: &str, service: i64) -> CafeOrderMeta {
    CafeOrderMeta { order_type: order_type.into(), service_charge_uzs: service, ..CafeOrderMeta::default() }
}

/// A fast-food with "Qoldiqsiz taomlar" on: only then a `track_stock = 0` dish is sold without stock.
fn enable_stockless(db: &Database) {
    CafeFeatures::preset("fastfood").save(db).expect("features");
}

fn stock_of(db: &Database, pid: &str) -> i64 {
    db.get_product_by_id(pid).expect("product").stock_qty
}

fn sale_payload(db: &Database, sale_id: &str) -> serde_json::Value {
    db.fetch_pending_outbox(500)
        .expect("outbox")
        .into_iter()
        .find(|e| e.event_type == "sale" && e.entity_id == sale_id)
        .expect("sale event")
        .payload
}

// ---- features ----

#[test]
fn features_defaults_corrupt_json_and_presets() {
    let db = Database::open_in_memory().unwrap();
    let d = CafeFeatures::load(&db);
    assert_eq!(d, CafeFeatures::default());
    assert_eq!(d.business_type, "shop");
    assert!(!d.is_cafe());
    assert_eq!(d.kitchen_copies, 1);

    db.set_setting(KEY_CAFE_FEATURES, "{broken").unwrap();
    assert_eq!(CafeFeatures::load(&db), CafeFeatures::default(), "corrupt JSON -> shop");
    db.set_setting(KEY_CAFE_FEATURES, r#"{"business_type":"pizza","kitchen_copies":9,"service_charge_pct":80}"#).unwrap();
    let clamped = CafeFeatures::load(&db);
    assert_eq!((clamped.business_type.as_str(), clamped.kitchen_copies, clamped.service_charge_pct), ("shop", 3, 30));

    let ff = CafeFeatures::preset("fastfood");
    assert!(ff.is_cafe() && ff.menu_grid && ff.order_numbers && ff.order_types && ff.item_notes);
    assert!(ff.kitchen_printer && ff.sell_without_stock && !ff.delivery);
    assert_eq!(ff.service_charge_pct, 0);
    let cafe = CafeFeatures::preset("cafe");
    assert_eq!(cafe.business_type, "cafe");
    assert_eq!(cafe.service_charge_pct, 10);
    assert!(cafe.service_charge_dine_in_only && cafe.menu_grid && cafe.kitchen_printer);
    assert_eq!(CafeFeatures::preset("shop"), CafeFeatures::default());
    assert_eq!(CafeFeatures::preset("???"), CafeFeatures::default());

    let v = CafeFeatures::version();
    cafe.save(&db).unwrap();
    assert!(CafeFeatures::version() > v);
    let unstamped = |mut f: CafeFeatures| {
        assert!(!f.updated_at.is_empty(), "save stamps updated_at");
        f.updated_at.clear();
        f
    };
    assert_eq!(unstamped(CafeFeatures::load(&db)), cafe);

    let mut bad = CafeFeatures::preset("fastfood");
    bad.service_charge_pct = 31;
    assert!(bad.save(&db).is_err());
    bad.service_charge_pct = 0;
    bad.kitchen_copies = 0;
    assert!(bad.save(&db).is_err());
    bad.kitchen_copies = 1;
    bad.business_type = "bar".into();
    assert!(bad.save(&db).is_err());
    assert_eq!(unstamped(CafeFeatures::load(&db)), cafe, "a rejected save keeps the stored features");

    assert_eq!(cafe.service_charge_for(45_000, "dine_in"), 4_500);
    assert_eq!(cafe.service_charge_for(45_000, "takeaway"), 0, "dine-in only");
    assert_eq!(CafeFeatures::default().service_charge_for(45_000, "dine_in"), 0);
}

#[test]
fn service_charge_rounds_down_so_the_30_pct_cap_never_rejects_the_sale() {
    let mut f = CafeFeatures::preset("cafe");
    f.service_charge_pct = 30;
    for base in [1_i64, 3, 5, 7, 45_001, 33_335, 99_999] {
        let charge = f.service_charge_for(base, "dine_in");
        assert!(charge * 100 <= base * 30, "base {base}: charge {charge} over the cap");
        assert!((charge + 1) * 100 > base * 30, "base {base}: charge {charge} is the floor");
    }
    assert_eq!(f.service_charge_for(45_001, "dine_in"), 13_500, "13 500.3 -> 13 500");
    f.service_charge_pct = 10;
    assert_eq!(f.service_charge_for(45_005, "dine_in"), 4_500, "4 500.5 -> 4 500 (down, not half up)");
    assert_eq!(f.service_charge_for(9, "dine_in"), 0);
}

#[test]
fn kitchen_printer_language_is_saved_normalized_and_validated() {
    let db = Database::open_in_memory().unwrap();
    let mut f = CafeFeatures::preset("fastfood");
    assert!(!f.kitchen_tspl(), "ESC/POS is the default");
    f.kitchen_printer_language = "TSPL".into();
    assert!(f.kitchen_tspl());
    f.save(&db).unwrap();
    assert_eq!(CafeFeatures::load(&db).kitchen_printer_language, "tspl");
    f.kitchen_printer_language = "escpos".into();
    f.save(&db).unwrap();
    assert_eq!(CafeFeatures::load(&db).kitchen_printer_language, "", "escpos is stored as the default");
    f.kitchen_printer_language = "zpl".into();
    assert!(f.save(&db).is_err());
    db.set_setting(KEY_CAFE_FEATURES, r#"{"business_type":"cafe","kitchen_printer_language":"zpl"}"#).unwrap();
    assert_eq!(CafeFeatures::load(&db).kitchen_printer_language, "", "unknown stored value -> ESC/POS");
}

#[test]
fn remote_features_last_writer_wins_by_updated_at() {
    use super::features::remote_features_newer;
    assert!(remote_features_newer("", "2026-12-26T10:00:00+00:00"), "older client: accepted");
    assert!(remote_features_newer("2026-12-26T09:00:00Z", ""));
    assert!(remote_features_newer("2026-12-26T10:00:01Z", "2026-12-26T10:00:00+00:00"));
    assert!(!remote_features_newer("2026-12-26T10:00:00Z", "2026-12-26T10:00:00+00:00"), "tie: ignored");
    assert!(!remote_features_newer("2026-12-26T09:59:59Z", "2026-12-26T10:00:00Z"));
    assert!(remote_features_newer("2026-12-26T15:00:01+05:00", "2026-12-26T10:00:00Z"), "offsets compared as instants");
}

// ---- schema ----

#[test]
fn migrate_twice_is_idempotent_and_shop_products_track_stock() {
    let db = Database::open_in_memory().unwrap();
    db.with_conn(|c| {
        super::schema::migrate(c)?;
        super::schema::migrate(c)?;
        Ok(())
    })
    .unwrap();
    let pid = product(&db, "Cola", "4780000000101", 10_000, 7_000, 5);
    let tiles = db.cafe_menu().unwrap();
    let t = tiles.iter().find(|t| t.product_id == pid).expect("tile");
    assert!(t.track_stock, "new products keep stock tracking (default 1)");
    assert!(t.send_to_kitchen);
    assert_eq!(t.stock_qty, 5);
}

// ---- stockless dishes ----

#[test]
fn stockless_dish_sells_with_zero_stock_and_stock_is_unchanged() {
    let db = Database::open_in_memory().unwrap();
    enable_stockless(&db);
    let lavash = product(&db, "Lavash katta", "4780000000202", 28_000, 12_000, 0);
    db.set_track_stock(&lavash, false).unwrap();
    let sale = sell(&db, vec![item(&lavash, 2)], 0, Some(meta("takeaway", 0))).expect("dish sells without stock");
    assert_eq!(sale.total_uzs, 56_000);
    assert_eq!(stock_of(&db, &lavash), 0, "no decrement for track_stock = 0");

    // the toggle is queued for the cloud with `track_stock`
    let up = db
        .fetch_pending_outbox(500)
        .unwrap()
        .into_iter()
        .filter(|e| e.event_type == "product_upsert" && e.entity_id == lavash)
        .last()
        .expect("product_upsert");
    assert_eq!(up.payload["track_stock"], false);
    assert_eq!(up.payload["stock_qty"], 0);

    // a refund of the dish does not invent stock either
    db.refund_sale(&sale.id, "Ali").unwrap();
    assert_eq!(stock_of(&db, &lavash), 0);
}

#[test]
fn tracked_product_is_still_rejected_when_stock_is_short() {
    let db = Database::open_in_memory().unwrap();
    let cola = product(&db, "Cola", "4780000000303", 10_000, 7_000, 1);
    assert!(matches!(sell(&db, vec![item(&cola, 2)], 0, Some(meta("dine_in", 0))), Err(DbError::Validation(_))));
    let empty = product(&db, "Fanta", "4780000000310", 10_000, 7_000, 0);
    assert!(matches!(sell(&db, vec![item(&empty, 1)], 0, None), Err(DbError::Validation(_))));
    // tracked goods still decrement
    sell(&db, vec![item(&cola, 1)], 0, Some(meta("dine_in", 0))).unwrap();
    assert_eq!(stock_of(&db, &cola), 0);
}

// ---- order numbers ----

#[test]
fn order_day_is_the_tashkent_calendar_day() {
    assert_eq!(order_day_of("2026-12-26T10:00:00+00:00"), "2026-12-26");
    // 19:30 UTC is 00:30 next day in Tashkent (UTC+5)
    assert_eq!(order_day_of("2026-12-26T19:30:00Z"), "2026-12-27");
    assert_eq!(order_day_of("garbage").len(), 10, "unparsable -> today");
}

#[test]
fn daily_order_number_increments_and_restarts_on_a_new_day() {
    let db = Database::open_in_memory().unwrap();
    enable_stockless(&db);
    let dish = product(&db, "Hot-dog", "4780000000404", 15_000, 5_000, 0);
    db.set_track_stock(&dish, false).unwrap();
    let a = sell(&db, vec![item(&dish, 1)], 0, Some(meta("dine_in", 0))).unwrap();
    let b = sell(&db, vec![item(&dish, 1)], 0, Some(meta("dine_in", 0))).unwrap();
    let (oa, ob) = (a.cafe.clone().expect("order"), b.cafe.clone().expect("order"));
    assert_eq!((oa.order_no, ob.order_no), (1, 2));
    assert_eq!(oa.order_day, ob.order_day);
    assert_eq!(db.cafe_orders_today(10).unwrap().iter().map(|o| o.order_no).collect::<Vec<_>>(), vec![2, 1]);
    assert_eq!(db.cafe_order_by_sale(&a.id).unwrap(), Some(oa.clone()));
    assert_eq!(db.get_sale_with_items(&a.id).unwrap().unwrap().cafe, Some(oa));

    // A shop sale has no order; give it one dated on another day: numbering starts again at 1.
    let plain = sell(&db, vec![item(&dish, 1)], 0, None).unwrap();
    assert!(plain.cafe.is_none());
    assert!(db.cafe_order_by_sale(&plain.id).unwrap().is_none());
    let next_day = db
        .with_conn(|c| {
            let tx = c.transaction()?;
            let o = insert_order_tx(&tx, &plain.id, &meta("takeaway", 0), "2030-01-02T08:00:00Z")?;
            tx.commit()?;
            Ok(o)
        })
        .unwrap();
    assert_eq!((next_day.order_no, next_day.order_day.as_str()), (1, "2030-01-02"));
    assert_eq!(next_day.order_type, "takeaway");
}

#[test]
fn two_lines_of_one_dish_keep_their_own_notes_on_the_kitchen_order() {
    let db = Database::open_in_memory().unwrap();
    let lavash = product(&db, "Lavash", "4780000000529", 28_000, 12_000, 10);
    // Cart: "Lavash (piyozsiz)", "Lavash" (plain), "Lavash x2 (achchiq)" — one note per cart line.
    let line = |qty: i64, note: &str| CafeLineMeta { product_id: lavash.clone(), qty, note: note.into(), kitchen_sent_qty: 0 };
    let m = CafeOrderMeta { lines: vec![line(1, "piyozsiz"), line(1, ""), line(2, "achchiq")], ..meta("takeaway", 0) };
    let sale = sell(&db, vec![item(&lavash, 1), item(&lavash, 1), item(&lavash, 2)], 0, Some(m)).unwrap();
    let o = sale.cafe.expect("order");
    let lines: Vec<(i64, &str)> = o.lines.iter().map(|l| (l.qty, l.note.as_str())).collect();
    assert_eq!(lines, vec![(1, "piyozsiz"), (1, ""), (2, "achchiq")]);
}

#[test]
fn notes_and_kitchen_flags_follow_the_menu() {
    let db = Database::open_in_memory().unwrap();
    enable_stockless(&db);
    let lavash = product(&db, "Lavash", "4780000000505", 28_000, 12_000, 0);
    db.set_track_stock(&lavash, false).unwrap();
    let cola = product(&db, "Cola", "4780000000512", 10_000, 7_000, 10);
    db.cafe_menu_upsert(&CafeMenuItemInput { product_id: cola.clone(), send_to_kitchen: false, ..Default::default() })
        .unwrap();
    assert!(db
        .cafe_menu_upsert(&CafeMenuItemInput { product_id: cola.clone(), tile_color: "red".into(), ..Default::default() })
        .is_err());
    assert!(db.cafe_menu_upsert(&CafeMenuItemInput { product_id: "nope".into(), ..Default::default() }).is_err());

    let m = CafeOrderMeta {
        order_type: "something-else".into(),
        note: "tezroq".into(),
        lines: vec![CafeLineMeta { product_id: lavash.clone(), qty: 2, note: "piyozsiz".into(), kitchen_sent_qty: 0 }],
        ..CafeOrderMeta::default()
    };
    let sale = sell(&db, vec![item(&lavash, 2), item(&cola, 1)], 0, Some(m)).unwrap();
    let o = sale.cafe.expect("order");
    assert_eq!(o.order_type, "dine_in", "unknown type is stored as dine_in");
    assert_eq!(o.note, "tezroq");
    assert_eq!(o.lines.len(), 2);
    assert_eq!((o.lines[0].name.as_str(), o.lines[0].qty, o.lines[0].note.as_str(), o.lines[0].to_kitchen), ("Lavash", 2, "piyozsiz", true));
    assert!(!o.lines[1].to_kitchen, "drink stays out of the kitchen");

    // hidden tiles leave the menu
    db.cafe_menu_upsert(&CafeMenuItemInput { product_id: cola.clone(), is_visible: false, ..Default::default() }).unwrap();
    assert!(db.cafe_menu().unwrap().iter().all(|t| t.product_id != cola));
}

// ---- service charge ----

#[test]
fn service_charge_is_validated_and_added_to_every_total() {
    let db = Database::open_in_memory().unwrap();
    enable_stockless(&db);
    let dish = product(&db, "Osh", "4780000000606", 20_000, 8_000, 0);
    db.set_track_stock(&dish, false).unwrap();

    // > 30% of the receipt after discount, or negative: rejected
    assert!(matches!(sell(&db, vec![item(&dish, 1)], 0, Some(meta("dine_in", 6_001))), Err(DbError::Validation(_))));
    assert!(matches!(sell(&db, vec![item(&dish, 1)], 5_000, Some(meta("dine_in", 4_501))), Err(DbError::Validation(_))));
    assert!(matches!(sell(&db, vec![item(&dish, 1)], 0, Some(meta("dine_in", -1))), Err(DbError::Validation(_))));

    let shift_before = db.ensure_open_shift("Ali", 0).unwrap();
    let sale = sell(&db, vec![item(&dish, 1)], 5_000, Some(meta("dine_in", 4_500))).unwrap();
    assert_eq!(sale.subtotal_uzs, 20_000);
    assert_eq!(sale.total_uzs, 19_500, "20 000 - 5 000 + 4 500");
    assert_eq!((sale.cash_uzs, sale.paid_uzs, sale.change_uzs), (19_500, 19_500, 0));
    assert_eq!(sale.net_profit_uzs, 19_500 - 8_000, "service charge is revenue with no cost");
    assert_eq!(sale.cafe.as_ref().map(|o| o.service_charge_uzs), Some(4_500));

    let shift = db.get_shift_by_id(&shift_before.id).unwrap().unwrap();
    assert_eq!(shift.total_cash_sales - shift_before.total_cash_sales, 19_500);
    assert_eq!(shift.expected_cash - shift_before.expected_cash, 19_500);
    assert_eq!(shift.net_profit - shift_before.net_profit, 11_500);

    let payload = sale_payload(&db, &sale.id);
    assert_eq!(payload["total_uzs"], 19_500);
    assert_eq!(payload["cafe"]["service_charge_uzs"], 4_500);
    assert_eq!(payload["cafe"]["order_no"], 1);
}

#[test]
fn shop_sale_payload_has_no_cafe_key() {
    let db = Database::open_in_memory().unwrap();
    let cola = product(&db, "Cola", "4780000000707", 10_000, 7_000, 10);
    let sale = sell(&db, vec![item(&cola, 1)], 0, None).unwrap();
    assert!(sale.cafe.is_none());
    let payload = sale_payload(&db, &sale.id);
    assert!(payload.get("cafe").is_none(), "{payload}");
    assert!(payload.get("total_uzs").is_some());
    // CheckoutInput without cafe serializes without the key too
    let input = CheckoutInput { price_list_id: String::new(),
        split: None,
        shift_id: "s".into(),
        cashier_name: "k".into(),
        payment_method: PaymentMethod::Cash,
        customer_name: String::new(),
        customer_phone: String::new(),
        discount_uzs: 0,
        paid_uzs: 0,
        items: vec![],
        cafe: None,
    };
    assert!(serde_json::to_value(&input).unwrap().get("cafe").is_none());
}

#[test]
fn shop_receipt_is_unchanged_and_cafe_receipt_shows_order_and_service() {
    let db = Database::open_in_memory().unwrap();
    enable_stockless(&db);
    let dish = product(&db, "Osh", "4780000000808", 20_000, 8_000, 0);
    db.set_track_stock(&dish, false).unwrap();
    let sale = sell(&db, vec![item(&dish, 1)], 0, Some(meta("takeaway", 2_000))).unwrap();
    let cfg = ReceiptConfig::default();
    let bytes = crate::hardware::printer::build_receipt_escpos("Kafe", "", &sale, &cfg, None);
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("BUYURTMA #1"), "{text}");
    assert!(text.contains("OLIB KETISH"), "{text}");
    assert!(text.contains("Xizmat haqi 10%:"), "{text}");

    let mut plain = sale.clone();
    plain.cafe = None;
    let shop = String::from_utf8_lossy(&crate::hardware::printer::build_receipt_escpos("Kafe", "", &plain, &cfg, None)).to_string();
    assert!(!shop.contains("BUYURTMA") && !shop.contains("Xizmat haqi") && !shop.contains("Oraliq jami"), "{shop}");
}

// ---- kitchen ticket ----

fn sample_order(lines: Vec<CafeOrderLine>) -> CafeOrderRecord {
    CafeOrderRecord {
        id: "o1".into(),
        sale_id: "s1".into(),
        order_no: 27,
        order_day: "2026-12-26".into(),
        order_type: "takeaway".into(),
        table_label: String::new(),
        note: "tezroq".into(),
        service_charge_uzs: 0,
        kitchen_status: "pending".into(),
        created_at: "2026-12-26T09:05:00Z".into(),
        lines,
        loyalty: None,
        delivery: None,
    }
}

fn line(name: &str, qty: i64, note: &str, to_kitchen: bool) -> CafeOrderLine {
    CafeOrderLine { product_id: format!("p-{name}"), name: name.into(), qty, note: note.into(), to_kitchen, kitchen_sent_qty: 0, components: Vec::new() }
}

#[test]
fn kitchen_ticket_has_number_notes_and_no_prices() {
    let order = sample_order(vec![
        line("Lavash katta", 2, "piyozsiz", true),
        line("Hot-dog", 1, "", true),
        line("Cola 1L", 1, "", false),
    ]);
    let bytes = build_kitchen_ticket_escpos("Kafe", &order, "Ali", &ReceiptConfig::default());
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("OSHXONA"), "{text}");
    assert!(text.contains("BUYURTMA #27"), "{text}");
    assert!(text.contains("OLIB KETISH"), "{text}");
    assert!(text.contains(" 2 x  Lavash katta"), "{text}");
    assert!(text.contains("! piyozsiz"), "{text}");
    assert!(text.contains("Izoh: tezroq"), "{text}");
    assert!(text.contains("26.12.2026 14:05"), "Tashkent time: {text}");
    assert!(text.contains("Kassir: Ali"), "{text}");
    assert!(!text.contains("Cola"), "drinks stay off the kitchen ticket: {text}");
    assert!(!text.contains("so'm") && !text.contains("JAMI"), "no prices: {text}");
    assert!(!bytes.windows(2).any(|w| w == [0x1B, 0x70]), "never opens the drawer");

    let tspl = String::from_utf8_lossy(&build_kitchen_ticket_tspl("Kafe", &order, "Ali", &ReceiptConfig::default())).to_string();
    assert!(tspl.starts_with("SIZE ") && tspl.contains("BUYURTMA #27") && tspl.contains("piyozsiz"), "{tspl}");
}

#[test]
fn drink_only_order_or_missing_printer_is_skipped() {
    let db = Database::open_in_memory().unwrap();
    let cola = product(&db, "Cola", "4780000000909", 10_000, 7_000, 10);
    db.cafe_menu_upsert(&CafeMenuItemInput { product_id: cola.clone(), send_to_kitchen: false, ..Default::default() })
        .unwrap();
    let sale = sell(&db, vec![item(&cola, 1)], 0, Some(meta("dine_in", 0))).unwrap();
    let order = sale.cafe.expect("order");
    assert_eq!(order.kitchen_status, "pending");

    let mut features = CafeFeatures::preset("fastfood");
    features.kitchen_printer_name = "XP-80C (oshxona)".into();
    let out = print_kitchen_ticket(&db, &features, &order, "Ali");
    assert!(!out.sent_to_hardware);
    assert_eq!(db.cafe_order_by_sale(&sale.id).unwrap().unwrap().kitchen_status, "skipped");

    // a dish but no printer name
    enable_stockless(&db);
    let dish = product(&db, "Lavash", "4780000000916", 28_000, 12_000, 0);
    db.set_track_stock(&dish, false).unwrap();
    let sale2 = sell(&db, vec![item(&dish, 1)], 0, Some(meta("dine_in", 0))).unwrap();
    let order2 = sale2.cafe.expect("order");
    features.kitchen_printer_name = "  ".into();
    let out2 = print_kitchen_ticket(&db, &features, &order2, "Ali");
    assert!(!out2.sent_to_hardware);
    assert_eq!(db.cafe_order_by_sale(&sale2.id).unwrap().unwrap().kitchen_status, "skipped");

    assert!(db.cafe_set_kitchen_status(&order2.id, "printed").is_ok());
    assert!(db.cafe_set_kitchen_status(&order2.id, "burnt").is_err());
    assert!(db.cafe_set_kitchen_status("missing", "printed").is_err());
}

fn kitchen_events(db: &Database, order_id: &str) -> Vec<serde_json::Value> {
    db.fetch_pending_outbox(500)
        .expect("outbox")
        .into_iter()
        .filter(|e| e.event_type == super::orders::KITCHEN_STATUS_EVENT && e.entity_id == order_id)
        .map(|e| e.payload)
        .collect()
}

#[test]
fn kitchen_status_change_is_queued_after_the_sale_for_the_server() {
    let db = Database::open_in_memory().unwrap();
    enable_stockless(&db);
    let dish = product(&db, "Lavash", "4780000000923", 28_000, 12_000, 0);
    db.set_track_stock(&dish, false).unwrap();
    let sale = sell(&db, vec![item(&dish, 1)], 0, Some(meta("takeaway", 0))).unwrap();
    let order = sale.cafe.expect("order");
    // the sale went out with "pending": nothing else queued yet
    assert_eq!(sale_payload(&db, &sale.id)["cafe"]["kitchen_status"], "pending");
    assert!(kitchen_events(&db, &order.id).is_empty());

    db.cafe_set_kitchen_status(&order.id, "failed").unwrap();
    let evs = kitchen_events(&db, &order.id);
    assert_eq!(evs.len(), 1);
    assert_eq!(evs[0]["order_id"], order.id.as_str());
    assert_eq!(evs[0]["sale_id"], sale.id.as_str());
    assert_eq!(evs[0]["kitchen_status"], "failed");
    assert!(chrono::DateTime::parse_from_rfc3339(evs[0]["updated_at"].as_str().unwrap_or("")).is_ok());

    // the same status again is not re-sent; a successful reprint is
    db.cafe_set_kitchen_status(&order.id, "failed").unwrap();
    assert_eq!(kitchen_events(&db, &order.id).len(), 1);
    db.cafe_set_kitchen_status(&order.id, "printed").unwrap();
    let evs = kitchen_events(&db, &order.id);
    assert_eq!(evs.len(), 2);
    assert_eq!(evs[1]["kitchen_status"], "printed");

    // the event follows its sale in the outbox (the server must see the order first)
    let all = db.fetch_pending_outbox(500).unwrap();
    let sale_pos = all.iter().position(|e| e.event_type == "sale" && e.entity_id == sale.id).expect("sale");
    let ks_pos = all.iter().position(|e| e.event_type == super::orders::KITCHEN_STATUS_EVENT).expect("kitchen");
    assert!(sale_pos < ks_pos);

    // an invalid or unknown order queues nothing
    assert!(db.cafe_set_kitchen_status(&order.id, "burnt").is_err());
    assert!(db.cafe_set_kitchen_status("missing", "failed").is_err());
    assert_eq!(kitchen_events(&db, &order.id).len(), 2);
}

#[test]
fn cafe_refund_names_its_sale_but_a_shop_refund_payload_is_unchanged() {
    let db = Database::open_in_memory().unwrap();
    let cola = product(&db, "Cola", "4780000000930", 10_000, 7_000, 10);
    let cafe_sale = sell(&db, vec![item(&cola, 1)], 0, Some(meta("dine_in", 0))).unwrap();
    let shop_sale = sell(&db, vec![item(&cola, 1)], 0, None).unwrap();

    let r1 = db.refund_sale(&cafe_sale.id, "Ali").unwrap();
    let r2 = db.refund_sale(&shop_sale.id, "Ali").unwrap();
    let p1 = sale_payload(&db, &r1.id);
    let p2 = sale_payload(&db, &r2.id);
    assert_eq!(p1["is_refund"], true);
    assert_eq!(p1["refund_of_sale_id"], cafe_sale.id.as_str());
    assert!(p2.get("refund_of_sale_id").is_none(), "shop refund payload keeps its old shape: {p2}");
    // the original sales never carry the key
    assert!(sale_payload(&db, &cafe_sale.id).get("refund_of_sale_id").is_none());
    assert!(sale_payload(&db, &shop_sale.id).get("refund_of_sale_id").is_none());
}

#[test]
fn reprint_prints_the_whole_order_marked_and_never_downgrades_a_printed_status() {
    use super::kitchen::{build_kitchen_reprint_escpos, has_kitchen_lines, has_reprint_lines, reprint_status};
    let line = |name: &str, qty: i64, sent: i64, to_kitchen: bool| CafeOrderLine {
        product_id: name.to_lowercase(),
        name: name.into(),
        qty,
        note: String::new(),
        to_kitchen,
        kitchen_sent_qty: sent,
        components: Vec::new(),
    };
    // A table order whose every dish was already sent in unpaid rounds.
    let order = CafeOrderRecord {
        id: "o1".into(),
        sale_id: "s1".into(),
        order_no: 31,
        order_day: "2026-12-26".into(),
        order_type: "dine_in".into(),
        table_label: "5".into(),
        note: String::new(),
        service_charge_uzs: 0,
        kitchen_status: "printed".into(),
        created_at: crate::db::now_iso(),
        lines: vec![line("Lavash", 3, 3, true), line("Somsa", 2, 2, true), line("Cola", 1, 0, false)],
        loyalty: None,
        delivery: None,
    };
    assert!(!has_kitchen_lines(&order), "the normal ticket has nothing left");
    assert!(has_reprint_lines(&order), "a reprint still has the dishes");
    let text = String::from_utf8_lossy(&build_kitchen_reprint_escpos(
        &order,
        "Ali",
        &ReceiptConfig::default(),
        &std::collections::HashSet::new(),
    ))
    .to_string();
    for want in ["QAYTA CHOP", "BUYURTMA #31", " 3 x  Lavash", " 2 x  Somsa"] {
        assert!(text.contains(want), "missing {want:?}: {text}");
    }
    assert!(!text.contains("Cola") && !text.contains("QO'SHIMCHA"), "{text}");

    assert_eq!(reprint_status("printed", true), Some("printed"));
    assert_eq!(reprint_status("printed", false), None, "a failed reprint keeps printed");
    assert_eq!(reprint_status("failed", false), Some("failed"));
    assert_eq!(reprint_status("skipped", true), Some("printed"));
}

// ---- sync: cafe_features push/pull, remote track_stock and remote dish sales ----

fn remote(event_type: &str, payload: serde_json::Value) -> crate::db::remote::RemoteEvent {
    crate::db::remote::RemoteEvent {
        seq: 0,
        event_id: crate::db::new_id(),
        device_id: "other-kassa".into(),
        event_type: event_type.into(),
        entity_id: String::new(),
        payload,
        created_at: crate::db::now_iso(),
    }
}

#[test]
fn features_save_is_queued_and_a_pulled_document_is_applied_without_requeue() {
    let db = Database::open_in_memory().unwrap();
    let mut mine = CafeFeatures::preset("fastfood");
    mine.kitchen_printer_name = "Oshxona XP".into();
    mine.save(&db).unwrap();
    let events: Vec<_> =
        db.fetch_pending_outbox(500).unwrap().into_iter().filter(|e| e.event_type == "cafe_features").collect();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].payload["business_type"], "fastfood");
    assert_eq!(events[0].payload["kitchen_printer_name"], "Oshxona XP");

    let mut theirs = CafeFeatures::preset("cafe");
    theirs.kitchen_printer_name = "Boshqa kompyuter printeri".into();
    let out = db.apply_remote_event(&remote("cafe_features", serde_json::to_value(&theirs).unwrap()), "me").unwrap();
    assert!(matches!(out, crate::db::remote::RemoteOutcome::Applied { .. }), "{out:?}");
    let now = CafeFeatures::load(&db);
    assert_eq!(now.business_type, "cafe");
    assert_eq!(now.service_charge_pct, 10);
    assert_eq!(now.kitchen_printer_name, "Oshxona XP", "the local printer name stays");
    let queued = db.fetch_pending_outbox(500).unwrap().into_iter().filter(|e| e.event_type == "cafe_features").count();
    assert_eq!(queued, 1, "a pulled document is not pushed back");
    assert!(!events[0].payload["updated_at"].as_str().unwrap_or_default().is_empty(), "the pushed profile is stamped");

    // last writer wins: a stamped profile, then an older and an equally old one are ignored
    let mut newer = CafeFeatures::preset("cafe");
    newer.service_charge_pct = 15;
    newer.kitchen_printer_language = "tspl".into();
    newer.updated_at = "2100-01-01T10:00:00+00:00".into();
    db.apply_remote_event(&remote("cafe_features", serde_json::to_value(&newer).unwrap()), "me").unwrap();
    assert_eq!(CafeFeatures::load(&db).service_charge_pct, 15);
    assert_eq!(CafeFeatures::load(&db).kitchen_printer_language, "", "the local kitchen printer language stays");
    for (pct, at) in [(20, "2099-12-31T10:00:00Z"), (25, "2100-01-01T10:00:00Z")] {
        let mut stale = CafeFeatures::preset("cafe");
        stale.service_charge_pct = pct;
        stale.updated_at = at.into();
        let out = db.apply_remote_event(&remote("cafe_features", serde_json::to_value(&stale).unwrap()), "me").unwrap();
        assert_eq!(out, crate::db::remote::RemoteOutcome::Ignored, "{at}");
        assert_eq!(CafeFeatures::load(&db).service_charge_pct, 15, "{at}: stale profile ignored");
    }

    // invalid document: malformed, local features unchanged
    let out = db
        .apply_remote_event(&remote("cafe_features", serde_json::json!({"business_type": "bar"})), "me")
        .unwrap();
    assert!(matches!(out, crate::db::remote::RemoteOutcome::Malformed(_)), "{out:?}");
    assert_eq!(CafeFeatures::load(&db).business_type, "cafe");
}

#[test]
fn pulled_product_track_stock_and_dish_sales_from_other_kassas() {
    let db = Database::open_in_memory().unwrap();
    enable_stockless(&db);
    let dish = product(&db, "Lavash", "4780000001005", 28_000, 12_000, 0);
    let cola = product(&db, "Cola", "4780000001012", 10_000, 7_000, 10);

    let mut payload = serde_json::to_value(db.get_product_by_id(&dish).unwrap()).unwrap();
    payload["updated_at"] = serde_json::Value::from((chrono::Utc::now() + chrono::Duration::seconds(60)).to_rfc3339());
    payload["track_stock"] = serde_json::Value::from(false);
    db.apply_remote_event(&remote("product_upsert", payload.clone()), "me").unwrap();
    let tile = |pid: &str| db.cafe_menu().unwrap().into_iter().find(|t| t.product_id == pid).expect("tile");
    assert!(!tile(&dish).track_stock);

    // absent field keeps the local value
    payload["updated_at"] = serde_json::Value::from((chrono::Utc::now() + chrono::Duration::seconds(120)).to_rfc3339());
    payload.as_object_mut().unwrap().remove("track_stock");
    db.apply_remote_event(&remote("product_upsert", payload), "me").unwrap();
    assert!(!tile(&dish).track_stock);

    let sale = serde_json::json!({
        "is_refund": false,
        "items": [
            {"product_id": dish.as_str(), "barcode": "4780000001005", "base_qty": 2},
            {"product_id": cola.as_str(), "barcode": "4780000001012", "base_qty": 3}
        ]
    });
    db.apply_remote_event(&remote("sale", sale), "me").unwrap();
    assert_eq!(stock_of(&db, &dish), 0, "dish stock untouched");
    assert_eq!(stock_of(&db, &cola), 7, "tracked goods still decrement");
}

// ---- menu management (product form switches, "Menyu tartibi", stockless dishes in Ombor) ----

#[test]
fn menu_item_getter_move_and_stockless_ids() {
    let db = Database::open_in_memory().unwrap();
    let lavash = product(&db, "Lavash", "4780000002001", 25_000, 10_000, 0);
    let burger = product(&db, "Burger", "4780000002002", 30_000, 12_000, 0);
    let somsa = product(&db, "Somsa", "4780000002003", 8_000, 3_000, 0);

    // never configured -> None; a stored row comes back as written
    assert_eq!(db.cafe_menu_item(&lavash).unwrap(), None);
    assert_eq!(db.cafe_menu_item("nope").unwrap(), None);
    db.cafe_menu_upsert(&CafeMenuItemInput {
        product_id: lavash.clone(),
        sort_order: 5,
        tile_color: "#EF4444".into(),
        is_visible: false,
        send_to_kitchen: false,
    })
    .unwrap();
    let got = db.cafe_menu_item(&lavash).unwrap().expect("row");
    assert_eq!(got.sort_order, 5);
    assert_eq!(got.tile_color, "#EF4444");
    assert!(!got.is_visible && !got.send_to_kitchen);

    // track_stock getter + stockless ids
    assert!(db.product_tracks_stock(&burger).unwrap());
    assert!(db.product_tracks_stock("nope").unwrap(), "unknown counts as tracked");
    assert!(db.stockless_product_ids().unwrap().is_empty(), "shops: nothing stockless");
    db.set_track_stock(&burger, false).unwrap();
    assert!(!db.product_tracks_stock(&burger).unwrap());
    let ids = db.stockless_product_ids().unwrap();
    assert!(ids.contains(&burger) && ids.len() == 1);

    // stockless dishes stay out of the low / out-of-stock counts and filters
    let kpis = db.get_warehouse_kpis().unwrap();
    assert_eq!(kpis.out_of_stock_count, 2, "Lavash + Somsa; the dish Burger is not counted");
    let out = db.search_products("", crate::db::products::ProductFilter::OutOfStock, None, 100).unwrap();
    assert!(out.iter().all(|p| p.id != burger), "dish not listed as Tugagan");

    // visible menu (lavash hidden): Burger, Somsa by name; move Somsa up, then it is first
    let order = |db: &Database| db.cafe_menu().unwrap().into_iter().map(|t| t.product_id).collect::<Vec<_>>();
    assert_eq!(order(&db), vec![burger.clone(), somsa.clone()]);
    assert!(!db.cafe_menu_move(&burger, true).unwrap(), "already first");
    assert!(!db.cafe_menu_move(&lavash, true).unwrap(), "hidden tile is not in the menu");
    assert!(db.cafe_menu_move(&somsa, true).unwrap());
    assert_eq!(order(&db), vec![somsa.clone(), burger.clone()]);
    assert!(!db.cafe_menu_move(&burger, false).unwrap(), "already last");
    assert!(db.cafe_menu_move(&somsa, false).unwrap());
    assert_eq!(order(&db), vec![burger.clone(), somsa.clone()]);
    // renumbering keeps the other settings of existing rows
    db.cafe_menu_upsert(&CafeMenuItemInput { product_id: somsa.clone(), tile_color: "#3B82F6".into(), send_to_kitchen: false, ..Default::default() })
        .unwrap();
    assert!(db.cafe_menu_move(&somsa, true).unwrap());
    let s = db.cafe_menu_item(&somsa).unwrap().expect("row");
    assert_eq!((s.sort_order, s.tile_color.as_str(), s.send_to_kitchen, s.is_visible), (0, "#3B82F6", false, true));
    assert_eq!(db.cafe_menu_item(&burger).unwrap().expect("row").sort_order, 10);
    assert_eq!(db.cafe_menu_item(&lavash).unwrap().expect("row").sort_order, 5, "hidden tile untouched");
}

// ---- one stock rule for checkout, refund and pulled sales (track_stock alone means nothing in a shop) ----

fn stock_moved_flags(db: &Database, sale_id: &str) -> Vec<i64> {
    db.with_conn(|c| {
        let mut st = c.prepare("SELECT stock_moved FROM sale_items WHERE sale_id = ?1 ORDER BY rowid")?;
        let v = st.query_map([sale_id], |r| r.get::<_, i64>(0))?.collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    })
    .unwrap()
}

#[test]
fn track_stock_zero_still_moves_stock_in_a_shop_and_the_refund_is_symmetric() {
    let db = Database::open_in_memory().unwrap();
    let somsa = product(&db, "Somsa", "4780000003001", 8_000, 3_000, 10);
    db.set_track_stock(&somsa, false).unwrap();
    // shop: the stock is checked and decremented
    assert!(matches!(sell(&db, vec![item(&somsa, 11)], 0, None), Err(DbError::Validation(_))));
    let sale = sell(&db, vec![item(&somsa, 5)], 0, None).unwrap();
    assert_eq!(stock_of(&db, &somsa), 5);
    assert_eq!(stock_moved_flags(&db, &sale.id), vec![1]);
    // the rule changes before the refund: the refund still mirrors the sale (+5)
    enable_stockless(&db);
    let refund = db.refund_sale(&sale.id, "Ali").unwrap();
    assert_eq!(stock_of(&db, &somsa), 10);
    assert_eq!(stock_moved_flags(&db, &refund.id), vec![1]);
    // the sync payload carries no new field
    let payload = sale_payload(&db, &sale.id);
    assert!(payload["items"][0].get("stock_moved").is_none(), "{payload}");
}

#[test]
fn stockless_sale_refund_moves_nothing_even_after_the_module_is_switched_off() {
    let db = Database::open_in_memory().unwrap();
    enable_stockless(&db);
    let lavash = product(&db, "Lavash", "4780000003002", 28_000, 12_000, 3);
    db.set_track_stock(&lavash, false).unwrap();
    let cola = product(&db, "Cola", "4780000003003", 10_000, 7_000, 4);
    let sale = sell(&db, vec![item(&lavash, 2), item(&cola, 1)], 0, None).unwrap();
    assert_eq!((stock_of(&db, &lavash), stock_of(&db, &cola)), (3, 3));
    assert_eq!(stock_moved_flags(&db, &sale.id), vec![0, 1]);
    // "Qoldiqsiz taomlar" off: new sales of the dish need stock again ...
    let mut f = CafeFeatures::preset("fastfood");
    f.sell_without_stock = false;
    f.save(&db).unwrap();
    sell(&db, vec![item(&lavash, 1)], 0, None).unwrap();
    assert_eq!(stock_of(&db, &lavash), 2);
    // ... but the refund of the old receipt does not invent stock for the dish
    db.refund_sale(&sale.id, "Ali").unwrap();
    assert_eq!((stock_of(&db, &lavash), stock_of(&db, &cola)), (2, 4));
}

#[test]
fn stock_moved_column_is_back_filled_from_track_stock_once() {
    let db = Database::open_in_memory().unwrap();
    let dish = product(&db, "Osh", "4780000003004", 20_000, 8_000, 5);
    let cola = product(&db, "Cola", "4780000003005", 10_000, 7_000, 5);
    let sale = sell(&db, vec![item(&dish, 1), item(&cola, 1)], 0, None).unwrap();
    db.with_conn(|c| {
        // an old database: no column yet, and the dish is stockless (old rule: no stock moved)
        c.execute_batch("ALTER TABLE sale_items DROP COLUMN stock_moved")?;
        c.execute("UPDATE products SET track_stock = 0 WHERE id = ?1", [&dish])?;
        super::schema::migrate(c)?;
        super::schema::migrate(c)?;
        Ok(())
    })
    .unwrap();
    assert_eq!(stock_moved_flags(&db, &sale.id), vec![0, 1]);
}

#[test]
fn open_order_marking_code_column_is_added_to_an_old_database() {
    use super::open_orders::{CafeTableInput, OpenOrderLineInput};
    let db = Database::open_in_memory().unwrap();
    let beer = product(&db, "Pivo", "4780000003007", 15_000, 9_000, 5);
    let table = db.cafe_table_upsert(&CafeTableInput { label: "9".into(), seats: 4, ..Default::default() }).unwrap();
    let order = db.cafe_open_order_create(&table.id, "Ali").unwrap();
    let plain = OpenOrderLineInput { product_id: beer.clone(), qty: 2, ..Default::default() };
    db.cafe_open_order_save_lines(&order.id, &[plain]).unwrap();
    db.with_conn(|c| {
        // an old database: open orders stored before the column existed
        c.execute_batch("ALTER TABLE cafe_open_order_lines DROP COLUMN marking_code")?;
        super::schema::migrate(c)?;
        super::schema::migrate(c)?;
        Ok(())
    })
    .unwrap();
    let stored = db.cafe_open_order(&order.id).unwrap().expect("order");
    assert_eq!(stored.lines.len(), 1);
    assert_eq!((stored.lines[0].qty, stored.lines[0].marking_code.as_deref()), (2, None), "old lines read as unmarked");

    // a marked bottle keeps its code exactly as scanned (GS1 separator included); a blank code is "not marked"
    let code = "0104780000003007215abc\u{1d}93xyz".to_string();
    let marked = OpenOrderLineInput { product_id: beer.clone(), qty: 1, marking_code: Some(code.clone()), ..Default::default() };
    let blank = OpenOrderLineInput { product_id: beer, qty: 1, marking_code: Some("  ".into()), ..Default::default() };
    db.cafe_open_order_save_lines(&order.id, &[marked, blank]).unwrap();
    let stored = db.cafe_open_order(&order.id).unwrap().expect("order");
    let codes: Vec<Option<&str>> = stored.lines.iter().map(|l| l.marking_code.as_deref()).collect();
    assert_eq!(codes, vec![Some(code.as_str()), None]);
}

#[test]
fn order_notes_fit_the_server_byte_limit() {
    let db = Database::open_in_memory().unwrap();
    enable_stockless(&db);
    let dish = product(&db, "Lavash", "4780000003006", 28_000, 12_000, 0);
    db.set_track_stock(&dish, false).unwrap();
    let emoji = "\u{1F600}".repeat(200); // 200 characters, 800 bytes
    let m = CafeOrderMeta {
        order_type: "dine_in".into(),
        note: emoji.clone(),
        lines: vec![CafeLineMeta { product_id: dish.clone(), qty: 1, note: "ш".repeat(300), kitchen_sent_qty: 0 }],
        ..CafeOrderMeta::default()
    };
    let o = sell(&db, vec![item(&dish, 1)], 0, Some(m)).unwrap().cafe.expect("order");
    assert!(o.note.len() <= 500 && o.note.chars().count() == 125, "{}", o.note.len());
    assert_eq!(o.lines[0].note.chars().count(), 200, "200 Cyrillic chars = 400 bytes: the character limit wins");
    assert!(o.lines[0].note.len() <= 500);
}

#[test]
fn phone_track_stock_toggle_alone_is_applied_and_forwarded() {
    let db = Database::open_in_memory().unwrap();
    let dish = product(&db, "Lavash", "4780000003007", 28_000, 12_000, 0);
    let bread = product(&db, "Non", "4780000003008", 3_000, 2_000, 50);
    let prod = db.get_product_by_id(&dish).unwrap();
    let apply = |ev: &str, track: Option<bool>| {
        db.with_conn(|c| {
            let tx = c.transaction()?;
            let r = Database::merge_phone_product_edit_in(&tx, &prod, ev, track)?;
            tx.commit()?;
            Ok(r)
        })
        .unwrap()
    };
    let queued = |ev: &str| db.fetch_pending_outbox(500).unwrap().into_iter().find(|e| e.id == ev);

    // nothing else changed, only "Qoldiqsiz taom": applied locally and forwarded under the phone's event id
    let (n, warnings) = apply("ph-1", Some(false));
    assert_eq!((n, warnings.len()), (1, 0));
    assert!(!db.product_tracks_stock(&dish).unwrap());
    let ev = queued("ph-1").expect("forwarded");
    assert_eq!(ev.event_type, "product_upsert");
    assert_eq!(ev.payload["track_stock"], false);
    assert_eq!(ev.payload["stock_qty"], 0);
    // the same value again, or no flag at all: nothing to do
    assert_eq!(apply("ph-2", Some(false)).0, 0);
    assert!(queued("ph-2").is_none());
    assert_eq!(apply("ph-3", None).0, 0);
    assert!(queued("ph-3").is_none());

    // a recipe dish is never switched to stock tracking from the phone either
    db.cafe_set_recipe(&dish, &[super::recipes::RecipeLineInput { ingredient_id: bread.clone(), qty_base: 1 }]).unwrap();
    let (n, warnings) = apply("ph-4", Some(true));
    assert_eq!((n, warnings.len()), (0, 1));
    assert!(!db.product_tracks_stock(&dish).unwrap());
    assert!(queued("ph-4").is_none());
}
