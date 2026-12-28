//! Debug-build-only helper to open any screen at any window size with sample data (layout checks).
use crate::*;

pub(crate) fn apply(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    let Ok(spec) = std::env::var("BARIBIZ_DEV_PREVIEW") else {
        return;
    };
    let parts: Vec<&str> = spec.split(',').collect();
    let w: f32 = parts.first().and_then(|v| v.parse().ok()).unwrap_or(1024.0);
    let h: f32 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(768.0);
    let mode = parts.get(2).copied().unwrap_or("kassa");
    let tab: i32 = parts.get(3).and_then(|v| v.parse().ok()).unwrap_or(0);

    {
        let mut st = state.borrow_mut();
        let samples = [
            ("Coca-Cola 1.5L", "4780000000011", 6, 48, 9_000, 12_000),
            ("Fanta Apelsin 1L", "4780000000012", 12, 30, 7_000, 9_500),
            ("Chortoq suv 0.5L", "4780000000013", 12, 3, 2_500, 4_000),
            ("Pepsi 2L", "4780000000014", 6, 0, 10_000, 13_000),
        ];
        for (name, barcode, pq, stock, cost, sale) in samples {
            let _ = st.db.upsert_product(crate::db::products::UpsertProductInput {
                id: None,
                name: name.into(),
                barcode: barcode.into(),
                pack_barcode: None,
                category: "Ichimliklar".into(),
                pack_qty: pq,
                stock_qty: stock,
                min_stock_qty: 6,
                cost_price: cost,
                sale_price: sale,
                pack_sale_price: None,
                is_marked: false,
            });
        }
        // `BARIBIZ_DEV_ROWS=1`: more product rows for the O2 badges (expiring, not selling, low profit, weighed)
        if std::env::var("BARIBIZ_DEV_ROWS").is_ok() {
            let mut mk = |name: &str, barcode: &str, pq: i64, stock: i64, cost: i64, sale: i64, weighed: bool| {
                st.db
                    .upsert_product_with(
                        crate::db::products::UpsertProductInput {
                            id: None,
                            name: name.into(),
                            barcode: barcode.into(),
                            pack_barcode: None,
                            category: "Ichimliklar".into(),
                            pack_qty: pq,
                            stock_qty: stock,
                            min_stock_qty: if weighed { 5_000 } else { 6 },
                            cost_price: cost,
                            sale_price: sale,
                            pack_sale_price: None,
                            is_marked: false,
                        },
                        crate::db::products::ProductExtras { sku: None, is_weighed: Some(weighed) },
                    )
                    .ok()
            };
            let qatiq = mk("Qatiq 0.5L", "4780000000022", 10, 18, 6_000, 8_500, false);
            mk("Mayonez 400g", "4780000000023", 12, 14, 9_000, 12_000, false);
            mk("Pechenye Oreo", "4780000000024", 1, 30, 11_500, 12_000, false);
            mk("Olma (kg)", "2000000000011", 1, 12_500, 9_000, 14_000, true);
            if let Some(q) = qatiq {
                let soon = (chrono::Utc::now() + chrono::Duration::days(12)).format("%Y-%m-%d").to_string();
                let _ = st.db.record_intake_batch(
                    vec![(
                        crate::db::intake::IntakeInput {
                            supplier_id: None,
                            supplier_name: "Sut-Mahsulot MChJ".into(),
                            product_id: q.id,
                            packs_qty: 0,
                            units_qty: 1,
                            entered_as_pack_cost: false,
                            entered_price: 6_000,
                            paid_uzs: 6_000,
                            notes: "Partiya".into(),
                            created_by: "dev".into(),
                        },
                        Some(soon),
                    )],
                    6_000,
                );
            }
        }
        if mode == "kassa" {
            add_scanned_code_to_cart(ui, &mut st, "4780000000011");
            add_scanned_code_to_cart(ui, &mut st, "4780000000012");
            add_scanned_code_to_cart(ui, &mut st, "4780000000011");
            if std::env::var("BARIBIZ_DEV_HELD").is_ok() {
                for _ in 0..3 {
                    st.new_cart();
                    add_scanned_code_to_cart(ui, &mut st, "4780000000012");
                }
                st.active_slot = 1;
            }
        }
    }

    if std::env::var("BARIBIZ_DEV_QUICK").is_ok() || tab == 10 {
        let mut st = state.borrow_mut();
        let products = st.db.search_products("", crate::db::products::ProductFilter::All, None, 10).unwrap_or_default();
        for name in ["Sut mahsulotlari", "Non mahsulotlari", "Kokatlar", "Paketlar"] {
            if let Ok(g) = st.db.create_quick_group(name) {
                for p in products.iter().take(3) {
                    let _ = st.db.add_quick_item(&g, &p.id);
                }
                if name == "Non mahsulotlari" {
                    st.quick_selected = g;
                }
            }
        }
        crate::callbacks::tags::refresh_quick_ui(ui, &mut st);
        ui.set_quick_open(true);
    }
    ui.set_splash_visible(false);
    ui.set_is_authenticated(true);
    if std::env::var("BARIBIZ_DEV_DARK").is_ok() {
        ui.global::<Theme>().set_dark_mode(true);
    }
    ui.window()
        .set_size(slint::LogicalSize::new(w, h));
    if std::env::var("BARIBIZ_DEV_DARK").is_ok() {
        ui.global::<Theme>().set_dark_mode(true);
    }
    // `BARIBIZ_DEV_SECTION=0..6` opens that Sozlamalar section (tab 5)
    if let Ok(v) = std::env::var("BARIBIZ_DEV_SECTION") {
        ui.global::<ReceiptCfg>().set_start_section(v.parse().unwrap_or(1));
    }
    if mode == "ombor" {
        ui.global::<Theme>().set_is_ombor(true);
        if std::env::var("BARIBIZ_DEV_OWNER").is_ok() {
            ui.set_is_owner_session(true);
        }
        ui.set_ombor_tab(tab);
        if tab >= 6 || tab == 5 {
            // sample people and shifts for the Smenalar / Xodimlar screens
            let mut st = state.borrow_mut();
            let _ = st.db.set_ombor_pin("1111");
            st.ombor_actor = st.db.get_staff(crate::db::staff::OWNER_STAFF_ID).ok().flatten();
            ui.set_is_owner_session(true);
            if let (Ok(d), Ok(j)) = (
                st.db.create_staff("Dilnoza", "kassir", "2222"),
                st.db.create_staff("Jasur", "kassir", "3333"),
            ) {
                if let Ok(sh) = st.db.open_shift_for(&d.id, 500_000) {
                    let _ = st.db.close_shift_as(&sh.id, Some(490_000), &d.id);
                }
                if let Ok(sh) = st.db.open_shift_for(&j.id, 200_000) {
                    let _ = st.db.close_shift_as(&sh.id, None, &d.id);
                }
                let _ = st.db.open_shift_for(&j.id, 100_000);
            }
            if tab == 11 {
                st.assistant_history = vec![
                    ("user".into(), "Nima kam qoldi?".into()),
                    ("assistant".into(), "Chortoq suv 0.5L (3 dona) va Pepsi 2L (0 dona) kam. Pepsi tugagan, buyurtma berish kerak.".into()),
                ];
                let pepsi = st.db.find_by_barcode("4780000000014").ok().flatten().map(|m| m.product.id).unwrap_or_default();
                st.assistant_history.push(("user".into(), "Pepsi 2L sotuv narxini 14 000 qil".into()));
                st.assistant_actions = vec![crate::assistant::Action {
                    id: "a1".into(),
                    tool: "set_sale_price".into(),
                    args: serde_json::json!({"product_id": pepsi, "new_price_uzs": 14_000}),
                    summary: "Pepsi 2L: yangi narx 14 000 so'm".into(),
                }];
                let _ = st.db.log_assistant_action("baxrom", "record_intake", "Pepsi 2L: 24 dona kirim", "done", "Pepsi 2L: 24 dona kirim qilindi");
                let _ = st.db.log_assistant_action("baxrom", "set_sale_price", "Coca-Cola 1.5L: yangi narx 13 000 so'm", "dismissed", "");
                let _ = st.db.log_assistant_action("baxrom", "record_writeoff", "Fanta 1L: 40 dona chiqim", "failed", "Qoldiq yetarli emas");
                crate::callbacks::assistant::refresh(ui, &st);
                crate::callbacks::assistant::refresh_log(ui, &st);
                if std::env::var("BARIBIZ_DEV_LOG").is_ok() {
                    ui.set_assistant_log_open(true);
                }
            }
            crate::callbacks::staffmgmt::refresh_staff_ui(ui, &st);
            // `BARIBIZ_DEV_SHIFTS_VIEW=1|2` opens the shift report (O10) or the hand-over list (O11)
            if let Ok(v) = std::env::var("BARIBIZ_DEV_SHIFTS_VIEW") {
                let shifts = st.db.list_recent_shifts(50).unwrap_or_default();
                let pick = shifts.iter().find(|s| s.status == "closed" && s.handover_status == "pending").or(shifts.first());
                ui.set_shifts_selected_id(pick.map(|s| s.id.clone()).unwrap_or_default().into());
                ui.set_shifts_view(v.parse().unwrap_or(1));
            }
            // `BARIBIZ_DEV_SHIFTS_MENU=1|2` opens the Kassir / Kassa filter menu of the shifts list (O9)
            if let Ok(v) = std::env::var("BARIBIZ_DEV_SHIFTS_MENU") {
                ui.set_shifts_menu(v.parse().unwrap_or(1));
            }
            crate::callbacks::staffmgmt::refresh_shifts_ui(ui, &st);
            if tab == 8 {
                if let Ok(list) = st.db.search_products("", crate::db::products::ProductFilter::All, None, 3) {
                    for (i, p) in list.iter().enumerate() {
                        st.tag_selection.insert(p.id.clone(), 1 + i as i64);
                    }
                }
                crate::callbacks::tags::refresh_tags_ui(ui, &st);
            }
        }
        if matches!(tab, 3 | 4 | 9) {
            // sample suppliers, intakes and write-offs for the Ta'minotchi / Chiqim / Bosh sahifa boards
            let mut st = state.borrow_mut();
            let _ = st.db.set_ombor_pin("1111");
            st.ombor_actor = st.db.get_staff(crate::db::staff::OWNER_STAFF_ID).ok().flatten();
            ui.set_is_owner_session(true);
            let pids: Vec<String> = st
                .db
                .search_products("", crate::db::products::ProductFilter::All, None, 10)
                .unwrap_or_default()
                .into_iter()
                .map(|p| p.id)
                .collect();
            for (name, phone, debt, deadline) in [
                ("Coca-Cola Bottlers", "+998712000000", 400_400, "2027-01-05"),
                ("Nestle Uzbekistan", "", 0, ""),
                ("Sut-Mahsulot MChJ", "", 1_250_000, "2026-12-10"),
            ] {
                if let Ok(sup) = st.db.create_supplier_with_deadline(name, phone, "", 0, deadline) {
                    if debt > 0 {
                        let _ = st.db.record_supplier_transaction(&sup.id, "debt", debt, None, "Kirim · 3 tovar", "baxrom");
                        let _ = st.db.record_supplier_transaction(&sup.id, "payment", 100_000, None, "", "baxrom");
                    }
                    if name.starts_with("Coca") {
                        ui.set_selected_supplier_id(sup.id.into());
                    }
                }
            }
            if let Some(pid) = pids.first() {
                let _ = st.db.record_intake(crate::db::intake::IntakeInput {
                    supplier_id: None,
                    supplier_name: "Coca-Cola Bottlers".into(),
                    product_id: pid.clone(),
                    packs_qty: 2,
                    units_qty: 0,
                    entered_as_pack_cost: false,
                    entered_price: 9_000,
                    paid_uzs: 100_000,
                    notes: String::new(),
                    created_by: "baxrom".into(),
                });
                let _ = st.db.record_writeoff(pid, 2, "Muddati o'tgan", "baxrom");
                let _ = st.db.record_writeoff(pid, 1, "Namuna", "baxrom");
                if tab == 4 {
                    if let Ok(p) = st.db.get_product_by_id(pid) {
                        ui.set_wo_product_id(p.id.clone().into());
                        ui.set_wo_product_name(p.name.clone().into());
                        ui.set_wo_product_info(format!("Omborda {} dona · 1 blok = {}", p.stock_qty, p.pack_qty).into());
                        ui.set_wo_product_price(format!("{} so'm", format_uzs(p.sale_price)).into());
                        ui.set_writeoff_qty("2".into());
                        ui.set_wo_loss_text(format!("{} so'm", format_uzs(p.cost_price * 2)).into());
                    }
                }
            }
            crate::callbacks::writeoff::refresh_writeoff_ui(ui, &st);
            crate::callbacks::tags::refresh_journal_ui(ui, &st);
        }
        // `BARIBIZ_DEV_FILTER=0..4`: the O2 chip (0 Barchasi, 1 Kam, 2 Tugagan, 3 Sotilmayapti, 4 Muddati)
        if let Some(f) = std::env::var("BARIBIZ_DEV_FILTER").ok().and_then(|v| v.parse::<i32>().ok()) {
            let mut st = state.borrow_mut();
            st.ombor_filter = match f {
                1 => crate::db::products::ProductFilter::LowStock,
                2 => crate::db::products::ProductFilter::OutOfStock,
                _ => crate::db::products::ProductFilter::All,
            };
            st.dead_only = f == 3;
            st.expiry_only = f == 4;
            ui.set_ombor_filter(f);
        }
        {
            let st = state.borrow();
            refresh_products_and_kpis(ui, &st, "");
            refresh_analytics_and_suppliers(ui, &st);
        }
        crate::callbacks::kirim::dev_apply(ui, state);
    } else {
        ui.set_kassa_tab(tab);
        let st = state.borrow();
        refresh_products_and_kpis(ui, &st, "");
        refresh_shift_and_receipts(ui, &st);
    }
}

