//! Database unit tests (moved out of db/mod.rs).
use super::security::PIN_GUARD;
use super::*;
use crate::db::intake::IntakeInput;
use crate::db::products::UpsertProductInput;
use crate::db::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod};

#[test]
fn test_format_uzs_and_stock_packs() {
    assert_eq!(format_uzs(0), "0");
    assert_eq!(format_uzs(82_000), "82 000");
    assert_eq!(format_uzs(1_250_500), "1 250 500");
    assert_eq!(format_uzs(-15_000), "-15 000");

    assert_eq!(format_stock_packs(38, 6), "6 blok + 2 dona");
    assert_eq!(format_stock_packs(240, 24), "10 blok");
    assert_eq!(format_stock_packs(5, 12), "5 dona");
    assert_eq!(format_stock_packs(0, 6), "0 dona");
}

#[test]
fn negative_stock_is_shown_plainly_without_blok_math() {
    assert_eq!(format_stock_packs(-3, 6), "-3 dona");
    assert_eq!(format_stock_packs(-3, 1), "-3 dona");
    assert_eq!(format_stock_packs(-25, 24), "-25 dona");
    assert_eq!(format_stock_packs(i64::MIN, 6), format!("{} dona", i64::MIN));
    assert_eq!(negative_stock_text(-3).as_deref(), Some("Minus: -3 dona"));
    assert_eq!(negative_stock_text(0), None);
    assert_eq!(negative_stock_text(7), None);
}

#[test]
fn test_full_offline_pos_workflow() {
    let db = Database::open_in_memory().expect("in-memory db");
    let p = db
        .upsert_product(UpsertProductInput {
            id: None,
            name: "Fanta Apelsin 1.5L".into(),
            barcode: "4780012345678".into(),
            pack_barcode: Some("4780012345679".into()),
            category: "Ichimliklar".into(),
            pack_qty: 6,
            stock_qty: 20,
            min_stock_qty: 12,
            cost_price: 9_000,
            sale_price: 11_000,
            pack_sale_price: Some(63_000),
            is_marked: true,
        })
        .expect("upsert product");

    // Intake: 2 packs + 3 units = 15 units, entered as 1 blok cost = 54_000 -> unit_cost = 9_000
    let intake = db
        .record_intake(IntakeInput {
            supplier_id: None,
            supplier_name: "Test Distribyutor".into(),
            product_id: p.id.clone(),
            packs_qty: 2,
            units_qty: 3,
            entered_as_pack_cost: true,
            entered_price: 54_000,
            paid_uzs: 100_000,
            notes: "Yangi partiya".into(),
            created_by: "Azizbek".into(),
        })
        .expect("record intake");
    assert_eq!(intake.total_base_qty, 15);
    assert_eq!(intake.unit_cost, 9_000);
    assert_eq!(intake.total_cost, 135_000);
    assert_eq!(intake.debt_uzs, 35_000);

    // Open shift and complete a sale of 1 pack (6 units) with DataMatrix marking
    let shift = db.ensure_open_shift("Madina", 100_000).expect("open shift");
    let sale = db
        .complete_sale(CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
            shift_id: shift.id.clone(),
            cashier_name: "Madina".into(),
            payment_method: PaymentMethod::Cash,
            customer_name: String::new(),
            customer_phone: String::new(),
            discount_uzs: 0,
            paid_uzs: 100_000,
            items: vec![CheckoutItemInput {
                product_id: p.id.clone(),
                sold_as_pack: true,
                input_qty: 1,
                marking_code: Some("010478001234567821ABC123".into()), variant_id: None,
            }],
        })
        .expect("complete sale");

    assert_eq!(sale.total_uzs, 63_000);
    assert_eq!(sale.change_uzs, 37_000);
    assert_eq!(sale.total_cost_uzs, 54_000);
    assert_eq!(sale.net_profit_uzs, 9_000);

    // Duplicate DataMatrix code must be rejected offline!
    let dup_err = db.complete_sale(CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
        shift_id: shift.id.clone(),
        cashier_name: "Madina".into(),
        payment_method: PaymentMethod::Cash,
        customer_name: String::new(),
        customer_phone: String::new(),
        discount_uzs: 0,
        paid_uzs: 63_000,
        items: vec![CheckoutItemInput {
            product_id: p.id.clone(),
            sold_as_pack: true,
            input_qty: 1,
            marking_code: Some("010478001234567821ABC123".into()), variant_id: None,
        }],
    });
    assert!(matches!(dup_err, Err(DbError::DuplicateMarking(_))));

    // Stock should be 20 + 15 - 6 = 29
    let updated = db.get_product_by_id(&p.id).expect("get product");
    assert_eq!(updated.stock_qty, 29);

    // Outbox should have pending events (product_upsert, stock_intake, sale)
    let pending = db.pending_outbox_count().expect("outbox count");
    assert!(pending >= 3);

    // Supplier debt must have been auto-linked & updated in suppliers + analytics!
    let sups = db.list_suppliers().expect("list suppliers");
    assert!(sups.iter().any(|s| s.name == "Test Distribyutor" && s.debt_uzs == 35_000));
    let analytics = db.get_analytics_summary().expect("analytics");
    assert_eq!(analytics.total_supplier_debt, 35_000);

    // Duplicate DataMatrix code within the SAME cart must return DbError::DuplicateMarking!
    let same_cart_dup = db.complete_sale(CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
        shift_id: shift.id.clone(),
        cashier_name: "Madina".into(),
        payment_method: PaymentMethod::Cash,
        customer_name: String::new(),
        customer_phone: String::new(),
        discount_uzs: 0,
        paid_uzs: 126_000,
        items: vec![
            CheckoutItemInput {
                product_id: p.id.clone(),
                sold_as_pack: true,
                input_qty: 1,
                marking_code: Some("010478001234567821DUP999".into()), variant_id: None,
            },
            CheckoutItemInput {
                product_id: p.id.clone(),
                sold_as_pack: true,
                input_qty: 1,
                marking_code: Some("010478001234567821DUP999".into()), variant_id: None,
            },
        ],
    });
    assert!(matches!(same_cart_dup, Err(DbError::DuplicateMarking(_))));

    // Close shift #1 and open shift #2, then refund sale from shift #1:
    // Refund must insert sale_items AND attach to currently OPEN shift #2!
    let _closed = db.close_shift(&shift.id, 163_000).expect("close shift");
    let shift2 = db.ensure_open_shift("Madina", 163_000).expect("open shift 2");
    let refund = db.refund_sale(&sale.id, "Madina").expect("refund sale");
    assert_eq!(refund.shift_id, shift2.id);
    let reloaded = db
        .get_sale_with_items(&refund.id)
        .expect("get refund with items")
        .expect("refund exists");
    assert_eq!(reloaded.items.len(), 1);
    assert_eq!(reloaded.items[0].base_qty, 6);

    // search_products must respect filters even with LIKE substring queries
    let filtered = db
        .search_products("123456", products::ProductFilter::OutOfStock, None, 10)
        .expect("search filtered");
    assert!(filtered.is_empty());

    // Integrity check, default production URL & offline crash log queue must work end-to-end
    assert_eq!(
        db.get_setting("sync_url").expect("sync_url setting").as_deref(),
        Some("https://pos.baribiz.uz")
    );
    assert!(db.check_integrity().expect("integrity check"));
    let crash = CrashLogRecord {
        id: new_id(),
        device_id: "pos-1".into(),
        store_name: "Bari Biz!".into(),
        app_version: "1.0.0".into(),
        os_info: "windows-x86_64".into(),
        level: "crash".into(),
        title: "Test Panic".into(),
        message: "Simulated offline crash".into(),
        stack_trace: "at test:1".into(),
        context: "unit-test".into(),
        occurred_at: now_iso(),
    };
    db.record_crash_log(&crash).expect("record crash");
    assert_eq!(db.pending_crash_log_count().expect("crash count"), 1);
    let pending_crashes = db.fetch_pending_crash_logs(10).expect("fetch crashes");
    assert_eq!(pending_crashes.len(), 1);
    db.mark_crash_logs_synced(&[crash.id]).expect("mark synced");
    assert_eq!(db.pending_crash_log_count().expect("crash count after"), 0);
}

