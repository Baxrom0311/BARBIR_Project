//! End-to-end checks of the shift family (boards K6..K12, O9..O11): the REAL `MainWindow` with every callback wired
//! (headless Slint platform), driven the way a person would: PIN keypad, shift dialog, cash operations, hand-over
//! with the receiver's PIN, Z close, closing a forgotten shift, the owner accepting the hand-over.
use crate::db::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod};
use crate::db::security::{PIN_GUARD, PIN_TEST_LOCK};
use crate::db::staff::ROLE_CASHIER;
use crate::*;
use slint::Model;

struct Harness {
    ui: MainWindow,
    state: Rc<RefCell<AppState>>,
    pid: RefCell<Option<String>>,
}

fn harness() -> Harness {
    i_slint_backend_testing::init_no_event_loop();
    let db = Database::open_in_memory().expect("memory db");
    db.set_ombor_pin("1111").expect("owner pin");
    db.set_setting("pin_configured", "true").expect("setting");
    db.set_setting("shop_activated", "true").expect("setting");
    // These flows check the classic Z screen (expected cash visible); the blind close test turns it back on.
    db.set_z_blind_close(false).expect("setting");
    let dir = std::env::temp_dir().join(format!("baribiz-flow-{}", uuid::Uuid::now_v7()));
    let _ = std::fs::create_dir_all(&dir);
    let ui = MainWindow::new().expect("window");
    ui.set_splash_visible(false);
    ui.set_is_authenticated(false);
    ui.set_auth_stage(2);
    let state = Rc::new(RefCell::new(AppState {
        current_staff: None,
        ombor_actor: None,
        db: db.clone(),
        sync_state: SyncState::new(0),
        hw_state: HardwareState::new(),
        updater_state: UpdaterState::default(),
        carts: vec![Vec::new()],
        active_slot: 0,
        last_scanned_idx: None,
        pin_buffer: String::new(),
        auth_pin_buffer: String::new(),
        auth_pin_first: String::new(),
        ombor_filter: ProductFilter::All,
        last_activity: Instant::now(),
        toast_expires_at: None,
        data_dir: dir,
        last_printed_sale: None,
        last_printed_shift: None,
        last_checkout_at: None,
        done_card_sig: std::cell::Cell::new(None),
        tags_printed: Arc::new(AtomicBool::new(false)),
        receipt_timer: Rc::new(Timer::default()),
        last_auto_intake_total: 0,
        kirim_batch: Vec::new(),
        calc: calculator::CalcEngine::default(),
        calendar_target: 0,
        calendar_year: 2026,
        calendar_month: 12,
        license: license::manager::LicenseHandle::new(db),
        profile_seen: 0,
        pending_refund: None,
        pending_oversell: false,
        oversell_approved: false,
        oversell_approver: None,
        pending_cashop_owner: false,
        pending_z_owner: false,
        z_cod_approver: None,
        cashop_approver: None,
        shift_cash_digits: String::new(),
        quick_selected: String::new(),
        assistant_history: Vec::new(),
        price_filter: None,
        dead_only: false,
        expiry_only: false,
        held_at: std::collections::HashMap::new(),
        assistant_actions: Vec::new(),
        no_receipt: false,
        tag_selection: std::collections::HashMap::new(),
        scan_buf: String::new(),
        scan_times: None,
        cashop_digits: String::new(),
        cashop_pin: String::new(),
        cashop_receivers: Vec::new(),
        cashop_pending: None,
        refund_draft: None,
        refund_authorized_until: None,
        refund_approver: None,
        weight_target: None,
        weight_guard: Default::default(),
    }));
    callbacks::register_all(&ui, &state);
    Harness { ui, state, pid: RefCell::new(None) }
}

impl Harness {
    fn type_pin(&self, pin: &str) {
        for c in pin.chars() {
            self.ui.invoke_auth_pin_digit(c.to_string().into());
        }
    }
    fn sign_in(&self, pin: &str) {
        assert!(!self.ui.get_is_authenticated(), "sign in from the PIN screen");
        self.type_pin(pin);
    }
    fn sign_out(&self) {
        self.ui.invoke_logout_owner();
        assert!(!self.ui.get_is_authenticated());
        assert_eq!(self.ui.get_auth_stage(), 2);
    }
    /// Counts the drawer note by note on the K8 screen: `counts[i]` notes of `DENOMS[i]` (digits typed one by one).
    fn count_notes(&self, counts: [i64; 8]) {
        for (i, c) in counts.iter().enumerate() {
            if *c == 0 {
                continue;
            }
            self.ui.invoke_shift_denom_select(i as i32);
            for d in c.to_string().chars() {
                self.ui.invoke_shift_key(d.to_string().into());
            }
        }
    }
    fn staff_id(&self, name: &str) -> String {
        let st = self.state.borrow();
        st.db.list_staff(false).unwrap_or_default().into_iter().find(|s| s.full_name == name).map(|s| s.id).unwrap_or_default()
    }
    fn expected(&self, name: &str) -> i64 {
        let st = self.state.borrow();
        st.db.open_shift_of(&self.staff_id(name)).ok().flatten().map(|s| s.expected_cash).unwrap_or(-1)
    }
    fn product(&self) -> String {
        if let Some(id) = self.pid.borrow().clone() {
            return id;
        }
        let st = self.state.borrow();
        let id = st.db
            .upsert_product(crate::db::products::UpsertProductInput {
                id: None,
                name: "Suv".into(),
                barcode: "4780000000099".into(),
                pack_barcode: None,
                category: "T".into(),
                pack_qty: 1,
                stock_qty: 500,
                min_stock_qty: 1,
                cost_price: 1_000,
                sale_price: 2_000,
                pack_sale_price: None,
                is_marked: false,
            })
            .map(|p| p.id)
            .unwrap_or_default();
        *self.pid.borrow_mut() = Some(id.clone());
        id
    }
    fn sell_cash(&self, who: &str, qty: i64) {
        let pid = self.product();
        let st = self.state.borrow();
        let shift = st.db.open_shift_of(&self.staff_id(who)).ok().flatten().expect("open shift");
        st.db
            .complete_sale(CheckoutInput { price_list_id: String::new(), cafe: None,
                split: None,
                shift_id: shift.id,
                cashier_name: who.into(),
                payment_method: PaymentMethod::Cash,
                customer_name: String::new(),
                customer_phone: String::new(),
                discount_uzs: 0,
                paid_uzs: 0,
                items: vec![CheckoutItemInput { product_id: pid, sold_as_pack: false, input_qty: qty, marking_code: None, variant_id: None }],
            })
            .expect("sale");
    }
    fn keys(&self, digits: &str) {
        for c in digits.chars() {
            self.ui.invoke_cashop_key(c.to_string().into());
        }
    }
}