/// Debug-only: `BARIBIZ_DEV_SNAPSHOT=/path/out.ppm` renders the window once (after ~1.5 s) and quits, so a layout
/// can be checked without a screen grab. `BARIBIZ_DEV_PAY="cash,card,debt,active"` pre-fills the payment keypad.
pub(crate) fn snapshot_if_requested(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    {
        // Fresh preview dirs have no license, so scanning is refused: put the sample lines in the cart directly.
        let mut st = state.borrow_mut();
        if st.active_cart().is_empty() && std::env::var("BARIBIZ_DEV_DONE").is_err() {
            for (code, qty) in [("4780000000011", 2), ("4780000000012", 1)] {
                if let Ok(Some(m)) = st.db.resolve_scanned_code(code) {
                    let product = m.product;
                    st.active_cart_mut().push(CartLine { list_price: Default::default(), product, sold_as_pack: false, qty, marking_code: None, note: String::new(), combo: None, variant_id: None });
                }
            }
        }
        refresh_cart_ui(ui, &st);
    }
    // The shift boards run through the REAL code on a seeded database (people, shifts, sales, cash operations):
    //   BARIBIZ_DEV_SHIFT=1|2   K7 (own old shift first) / K8 (count the drawer; `=3` with some notes typed)
    //   BARIBIZ_DEV_Z=1|2       K11 Z close (`=2` with the note-by-note count sheet open)
    //   BARIBIZ_DEV_FOREIGN=1   K12 closing another cashier's forgotten shift
    //   BARIBIZ_DEV_CASHOP=0|1|2  K9 take out / put in, K10 hand to a cashier
    if let Ok(v) = std::env::var("BARIBIZ_DEV_SHIFT") {
        let n: i32 = v.parse().unwrap_or(2);
        dev_shift_world(ui, state, if n == 1 { DevWorld::OldShift } else { DevWorld::NoShift });
        if n == 3 {
            for (i, c) in [(0usize, "2"), (1, "1"), (3, "3"), (4, "4")] {
                ui.invoke_shift_denom_select(i as i32);
                ui.invoke_shift_key(c.into());
            }
            ui.invoke_shift_denom_select(1);
        }
    }
    if let Ok(v) = std::env::var("BARIBIZ_DEV_Z") {
        dev_shift_world(ui, state, DevWorld::Working);
        {
            let mut st = state.borrow_mut();
            // one receipt left waiting (the board's amber warning)
            if let Ok(Some(m)) = st.db.resolve_scanned_code("4780000000012") {
                st.active_cart_mut().push(CartLine { list_price: Default::default(), product: m.product, sold_as_pack: false, qty: 1, marking_code: None, note: String::new(), combo: None, variant_id: None });
            }
            crate::callbacks::shift_screens::open_z(ui, &mut st);
        }
        for d in "354000".chars() {
            ui.invoke_z_key(d.to_string().into());
        }
        if v == "2" {
            ui.invoke_z_open_denom();
            for (i, c) in [(0usize, "1"), (1, "2"), (2, "1"), (3, "2")] {
                ui.invoke_shift_denom_select(i as i32);
                ui.invoke_shift_key(c.into());
            }
        }
    }
    if std::env::var("BARIBIZ_DEV_FOREIGN").is_ok() {
        dev_shift_world(ui, state, DevWorld::ForeignStale);
        ui.invoke_shift_foreign_open();
    }
    if let Ok(v) = std::env::var("BARIBIZ_DEV_CASHOP") {
        let n: i32 = v.parse().unwrap_or(0);
        dev_shift_world(ui, state, DevWorld::Working);
        ui.invoke_cashop_open_requested();
        ui.set_cashop_mode(n.clamp(0, 2));
        ui.set_cashop_reason(if n == 0 { 2 } else { 0 });
        ui.invoke_cashop_mode_changed();
        if n != 2 {
            ui.set_cashop_note("Yo'l kira, kuryer uchun".into());
        }
        for c in if n == 2 { "50000" } else { "25000" }.chars() {
            ui.invoke_cashop_key(c.to_string().into());
        }
    }
    // `BARIBIZ_DEV_LOGIN=0|1|2` shows the login screen in that auth stage (activation / create PIN / PIN unlock).
    if let Ok(v) = std::env::var("BARIBIZ_DEV_LOGIN") {
        ui.set_splash_visible(false);
        ui.set_is_authenticated(false);
        ui.set_auth_stage(v.parse().unwrap_or(2));
        ui.set_auth_pin_length(2);
    }
    if let Ok(spec) = std::env::var("BARIBIZ_DEV_PAY") {
        let p: Vec<&str> = spec.split(',').collect();
        ui.set_cash_input(p.first().copied().unwrap_or("").into());
        ui.set_card_input(p.get(1).copied().unwrap_or("").into());
        ui.set_debt_input(p.get(2).copied().unwrap_or("").into());
        ui.set_active_pay(p.get(3).and_then(|v| v.parse().ok()).unwrap_or(0));
        if let Ok(name) = std::env::var("BARIBIZ_DEV_CUSTOMER") {
            ui.set_customer_name(name.into());
        }
        let st = state.borrow();
        refresh_cart_ui(ui, &st);
    }
    if std::env::var("BARIBIZ_DEV_REFUND").is_ok() {
        ui.set_refund_title("Vozvrat: Chek K1-0007".into());
        ui.set_refund_total_text("230 000".into());
        ui.set_refund_debt_allowed(true);
        ui.set_refund_cash_text("200 000".into());
        ui.set_refund_card_text("30 000".into());
        ui.set_refund_modal_open(true);
    }
    let Ok(path) = std::env::var("BARIBIZ_DEV_SNAPSHOT") else {
        return;
    };
    let weak = ui.as_weak();
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::SingleShot, std::time::Duration::from_millis(1500), move || {
        let Some(ui) = weak.upgrade() else { return };
        ui.set_license_modal_open(false);
        match ui.window().take_snapshot() {
            Ok(buf) => {
                let (w, h) = (buf.width(), buf.height());
                let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
                for px in buf.as_slice() {
                    out.extend_from_slice(&[px.r, px.g, px.b]);
                }
                let _ = std::fs::write(&path, out);
            }
            Err(e) => eprintln!("snapshot failed: {e}"),
        }
        let _ = slint::quit_event_loop();
    });
    std::mem::forget(timer);
}

