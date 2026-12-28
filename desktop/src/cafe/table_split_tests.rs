//! Tests of `cafe::table_split` (split bill, merge tables, move lines).
use super::*;
use crate::cafe::open_orders::{unsent_lines, CafeTable, CafeTableInput, OpenOrderLineInput};
use crate::cafe::orders::{CafeLineMeta, CafeOrderMeta};
use crate::db::products::UpsertProductInput;
use crate::db::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod, SaleRecord};

fn product(db: &Database, name: &str, barcode: &str, price: i64) -> String {
    db.upsert_product(UpsertProductInput {
        id: None,
        name: name.into(),
        barcode: barcode.into(),
        pack_barcode: None,
        category: "Taomlar".into(),
        pack_qty: 1,
        stock_qty: 50,
        min_stock_qty: 0,
        cost_price: price / 2,
        sale_price: price,
        pack_sale_price: None,
        is_marked: false,
    })
    .expect("product")
    .id
}

fn table(db: &Database, label: &str) -> CafeTable {
    db.cafe_table_upsert(&CafeTableInput { label: label.into(), seats: 4, ..Default::default() }).expect("table")
}

fn line(pid: &str, qty: i64) -> OpenOrderLineInput {
    OpenOrderLineInput { product_id: pid.into(), qty, ..Default::default() }
}

fn noted(pid: &str, qty: i64, note: &str) -> OpenOrderLineInput {
    OpenOrderLineInput { product_id: pid.into(), qty, note: note.into(), ..Default::default() }
}

fn order(db: &Database, id: &str) -> OpenOrder {
    db.cafe_open_order(id).expect("read").expect("order")
}

/// Pays `items` = [(product, qty, take line id)] as one partial receipt of `open_order_id` (`""` line id = an extra
/// item that is not taken off the table).
fn pay_part(db: &Database, open_order_id: &str, items: &[(&str, i64, &str)]) -> DbResult<SaleRecord> {
    let shift = db.ensure_open_shift("Ali", 0)?;
    let takes = items
        .iter()
        .enumerate()
        .filter(|(_, (_, _, lid))| !lid.is_empty())
        .map(|(i, (_, q, lid))| OpenOrderTake { item_index: i, line_id: (*lid).into(), qty: *q })
        .collect();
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
            .iter()
            .map(|(pid, q, _)| CheckoutItemInput { product_id: (*pid).into(), sold_as_pack: false, input_qty: *q, marking_code: None, variant_id: None })
            .collect(),
        cafe: Some(CafeOrderMeta {
            order_type: "dine_in".into(),
            table_label: "5".into(),
            lines: items
                .iter()
                .map(|(pid, q, _)| CafeLineMeta { product_id: (*pid).into(), qty: *q, note: String::new(), kitchen_sent_qty: 0 })
                .collect(),
            open_order_id: open_order_id.into(),
            open_order_take: takes,
            ..CafeOrderMeta::default()
        }),
    })
}

// ------------------------------------------------------------------ pure helpers

#[test]
fn equal_parts_give_the_remainder_to_the_last_share() {
    assert_eq!(equal_parts(100_000, 3), vec![33_333, 33_333, 33_334]);
    assert_eq!(equal_parts(90_000, 3), vec![30_000, 30_000, 30_000]);
    assert_eq!(equal_parts(5, 4), vec![1, 1, 1, 2]);
    assert_eq!(equal_parts(2, 4), vec![0, 0, 0, 2], "tiny totals still add up");
    assert_eq!(equal_parts(77_777, 1), vec![77_777]);
    assert_eq!(equal_parts(10, 0), vec![10], "n clamped to 1");
    assert_eq!(equal_parts(-5, 2), vec![0, 0], "negative total counts as 0");
    assert_eq!(equal_parts(1_000, 99).len(), MAX_EQUAL_PARTS as usize);
    for (total, n) in [(1_234_567, 7), (999_999_999, 20), (1, 2), (0, 5)] {
        let parts = equal_parts(total, n);
        assert_eq!(parts.iter().sum::<i64>(), total, "{total}/{n}");
        assert!(parts.iter().all(|p| *p >= 0));
    }
}

