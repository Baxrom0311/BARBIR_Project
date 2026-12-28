//! Delivery: validation, fee on top of the total, COD cash-only rule, status flow, refund cancel, courier summary,
//! address memory, receipt / kitchen / payload output, shop and switch-off inertness.
use super::*;
use crate::cafe::features::CafeFeatures;
use crate::cafe::orders::CafeOrderMeta;
use crate::db::products::UpsertProductInput;
use crate::db::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod, PaymentSplit, SaleRecord};
use crate::db::{Database, DbError};
use crate::hardware::receipt_config::ReceiptConfig;
use crate::hardware::text_enc::TextEnc;

const PHONE: &str = "+998 90 123 45 67";

fn product(db: &Database, price: i64) -> String {
    db.upsert_product(UpsertProductInput {
        id: None,
        name: "Lavash".into(),
        barcode: "4780000000001".into(),
        pack_barcode: None,
        category: "Taomlar".into(),
        pack_qty: 1,
        stock_qty: 1_000,
        min_stock_qty: 0,
        cost_price: price / 2,
        sale_price: price,
        pack_sale_price: None,
        is_marked: false,
    })
    .expect("product")
    .id
}

fn enable(db: &Database, on: bool) {
    let mut f = CafeFeatures::preset("fastfood");
    f.delivery = on;
    f.save(db).expect("features");
}

fn info(fee: i64, payment: &str) -> DeliveryInfo {
    DeliveryInfo {
        phone: "90 123 45 67".into(),
        address: "  Chilonzor 9-kvartal, 12-uy  ".into(),
        landmark: "Metro yonida".into(),
        note: "Domofon 12".into(),
        fee_uzs: fee,
        payment: payment.into(),
    }
}

fn meta(order_type: &str, d: Option<DeliveryInfo>) -> Option<CafeOrderMeta> {
    Some(CafeOrderMeta { order_type: order_type.into(), delivery: d, ..CafeOrderMeta::default() })
}

fn sell(db: &Database, pid: &str, split: Option<PaymentSplit>, cafe: Option<CafeOrderMeta>) -> Result<SaleRecord, DbError> {
    let shift = db.ensure_open_shift("Ali", 0).expect("shift");
    db.complete_sale(CheckoutInput { price_list_id: String::new(),
        split,
        shift_id: shift.id,
        cashier_name: "Ali".into(),
        payment_method: PaymentMethod::Cash,
        customer_name: if split.is_some() { "Vali Aliyev".into() } else { String::new() },
        customer_phone: String::new(),
        discount_uzs: 0,
        paid_uzs: 0,
        items: vec![CheckoutItemInput { product_id: pid.into(), sold_as_pack: false, input_qty: 2, marking_code: None, variant_id: None }],
        cafe,
    })
}

fn sale_payload(db: &Database, sale_id: &str) -> serde_json::Value {
    db.fetch_pending_outbox(1_000)
        .expect("outbox")
        .into_iter()
        .find(|e| e.event_type == "sale" && e.entity_id == sale_id)
        .map(|e| e.payload)
        .expect("sale event")
}

