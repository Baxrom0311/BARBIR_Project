//! Split payments (naqd + karta + nasiya in one receipt) and cashier-decided refunds.
use super::products::UpsertProductInput;
use super::sales::{
    resolve_payment, CheckoutInput, CheckoutItemInput, PaymentMethod, PaymentSplit, RefundSplit, SaleRecord,
};
use super::*;

fn product(db: &Database, price: i64) -> String {
    db.upsert_product(UpsertProductInput {
        id: None,
        name: "Test tovar".into(),
        barcode: "4780000000017".into(),
        pack_barcode: None,
        category: "T".into(),
        pack_qty: 1,
        stock_qty: 100,
        min_stock_qty: 1,
        cost_price: price / 2,
        sale_price: price,
        pack_sale_price: None,
        is_marked: false,
    })
    .expect("product")
    .id
}

fn sell(
    db: &Database,
    pid: &str,
    qty: i64,
    split: Option<PaymentSplit>,
    who: &str,
) -> Result<SaleRecord, DbError> {
    let shift = db.ensure_open_shift("Kassir", 0).expect("shift");
    db.complete_sale(CheckoutInput { price_list_id: String::new(), cafe: None,
        split,
        shift_id: shift.id,
        cashier_name: "Kassir".into(),
        payment_method: PaymentMethod::Cash,
        customer_name: who.into(),
        customer_phone: String::new(),
        discount_uzs: 0,
        paid_uzs: 0,
        items: vec![CheckoutItemInput { product_id: pid.into(), sold_as_pack: false, input_qty: qty, marking_code: None, variant_id: None }],
    })
}

fn sp(cash_tendered: i64, card: i64, debt: i64) -> Option<PaymentSplit> {
    Some(PaymentSplit { cash_tendered, card, debt })
}

#[test]
fn resolve_rules() {
    // single methods behave as before
    let r = resolve_payment(230_000, PaymentMethod::Cash, 0, None).unwrap();
    assert_eq!((r.cash, r.card, r.debt, r.paid, r.change), (230_000, 0, 0, 230_000, 0));
    let r = resolve_payment(230_000, PaymentMethod::Cash, 250_000, None).unwrap();
    assert_eq!((r.paid, r.change), (250_000, 20_000));
    assert!(resolve_payment(230_000, PaymentMethod::Cash, 100_000, None).is_err());
    let r = resolve_payment(230_000, PaymentMethod::Debt, 0, None).unwrap();
    assert_eq!((r.debt, r.paid), (230_000, 0));

    // 200 cash + 30 card
    let r = resolve_payment(230_000, PaymentMethod::Cash, 0, sp(200_000, 30_000, 0)).unwrap();
    assert_eq!((r.cash, r.card, r.debt, r.paid, r.change), (200_000, 30_000, 0, 230_000, 0));
    assert_eq!(r.dominant(), PaymentMethod::Cash);
    // cash only entered: rest is owed in cash? No: card+debt = 0 so cash owed is the full total.
    assert!(resolve_payment(230_000, PaymentMethod::Cash, 0, sp(200_000, 0, 0)).is_err());
    // cash tendered above what is owed in cash -> change
    let r = resolve_payment(230_000, PaymentMethod::Cash, 0, sp(250_000, 30_000, 0)).unwrap();
    assert_eq!((r.cash, r.paid, r.change), (200_000, 280_000, 50_000));
    // card + debt above the total, negative values
    assert!(resolve_payment(230_000, PaymentMethod::Cash, 0, sp(0, 200_000, 100_000)).is_err());
    assert!(resolve_payment(230_000, PaymentMethod::Cash, 0, sp(0, -1, 0)).is_err());
    // all on card with nothing tendered
    let r = resolve_payment(230_000, PaymentMethod::Cash, 0, sp(0, 230_000, 0)).unwrap();
    assert_eq!((r.cash, r.card, r.paid, r.change), (0, 230_000, 230_000, 0));
    assert_eq!(r.dominant(), PaymentMethod::Card);
    // nasiya is the biggest part
    let r = resolve_payment(100_000, PaymentMethod::Cash, 0, sp(10_000, 0, 90_000)).unwrap();
    assert_eq!(r.dominant(), PaymentMethod::Debt);
    assert_eq!(r.paid, 10_000);
}

