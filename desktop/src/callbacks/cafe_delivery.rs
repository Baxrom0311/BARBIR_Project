//! Yetkazib berish (o'z kuryerlari) — UI callbacklari: kassadagi "Yetkazish" ma'lumoti oynasi (telefon, manzil,
//! mo'ljal, izoh, narx, to'lov), jamiga yetkazish narxi, "Yetkazmalar" ro'yxati (Yo'lda / Yetkazildi / Bekor) va
//! uning sozlamalari (standart narx, kuryerlar, MXIK). DB va qoidalar: `cafe/delivery.rs`.
//!
//! Kafe: "Buyurtma turi" + "Yetkazib berish" kafe sozlamalari (o'zgarmagan). Do'kon rejimi (masalan, qurilish
//! mollari): biznes profilidagi umumiy `delivery` moduli — chekka "Yetkazish" ma'lumoti biriktiriladi (buyurtma
//! turi tugmasisiz), to'lovda [`shop_checkout_meta`] yetkazish buyurtmasini yuboradi (stol, oshxonasiz).
//! Modul o'chiq bo'lsa hammasi inert: [`fee_at`] 0, [`checkout_info`] `None`, `CafeDelivery.enabled = false`.
use crate::cafe::delivery::{self, DeliveryInfo, DeliverySettings, PAY_COD, PAY_PAID};
use crate::cafe::{CafeFeatures, CafeLineMeta, CafeOrderMeta};
use crate::callbacks::cafe::features;
use crate::*;
use std::collections::HashMap;

const FEE_STEP: i64 = 1_000;

/// Oynada terilayotgan qoralama (matn maydonlari Slint xossalarida).
#[derive(Clone, Debug, Default, PartialEq)]
struct Draft {
    /// 9 ta raqam (+998 siz).
    digits: String,
    fee: i64,
    /// Oxirgi manzil shu telefon uchun allaqachon qo'yildimi (qayta-qayta ustidan yozmaslik uchun).
    autofilled_for: String,
}

thread_local! {
    /// Chek sloti -> biriktirilgan yetkazish ma'lumoti (normallashgan). Chek yopilganda keyingilari suriladi.
    static SLOTS: RefCell<HashMap<usize, DeliveryInfo>> = RefCell::new(HashMap::new());
    static DRAFT: RefCell<Draft> = RefCell::new(Draft::default());
    /// Kuryer tanlash oynasi qaysi yetkazma uchun ochiq.
    static PICK_SALE: RefCell<String> = RefCell::new(String::new());
    /// Boshqa kassaning "kuryer oladi" buyurtmasi: birinchi "Yetkazildi" eslatma ko'rsatadi, ikkinchisi tasdiqlaydi.
    static CONFIRM_SALE: RefCell<String> = RefCell::new(String::new());
}

/// Kafe kassasida ko'rinadigan modul: kafe + "Buyurtma turi" + "Yetkazib berish" (segmentdagi "Yetkazish" tugmasi bilan bir xil).
fn cafe_module_on(f: &CafeFeatures) -> bool {
    delivery::module_on(f) && f.order_types
}

/// Kassada ko'rinadigan modul: kafeda kafe qoidasi, do'konda biznes profilidagi `delivery` moduli.
fn module_on(db: &Database) -> bool {
    let f = features(db);
    if f.is_cafe() {
        cafe_module_on(&f)
    } else {
        delivery::shop_module_on(db)
    }
}

/// Faol chekka biriktirilgan ma'lumot: kafeda chek "Yetkazish" turida bo'lsa; do'konda biriktirilgan bo'lsa (modul yoqiq).
fn active_info(st: &AppState) -> Option<DeliveryInfo> {
    let f = features(&st.db);
    if f.is_cafe() {
        if !cafe_module_on(&f) || crate::callbacks::cafe::order_type_at(st) != "delivery" {
            return None;
        }
    } else if !SLOTS.with(|s| s.borrow().contains_key(&st.active_slot)) || !delivery::shop_module_on(&st.db) {
        // Biriktirilmagan chek: bazaga so'rovsiz (oziq-ovqat do'konida har yangilanishda).
        return None;
    }
    SLOTS.with(|s| s.borrow().get(&st.active_slot).cloned())
}