#[test]
fn test_bidirectional_remote_catalog_merge() {
    let db = Database::open_in_memory().expect("in-memory db");
    let local = db
        .upsert_product(UpsertProductInput {
            id: None,
            name: "Fanta Apelsin 1.5L".into(),
            barcode: "4780012345678".into(),
            pack_barcode: Some("4780012345679".into()),
            category: "Ichimliklar".into(),
            pack_qty: 6,
            stock_qty: 30,
            min_stock_qty: 12,
            cost_price: 9_000,
            sale_price: 11_000,
            pack_sale_price: Some(63_000),
            is_marked: true,
        })
        .expect("local upsert");

    let outbox_before = db.pending_outbox_count().expect("outbox before");

    // Simulate Mobile Kirim (+12 units) on the SAME barcode with a different UUID,
    // PLUS a brand-new product added on Mobile ("Chortoq 0.5L").
    let remote = vec![
        products::Product {
            id: "demo-fanta-15".into(),
            name: "Fanta Apelsin 1.5L".into(),
            barcode: "4780012345678".into(),
            pack_barcode: Some("4780012345679".into()),
            category: "Ichimliklar".into(),
            pack_qty: 6,
            stock_qty: 42,
            min_stock_qty: 12,
            cost_price: 9_200,
            sale_price: 11_500,
            pack_sale_price: Some(65_000),
            is_marked: true,
            is_active: true,
            created_at: local.created_at.clone(),
            updated_at: "2099-01-01T00:00:00Z".into(),
            sku: String::new(),
            is_weighed: false,
            unit: String::new(),
            min_qty: 0,
            max_qty: 0,
        },
        products::Product {
            id: "mob-chortoq-1".into(),
            name: "Chortoq 0.5L".into(),
            barcode: "4780099999999".into(),
            pack_barcode: None,
            category: "Suv".into(),
            pack_qty: 12,
            stock_qty: 24,
            min_stock_qty: 6,
            cost_price: 3_500,
            sale_price: 5_000,
            pack_sale_price: Some(60_000),
            is_marked: false,
            is_active: true,
            created_at: "2099-01-01T00:00:00Z".into(),
            updated_at: "2099-01-01T00:00:00Z".into(),
            sku: String::new(),
            is_weighed: false,
            unit: String::new(),
            min_qty: 0,
            max_qty: 0,
        },
    ];

    let changed = db.merge_remote_products(&remote).expect("merge remote");
    assert_eq!(changed, 2);

    // Must NOT re-enqueue into sync_outbox (zero infinite sync loop!)
    assert_eq!(db.pending_outbox_count().expect("outbox after"), outbox_before);

    // Existing product merged cleanly by barcode without UNIQUE crash
    let fanta = db.find_by_barcode("4780012345678").expect("find fanta").expect("exists").product;
    assert_eq!(fanta.stock_qty, 42);
    assert_eq!(fanta.sale_price, 11_500);

    // New mobile product is immediately scannable on POS!
    let chortoq = db.find_by_barcode("4780099999999").expect("find chortoq").expect("exists").product;
    assert_eq!(chortoq.name, "Chortoq 0.5L");
    assert_eq!(chortoq.stock_qty, 24);
}

#[test]
fn test_reset_all_business_data_to_zero() {
    let db = Database::open_in_memory().expect("open mem db");
    db.seed_demo_data_if_empty().expect("seed");
    db.set_setting("store_name", "Mening Do'konim").expect("store");
    assert!(!db.search_products("", products::ProductFilter::All, None, 100).unwrap().is_empty());

    db.reset_all_business_data(None).expect("reset to zero");
    assert!(db.search_products("", products::ProductFilter::All, None, 100).unwrap().is_empty());
    assert!(db.list_suppliers().unwrap().is_empty());
    assert_eq!(db.pending_outbox_count().unwrap(), 0);
    // Settings must be preserved!
    assert_eq!(db.get_setting("store_name").unwrap().as_deref(), Some("Mening Do'konim"));
    // No shift opens by itself any more: every cashier opens their own after signing in with their PIN.
    assert!(db.list_open_shifts().unwrap().is_empty());
}