fn reset_pin_guard() {
    *PIN_GUARD.lock().unwrap_or_else(|p| p.into_inner()) = (0, None);
}

#[test]
fn k6_pin_alone_identifies_the_person_and_wrong_pins_lock_the_screen() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_pin_guard();
    let h = harness();
    {
        let st = h.state.borrow();
        st.db.create_staff("Dilnoza", ROLE_CASHIER, "2222").expect("staff");
    }
    // K6 shows no name list: the screen is the 4 boxes + keypad and nothing else (LoginScreen has no staff model).
    assert_eq!(h.ui.get_auth_stage(), 2);
    h.type_pin("12");
    assert_eq!(h.ui.get_auth_pin_length(), 2);
    h.ui.invoke_auth_pin_backspace();
    assert_eq!(h.ui.get_auth_pin_length(), 1);
    h.ui.invoke_auth_pin_clear();
    assert_eq!(h.ui.get_auth_pin_length(), 0);
    // four wrong PINs: plain error, the screen is still usable
    for _ in 0..4 {
        h.type_pin("9999");
        assert_eq!(h.ui.get_login_error().as_str(), "Noto'g'ri PIN-kod! Qayta urinib ko'ring.");
        assert_eq!(h.ui.get_auth_pin_length(), 0, "the boxes empty after a failed PIN");
        assert!(!h.ui.get_is_authenticated());
    }
    // the fifth wrong PIN locks the screen
    h.type_pin("9999");
    assert!(h.ui.get_login_error().contains("Juda ko'p noto'g'ri urinish"), "{}", h.ui.get_login_error());
    // even the right PIN is refused while locked
    h.type_pin("2222");
    assert!(!h.ui.get_is_authenticated());
    assert!(h.ui.get_login_error().contains("Juda ko'p noto'g'ri urinish"));
    reset_pin_guard();
    h.state.borrow().db.set_setting("pin_lock_until", "0").expect("setting");
    h.state.borrow().db.set_setting("pin_fail_count", "0").expect("setting");
    // the right PIN signs the person in: the PIN alone says who it is
    h.type_pin("2222");
    assert!(h.ui.get_is_authenticated());
    assert_eq!(h.ui.get_active_user().as_str(), "Dilnoza");
    assert_eq!(h.ui.get_active_role_text().as_str(), "Kassir");
    assert_eq!(h.ui.get_shift_modal_mode(), 2, "no shift yet: the count-and-open dialog (K8)");
    reset_pin_guard();
}

#[test]
fn k7_k8_open_shift_with_count_or_the_owners_amount() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_pin_guard();
    let h = harness();
    {
        let st = h.state.borrow();
        st.db.create_staff("Dilnoza", ROLE_CASHIER, "2222").expect("staff");
        st.db.create_staff("Jasur", ROLE_CASHIER, "3333").expect("staff");
        st.db.set_default_opening_cash(500_000).expect("opening cash");
    }
    h.sign_in("2222");
    assert_eq!(h.ui.get_shift_modal_mode(), 2);
    assert_eq!(h.ui.get_shift_expected_text().as_str(), "500 000");
    // confirming without counting anything is refused
    h.ui.invoke_shift_confirm();
    assert_eq!(h.ui.get_shift_modal_error().as_str(), "Tortmadagi pulni sanab kiriting");
    // count: 2 x 200 000 + 1 x 100 000 + 3 x 20 000 + 4 x 10 000 = 600 000 (differs from the owner's 500 000)
    h.count_notes([2, 1, 0, 3, 4, 0, 0, 0]);
    assert_eq!(h.ui.get_shift_total_text().as_str(), "600 000");
    assert!(!h.ui.get_shift_match_ok());
    assert!(h.ui.get_shift_match_text().contains("farq"), "{}", h.ui.get_shift_match_text());
    assert!(h.ui.get_shift_reason_needed(), "a count that differs from the owner's amount asks for a reason");
    h.ui.invoke_shift_confirm();
    assert_eq!(h.ui.get_shift_modal_error().as_str(), "Farq sababini yozing");
    assert_eq!(h.ui.get_shift_modal_mode(), 2, "still waiting for the reason");
    h.ui.set_shift_reason("Egasi qo'shimcha mayda pul qoldirgan".into());
    h.ui.invoke_shift_confirm();
    assert_eq!(h.ui.get_shift_modal_mode(), 0);
    assert_eq!(h.expected("Dilnoza"), 600_000, "the counted cash is the opening cash");
    {
        let st = h.state.borrow();
        let shift = st.db.open_shift_of(&h.staff_id("Dilnoza")).ok().flatten().expect("shift");
        let first = st.db.shift_timeline(&shift.id).expect("timeline").remove(0);
        assert_eq!(first.title, "Smena ochildi");
        assert!(first.detail.contains("kutilgan 500 000") && first.detail.contains("Egasi qo'shimcha"), "{}", first.detail);
    }
    h.sign_out();

    // Jasur confirms the owner's amount with "Mos, tasdiqlash"
    h.sign_in("3333");
    assert_eq!(h.ui.get_shift_modal_mode(), 2);
    assert!(h.ui.get_shift_other_text().as_str().contains("Dilnoza (Kassa 1) smenasi hozir ochiq"), "K7/K8 footer names the cashier whose shift is open: {}", h.ui.get_shift_other_text());
    h.ui.invoke_shift_confirm_expected();
    assert_eq!(h.ui.get_shift_modal_mode(), 0);
    assert_eq!(h.expected("Jasur"), 500_000);
    {
        let st = h.state.borrow();
        let shift = st.db.open_shift_of(&h.staff_id("Jasur")).ok().flatten().expect("shift");
        let first = st.db.shift_timeline(&shift.id).expect("timeline").remove(0);
        assert_eq!(first.detail, "Boshlang'ich pul 500 000 (mos)");
    }
    h.sign_out();
    // signing in again with a shift that is open goes straight to the till
    h.sign_in("2222");
    assert_eq!(h.ui.get_shift_modal_mode(), 0);
    reset_pin_guard();
}