#[test]
fn group_take_is_proportional_and_never_loses_a_modifier() {
    assert_eq!(group_take(4, 2, 4), 2, "one cheese per lavash");
    assert_eq!(group_take(4, 4, 3), 3, "the whole dish takes every option");
    assert_eq!(group_take(3, 1, 1), 0, "1/3 of one option rounds to 0 ...");
    assert_eq!(group_take(3, 2, 1), 1, "... 2/3 rounds to 1");
    assert_eq!(group_take(2, 1, 1), 1, "half rounds up");
    assert_eq!(group_take(4, 0, 4), 0);
    assert_eq!(group_take(0, 1, 4), 0);
    assert_eq!(group_take(4, 9, 4), 4, "k above the dish = all");
    // the two receipts together always hold the whole option quantity
    for (n, m) in [(4, 3), (5, 2), (7, 7), (3, 1)] {
        for k in 0..=n {
            let a = group_take(n, k, m);
            assert!(a <= m && m - a >= 0, "{n} {k} {m}");
        }
    }
}

#[test]
fn sent_units_go_with_the_part_that_leaves_first() {
    assert_eq!(sent_taken(2, 4, 3), 2, "paid 2 of 4, 3 sent: both paid ones were sent");
    assert_eq!(sent_taken(3, 4, 1), 1);
    assert_eq!(sent_taken(2, 4, 0), 0);
    assert_eq!(sent_taken(2, 4, 9), 2, "sent clamped to qty");
    // what stays never has more sent than it has dishes
    for qty in 1..=5 {
        for sent in 0..=qty {
            for take in 0..=qty {
                let t = sent_taken(take, qty, sent);
                assert!(sent - t <= qty - take, "qty {qty} sent {sent} take {take}");
                assert!(t <= take && t <= sent);
            }
        }
    }
}

#[test]
fn service_charge_of_partial_receipts_is_proportional() {
    let f = crate::cafe::features::CafeFeatures::preset("cafe");
    assert_eq!(f.service_charge_pct, 10);
    let whole = f.service_charge_for(87_000, "dine_in");
    let parts = [28_000, 45_000, 14_000];
    let sum: i64 = parts.iter().map(|p| f.service_charge_for(*p, "dine_in")).sum();
    assert_eq!(whole, 8_700);
    assert_eq!(sum, 2_800 + 4_500 + 1_400);
    // rounding (floor per receipt) can only lose < 1 so'm per receipt
    let odd = [33_333, 33_333, 33_334];
    let odd_sum: i64 = odd.iter().map(|p| f.service_charge_for(*p, "dine_in")).sum();
    let odd_whole = f.service_charge_for(100_000, "dine_in");
    assert!(odd_whole - odd_sum >= 0 && odd_whole - odd_sum < odd.len() as i64, "{odd_whole} vs {odd_sum}");
}

#[test]
fn line_groups_keep_options_with_their_dish() {
    let mk = |pid: &str| OpenOrderLine { id: pid.into(), product_id: pid.into(), qty: 1, ..Default::default() };
    let lines = vec![mk("lavash"), mk("cheese"), mk("spicy"), mk("cola"), mk("cheese"), mk("lavash")];
    let mods: HashSet<String> = ["cheese".to_string(), "spicy".to_string()].into_iter().collect();
    assert_eq!(line_groups(&lines, &mods), vec![0..3, 3..5, 5..6]);
    let lead = vec![mk("cheese"), mk("lavash")];
    assert_eq!(line_groups(&lead, &mods), vec![0..1, 1..2], "an option with no dish is its own group");
}

