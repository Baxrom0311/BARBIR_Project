//! Kirim (partiya) with best-before dates, the expiring-products helper and the local product-form details.
use super::intake::{normalize_expiry_date, ExpiringProduct, IntakeInput, EXPIRY_SOON_DAYS};
use super::products::{Product, UpsertProductInput};
use super::*;
use chrono::NaiveDate;

fn product(db: &Database, name: &str, barcode: &str, pack_qty: i64, stock: i64) -> Product {
    db.upsert_product(UpsertProductInput {
        id: None,
        name: name.into(),
        barcode: barcode.into(),
        pack_barcode: None,
        category: "Sut".into(),
        pack_qty,
        stock_qty: stock,
        min_stock_qty: 6,
        cost_price: 1_000,
        sale_price: 2_000,
        pack_sale_price: None,
        is_marked: false,
    })
    .expect("product")
}

fn line(product_id: &str, packs: i64, units: i64, by_pack: bool, price: i64) -> IntakeInput {
    IntakeInput {
        supplier_id: None,
        supplier_name: "Bottlers".into(),
        product_id: product_id.into(),
        packs_qty: packs,
        units_qty: units,
        entered_as_pack_cost: by_pack,
        entered_price: price,
        paid_uzs: 0,
        notes: "Partiya".into(),
        created_by: "t".into(),
    }
}

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).expect("date")
}

#[test]
fn expiry_date_is_normalised_and_validated() {
    assert_eq!(normalize_expiry_date("").expect("empty"), None);
    assert_eq!(normalize_expiry_date("25.01.2027").expect("dotted"), Some("2027-01-25".to_string()));
    assert_eq!(normalize_expiry_date("2027-01-25").expect("iso"), Some("2027-01-25".to_string()));
    assert!(normalize_expiry_date("31.02.2027").is_err());
    assert!(normalize_expiry_date("25.01.1999").is_err());
    assert!(normalize_expiry_date("abc").is_err());
}

#[test]
fn batch_saves_all_lines_spreads_the_payment_and_books_the_debt() {
    let db = Database::open_in_memory().expect("db");
    let cola = product(&db, "Coca-Cola 1.5L", "4780000000011", 6, 0);
    let qatiq = product(&db, "Qatiq 0.5L", "4780000000022", 10, 18);
    // Coca-Cola: 8 blok x 54 000 = 432 000. Qatiq: 2 blok + 4 dona x 60 000/blok = 120 000 + 4 x 6 000 = 144 000.
    let recs = db
        .record_intake_batch(
            vec![
                (line(&cola.id, 8, 0, true, 54_000), None),
                (line(&qatiq.id, 2, 4, true, 60_000), Some("2027-01-25".to_string())),
            ],
            500_000,
        )
        .expect("batch");
    assert_eq!(recs.len(), 2);
    assert_eq!((recs[0].total_cost, recs[0].paid_uzs, recs[0].debt_uzs), (432_000, 432_000, 0));
    assert_eq!((recs[1].total_cost, recs[1].paid_uzs, recs[1].debt_uzs), (144_000, 68_000, 76_000));
    assert_eq!(db.get_product_by_id(&cola.id).expect("p").stock_qty, 48);
    assert_eq!(db.get_product_by_id(&qatiq.id).expect("p").stock_qty, 18 + 24);
    let sup = db.list_suppliers().expect("suppliers").into_iter().find(|s| s.name == "Bottlers").expect("supplier");
    assert_eq!(sup.debt_uzs, 76_000);
}

#[test]
fn batch_is_all_or_nothing_and_refuses_overpayment() {
    let db = Database::open_in_memory().expect("db");
    let cola = product(&db, "Coca-Cola 1.5L", "4780000000011", 6, 0);
    // second line points at a product that does not exist: nothing may be written
    let bad = db.record_intake_batch(
        vec![(line(&cola.id, 1, 0, true, 54_000), None), (line("missing", 1, 0, true, 1_000), None)],
        0,
    );
    assert!(bad.is_err());
    assert_eq!(db.get_product_by_id(&cola.id).expect("p").stock_qty, 0);
    assert!(db.list_recent_intakes(10).expect("list").is_empty());
    // paying more than the partiya is worth is refused, also without writing anything
    let over = db.record_intake_batch(vec![(line(&cola.id, 1, 0, true, 54_000), None)], 54_001);
    assert!(over.is_err());
    assert_eq!(db.get_product_by_id(&cola.id).expect("p").stock_qty, 0);
    assert!(db.record_intake_batch(vec![], 0).is_err());
}