#[test]
fn split_sale_updates_shift_and_record() {
    let db = Database::open_in_memory().unwrap();
    let pid = product(&db, 10_000);
    let sale = sell(&db, &pid, 23, sp(200_000, 30_000, 0), "").expect("split sale");
    assert_eq!(sale.total_uzs, 230_000);
    assert_eq!((sale.cash_uzs, sale.card_uzs, sale.debt_uzs), (200_000, 30_000, 0));
    assert_eq!(sale.payment_method, PaymentMethod::Cash);
    assert!(sale.is_mixed());
    assert_eq!(sale.payment_label(), "Aralash");
    assert_eq!(sale.split_lines(), vec![("Naqd", 200_000), ("Karta/QR", 30_000)]);

    let sh = db.get_open_shift().unwrap().unwrap();
    assert_eq!((sh.total_cash_sales, sh.total_card_sales, sh.total_debt_sales), (200_000, 30_000, 0));
    assert_eq!(sh.expected_cash, 200_000, "only the cash part enters the drawer");

    // round trip through the database
    let got = db.get_sale_with_items(&sale.id).unwrap().unwrap();
    assert_eq!((got.cash_uzs, got.card_uzs, got.debt_uzs), (200_000, 30_000, 0));
    let recent = db.list_recent_sales(5).unwrap();
    assert_eq!(recent[0].card_uzs, 30_000);
}

#[test]
fn split_sale_with_change_and_with_nasiya() {
    let db = Database::open_in_memory().unwrap();
    let pid = product(&db, 10_000);
    // 20 -> 200k: card 50k, cash owed 150k, customer hands 200k -> change 50k
    let s = sell(&db, &pid, 20, sp(200_000, 50_000, 0), "").unwrap();
    assert_eq!((s.cash_uzs, s.card_uzs, s.paid_uzs, s.change_uzs), (150_000, 50_000, 250_000, 50_000));

    // nasiya part needs a name
    assert!(sell(&db, &pid, 10, sp(50_000, 0, 50_000), "").is_err());
    let s = sell(&db, &pid, 10, sp(50_000, 0, 50_000), "Valijon Aliyev").expect("cash + nasiya");
    assert_eq!((s.cash_uzs, s.card_uzs, s.debt_uzs), (50_000, 0, 50_000));
    let custs = db.list_customers("", true).unwrap();
    assert_eq!(custs.len(), 1);
    assert_eq!(custs[0].debt_uzs, 50_000, "only the nasiya part is owed");
    let sh = db.get_open_shift().unwrap().unwrap();
    assert_eq!(sh.total_debt_sales, 50_000);
    assert_eq!(sh.total_cash_sales, 150_000 + 50_000);
    assert_eq!(sh.expected_cash, 200_000);
}

#[test]
fn refund_default_goes_back_the_way_it_was_paid() {
    let db = Database::open_in_memory().unwrap();
    let pid = product(&db, 10_000);
    let s = sell(&db, &pid, 23, sp(200_000, 30_000, 0), "").unwrap();
    let r = db.refund_sale(&s.id, "Kassir").unwrap();
    assert_eq!((r.cash_uzs, r.card_uzs, r.debt_uzs), (-200_000, -30_000, 0));
    assert_eq!(r.total_uzs, -230_000);
    let sh = db.get_open_shift().unwrap().unwrap();
    assert_eq!(sh.expected_cash, 0, "cash part left the drawer");
    assert_eq!(db.get_product_by_id(&pid).unwrap().stock_qty, 100);
}

#[test]
fn refund_split_is_chosen_by_the_cashier() {
    let db = Database::open_in_memory().unwrap();
    let pid = product(&db, 10_000);
    let s = sell(&db, &pid, 23, sp(200_000, 30_000, 0), "").unwrap();

    // must add up to the total
    let bad = db.refund_sale_split(&s.id, "K", Some(RefundSplit { cash: 100_000, card: 30_000, debt: 0 }));
    assert!(bad.is_err());
    // no nasiya part on this receipt
    let bad = db.refund_sale_split(&s.id, "K", Some(RefundSplit { cash: 200_000, card: 0, debt: 30_000 }));
    assert!(bad.is_err());
    // everything back as card although it was paid mostly in cash: more than the card ever took
    let bad = db.refund_sale_split(&s.id, "K", Some(RefundSplit { cash: 0, card: 230_000, debt: 0 }));
    assert!(bad.is_err());
    // the card part paid out as cash is refused too
    let bad = db.refund_sale_split(&s.id, "K", Some(RefundSplit { cash: 230_000, card: 0, debt: 0 }));
    assert!(bad.is_err());
    // the same channels as the sale are fine
    let r = db
        .refund_sale_split(&s.id, "K", Some(RefundSplit { cash: 200_000, card: 30_000, debt: 0 }))
        .expect("same channels");
    assert_eq!((r.cash_uzs, r.card_uzs, r.debt_uzs), (-200_000, -30_000, 0));
    let sh = db.get_open_shift().unwrap().unwrap();
    assert_eq!(sh.expected_cash, 0, "the cash part left the drawer");
    // refunded twice is still refused
    assert!(db.refund_sale(&s.id, "K").is_err());
}

