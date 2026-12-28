//! Product units (dona / kg / litr / metr): saving, migration backfill, a sale of a litre product, remote merge.
use super::products::{Product, ProductExtras, UpsertProductInput};
use super::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod, SaleRecord};
use super::*;

fn input(name: &str, barcode: &str, stock: i64, cost: i64, sale: i64) -> UpsertProductInput {
    UpsertProductInput {
        id: None,
        name: name.into(),
        barcode: barcode.into(),
        pack_barcode: Some("9990001112299".into()), // ignored for measured goods
        category: "Ichimliklar".into(),
        pack_qty: 12, // forced to 1 for measured goods
        stock_qty: stock,
        min_stock_qty: 1_000,
        cost_price: cost,
        sale_price: sale,
        pack_sale_price: None,
        is_marked: false,
    }
}

fn with_unit(db: &Database, name: &str, barcode: &str, unit: &str, stock: i64, cost: i64, sale: i64) -> Product {
    db.upsert_product_with_unit(input(name, barcode, stock, cost, sale), ProductExtras::default(), unit)
        .expect("product with unit")
}

fn sell(db: &Database, product_id: &str, qty: i64) -> Result<SaleRecord, DbError> {
    let shift = db.ensure_open_shift("Kassir", 0).expect("shift");
    db.complete_sale(CheckoutInput { price_list_id: String::new(), cafe: None,
        split: None,
        shift_id: shift.id,
        cashier_name: "Kassir".into(),
        payment_method: PaymentMethod::Card,
        customer_name: String::new(),
        customer_phone: String::new(),
        discount_uzs: 0,
        paid_uzs: 0,
        items: vec![CheckoutItemInput { product_id: product_id.into(), sold_as_pack: false, input_qty: qty, marking_code: None, variant_id: None }],
    })
}

#[test]
fn every_measured_unit_is_saved_weighed_and_travels_in_the_payload() {
    let db = Database::open_in_memory().expect("db");
    for (i, unit) in ["kg", "litr", "metr"].into_iter().enumerate() {
        let p = with_unit(&db, &format!("Tovar {unit}"), &format!("20000000001{i}0"), unit, 0, 1_000, 2_000);
        assert_eq!((p.unit.as_str(), p.is_weighed, p.pack_qty, p.unit_code()), (unit, true, 1, unit));
        let again = db.get_product_by_id(&p.id).expect("reload");
        assert_eq!((again.unit.as_str(), again.is_weighed), (unit, true));
    }
    let dona = with_unit(&db, "Cola", "4780000000999", "dona", 0, 1_000, 2_000);
    assert_eq!((dona.unit.as_str(), dona.is_weighed, dona.unit_code()), ("dona", false, "dona"));
    let litr = db.search_products("litr", crate::db::products::ProductFilter::All, None, 5).expect("search");
    assert_eq!(litr.len(), 1);
    let events = db.fetch_pending_outbox(100).expect("outbox");
    let litr_ev = events
        .iter()
        .find(|e| e.event_type == "product_upsert" && e.entity_id == litr[0].id)
        .expect("product_upsert event");
    assert_eq!(litr_ev.payload["unit"], serde_json::json!("litr"));
    assert_eq!(litr_ev.payload["is_weighed"], serde_json::json!(true));
}

#[test]
fn old_payloads_without_unit_still_parse_and_weighed_means_kg() {
    let p: Product = serde_json::from_value(serde_json::json!({
        "id": "x", "name": "Olma", "barcode": "2000000000011", "pack_barcode": null, "category": "Mevalar",
        "pack_qty": 1, "min_stock_qty": 0, "cost_price": 1, "sale_price": 2, "pack_sale_price": null,
        "is_marked": false, "is_active": true, "created_at": "", "updated_at": "", "is_weighed": true
    }))
    .expect("old payload");
    assert_eq!((p.unit.as_str(), p.unit_code()), ("", "kg"));
}

#[test]
fn migration_backfills_the_unit_of_old_databases() {
    let db = Database::open_in_memory().expect("db");
    let kg = with_unit(&db, "Olma", "2000000000011", "kg", 0, 1_000, 2_000);
    let plain = with_unit(&db, "Cola", "4780000000011", "dona", 0, 1_000, 2_000);
    db.with_conn(|c| {
        // an old database: no `unit` column yet
        c.execute("ALTER TABLE products DROP COLUMN unit", [])?;
        Database::migrate_product_search(c)?;
        // running it again must not touch anything
        Database::migrate_product_search(c)?;
        Ok(())
    })
    .expect("migration");
    assert_eq!(db.get_product_by_id(&kg.id).expect("kg").unit, "kg");
    assert_eq!(db.get_product_by_id(&plain.id).expect("dona").unit, "dona");
}