/// Do'kon rejimi (kafe emas): yetkazish ma'lumoti biriktirilgan chek uchun minimal `delivery` buyurtma meta'si
/// (stol, izoh, xizmat haqi, oshxona yo'q). Biriktirilmagan / modul o'chiq -> `None` (oddiy do'kon sotuvi).
pub(crate) fn shop_checkout_meta(st: &AppState) -> Option<CafeOrderMeta> {
    let info = active_info(st)?;
    let lines = st
        .active_cart()
        .iter()
        .map(|l| CafeLineMeta { product_id: l.product.id.clone(), qty: l.base_qty(), note: String::new(), kitchen_sent_qty: 0 })
        .collect();
    Some(CafeOrderMeta { order_type: "delivery".into(), lines, delivery: Some(info), ..CafeOrderMeta::default() })
}

// ------------------------------------------------------------------ ilgaklar (boshqa modullar chaqiradi)

/// Faol chekning yetkazish narxi (jamiga qo'shiladi). Do'kon / modul o'chiq / boshqa tur / ma'lumotsiz -> 0.
pub(crate) fn fee_at(st: &AppState) -> i64 {
    active_info(st).map_or(0, |d| d.fee_uzs.max(0))
}

/// `CafeOrderMeta.delivery`: faol chekning yetkazish ma'lumoti (`fee_at` bilan bir xil manba).
pub(crate) fn checkout_info(st: &AppState) -> Option<DeliveryInfo> {
    active_info(st)
}

/// "Kuryer oladi" (naqd yetkazganda): kassada qaytim hisoblanmaydi, to'lov aniq naqd.
pub(crate) fn is_cod(st: &AppState) -> bool {
    active_info(st).is_some_and(|d| d.payment == PAY_COD)
}

/// To'lovdan oldin: chek "Yetkazish" turida, lekin telefon / manzil kiritilmagan -> `true` (oyna ochiladi).
pub(crate) fn needs_details(ui: &MainWindow, st: &AppState) -> bool {
    let f = features(&st.db);
    // Do'konda yetkazish ixtiyoriy (ma'lumot biriktirilgan chekkina yetkaziladi): hech qachon to'xtatmaydi.
    if !f.is_cafe() || !cafe_module_on(&f) || crate::callbacks::cafe::order_type_at(st) != "delivery" {
        return false;
    }
    if SLOTS.with(|s| s.borrow().contains_key(&st.active_slot)) {
        return false;
    }
    open_popup(ui, st);
    true
}

/// `refresh_cart_ui` dan: savatdagi "Yetkazish" qatori (telefon · manzil, narx) va ochiq yetkazmalar soni.
pub(crate) fn refresh_ui(ui: &MainWindow, st: &AppState) {
    let g = ui.global::<CafeDelivery>();
    if !g.get_enabled() {
        return;
    }
    g.set_active_count(active_count(&st.db));
    match active_info(st) {
        Some(d) => {
            g.set_attached(true);
            g.set_chip_cod(d.payment == PAY_COD);
            let short = d.phone.strip_prefix("+998 ").unwrap_or(&d.phone).to_string();
            let cod = if d.payment == PAY_COD { " · kuryer oladi" } else { "" };
            g.set_chip_text(format!("{short} · {}{cod}", d.address).into());
            g.set_fee_text(if d.fee_uzs > 0 { format!("+{} so'm", format_uzs(d.fee_uzs)) } else { String::new() }.into());
        }
        None => {
            g.set_attached(false);
            g.set_chip_cod(false);
            g.set_chip_text("".into());
            g.set_fee_text("".into());
        }
    }
}

/// `callbacks/cafe.rs` buyurtma turi "Yetkazish" tanlanganda: ma'lumot hali yo'q bo'lsa oyna darhol ochiladi.
pub(crate) fn on_delivery_chosen(ui: &MainWindow, st: &AppState) {
    if cafe_module_on(&features(&st.db)) && !SLOTS.with(|s| s.borrow().contains_key(&st.active_slot)) {
        open_popup(ui, st);
    }
}