#[test]
fn refund_of_nasiya_part_reduces_the_debt() {
    let db = Database::open_in_memory().unwrap();
    let pid = product(&db, 10_000);
    let s = sell(&db, &pid, 10, sp(40_000, 0, 60_000), "Valijon Aliyev").unwrap();

    // asking to reduce more nasiya than the receipt had
    let bad = db.refund_sale_split(&s.id, "K", Some(RefundSplit { cash: 0, card: 0, debt: 100_000 }));
    assert!(bad.is_err());

    let r = db
        .refund_sale_split(&s.id, "K", Some(RefundSplit { cash: 40_000, card: 0, debt: 60_000 }))
        .unwrap();
    assert_eq!((r.cash_uzs, r.debt_uzs), (-40_000, -60_000));
    let c = &db.list_customers("", false).unwrap()[0];
    assert_eq!(c.debt_uzs, 0);
}

#[test]
fn refund_when_customer_already_paid_part_of_the_debt() {
    let db = Database::open_in_memory().unwrap();
    let pid = product(&db, 10_000);
    let s = sell(&db, &pid, 10, sp(0, 0, 100_000), "Valijon Aliyev").unwrap();
    let cid = db.list_customers("", true).unwrap()[0].id.clone();
    // the customer repaid 70k of 100k
    db.record_customer_debt_tx(&cid, "payment", 70_000, "cash", "to'lov", "K").unwrap();

    // Choosing to cancel all 100k of nasiya is impossible (only 30k still owed) when the cashier decides...
    let bad = db.refund_sale_split(&s.id, "K", Some(RefundSplit { cash: 0, card: 0, debt: 100_000 }));
    assert!(bad.is_err());
    // ...so 30k reduces the debt and 70k is paid back in cash
    let r = db
        .refund_sale_split(&s.id, "K", Some(RefundSplit { cash: 70_000, card: 0, debt: 30_000 }))
        .unwrap();
    assert_eq!((r.cash_uzs, r.debt_uzs), (-70_000, -30_000));
    assert_eq!(db.list_customers("", false).unwrap()[0].debt_uzs, 0);
}

#[test]
fn refund_default_when_debt_was_partly_repaid_pays_the_rest_in_cash() {
    let db = Database::open_in_memory().unwrap();
    let pid = product(&db, 10_000);
    let s = sell(&db, &pid, 10, sp(0, 0, 100_000), "Valijon Aliyev").unwrap();
    let cid = db.list_customers("", true).unwrap()[0].id.clone();
    db.record_customer_debt_tx(&cid, "payment", 70_000, "cash", "to'lov", "K").unwrap();
    let r = db.refund_sale(&s.id, "K").unwrap();
    assert_eq!((r.cash_uzs, r.debt_uzs), (-70_000, -30_000), "same as the old behaviour");
    assert_eq!(r.total_uzs, -100_000);
}

#[test]
fn old_rows_are_backfilled_and_old_payloads_still_read() {
    // A record that arrives without the split fields (old kassa) is interpreted from its single method.
    let json = serde_json::json!({
        "id": "x", "receipt_number": 1, "shift_id": "s", "cashier_name": "k", "payment_method": "card",
        "customer_name": "", "subtotal_uzs": 5000, "discount_uzs": 0, "total_uzs": 5000, "paid_uzs": 5000,
        "change_uzs": 0, "total_cost_uzs": 0, "net_profit_uzs": 5000, "is_refund": false,
        "created_at": "2026-01-01T00:00:00Z", "items": []
    });
    let rec: SaleRecord = serde_json::from_value(json).unwrap();
    assert_eq!(rec.split_amounts(), (0, 5000, 0));
    assert!(!rec.is_mixed());
    assert_eq!(rec.payment_label(), "Karta/QR");
}

#[test]
fn nasiya_receipt_cannot_be_refunded_as_cash_while_the_debt_stays() {
    let db = Database::open_in_memory().unwrap();
    let pid = product(&db, 10_000);
    let s = sell(&db, &pid, 10, sp(0, 0, 100_000), "Valijon Aliyev").unwrap();
    // all cash, nothing against the debt
    let bad = db.refund_sale_split(&s.id, "K", Some(RefundSplit { cash: 100_000, card: 0, debt: 0 }));
    assert!(bad.is_err());
    // part of it as cash
    let bad = db.refund_sale_split(&s.id, "K", Some(RefundSplit { cash: 40_000, card: 0, debt: 60_000 }));
    assert!(bad.is_err());
    assert_eq!(db.list_customers("", true).unwrap()[0].debt_uzs, 100_000, "nothing changed");
    assert_eq!(db.get_open_shift().unwrap().unwrap().expected_cash, 0);
    // all against the debt works
    let r = db.refund_sale_split(&s.id, "K", Some(RefundSplit { cash: 0, card: 0, debt: 100_000 })).unwrap();
    assert_eq!((r.cash_uzs, r.debt_uzs), (0, -100_000));
    // only_debtors = false: the customer no longer owes anything, so the debtors list is empty
    assert_eq!(db.list_customers("", false).unwrap()[0].debt_uzs, 0);
}

