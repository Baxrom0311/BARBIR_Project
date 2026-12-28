//! "Diqqat talab qiladi" panel of Analitika: built only from real stock and sales history.
use super::products::{Product, UpsertProductInput};
use super::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod};
use super::*;

fn product(db: &Database, name: &str, barcode: &str, stock: i64, min: i64) -> Product {
    db.upsert_product(UpsertProductInput {
        id: None,
        name: name.into(),
        barcode: barcode.into(),
        pack_barcode: None,
        category: "Ichimliklar".into(),
        pack_qty: 6,
        stock_qty: stock,
        min_stock_qty: min,
        cost_price: 100,
        sale_price: 150,
        pack_sale_price: None,
        is_marked: false,
    })
    .expect("product")
}

fn sell(db: &Database, product_id: &str, qty: i64) {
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
    .expect("sale");
}

#[test]
fn empty_shop_has_nothing_to_flag() {
    let db = Database::open_in_memory().expect("db");
    assert!(db.get_attention_items().expect("items").is_empty());
}

#[test]
fn panel_lists_sold_out_running_out_low_and_unsold_in_that_order() {
    let db = Database::open_in_memory().expect("db");
    let pepsi = product(&db, "Pepsi 2L", "1000000000011", 5, 1);
    let non = product(&db, "Non", "1000000000028", 11, 1);
    product(&db, "Kam tovar", "1000000000035", 3, 5);
    product(&db, "Eski tovar", "1000000000042", 50, 1);
    sell(&db, &pepsi.id, 5); // sold out, but it was selling
    sell(&db, &non.id, 10); // 1 left, 10 sold in 30 days: 3 days of stock

    let items = db.get_attention_items().expect("items");
    let kinds: Vec<(i32, &str)> = items.iter().map(|i| (i.kind, i.name.as_str())).collect();
    assert_eq!(
        kinds,
        vec![(3, "Pepsi 2L"), (1, "Non"), (2, "Kam tovar"), (0, "Eski tovar"), (0, "Kam tovar")]
    );
    assert_eq!(items[0].badge, "Tugagan");
    assert_eq!(items[1].detail, "Zaxira 3,0 kunga yetadi");
    assert!(items[3].detail.starts_with("Hali sotilmagan"), "{}", items[3].detail);
}

#[test]
fn product_that_never_sold_and_is_out_of_stock_is_not_flagged() {
    let db = Database::open_in_memory().expect("db");
    product(&db, "Hech qachon", "1000000000059", 0, 1);
    assert!(db.get_attention_items().expect("items").is_empty());
}

#[test]
fn unsold_line_says_how_many_days_and_expiry_gets_its_own_rows() {
    use super::intake::IntakeInput;
    let db = Database::open_in_memory().expect("db");
    let mayonez = product(&db, "Mayonez 400g", "1000000000066", 20, 1);
    sell(&db, &mayonez.id, 1);
    let long_ago = (chrono::Utc::now() - chrono::Duration::days(70)).to_rfc3339();
    db.with_conn(|c| Ok(c.execute("UPDATE sales SET created_at = ?1", params![long_ago])?)).expect("backdate");

    let qatiq = product(&db, "Qatiq 0.5L", "1000000000073", 0, 1);
    let old = product(&db, "Eski sut", "1000000000080", 0, 1);
    let day = |n: i64| (chrono::Local::now().date_naive() + chrono::Duration::days(n)).format("%Y-%m-%d").to_string();
    let line = |pid: &str| IntakeInput {
        supplier_id: None,
        supplier_name: String::new(),
        product_id: pid.into(),
        packs_qty: 0,
        units_qty: 18,
        entered_as_pack_cost: false,
        entered_price: 1_000,
        paid_uzs: 0,
        notes: String::new(),
        created_by: "t".into(),
    };
    db.record_intake_batch(vec![(line(&qatiq.id), Some(day(12))), (line(&old.id), Some(day(-3)))], 36_000).expect("intake");

    let items = db.get_attention_items().expect("items");
    let row = |name: &str| items.iter().find(|i| i.name == name).expect(name).clone();
    let q = row("Qatiq 0.5L");
    assert_eq!((q.kind, q.badge.as_str(), q.detail.as_str()), (4, "Muddati yaqin", "Muddati 12 kun qoldi · 18 dona"));
    let e = row("Eski sut");
    assert_eq!((e.kind, e.badge.as_str(), e.detail.as_str()), (3, "Muddati o'tgan", "Muddati 3 kun oldin o'tgan · 18 dona"));
    let m = row("Mayonez 400g");
    assert_eq!(m.kind, 0);
    assert!(m.detail.starts_with("70 kundan beri sotilmagan · "), "{}", m.detail);
    // order: red (expired) before amber (soon) before the blue unsold line
    let pos = |n: &str| items.iter().position(|i| i.name == n).expect(n);
    assert!(pos("Eski sut") < pos("Qatiq 0.5L") && pos("Qatiq 0.5L") < pos("Mayonez 400g"));
}