#[test]
fn test_supplier_ledger_debt_advance_and_deadline() {
    let db = Database::open_in_memory().expect("open mem db");
    let sup = db
        .create_supplier_with_deadline(
            "Pepsi Distribyutor",
            "+998 90 555 44 33",
            "",
            0,
            "15.12.2026",
        )
        .expect("create supplier");
    assert_eq!(sup.deadline_at, "2026-12-15");

    // 1. Add 1,000,000 debt
    let tx1 = db
        .record_supplier_transaction(&sup.id, "debt", 1_000_000, None, "Partiya #1", "Isobek")
        .expect("debt tx");
    assert_eq!(tx1.balance_after_uzs, 1_000_000);

    // 2. Pay 400,000 -> remaining debt 600,000
    let tx2 = db
        .record_supplier_transaction(&sup.id, "payment", 400_000, None, "Naqd", "Isobek")
        .expect("payment tx");
    assert_eq!(tx2.balance_after_uzs, 600_000);

    // 3. Pay 800,000 -> excess 200,000 becomes advance (-200,000) & clears old deadline
    let tx3 = db
        .record_supplier_transaction(&sup.id, "payment", 800_000, None, "Karta", "Isobek")
        .expect("overpay tx");
    assert_eq!(tx3.balance_after_uzs, -200_000);

    let sups = db.list_suppliers().expect("list suppliers");
    assert_eq!(sups.len(), 1);
    assert_eq!(sups[0].debt_uzs, -200_000);
    assert_eq!(sups[0].last_tx_amount, Some(800_000));
    assert_eq!(sups[0].last_tx_balance_after, Some(-200_000));
    assert_eq!(sups[0].deadline_at, "");

    // 4. Explicit deadline update
    db.update_supplier_deadline(&sup.id, "20.12.2026").expect("set deadline");
    let sups2 = db.list_suppliers().expect("list suppliers after deadline");
    assert_eq!(sups2[0].deadline_at, "2026-12-20");
    assert_eq!(db.list_supplier_transactions(Some(&sup.id), 10).unwrap().len(), 3);
}

#[test]
fn test_delete_product_soft_deletes_and_frees_barcode() {
    let db = Database::open_in_memory().expect("open mem db");
    db.seed_demo_data_if_empty().expect("seed");
    let shift = db.ensure_open_shift("Kassir", 0).expect("open shift");

    let fanta = db
        .find_by_barcode("4780012345678")
        .expect("find")
        .expect("exists")
        .product;

    // Sell 1 unit so sale_items references this product (foreign key check!)
    db.complete_sale(sales::CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
        shift_id: shift.id,
        cashier_name: "Kassir".into(),
        payment_method: sales::PaymentMethod::Cash,
        customer_name: "".into(),
        customer_phone: "".into(),
        discount_uzs: 0,
        paid_uzs: 15_000,
        items: vec![sales::CheckoutItemInput {
            product_id: fanta.id.clone(),
            sold_as_pack: false,
            input_qty: 1,
            marking_code: None, variant_id: None,
        }],
    })
    .expect("sale succeeds");

    // Delete product — must succeed cleanly with zero FK error!
    let deleted_name = db.delete_product(&fanta.id).expect("soft delete succeeds");
    assert_eq!(deleted_name, "Fanta Apelsin 1.5L");
    assert!(db.find_by_barcode("4780012345678").expect("lookup").is_none());
    assert!(db.find_by_barcode("4780012345679").expect("pack lookup").is_none());

    // Re-adding the exact same barcode & pack_barcode must succeed!
    let recreated = db
        .upsert_product(products::UpsertProductInput {
            id: None,
            name: "Fanta Yangi 1.5L".into(),
            barcode: "4780012345678".into(),
            pack_barcode: Some("4780012345679".into()),
            category: "Ichimliklar".into(),
            pack_qty: 6,
            stock_qty: 12,
            min_stock_qty: 6,
            cost_price: 9_500,
            sale_price: 12_000,
            pack_sale_price: Some(70_000),
            is_marked: false,
        })
        .expect("recreate with freed barcode");
    assert_eq!(recreated.name, "Fanta Yangi 1.5L");

    // Remote soft-delete from Mobile (is_active: false) must also hide it & free barcode
    let mut remote_del = recreated.clone();
    remote_del.is_active = false;
    remote_del.updated_at = "2099-01-01T00:00:00Z".into();
    let changed = db.merge_remote_products(&[remote_del]).expect("remote delete");
    assert_eq!(changed, 1);
    assert!(db.find_by_barcode("4780012345678").expect("lookup after remote del").is_none());
}

