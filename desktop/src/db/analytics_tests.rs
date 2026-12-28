//! O8 Analitika: every number on the board checked against plain SQL over the same rows.
use super::products::UpsertProductInput;
use super::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod, PaymentSplit};
use super::*;

fn product(db: &Database, name: &str, barcode: &str, cost: i64, price: i64) -> String {
    db.upsert_product(UpsertProductInput {
        id: None,
        name: name.into(),
        barcode: barcode.into(),
        pack_barcode: None,
        category: "T".into(),
        pack_qty: 6,
        stock_qty: 1_000,
        min_stock_qty: 1,
        cost_price: cost,
        sale_price: price,
        pack_sale_price: None,
        is_marked: false,
    })
    .expect("product")
    .id
}

fn sell(db: &Database, lines: &[(&str, i64)], split: Option<PaymentSplit>, method: PaymentMethod, discount: i64, who: &str) -> String {
    let shift = db.ensure_open_shift("Kassir", 0).expect("shift");
    db.complete_sale(CheckoutInput { price_list_id: String::new(), cafe: None,
        split,
        shift_id: shift.id,
        cashier_name: "Kassir".into(),
        payment_method: method,
        customer_name: who.into(),
        customer_phone: String::new(),
        discount_uzs: discount,
        paid_uzs: 0,
        items: lines
            .iter()
            .map(|(p, q)| CheckoutItemInput { product_id: (*p).into(), sold_as_pack: false, input_qty: *q, marking_code: None, variant_id: None })
            .collect(),
    })
    .expect("sale")
    .id
}

fn sql_i64(db: &Database, q: &str) -> i64 {
    db.with_conn(|c| Ok(c.query_row(q, [], |r| r.get::<_, i64>(0))?)).expect("sql")
}

struct Shop {
    db: Database,
    cola: String,
    non: String,
    sut: String,
}

fn shop() -> Shop {
    let db = Database::open_in_memory().expect("db");
    let cola = product(&db, "Cola", "4780000000011", 8_000, 12_000);
    let non = product(&db, "Non", "4780000000022", 2_500, 4_000);
    let sut = product(&db, "Sut", "4780000000033", 7_000, 9_000);
    // cash, card, split with debt, a discounted sale, and a refund of one of them
    sell(&db, &[(&cola, 10)], None, PaymentMethod::Cash, 0, "");
    sell(&db, &[(&non, 20), (&sut, 3)], None, PaymentMethod::Card, 0, "");
    sell(&db, &[(&cola, 5), (&non, 5)], Some(PaymentSplit { cash_tendered: 30_000, card: 20_000, debt: 30_000 }), PaymentMethod::Cash, 0, "Ali");
    sell(&db, &[(&sut, 10)], None, PaymentMethod::Cash, 5_000, "");
    let refunded = sell(&db, &[(&non, 4)], None, PaymentMethod::Cash, 0, "");
    db.refund_sale(&refunded, "Kassir").expect("refund");
    Shop { db, cola, non, sut }
}

#[test]
fn period_totals_and_payment_split_match_sql_truth() {
    let s = shop();
    for mode in [0, 1, 2, 3] {
        let r = s.db.get_period_analytics(mode).expect("report");
        assert_eq!(r.revenue_uzs, sql_i64(&s.db, "SELECT SUM(total_uzs) FROM sales"), "tushum, mode {mode}");
        assert_eq!(r.profit_uzs, sql_i64(&s.db, "SELECT SUM(net_profit_uzs) FROM sales"), "foyda, mode {mode}");
        assert_eq!(r.sales_count, sql_i64(&s.db, "SELECT COUNT(*) FROM sales WHERE is_refund = 0"), "chek, mode {mode}");
        assert_eq!(r.cash_uzs, sql_i64(&s.db, "SELECT SUM(cash_uzs) FROM sales"));
        assert_eq!(r.card_uzs, sql_i64(&s.db, "SELECT SUM(card_uzs) FROM sales"));
        assert_eq!(r.debt_uzs, sql_i64(&s.db, "SELECT SUM(debt_uzs) FROM sales"));
        // naqd + karta + nasiya is the whole revenue, refunds included (they carry negative parts)
        assert_eq!(r.cash_uzs + r.card_uzs + r.debt_uzs, r.revenue_uzs, "split must add up, mode {mode}");
    }
    // hand-computed: 120 000 + (80 000 + 27 000) + 80 000 + (90 000 - 5 000) + (16 000 - 16 000)
    let r = s.db.get_period_analytics(3).expect("report");
    assert_eq!(r.revenue_uzs, 120_000 + 107_000 + 80_000 + 85_000);
    assert_eq!(r.debt_uzs, 30_000);
    assert_eq!(r.card_uzs, 107_000 + 20_000);
    assert_eq!(r.sales_count, 5);
    // profit: cost snapshots, discount reduces profit, the refund cancels its sale exactly
    let cost = 10 * 8_000 + 20 * 2_500 + 3 * 7_000 + 5 * 8_000 + 5 * 2_500 + 10 * 7_000;
    assert_eq!(r.profit_uzs, r.revenue_uzs - cost);
    assert_eq!(r.all_time_revenue, r.revenue_uzs);
    assert_eq!(r.all_time_profit, r.profit_uzs);
}