fn status_of(db: &Database, sale_id: &str) -> (String, String) {
    db.with_conn(|c| {
        Ok(c.query_row("SELECT status, courier FROM cafe_deliveries WHERE sale_id = ?1", [sale_id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?)
    })
    .unwrap()
}

// ---- pure rules ----

#[test]
fn normalize_cleans_and_validates() {
    let d = normalize(&info(10_000, "")).unwrap();
    assert_eq!(d.phone, PHONE);
    assert_eq!(d.address, "Chilonzor 9-kvartal, 12-uy");
    assert_eq!(d.payment, PAY_PAID, "empty payment = paid");
    assert!(normalize(&DeliveryInfo { address: "   ".into(), ..info(0, "paid") }).is_err(), "address required");
    assert!(normalize(&DeliveryInfo { phone: "12".into(), ..info(0, "paid") }).is_err(), "bad phone");
    assert!(normalize(&info(-1, "paid")).is_err());
    assert!(normalize(&info(MAX_DELIVERY_FEE + 1, "paid")).is_err());
    assert!(normalize(&info(MAX_DELIVERY_FEE, "cod")).is_ok());
    assert!(normalize(&info(0, "card")).is_err(), "unknown payment");
    let long = normalize(&DeliveryInfo { address: "a".repeat(500), ..info(0, "cod") }).unwrap();
    assert_eq!(long.address.chars().count(), 200);
}

#[test]
fn status_flow_needs_on_way_before_delivered() {
    assert!(transition_ok(ST_COOKING, ST_ON_WAY));
    assert!(transition_ok(ST_ON_WAY, ST_ON_WAY), "another courier");
    assert!(transition_ok(ST_ON_WAY, ST_DELIVERED));
    assert!(!transition_ok(ST_COOKING, ST_DELIVERED));
    assert!(!transition_ok(ST_DELIVERED, ST_ON_WAY));
    assert!(!transition_ok(ST_CANCELLED, ST_ON_WAY));
    assert!(!transition_ok(ST_ON_WAY, ST_CANCELLED), "cancel only through a refund");
    assert_eq!(status_label(ST_ON_WAY), "Yo'lda");
}

#[test]
fn courier_settings_drop_duplicates_and_blanks() {
    let mut s = DeliverySettings::default();
    s.add_courier(" Ali ").unwrap();
    assert!(s.add_courier("ali").is_err(), "duplicate, any case");
    assert!(s.add_courier("  ").is_err());
    s.add_courier("Vali").unwrap();
    assert_eq!(s.couriers, vec!["Ali".to_string(), "Vali".to_string()]);
    let dirty = DeliverySettings { default_fee: 5_000, couriers: vec!["A".into(), " ".into(), "a".into(), "B".into()] };
    assert_eq!(dirty.validated().unwrap().couriers, vec!["A".to_string(), "B".to_string()]);
    assert!(DeliverySettings { default_fee: -1, couriers: vec![] }.validated().is_err());

    let db = Database::open_in_memory().unwrap();
    assert_eq!(DeliverySettings::load(&db), DeliverySettings::default(), "nothing stored");
    dirty.save(&db).unwrap();
    assert_eq!(DeliverySettings::load(&db).default_fee, 5_000);
    db.set_setting(KEY_DELIVERY_SETTINGS, "{broken").unwrap();
    assert_eq!(DeliverySettings::load(&db), DeliverySettings::default(), "broken document never stops the POS");
}

#[test]
fn summary_groups_couriers_and_splits_cod_money() {
    let rows = vec![
        ("".to_string(), ST_COOKING.to_string(), PAY_COD.to_string(), 10_000, 60_000),
        ("Ali".to_string(), ST_DELIVERED.to_string(), PAY_COD.to_string(), 10_000, 50_000),
        ("Ali".to_string(), ST_ON_WAY.to_string(), PAY_COD.to_string(), 10_000, 40_000),
        ("Ali".to_string(), ST_DELIVERED.to_string(), PAY_PAID.to_string(), 5_000, 30_000),
        ("Vali".to_string(), ST_CANCELLED.to_string(), PAY_COD.to_string(), 10_000, 99_000),
    ];
    let s = summarize(&rows);
    assert_eq!(s.len(), 2, "cancelled Vali left out");
    assert_eq!(s[0], CourierSummary { courier: "".into(), delivered: 0, open: 1, fees: 10_000, cod_handed: 0, cod_pending: 60_000 });
    assert_eq!(s[1], CourierSummary { courier: "Ali".into(), delivered: 2, open: 1, fees: 25_000, cod_handed: 50_000, cod_pending: 40_000 });
    assert_eq!(pending_cod_total(&s), 100_000);
    let lines = shift_report_lines(&s);
    assert_eq!(lines[0].0, "YETKAZMALAR");
    assert!(lines.iter().any(|(l, v)| l == "Kuryersiz:" && v == "0 ta yetkazdi"));
    assert!(lines.iter().any(|(l, v)| l == "  Naqd topshirdi:" && v == "50 000 so'm"));
    assert!(lines.iter().any(|(l, v)| l.starts_with("Kuryerlarda") && v == "100 000 so'm"));
    assert!(rows_of(&s, &[]).iter().any(|(l, _, red)| l.starts_with("Kuryerlarda") && *red));
    assert!(shift_report_lines(&[]).is_empty(), "no deliveries: report unchanged");
    assert!(report_lines(&[], &[], usize::MAX).is_empty(), "no deliveries: report unchanged");
    assert_eq!(z_warning(&[]), "");
}

#[test]
fn receipt_and_kitchen_lines_carry_the_address() {
    let d = normalize(&info(10_000, "cod")).unwrap();
    let r = receipt_lines(&d);
    assert_eq!(r[0], format!("Tel: {PHONE}"));
    assert!(r.contains(&"Manzil: Chilonzor 9-kvartal, 12-uy".to_string()));
    assert!(r.iter().any(|l| l.contains("kuryerga naqd")));
    let k = kitchen_lines(&d);
    assert_eq!(k[0], "Manzil: Chilonzor 9-kvartal, 12-uy");
    assert!(k.iter().any(|l| l.contains("KURYER PULNI OLADI")));
    let paid = normalize(&DeliveryInfo { landmark: String::new(), note: String::new(), ..info(0, "paid") }).unwrap();
    assert_eq!(receipt_lines(&paid).len(), 2, "phone + address only");
}

// ---- checkout ----

#[test]
fn delivery_fee_is_added_on_top_and_stored_with_the_order() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, true);
    let pid = product(&db, 25_000);
    let sale = sell(&db, &pid, None, meta("delivery", Some(info(10_000, "paid")))).unwrap();
    assert_eq!(sale.subtotal_uzs, 50_000);
    assert_eq!(sale.total_uzs, 60_000, "fee on top");
    assert_eq!(sale.cash_uzs, 60_000);
    assert_eq!(sale.net_profit_uzs, 60_000 - 25_000, "fee is revenue with no cost");
    let order = sale.cafe.as_ref().unwrap();
    let d = order.delivery.as_ref().unwrap();
    assert_eq!((d.phone.as_str(), d.fee_uzs, d.payment.as_str()), (PHONE, 10_000, "paid"));
    assert_eq!(status_of(&db, &sale.id), (ST_COOKING.to_string(), String::new()));

    // reload (reprint / fiscal) brings the delivery back
    let again = db.cafe_order_by_sale(&sale.id).unwrap().unwrap();
    assert_eq!(again.delivery, order.delivery);

    // sync payload carries cafe.delivery
    let p = sale_payload(&db, &sale.id);
    assert_eq!(p["cafe"]["delivery"]["fee_uzs"], 10_000);
    assert_eq!(p["cafe"]["delivery"]["address"], "Chilonzor 9-kvartal, 12-uy");
    assert_eq!(p["total_uzs"], 60_000);

    // phone -> last address remembered (any phone spelling)
    assert_eq!(
        db.delivery_last_address("901234567").unwrap(),
        Some(("Chilonzor 9-kvartal, 12-uy".to_string(), "Metro yonida".to_string()))
    );
    assert_eq!(db.delivery_last_address("+998 93 000 00 00").unwrap(), None);
    assert_eq!(db.delivery_last_address("bad").unwrap(), None);

    // the printed receipt has the fee line and the address
    let cfg = ReceiptConfig { encoding: TextEnc::Translit, ..ReceiptConfig::default() };
    let text = String::from_utf8_lossy(&crate::hardware::printer::build_receipt_escpos("Kafe", "", &sale, &cfg, None)).to_string();
    assert!(text.contains("Yetkazib berish:"), "{text}");
    assert!(text.contains("10 000 so'm"));
    assert!(text.contains("Manzil: Chilonzor"));
    // and the kitchen ticket the address, no prices
    let ticket = String::from_utf8_lossy(&crate::cafe::kitchen::build_kitchen_ticket_escpos("Kafe", order, "Ali", &cfg)).to_string();
    assert!(ticket.contains("YETKAZIB BERISH"));
    assert!(ticket.contains("Manzil: Chilonzor"));
    assert!(!ticket.contains("10 000"));
}