#[test]
fn test_nasiya_customer_debt_repayment_and_z_report_history() {
    let db = Database::open_in_memory().expect("in-memory db");
    let p = db
        .upsert_product(products::UpsertProductInput {
            id: None,
            name: "Pepsi 1.5L".into(),
            barcode: "4780055500011".into(),
            pack_barcode: None,
            category: "Ichimliklar".into(),
            pack_qty: 6,
            stock_qty: 20,
            min_stock_qty: 6,
            cost_price: 8_000,
            sale_price: 12_000,
            pack_sale_price: None,
            is_marked: false,
        })
        .expect("create product");

    let shift = db.ensure_open_shift("Isobek", 0).expect("open shift");

    // Nasiya sale without customer name must be rejected
    let missing_name = db.complete_sale(sales::CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
        shift_id: shift.id.clone(),
        cashier_name: "Isobek".into(),
        payment_method: sales::PaymentMethod::Debt,
        customer_name: "".into(),
        customer_phone: "+998 90 111 22 33".into(),
        discount_uzs: 0,
        paid_uzs: 0,
        items: vec![sales::CheckoutItemInput {
            product_id: p.id.clone(),
            sold_as_pack: false,
            input_qty: 2,
            marking_code: None, variant_id: None,
        }],
    });
    assert!(missing_name.is_err());

    // Valid Nasiya sale with Full Name + Phone creates customer & adds debt
    let sale = db
        .complete_sale(sales::CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
            shift_id: shift.id.clone(),
            cashier_name: "Isobek".into(),
            payment_method: sales::PaymentMethod::Debt,
            customer_name: "Alisher Karimov".into(),
            customer_phone: "+998 90 111 22 33".into(),
            discount_uzs: 0,
            paid_uzs: 0,
            items: vec![sales::CheckoutItemInput {
                product_id: p.id.clone(),
                sold_as_pack: false,
                input_qty: 3,
                marking_code: None, variant_id: None,
            }],
        })
        .expect("nasiya sale succeeds");
    assert_eq!(sale.total_uzs, 36_000);
    assert!(sale.customer_name.contains("Alisher Karimov"));
    assert!(sale.customer_name.contains("+998 90 111 22 33"));

    let customers = db.list_customers("", true).expect("list debtors");
    assert_eq!(customers.len(), 1);
    assert_eq!(customers[0].debt_uzs, 36_000);
    assert_eq!(customers[0].phone, "+998 90 111 22 33");

    // Partial cash repayment reduces customer debt AND adds cash to open shift drawer
    let pay = db
        .record_customer_debt_tx(&customers[0].id, "payment", 16_000, "cash", "Qisman to'lov", "Isobek")
        .expect("partial payment");
    assert_eq!(pay.balance_after_uzs, 20_000);

    let summary = db.customer_debt_summary().expect("debt summary");
    assert_eq!(summary.total_debt_uzs, 20_000);
    assert_eq!(summary.active_debtors_count, 1);
    assert_eq!(summary.repaid_today_uzs, 16_000);

    // Close shift -> appears in list_closed_shifts & expected_cash reflects the 16_000 cash repayment!
    let closed = db.close_shift(&shift.id, 16_000).expect("close z shift");
    assert_eq!(closed.expected_cash, 16_000);
    assert_eq!(closed.cash_diff, Some(0));
    let history = db.list_closed_shifts(10).expect("list closed shifts");
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, closed.id);

    // Offline Period Analytics (Bugun / Haftalik / Oylik / Barchasi + Monthly Archive)
    for mode in 0..=3 {
        let rep = db.get_period_analytics(mode).expect("period analytics");
        assert_eq!(rep.revenue_uzs, 36_000);
        assert_eq!(rep.profit_uzs, 12_000);
        assert_eq!(rep.sales_count, 1);
        assert_eq!(rep.debt_uzs, 36_000);
        assert_eq!(rep.all_time_revenue, 36_000);
        assert_eq!(rep.all_time_profit, 12_000);
        assert_eq!(rep.all_time_sales_count, 1);
        assert_eq!(rep.monthly_history.len(), 1);
        assert_eq!(rep.monthly_history[0].revenue_uzs, 36_000);
        assert!(!rep.bars.is_empty());
        assert_eq!(rep.top_products.len(), 1);
    }
}