enum DevWorld {
    /// Dilnoza signs in with no shift (K8).
    NoShift,
    /// Dilnoza's own shift was left open 29 hours ago (K7); Jasur works on this kassa.
    OldShift,
    /// Dilnoza works in an open shift with sales and cash operations; Jasur has one too.
    Working,
    /// Jasur's shift was forgotten (29 h); Dilnoza has a fresh shift and sees the amber card.
    ForeignStale,
}

/// Seeds people / shifts / sales and signs Dilnoza in through the real `enter_session`.
fn dev_shift_world(ui: &MainWindow, state: &Rc<RefCell<AppState>>, world: DevWorld) {
    use crate::db::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod};
    ui.set_splash_visible(false);
    ui.set_clock_text("Kassa 1 · 14:32".into());
    let mut st = state.borrow_mut();
    let _ = st.db.set_ombor_pin("1111");
    let _ = st.db.set_default_opening_cash(500_000);
    let (Ok(d), Ok(j)) = (
        st.db.create_staff("Dilnoza", "kassir", "2222"),
        st.db.create_staff("Jasur", "kassir", "3333"),
    ) else {
        return;
    };
    let product = st.db.resolve_scanned_code("4780000000011").ok().flatten().map(|m| m.product.id);
    let sell = |st: &AppState, shift: &crate::db::sales::Shift, who: &str, qty: i64| {
        if let Some(pid) = &product {
            let _ = st.db.complete_sale(CheckoutInput { price_list_id: String::new(), cafe: None,
                split: None,
                shift_id: shift.id.clone(),
                cashier_name: who.into(),
                payment_method: PaymentMethod::Cash,
                customer_name: String::new(),
                customer_phone: String::new(),
                discount_uzs: 0,
                paid_uzs: 0,
                items: vec![CheckoutItemInput { product_id: pid.clone(), sold_as_pack: false, input_qty: qty, marking_code: None, variant_id: None }],
            });
        }
    };
    let age = |st: &AppState, id: &str, hours: i64| {
        let old = (chrono::Utc::now() - chrono::Duration::hours(hours)).to_rfc3339();
        let _ = st.db.with_conn(|c| Ok(c.execute("UPDATE shifts SET opened_at = ?1 WHERE id = ?2", rusqlite::params![old, id])?));
    };
    match world {
        DevWorld::NoShift => {}
        DevWorld::OldShift => {
            if let Ok(sh) = st.db.open_shift_for(&d.id, 500_000) {
                sell(&st, &sh, "Dilnoza", 12);
                age(&st, &sh.id, 29);
            }
            let _ = st.db.open_shift_for(&j.id, 200_000);
        }
        DevWorld::Working => {
            if let Ok(sh) = st.db.open_shift_for(&d.id, 500_000) {
                sell(&st, &sh, "Dilnoza", 40);
                let _ = st.db.record_cash_op(&sh.id, "out", 100_000, "Inkassatsiya", "", "Dilnoza");
            }
            let _ = st.db.open_shift_for(&j.id, 200_000);
        }
        DevWorld::ForeignStale => {
            if let Ok(sh) = st.db.open_shift_for(&j.id, 500_000) {
                sell(&st, &sh, "Jasur", 25);
                age(&st, &sh.id, 29);
            }
            let _ = st.db.open_shift_for(&d.id, 500_000);
        }
    }
    crate::callbacks::shift::enter_session(ui, &mut st, d);
}