#[test]
fn a_litre_product_is_sold_in_partial_litres() {
    let db = Database::open_in_memory().expect("db");
    // 10 litres in stock, 5 000 so'm cost and 8 000 so'm sale price per litre
    let milk = with_unit(&db, "Sut (litr)", "2000000000120", "litr", 10_000, 5_000, 8_000);
    let sale = sell(&db, &milk.id, 1_250).expect("sale");
    let it = &sale.items[0];
    assert!(it.is_weighed && !it.sold_as_pack);
    assert_eq!(it.unit_code(), "litr");
    assert_eq!((it.input_qty, it.base_qty, it.unit_price, it.unit_cost), (1_250, 1_250, 8_000, 5_000));
    assert_eq!((it.line_total, it.line_profit), (10_000, 3_750));
    assert_eq!(it.qty_label(), "1,250 litr");
    assert_eq!(it.qty_price_label(), "1,250 litr x 8 000");
    assert_eq!(db.get_product_by_id(&milk.id).expect("p").stock_qty, 8_750);

    // the receipt text names the unit
    let bytes = crate::hardware::printer::build_receipt_escpos(
        "Do'kon",
        "",
        &sale,
        &crate::hardware::receipt_config::ReceiptConfig::default(),
        None,
    );
    let text = String::from_utf8_lossy(&bytes).to_string();
    assert!(text.contains("1,250 litr x 8 000"), "{text}");

    // a reloaded receipt keeps the unit
    let loaded = db.get_sale_with_items(&sale.id).expect("load").expect("some");
    assert_eq!(loaded.items[0].unit_code(), "litr");
    assert_eq!(loaded.items[0].qty_label(), "1,250 litr");

    // overselling is refused in litres
    let err = sell(&db, &milk.id, 9_000).unwrap_err().to_string();
    assert!(err.contains("8,75 litr") && err.contains("9 litr"), "{err}");

    // a refund brings the litres back and keeps the unit
    let refund = db.refund_sale(&sale.id, "Kassir").expect("refund");
    assert_eq!(refund.items[0].unit_code(), "litr");
    assert_eq!(db.get_product_by_id(&milk.id).expect("p").stock_qty, 10_000);
}

#[test]
fn a_metre_product_sells_by_the_millimetre_thousandth() {
    let db = Database::open_in_memory().expect("db");
    let rope = with_unit(&db, "Arqon", "2000000000137", "metr", 20_000, 1_000, 3_000);
    let sale = sell(&db, &rope.id, 7_500).expect("sale");
    assert_eq!(sale.items[0].qty_label(), "7,500 metr");
    assert_eq!(sale.total_uzs, 22_500);
}

#[test]
fn the_unit_never_flips_on_a_product_with_stock() {
    let db = Database::open_in_memory().expect("db");
    let p = with_unit(&db, "Suv", "2000000000144", "kg", 5_000, 1_000, 2_000);
    let mut edit = input("Suv", "2000000000144", 5_000, 1_000, 2_000);
    edit.id = Some(p.id.clone());
    let err = db.upsert_product_with_unit(edit.clone(), ProductExtras::default(), "litr").unwrap_err();
    assert!(matches!(err, DbError::Validation(_)));
    assert_eq!(db.get_product_by_id(&p.id).expect("p").unit, "kg");
    // the same unit is fine
    assert!(db.upsert_product_with_unit(edit, ProductExtras::default(), "kg").is_ok());
}

#[test]
fn a_remote_edit_without_unit_keeps_the_local_litre_unit() {
    let db = Database::open_in_memory().expect("db");
    let milk = with_unit(&db, "Sut", "2000000000151", "litr", 4_000, 5_000, 8_000);
    let mut remote = db.get_product_by_id(&milk.id).expect("p");
    remote.unit = String::new(); // old client: only `is_weighed`
    remote.name = "Sut yangi".into();
    remote.updated_at = (chrono::Utc::now() + chrono::Duration::seconds(60)).to_rfc3339();
    db.merge_remote_products(&[remote]).expect("merge");
    let got = db.get_product_by_id(&milk.id).expect("p");
    assert_eq!((got.name.as_str(), got.unit.as_str(), got.is_weighed), ("Sut yangi", "litr", true));
}

#[test]
fn scale_labels_find_only_kg_products() {
    let db = Database::open_in_memory().expect("db");
    let kg = with_unit(&db, "Olma", "2000000000168", "kg", 0, 1_000, 2_000);
    let litr = with_unit(&db, "Sut", "2000000000175", "litr", 0, 1_000, 2_000);
    let plu_of = |p: &Product| p.sku.parse::<u64>().expect("numeric sku");
    assert_eq!(db.find_weighed_by_plu(plu_of(&kg)).expect("find").map(|p| p.id), Some(kg.id.clone()));
    assert!(db.find_weighed_by_plu(plu_of(&litr)).expect("find").is_none());
}
