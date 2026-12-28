//! Weighed goods (grams): checkout, refund, receipts, intake, writeoff, remote events, KPIs.
use super::intake::IntakeInput;
use super::products::{Product, ProductExtras, UpsertProductInput};
use super::remote::{RemoteEvent, RemoteOutcome};
use super::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod, SaleRecord};
use super::*;
use serde_json::{json, Value};

fn weighed_input(name: &str, barcode: &str, stock_g: i64, cost: i64, sale: i64) -> UpsertProductInput {
    UpsertProductInput {
        id: None,
        name: name.into(),
        barcode: barcode.into(),
        pack_barcode: Some("9990001112223".into()), // must be ignored for weighed goods
        category: "Mevalar".into(),
        pack_qty: 12,                               // must be forced to 1
        stock_qty: stock_g,
        min_stock_qty: 5_000,
        cost_price: cost,
        sale_price: sale,
        pack_sale_price: Some(99_000),              // must be ignored
        is_marked: false,
    }
}

fn weighed(db: &Database, name: &str, barcode: &str, stock_g: i64, cost: i64, sale: i64) -> Product {
    db.upsert_product_with(
        weighed_input(name, barcode, stock_g, cost, sale),
        ProductExtras { sku: None, is_weighed: Some(true) },
    )
    .expect("weighed product")
}

fn sell(db: &Database, items: Vec<(&str, i64, bool)>) -> Result<SaleRecord, DbError> {
    let shift = db.ensure_open_shift("Kassir", 0).expect("shift");
    db.complete_sale(CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
        shift_id: shift.id,
        cashier_name: "Kassir".into(),
        payment_method: PaymentMethod::Card,
        customer_name: String::new(),
        customer_phone: String::new(),
        discount_uzs: 0,
        paid_uzs: 0,
        items: items
            .into_iter()
            .map(|(pid, qty, pack)| CheckoutItemInput {
                product_id: pid.into(),
                sold_as_pack: pack,
                input_qty: qty,
                marking_code: None, variant_id: None,
            })
            .collect(),
    })
}

fn stock(db: &Database, id: &str) -> i64 {
    db.get_product_by_id(id).expect("product").stock_qty
}

#[test]
fn weighed_product_forces_pack_qty_one_and_drops_pack_fields() {
    let db = Database::open_in_memory().expect("db");
    let p = weighed(&db, "Olma", "2000000000011", 20_000, 8_000, 12_000);
    assert!(p.is_weighed);
    assert_eq!((p.pack_qty, p.pack_barcode.clone(), p.pack_sale_price), (1, None, None));
    assert_eq!(p.sku, "1");
    // Editing it again keeps the rules.
    let again = db
        .upsert_product_with(
            UpsertProductInput { id: Some(p.id.clone()), ..weighed_input("Olma", "2000000000011", 20_000, 8_000, 12_000) },
            ProductExtras::default(),
        )
        .expect("edit");
    assert_eq!((again.pack_qty, again.pack_barcode, again.pack_sale_price), (1, None, None));
    // Absurd stock is refused.
    let err = db
        .upsert_product_with(
            weighed_input("Nok", "2000000000028", crate::weight::MAX_WEIGHT_G + 1, 1, 2),
            ProductExtras { sku: None, is_weighed: Some(true) },
        )
        .unwrap_err();
    assert!(matches!(err, DbError::Validation(_)));
}