#[test]
fn k9_k10_cash_out_in_and_handover_to_another_cashier_with_their_pin() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_pin_guard();
    let h = harness();
    {
        let st = h.state.borrow();
        st.db.create_staff("Dilnoza", ROLE_CASHIER, "2222").expect("staff");
        st.db.create_staff("Jasur", ROLE_CASHIER, "3333").expect("staff");
        st.db.set_default_opening_cash(100_000).expect("opening cash");
    }
    h.sign_in("3333");
    h.ui.invoke_shift_confirm_expected();
    h.sign_out();
    h.sign_in("2222");
    h.ui.invoke_shift_confirm_expected();
    h.sell_cash("Dilnoza", 5); // +10 000
    assert_eq!(h.expected("Dilnoza"), 110_000);

    // ---- K9: cash out, 25 000 for the taxi
    h.ui.invoke_cashop_open_requested();
    assert!(h.ui.get_cashop_open());
    assert_eq!(h.ui.get_cashop_mode(), 0);
    assert_eq!(h.ui.get_cashop_expected().as_str(), "110 000");
    h.keys("25000");
    assert_eq!(h.ui.get_cashop_amount().as_str(), "25 000");
    assert_eq!(h.ui.get_cashop_after().as_str(), "85 000");
    h.ui.set_cashop_reason(2); // Xarajat
    h.ui.set_cashop_note("Yo'l kira".into());
    h.ui.invoke_cashop_confirm();
    assert!(!h.ui.get_cashop_open());
    assert_eq!(h.expected("Dilnoza"), 85_000);
    // more than the drawer holds is refused and changes nothing
    h.ui.invoke_cashop_open_requested();
    h.keys("90000");
    h.ui.invoke_cashop_confirm();
    assert!(h.ui.get_cashop_open(), "the dialog stays open on an error");
    assert!(!h.ui.get_cashop_error().is_empty());
    assert_eq!(h.expected("Dilnoza"), 85_000);
    // an empty amount asks for a number
    h.ui.invoke_cashop_cancel();
    h.ui.invoke_cashop_open_requested();
    h.ui.invoke_cashop_confirm();
    assert_eq!(h.ui.get_cashop_error().as_str(), "Summani kiriting");

    // ---- K9: cash in
    h.ui.set_cashop_mode(1);
    h.ui.invoke_cashop_mode_changed();
    h.keys("15000");
    assert_eq!(h.ui.get_cashop_after().as_str(), "100 000");
    h.ui.invoke_cashop_confirm();
    assert_eq!(h.expected("Dilnoza"), 100_000);

    // ---- K10: hand 40 000 to Jasur, he confirms with his own PIN
    h.ui.invoke_cashop_open_requested();
    h.ui.set_cashop_mode(2);
    h.ui.invoke_cashop_mode_changed();
    assert_eq!(h.ui.get_cashop_receiver_name().as_str(), "Jasur");
    h.keys("40000");
    assert_eq!(h.ui.get_cashop_my_after().as_str(), "60 000");
    assert_eq!(h.ui.get_cashop_rec_after().as_str(), "140 000");
    // no PIN typed yet: the dialog asks Jasur for it and moves the keypad to the PIN field
    h.ui.invoke_cashop_confirm();
    assert_eq!(h.ui.get_cashop_field(), 1);
    assert!(h.ui.get_cashop_error().contains("Jasur"), "{}", h.ui.get_cashop_error());
    // the sender's own PIN is not the receiver's
    h.keys("2222");
    assert_eq!(h.ui.get_cashop_pin_length(), 4);
    h.ui.invoke_cashop_confirm();
    assert!(h.ui.get_cashop_open());
    assert!(h.ui.get_cashop_error().contains("mos kelmadi"), "{}", h.ui.get_cashop_error());
    assert_eq!((h.expected("Dilnoza"), h.expected("Jasur")), (100_000, 100_000), "nothing moved");
    assert_eq!(h.ui.get_cashop_pin_length(), 0, "the PIN dots clear after a refusal");
    // the right PIN moves the money in both drawers
    h.keys("3333");
    h.ui.invoke_cashop_confirm();
    assert!(!h.ui.get_cashop_open());
    assert_eq!((h.expected("Dilnoza"), h.expected("Jasur")), (60_000, 140_000));
    // both shift reports carry the transfer
    let st = h.state.borrow();
    let ops = st.db.list_cash_ops(&st.db.open_shift_of(&h.staff_id("Jasur")).ok().flatten().expect("shift").id).expect("ops");
    assert_eq!(ops[0].kind, "transfer_in");
    drop(st);
    reset_pin_guard();
}

#[test]
fn k11_z_close_needs_a_count_a_reason_for_the_difference_and_no_waiting_receipts() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_pin_guard();
    let h = harness();
    {
        let st = h.state.borrow();
        st.db.create_staff("Dilnoza", ROLE_CASHIER, "2222").expect("staff");
        st.db.set_default_opening_cash(100_000).expect("opening cash");
    }
    h.sign_in("2222");
    h.ui.invoke_shift_confirm_expected();
    h.sell_cash("Dilnoza", 10); // +20 000 -> expected 120 000
    {
        let pid = h.product();
        let mut st = h.state.borrow_mut();
        let product = st.db.get_product_by_id(&pid).expect("product");
        st.active_cart_mut().push(CartLine { list_price: Default::default(), product, sold_as_pack: false, qty: 2, marking_code: None, note: String::new(), combo: None, variant_id: None });
        crate::view::persist_carts(&st);
    }
    // ---- Z screen with a receipt still waiting
    {
        let mut st = h.state.borrow_mut();
        crate::callbacks::shift_screens::open_z(&h.ui, &mut st);
    }
    assert!(h.ui.get_z_open());
    assert_eq!(h.ui.get_z_expected().as_str(), "120 000");
    assert!(h.ui.get_z_warning().contains("kutayotgan chek"), "{}", h.ui.get_z_warning());
    // nothing counted yet
    h.ui.invoke_z_confirm();
    assert!(h.ui.get_z_error().contains("sanab kiriting"), "{}", h.ui.get_z_error());
    for d in ["1", "1", "0", "0", "0", "0"] {
        h.ui.invoke_z_key(d.into());
    }
    assert_eq!(h.ui.get_z_counted().as_str(), "110 000");
    assert_eq!(h.ui.get_z_diff_kind(), 2);
    assert!(h.ui.get_z_diff_text().contains("10 000"), "{}", h.ui.get_z_diff_text());
    // a difference without a reason is refused
    h.ui.invoke_z_confirm();
    assert_eq!(h.ui.get_z_error().as_str(), "Farq sababini yozing");
    // with a reason, the waiting receipt still blocks the close
    h.ui.set_z_reason("qaytim xato berilgan".into());
    h.ui.invoke_z_confirm();
    assert!(h.ui.get_z_error().contains("Savatda tovar bor"), "{}", h.ui.get_z_error());
    assert!(h.ui.get_is_authenticated(), "a refused close keeps the cashier signed in");
    // clear the waiting receipt; the close goes through, the cashier is signed out
    {
        let mut st = h.state.borrow_mut();
        st.reset_carts();
        crate::view::persist_carts(&st);
    }
    h.ui.invoke_z_confirm();
    assert!(!h.ui.get_z_open());
    assert!(!h.ui.get_is_authenticated());
    let st = h.state.borrow();
    let closed = st.db.list_recent_shifts(5).expect("shifts").remove(0);
    assert_eq!((closed.status.as_str(), closed.actual_cash, closed.cash_diff), ("closed", Some(110_000), Some(-10_000)));
    assert_eq!(closed.cash_diff_reason, "qaytim xato berilgan");
    assert_eq!((closed.counted, closed.close_kind.as_str(), closed.handover_status.as_str()), (true, "normal", "pending"));
    reset_pin_guard();
}