#[test]
fn other_orders_and_shops_are_unchanged() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, true);
    let pid = product(&db, 25_000);
    let take = sell(&db, &pid, None, meta("takeaway", None)).unwrap();
    assert_eq!(take.total_uzs, 50_000);
    assert!(take.cafe.as_ref().unwrap().delivery.is_none());
    let p = sale_payload(&db, &take.id);
    assert!(p["cafe"].get("delivery").is_none(), "no key for non-delivery orders");
    // a delivery order without details (older till) is a plain labelled order
    let bare = sell(&db, &pid, None, meta("delivery", None)).unwrap();
    assert_eq!(bare.total_uzs, 50_000);
    assert!(sale_payload(&db, &bare.id)["cafe"].get("delivery").is_none());
    // shop sale: no cafe key at all
    let shop = sell(&db, &pid, None, None).unwrap();
    assert!(sale_payload(&db, &shop.id).get("cafe").is_none());
}

#[test]
fn delivery_meta_is_refused_off_module_or_off_type() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, false);
    let pid = product(&db, 25_000);
    let err = sell(&db, &pid, None, meta("delivery", Some(info(10_000, "paid")))).unwrap_err();
    assert!(err.to_string().contains("moduli o'chiq"), "{err}");
    enable(&db, true);
    let err = sell(&db, &pid, None, meta("takeaway", Some(info(10_000, "paid")))).unwrap_err();
    assert!(err.to_string().contains("Yetkazish"), "{err}");
    let err = sell(&db, &pid, None, meta("delivery", Some(DeliveryInfo { address: String::new(), ..info(0, "paid") }))).unwrap_err();
    assert!(err.to_string().contains("manzil"), "{err}");
    // nothing was written by the refused sales
    let n: i64 = db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM cafe_deliveries", [], |r| r.get(0))?)).unwrap();
    assert_eq!(n, 0);
}

#[test]
fn cash_on_delivery_must_be_all_cash() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, true);
    let pid = product(&db, 25_000);
    let card = PaymentSplit { cash_tendered: 0, card: 60_000, debt: 0 };
    let err = sell(&db, &pid, Some(card), meta("delivery", Some(info(10_000, "cod")))).unwrap_err();
    assert!(err.to_string().contains("faqat naqd"), "{err}");
    let nasiya = PaymentSplit { cash_tendered: 30_000, card: 0, debt: 30_000 };
    assert!(sell(&db, &pid, Some(nasiya), meta("delivery", Some(info(10_000, "cod")))).is_err());
    // paid-at-kassa delivery may use a card
    assert!(sell(&db, &pid, Some(card), meta("delivery", Some(info(10_000, "paid")))).is_ok());
    // COD in cash: the shift expects the cash (the courier brings it)
    let shift_before = db.get_open_shift().unwrap().unwrap().expected_cash;
    let cod = sell(&db, &pid, None, meta("delivery", Some(info(10_000, "cod")))).unwrap();
    assert_eq!(cod.cash_uzs, 60_000);
    assert_eq!(db.get_open_shift().unwrap().unwrap().expected_cash, shift_before + 60_000);
}

#[test]
fn courier_flow_and_shift_summary() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, true);
    let pid = product(&db, 25_000);
    let a = sell(&db, &pid, None, meta("delivery", Some(info(10_000, "cod")))).unwrap();
    let b = sell(&db, &pid, None, meta("delivery", Some(info(5_000, "paid")))).unwrap();

    assert!(db.delivery_set_status(&a.id, ST_DELIVERED, "").is_err(), "courier first");
    assert!(db.delivery_set_status(&a.id, ST_ON_WAY, "  ").is_err(), "courier required");
    db.delivery_set_status(&a.id, ST_ON_WAY, " Ali ").unwrap();
    assert_eq!(status_of(&db, &a.id), (ST_ON_WAY.to_string(), "Ali".to_string()));
    db.delivery_set_status(&b.id, ST_ON_WAY, "Ali").unwrap();
    db.delivery_set_status(&b.id, ST_DELIVERED, "").unwrap();
    assert_eq!(status_of(&db, &b.id), (ST_DELIVERED.to_string(), "Ali".to_string()), "courier kept");
    assert!(db.delivery_set_status(&b.id, ST_ON_WAY, "Vali").is_err(), "delivered is final");
    assert!(db.delivery_set_status("nope", ST_ON_WAY, "Ali").is_err());

    let shift = db.get_open_shift().unwrap().unwrap();
    let s = db.delivery_shift_summary(&shift.id).unwrap();
    assert_eq!(s, vec![CourierSummary { courier: "Ali".into(), delivered: 1, open: 1, fees: 15_000, cod_handed: 0, cod_pending: 60_000 }]);

    // list: the open one first, then today's finished one
    let rows = db.delivery_rows(50).unwrap();
    assert_eq!(rows.iter().map(|r| r.sale_id.clone()).collect::<Vec<_>>(), vec![a.id.clone(), b.id.clone()]);
    assert_eq!(rows[0].total_uzs, 60_000);
    assert!(rows[0].order_no > 0);

    db.delivery_set_status(&a.id, ST_DELIVERED, "").unwrap();
    let s = db.delivery_shift_summary(&shift.id).unwrap();
    assert_eq!((s[0].cod_handed, s[0].cod_pending), (60_000, 0));
}

#[test]
fn refund_cancels_the_delivery_and_nets_the_cash() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, true);
    let pid = product(&db, 25_000);
    let before = db.ensure_open_shift("Ali", 0).unwrap().expected_cash;
    let a = sell(&db, &pid, None, meta("delivery", Some(info(10_000, "cod")))).unwrap();
    db.refund_sale(&a.id, "Ali").unwrap();
    assert_eq!(status_of(&db, &a.id).0, ST_CANCELLED);
    let shift = db.get_open_shift().unwrap().unwrap();
    assert_eq!(shift.expected_cash, before, "COD sale + refund net to zero: the drawer never got that cash");
    assert!(db.delivery_shift_summary(&shift.id).unwrap().is_empty());
    assert!(db.delivery_set_status(&a.id, ST_ON_WAY, "Ali").is_err(), "cancelled is final");
}