/// Sotuvdan keyin: ochiq yetkazmalar soni yangilanadi (yangi yetkazma ro'yxatda).
pub(crate) fn after_sale(ui: &MainWindow, st: &AppState, sale: &SaleRecord) {
    if sale.cafe.as_ref().is_some_and(|o| o.delivery.is_some()) {
        refresh_active_count(ui, st);
    }
}

/// `callbacks/cafe.rs::forget_slot_notes` dan: chek yopildi. `carts_before > 1` -> keyingi slotlar chapga suriladi.
pub(crate) fn on_slot_closed(slot: usize, carts_before: usize) {
    SLOTS.with(|s| {
        let mut map = s.borrow_mut();
        map.remove(&slot);
        if carts_before > 1 {
            let shifted: HashMap<usize, DeliveryInfo> =
                map.drain().map(|(k, v)| (if k > slot { k - 1 } else { k }, v)).collect();
            *map = shifted;
        }
    });
}

/// `persist_carts` dan: `slot` chekiga biriktirilgan yetkazish ma'lumoti (kutayotgan chek bilan diskka yoziladi,
/// dastur qayta ishga tushganda yo'qolmaydi). Do'konda / biriktirilmagan bo'lsa `None` (fayl o'zgarmaydi).
pub(crate) fn held_info(slot: usize) -> Option<DeliveryInfo> {
    SLOTS.with(|s| s.try_borrow().ok().and_then(|m| m.get(&slot).cloned()))
}

/// `restore_carts` dan: tiklangan cheklarning yetkazish ma'lumoti (tiklangan slot -> ma'lumot). Qayta normallanadi;
/// yaroqsizi (masalan, qo'lda buzilgan fayl) tashlab yuboriladi — to'lovda oyna yana so'raydi.
pub(crate) fn restore_held(items: &[(usize, DeliveryInfo)]) {
    SLOTS.with(|s| {
        let mut map = s.borrow_mut();
        for (slot, info) in items {
            if let Ok(clean) = delivery::normalize(info) {
                map.insert(*slot, clean);
            }
        }
    });
}

/// `callbacks/cafe.rs::forget_all_notes` dan (kirish / smena).
pub(crate) fn forget_all() {
    SLOTS.with(|s| s.borrow_mut().clear());
}

/// `callbacks/cafe.rs::apply_features_to_ui` dan (kafe rejimi). Do'kon rejimini [`apply_state`] boshqaradi
/// (biznes modullari o'zgarganda ham chaqiriladi), shuning uchun bu yerda unga tegilmaydi.
pub(crate) fn apply_features(ui: &MainWindow, f: &CafeFeatures) {
    if !f.is_cafe() {
        return;
    }
    set_enabled(ui, cafe_module_on(f), false);
}

/// `callbacks/biz_modules.rs::apply_to_ui` dan: kafeda kafe qoidasi, do'konda `delivery` moduli.
pub(crate) fn apply_state(ui: &MainWindow, db: &Database) {
    let f = features(db);
    if f.is_cafe() {
        apply_features(ui, &f);
        return;
    }
    let on = delivery::shop_module_on(db);
    set_enabled(ui, on, on);
    if on {
        ui.global::<CafeDelivery>().set_active_count(active_count(db));
    }
}

fn set_enabled(ui: &MainWindow, on: bool, shop_mode: bool) {
    let g = ui.global::<CafeDelivery>();
    g.set_enabled(on);
    g.set_shop_mode(shop_mode);
    if !on {
        g.set_popup_open(false);
        g.set_list_open(false);
        g.set_picker_open(false);
        g.set_attached(false);
        g.set_chip_text("".into());
        g.set_fee_text("".into());
        g.set_active_count(0);
    }
}

fn active_count(db: &Database) -> i32 {
    db.delivery_active_count().ok().and_then(|n| i32::try_from(n).ok()).unwrap_or(0)
}

fn refresh_active_count(ui: &MainWindow, st: &AppState) {
    ui.global::<CafeDelivery>().set_active_count(active_count(&st.db));
}

// ------------------------------------------------------------------ ma'lumot oynasi

/// "90 123 45 67" / "+998 90 123 45 67" -> 9 ta raqam ("" = noma'lum).
fn nine_digits(raw: &str) -> String {
    let d: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if d.len() == 12 && d.starts_with("998") {
        d[3..].to_string()
    } else if d.len() == 9 {
        d
    } else {
        String::new()
    }
}