#[test]
fn test_database_hardening_duplicates_fts_and_maintenance() {
    let db = Database::open_in_memory().expect("in-memory db");

    let p1 = db
        .upsert_product(products::UpsertProductInput {
            id: None,
            name: "Chortoq 0.5L".into(),
            barcode: "4780099900001".into(),
            pack_barcode: Some("4780099900002".into()),
            category: "Suv".into(),
            pack_qty: 12,
            stock_qty: 24,
            min_stock_qty: 6,
            cost_price: 3_000,
            sale_price: 4_500,
            pack_sale_price: None,
            is_marked: false,
        })
        .expect("first product");

    // Duplicate barcode must return clean Uzbek validation error
    let dup_bc = db.upsert_product(products::UpsertProductInput {
        id: None,
        name: "Boshqa tovar".into(),
        barcode: "4780099900001".into(),
        pack_barcode: None,
        category: "Suv".into(),
        pack_qty: 1,
        stock_qty: 5,
        min_stock_qty: 1,
        cost_price: 1_000,
        sale_price: 2_000,
        pack_sale_price: None,
        is_marked: false,
    });
    assert!(matches!(dup_bc, Err(DbError::Validation(msg)) if msg.contains("allaqachon mavjud")));

    // Duplicate supplier & duplicate customer must be rejected cleanly
    db.create_supplier_with_deadline("Nestle Uz", "+998 90 123 45 67", "", 0, "")
        .expect("supplier 1");
    let dup_sup = db.create_supplier_with_deadline("nestle uz", "", "", 0, "");
    assert!(matches!(dup_sup, Err(DbError::Validation(_))));

    db.create_customer("Sardor Alimov", "+998 91 222 33 44", 0, "", "Admin")
        .expect("customer 1");
    let dup_cust = db.create_customer("sardor alimov", "", 0, "", "Admin");
    assert!(matches!(dup_cust, Err(DbError::Validation(_))));

    // Soft-deleted product cannot be sold in checkout
    db.delete_product(&p1.id).expect("delete p1");
    let shift = db.ensure_open_shift("Admin", 0).expect("open shift");
    let sell_deleted = db.complete_sale(sales::CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
        shift_id: shift.id.clone(),
        cashier_name: "Admin".into(),
        payment_method: sales::PaymentMethod::Cash,
        customer_name: "".into(),
        customer_phone: "".into(),
        discount_uzs: 0,
        paid_uzs: 10_000,
        items: vec![sales::CheckoutItemInput {
            product_id: p1.id,
            sold_as_pack: false,
            input_qty: 1,
            marking_code: None, variant_id: None,
        }],
    });
    assert!(matches!(sell_deleted, Err(DbError::NotFound(_))));

    // Self-healing FTS5 check, maintenance optimize, and queue prune must succeed cleanly
    assert!(db.ensure_fts5_healthy().is_ok());
    assert!(db.maintenance_optimize().is_ok());
    assert!(db.prune_synced_queues().is_ok());

    // Strict Ombor stock enforcement: 15 dona in stock -> selling 60 or 16 MUST fail!
    let limited = db
        .upsert_product(products::UpsertProductInput {
            id: None,
            name: "Coca-Cola 1L".into(),
            barcode: "4780088800015".into(),
            pack_barcode: None,
            category: "Ichimliklar".into(),
            pack_qty: 6,
            stock_qty: 15,
            min_stock_qty: 6,
            cost_price: 8_000,
            sale_price: 11_000,
            pack_sale_price: None,
            is_marked: false,
        })
        .expect("create 15-stock product");

    // Attempting 10 bloks (60 dona) when only 15 exist must be rejected cleanly
    let over_pack = db.complete_sale(sales::CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
        shift_id: shift.id.clone(),
        cashier_name: "Admin".into(),
        payment_method: sales::PaymentMethod::Cash,
        customer_name: "".into(),
        customer_phone: "".into(),
        discount_uzs: 0,
        paid_uzs: 700_000,
        items: vec![sales::CheckoutItemInput {
            product_id: limited.id.clone(),
            sold_as_pack: true,
            input_qty: 10,
            marking_code: None, variant_id: None,
        }],
    });
    assert!(matches!(over_pack, Err(DbError::Validation(msg)) if msg.contains("yetarli qoldiq yo'q")));
    assert_eq!(db.get_product_by_id(&limited.id).unwrap().stock_qty, 15);

    // Attempting 2 bloks (12) + 4 dona (4) = 16 > 15 across two cart lines must also be rejected!
    let over_split = db.complete_sale(sales::CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
        shift_id: shift.id.clone(),
        cashier_name: "Admin".into(),
        payment_method: sales::PaymentMethod::Cash,
        customer_name: "".into(),
        customer_phone: "".into(),
        discount_uzs: 0,
        paid_uzs: 200_000,
        items: vec![
            sales::CheckoutItemInput {
                product_id: limited.id.clone(),
                sold_as_pack: true,
                input_qty: 2,
                marking_code: None, variant_id: None,
            },
            sales::CheckoutItemInput {
                product_id: limited.id.clone(),
                sold_as_pack: false,
                input_qty: 4,
                marking_code: None, variant_id: None,
            },
        ],
    });
    assert!(matches!(over_split, Err(DbError::Validation(_))));
    assert_eq!(db.get_product_by_id(&limited.id).unwrap().stock_qty, 15);

    // Selling exact 15 dona (2 bloks + 3 dona) succeeds -> leaves 0 dona!
    db.complete_sale(sales::CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
        shift_id: shift.id.clone(),
        cashier_name: "Admin".into(),
        payment_method: sales::PaymentMethod::Cash,
        customer_name: "".into(),
        customer_phone: "".into(),
        discount_uzs: 0,
        paid_uzs: 200_000,
        items: vec![
            sales::CheckoutItemInput {
                product_id: limited.id.clone(),
                sold_as_pack: true,
                input_qty: 2,
                marking_code: None, variant_id: None,
            },
            sales::CheckoutItemInput {
                product_id: limited.id.clone(),
                sold_as_pack: false,
                input_qty: 3,
                marking_code: None, variant_id: None,
            },
        ],
    })
    .expect("exact 15 sale succeeds");
    assert_eq!(db.get_product_by_id(&limited.id).unwrap().stock_qty, 0);

    // Selling 1 more when 0 left must fail!
    let zero_err = db.complete_sale(sales::CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
        shift_id: shift.id.clone(),
        cashier_name: "Admin".into(),
        payment_method: sales::PaymentMethod::Cash,
        customer_name: "".into(),
        customer_phone: "".into(),
        discount_uzs: 0,
        paid_uzs: 20_000,
        items: vec![sales::CheckoutItemInput {
            product_id: limited.id.clone(),
            sold_as_pack: false,
            input_qty: 1,
            marking_code: None, variant_id: None,
        }],
    });
    assert!(matches!(zero_err, Err(DbError::Validation(msg)) if msg.contains("qoldiq qolmagan")));

    // Strict field validations across Suppliers, Customers, Products, Writeoff, Intake, Sales
    assert!(db.create_supplier_with_deadline("12345", "+998 90 333 44 55", "", 0, "").is_err());
    assert!(db.create_supplier_with_deadline("Bad Phone Sup", "90123", "", 0, "").is_err());
    assert!(db.create_supplier_with_deadline("Bad Prefix Sup", "00 123 45 67", "", 0, "").is_err());
    assert!(db.create_supplier_with_deadline("Dup Phone Sup", "+998 90 123 45 67", "", 0, "").is_err());
    assert!(db.create_supplier_with_deadline("Bad Date Sup", "+998 90 333 44 55", "", 0, "32.13.2026").is_err());
    assert!(db.create_customer("Bad Phone Cust", "1234", 0, "", "Admin").is_err());
    assert!(db.create_customer("123456", "+998 90 444 55 66", 0, "", "Admin").is_err());

    // Product: sale_price <= 0, sale_price < cost_price, negative stock, identical pack_barcode
    assert!(db.upsert_product(products::UpsertProductInput {
        id: None,
        name: "Zero Price".into(),
        barcode: "4780011100001".into(),
        pack_barcode: None,
        category: "Suv".into(),
        pack_qty: 1,
        stock_qty: 5,
        min_stock_qty: 1,
        cost_price: 5_000,
        sale_price: 0,
        pack_sale_price: None,
        is_marked: false,
    }).is_err());
    assert!(db.upsert_product(products::UpsertProductInput {
        id: None,
        name: "Loss Price".into(),
        barcode: "4780011100002".into(),
        pack_barcode: None,
        category: "Suv".into(),
        pack_qty: 1,
        stock_qty: 5,
        min_stock_qty: 1,
        cost_price: 10_000,
        sale_price: 8_000,
        pack_sale_price: None,
        is_marked: false,
    }).is_err());
    assert!(db.upsert_product(products::UpsertProductInput {
        id: None,
        name: "Neg Stock".into(),
        barcode: "4780011100003".into(),
        pack_barcode: None,
        category: "Suv".into(),
        pack_qty: 1,
        stock_qty: -5,
        min_stock_qty: 1,
        cost_price: 5_000,
        sale_price: 7_000,
        pack_sale_price: None,
        is_marked: false,
    }).is_err());

    // Writeoff cannot exceed stock_qty (limited currently has 0 stock)
    assert!(db.record_writeoff(&limited.id, 1, "Singan", "Admin").is_err());

    // Intake paid_uzs cannot exceed total_cost
    let over_paid_intake = db.record_intake(intake::IntakeInput {
        supplier_id: None,
        supplier_name: "Nestle Uz".into(),
        product_id: limited.id.clone(),
        packs_qty: 0,
        units_qty: 5,
        entered_as_pack_cost: false,
        entered_price: 8_000,
        paid_uzs: 100_000, // total_cost = 40_000
        notes: "".into(),
        created_by: "Admin".into(),
    });
    assert!(over_paid_intake.is_err());

    // Valid intake adds 5 dona -> now test underpaid Cash and over-discount in Sales
    db.record_intake(intake::IntakeInput {
        supplier_id: None,
        supplier_name: "Nestle Uz".into(),
        product_id: limited.id.clone(),
        packs_qty: 0,
        units_qty: 5,
        entered_as_pack_cost: false,
        entered_price: 8_000,
        paid_uzs: 40_000,
        notes: "".into(),
        created_by: "Admin".into(),
    }).expect("valid intake");
    assert!(db.record_writeoff(&limited.id, 6, "Singan", "Admin").is_err());

    let underpaid_cash = db.complete_sale(sales::CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
        shift_id: shift.id.clone(),
        cashier_name: "Admin".into(),
        payment_method: sales::PaymentMethod::Cash,
        customer_name: "".into(),
        customer_phone: "".into(),
        discount_uzs: 0,
        paid_uzs: 5_000, // total = 11_000
        items: vec![sales::CheckoutItemInput {
            product_id: limited.id.clone(),
            sold_as_pack: false,
            input_qty: 1,
            marking_code: None, variant_id: None,
        }],
    });
    assert!(underpaid_cash.is_err());

    let over_discount = db.complete_sale(sales::CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
        shift_id: shift.id,
        cashier_name: "Admin".into(),
        payment_method: sales::PaymentMethod::Cash,
        customer_name: "".into(),
        customer_phone: "".into(),
        discount_uzs: 50_000, // subtotal = 11_000
        paid_uzs: 0,
        items: vec![sales::CheckoutItemInput {
            product_id: limited.id,
            sold_as_pack: false,
            input_qty: 1,
            marking_code: None, variant_id: None,
        }],
    });
    assert!(over_discount.is_err());
}

