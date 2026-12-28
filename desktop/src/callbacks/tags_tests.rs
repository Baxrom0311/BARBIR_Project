use super::tags::*;

#[test]
fn times_are_shown_in_tashkent_time_with_or_without_the_date() {
    // Tashkent is UTC+5
    assert_eq!(dm_time("2026-12-19T09:40:00+00:00", false, " "), "14:40");
    assert_eq!(dm_time("2026-12-19T09:40:00+00:00", true, " · "), "19.12 · 14:40");
    assert_eq!(dm_time("2026-12-19T20:30:00+00:00", true, " "), "20.12 01:30");
    assert_eq!(dm_time("garbage", false, " "), "garbage");
}

#[test]
fn the_sync_pill_has_one_wording() {
    assert_eq!(sync_pill(true, 0), (0, "Sinxronlangan".to_string()));
    assert_eq!(sync_pill(true, 3), (1, "3 kutmoqda".to_string()));
    assert_eq!(sync_pill(false, 0), (2, "Oflayn".to_string()));
    assert_eq!(sync_pill(false, 12), (2, "Oflayn · 12 kutmoqda".to_string()));
}

#[test]
fn tag_copies_step_jump_and_stay_between_1_and_99() {
    assert_eq!(next_copies(1, 1), 2);
    assert_eq!(next_copies(1, -1), 1);
    assert_eq!(next_copies(99, 1), 99);
    // the chips x1 x6 x12 x24 send 1000 + n
    assert_eq!(next_copies(5, 1006), 6);
    assert_eq!(next_copies(5, 1024), 24);
    assert_eq!(next_copies(5, 1000), 1);
    assert_eq!(next_copies(5, 1500), 99);
}

#[test]
fn a_typed_tag_count_is_digits_only_and_bounded() {
    assert_eq!(parse_copies("12"), Some(12));
    assert_eq!(parse_copies(" 7 "), Some(7));
    assert_eq!(parse_copies("0"), Some(1));
    assert_eq!(parse_copies("150"), Some(99));
    assert_eq!(parse_copies(""), None);
    assert_eq!(parse_copies("abc"), None);
}

#[test]
fn day_bounds_span_whole_days_and_start_at_local_midnight() {
    let (since, until, first) = day_bounds_utc(0, 1);
    let (s, u) = (chrono::DateTime::parse_from_rfc3339(&since).unwrap(), chrono::DateTime::parse_from_rfc3339(&until).unwrap());
    assert_eq!((u - s).num_hours(), 24);
    let (_, _, week_first) = day_bounds_utc(6, 7);
    assert_eq!((first - week_first).num_days(), 6);
    let local = s.with_timezone(&crate::db::tashkent_offset());
    assert_eq!(local.format("%H:%M").to_string(), "00:00");
}

#[test]
fn a_block_price_exists_only_for_multi_piece_products() {
    let mut p = crate::db::products::Product {
        id: "p".into(),
        name: "Cola".into(),
        barcode: "1".into(),
        pack_barcode: None,
        category: "T".into(),
        pack_qty: 6,
        stock_qty: 0,
        min_stock_qty: 0,
        cost_price: 0,
        sale_price: 12_000,
        pack_sale_price: None,
        is_marked: false,
        is_active: true,
        created_at: String::new(),
        updated_at: String::new(),
        sku: String::new(),
        is_weighed: false,
        unit: "dona".into(),
        min_qty: 0,
        max_qty: 0,
    };
    assert_eq!(block_price(&p), Some((6, 72_000)));
    p.pack_sale_price = Some(70_000);
    assert_eq!(block_price(&p), Some((6, 70_000)));
    p.pack_qty = 1;
    assert_eq!(block_price(&p), None);
}

#[test]
fn the_label_printer_falls_back_to_the_receipt_printer_then_the_default() {
    assert_eq!(pick_label_printer(Some("TSC TE210".into()), Some("XP-80C".into())), "TSC TE210");
    assert_eq!(pick_label_printer(None, Some("XP-80C".into())), "XP-80C");
    assert_eq!(pick_label_printer(Some("  ".into()), Some(" XP-Q371U ".into())), "XP-Q371U");
    assert_eq!(pick_label_printer(None, None), "XP-80C");
}

#[test]
fn a_tag_is_stale_when_never_printed_or_a_price_changed() {
    assert!(tag_is_stale(None, 1_000, 0));
    assert!(!tag_is_stale(Some((1_000, 0)), 1_000, 0));
    assert!(tag_is_stale(Some((1_000, 0)), 1_100, 0));
    // the block price counts too
    assert!(tag_is_stale(Some((1_000, 6_000)), 1_000, 5_500));
    assert!(!tag_is_stale(Some((1_000, 6_000)), 1_000, 6_000));
    // old rows (block price unknown = -1) are compared by the piece price only
    assert!(!tag_is_stale(Some((1_000, -1)), 1_000, 6_000));
    assert!(tag_is_stale(Some((1_000, -1)), 900, 6_000));
}

#[test]
fn printed_tag_prices_are_remembered_with_the_block_price() {
    let db = crate::db::Database::open_in_memory().expect("db");
    assert!(db.tag_print_prices().expect("prices").is_empty());
    db.record_tag_print("p1", 1_000, 6_000).expect("record");
    db.record_tag_print("p1", 1_200, 7_000).expect("record again");
    let prices = db.tag_print_prices().expect("prices");
    assert_eq!(prices.get("p1"), Some(&(1_200, 7_000)));
}
