//! Shift breakdown (Z close screen), shift timeline (Ombor report), close reason and default opening cash.
use super::products::UpsertProductInput;
use super::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod, PaymentSplit};
use super::staff::ROLE_CASHIER;
use super::*;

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

fn sell(db: &Database, pid: &str, shift_id: &str, qty: i64, split: Option<PaymentSplit>) -> sales::SaleRecord {
    db.complete_sale(CheckoutInput { price_list_id: String::new(), cafe: None,
        split,
        shift_id: shift_id.into(),
        cashier_name: "Dilnoza".into(),
        payment_method: PaymentMethod::Cash,
        customer_name: String::new(),
        customer_phone: String::new(),
        discount_uzs: 0,
        paid_uzs: 0,
        items: vec![CheckoutItemInput { product_id: pid.into(), sold_as_pack: false, input_qty: qty, marking_code: None, variant_id: None }],
    })
    .unwrap()
}

#[test]
fn breakdown_lines_add_up_to_expected_cash() {
    let db = Database::open_in_memory().unwrap();
    db.set_ombor_pin("1111").unwrap();
    let d = db.create_staff("Dilnoza", ROLE_CASHIER, "2222").unwrap();
    let shift = db.open_shift_for(&d.id, 500_000).unwrap();
    let pid = product(&db);
    sell(&db, &pid, &shift.id, 10, None); // 20 000 cash
    // 5 x 2 000 = 10 000: 6 000 cash + 4 000 card
    sell(&db, &pid, &shift.id, 5, Some(PaymentSplit { cash_tendered: 6_000, card: 4_000, debt: 0 }));
    db.record_cash_op(&shift.id, "out", 25_000, "Xarajat", "", "Dilnoza").unwrap();
    db.record_cash_op(&shift.id, "in", 5_000, "Mayda pul", "", "Dilnoza").unwrap();

    let b = db.shift_breakdown(&shift.id).unwrap();
    assert_eq!(b.opening, 500_000);
    assert_eq!((b.cash_sales, b.cash_sales_count), (20_000, 1));
    assert_eq!(b.mixed_cash, 6_000);
    assert_eq!((b.out_total, b.out_count), (25_000, 1));
    assert_eq!(b.in_total, 5_000);
    assert_eq!(b.refund_cash, 0);
    assert_eq!(b.other, 0);
    assert_eq!(b.expected, 500_000 + 20_000 + 6_000 - 25_000 + 5_000);
}

#[test]
fn breakdown_counts_cash_refund_and_transfers() {
    let db = Database::open_in_memory().unwrap();
    db.set_ombor_pin("1111").unwrap();
    let d = db.create_staff("Dilnoza", ROLE_CASHIER, "2222").unwrap();
    let j = db.create_staff("Jasur", ROLE_CASHIER, "3333").unwrap();
    let sd = db.open_shift_for(&d.id, 100_000).unwrap();
    let sj = db.open_shift_for(&j.id, 50_000).unwrap();
    let pid = product(&db);
    let sale = sell(&db, &pid, &sd.id, 10, None);
    db.refund_sale_in_shift(&sale.id, "Dilnoza", None, Some(&sd.id)).unwrap();
    db.transfer_cash(&sd.id, &sj.id, 30_000, "Mayda pul", "Dilnoza").unwrap();

    let bd = db.shift_breakdown(&sd.id).unwrap();
    assert_eq!(bd.refund_cash, 20_000);
    assert_eq!(bd.out_total, 30_000);
    assert_eq!(bd.other, 0);
    let bj = db.shift_breakdown(&sj.id).unwrap();
    assert_eq!(bj.in_total, 30_000);
    assert_eq!(bj.other, 0);
    assert_eq!(bj.expected, 80_000);
}

#[test]
fn close_stores_reason_only_when_there_is_a_difference() {
    let db = Database::open_in_memory().unwrap();
    db.set_ombor_pin("1111").unwrap();
    let d = db.create_staff("Dilnoza", ROLE_CASHIER, "2222").unwrap();
    let s1 = db.open_shift_for(&d.id, 100_000).unwrap();
    let closed = db.close_shift_with_reason(&s1.id, Some(90_000), &d.id, "  qaytim xato  ").unwrap();
    assert_eq!(closed.cash_diff, Some(-10_000));
    assert_eq!(closed.cash_diff_reason, "qaytim xato");
    let again = db.get_shift_by_id(&s1.id).unwrap().unwrap();
    assert_eq!(again.cash_diff_reason, "qaytim xato");

    let s2 = db.open_shift_for(&d.id, 100_000).unwrap();
    let ok = db.close_shift_with_reason(&s2.id, Some(100_000), &d.id, "keraksiz").unwrap();
    assert_eq!(ok.cash_diff, Some(0));
    assert_eq!(ok.cash_diff_reason, "");
}