#[test]
fn test_deep_business_logic_accounting_invariants() {
    let db = Database::open_in_memory().expect("in-memory db");

    // 1. Pack sale price below block cost must be rejected
    assert!(db.upsert_product(products::UpsertProductInput {
        id: None,
        name: "Bad Pack Price".into(),
        barcode: "4780055500001".into(),
        pack_barcode: None,
        category: "Ichimliklar".into(),
        pack_qty: 6,
        stock_qty: 0,
        min_stock_qty: 6,
        cost_price: 10_000,
        sale_price: 12_000,
        pack_sale_price: Some(55_000), // < 6 * 10_000 = 60_000!
        is_marked: false,
    }).is_err());

    // 2. Exact Blok Kirim math with indivisible price (50_000 / 6): 2 bloks MUST equal 100_000 exactly!
    let prod = db.upsert_product(products::UpsertProductInput {
        id: None,
        name: "Fanta 1.5L".into(),
        barcode: "4780055500002".into(),
        pack_barcode: None,
        category: "Ichimliklar".into(),
        pack_qty: 6,
        stock_qty: 0,
        min_stock_qty: 6,
        cost_price: 8_333,
        sale_price: 12_000,
        pack_sale_price: None,
        is_marked: false,
    }).expect("create prod");

    let intake = db.record_intake(intake::IntakeInput {
        supplier_id: None,
        supplier_name: "Fanta Dist".into(),
        product_id: prod.id.clone(),
        packs_qty: 2,
        units_qty: 0,
        entered_as_pack_cost: true,
        entered_price: 50_000,
        paid_uzs: 100_000, // Exact full payment for 2 bloks!
        notes: "".into(),
        created_by: "Admin".into(),
    }).expect("exact blok intake");
    assert_eq!(intake.total_cost, 100_000);
    assert_eq!(intake.debt_uzs, 0);
    assert_eq!(intake.total_base_qty, 12);

    // 3. Partially-repaid Nasiya sale -> full Vozvrat reverses unpaid debt AND deducts repaid cash from drawer
    let shift = db.ensure_open_shift("Kassir", 0).expect("open shift");
    let sale = db.complete_sale(sales::CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
        shift_id: shift.id.clone(),
        cashier_name: "Kassir".into(),
        payment_method: sales::PaymentMethod::Debt,
        customer_name: "Akmal Karimov".into(),
        customer_phone: "+998 90 777 88 99".into(),
        discount_uzs: 0,
        paid_uzs: 0,
        items: vec![sales::CheckoutItemInput {
            product_id: prod.id.clone(),
            sold_as_pack: false,
            input_qty: 3, // 36_000 so'm
            marking_code: None, variant_id: None,
        }],
    }).expect("nasiya sale");

    let cust = db.list_customers("Akmal", true).expect("cust").pop().unwrap();
    assert_eq!(cust.debt_uzs, 36_000);

    // Customer repays 20_000 in Cash -> expected_cash becomes 20_000, remaining debt = 16_000
    db.record_customer_debt_tx(&cust.id, "payment", 20_000, "cash", "Qisman", "Kassir")
        .expect("partial repay");
    assert_eq!(db.get_open_shift().unwrap().unwrap().expected_cash, 20_000);

    // Customer returns all 3 items (Vozvrat 36_000): 16_000 debt cleared + 20_000 cash returned from drawer!
    db.refund_sale(&sale.id, "Kassir").expect("refund nasiya");
    let cust_after = db.list_customers("Akmal", false).expect("cust after").pop().unwrap();
    assert_eq!(cust_after.debt_uzs, 0);
    assert_eq!(db.get_open_shift().unwrap().unwrap().expected_cash, 0);
    assert_eq!(db.get_product_by_id(&prod.id).unwrap().stock_qty, 12);

    // 4. TOP-5 analytics MUST NOT show refunded products!
    let rep = db.get_period_analytics(0).expect("analytics after refund");
    assert_eq!(rep.revenue_uzs, 0);
    assert!(rep.top_products.is_empty());

    // 5. Z-Report rejects negative actual_cash
    assert!(db.close_shift(&shift.id, -100).is_err());
}