#[test]
fn k11_blind_z_close_hides_the_expected_cash_until_the_count_is_confirmed() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_pin_guard();
    let h = harness();
    {
        let st = h.state.borrow();
        st.db.set_z_blind_close(true).expect("blind on");
        st.db.create_staff("Dilnoza", ROLE_CASHIER, "2222").expect("staff");
        st.db.set_default_opening_cash(100_000).expect("opening cash");
    }
    h.sign_in("2222");
    h.ui.invoke_shift_confirm_expected();
    h.sell_cash("Dilnoza", 10); // +20 000 -> expected 120 000
    {
        let mut st = h.state.borrow_mut();
        crate::callbacks::shift_screens::open_z(&h.ui, &mut st);
    }
    assert!(h.ui.get_z_open());
    assert!(h.ui.get_z_blind());
    assert_eq!(h.ui.get_z_expected().as_str(), "—", "the expected cash is not shown to the cashier");
    assert_eq!(h.ui.get_z_lines().row_count(), 0, "neither are the cash lines that add up to it");
    for d in "110000".chars() {
        h.ui.invoke_z_key(d.to_string().into());
    }
    assert_eq!(h.ui.get_z_counted().as_str(), "110 000");
    assert_eq!(h.ui.get_z_diff_kind(), 0, "no difference while counting blind");
    // the first confirm fixes the count and shows expected + difference (a difference needs a reason)
    h.ui.invoke_z_confirm();
    assert!(h.ui.get_z_open());
    assert!(!h.ui.get_z_blind());
    assert!(h.ui.get_z_count_locked());
    assert_eq!(h.ui.get_z_expected().as_str(), "120 000");
    assert_eq!(h.ui.get_z_diff_kind(), 2);
    assert!(h.ui.get_z_lines().row_count() > 0);
    // the fixed count cannot be changed, not even by leaving the screen and opening it again
    h.ui.invoke_z_key("5".into());
    assert_eq!(h.ui.get_z_counted().as_str(), "110 000");
    h.ui.invoke_z_back();
    {
        let mut st = h.state.borrow_mut();
        crate::callbacks::shift_screens::open_z(&h.ui, &mut st);
    }
    assert_eq!(h.ui.get_z_counted().as_str(), "110 000");
    assert!(!h.ui.get_z_blind());
    h.ui.invoke_z_confirm();
    assert_eq!(h.ui.get_z_error().as_str(), "Farq sababini yozing");
    h.ui.set_z_reason("qaytim xato berilgan".into());
    h.ui.invoke_z_confirm();
    assert!(!h.ui.get_z_open());
    let st = h.state.borrow();
    let closed = st.db.list_recent_shifts(5).expect("shifts").remove(0);
    assert_eq!((closed.status.as_str(), closed.actual_cash, closed.cash_diff), ("closed", Some(110_000), Some(-10_000)));
    assert_eq!(closed.cash_diff_reason, "qaytim xato berilgan");
    drop(st);
    reset_pin_guard();
}

#[test]
fn k11_blind_z_close_with_a_matching_count_closes_on_the_first_confirm() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_pin_guard();
    let h = harness();
    {
        let st = h.state.borrow();
        st.db.set_z_blind_close(true).expect("blind on");
        st.db.create_staff("Dilnoza", ROLE_CASHIER, "2222").expect("staff");
        st.db.set_default_opening_cash(100_000).expect("opening cash");
    }
    h.sign_in("2222");
    h.ui.invoke_shift_confirm_expected();
    {
        let mut st = h.state.borrow_mut();
        crate::callbacks::shift_screens::open_z(&h.ui, &mut st);
    }
    for d in "100000".chars() {
        h.ui.invoke_z_key(d.to_string().into());
    }
    h.ui.invoke_z_confirm();
    assert!(!h.ui.get_z_open());
    assert!(!h.ui.get_is_authenticated());
    let st = h.state.borrow();
    let closed = st.db.list_recent_shifts(5).expect("shifts").remove(0);
    assert_eq!((closed.actual_cash, closed.cash_diff), (Some(100_000), Some(0)));
    drop(st);
    reset_pin_guard();
}

#[test]
fn lines_taken_off_a_receipt_before_payment_are_audited_for_the_shift() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_pin_guard();
    let h = harness();
    {
        let st = h.state.borrow();
        st.db.create_staff("Dilnoza", ROLE_CASHIER, "2222").expect("staff");
        st.db.set_default_opening_cash(100_000).expect("opening cash");
    }
    h.sign_in("2222");
    h.ui.invoke_shift_confirm_expected();
    {
        let pid = h.product();
        let mut st = h.state.borrow_mut();
        let product = st.db.get_product_by_id(&pid).expect("product");
        st.active_cart_mut().push(CartLine { list_price: Default::default(), product, sold_as_pack: false, qty: 3, marking_code: None, note: String::new(), combo: None, variant_id: None });
    }
    h.ui.invoke_dec_qty(0); // 3 -> 2: one Suv off the receipt
    h.ui.invoke_remove_item(0); // the remaining 2
    h.ui.invoke_remove_item(0); // nothing left: no row
    let st = h.state.borrow();
    let shift = st.current_shift().expect("open shift");
    let rows = st.db.list_cart_removals(&shift.id).expect("audit rows");
    assert_eq!(rows.len(), 2);
    assert_eq!((rows[0].qty_base, rows[0].amount, rows[0].action.as_str()), (1, 2_000, crate::db::cart_audit::ACTION_DECREASE));
    assert_eq!((rows[1].qty_base, rows[1].amount, rows[1].action.as_str()), (2, 4_000, crate::db::cart_audit::ACTION_REMOVE));
    assert_eq!((rows[0].cashier_name.as_str(), rows[0].product_name.as_str()), ("Dilnoza", "Suv"));
    drop(st);
    reset_pin_guard();
}

