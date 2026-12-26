//! O5: the ledger shows the real invoice total and the paid amount of every delivery.
use super::intake::IntakeInput;
use super::products::UpsertProductInput;
use super::supplier_ledger::LedgerKind;
use super::*;

fn product(db: &Database, name: &str, barcode: &str) -> String {
    db.upsert_product(UpsertProductInput {
        id: None,
        name: name.into(),
        barcode: barcode.into(),
        pack_barcode: None,
        category: "T".into(),
        pack_qty: 6,
        stock_qty: 0,
        min_stock_qty: 1,
        cost_price: 1_000,
        sale_price: 2_000,
        pack_sale_price: None,
        is_marked: false,
    })
    .expect("product")
    .id
}

fn line(sup: &str, pid: &str, packs: i64, price: i64, paid: i64) -> IntakeInput {
    IntakeInput {
        supplier_id: Some(sup.into()),
        supplier_name: "Bottlers".into(),
        product_id: pid.into(),
        packs_qty: packs,
        units_qty: 0,
        entered_as_pack_cost: true,
        entered_price: price,
        paid_uzs: paid,
        notes: String::new(),
        created_by: "t".into(),
    }
}

#[test]
fn ledger_shows_invoice_total_and_paid_per_delivery() {
    let db = Database::open_in_memory().expect("db");
    let sup = db.create_supplier_with_deadline("Bottlers", "", "", 0, "").expect("supplier");
    let (a, b, c) = (product(&db, "Cola", "4780000000011"), product(&db, "Fanta", "4780000000012"), product(&db, "Sprite", "4780000000013"));

    // 1) a partiya of two products: 100 000 + 50 000, 90 000 paid, the rest is debt
    db.record_intake_batch(vec![(line(&sup.id, &a, 2, 50_000, 0), None), (line(&sup.id, &b, 1, 50_000, 0), None)], 90_000)
        .expect("batch");
    // 2) one fully paid single delivery, moved back in time so it is a separate line
    db.record_intake(line(&sup.id, &c, 1, 30_000, 30_000)).expect("intake");
    db.with_conn(|cn| {
        cn.execute("UPDATE stock_intakes SET created_at = '2020-01-01T10:00:00+00:00' WHERE product_name = 'Sprite'", [])?;
        cn.execute("UPDATE supplier_transactions SET created_at = '2020-01-01T10:00:00+00:00' WHERE note LIKE 'Kirim to''liq%'", [])?;
        Ok(())
    })
    .expect("backdate");
    // 3) a payment and a manual debt
    db.record_supplier_transaction(&sup.id, "payment", 20_000, None, "naqd", "t").expect("pay");
    db.record_supplier_transaction(&sup.id, "debt", 5_000, None, "", "t").expect("debt");

    let lines = db.list_supplier_ledger(&sup.id, 50).expect("ledger");
    // newest first: debt, payment, partiya, old delivery. The intake by-products are NOT listed again.
    assert_eq!(lines.len(), 4, "{lines:?}");
    assert_eq!((lines[0].kind, lines[0].sum_uzs, lines[0].paid_uzs), (LedgerKind::Debt, Some(5_000), None));
    assert_eq!((lines[1].kind, lines[1].sum_uzs, lines[1].paid_uzs), (LedgerKind::Payment, None, Some(20_000)));
    assert_eq!(lines[2].kind, LedgerKind::Delivery { products: 2 });
    assert_eq!((lines[2].sum_uzs, lines[2].paid_uzs), (Some(150_000), Some(90_000)));
    assert_eq!(lines[3].kind, LedgerKind::Delivery { products: 1 });
    assert_eq!((lines[3].sum_uzs, lines[3].paid_uzs), (Some(30_000), Some(30_000)));
    assert_eq!(lines[3].label, "Sprite");

    // the numbers agree with the supplier's balance: 150 000 - 90 000 = 60 000 debt, - 20 000 + 5 000
    let debt = db.list_suppliers().expect("sups").into_iter().find(|s| s.id == sup.id).map(|s| s.debt_uzs);
    assert_eq!(debt, Some(60_000 - 20_000 + 5_000));
    let invoiced: i64 = lines.iter().filter(|l| matches!(l.kind, LedgerKind::Delivery { .. })).map(|l| l.sum_uzs.unwrap_or(0)).sum();
    let paid: i64 = lines.iter().filter(|l| matches!(l.kind, LedgerKind::Delivery { .. })).map(|l| l.paid_uzs.unwrap_or(0)).sum();
    assert_eq!(invoiced - paid, 60_000);

    // another supplier sees none of it
    let other = db.create_supplier_with_deadline("Boshqa", "", "", 0, "").expect("other");
    assert!(db.list_supplier_ledger(&other.id, 50).expect("ledger").is_empty());
}

#[test]
fn opening_balance_is_a_debt_line() {
    let db = Database::open_in_memory().expect("db");
    let sup = db.create_supplier_with_deadline("Eski", "", "", 400_400, "").expect("supplier");
    let lines = db.list_supplier_ledger(&sup.id, 10).expect("ledger");
    assert_eq!(lines.len(), 1);
    assert_eq!((lines[0].kind, lines[0].sum_uzs), (LedgerKind::Debt, Some(400_400)));
}