#[test]
fn cod_cash_crossing_a_shift_boundary() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, true);
    let pid = product(&db, 25_000);
    let a = sell(&db, &pid, None, meta("delivery", Some(info(10_000, "cod")))).unwrap(); // 60 000
    let b = sell(&db, &pid, None, meta("delivery", Some(info(5_000, "cod")))).unwrap(); // 55 000
    let _paid = sell(&db, &pid, None, meta("delivery", Some(info(5_000, "paid")))).unwrap();
    let sh1 = db.get_open_shift().unwrap().unwrap();
    db.delivery_set_status(&a.id, ST_ON_WAY, "Ali").unwrap();

    // Z close of shift 1: both COD orders are still out -> listed in the warning (owner PIN to close anyway)
    let open = db.delivery_open_cod(&sh1.id).unwrap();
    assert_eq!(open.iter().map(|o| (o.sale_id.clone(), o.courier.clone(), o.total_uzs)).collect::<Vec<_>>(),
        vec![(a.id.clone(), "Ali".to_string(), 60_000), (b.id.clone(), String::new(), 55_000)]);
    let w = z_warning(&open);
    assert!(w.contains("2 ta naqd yetkazma") && w.contains("Ali 60 000") && w.contains("kuryersiz 55 000"), "{w}");
    assert!(w.contains("115 000 so'm") && w.contains("PIN"), "{w}");
    assert_eq!(z_close_reason("kam", &open, None), "kam", "no approval: reason unchanged");
    assert_eq!(z_close_reason("kam", &[], Some("Ega")), "kam");
    assert_eq!(z_close_reason("kam", &open, Some("Ega")), "kam · Kuryerlarda naqd: 115 000 so'm (2 ta), egasi ruxsat berdi: Ega");

    // the sales happened clearly before shift 2 (no same-millisecond ambiguity in the test)
    db.with_conn(|c| {
        c.execute("UPDATE sales SET created_at = '2026-01-01T10:00:00+00:00' WHERE id = ?1", [&a.id])?;
        c.execute("UPDATE sales SET created_at = '2026-01-01T10:00:01+00:00' WHERE id = ?1", [&b.id])?;
        Ok(())
    })
    .unwrap();
    let expected = db.get_open_shift().unwrap().unwrap().expected_cash;
    db.close_shift(&sh1.id, expected - 115_000).unwrap();
    db.with_conn(|c| {
        c.execute(
            "UPDATE shifts SET opened_at = '2026-01-01T09:00:00+00:00', closed_at = '2026-01-01T11:00:00+00:00' WHERE id = ?1",
            [&sh1.id],
        )?;
        Ok(())
    })
    .unwrap();

    // shift 2: the courier brings a's cash, b is cancelled (refund)
    let sh2 = db.ensure_open_shift("Ali", 0).unwrap();
    assert!(db.delivery_carried_in(&sh2.id).unwrap().is_empty());
    db.delivery_set_status(&a.id, ST_DELIVERED, "").unwrap();
    db.refund_sale(&b.id, "Ali").unwrap();
    let carried = db.delivery_carried_in(&sh2.id).unwrap();
    assert_eq!(
        carried.iter().map(|c| (c.sale_id.clone(), c.courier.clone(), c.status.clone(), c.total_uzs)).collect::<Vec<_>>(),
        vec![(a.id.clone(), "Ali".to_string(), ST_DELIVERED.to_string(), 60_000), (b.id.clone(), String::new(), ST_CANCELLED.to_string(), 55_000)]
    );
    assert!(db.delivery_carried_in(&sh1.id).unwrap().is_empty(), "shift 1 was closed before they settled");
    assert!(db.delivery_open_cod(&sh2.id).unwrap().is_empty(), "shift 2 sold nothing");

    // X / Z block of shift 2: only "Oldingi smenadan" (no own deliveries)
    let rows = screen_rows(&db, &sh2.id);
    assert_eq!(rows[0].0, "YETKAZMALAR");
    assert_eq!((rows[1].0.as_str(), rows[1].1.as_str()), ("Oldingi smenadan (2 ta):", "115 000 so'm"));
    assert!(rows[2].0.ends_with("· Ali · yetkazildi") && rows[2].1 == "60 000 so'm", "{rows:?}");
    assert!(rows[3].0.ends_with("· kuryersiz · bekor (vozvrat)"), "{rows:?}");
    assert_eq!(print_lines(&db, &sh2.id).len(), 4);

    // a later cancel of a delivered order keeps its first settle stamp (it stays in the shift it was delivered in)
    let settled = |id: &str| -> String {
        db.with_conn(|c| Ok(c.query_row("SELECT settled_at FROM cafe_deliveries WHERE sale_id = ?1", [id], |r| r.get(0))?)).unwrap()
    };
    let first = settled(&a.id);
    db.refund_sale(&a.id, "Ali").unwrap();
    assert_eq!(settled(&a.id), first);
}

#[test]
fn carried_lines_cap_the_screen_list() {
    let c = |n: i64| CarriedCod { sale_id: n.to_string(), order_no: n, courier: "Ali".into(), status: ST_DELIVERED.into(), total_uzs: 10_000 };
    let all: Vec<CarriedCod> = (1..=5).map(c).collect();
    let lines = carried_lines(&all, 3);
    assert_eq!(lines.len(), 5, "header + 3 orders + 'va yana'");
    assert_eq!(lines[0], ("Oldingi smenadan (5 ta):".to_string(), "50 000 so'm".to_string()));
    assert_eq!(lines[1].0, "  №1 · Ali · yetkazildi");
    assert_eq!(lines[4].0, "  va yana 2 ta");
    assert_eq!(carried_lines(&all, usize::MAX).len(), 6);
    assert!(carried_lines(&[], 3).is_empty());
    // with own couriers too: the carried block follows the courier lines
    let s = vec![CourierSummary { courier: "Ali".into(), delivered: 1, ..CourierSummary::default() }];
    let lines = report_lines(&s, &all[..1], 3);
    assert_eq!(lines.iter().filter(|(l, _)| l == "YETKAZMALAR").count(), 1);
    assert_eq!(lines.last().map(|(l, _)| l.as_str()), Some("  №1 · Ali · yetkazildi"));
}