#[test]
fn group_picks_take_options_proportionally() {
    let l = |id: &str, qty: i64| OpenOrderLine { id: id.into(), product_id: id.into(), qty, ..Default::default() };
    let lines = vec![l("lavash", 4), l("cheese", 4), l("spicy", 1)];
    // 2 of 4 lavash: 2 of 4 cheese, and the single spicy (1 * 2 / 4 = 0.5) rounds half up
    assert_eq!(
        group_picks(&lines, 0..3, 2),
        vec![
            LinePick { line_id: "lavash".into(), qty: 2 },
            LinePick { line_id: "cheese".into(), qty: 2 },
            LinePick { line_id: "spicy".into(), qty: 1 },
        ]
    );
    assert_eq!(group_picks(&lines, 0..3, 1).iter().map(|p| p.qty).collect::<Vec<_>>(), vec![1, 1], "1/4 of a spicy rounds to 0");
    let all = group_picks(&lines, 0..3, 4);
    assert_eq!(all.iter().map(|p| p.qty).collect::<Vec<_>>(), vec![4, 4, 1]);
    assert!(group_picks(&lines, 0..3, 0).is_empty());
}

// ------------------------------------------------------------------ partial payment

#[test]
fn paying_part_of_a_table_leaves_the_rest_open_and_the_last_part_frees_it() {
    let db = Database::open_in_memory().unwrap();
    let t = table(&db, "5");
    let tea = product(&db, "Choy", "4780000002001", 5_000);
    let plov = product(&db, "Osh", "4780000002002", 35_000);
    let o = db.cafe_open_order_create(&t.id, "Ali").unwrap();
    db.cafe_open_order_save_lines(&o.id, &[line(&tea, 4), line(&plov, 2)]).unwrap();
    let cur = order(&db, &o.id);
    let (tea_line, plov_line) = (cur.lines[0].id.clone(), cur.lines[1].id.clone());

    // guest 1: 2 of 4 teas and one plov
    let sale = pay_part(&db, &o.id, &[(&tea, 2, &tea_line), (&plov, 1, &plov_line)]).expect("part 1");
    assert_eq!(sale.total_uzs, 2 * 5_000 + 35_000);
    let left = order(&db, &o.id);
    assert_eq!(left.status, "open", "the rest stays on the table");
    assert_eq!(left.lines.iter().map(|l| (l.id.clone(), l.qty)).collect::<Vec<_>>(), vec![(tea_line.clone(), 2), (plov_line.clone(), 1)]);
    assert_eq!(db.get_product_by_id(&tea).unwrap().stock_qty, 48, "stock leaves with the paid part only");
    assert_eq!(db.cafe_open_order_for_table(&t.id).unwrap().map(|x| x.id), Some(o.id.clone()), "table still busy");

    // an extra item on the partial receipt is just sold (nothing taken off the table)
    let cola = product(&db, "Cola", "4780000002003", 9_000);
    pay_part(&db, &o.id, &[(&tea, 1, &tea_line), (&cola, 1, "")]).expect("part 2 with an extra cola");
    assert_eq!(order(&db, &o.id).lines.iter().map(|l| l.qty).collect::<Vec<_>>(), vec![1, 1]);

    // the last part pays the rest: the table is free, the order is paid
    pay_part(&db, &o.id, &[(&tea, 1, &tea_line), (&plov, 1, &plov_line)]).expect("last part");
    let done = order(&db, &o.id);
    assert_eq!(done.status, "paid");
    assert!(done.lines.is_empty());
    assert!(db.cafe_open_order_for_table(&t.id).unwrap().is_none());
}