#[test]
fn top5_is_ranked_by_net_revenue_and_matches_sql() {
    let s = shop();
    let r = s.db.get_period_analytics(2).expect("report");
    let names: Vec<&str> = r.top_products.iter().map(|t| t.product_name.as_str()).collect();
    // Cola 15 x 12 000 = 180 000, Sut 13 x 9 000 = 117 000, Non 29 sold - 4 refunded = 25 x 4 000 = 100 000
    assert_eq!(names, ["Cola", "Sut", "Non"]);
    assert_eq!(r.top_products[0].total_qty_dona, 15);
    assert_eq!(r.top_products[0].total_revenue, 180_000);
    assert_eq!(r.top_products[2].total_qty_dona, 25);
    assert_eq!(r.top_products[2].total_revenue, 100_000);
    for t in &r.top_products {
        let q = format!("SELECT SUM(line_total) FROM sale_items WHERE product_name = '{}'", t.product_name);
        assert_eq!(t.total_revenue, sql_i64(&s.db, &q), "{}", t.product_name);
        let q = format!("SELECT SUM(line_profit) FROM sale_items WHERE product_name = '{}'", t.product_name);
        assert_eq!(t.total_profit, sql_i64(&s.db, &q), "{}", t.product_name);
    }
    // never more than five, and a product that was only refunded does not appear
    let extra: Vec<String> = (0..6).map(|i| product(&s.db, &format!("Extra {i}"), &format!("47800000100{i}"), 100, 200 + i)).collect();
    for e in &extra {
        sell(&s.db, &[(e, 1)], None, PaymentMethod::Cash, 0, "");
    }
    assert_eq!(s.db.get_period_analytics(3).expect("report").top_products.len(), 5);
    let _ = (&s.cola, &s.non, &s.sut);
}

#[test]
fn month_chart_has_four_weeks_that_add_up_to_the_month() {
    let s = shop();
    let r = s.db.get_period_analytics(2).expect("report");
    assert_eq!(r.bars.len(), 4);
    assert_eq!(r.bars.iter().map(|b| b.revenue_uzs).sum::<i64>(), r.revenue_uzs);
    assert_eq!(r.bars.iter().map(|b| b.profit_uzs).sum::<i64>(), r.profit_uzs);
    assert_eq!(r.bars.iter().map(|b| b.day_label.as_str()).collect::<Vec<_>>(), ["1-hafta", "2-hafta", "3-hafta", "4-hafta"]);
    // the 7-day chart also adds up to the week
    let w = s.db.get_period_analytics(1).expect("report");
    assert_eq!(w.bars.len(), 7);
    assert_eq!(w.bars.iter().map(|b| b.revenue_uzs).sum::<i64>(), w.revenue_uzs);
}

#[test]
fn bar_heights_are_proportional_to_revenue() {
    use crate::view::suppliers::bar_fractions;
    let f = bar_fractions(&[8_420_000, 10_360_000, 7_480_000, 12_160_000]);
    assert_eq!(f[3], 1.0, "the tallest bar fills the chart");
    for (got, rev) in f.iter().zip([8_420_000.0f32, 10_360_000.0, 7_480_000.0, 12_160_000.0]) {
        assert!((got - rev / 12_160_000.0).abs() < 1e-6);
    }
    assert_eq!(bar_fractions(&[0, 0]), vec![0.0, 0.0]);
    assert_eq!(bar_fractions(&[-5, 10]), vec![0.0, 1.0], "a net-negative day is a flat bar, not a negative one");
    assert_eq!(bar_fractions(&[]), Vec::<f32>::new());
}

#[test]
fn today_card_counts_only_today() {
    let s = shop();
    // push every sale to yesterday: Bugun must go empty while Hammasi keeps everything
    s.db.with_conn(|c| Ok(c.execute("UPDATE sales SET created_at = '2020-03-01T08:00:00+00:00'", [])?)).expect("move");
    let today = s.db.get_period_analytics(0).expect("report");
    assert_eq!((today.revenue_uzs, today.sales_count, today.cash_uzs), (0, 0, 0));
    assert!(today.top_products.is_empty());
    let all = s.db.get_period_analytics(3).expect("report");
    assert_eq!(all.sales_count, 5);
    assert_eq!(all.top_products.len(), 3);
}

#[test]
fn product_insights_are_cached_until_a_sale_changes_the_history() {
    let db = Database::open_in_memory().expect("db");
    let pid = product(&db, "Kesh sinovi", "4780000000777", 1_000, 1_500);
    let first = db.product_insights();
    assert!(first.last_sale_days.get(&pid).is_none(), "never sold yet");
    let again = db.product_insights();
    assert!(std::sync::Arc::ptr_eq(&first, &again), "unchanged history: the cached value is served");
    sell(&db, &[(pid.as_str(), 2)], None, PaymentMethod::Cash, 0, "");
    let after = db.product_insights();
    assert!(!std::sync::Arc::ptr_eq(&first, &after), "a sale invalidates the cache at once");
    assert_eq!(after.last_sale_days.get(&pid).copied(), Some(0));
    assert_eq!(after.sold_30d.get(&pid).copied(), Some(2));
    // The covering index exists for the per-product lookups.
    let has_index: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_sale_items_product_sale'",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("index lookup");
    assert_eq!(has_index, 1);
}