#[test]
fn checkout_of_a_weighed_line_uses_grams_and_rounds_half_away() {
    let db = Database::open_in_memory().expect("db");
    let apple = weighed(&db, "Olma", "2000000000011", 20_000, 8_000, 12_000);
    // `sold_as_pack = true` must be ignored for weighed goods.
    let sale = sell(&db, vec![(&apple.id, 1_250, true)]).expect("sale");
    let it = &sale.items[0];
    assert!(it.is_weighed && !it.sold_as_pack);
    assert_eq!((it.input_qty, it.base_qty, it.pack_qty), (1_250, 1_250, 1));
    assert_eq!((it.unit_price, it.unit_cost), (12_000, 8_000));
    assert_eq!((it.line_total, it.line_profit), (15_000, 5_000));
    assert_eq!((sale.subtotal_uzs, sale.total_uzs, sale.total_cost_uzs, sale.net_profit_uzs), (15_000, 15_000, 10_000, 5_000));
    assert_eq!(stock(&db, &apple.id), 18_750);
    assert_eq!(it.qty_price_label(), "1,250 kg x 12 000");

    // Receipt text (printer) shows kg as well.
    let bytes = crate::hardware::printer::build_receipt_escpos(
        "Do'kon",
        "",
        &sale,
        &crate::hardware::receipt_config::ReceiptConfig::default(),
        None,
    );
    let text = String::from_utf8_lossy(&bytes).to_string();
    assert!(text.contains("1,250 kg x 12 000"), "{text}");
    assert!(!text.contains("1250 dona"), "{text}");

    // 9 999 so'm/kg x 333 g = 3 329,667 -> 3 330; cost 5 001 x 333 g = 1 665,333 -> 1 665 (rounded per line).
    let pear = weighed(&db, "Nok", "2000000000028", 10_000, 5_001, 9_999);
    let s2 = sell(&db, vec![(&pear.id, 333, false)]).expect("sale 2");
    assert_eq!((s2.items[0].line_total, s2.total_cost_uzs, s2.net_profit_uzs), (3_330, 1_665, 1_665));
    // 1 g of a 9 999 so'm/kg product costs 10 so'm.
    let s3 = sell(&db, vec![(&pear.id, 1, false)]).expect("sale 3");
    assert_eq!(s3.items[0].line_total, 10);

    // The cloud payload flags weighed lines only.
    let events = db.fetch_pending_outbox(100).expect("outbox");
    let sale_ev = events.iter().find(|e| e.event_type == "sale" && e.entity_id == sale.id).expect("sale event");
    assert_eq!(sale_ev.payload["items"][0]["is_weighed"], json!(true));
    assert_eq!(sale_ev.payload["items"][0]["base_qty"], json!(1_250));
}

#[test]
fn weighed_checkout_checks_stock_in_grams_and_rejects_huge_weights() {
    let db = Database::open_in_memory().expect("db");
    let p = weighed(&db, "Olma", "2000000000011", 2_000, 8_000, 12_000);
    let err = sell(&db, vec![(&p.id, 2_001, false)]).unwrap_err().to_string();
    assert!(err.contains("2 kg") && err.contains("2,001 kg"), "{err}");
    // Two lines of the same product are summed against the stock.
    let err = sell(&db, vec![(&p.id, 1_500, false), (&p.id, 600, false)]).unwrap_err();
    assert!(matches!(err, DbError::Validation(_)));
    assert_eq!(stock(&db, &p.id), 2_000);
    let rich = weighed(&db, "Oltin", "2000000000035", crate::weight::MAX_WEIGHT_G, 1, 2);
    let err = sell(&db, vec![(&rich.id, crate::weight::MAX_WEIGHT_G + 1, false)]).unwrap_err();
    assert!(matches!(err, DbError::Validation(_)));
    // Overflowing amount (price x weight does not fit an i64) is refused instead of wrapping.
    let huge_price = weighed(&db, "Brilliant", "2000000000042", crate::weight::MAX_WEIGHT_G, 1, i64::MAX / 2);
    let err = sell(&db, vec![(&huge_price.id, crate::weight::MAX_WEIGHT_G, false)]).unwrap_err();
    assert!(matches!(err, DbError::Validation(_)), "{err:?}");
}

#[test]
fn refund_of_a_weighed_sale_returns_grams_and_reverses_profit() {
    let db = Database::open_in_memory().expect("db");
    let p = weighed(&db, "Olma", "2000000000011", 20_000, 5_001, 9_999);
    let mixed = db
        .upsert_product(UpsertProductInput {
            id: None,
            name: "Suv".into(),
            barcode: "4780000000011".into(),
            pack_barcode: None,
            category: "Ichimliklar".into(),
            pack_qty: 6,
            stock_qty: 30,
            min_stock_qty: 1,
            cost_price: 1_000,
            sale_price: 2_000,
            pack_sale_price: None,
            is_marked: false,
        })
        .expect("plain");
    let sale = sell(&db, vec![(&p.id, 333, false), (&mixed.id, 2, false)]).expect("sale");
    assert_eq!(stock(&db, &p.id), 20_000 - 333);
    assert_eq!(stock(&db, &mixed.id), 28);

    let refund = db.refund_sale(&sale.id, "Kassir").expect("refund");
    assert_eq!(stock(&db, &p.id), 20_000, "grams come back");
    assert_eq!(stock(&db, &mixed.id), 30);
    let w = refund.items.iter().find(|i| i.product_id == p.id).expect("weighed refund line");
    assert!(w.is_weighed);
    assert_eq!((w.base_qty, w.line_total, w.line_profit), (333, -3_330, -1_665));
    assert_eq!(refund.total_uzs, -(3_330 + 4_000));
    let shift = db.get_open_shift().expect("shift").expect("open");
    assert_eq!(shift.net_profit, 0, "profit fully reversed");

    // A reloaded receipt still knows the line is weighed.
    let loaded = db.get_sale_with_items(&refund.id).expect("load").expect("some");
    let wl = loaded.items.iter().find(|i| i.product_id == p.id).expect("line");
    assert!(wl.is_weighed);
    assert_eq!(wl.qty_label(), "0,333 kg");
    let plain = loaded.items.iter().find(|i| i.product_id == mixed.id).expect("line");
    assert!(!plain.is_weighed);
    assert_eq!(plain.qty_label(), "2 dona");
}