#[test]
fn k7_k12_forgotten_shifts_own_must_be_closed_first_and_another_cashiers_closes_uncounted() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_pin_guard();
    let h = harness();
    {
        let st = h.state.borrow();
        st.db.create_staff("Dilnoza", ROLE_CASHIER, "2222").expect("staff");
        st.db.create_staff("Jasur", ROLE_CASHIER, "3333").expect("staff");
        st.db.set_default_opening_cash(100_000).expect("opening cash");
    }
    for pin in ["3333", "2222"] {
        h.sign_in(pin);
        h.ui.invoke_shift_confirm_expected();
        h.sell_cash(if pin == "3333" { "Jasur" } else { "Dilnoza" }, 3);
        h.sign_out();
    }
    // both shifts are left open overnight
    {
        let st = h.state.borrow();
        let old = (chrono::Utc::now() - chrono::Duration::hours(29)).to_rfc3339();
        st.db.with_conn(|c| Ok(c.execute("UPDATE shifts SET opened_at = ?1", rusqlite::params![old])?)).expect("age");
    }
    // ---- K7: Dilnoza's own old shift must be closed first
    h.sign_in("2222");
    assert_eq!(h.ui.get_shift_modal_mode(), 1);
    assert!(h.ui.get_shift_old_age().contains("29 soat"), "{}", h.ui.get_shift_old_age());
    assert_eq!(h.ui.get_shift_old_count().as_str(), "1");
    assert_eq!(h.ui.get_shift_old_expected().as_str(), "106 000");
    assert!(h.ui.get_shift_other_text().contains("Jasur (Kassa 1)"), "{}", h.ui.get_shift_other_text());
    // the "open a new shift" button is locked: the confirm handlers do nothing in mode 1
    h.ui.invoke_shift_confirm();
    assert_eq!(h.ui.get_shift_modal_mode(), 1);
    h.ui.invoke_shift_close_old();
    assert!(h.ui.get_z_open());
    for d in "106000".chars() {
        h.ui.invoke_z_key(d.to_string().into());
    }
    assert_eq!(h.ui.get_z_diff_kind(), 1, "the count matches");
    h.ui.invoke_z_confirm();
    assert!(!h.ui.get_z_open());
    assert_eq!(h.ui.get_shift_modal_mode(), 2, "now the cashier opens a new shift (K8)");
    assert!(h.ui.get_is_authenticated(), "closing the old shift keeps the cashier in");
    h.ui.invoke_shift_confirm_expected();
    assert_eq!(h.ui.get_shift_modal_mode(), 0);
    // ---- K12: Jasur's forgotten shift shows in the stale card; closing it is "not counted"
    assert!(h.ui.get_stale_title().contains("Jasur"), "{}", h.ui.get_stale_title());
    h.ui.invoke_shift_foreign_open();
    assert!(h.ui.get_foreign_open());
    assert_eq!(h.ui.get_foreign_title().as_str(), "Jasur smenasini yopish");
    assert_eq!(h.ui.get_foreign_expected().as_str(), "106 000");
    assert_eq!(h.ui.get_foreign_closer().as_str(), "Dilnoza");
    assert!(!h.ui.get_foreign_counted(), "\"Sanamadim\" is the default");
    // "Sanadim" without a number is refused
    h.ui.set_foreign_counted(true);
    h.ui.invoke_shift_foreign_confirm();
    assert!(!h.ui.get_foreign_error().is_empty());
    assert!(h.ui.get_foreign_open());
    h.ui.set_foreign_counted(false);
    h.ui.invoke_shift_foreign_confirm();
    assert!(!h.ui.get_foreign_open());
    assert_eq!(h.ui.get_stale_title().as_str(), "", "the warning is gone");
    let st = h.state.borrow();
    let jasur = st.db.list_recent_shifts(10).expect("shifts").into_iter().find(|s| s.cashier_name == "Jasur").expect("shift");
    assert_eq!((jasur.status.as_str(), jasur.counted, jasur.cash_diff), ("closed", false, Some(0)));
    assert_eq!((jasur.closed_by.as_str(), jasur.close_kind.as_str()), ("Dilnoza", "by_other"));
    assert_eq!(jasur.handover_status, "pending");
    drop(st);
    reset_pin_guard();
}

#[test]
fn o9_o11_owner_filters_the_list_and_accepts_the_handover_on_the_desktop() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_pin_guard();
    let h = harness();
    {
        let st = h.state.borrow();
        st.db.create_staff("Dilnoza", ROLE_CASHIER, "2222").expect("staff");
        st.db.create_staff("Jasur", ROLE_CASHIER, "3333").expect("staff");
        st.db.set_default_opening_cash(100_000).expect("opening cash");
    }
    // Dilnoza closes a short shift, Jasur's is closed by Dilnoza uncounted
    h.sign_in("3333");
    h.ui.invoke_shift_confirm_expected();
    h.sign_out();
    h.sign_in("2222");
    h.ui.invoke_shift_confirm_expected();
    h.sell_cash("Dilnoza", 5);
    {
        let jasur = h.staff_id("Jasur");
        let mut st = h.state.borrow_mut();
        let dil = st.current_staff.clone().expect("signed in");
        let js = st.db.open_shift_of(&jasur).ok().flatten().expect("shift");
        st.db.close_shift_as(&js.id, None, &dil.id).expect("close other");
        crate::callbacks::shift_screens::open_z(&h.ui, &mut st);
    }
    for d in "108000".chars() {
        h.ui.invoke_z_key(d.to_string().into());
    }
    h.ui.set_z_reason("sanashda xato".into());
    h.ui.invoke_z_confirm();
    assert!(!h.ui.get_is_authenticated());

    // ---- the owner signs in with the PIN and lands in Ombor
    h.sign_in("1111");
    assert!(h.ui.get_is_authenticated());
    assert!(h.ui.get_is_owner_session());
    h.ui.set_ombor_tab(6);
    {
        let st = h.state.borrow();
        crate::callbacks::staffmgmt::refresh_shifts_ui(&h.ui, &st);
    }
    h.ui.set_shifts_period(2);
    h.ui.invoke_shifts_set_period(2);
    assert_eq!(h.ui.get_shifts_table().row_count(), 2);
    // the cashier filter really filters
    h.ui.invoke_shifts_set_cashier("Jasur".into());
    assert_eq!(h.ui.get_shifts_table().row_count(), 1);
    assert_eq!(h.ui.get_shifts_table().row_data(0).expect("row").cashier.as_str(), "Jasur");
    assert_eq!(h.ui.get_shifts_kpi_count().as_str(), "1");
    h.ui.invoke_shifts_set_cashier("hammasi".into());
    assert_eq!(h.ui.get_shifts_table().row_count(), 2);
    // the kassa filter: the shifts here all ran on this kassa
    let kassa = h.ui.get_shifts_table().row_data(0).expect("row").kassa_text.to_string();
    h.ui.invoke_shifts_set_kassa(kassa.clone().into());
    assert_eq!(h.ui.get_shifts_table().row_count(), 2);
    h.ui.invoke_shifts_set_kassa("Kassa 9".into());
    assert_eq!(h.ui.get_shifts_table().row_count(), 0);
    h.ui.invoke_shifts_set_kassa("hammasi".into());

    // ---- O11: both closed shifts wait; the forced one is filtered by its chip
    h.ui.invoke_shifts_open_handover();
    assert_eq!(h.ui.get_shifts_view(), 2);
    assert_eq!(h.ui.get_shifts_pending_count(), 1);
    assert_eq!(h.ui.get_shifts_forced_count(), 1);
    h.ui.invoke_shifts_set_handover_filter(2);
    assert_eq!(h.ui.get_shifts_handover_rows().row_count(), 1);
    assert_eq!(h.ui.get_shifts_handover_rows().row_data(0).expect("row").badge_text.as_str(), "MAJBURAN YOPILDI");
    h.ui.invoke_shifts_set_handover_filter(1);
    let row = h.ui.get_shifts_handover_rows().row_data(0).expect("row");
    assert_eq!((row.cashier.as_str(), row.badge_text.as_str()), ("Dilnoza", "TOPSHIRILMAGAN"));
    h.ui.invoke_shifts_handover_select(row.id.clone());
    assert!(h.ui.get_shifts_can_accept());
    assert_eq!(h.ui.get_shifts_h_expected().as_str(), "110 000");
    assert_eq!(h.ui.get_shifts_h_counted().as_str(), "108 000");
    assert_eq!(h.ui.get_shifts_accept_cash().as_str(), "108 000");
    // the owner counted 107 500: that is what is stored
    h.ui.set_shifts_accept_cash("107 500".into());
    h.ui.invoke_shifts_accept();
    assert_eq!(h.ui.get_shifts_error().as_str(), "");
    {
        let st = h.state.borrow();
        let s = st.db.get_shift_by_id(row.id.as_str()).expect("db").expect("shift");
        assert_eq!((s.handover_status.as_str(), s.handover_cash), ("accepted", Some(107_500)));
    }
    // an accepted shift cannot be accepted again
    h.ui.invoke_shifts_handover_select(row.id.clone());
    assert!(!h.ui.get_shifts_can_accept());
    h.ui.invoke_shifts_accept();
    assert!(!h.ui.get_shifts_error().is_empty());
    reset_pin_guard();
}