#[test]
fn test_security_defaults_pin_lockout_and_outbox_parking() {
    let _serial = security::PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let db = Database::open_in_memory().expect("in-memory db");

    // Per-install random secret; the shared legacy token must never be used.
    let token = db.get_setting("sync_token").unwrap().unwrap();
    assert_eq!(token.len(), 64);
    assert_ne!(token, "baribr-dev-token");
    db.set_setting("sync_token", "baribr-dev-token").unwrap();
    db.ensure_default_settings().unwrap();
    assert_ne!(db.get_setting("sync_token").unwrap().unwrap(), "baribr-dev-token");

    // No default PIN: an unset PIN never matches (not even the empty string).
    *PIN_GUARD.lock().unwrap() = (0, None);
    assert!(!db.verify_ombor_pin("").unwrap());
    assert!(!db.verify_ombor_pin("1234").unwrap());

    // Brute-force lockout: 5 wrong attempts lock even the correct PIN.
    db.set_ombor_pin("4821").unwrap();
    *PIN_GUARD.lock().unwrap() = (0, None);
    for _ in 0..5 {
        assert!(!db.verify_ombor_pin("0000").unwrap());
    }
    assert!(db.pin_lock_remaining_secs() > 0);
    assert!(!db.verify_ombor_pin("4821").unwrap());
    // App restart (memory wiped) must NOT give the attacker a fresh set of tries: the lock is in the DB.
    *PIN_GUARD.lock().unwrap() = (0, None);
    assert!(db.pin_lock_remaining_secs() > 0, "lock survives a restart");
    assert!(!db.verify_ombor_pin("4821").unwrap());
    // ...and expires on its own once the deadline has passed.
    db.set_setting("pin_lock_until", "1").unwrap();
    assert_eq!(db.pin_lock_remaining_secs(), 0);
    assert!(db.verify_ombor_pin("4821").unwrap());

    // Setting the PIN queued the owner's staff row; this part is about the retry rules of a single event.
    db.with_conn(|conn| Ok(conn.execute("DELETE FROM sync_outbox", [])?)).unwrap();
    // Poison events are parked as 'failed' after MAX_OUTBOX_ATTEMPTS and stop blocking the queue.
    db.with_conn(|conn| {
        let tx = conn.transaction()?;
        enqueue_outbox(&tx, "product_upsert", "bad-1", &serde_json::json!({"x": 1}))?;
        tx.commit()?;
        Ok(())
    })
    .unwrap();
    let ids: Vec<String> = db.fetch_pending_outbox(10).unwrap().into_iter().map(|e| e.id).collect();
    assert_eq!(ids.len(), 1);
    db.note_outbox_error(&ids, "network down").unwrap(); // transient: no attempt consumed
    assert_eq!(db.pending_outbox_count().unwrap(), 1);
    for _ in 0..MAX_OUTBOX_ATTEMPTS {
        db.mark_outbox_attempt_failed(&ids, "HTTP 400").unwrap();
    }
    assert_eq!(db.pending_outbox_count().unwrap(), 0);
    assert_eq!(db.failed_outbox_count().unwrap(), 1);
}

#[test]
fn test_failed_outbox_events_are_visible_and_can_be_requeued() {
    let db = Database::open_in_memory().expect("in-memory db");
    db.with_conn(|conn| Ok(conn.execute("DELETE FROM sync_outbox", [])?)).unwrap();
    db.with_conn(|conn| {
        let tx = conn.transaction()?;
        enqueue_outbox(&tx, "sale", "s-1", &serde_json::json!({"x": 1}))?;
        enqueue_outbox(&tx, "sale", "s-2", &serde_json::json!({"x": 2}))?;
        tx.commit()?;
        Ok(())
    })
    .unwrap();
    let ids: Vec<String> = db.fetch_pending_outbox(10).unwrap().into_iter().map(|e| e.id).collect();
    assert_eq!(db.failed_outbox_reason().unwrap(), "");
    db.mark_outbox_rejected(&ids, "Server rad etdi (noto'g'ri payload)").unwrap();
    assert_eq!((db.pending_outbox_count().unwrap(), db.failed_outbox_count().unwrap()), (0, 2));
    assert_eq!(db.failed_outbox_reason().unwrap(), "Server rad etdi (noto'g'ri payload)");

    assert_eq!(db.requeue_failed_outbox().unwrap(), 2);
    assert_eq!((db.pending_outbox_count().unwrap(), db.failed_outbox_count().unwrap()), (2, 0));
    assert_eq!(db.requeue_failed_outbox().unwrap(), 0, "nothing left to re-queue");
    // They get a fresh attempt budget.
    db.mark_outbox_attempt_failed(&ids, "HTTP 400").unwrap();
    assert_eq!(db.pending_outbox_count().unwrap(), 2);
}

#[test]
fn test_mobile_catalog_edit_keeps_live_stock() {
    let db = Database::open_in_memory().expect("in-memory db");
    let local = db
        .upsert_product(UpsertProductInput {
            id: None,
            name: "Cola 1L".into(),
            barcode: "4780099900011".into(),
            pack_barcode: None,
            category: "Ichimliklar".into(),
            pack_qty: 6,
            stock_qty: 30,
            min_stock_qty: 6,
            cost_price: 8_000,
            sale_price: 10_000,
            pack_sale_price: None,
            is_marked: false,
        })
        .expect("local upsert");
    // Mobile sends a newer catalog edit carrying a STALE stock snapshot (100).
    let mut stale = local.clone();
    stale.sale_price = 12_000;
    stale.stock_qty = 100;
    stale.updated_at = "2099-01-01T00:00:00Z".into();
    db.merge_remote_products_with(&[stale], false).unwrap();
    let after = db.get_product_by_id(&local.id).unwrap();
    assert_eq!(after.sale_price, 12_000, "price edit applies");
    assert_eq!(after.stock_qty, 30, "live stock must not be reset by a mobile catalog edit");
}

#[test]
fn test_marked_product_requires_datamatrix_when_enforced() {
    let db = Database::open_in_memory().expect("in-memory db");
    let p = db
        .upsert_product(UpsertProductInput {
            id: None,
            name: "Marked Cola".into(),
            barcode: "4780077700011".into(),
            pack_barcode: None,
            category: "Ichimliklar".into(),
            pack_qty: 6,
            stock_qty: 24,
            min_stock_qty: 6,
            cost_price: 8_000,
            sale_price: 10_000,
            pack_sale_price: None,
            is_marked: true,
        })
        .expect("upsert");
    let shift = db.ensure_open_shift("Madina", 0).expect("shift");
    let make = |code: Option<&str>| CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
        shift_id: shift.id.clone(),
        cashier_name: "Madina".into(),
        payment_method: PaymentMethod::Cash,
        customer_name: String::new(),
        customer_phone: String::new(),
        discount_uzs: 0,
        paid_uzs: 10_000,
        items: vec![CheckoutItemInput {
            product_id: p.id.clone(),
            sold_as_pack: false,
            input_qty: 1,
            marking_code: code.map(str::to_string), variant_id: None,
        }],
    };
    // Enforcement ON: a code-less sale of a marked drink is refused, with a code it succeeds.
    db.set_setting("enforce_marking", "true").unwrap();
    assert!(matches!(db.complete_sale(make(None)), Err(DbError::Validation(_))));
    assert!(db.complete_sale(make(Some("010478007770001121XYZ001"))).is_ok());
    // Enforcement OFF (explicit owner setting): legacy behaviour.
    db.set_setting("enforce_marking", "false").unwrap();
    assert!(db.complete_sale(make(None)).is_ok());
}