#[test]
fn timeline_is_sorted_and_has_open_and_close() {
    let db = Database::open_in_memory().unwrap();
    db.set_ombor_pin("1111").unwrap();
    let d = db.create_staff("Dilnoza", ROLE_CASHIER, "2222").unwrap();
    let shift = db.open_shift_for(&d.id, 500_000).unwrap();
    db.record_cash_op(&shift.id, "out", 100_000, "Inkassatsiya", "", "Dilnoza").unwrap();
    db.close_shift_as(&shift.id, Some(390_000), &d.id).unwrap();
    let t = db.shift_timeline(&shift.id).unwrap();
    assert_eq!(t.len(), 3);
    assert_eq!(t[0].title, "Smena ochildi");
    assert_eq!(t[1].title, "Kassadan chiqarish");
    assert!(t[1].detail.contains("Inkassatsiya"));
    assert_eq!(t[2].title, "Smena yopildi");
    assert!(t[2].detail.contains("390 000"));
}

#[test]
fn default_opening_cash_roundtrip() {
    let db = Database::open_in_memory().unwrap();
    assert_eq!(db.default_opening_cash(), None);
    db.set_default_opening_cash(500_000).unwrap();
    assert_eq!(db.default_opening_cash(), Some(500_000));
    db.set_default_opening_cash(0).unwrap();
    assert_eq!(db.default_opening_cash(), None);
    assert!(db.set_default_opening_cash(-1).is_err());
}

#[test]
fn blind_z_close_is_on_by_default_and_can_be_turned_off() {
    let db = Database::open_in_memory().unwrap();
    assert!(db.z_blind_close_enabled());
    db.set_z_blind_close(false).unwrap();
    assert!(!db.z_blind_close_enabled());
    db.set_z_blind_close(true).unwrap();
    assert!(db.z_blind_close_enabled());
}

#[test]
fn one_totals_definition_excludes_refunds_and_keeps_nasiya_apart() {
    let db = Database::open_in_memory().unwrap();
    db.set_ombor_pin("1111").unwrap();
    let d = db.create_staff("Dilnoza", ROLE_CASHIER, "2222").unwrap();
    let shift = db.open_shift_for(&d.id, 0).unwrap();
    let pid = product(&db);
    sell(&db, &pid, &shift.id, 10, None); // 20 000 cash
    let r = sell(&db, &pid, &shift.id, 5, None); // 10 000 cash, refunded below
    db.refund_sale_in_shift(&r.id, "Dilnoza", None, Some(&shift.id)).unwrap();
    let s = db.get_shift_by_id(&shift.id).unwrap().unwrap();
    let t = s.totals();
    assert_eq!(t.gross_sales, 30_000);
    assert_eq!(t.refunds, 10_000);
    assert_eq!(t.net_revenue, 20_000);
    assert_eq!(t.nasiya, 0);
    // the drawer rebuilt from its parts equals the running counter
    let b = db.shift_breakdown(&shift.id).unwrap();
    assert_eq!(b.parts_total(), s.expected_cash);
    assert!(b.is_balanced());
}

#[test]
fn nasiya_cash_without_a_shift_never_lands_in_a_drawer() {
    let db = Database::open_in_memory().unwrap();
    db.set_ombor_pin("1111").unwrap();
    let d = db.create_staff("Dilnoza", ROLE_CASHIER, "2222").unwrap();
    let shift = db.open_shift_for(&d.id, 0).unwrap();
    let pid = product(&db);
    db.complete_sale(CheckoutInput { price_list_id: String::new(),
        split: Some(PaymentSplit { cash_tendered: 0, card: 0, debt: 20_000 }),
        shift_id: shift.id.clone(),
        cashier_name: "Dilnoza".into(),
        payment_method: PaymentMethod::Cash,
        customer_name: "Valijon Aliyev".into(),
        customer_phone: String::new(),
        discount_uzs: 0,
        paid_uzs: 0,
        items: vec![CheckoutItemInput { product_id: pid, sold_as_pack: false, input_qty: 10, marking_code: None, variant_id: None }],
        cafe: None,
    })
    .unwrap();
    let cid = db.list_customers("", true).unwrap()[0].id.clone();
    // the owner (no shift) takes 5 000 cash: the debt drops, Dilnoza's drawer does not change
    db.record_customer_debt_tx_no_drawer(&cid, "payment", 5_000, "cash", "", "Egasi").unwrap();
    assert_eq!(db.list_customers("", true).unwrap()[0].debt_uzs, 15_000);
    let s = db.get_shift_by_id(&shift.id).unwrap().unwrap();
    assert_eq!(s.expected_cash, 0);
    assert!(db.shift_breakdown(&shift.id).unwrap().is_balanced());
    // a repayment taken in the shift is its cash, and the breakdown shows it as the one unexplained line
    db.record_customer_debt_tx_in_shift(&cid, "payment", 5_000, "cash", "", "Dilnoza", Some(&shift.id)).unwrap();
    let b = db.shift_breakdown(&shift.id).unwrap();
    assert_eq!((b.expected, b.other), (5_000, 5_000));
}