#[test]
fn weighed_intake_writeoff_and_value_are_in_grams_and_per_kg() {
    let db = Database::open_in_memory().expect("db");
    let p = weighed(&db, "Olma", "2000000000011", 0, 7_000, 12_000);
    // 12,5 kg at 8 000 so'm/kg; the pack-cost flag is meaningless for weighed goods and ignored.
    let rec = db
        .record_intake(IntakeInput {
            supplier_id: None,
            supplier_name: "Bozor".into(),
            product_id: p.id.clone(),
            packs_qty: 0,
            units_qty: 12_500,
            entered_as_pack_cost: true,
            entered_price: 8_000,
            paid_uzs: 60_000,
            notes: String::new(),
            created_by: "t".into(),
        })
        .expect("intake");
    assert!(rec.is_weighed);
    assert_eq!((rec.total_base_qty, rec.unit_cost, rec.total_cost, rec.debt_uzs), (12_500, 8_000, 100_000, 40_000));
    let after = db.get_product_by_id(&p.id).expect("p");
    assert_eq!((after.stock_qty, after.cost_price), (12_500, 8_000));
    assert!(db.list_recent_intakes(5).expect("list")[0].is_weighed);

    // Stock value uses per-kg prices: 12,5 kg x 8 000 = 100 000; x 12 000 = 150 000.
    let kpi = db.get_warehouse_kpis().expect("kpi");
    assert_eq!((kpi.total_cost_value, kpi.total_sale_value), (100_000, 150_000));

    // Writeoff of 2,5 kg loses 2 500 g x 8 000 / 1000 = 20 000.
    let w = db.record_writeoff(&p.id, 2_500, "Chirigan", "t").expect("writeoff");
    assert_eq!(w.total_loss, 20_000);
    assert_eq!(stock(&db, &p.id), 10_000);
    let err = db.record_writeoff(&p.id, 10_001, "x", "t").unwrap_err().to_string();
    assert!(err.contains("10 kg") && err.contains("10,001 kg"), "{err}");

    // Low stock is judged in grams: min 5 000 g.
    let low = db.get_product_by_id(&p.id).expect("p");
    assert!(!low.is_low_stock());
    db.record_writeoff(&p.id, 5_000, "x", "t").expect("writeoff 2");
    assert!(db.get_product_by_id(&p.id).expect("p").is_low_stock());
}

#[test]
fn analytics_report_weighed_quantities_and_capital_per_kg() {
    let db = Database::open_in_memory().expect("db");
    let p = weighed(&db, "Olma", "2000000000011", 20_000, 8_000, 12_000);
    let idle = weighed(&db, "Nok", "2000000000028", 10_000, 6_000, 9_000);
    sell(&db, vec![(&p.id, 1_250, false)]).expect("sale");
    let rep = db.get_period_analytics(0).expect("report");
    assert_eq!(rep.top_products.len(), 1);
    assert!(rep.top_products[0].is_weighed);
    assert_eq!(rep.top_products[0].total_qty_dona, 1_250);
    assert_eq!(rep.top_products[0].total_revenue, 15_000);
    let dead = rep.dead_stock.iter().find(|d| d.product_name == idle.name).expect("dead stock row");
    assert!(dead.is_weighed);
    assert_eq!(dead.frozen_capital_uzs, 60_000); // 10 kg x 6 000
}