// ---- courier list sync (cafe_config kind `courier`) ----

/// Replays every pending outbox event of `from` into `to` as pulled events of another kassa (seq from `seq0`).
fn replay(from: &Database, to: &Database, seq0: i64) -> Vec<crate::db::remote::RemoteOutcome> {
    from.fetch_pending_outbox(1_000)
        .expect("outbox")
        .into_iter()
        .enumerate()
        .map(|(i, e)| {
            let ev = crate::db::remote::RemoteEvent {
                seq: seq0 + i64::try_from(i).unwrap_or(0),
                event_id: e.id,
                device_id: "kassa-a".into(),
                event_type: e.event_type,
                entity_id: e.entity_id,
                payload: e.payload,
                created_at: e.created_at,
            };
            to.apply_remote_event(&ev, "kassa-b").expect("apply")
        })
        .collect()
}

fn courier_events(db: &Database) -> Vec<serde_json::Value> {
    db.fetch_pending_outbox(1_000)
        .expect("outbox")
        .into_iter()
        .filter(|e| e.event_type == "cafe_config" && e.payload["kind"] == "courier")
        .map(|e| e.payload)
        .collect()
}

#[test]
fn courier_list_syncs_between_kassas_last_writer_wins() {
    let a = Database::open_in_memory().unwrap();
    let b = Database::open_in_memory().unwrap();
    a.delivery_add_courier(" Ali ").unwrap();
    a.delivery_add_courier("Vali").unwrap();
    assert!(a.delivery_add_courier("ALI").is_err(), "duplicate refused, nothing queued");
    a.delivery_remove_courier("vali").unwrap();
    a.delivery_remove_courier("Nobody").unwrap();
    let ev = courier_events(&a);
    assert_eq!(ev.len(), 3, "{ev:?}");
    assert_eq!((ev[0]["key"].as_str(), ev[0]["data"]["name"].as_str()), (Some("ali"), Some("Ali")));
    assert!(ev[2]["data"].is_null(), "removal = data null");

    // b already has its own courier: the lists merge per name
    b.delivery_add_courier("Sardor").unwrap();
    let b_events = b.fetch_pending_outbox(1_000).unwrap().len();
    replay(&a, &b, 1);
    assert_eq!(DeliverySettings::load(&b).couriers, vec!["Sardor".to_string(), "Ali".to_string()]);
    assert_eq!(b.fetch_pending_outbox(1_000).unwrap().len(), b_events, "applied events are never queued again");

    // a stale add (older than b's removal) changes nothing
    b.delivery_remove_courier("Ali").unwrap();
    let stale = serde_json::json!({"kind": "courier", "key": "ali", "updated_at": "2020-01-01T00:00:00Z", "data": {"name": "Ali", "sort_order": 0}});
    let out = b
        .with_conn(|c| crate::cafe::config_sync::apply_remote(c, &stale, &mut Vec::new()))
        .unwrap();
    assert_eq!(out, crate::db::remote::RemoteOutcome::Ignored);
    assert_eq!(DeliverySettings::load(&b).couriers, vec!["Sardor".to_string()]);

    // a name that does not match its key is malformed (skipped with a WARN by the pull loop)
    let bad = serde_json::json!({"kind": "courier", "key": "x", "updated_at": "2030-01-01T00:00:00Z", "data": {"name": "Ali"}});
    assert!(b.with_conn(|c| crate::cafe::config_sync::apply_remote(c, &bad, &mut Vec::new())).is_err());
}

#[test]
fn couriers_saved_before_sync_are_sent_with_the_next_edit() {
    let db = Database::open_in_memory().unwrap();
    // a list stored by the previous version (no cafe_config events)
    DeliverySettings { default_fee: 5_000, couriers: vec!["Ali".into(), "Vali".into()] }.save(&db).unwrap();
    assert!(courier_events(&db).is_empty());
    db.delivery_add_courier("Sardor").unwrap();
    let keys: Vec<String> = courier_events(&db).iter().map(|e| e["key"].as_str().unwrap_or("").to_string()).collect();
    assert_eq!(keys, vec!["ali", "vali", "sardor"]);
    db.delivery_add_courier("Jasur").unwrap();
    assert_eq!(courier_events(&db).len(), 4, "already sent couriers are not queued again");
    assert_eq!(DeliverySettings::load(&db).default_fee, 5_000, "the fee stays local and untouched");
}

#[test]
fn courier_added_again_after_removal_is_synced() {
    let a = Database::open_in_memory().unwrap();
    let b = Database::open_in_memory().unwrap();
    a.delivery_add_courier("Ali").unwrap();
    a.delivery_remove_courier("Ali").unwrap();
    a.delivery_add_courier("ali ").unwrap();
    let ev = courier_events(&a);
    assert_eq!(ev.len(), 3, "add, remove and the re-add are all queued: {ev:?}");
    assert!(ev[1]["data"].is_null());
    assert_eq!((ev[2]["key"].as_str(), ev[2]["data"]["name"].as_str()), (Some("ali"), Some("ali")));
    let stamps: Vec<_> = ev.iter().map(|e| parse_ts(e["updated_at"].as_str().unwrap_or(""))).collect();
    assert!(stamps[2] > stamps[1] && stamps[1] > stamps[0], "each change is newer than the last: {stamps:?}");
    // the other kassa ends with the courier back in its list
    replay(&a, &b, 1);
    assert_eq!(DeliverySettings::load(&b).couriers, vec!["ali".to_string()]);
    // and a second removal travels too
    a.delivery_remove_courier("ALI").unwrap();
    let ev = courier_events(&a);
    assert_eq!(ev.len(), 4);
    assert!(ev[3]["data"].is_null());
}