#[test]
fn expiry_is_stored_listed_and_carried_in_the_sync_payload_only_when_set() {
    let db = Database::open_in_memory().expect("db");
    let a = product(&db, "Qatiq", "4780000000022", 10, 0);
    let b = product(&db, "Non", "4780000000033", 1, 0);
    db.record_intake_batch(
        vec![
            (line(&a.id, 1, 0, true, 60_000), Some("2027-01-25".to_string())),
            (line(&b.id, 0, 5, false, 3_000), None),
        ],
        0,
    )
    .expect("batch");
    let list = db.list_recent_intakes(10).expect("list");
    let qatiq = list.iter().find(|r| r.product_id == a.id).expect("qatiq");
    let non = list.iter().find(|r| r.product_id == b.id).expect("non");
    assert_eq!(qatiq.expiry_date.as_deref(), Some("2027-01-25"));
    assert_eq!(non.expiry_date, None);
    assert_eq!(db.latest_expiry_of(&a.id).expect("exp").as_deref(), Some("2027-01-25"));
    assert_eq!(db.latest_expiry_of(&b.id).expect("exp"), None);

    let payloads: Vec<(String, String)> = db
        .with_conn(|c| {
            let mut st = c.prepare("SELECT entity_id, payload FROM sync_outbox WHERE event_type = 'stock_intake'")?;
            let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .expect("outbox");
    let find = |id: &str| payloads.iter().find(|(e, _)| e == id).map(|(_, p)| p.clone()).expect("payload");
    assert!(find(&qatiq.id).contains("\"expiry_date\":\"2027-01-25\""));
    assert!(!find(&non.id).contains("expiry_date"), "no date = field absent for old receivers");
}

#[test]
fn expiring_products_uses_the_latest_dated_batch_and_only_what_is_in_stock() {
    let db = Database::open_in_memory().expect("db");
    let today = d(2026, 12, 20);
    let soon = product(&db, "Qatiq", "4780000000022", 10, 0);
    let later = product(&db, "Yogurt", "4780000000044", 10, 0);
    let expired = product(&db, "Sut", "4780000000055", 10, 0);
    let empty = product(&db, "Smetana", "4780000000066", 10, 0);
    let undated = product(&db, "Non", "4780000000033", 1, 0);
    db.record_intake_batch(
        vec![
            (line(&soon.id, 1, 0, true, 60_000), Some("2027-01-05".to_string())), // 16 days
            (line(&later.id, 1, 0, true, 60_000), Some("2027-06-01".to_string())),
            (line(&expired.id, 1, 0, true, 60_000), Some("2026-12-15".to_string())), // 5 days ago
            (line(&undated.id, 0, 5, false, 3_000), None),
        ],
        0,
    )
    .expect("batch");
    // a product with a near date but nothing left on the shelf does not count
    db.record_intake_batch(vec![(line(&empty.id, 1, 0, true, 60_000), Some("2026-12-25".to_string()))], 0).expect("batch");
    db.with_conn(|c| {
        c.execute("UPDATE products SET stock_qty = 0 WHERE id = ?1", params![empty.id])?;
        Ok(())
    })
    .expect("sold out");

    let got = db.expiring_products_on(EXPIRY_SOON_DAYS, today).expect("expiring");
    let names: Vec<&str> = got.iter().map(|e| e.product_name.as_str()).collect();
    assert_eq!(names, vec!["Sut", "Qatiq"], "soonest first, expired included, later/undated/empty left out");
    assert_eq!(
        got[0],
        ExpiringProduct { product_id: expired.id.clone(), product_name: "Sut".into(), expiry_date: "2026-12-15".into(), days_left: -5 }
    );
    assert_eq!(got[1].days_left, 16);
    // a shorter window drops Qatiq; a later delivery without that product's old date replaces it
    assert_eq!(db.expiring_products_on(10, today).expect("10d").len(), 1);
    db.record_intake_batch(vec![(line(&soon.id, 1, 0, true, 60_000), Some("2027-09-01".to_string()))], 0).expect("fresh delivery");
    assert_eq!(db.expiring_products_on(EXPIRY_SOON_DAYS, today).expect("again").len(), 1);
    assert!(db.expiring_count(EXPIRY_SOON_DAYS).is_ok());
}

#[test]
fn product_form_details_stay_local_and_the_sku_preview_skips_taken_numbers() {
    let db = Database::open_in_memory().expect("db");
    let p = product(&db, "Coca-Cola 1.5L", "4780000000011", 6, 0);
    assert_eq!(db.product_form_meta(&p.id).expect("meta"), ("Blok".to_string(), String::new()));
    db.set_product_form_meta(&p.id, "Quti", " Coca-Cola Bottlers ").expect("set");
    assert_eq!(db.product_form_meta(&p.id).expect("meta"), ("Quti".to_string(), "Coca-Cola Bottlers".to_string()));
    db.set_product_form_meta(&p.id, "nonsense", "").expect("set");
    assert_eq!(db.product_form_meta(&p.id).expect("meta").0, "Blok");

    // the first product already took SKU 1 automatically
    assert_eq!(p.sku, "1");
    assert_eq!(db.next_free_sku().expect("sku"), "2");
    db.upsert_product_with(
        UpsertProductInput {
            id: None,
            name: "Fanta".into(),
            barcode: "4780000000012".into(),
            pack_barcode: None,
            category: "Ichimliklar".into(),
            pack_qty: 6,
            stock_qty: 0,
            min_stock_qty: 6,
            cost_price: 1_000,
            sale_price: 2_000,
            pack_sale_price: None,
            is_marked: false,
        },
        super::products::ProductExtras { sku: Some("13".into()), is_weighed: None },
    )
    .expect("with sku");
    assert_eq!(db.next_free_sku().expect("sku"), "14");

    let cats = db.list_categories().expect("cats");
    assert!(cats.contains(&"Sut".to_string()) && cats.contains(&"Ichimliklar".to_string()));
}

#[test]
fn journal_shows_one_partiya_as_one_entry_and_weighed_goods_in_kg() {
    let db = Database::open_in_memory().expect("db");
    let a = product(&db, "Coca-Cola 1.5L", "4780000000011", 6, 0);
    let b = product(&db, "Fanta 1L", "4780000000012", 12, 0);
    let olma = db
        .upsert_product_with(
            UpsertProductInput {
                id: None,
                name: "Olma".into(),
                barcode: "2000000000011".into(),
                pack_barcode: None,
                category: "Meva".into(),
                pack_qty: 1,
                stock_qty: 0,
                min_stock_qty: 5_000,
                cost_price: 9_000,
                sale_price: 14_000,
                pack_sale_price: None,
                is_marked: false,
            },
            super::products::ProductExtras { sku: None, is_weighed: Some(true) },
        )
        .expect("weighed");
    db.record_intake_batch(vec![(line(&a.id, 1, 0, true, 54_000), None), (line(&b.id, 2, 0, true, 84_000), None)], 0)
        .expect("partiya");
    // a single line saved on its own (no "Partiya" note) stays a single entry; weighed quantity is grams -> kg
    let mut single = line(&olma.id, 0, 12_500, false, 9_000);
    single.notes = String::new();
    single.supplier_name = "Bog'".into();
    db.record_intake(single).expect("single");
    db.record_writeoff(&olma.id, 2_500, "Singan", "baxrom").expect("writeoff");
    let from = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    let to = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    let j = db.list_journal(&from, &to, 50).expect("journal");
    let kirim: Vec<_> = j.iter().filter(|e| e.kind == 0).collect();
    assert_eq!(kirim.len(), 2, "one partiya entry + one single line: {j:?}");
    let partiya = kirim.iter().find(|e| e.detail.starts_with("Partiya")).expect("partiya entry");
    assert_eq!(partiya.detail, "Partiya: 2 tovar · Bottlers");
    assert_eq!(partiya.amount_uzs, 54_000 + 168_000);
    let single = kirim.iter().find(|e| e.detail.starts_with("Olma")).expect("single entry");
    assert_eq!(single.detail, "Olma +12,5 kg · Bog'");
    let out = j.iter().find(|e| e.kind == 1).expect("writeoff");
    assert_eq!(out.detail, "Olma \u{2212}2,5 kg · Singan");
}

#[test]
fn days_since_last_sale_counts_whole_days_and_skips_never_sold() {
    use super::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod};
    let db = Database::open_in_memory().expect("db");
    db.set_ombor_pin("1111").expect("pin");
    let p = product(&db, "Suv", "4780000000099", 1, 50);
    let never = product(&db, "Sok", "4780000000100", 1, 50);
    let cashier = db.create_staff("Dilnoza", super::staff::ROLE_CASHIER, "2222").expect("cashier");
    let shift = db.open_shift_for(&cashier.id, 0).expect("shift");
    db.complete_sale(CheckoutInput { price_list_id: String::new(), cafe: None,
        split: None,
        shift_id: shift.id.clone(),
        cashier_name: "Dilnoza".into(),
        payment_method: PaymentMethod::Cash,
        customer_name: String::new(),
        customer_phone: String::new(),
        discount_uzs: 0,
        paid_uzs: 0,
        items: vec![CheckoutItemInput { product_id: p.id.clone(), sold_as_pack: false, input_qty: 1, marking_code: None, variant_id: None }],
    })
    .expect("sale");
    let now = chrono::Utc::now();
    let days = db.days_since_last_sale_on(now + chrono::Duration::days(70)).expect("days");
    assert_eq!(days.get(&p.id).copied(), Some(70));
    assert!(!days.contains_key(&never.id), "never sold = absent");
    assert_eq!(db.days_since_last_sale_on(now).expect("days").get(&p.id).copied(), Some(0));
}

#[test]
fn a_product_saved_without_a_category_is_not_filed_under_ichimliklar() {
    let db = Database::open_in_memory().expect("db");
    let p = db
        .upsert_product(UpsertProductInput {
            id: None,
            name: "Qalam".into(),
            barcode: "4780000000777".into(),
            pack_barcode: None,
            category: "  ".into(),
            pack_qty: 1,
            stock_qty: 0,
            min_stock_qty: 1,
            cost_price: 500,
            sale_price: 1_000,
            pack_sale_price: None,
            is_marked: false,
        })
        .expect("product");
    assert_eq!(p.category, super::products::DEFAULT_CATEGORY);
    assert_ne!(p.category, "Ichimliklar");
}