fn open_popup(ui: &MainWindow, st: &AppState) {
    let g = ui.global::<CafeDelivery>();
    let settings = DeliverySettings::load(&st.db);
    let current = SLOTS.with(|s| s.borrow().get(&st.active_slot).cloned());
    let draft = match &current {
        Some(d) => {
            g.set_address(d.address.clone().into());
            g.set_landmark(d.landmark.clone().into());
            g.set_note(d.note.clone().into());
            g.set_cod(d.payment == PAY_COD);
            let digits = nine_digits(&d.phone);
            Draft { autofilled_for: digits.clone(), digits, fee: d.fee_uzs }
        }
        None => {
            g.set_address("".into());
            g.set_landmark("".into());
            g.set_note("".into());
            g.set_cod(false);
            // Aralash oynada yozilgan mijoz telefoni bo'lsa, o'shandan boshlanadi.
            Draft { digits: nine_digits(&ui.get_customer_phone()), fee: settings.default_fee, autofilled_for: String::new() }
        }
    };
    DRAFT.with(|d| *d.borrow_mut() = draft);
    g.set_attached(current.is_some());
    g.set_popup_error("".into());
    g.set_popup_hint("".into());
    autofill(ui, st);
    render_popup(ui);
    g.set_popup_open(true);
}

/// 9 ta raqam terilganda: shu telefonning oxirgi manzili (manzil bo'sh bo'lsa) qo'yiladi.
fn autofill(ui: &MainWindow, st: &AppState) {
    let digits = DRAFT.with(|d| d.borrow().digits.clone());
    if digits.len() != 9 || DRAFT.with(|d| d.borrow().autofilled_for == digits) {
        return;
    }
    DRAFT.with(|d| d.borrow_mut().autofilled_for = digits.clone());
    let g = ui.global::<CafeDelivery>();
    if !g.get_address().trim().is_empty() {
        return;
    }
    if let Ok(Some((address, landmark))) = st.db.delivery_last_address(&digits) {
        g.set_address(address.into());
        g.set_landmark(landmark.into());
        g.set_popup_hint("Bu mijozning oxirgi manzili qo'yildi".into());
    }
}

fn render_popup(ui: &MainWindow) {
    let g = ui.global::<CafeDelivery>();
    let draft = DRAFT.with(|d| d.borrow().clone());
    g.set_phone_text(crate::callbacks::cafe_loyalty::format_digits(&draft.digits).into());
    g.set_phone_ok(draft.digits.len() == 9);
    g.set_fee_value_text(if draft.fee > 0 { format!("{} so'm", format_uzs(draft.fee)) } else { "bepul".to_string() }.into());
}

/// Narx qadami: `fee + step * 1 000`, 0..=MAX oralig'ida.
fn stepped_fee(fee: i64, step: i32) -> i64 {
    fee.saturating_add(i64::from(step).saturating_mul(FEE_STEP)).clamp(0, delivery::MAX_DELIVERY_FEE)
}

// ------------------------------------------------------------------ ro'yxat

fn status_variant(status: &str) -> i32 {
    match status {
        delivery::ST_ON_WAY => 3,
        delivery::ST_DELIVERED => 0,
        delivery::ST_CANCELLED => 2,
        _ => 1,
    }
}

fn row_of(r: &delivery::DeliveryRow, shop: bool) -> CafeDeliveryRow {
    let d = &r.info;
    let address = if d.landmark.trim().is_empty() { d.address.clone() } else { format!("{} · mo'ljal: {}", d.address, d.landmark) };
    let cod = d.payment == PAY_COD;
    let pay = if cod {
        if r.status == delivery::ST_DELIVERED { "Kuryer topshirdi" } else { "Kuryer oladi" }
    } else {
        "To'langan"
    };
    CafeDeliveryRow {
        sale_id: r.sale_id.clone().into(),
        order_no: if r.order_no > 0 { format!("#{}", r.order_no) } else { "—".to_string() }.into(),
        time_text: crate::callbacks::shift_screens::hhmm(&r.created_at).into(),
        // Boshqa kassada sotilgan: vozvrat (Bekor) o'sha kassada qilinadi.
        phone_text: if r.remote { format!("{} · boshqa kassa", d.phone) } else { d.phone.clone() }.into(),
        address_text: address.into(),
        note_text: d.note.clone().into(),
        total_text: format!("{} so'm", format_uzs(r.total_uzs)).into(),
        pay_text: pay.into(),
        cod,
        status: r.status.clone().into(),
        status_text: if shop { delivery::shop_status_label(&r.status) } else { delivery::status_label(&r.status) }.into(),
        status_variant: status_variant(&r.status),
        courier: r.courier.clone().into(),
        remote: r.remote,
    }
}