// ---- status sync (event `cafe_delivery_status`) ----

fn status_events(db: &Database) -> Vec<serde_json::Value> {
    db.fetch_pending_outbox(1_000)
        .expect("outbox")
        .into_iter()
        .filter(|e| e.event_type == STATUS_EVENT)
        .map(|e| e.payload)
        .collect()
}

fn remote_status(db: &Database, sale_id: &str) -> (String, String) {
    db.with_conn(|c| {
        Ok(c.query_row("SELECT status, courier FROM cafe_remote_deliveries WHERE sale_id = ?1", [sale_id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?)
    })
    .unwrap()
}

fn apply_status(db: &Database, payload: serde_json::Value) -> Result<crate::db::remote::RemoteOutcome, DbError> {
    db.with_conn(|c| apply_remote_status(c, &payload))
}

#[test]
fn status_merge_rule() {
    let (t1, t2) = ("2026-12-28T10:00:00Z", "2026-12-28T10:05:00+00:00");
    assert!(status_wins(ST_COOKING, "", t1, ST_ON_WAY, "Ali", t2));
    assert!(status_wins(ST_COOKING, "", t2, ST_ON_WAY, "Ali", t1), "on_way beats cooking whatever the clocks say");
    assert!(!status_wins(ST_ON_WAY, "Ali", t2, ST_ON_WAY, "Vali", t1), "older loses");
    assert!(status_wins(ST_ON_WAY, "Ali", t1, ST_ON_WAY, "Ali", t1), "equal version applies (idempotent replay)");
    assert!(status_wins(ST_ON_WAY, "Ali", t1, ST_ON_WAY, "Vali", t1), "equal stamp: the greater courier wins");
    assert!(!status_wins(ST_ON_WAY, "Vali", t1, ST_ON_WAY, "Ali", t1));
    assert!(!status_wins(ST_DELIVERED, "Ali", t1, ST_ON_WAY, "Vali", t2), "a newer on_way cannot reopen delivered");
    assert!(status_wins(ST_ON_WAY, "Vali", t2, ST_DELIVERED, "Ali", t1), "delivered beats an open status, even newer");
    assert!(status_wins(ST_DELIVERED, "Ali", t1, ST_DELIVERED, "Ali", t2), "delivered vs delivered: newer wins");
    assert!(!status_wins(ST_DELIVERED, "Ali", t2, ST_DELIVERED, "Ali", t1));
    assert!(status_wins(ST_DELIVERED, "Ali", t2, ST_CANCELLED, "Ali", t1), "cancel beats everything, even older");
    assert!(!status_wins(ST_CANCELLED, "Ali", t1, ST_DELIVERED, "Ali", t2), "cancelled is final");
    assert!(status_wins(ST_COOKING, "", "", ST_ON_WAY, "Ali", t1), "unparsable current stamp loses");
    assert!(!status_wins(ST_ON_WAY, "Ali", t1, ST_ON_WAY, "Ali", "kecha"));
}

/// Applies versions one by one with the merge rule (like `apply_remote_status`); returns the final version.
fn fold_versions(order: &[(&'static str, &'static str, &'static str)]) -> (&'static str, &'static str, &'static str) {
    let mut cur = (ST_COOKING, "", "2026-12-28T09:00:00Z");
    for v in order {
        if status_wins(cur.0, cur.1, cur.2, v.0, v.1, v.2) {
            cur = *v;
        }
    }
    cur
}

#[test]
fn status_merge_is_independent_of_arrival_order() {
    let versions = [
        (ST_ON_WAY, "Ali", "2026-12-28T10:00:00Z"),
        (ST_ON_WAY, "Vali", "2026-12-28T10:00:00Z"),
        (ST_ON_WAY, "Sardor", "2026-12-28T10:30:00Z"), // a fast clock on another kassa
        (ST_DELIVERED, "Ali", "2026-12-28T10:10:00Z"),
        (ST_DELIVERED, "Vali", "2026-12-28T10:20:00Z"),
        (ST_CANCELLED, "Ali", "2026-12-28T10:05:00Z"),
        (ST_CANCELLED, "", "2026-12-28T10:06:00Z"),
    ];
    // every pair, both orders
    for a in &versions {
        for b in &versions {
            assert_eq!(fold_versions(&[*a, *b]), fold_versions(&[*b, *a]), "{a:?} / {b:?}");
        }
    }
    // the delivered-vs-newer-on_way case of the review: delivered wins both ways
    let (d, w) = (versions[3], versions[2]);
    assert_eq!(fold_versions(&[d, w]).0, ST_DELIVERED);
    assert_eq!(fold_versions(&[w, d]).0, ST_DELIVERED);
    // all of them, forwards and backwards
    let mut rev = versions;
    rev.reverse();
    assert_eq!(fold_versions(&versions), fold_versions(&rev));
    assert_eq!(fold_versions(&versions), versions[6]);
}

#[test]
fn kassas_converge_whatever_order_status_events_arrive() {
    // kassa a sold the order; b and c mirror it and receive the same two events in opposite orders
    let a = Database::open_in_memory().unwrap();
    let b = Database::open_in_memory().unwrap();
    let c = Database::open_in_memory().unwrap();
    for db in [&a, &b, &c] {
        enable(db, true);
    }
    let pid = product(&a, 25_000);
    let s1 = sell(&a, &pid, None, meta("delivery", Some(info(10_000, "cod")))).unwrap();
    replay(&a, &b, 1);
    replay(&a, &c, 1);
    let delivered = serde_json::json!({"sale_id": s1.id, "order_id": "", "status": "delivered", "courier": "Ali", "updated_at": "2026-12-28T10:00:00Z"});
    // a kassa with a fast clock reassigns after the order was already delivered elsewhere
    let on_way = serde_json::json!({"sale_id": s1.id, "order_id": "", "status": "on_way", "courier": "Vali", "updated_at": "2026-12-28T11:00:00Z"});
    apply_status(&b, delivered.clone()).unwrap();
    apply_status(&b, on_way.clone()).unwrap();
    apply_status(&c, on_way.clone()).unwrap();
    apply_status(&c, delivered.clone()).unwrap();
    assert_eq!(remote_status(&b, &s1.id), (ST_DELIVERED.to_string(), "Ali".to_string()));
    assert_eq!(remote_status(&b, &s1.id), remote_status(&c, &s1.id));
    // the selling kassa itself converges too, both orders
    apply_status(&a, on_way).unwrap();
    apply_status(&a, delivered).unwrap();
    assert_eq!(status_of(&a, &s1.id), (ST_DELIVERED.to_string(), "Ali".to_string()));
}

#[test]
fn status_changes_are_queued_with_the_change() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, true);
    let pid = product(&db, 25_000);
    let a = sell(&db, &pid, None, meta("delivery", Some(info(10_000, "cod")))).unwrap();
    assert!(status_events(&db).is_empty(), "a new delivery is cooking: the sale itself carries it");
    db.delivery_set_status(&a.id, ST_ON_WAY, "Ali").unwrap();
    assert!(db.delivery_set_status(&a.id, ST_DELIVERED, "").is_ok());
    let ev = status_events(&db);
    assert_eq!(ev.len(), 2);
    assert_eq!((ev[0]["sale_id"].as_str(), ev[0]["status"].as_str(), ev[0]["courier"].as_str()), (Some(a.id.as_str()), Some(ST_ON_WAY), Some("Ali")));
    assert_eq!((ev[1]["status"].as_str(), ev[1]["courier"].as_str()), (Some(ST_DELIVERED), Some("Ali")));
    assert!(!ev[0]["order_id"].as_str().unwrap_or("").is_empty());
    assert!(parse_ts(ev[1]["updated_at"].as_str().unwrap_or("")) >= parse_ts(ev[0]["updated_at"].as_str().unwrap_or("")));
    // a refused change queues nothing
    assert!(db.delivery_set_status(&a.id, ST_ON_WAY, "Vali").is_err());
    assert_eq!(status_events(&db).len(), 2);
    // a refund of an ordinary (non-delivery) sale queues no delivery event
    let plain = sell(&db, &pid, None, meta("takeaway", None)).unwrap();
    db.refund_sale(&plain.id, "Ali").unwrap();
    assert_eq!(status_events(&db).len(), 2);
    // the refund of a delivered order still cancels it (and says so)
    db.refund_sale(&a.id, "Ali").unwrap();
    let ev = status_events(&db);
    assert_eq!((ev.len(), ev[2]["status"].as_str(), ev[2]["courier"].as_str()), (3, Some(ST_CANCELLED), Some("Ali")));
}

#[test]
fn status_syncs_to_the_other_kassa_and_back() {
    let a = Database::open_in_memory().unwrap();
    let b = Database::open_in_memory().unwrap();
    enable(&a, true);
    enable(&b, true);
    let pid = product(&a, 25_000);
    let s1 = sell(&a, &pid, None, meta("delivery", Some(info(10_000, "cod")))).unwrap();
    let s2 = sell(&a, &pid, None, meta("delivery", Some(info(5_000, "paid")))).unwrap();

    // b pulls a's sales: both deliveries are in b's list (mirror rows), oldest open first
    replay(&a, &b, 1);
    let rows = b.delivery_rows(50).unwrap();
    assert_eq!(rows.iter().map(|r| (r.sale_id.clone(), r.remote)).collect::<Vec<_>>(), vec![(s1.id.clone(), true), (s2.id.clone(), true)]);
    assert_eq!((rows[0].total_uzs, rows[0].info.payment.as_str(), rows[0].info.address.as_str()), (60_000, PAY_COD, "Chilonzor 9-kvartal, 12-uy"));
    assert!(rows[0].order_no > 0);
    assert_eq!(b.delivery_active_count().unwrap(), 2);
    assert!(a.delivery_rows(50).unwrap().iter().all(|r| !r.remote), "own deliveries are not mirrored");

    // a sends the courier; b sees it
    a.delivery_set_status(&s1.id, ST_ON_WAY, "Ali").unwrap();
    replay(&a, &b, 100);
    assert_eq!(remote_status(&b, &s1.id), (ST_ON_WAY.to_string(), "Ali".to_string()));

    // the courier comes back to kassa b: b marks it delivered, a's own row and shift summary follow
    let b_before = status_events(&b).len();
    b.delivery_set_status(&s1.id, ST_DELIVERED, "").unwrap();
    assert_eq!(status_events(&b).len(), b_before + 1);
    replay(&b, &a, 1);
    assert_eq!(status_of(&a, &s1.id), (ST_DELIVERED.to_string(), "Ali".to_string()));
    let shift = a.get_open_shift().unwrap().unwrap();
    let sum = a.delivery_shift_summary(&shift.id).unwrap();
    // s2 has no courier yet (its row sorts first): look Ali's row up by name
    let ali = sum.iter().find(|c| c.courier == "Ali").cloned().unwrap_or_default();
    assert_eq!((ali.courier.as_str(), ali.cod_handed, ali.cod_pending), ("Ali", 60_000, 0));
    assert!(status_events(&a).iter().all(|e| e["status"] != ST_DELIVERED), "applied events are never queued again");

    // a late, older "on the way" cannot reopen a delivered order
    let stale = serde_json::json!({"sale_id": s1.id, "order_id": "", "status": "on_way", "courier": "Vali", "updated_at": "2020-01-01T00:00:00Z"});
    assert_eq!(apply_status(&a, stale).unwrap(), crate::db::remote::RemoteOutcome::Ignored);
    assert_eq!(status_of(&a, &s1.id).0, ST_DELIVERED);

    // the refund on a cancels the mirror on b
    a.refund_sale(&s2.id, "Ali").unwrap();
    replay(&a, &b, 200);
    assert_eq!(remote_status(&b, &s2.id).0, ST_CANCELLED);
    assert_eq!(b.delivery_active_count().unwrap(), 0);

    // unknown delivery: nothing to change; bad payloads are malformed
    let unknown = serde_json::json!({"sale_id": "nope", "status": "delivered", "updated_at": "2030-01-01T00:00:00Z"});
    assert_eq!(apply_status(&b, unknown).unwrap(), crate::db::remote::RemoteOutcome::Ignored);
    for bad in [
        serde_json::json!({"sale_id": s1.id, "status": "lost", "updated_at": "2030-01-01T00:00:00Z"}),
        serde_json::json!({"sale_id": s1.id, "status": "cooking", "updated_at": "2030-01-01T00:00:00Z"}),
        serde_json::json!({"sale_id": "", "status": "delivered", "updated_at": "2030-01-01T00:00:00Z"}),
        serde_json::json!({"sale_id": s1.id, "status": "delivered", "updated_at": "kecha"}),
    ] {
        assert!(apply_status(&b, bad.clone()).is_err(), "{bad}");
    }
}

#[test]
fn remote_cod_delivery_names_the_selling_kassa() {
    let a = Database::open_in_memory().unwrap();
    let b = Database::open_in_memory().unwrap();
    enable(&a, true);
    enable(&b, true);
    a.set_setting(crate::db::remote::SETTING_KASSA_NO, "2").unwrap();
    let pid = product(&a, 25_000);
    let cod = sell(&a, &pid, None, meta("delivery", Some(info(10_000, "cod")))).unwrap();
    let paid = sell(&a, &pid, None, meta("delivery", Some(info(5_000, "paid")))).unwrap();
    replay(&a, &b, 1);
    let rows = b.delivery_rows(50).unwrap();
    let row = |id: &str| rows.iter().find(|r| r.sale_id == id).cloned().unwrap();
    assert_eq!(row(&cod.id).kassa_no, 2);
    assert_eq!(remote_cod_note(&row(&cod.id)).as_deref(), Some("Naqd pul (60 000 so'm) sotgan kassaga topshirilsin (Kassa 2)"));
    assert_eq!(remote_cod_note(&row(&paid.id)), None, "prepaid: no cash to hand over");
    let own = a.delivery_rows(50).unwrap();
    assert!(own.iter().all(|r| r.kassa_no == 0 && remote_cod_note(r).is_none()), "own orders: no note");
    let mut unknown = row(&cod.id);
    unknown.kassa_no = 0;
    assert_eq!(remote_cod_note(&unknown).as_deref(), Some("Naqd pul (60 000 so'm) sotgan kassaga topshirilsin (boshqa kassa)"));
}

#[test]
fn shop_sales_are_not_mirrored() {
    let a = Database::open_in_memory().unwrap();
    let b = Database::open_in_memory().unwrap();
    let pid = product(&a, 25_000);
    sell(&a, &pid, None, None).unwrap();
    replay(&a, &b, 1);
    assert!(b.delivery_rows(50).unwrap().is_empty());
    assert!(status_events(&a).is_empty());
}

#[test]
fn building_shop_delivers_without_cafe_mode() {
    let db = Database::open_in_memory().unwrap();
    let pid = product(&db, 25_000);
    // never configured / grocery: the opt-in module is off, a delivery meta is refused
    let err = sell(&db, &pid, None, meta("delivery", Some(info(10_000, "paid")))).unwrap_err();
    assert!(err.to_string().contains("moduli o'chiq"), "{err}");
    assert!(!shop_module_on(&db));
    crate::modules::BusinessModules { business_type: "grocery".into(), ..Default::default() }.save(&db).unwrap();
    assert!(!shop_module_on(&db));
    // building: delivery is in the default set, in shop mode (no cafe features at all)
    crate::modules::BusinessModules { business_type: "building".into(), ..Default::default() }.save(&db).unwrap();
    assert!(shop_module_on(&db));
    let sale = sell(&db, &pid, None, meta("delivery", Some(info(15_000, "cod")))).unwrap();
    assert_eq!(sale.total_uzs, 65_000, "fee on top");
    let d = sale.cafe.as_ref().and_then(|o| o.delivery.clone()).expect("delivery stored");
    assert_eq!(d.phone, PHONE);
    assert_eq!(status_of(&db, &sale.id).0, ST_COOKING);
    db.delivery_add_courier("Jasur").unwrap();
    db.delivery_set_status(&sale.id, ST_ON_WAY, "Jasur").unwrap();
    db.delivery_set_status(&sale.id, ST_DELIVERED, "").unwrap();
    assert_eq!(status_of(&db, &sale.id).0, ST_DELIVERED);
    assert_eq!(sale_payload(&db, &sale.id)["cafe"]["delivery"]["payment"], "cod");
    assert_eq!(shop_status_label(ST_COOKING), "Yig'ilmoqda");
    assert_eq!(shop_status_label(ST_ON_WAY), status_label(ST_ON_WAY));
    // the owner switches it off: refused again, existing rows stay
    crate::modules::BusinessModules {
        business_type: "building".into(),
        modules: [("delivery".to_string(), false)].into_iter().collect(),
        ..Default::default()
    }
    .save(&db)
    .unwrap();
    assert!(!shop_module_on(&db));
    assert!(sell(&db, &pid, None, meta("delivery", Some(info(0, "paid")))).is_err());
    assert_eq!(status_of(&db, &sale.id).0, ST_DELIVERED);
}

#[test]
fn cafe_delivery_ignores_the_business_profile() {
    let db = Database::open_in_memory().unwrap();
    enable(&db, false);
    // a building-type module profile cannot switch delivery on while the kassa runs cafe mode
    crate::modules::BusinessModules { business_type: "building".into(), ..Default::default() }.save(&db).unwrap();
    let pid = product(&db, 25_000);
    let err = sell(&db, &pid, None, meta("delivery", Some(info(10_000, "paid")))).unwrap_err();
    assert!(err.to_string().contains("moduli o'chiq"), "{err}");
    assert!(!shop_module_on(&db));
}