#[test]
fn a_stale_take_rolls_the_whole_sale_back() {
    let db = Database::open_in_memory().unwrap();
    let t = table(&db, "5");
    let tea = product(&db, "Choy", "4780000002011", 5_000);
    let plov = product(&db, "Osh", "4780000002012", 35_000);
    let o = db.cafe_open_order_create(&t.id, "").unwrap();
    db.cafe_open_order_save_lines(&o.id, &[line(&tea, 2), line(&plov, 1)]).unwrap();
    let cur = order(&db, &o.id);
    let tea_line = cur.lines[0].id.clone();

    let err = pay_part(&db, &o.id, &[(&tea, 3, &tea_line)]).expect_err("more than the table has");
    assert!(err.to_string().contains("o'zgargan"), "{err}");
    let err = pay_part(&db, &o.id, &[(&plov, 1, &tea_line)]).expect_err("product does not match the line");
    assert!(err.to_string().contains("o'zgargan"), "{err}");
    let err = pay_part(&db, &o.id, &[(&tea, 1, "no-such-line")]).expect_err("unknown line");
    assert!(err.to_string().contains("o'zgargan"), "{err}");
    // the same line twice on one receipt line of 1 cannot take 2
    let shift = db.ensure_open_shift("Ali", 0).unwrap();
    let twice = db.complete_sale(CheckoutInput { price_list_id: String::new(),
        split: None,
        shift_id: shift.id,
        cashier_name: "Ali".into(),
        payment_method: PaymentMethod::Cash,
        customer_name: String::new(),
        customer_phone: String::new(),
        discount_uzs: 0,
        paid_uzs: 0,
        items: vec![CheckoutItemInput { product_id: tea.clone(), sold_as_pack: false, input_qty: 1, marking_code: None, variant_id: None }],
        cafe: Some(CafeOrderMeta {
            order_type: "dine_in".into(),
            open_order_id: o.id.clone(),
            open_order_take: vec![
                OpenOrderTake { item_index: 0, line_id: tea_line.clone(), qty: 1 },
                OpenOrderTake { item_index: 0, line_id: tea_line.clone(), qty: 1 },
            ],
            ..CafeOrderMeta::default()
        }),
    });
    assert!(twice.is_err(), "takes of one receipt line never exceed its quantity");

    assert_eq!(order(&db, &o.id).lines.iter().map(|l| l.qty).collect::<Vec<_>>(), vec![2, 1], "nothing taken");
    assert_eq!(db.get_product_by_id(&tea).unwrap().stock_qty, 50, "no stock moved");

    // a closed order refuses partial payments too
    db.cafe_open_order_cancel(&o.id, "test").unwrap();
    assert!(pay_part(&db, &o.id, &[(&tea, 1, &tea_line)]).is_err());
}

#[test]
fn kitchen_sent_units_are_paid_first_and_never_resent() {
    let db = Database::open_in_memory().unwrap();
    let t = table(&db, "5");
    let tea = product(&db, "Choy", "4780000002021", 5_000);
    let o = db.cafe_open_order_create(&t.id, "").unwrap();
    db.cafe_open_order_save_lines(&o.id, &[line(&tea, 4)]).unwrap();
    db.cafe_open_order_add_sent(&o.id, &[(tea.clone(), false, 3)]).unwrap();
    let tea_line = order(&db, &o.id).lines[0].id.clone();

    // pay 2: both were sent -> the receipt's kitchen ticket prints nothing; the table keeps 1 sent + 1 unsent
    let sale = pay_part(&db, &o.id, &[(&tea, 2, &tea_line)]).unwrap();
    let rec = sale.cafe.expect("cafe order");
    assert_eq!((rec.lines[0].qty, rec.lines[0].kitchen_sent_qty, rec.lines[0].kitchen_qty()), (2, 2, 0));
    let left = order(&db, &o.id);
    assert_eq!((left.lines[0].qty, left.lines[0].kitchen_sent_qty), (2, 1));
    assert_eq!(unsent_lines(&left).iter().map(|(_, q)| *q).collect::<Vec<_>>(), vec![1], "only the unsent tea goes next round");

    // pay the remaining 2: 1 was sent, the ticket prints only 1
    let sale = pay_part(&db, &o.id, &[(&tea, 2, &tea_line)]).unwrap();
    let rec = sale.cafe.expect("cafe order");
    assert_eq!((rec.lines[0].kitchen_sent_qty, rec.lines[0].kitchen_qty()), (1, 1));
    assert_eq!(order(&db, &o.id).status, "paid");
}