fn load_list(ui: &MainWindow, st: &AppState) {
    let g = ui.global::<CafeDelivery>();
    match st.db.delivery_rows(200) {
        Ok(rows) => {
            let open = rows.iter().filter(|r| matches!(r.status.as_str(), delivery::ST_COOKING | delivery::ST_ON_WAY)).count();
            g.set_active_count(i32::try_from(open).unwrap_or(0));
            let shop = !features(&st.db).is_cafe();
            let model: Vec<CafeDeliveryRow> = rows.iter().map(|r| row_of(r, shop)).collect();
            g.set_rows(ModelRc::new(VecModel::from(model)));
        }
        Err(err) => g.set_list_status(err.to_string().into()),
    }
    let settings = DeliverySettings::load(&st.db);
    let couriers: Vec<SharedString> = settings.couriers.iter().map(|c| SharedString::from(c.as_str())).collect();
    g.set_couriers(ModelRc::new(VecModel::from(couriers)));
}

fn load_settings(ui: &MainWindow, st: &AppState) {
    let g = ui.global::<CafeDelivery>();
    let settings = DeliverySettings::load(&st.db);
    g.set_default_fee(i32::try_from(settings.default_fee).unwrap_or(0));
    g.set_mxik(st.db.get_setting(delivery::DELIVERY_MXIK_KEY).ok().flatten().unwrap_or_default().trim().into());
    g.set_new_courier("".into());
    g.set_settings_status("".into());
    g.set_settings_error(false);
}