#[test]
fn test_two_customers_with_the_same_name_do_not_share_a_debt_ledger() {
    let db = Database::open_in_memory().expect("db");
    let p = db
        .upsert_product(products::UpsertProductInput {
            id: None, name: "Suv".into(), barcode: "4780000000001".into(), pack_barcode: None,
            category: "Ichimlik".into(), pack_qty: 1, stock_qty: 50, min_stock_qty: 1,
            cost_price: 1_000, sale_price: 2_000, pack_sale_price: None, is_marked: false,
        })
        .expect("product");
    let shift = db.ensure_open_shift("K", 0).expect("shift");
    let sell = |name: &str, phone: &str| {
        db.complete_sale(sales::CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
            shift_id: shift.id.clone(), cashier_name: "K".into(), payment_method: sales::PaymentMethod::Debt,
            customer_name: name.into(), customer_phone: phone.into(), discount_uzs: 0, paid_uzs: 0,
            items: vec![sales::CheckoutItemInput { product_id: p.id.clone(), sold_as_pack: false, input_qty: 1, marking_code: None, variant_id: None }],
        })
        .expect("nasiya")
    };
    sell("Ali", "+998901111111");
    sell("Ali", "+998902222222"); // different person, same name
    sell("Ali", "+998901111111"); // same phone again: same ledger
    let c = db.list_customers("", true).expect("list");
    assert_eq!(c.len(), 2, "different phones are different customers");
    let mut debts: Vec<i64> = c.iter().map(|x| x.debt_uzs).collect();
    debts.sort();
    assert_eq!(debts, vec![2_000, 4_000], "same phone shares a ledger, a same-named stranger does not");
}

#[test]
fn test_refund_without_open_shift_is_refused_and_closed_shift_untouched() {
    let db = Database::open_in_memory().expect("db");
    let p = db
        .upsert_product(products::UpsertProductInput {
            id: None, name: "Non".into(), barcode: "4780000000002".into(), pack_barcode: None,
            category: "Oziq".into(), pack_qty: 1, stock_qty: 10, min_stock_qty: 1,
            cost_price: 1_000, sale_price: 2_000, pack_sale_price: None, is_marked: false,
        })
        .expect("product");
    let shift = db.ensure_open_shift("K", 0).expect("shift");
    let sale = db
        .complete_sale(sales::CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
            shift_id: shift.id.clone(), cashier_name: "K".into(), payment_method: sales::PaymentMethod::Cash,
            customer_name: String::new(), customer_phone: String::new(), discount_uzs: 0, paid_uzs: 2_000,
            items: vec![sales::CheckoutItemInput { product_id: p.id.clone(), sold_as_pack: false, input_qty: 1, marking_code: None, variant_id: None }],
        })
        .expect("sale");
    let closed = db.close_shift(&shift.id, 2_000).expect("close");
    assert!(db.get_open_shift().expect("q").is_none(), "closing leaves no open shift at DB level");
    assert!(db.refund_sale(&sale.id, "K").is_err());
    let after = db.get_shift_by_id(&shift.id).expect("q").expect("shift");
    assert_eq!(after.total_refunds, closed.total_refunds);
    assert_eq!(after.expected_cash, closed.expected_cash);
}

#[test]
fn test_intake_rejects_unknown_supplier_and_absurd_quantities() {
    let db = Database::open_in_memory().expect("db");
    let p = db
        .upsert_product(products::UpsertProductInput {
            id: None, name: "Sok".into(), barcode: "4780000000003".into(), pack_barcode: None,
            category: "Ichimlik".into(), pack_qty: 12, stock_qty: 0, min_stock_qty: 1,
            cost_price: 0, sale_price: 5_000, pack_sale_price: None, is_marked: false,
        })
        .expect("product");
    let base = |packs: i64, units: i64, supplier: Option<&str>| IntakeInput {
        supplier_id: supplier.map(String::from), supplier_name: "T".into(), product_id: p.id.clone(),
        packs_qty: packs, units_qty: units, entered_as_pack_cost: false, entered_price: 1_000,
        paid_uzs: 0, notes: String::new(), created_by: "o".into(),
    };
    assert!(db.record_intake(base(1, 0, Some("no-such-supplier"))).is_err());
    assert!(db.record_intake(base(i64::MAX / 2, 0, None)).is_err());
    assert!(db.record_intake(base(0, 1_000_000_000, None)).is_err());
    assert!(db.record_intake(base(1, 0, None)).is_ok());
}

#[test]
fn test_mobile_product_edit_without_stock_qty_parses_and_keeps_live_stock() {
    let db = Database::open_in_memory().expect("db");
    let p = db
        .upsert_product(products::UpsertProductInput {
            id: None, name: "Chai".into(), barcode: "4780000000004".into(), pack_barcode: None,
            category: "Oziq".into(), pack_qty: 1, stock_qty: 37, min_stock_qty: 1,
            cost_price: 1_000, sale_price: 2_000, pack_sale_price: None, is_marked: false,
        })
        .expect("product");
    // Payload exactly as the phone now sends a metadata-only edit: no stock_qty key at all.
    let payload = serde_json::json!({
        "id": p.id, "name": "Chai Yangi", "barcode": "4780000000004", "pack_barcode": null,
        "category": "Oziq", "pack_qty": 1, "min_stock_qty": 1, "cost_price": 1_000,
        "sale_price": 2_500, "pack_sale_price": null, "is_marked": false, "is_active": true,
        "created_at": now_iso(), "updated_at": "2999-01-01T00:00:00Z"
    });
    let prod: products::Product = serde_json::from_value(payload).expect("edit without stock_qty must parse");
    db.merge_remote_products_with(&[prod], false).expect("merge");
    let after = db.get_product_by_id(&p.id).expect("exists");
    assert_eq!(after.name, "Chai Yangi");
    assert_eq!(after.sale_price, 2_500);
    assert_eq!(after.stock_qty, 37, "live stock untouched");
}