#[test]
fn remote_events_apply_grams_and_force_weighed_pack_rules() {
    let db = Database::open_in_memory().expect("db");
    let p = weighed(&db, "Olma", "2000000000011", 10_000, 8_000, 12_000);
    let ev = |seq: i64, id: &str, kind: &str, payload: Value| RemoteEvent {
        seq,
        event_id: id.into(),
        device_id: "phone".into(),
        event_type: kind.into(),
        entity_id: String::new(),
        payload,
        created_at: now_iso(),
    };
    let apply = |e: RemoteEvent| db.apply_remote_event(&e, "me").expect("apply");
    assert!(matches!(apply(ev(1, "i1", "stock_intake", json!({"product_id": p.id, "total_base_qty": 2_500}))), RemoteOutcome::Applied { .. }));
    // Phone-style payload: pack_qty 1, quantity in grams.
    apply(ev(2, "i2", "stock_intake", json!({"product_id": p.id, "packs_qty": 0, "units_qty": 500, "pack_qty": 1})));
    apply(ev(3, "s1", "sale", json!({"items": [{"product_id": p.id, "base_qty": 1_250}]})));
    apply(ev(4, "w1", "writeoff", json!({"product_id": p.id, "qty_base": 250})));
    assert_eq!(stock(&db, &p.id), 10_000 + 2_500 + 500 - 1_250 - 250);
    // Refund puts grams back.
    apply(ev(5, "s2", "sale", json!({"is_refund": true, "items": [{"product_id": p.id, "base_qty": 1_250}]})));
    assert_eq!(stock(&db, &p.id), 12_750);
    // Replays never double-apply.
    assert_eq!(apply(ev(3, "s1", "sale", json!({"items": [{"product_id": p.id, "base_qty": 1_250}]}))), RemoteOutcome::Duplicate);
    assert_eq!(stock(&db, &p.id), 12_750);

    // A catalog event for a weighed product with a pack size is stored with pack_qty 1 and no pack price.
    let mut m = serde_json::to_value(db.get_product_by_id(&p.id).expect("p")).expect("json");
    m["pack_qty"] = json!(12);
    m["pack_sale_price"] = json!(70_000);
    m["pack_barcode"] = json!("7770001112223");
    m["sale_price"] = json!(13_000);
    m["updated_at"] = json!((chrono::Utc::now() + chrono::Duration::seconds(120)).to_rfc3339());
    apply(ev(6, "p1", "product_upsert", m));
    let got = db.get_product_by_id(&p.id).expect("p");
    assert_eq!((got.sale_price, got.pack_qty, got.pack_sale_price, got.pack_barcode), (13_000, 1, None, None));
    assert_eq!(got.stock_qty, 12_750, "catalog events never touch stock");
}

#[test]
fn scale_setting_defaults_off_and_plu_matches_numeric_weighed_skus_only() {
    let db = Database::open_in_memory().expect("db");
    assert!(!db.scale_barcodes_enabled());
    db.set_setting("scale_barcodes", "true").expect("set");
    assert!(db.scale_barcodes_enabled());

    let a = weighed(&db, "Olma", "2000000000011", 1_000, 1, 2); // sku 1
    let b = weighed(&db, "Banan", "2000000000028", 1_000, 1, 2); // sku 2
    let plain = db
        .upsert_product_with(
            UpsertProductInput { pack_barcode: None, pack_qty: 1, pack_sale_price: None, ..weighed_input("Suv", "4780000000011", 5, 1, 2) },
            ProductExtras { sku: Some("9".into()), is_weighed: Some(false) },
        )
        .expect("plain with numeric sku");
    assert_eq!(db.find_weighed_by_plu(1).expect("q").map(|p| p.id), Some(a.id.clone()));
    assert_eq!(db.find_weighed_by_plu(2).expect("q").map(|p| p.id), Some(b.id));
    assert!(db.find_weighed_by_plu(9).expect("q").is_none(), "{}: not a weighed product", plain.name);
    assert!(db.find_weighed_by_plu(99).expect("q").is_none());
    // Label codes are zero padded numbers: SKU "007" would match PLU 7 as well.
    let c = db
        .upsert_product_with(
            weighed_input("Uzum", "2000000000035", 1_000, 1, 2),
            ProductExtras { sku: Some("007".into()), is_weighed: Some(true) },
        )
        .expect("zero padded sku");
    assert_eq!(db.find_weighed_by_plu(7).expect("q").map(|p| p.id), Some(c.id));
}