fn set_settings_status(ui: &MainWindow, text: &str, error: bool) {
    let g = ui.global::<CafeDelivery>();
    g.set_settings_status(text.into());
    g.set_settings_error(error);
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    macro_rules! on {
        ($setter:ident, |$ui:ident, $st:ident $(, $arg:ident)*| $body:block) => {{
            let ui_weak = ui.as_weak();
            let st_rc = Rc::clone(state);
            ui.global::<CafeDelivery>().$setter(move |$($arg),*| {
                let Some($ui) = ui_weak.upgrade() else { return };
                let Ok(mut $st) = st_rc.try_borrow_mut() else { return };
                $st.touch_activity();
                $body
            });
        }};
    }

    on!(on_open, |ui, st| {
        if !module_on(&st.db) {
            return;
        }
        open_popup(&ui, &st);
    });

    on!(on_key, |ui, st, key| {
        DRAFT.with(|d| {
            let next = crate::callbacks::cafe_loyalty::apply_key(&d.borrow().digits, key.as_str());
            d.borrow_mut().digits = next;
        });
        autofill(&ui, &st);
        render_popup(&ui);
    });

    on!(on_fee_step, |ui, st, step| {
        let _ = &mut st;
        DRAFT.with(|d| {
            let next = stepped_fee(d.borrow().fee, step);
            d.borrow_mut().fee = next;
        });
        render_popup(&ui);
    });

    on!(on_fee_default, |ui, st| {
        let fee = DeliverySettings::load(&st.db).default_fee;
        DRAFT.with(|d| d.borrow_mut().fee = fee);
        render_popup(&ui);
    });

    on!(on_save, |ui, st| {
        let g = ui.global::<CafeDelivery>();
        let draft = DRAFT.with(|d| d.borrow().clone());
        let info = DeliveryInfo {
            phone: draft.digits,
            address: g.get_address().to_string(),
            landmark: g.get_landmark().to_string(),
            note: g.get_note().to_string(),
            fee_uzs: draft.fee,
            payment: if g.get_cod() { PAY_COD } else { PAY_PAID }.to_string(),
        };
        let clean = match delivery::normalize(&info) {
            Ok(c) => c,
            Err(err) => {
                g.set_popup_error(err.to_string().into());
                return;
            }
        };
        let slot = st.active_slot;
        SLOTS.with(|s| s.borrow_mut().insert(slot, clean));
        g.set_popup_open(false);
        ui.set_keyboard_open(false);
        refresh_cart_ui(&ui, &st);
    });

    on!(on_remove, |ui, st| {
        let slot = st.active_slot;
        SLOTS.with(|s| s.borrow_mut().remove(&slot));
        ui.global::<CafeDelivery>().set_popup_open(false);
        ui.set_keyboard_open(false);
        refresh_cart_ui(&ui, &st);
    });

    on!(on_close, |ui, st| {
        let _ = &mut st;
        ui.global::<CafeDelivery>().set_popup_open(false);
        ui.set_keyboard_open(false);
    });

    on!(on_open_list, |ui, st| {
        if !module_on(&st.db) {
            return;
        }
        let g = ui.global::<CafeDelivery>();
        g.set_list_status("".into());
        g.set_picker_open(false);
        CONFIRM_SALE.with(|c| c.borrow_mut().clear());
        if !g.get_list_open() {
            g.set_settings_open(false);
            load_settings(&ui, &st);
        }
        load_list(&ui, &st);
        g.set_list_open(true);
    });

    on!(on_on_way, |ui, st, sale_id| {
        let g = ui.global::<CafeDelivery>();
        let couriers = DeliverySettings::load(&st.db).couriers;
        if couriers.is_empty() {
            g.set_list_status("Avval kuryer qo'shing: Sozlamalar > Kuryerlar".into());
            return;
        }
        let title = st
            .db
            .delivery_rows(200)
            .ok()
            .and_then(|rows| rows.into_iter().find(|r| r.sale_id == sale_id.as_str()))
            .map(|r| format!("Kuryer: #{} · {}", r.order_no, r.info.address))
            .unwrap_or_else(|| "Kuryerni tanlang".to_string());
        PICK_SALE.with(|p| *p.borrow_mut() = sale_id.to_string());
        g.set_picker_title(title.into());
        g.set_picker_open(true);
    });

    on!(on_pick_courier, |ui, st, name| {
        let g = ui.global::<CafeDelivery>();
        let sale_id = PICK_SALE.with(|p| p.borrow().clone());
        g.set_picker_open(false);
        match st.db.delivery_set_status(&sale_id, delivery::ST_ON_WAY, name.as_str()) {
            Ok(()) => g.set_list_status(format!("Yo'lda: {}", name.trim()).into()),
            Err(err) => g.set_list_status(err.to_string().into()),
        }
        load_list(&ui, &st);
    });

    on!(on_delivered, |ui, st, sale_id| {
        let g = ui.global::<CafeDelivery>();
        // Boshqa kassada sotilgan "kuryer oladi": naqd pul o'sha kassaning smenasiga tegishli -> avval eslatma.
        let note = st
            .db
            .delivery_rows(200)
            .ok()
            .and_then(|rows| rows.into_iter().find(|r| r.sale_id == sale_id.as_str()))
            .as_ref()
            .and_then(delivery::remote_cod_note);
        let confirmed = CONFIRM_SALE.with(|c| std::mem::take(&mut *c.borrow_mut())) == sale_id.as_str();
        if let Some(note) = note.as_deref().filter(|_| !confirmed) {
            CONFIRM_SALE.with(|c| *c.borrow_mut() = sale_id.to_string());
            let msg = format!("{note}. Tasdiqlash uchun yana \"Yetkazildi\" ni bosing");
            g.set_list_status(msg.as_str().into());
            set_toast(&ui, &mut st, &msg, true);
            return;
        }
        match st.db.delivery_set_status(sale_id.as_str(), delivery::ST_DELIVERED, "") {
            Ok(()) => g.set_list_status(note.map_or_else(|| "Yetkazildi".to_string(), |n| format!("Yetkazildi. {n}")).into()),
            Err(err) => g.set_list_status(err.to_string().into()),
        }
        load_list(&ui, &st);
        // X-hisobot kartasidagi kuryer qatorlari.
        refresh_shift_and_receipts(&ui, &st);
    });

    // Bekor = shu chekning Vozvrati (Ombor PIN, pul qaytadi); vozvrat yetkazmani "Bekor" qiladi.
    {
        let ui_weak = ui.as_weak();
        ui.global::<CafeDelivery>().on_cancel(move |sale_id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let g = ui.global::<CafeDelivery>();
            g.set_list_open(false);
            g.set_picker_open(false);
            ui.invoke_refund_receipt(sale_id);
        });
    }

    on!(on_add_courier, |ui, st| {
        let g = ui.global::<CafeDelivery>();
        // Ro'yxat kassalar orasida sinxronlanadi (cafe_config `courier`).
        if let Err(err) = st.db.delivery_add_courier(g.get_new_courier().as_str()) {
            set_settings_status(&ui, &err.to_string(), true);
            return;
        }
        g.set_new_courier("".into());
        set_settings_status(&ui, "Kuryer qo'shildi", false);
        load_list(&ui, &st);
    });

    on!(on_remove_courier, |ui, st, name| {
        match st.db.delivery_remove_courier(name.as_str()) {
            Ok(()) => set_settings_status(&ui, "Kuryer o'chirildi", false),
            Err(err) => set_settings_status(&ui, &err.to_string(), true),
        }
        load_list(&ui, &st);
    });

    on!(on_save_settings, |ui, st| {
        let g = ui.global::<CafeDelivery>();
        // MXIK: mahsulot MXIK'i bilan bir xil tekshiruv (17 ta raqam yoki bo'sh).
        let mxik = match crate::db::product_tax::ProductTax::parse(g.get_mxik().as_str(), "", "") {
            Ok(t) => t.mxik,
            Err(err) => {
                set_settings_status(&ui, &err.to_string(), true);
                return;
            }
        };
        let mut s = DeliverySettings::load(&st.db);
        s.default_fee = i64::from(g.get_default_fee());
        let res = s.save(&st.db).and_then(|_| st.db.set_setting(delivery::DELIVERY_MXIK_KEY, &mxik));
        match res {
            Ok(()) => {
                ui.set_keyboard_open(false);
                set_settings_status(&ui, "Saqlandi", false);
            }
            Err(err) => set_settings_status(&ui, &err.to_string(), true),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nine_digits_accepts_local_and_full_numbers() {
        assert_eq!(nine_digits("+998 90 123 45 67"), "901234567");
        assert_eq!(nine_digits("90 123 45 67"), "901234567");
        assert_eq!(nine_digits("123"), "");
        assert_eq!(nine_digits(""), "");
    }

    #[test]
    fn fee_steps_stay_in_range() {
        assert_eq!(stepped_fee(0, -1), 0);
        assert_eq!(stepped_fee(9_000, 1), 10_000);
        assert_eq!(stepped_fee(delivery::MAX_DELIVERY_FEE, 1), delivery::MAX_DELIVERY_FEE);
        assert_eq!(stepped_fee(5_000, -2), 3_000);
    }

    #[test]
    fn closing_a_slot_shifts_the_attached_deliveries() {
        forget_all();
        let d = |a: &str| DeliveryInfo { address: a.into(), ..DeliveryInfo::default() };
        SLOTS.with(|s| {
            let mut m = s.borrow_mut();
            m.insert(0, d("A"));
            m.insert(1, d("B"));
            m.insert(2, d("C"));
        });
        on_slot_closed(1, 3);
        let get = |i: usize| SLOTS.with(|s| s.borrow().get(&i).map(|x| x.address.clone()));
        assert_eq!(get(0), Some("A".into()));
        assert_eq!(get(1), Some("C".into()));
        assert_eq!(get(2), None);
        on_slot_closed(0, 1);
        assert_eq!(get(0), None);
        forget_all();
    }

    #[test]
    fn grocery_shop_with_nothing_attached_stays_inert() {
        forget_all();
        assert_eq!(held_info(0), None);
    }

    #[test]
    fn status_colours() {
        assert_eq!(status_variant(delivery::ST_COOKING), 1);
        assert_eq!(status_variant(delivery::ST_ON_WAY), 3);
        assert_eq!(status_variant(delivery::ST_DELIVERED), 0);
        assert_eq!(status_variant(delivery::ST_CANCELLED), 2);
    }
}