#[test]
fn the_change_card_is_cleared_by_a_sign_out_and_a_new_sign_in() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_pin_guard();
    let h = harness();
    h.sign_in("1111");
    assert!(h.ui.get_is_authenticated());
    h.ui.set_done_title("QAYTIM BERING".into());
    h.ui.set_done_amount("15 000".into());
    h.ui.set_done_info("Jami 85 000".into());
    h.ui.set_done_receipt("Chek 1".into());
    h.state.borrow().done_card_sig.set(Some(7));
    h.sign_out();
    assert!(h.ui.get_done_amount().is_empty(), "the previous customer's change is gone");
    assert!(h.ui.get_done_title().is_empty());
    assert!(h.ui.get_done_info().is_empty());
    assert!(h.ui.get_done_receipt().is_empty());
    assert_eq!(h.state.borrow().done_card_sig.get(), None);
    reset_pin_guard();
}

#[test]
fn a_new_product_form_starts_without_category_and_pack() {
    let h = harness();
    {
        let st = h.state.borrow();
        crate::callbacks::ombor::begin_new_product(&h.ui, &st, "4780000000123");
    }
    assert!(h.ui.get_product_form_open());
    assert_eq!(h.ui.get_intake_barcode().as_str(), "4780000000123");
    assert_eq!(h.ui.get_intake_category().as_str(), "", "no silent 'Ichimliklar'");
    assert_eq!(h.ui.get_intake_pack_qty(), 1, "no silent pack of 6");
    assert_eq!(h.ui.get_intake_pack_kind().as_str(), "Qadoqsiz");
}

#[test]
fn an_unknown_kirim_barcode_opens_the_form_and_comes_back_to_kirim() {
    let h = harness();
    h.ui.set_is_owner_session(true);
    h.ui.set_ombor_tab(1);
    h.ui.set_kirim_unknown_code("4780000000555".into());
    h.ui.invoke_kirim_new_product();
    assert!(h.ui.get_product_form_open());
    assert!(h.ui.get_kirim_return());
    assert_eq!(h.ui.get_intake_barcode().as_str(), "4780000000555");
    assert!(h.ui.get_kirim_unknown_code().is_empty());
    h.ui.set_intake_product_name("Yangi suv".into());
    h.ui.set_intake_sale_price("3 000".into());
    h.ui.invoke_save_product();
    assert!(!h.ui.get_product_form_open(), "the form closed after saving");
    assert_eq!(h.ui.get_ombor_tab(), 1, "back in Kirim");
    assert!(!h.ui.get_kirim_return());
    assert_eq!(h.ui.get_kirim_sel_name().as_str(), "Yangi suv", "the saved product is ready to receive");
    let st = h.state.borrow();
    let saved = st.db.search_products("Yangi suv", crate::db::products::ProductFilter::All, None, 5).unwrap_or_default();
    assert_eq!(saved.first().map(|p| p.category.clone()).as_deref(), Some(crate::db::products::DEFAULT_CATEGORY));
}

#[test]
fn the_kirim_partiya_comes_back_after_a_restart() {
    let h = harness();
    let pid = h.product();
    {
        let mut st = h.state.borrow_mut();
        crate::callbacks::kirim::select_for_kirim(&h.ui, &mut st, &pid);
    }
    h.ui.set_kirim_units("12".into());
    h.ui.set_kirim_cost("1 000".into());
    h.ui.invoke_kirim_add_line();
    assert_eq!(h.state.borrow().kirim_batch.len(), 1);
    // a "restart": the in-memory partiya is gone, the draft in the database brings it back
    h.state.borrow_mut().kirim_batch.clear();
    {
        let mut st = h.state.borrow_mut();
        crate::callbacks::kirim::restore_draft(&h.ui, &mut st);
    }
    assert_eq!(h.state.borrow().kirim_batch.len(), 1);
    assert_eq!(h.state.borrow().kirim_batch[0].input.product_id, pid);
    assert_eq!(h.ui.get_kirim_lines().row_count(), 1);
}

#[test]
fn idle_lock_signs_the_owner_out_completely() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_pin_guard();
    let h = harness();
    h.sign_in("1111");
    assert!(h.ui.get_is_authenticated());
    assert!(h.ui.global::<Theme>().get_is_ombor(), "the owner lands in Ombor");
    {
        let mut st = h.state.borrow_mut();
        crate::callbacks::shift::lock_ombor(&h.ui, &mut st);
    }
    assert!(!h.ui.get_is_authenticated(), "the PIN screen is back");
    assert!(!h.ui.global::<Theme>().get_is_ombor());
    assert!(h.ui.get_active_role_text().is_empty(), "no stale role label");
    let st = h.state.borrow();
    assert!(st.current_staff.is_none() && st.ombor_actor.is_none());
    reset_pin_guard();
}