// ------------------------------------------------------------------ merge and move

#[test]
fn merge_follows_the_cart_key_rules_and_keeps_sent_amounts() {
    let db = Database::open_in_memory().unwrap();
    let a = table(&db, "1");
    let b = table(&db, "2");
    let lavash = product(&db, "Lavash", "4780000002031", 28_000);
    let cheese = product(&db, "Pishloq", "4780000002032", 3_000);
    let cola = product(&db, "Cola", "4780000002033", 9_000);
    // cheese is a modifier option
    db.with_conn(|conn| {
        conn.execute("INSERT INTO cafe_modifier_groups (id, name) VALUES ('g1', 'Qo''shimcha')", [])?;
        conn.execute("INSERT INTO cafe_modifier_options (group_id, product_id) VALUES ('g1', ?1)", [&cheese])?;
        Ok(())
    })
    .unwrap();

    let oa = db.cafe_open_order_create(&a.id, "Ali").unwrap();
    db.cafe_open_order_save_lines(&oa.id, &[line(&cola, 1), line(&lavash, 1), noted(&lavash, 1, "achchiq")]).unwrap();
    db.cafe_open_order_mark_sent(&oa.id).unwrap();
    let ob = db.cafe_open_order_create(&b.id, "Vali").unwrap();
    db.cafe_open_order_save_lines(
        &ob.id,
        &[line(&cola, 2), line(&lavash, 1), line(&cheese, 1), noted(&lavash, 1, "achchiq"), line(&lavash, 2)],
    )
    .unwrap();
    db.cafe_open_order_add_sent(&ob.id, &[(cola.clone(), false, 1)]).unwrap();

    let merged = db.cafe_open_order_merge(&ob.id, &oa.id).unwrap();
    let got: Vec<(String, i64, i64, String)> = merged
        .lines
        .iter()
        .map(|l| (l.product_id.clone(), l.qty, l.kitchen_sent_qty, l.note.clone()))
        .collect();
    assert_eq!(
        got,
        vec![
            (cola.clone(), 3, 2, String::new()),            // plain cola joins plain cola, sent 1 + 1
            (lavash.clone(), 3, 1, String::new()),          // plain lavash (2) joins the plain lavash
            (lavash.clone(), 2, 1, "achchiq".to_string()),  // same note -> same key
            (lavash.clone(), 1, 0, String::new()),          // lavash with an option stays a block ...
            (cheese.clone(), 1, 0, String::new()),          // ... with its option right after it
        ]
    );
    assert_eq!(merged.id, oa.id);
    let src = order(&db, &ob.id);
    assert_eq!((src.status.as_str(), src.lines.len()), (STATUS_MERGED, 0));
    assert!(src.cancel_reason.contains("Stol 1"), "{}", src.cancel_reason);
    assert!(db.cafe_open_order_for_table(&b.id).unwrap().is_none(), "table 2 is free");
    assert_eq!(db.cafe_open_orders().unwrap().len(), 1);

    assert!(db.cafe_open_order_merge(&oa.id, &oa.id).is_err(), "not with itself");
    assert!(db.cafe_open_order_merge(&ob.id, &oa.id).is_err(), "a merged order is closed");
}