#[test]
fn card_sale_cannot_be_refunded_from_the_cash_drawer() {
    let db = Database::open_in_memory().unwrap();
    let pid = product(&db, 10_000);
    let s = sell(&db, &pid, 10, sp(0, 100_000, 0), "").unwrap();
    let bad = db.refund_sale_split(&s.id, "K", Some(RefundSplit { cash: 100_000, card: 0, debt: 0 }));
    assert!(bad.is_err());
    assert!(db.refund_sale_split(&s.id, "K", Some(RefundSplit { cash: 0, card: 100_000, debt: 0 })).is_ok());
}

#[test]
fn sale_dialog_customer_picker_lists_recent_first_and_searches() {
    let db = Database::open_in_memory().unwrap();
    let pid = product(&db, 10_000);
    assert!(db.list_sale_customers("", 3).unwrap().is_empty());
    sell(&db, &pid, 10, sp(0, 0, 100_000), "Valijon Aliyev").expect("first nasiya");
    sell(&db, &pid, 5, sp(0, 0, 50_000), "Karim Karimov").expect("second nasiya");

    // newest activity first, each with its current debt
    let recent = db.list_sale_customers("", 3).unwrap();
    assert_eq!(recent.iter().map(|c| c.full_name.as_str()).collect::<Vec<_>>(), vec!["Karim Karimov", "Valijon Aliyev"]);
    assert_eq!((recent[0].debt_uzs, recent[1].debt_uzs), (50_000, 100_000));
    // the limit is honoured
    assert_eq!(db.list_sale_customers("", 1).unwrap().len(), 1);
    // typing narrows by name, ignoring case
    let found = db.list_sale_customers("ALI", 3).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].full_name, "Valijon Aliyev");
    assert!(db.list_sale_customers("zzz", 3).unwrap().is_empty());
    // % and _ are plain characters
    assert!(db.list_sale_customers("%", 3).unwrap().is_empty());
    assert!(db.list_sale_customers("_", 3).unwrap().is_empty());
}

#[test]
fn receipts_list_filters_by_date_range_and_number() {
    let db = Database::open_in_memory().unwrap();
    let pid = product(&db, 10_000);
    let a = sell(&db, &pid, 1, None, "").unwrap();
    let _b = sell(&db, &pid, 2, None, "").unwrap();
    let kassa = db.kassa_no();

    // No bounds: both receipts (and the old helper still works)
    assert_eq!(db.list_sales_filtered(None, None, "", kassa, 50).unwrap().len(), 2);
    assert_eq!(db.list_recent_sales(50).unwrap().len(), 2);

    // A range that ended long ago and one that starts in the future hold nothing; a wide one holds both
    let past = "2000-01-01T00:00:00+00:00";
    let future = "2999-01-01T00:00:00+00:00";
    assert!(db.list_sales_filtered(None, Some(past), "", kassa, 50).unwrap().is_empty());
    assert!(db.list_sales_filtered(Some(future), None, "", kassa, 50).unwrap().is_empty());
    assert_eq!(db.list_sales_filtered(Some(past), Some(future), "", kassa, 50).unwrap().len(), 2);

    // The number search goes to the database: the displayed number finds the receipt, case does not matter
    let full = a.display_number(kassa);
    let found = db.list_sales_filtered(None, None, &full, kassa, 50).unwrap();
    assert!(found.iter().any(|s| s.id == a.id));
    assert!(found.iter().all(|s| s.display_number(kassa).contains(&full)));
    let lower = full.to_lowercase();
    assert!(db.list_sales_filtered(None, None, &lower, kassa, 50).unwrap().iter().any(|s| s.id == a.id));
    assert!(db.list_sales_filtered(None, None, "99999", kassa, 50).unwrap().is_empty());
    // % and _ are plain characters, not wildcards
    assert!(db.list_sales_filtered(None, None, "%", kassa, 50).unwrap().is_empty());
    assert!(db.list_sales_filtered(None, None, "_", kassa, 50).unwrap().is_empty());
}