#[test]
fn the_failed_print_state_of_the_change_card_goes_with_the_card() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_pin_guard();
    let h = harness();
    h.sign_in("1111");
    h.ui.set_done_amount("15 000".into());
    h.ui.set_done_sale_id("abc".into());
    h.ui.set_done_print_failed(true);
    h.sign_out();
    assert!(!h.ui.get_done_print_failed(), "the next customer starts without a print error");
    assert!(h.ui.get_done_sale_id().is_empty());
    reset_pin_guard();
}

#[test]
fn ux_cashier_scan_on_cheklar_chips_remainder_and_reprint() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_pin_guard();
    let h = harness();
    {
        let st = h.state.borrow();
        st.db.create_staff("Dilnoza", ROLE_CASHIER, "2222").expect("staff");
        st.db.set_default_opening_cash(100_000).expect("opening cash");
    }
    h.sign_in("2222");
    h.ui.invoke_shift_confirm_expected();
    let _ = h.product(); // barcode 4780000000099, 2 000 so'm

    // F19: a scan while Cheklar is open switches to the sale screen and adds the product
    h.ui.set_kassa_tab(4);
    for c in "4780000000099".chars() {
        h.ui.invoke_scan_char(c.to_string().into());
    }
    h.ui.invoke_scan_flush();
    assert_eq!(h.ui.get_kassa_tab(), 0, "back on Sotuv");
    assert_eq!(h.ui.get_cart_items().row_count(), 1, "the scanned product is in the receipt (toast: {})", h.ui.get_toast_message());

    // F3: the banknote buttons follow the total (2 000 -> the next four notes)
    let labels: Vec<String> = h.ui.get_cash_chip_labels().iter().map(|s| s.to_string()).collect();
    assert_eq!(labels, vec!["5 000", "10 000", "20 000", "50 000"]);
    // a chosen note that is not offered any more is dropped
    h.ui.set_quick_cash(1_000_000);
    h.ui.invoke_select_line(0);
    assert_eq!(h.ui.get_quick_cash(), 0);

    // F10: cash typed, then Karta: the remainder fills itself
    h.ui.invoke_select_pay(0);
    for k in ["1", "0", "0", "0"] {
        h.ui.invoke_pay_key(k.into());
    }
    h.ui.invoke_select_pay(1);
    assert_eq!(h.ui.get_card_input().as_str(), "1000", "2 000 - 1 000 cash");
    assert_eq!(h.ui.get_pay_error().as_str(), "");

    // F4 / F2: the change card's print button with a receipt that does not exist says so instead of crashing
    h.ui.set_done_sale_id("no-such-sale".into());
    h.ui.invoke_reprint_done_receipt();
    assert_eq!(h.ui.get_toast_message().as_str(), "Chek topilmadi");
    assert!(!h.ui.get_toast_sticky());
    reset_pin_guard();
}

#[test]
fn z_close_with_cash_on_delivery_still_out_needs_the_owner_pin() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_pin_guard();
    let h = harness();
    {
        let st = h.state.borrow();
        st.db.create_staff("Dilnoza", ROLE_CASHIER, "2222").expect("staff");
        st.db.set_default_opening_cash(100_000).expect("opening cash");
        let mut f = crate::cafe::features::CafeFeatures::preset("fastfood");
        f.delivery = true;
        f.save(&st.db).expect("features");
    }
    h.sign_in("2222");
    h.ui.invoke_shift_confirm_expected();
    // a "Kuryer oladi" delivery: 5 x 2 000 = 10 000, the courier has not brought the cash yet
    {
        let pid = h.product();
        let st = h.state.borrow();
        let shift = st.db.open_shift_of(&h.staff_id("Dilnoza")).ok().flatten().expect("open shift");
        let delivery = crate::cafe::delivery::DeliveryInfo {
            phone: "90 123 45 67".into(),
            address: "Chilonzor 9".into(),
            payment: crate::cafe::delivery::PAY_COD.into(),
            ..Default::default()
        };
        st.db
            .complete_sale(CheckoutInput { price_list_id: String::new(),
                cafe: Some(crate::cafe::orders::CafeOrderMeta {
                    order_type: "delivery".into(),
                    delivery: Some(delivery),
                    ..Default::default()
                }),
                split: None,
                shift_id: shift.id,
                cashier_name: "Dilnoza".into(),
                payment_method: PaymentMethod::Cash,
                customer_name: String::new(),
                customer_phone: String::new(),
                discount_uzs: 0,
                paid_uzs: 0,
                items: vec![CheckoutItemInput { product_id: pid, sold_as_pack: false, input_qty: 5, marking_code: None, variant_id: None }],
            })
            .expect("delivery sale");
    }
    {
        let mut st = h.state.borrow_mut();
        crate::callbacks::shift_screens::open_z(&h.ui, &mut st);
    }
    assert!(h.ui.get_z_warning().contains("1 ta naqd yetkazma"), "{}", h.ui.get_z_warning());
    for d in ["1", "1", "0", "0", "0", "0"] {
        h.ui.invoke_z_key(d.into());
    }
    assert_eq!(h.ui.get_z_diff_kind(), 1, "the expected cash includes the courier's 10 000");
    // the close asks for the owner's PIN instead of closing
    h.ui.invoke_z_confirm();
    assert!(h.ui.get_z_open());
    assert!(h.ui.get_pin_modal_open());
    assert!(h.ui.get_pin_error().contains("egasining PIN"), "{}", h.ui.get_pin_error());
    // the cashier's own PIN is not enough
    for d in "2222".chars() {
        h.ui.invoke_pin_digit(d.to_string().into());
    }
    h.ui.invoke_pin_submit();
    assert!(h.ui.get_z_open() && h.ui.get_is_authenticated());
    assert!(h.ui.get_pin_error().contains("egasining"), "{}", h.ui.get_pin_error());
    // the owner's PIN closes the shift
    for d in "1111".chars() {
        h.ui.invoke_pin_digit(d.to_string().into());
    }
    h.ui.invoke_pin_submit();
    assert!(!h.ui.get_pin_modal_open());
    assert!(!h.ui.get_z_open());
    assert!(!h.ui.get_is_authenticated());
    let st = h.state.borrow();
    let closed = st.db.list_recent_shifts(5).expect("shifts").remove(0);
    assert_eq!((closed.status.as_str(), closed.actual_cash), ("closed", Some(110_000)));
    assert!(!st.pending_z_owner && st.z_cod_approver.is_none(), "the approval was used by that one close");
    drop(st);
    reset_pin_guard();
}