#[test]
fn marked_lines_are_never_joined_on_merge() {
    let db = Database::open_in_memory().unwrap();
    let a = table(&db, "1");
    let b = table(&db, "2");
    let beer = product(&db, "Pivo", "4780000002041", 15_000);
    let oa = db.cafe_open_order_create(&a.id, "").unwrap();
    let ob = db.cafe_open_order_create(&b.id, "").unwrap();
    let marked = |code: &str| OpenOrderLineInput { product_id: beer.clone(), qty: 1, marking_code: Some(code.into()), ..Default::default() };
    db.cafe_open_order_save_lines(&oa.id, &[marked("CODE-A")]).unwrap();
    db.cafe_open_order_save_lines(&ob.id, &[marked("CODE-B"), line(&beer, 1)]).unwrap();
    let merged = db.cafe_open_order_merge(&ob.id, &oa.id).unwrap();
    let codes: Vec<Option<String>> = merged.lines.iter().map(|l| l.marking_code.clone()).collect();
    assert_eq!(codes, vec![Some("CODE-A".into()), Some("CODE-B".into()), None], "one code = one bottle = one line");
}

#[test]
fn moving_lines_splits_quantities_and_carries_sent_amounts() {
    let db = Database::open_in_memory().unwrap();
    let a = table(&db, "1");
    let b = table(&db, "2");
    let c = table(&db, "3");
    let tea = product(&db, "Choy", "4780000002051", 5_000);
    let plov = product(&db, "Osh", "4780000002052", 35_000);
    let oa = db.cafe_open_order_create(&a.id, "Ali").unwrap();
    db.cafe_open_order_save_lines(&oa.id, &[line(&tea, 4), line(&plov, 1)]).unwrap();
    db.cafe_open_order_add_sent(&oa.id, &[(tea.clone(), false, 3)]).unwrap();
    let cur = order(&db, &oa.id);
    let (tea_line, plov_line) = (cur.lines[0].id.clone(), cur.lines[1].id.clone());

    // 2 teas to a FREE table: a new order there, the sent teas go first
    let out = db.cafe_open_order_move_lines(&oa.id, &b.id, &[LinePick { line_id: tea_line.clone(), qty: 2 }]).unwrap();
    assert!(!out.source_closed);
    assert_eq!(out.target.table_id.as_deref(), Some(b.id.as_str()));
    assert_eq!(out.target.waiter, "Ali");
    assert_eq!(out.target.lines.iter().map(|l| (l.qty, l.kitchen_sent_qty)).collect::<Vec<_>>(), vec![(2, 2)]);
    let left = order(&db, &oa.id);
    assert_eq!(left.lines.iter().map(|l| (l.qty, l.kitchen_sent_qty)).collect::<Vec<_>>(), vec![(2, 1), (1, 0)]);

    // a stale pick refuses the whole move
    assert!(db.cafe_open_order_move_lines(&oa.id, &c.id, &[LinePick { line_id: tea_line.clone(), qty: 3 }]).is_err());
    assert!(db.cafe_open_order_move_lines(&oa.id, &c.id, &[LinePick { line_id: "gone".into(), qty: 1 }]).is_err());
    assert!(db.cafe_open_order_move_lines(&oa.id, &a.id, &[LinePick { line_id: plov_line.clone(), qty: 1 }]).is_err(), "same table");
    assert!(db.cafe_open_order_for_table(&c.id).unwrap().is_none(), "nothing opened by a refused move");

    // everything else to the BUSY table 2: the teas join its tea line, the source closes and table 1 is free
    let out = db
        .cafe_open_order_move_lines(
            &oa.id,
            &b.id,
            &[LinePick { line_id: tea_line, qty: 2 }, LinePick { line_id: plov_line, qty: 1 }],
        )
        .unwrap();
    assert!(out.source_closed);
    assert_eq!(out.target.lines.iter().map(|l| (l.qty, l.kitchen_sent_qty)).collect::<Vec<_>>(), vec![(4, 3), (1, 0)]);
    assert_eq!(order(&db, &oa.id).status, STATUS_MERGED);
    assert!(db.cafe_open_order_for_table(&a.id).unwrap().is_none());
    // total sent is preserved across all moves: 3 teas were sent, 3 are marked sent
    let total_sent: i64 = db.cafe_open_orders().unwrap().iter().flat_map(|o| o.lines.iter()).map(|l| l.kitchen_sent_qty).sum();
    assert_eq!(total_sent, 3);
}