#[test]
fn held_receipts_keep_dish_notes_and_the_order_type_across_a_restart() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_pin_guard();
    let h = harness();
    {
        let st = h.state.borrow();
        st.db.create_staff("Dilnoza", ROLE_CASHIER, "2222").expect("staff");
        st.db.set_default_opening_cash(100_000).expect("opening cash");
    }
    h.sign_in("2222");
    h.ui.invoke_shift_confirm_expected();
    assert!(h.state.borrow().current_shift().is_some(), "the shift is open");
    {
        let pid = h.product();
        let mut st = h.state.borrow_mut();
        let product = st.db.get_product_by_id(&pid).expect("product");
        let line = |qty: i64, note: &str| CartLine { list_price: Default::default(), product: product.clone(), sold_as_pack: false, qty, marking_code: None, note: note.into(), combo: None, variant_id: None };
        st.carts = vec![vec![line(1, "piyozsiz"), line(2, "")], vec![line(3, "muzsiz")]];
        // the second receipt is a takeaway
        crate::callbacks::cafe::restore_held_order_types(&[(1, "takeaway".to_string())]);
        crate::view::persist_carts(&st);

        // an app restart: everything in memory is gone
        st.reset_carts();
        assert_eq!(crate::callbacks::cafe::held_order_type(1), "");
        crate::view::restore_carts(&mut st);
        let notes: Vec<Vec<(i64, String)>> =
            st.carts.iter().map(|c| c.iter().map(|l| (l.qty, l.note.clone())).collect()).collect();
        assert_eq!(
            notes,
            vec![vec![(1, "piyozsiz".to_string()), (2, String::new())], vec![(3, "muzsiz".to_string())]],
            "each line keeps its own note"
        );
        assert_eq!(crate::callbacks::cafe::held_order_type(0), "", "dine-in stays the default");
        assert_eq!(crate::callbacks::cafe::held_order_type(1), "takeaway", "the receipt keeps its order type");

        st.reset_carts();
        crate::view::persist_carts(&st);
    }
    reset_pin_guard();
}

#[test]
fn held_delivery_receipt_keeps_its_phone_address_and_fee_across_a_restart() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_pin_guard();
    let h = harness();
    {
        let st = h.state.borrow();
        st.db.create_staff("Dilnoza", ROLE_CASHIER, "2222").expect("staff");
        st.db.set_default_opening_cash(100_000).expect("opening cash");
    }
    h.sign_in("2222");
    h.ui.invoke_shift_confirm_expected();
    assert!(h.state.borrow().current_shift().is_some(), "the shift is open");
    {
        let pid = h.product();
        let mut st = h.state.borrow_mut();
        let product = st.db.get_product_by_id(&pid).expect("product");
        let line = |qty: i64| CartLine { list_price: Default::default(), product: product.clone(), sold_as_pack: false, qty, marking_code: None, note: String::new(), combo: None, variant_id: None };
        st.carts = vec![vec![line(1)], vec![line(2)]];
        // the second receipt is a delivery with its details attached
        crate::callbacks::cafe::restore_held_order_types(&[(1, "delivery".to_string())]);
        let info = crate::cafe::delivery::DeliveryInfo {
            phone: "90 123 45 67".into(),
            address: "Chilonzor 9".into(),
            landmark: "Metro".into(),
            note: String::new(),
            fee_uzs: 10_000,
            payment: "cod".into(),
        };
        crate::callbacks::cafe_delivery::restore_held(&[(1, info)]);
        crate::view::persist_carts(&st);

        // an app restart: everything in memory is gone
        st.reset_carts();
        assert_eq!(crate::callbacks::cafe_delivery::held_info(1), None);
        crate::view::restore_carts(&mut st);
        assert_eq!(crate::callbacks::cafe_delivery::held_info(0), None, "the first receipt has no delivery");
        let back = crate::callbacks::cafe_delivery::held_info(1).expect("delivery details restored");
        assert_eq!(
            (back.phone.as_str(), back.address.as_str(), back.landmark.as_str(), back.fee_uzs, back.payment.as_str()),
            ("+998 90 123 45 67", "Chilonzor 9", "Metro", 10_000, "cod")
        );
        assert_eq!(crate::callbacks::cafe::held_order_type(1), "delivery");

        st.reset_carts();
        crate::view::persist_carts(&st);
    }
    reset_pin_guard();
}

/// Billing policy (docs/legal/oferta-billing-draft.md section 4): an expired subscription is a persistent banner,
/// never a block. The license dialog does not pop up, selling stays allowed, and only cloud features (the AI
/// assistant here) answer "subscription lapsed".
#[test]
fn expired_subscription_is_a_banner_and_limits_only_cloud_features() {
    let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    reset_pin_guard();
    let h = harness();
    h.sign_in("1111");
    assert!(h.ui.get_is_authenticated());
    let handle = h.state.borrow().license.clone();
    for st in [license::LicenseState::Expired { customer: "Do'kon".into() }, license::LicenseState::TrialExpired] {
        handle.force_state_for_test(st.clone());
        crate::callbacks::license_refresh_ui(&h.ui, &handle);
        assert_eq!(h.ui.get_license_lapsed_banner().as_str(), license::state::LAPSED_BANNER, "{st:?}");
        assert!(!h.ui.get_license_blocking(), "{st:?} must not block");
        assert!(!h.ui.get_license_modal_open(), "{st:?} must not pop the dialog");
        assert!(handle.snapshot().state.allows_sales());
        assert!(!handle.cloud_allowed());
    }

    // the owner asks the AI assistant: refused as a cloud feature, before any network call
    {
        let mut st = h.state.borrow_mut();
        let owner = st.db.get_staff(crate::db::staff::OWNER_STAFF_ID).ok().flatten();
        st.ombor_actor = owner;
    }
    if h.state.borrow().ombor_owner().is_some() {
        h.ui.set_assistant_draft("Bugun qancha sotdik?".into());
        h.ui.invoke_assistant_send();
        assert_eq!(h.ui.get_assistant_error().as_str(), license::CLOUD_LIMITED_MSG);
        assert!(!h.ui.get_assistant_busy());
    }

    // renewed: the banner goes away
    handle.force_state_for_test(license::LicenseState::Licensed { days_left: 300, customer: "Do'kon".into() });
    crate::callbacks::license_refresh_ui(&h.ui, &handle);
    assert_eq!(h.ui.get_license_lapsed_banner().as_str(), "");
    assert!(handle.cloud_allowed());

    // anti-piracy states still block
    handle.force_state_for_test(license::LicenseState::Invalid("other computer"));
    crate::callbacks::license_refresh_ui(&h.ui, &handle);
    assert!(h.ui.get_license_blocking());
    assert!(!handle.snapshot().state.allows_sales());
    reset_pin_guard();
}
