//! Kafe / fast-food rejimi (V2) — UI callbacklari: menyu plitkalari, buyurtma turi, taom izohlari,
//! bugungi buyurtmalar, oshxona cheki va "Biznes turi va modullar".
//!
//! Do'kon rejimida (`business_type == "shop"`, standart) bu yerdagi hamma ilgaklar inert: xizmat haqi 0,
//! `checkout_meta` -> `None`, `stockless` -> `false` (bazaga so'rov ham yuborilmaydi).
#![allow(unused_imports)]
use crate::cafe::{CafeFeatures, CafeLineMeta, CafeOrderLine, CafeOrderMeta, CafeOrderRecord};
use crate::*;
use std::collections::HashMap;

const DINE_IN: &str = "dine_in";
const TAKEAWAY: &str = "takeaway";
const DELIVERY: &str = "delivery";
const NOTE_MAX_CHARS: usize = 80;
const ALL_CATEGORIES: &str = "";
const PALETTE: [&str; 8] = ["#F97316", "#10B981", "#3B82F6", "#EF4444", "#A855F7", "#EAB308", "#14B8A6", "#EC4899"];

/// Kassa tomonidagi kafe holati (faqat UI oqimida ishlatiladi).
#[derive(Default)]
struct CafeCart {
    /// Chek sloti -> tanlangan buyurtma turi (yo'q = dine_in). Har chekning o'z turi: kutayotgan chekka o'tilganda
    /// xizmat haqi, chek va oshxona yorlig'i shu chekning turiga qarab. Chek yopilganda keyingilari suriladi.
    order_types: HashMap<usize, String>,
    /// Oxirgi ma'lum faol slot (`refresh_cart_side` / slot almashganda yangilanadi): slot bermaydigan eski
    /// chaqiruvlar ([`service_charge`], [`set_dine_in`]) uchun.
    active_slot: usize,
    /// Tanlangan kategoriya ("" = hammasi).
    category: String,
    /// Izoh oynasi qaysi qator uchun ochiq: (chek sloti, qator indeksi, mahsulot id). Izohning o'zi savat qatorida
    /// (`CartLine::note`) — bir taomning ikki qatori turli izoh oladi.
    note_line: Option<(usize, usize, String)>,
    /// Oxirgi o'qilgan menyu (kategoriya almashganda bazaga qayta murojaat qilinmaydi).
    tiles: Vec<TileCache>,
}

#[derive(Clone)]
struct TileCache {
    product_id: String,
    name: String,
    category: String,
    price: i64,
    tint: slint::Color,
    unavailable: bool,
    /// Stop-list yorlig'i ("TUGADI" / "xomashyo tugadi"); "" = sotuvda.
    stop_text: &'static str,
}

thread_local! {
    static CART: RefCell<CafeCart> = RefCell::new(CafeCart::default());
    static FEATURES: RefCell<Option<(u64, CafeFeatures)>> = RefCell::new(None);
    static DRAFT: RefCell<Option<CafeFeatures>> = RefCell::new(None);
    /// UI ga oxirgi qo'llangan sozlamalar versiyasi (boshqa kassa / bulutdan kelgan o'zgarishni timer sezadi).
    static APPLIED_VERSION: std::cell::Cell<u64> = std::cell::Cell::new(0);
}

// ------------------------------------------------------------------ ilgaklar (boshqa modullar chaqiradi)

/// Joriy sozlamalar (versiya o'zgarmaguncha keshdan).
pub(crate) fn features(db: &Database) -> CafeFeatures {
    let ver = CafeFeatures::version();
    FEATURES.with(|cell| {
        let mut cell = cell.borrow_mut();
        if let Some((v, f)) = cell.as_ref() {
            if *v == ver {
                return f.clone();
            }
        }
        let f = CafeFeatures::load(db);
        *cell = Some((ver, f.clone()));
        f
    })
}

fn forget_features_cache() {
    FEATURES.with(|cell| *cell.borrow_mut() = None);
}

/// Taom qoldiqsiz sotiladimi (`track_stock = 0` va "Qoldiqsiz taomlar" moduli yoqilgan). Do'konda doim `false`.
pub(crate) fn stockless(db: &Database, product_id: &str) -> bool {
    let f = features(db);
    if !f.is_cafe() || !f.sell_without_stock {
        return false;
    }
    db.with_conn(|conn| {
        let v: i64 = conn.query_row(
            "SELECT track_stock FROM products WHERE id = ?1",
            rusqlite::params![product_id],
            |r| r.get(0),
        )?;
        Ok(v)
    })
    .map(|v| v == 0)
    .unwrap_or(false)
}

/// `slot` chekining buyurtma turi (modul o'chiq bo'lsa doim "Shu yerda").
fn current_order_type(f: &CafeFeatures, slot: usize) -> String {
    if !f.order_types {
        return DINE_IN.to_string();
    }
    let t = CART.with(|c| c.borrow().order_types.get(&slot).cloned().unwrap_or_default());
    resolve_order_type(f, &t).to_string()
}

/// Faol chekning amaldagi buyurtma turi (`dine_in` | `takeaway` | `delivery`; modul o'chiq -> `dine_in`).
pub(crate) fn order_type_at(st: &AppState) -> String {
    current_order_type(&features(&st.db), st.active_slot)
}

/// Saqlangan tur -> amaldagi tur: yetkazish moduli o'chiq bo'lsa "delivery" ham, noma'lum ham "Shu yerda".
fn resolve_order_type(f: &CafeFeatures, stored: &str) -> &'static str {
    match stored {
        TAKEAWAY => TAKEAWAY,
        DELIVERY if f.delivery => DELIVERY,
        _ => DINE_IN,
    }
}

/// `slot` chekining turini yozadi ("Shu yerda" = standart, yozuv o'chadi).
fn set_slot_order_type(slot: usize, kind: &str) {
    CART.with(|c| {
        let mut c = c.borrow_mut();
        if kind == DINE_IN || kind.is_empty() {
            c.order_types.remove(&slot);
        } else {
            c.order_types.insert(slot, kind.to_string());
        }
    });
}

/// `persist_carts` dan: `slot` chekining xotiradagi buyurtma turi, xom holda ("" = Shu yerda; do'konda doim "",
/// shuning uchun kutayotgan chek fayli o'zgarmaydi). O'qishda [`resolve_order_type`] qo'llanadi.
pub(crate) fn held_order_type(slot: usize) -> String {
    CART.with(|c| c.try_borrow().ok().and_then(|c| c.order_types.get(&slot).cloned()).unwrap_or_default())
}

/// `restore_carts` dan (dastur qayta ishga tushgach / kirishda): tiklangan cheklarning buyurtma turlari
/// (tiklangan slot -> tur). Faqat "Olib ketish" / "Yetkazish" yoziladi, noma'lum qiymat e'tiborsiz.
pub(crate) fn restore_held_order_types(types: &[(usize, String)]) {
    for (slot, kind) in types {
        match kind.as_str() {
            TAKEAWAY => set_slot_order_type(*slot, TAKEAWAY),
            DELIVERY => set_slot_order_type(*slot, DELIVERY),
            _ => {}
        }
    }
}

fn remember_active_slot(slot: usize) {
    CART.with(|c| c.borrow_mut().active_slot = slot);
}

fn last_active_slot() -> usize {
    CART.with(|c| c.borrow().active_slot)
}

/// Xizmat haqi (chegirmadan keyingi summadan) oxirgi ma'lum faol chek turi bo'yicha. Do'konda 0.
/// Imkon bo'lsa [`service_charge_at`] ni chaqiring (slot aniq).
pub(crate) fn service_charge(db: &Database, after_discount: i64) -> i64 {
    service_charge_at(db, last_active_slot(), after_discount)
}

/// `slot` chekining xizmat haqi (uning buyurtma turi bo'yicha). Do'konda 0.
pub(crate) fn service_charge_at(db: &Database, slot: usize, after_discount: i64) -> i64 {
    let f = features(db);
    if !f.is_cafe() || after_discount <= 0 {
        return 0;
    }
    let ot = current_order_type(&f, slot);
    f.service_charge_for(after_discount, &ot).max(0)
}

/// Chek sloti almashganda (`on_select_cart_slot`): shu chekning buyurtma turi ekranga chiqadi.
pub(crate) fn on_slot_switched(ui: &MainWindow, st: &AppState) {
    remember_active_slot(st.active_slot);
    let f = features(&st.db);
    if !f.is_cafe() {
        return;
    }
    ui.global::<CafeState>().set_order_type(current_order_type(&f, st.active_slot).into());
}

/// `CheckoutInput.cafe`: kafe rejimida buyurtma turi, izohlar va xizmat haqi; do'konda `None`.
pub(crate) fn checkout_meta(st: &AppState, after_discount: i64) -> Option<CafeOrderMeta> {
    let f = features(&st.db);
    if !f.is_cafe() {
        // Do'kon: yetkazish ma'lumoti biriktirilgan chek (`delivery` moduli) — minimal yetkazish buyurtmasi; aks holda None.
        return crate::callbacks::cafe_delivery::shop_checkout_meta(st);
    }
    let slot = st.active_slot;
    let lines = st
        .active_cart()
        .iter()
        .map(|l| CafeLineMeta {
            product_id: l.product.id.clone(),
            qty: l.base_qty(),
            note: if f.item_notes { l.note.clone() } else { String::new() },
            kitchen_sent_qty: 0,
        })
        .collect();
    let mut meta = CafeOrderMeta {
        order_type: current_order_type(&f, slot),
        table_label: String::new(),
        note: String::new(),
        service_charge_uzs: service_charge_at(&st.db, slot, after_discount),
        lines,
        open_order_id: String::new(),
        combos: crate::callbacks::cafe_combos::checkout_combos(st, &f),
        // Bonus (keshbek): checkout.rs `cafe_loyalty::checkout_use` bilan to'ldiradi (sarflangan summa shu yerda ma'lum).
        loyalty: None,
        // Yetkazish: "Yetkazish" turidagi chekning telefon / manzil / narxi (modul o'chiq yoki boshqa tur -> None).
        delivery: crate::callbacks::cafe_delivery::checkout_info(st),
        // Hisobni bo'lish: `cafe_tables::fill_checkout_meta` to'ldiradi (ajratilgan chek), aks holda bo'sh.
        open_order_take: Vec::new(),
    };
    // Stollar (2-bosqich): stol nomi, oshxonaga oldin yuborilgan miqdorlar, ochiq buyurtma id. Modul o'chiq -> o'zgarmaydi.
    crate::callbacks::cafe_tables::fill_checkout_meta(st, &mut meta);
    Some(meta)
}

/// `cart_logic::add_matched_product_to_cart` dan: skaner / oddiy plitka qaysi qatorga qo'shilishi qoidasi.
/// Do'kon -> `None` (avvalgi qoida: shu mahsulotning birinchi qatori). Kafe -> `Some(variant mahsulotlari)`: faqat
/// izohsiz, ostida variantlari yo'q oddiy qatorga qo'shiladi ([`crate::cart_logic::plain_merge_target`]).
pub(crate) fn plain_merge_modifiers(db: &Database) -> Option<std::collections::HashSet<String>> {
    let f = features(db);
    if !f.is_cafe() {
        return None;
    }
    Some(crate::callbacks::cafe_modifiers::cart_modifier_ids(db, &f))
}

/// Stollar (2-bosqich): stol buyurtmasi doim "Shu yerda" (xizmat haqi shunga qarab hisoblanadi). Faol chekka
/// (oxirgi ma'lum faol slot) yoziladi; darhol keyin keladigan `refresh_cart_ui` slotni yana tasdiqlaydi.
pub(crate) fn set_dine_in(ui: &MainWindow) {
    set_slot_order_type(last_active_slot(), DINE_IN);
    ui.global::<CafeState>().set_order_type(DINE_IN.into());
}

/// Izoh oynasi "Saqlash": `target` = oyna ochilgandagi (slot, qator, mahsulot). O'sha chek hali faol va qator hali
/// o'sha mahsulot bo'lsa izoh shu QATORGA yoziladi (bo'sh matn = izoh o'chadi). `false` = qator topilmadi.
fn set_line_note(carts: &mut [Vec<CartLine>], active_slot: usize, target: &(usize, usize, String), text: String) -> bool {
    let (slot, idx, pid) = target;
    if *slot != active_slot {
        return false;
    }
    match carts.get_mut(*slot).and_then(|c| c.get_mut(*idx)) {
        Some(line) if &line.product.id == pid => {
            line.note = text;
            true
        }
        _ => false,
    }
}

/// `refresh_cart_ui` oxirida: qatorlar izohlari, "Taomlar" / "Xizmat haqi" qatorlari. Do'konda hech narsa qilmaydi.
pub(crate) fn refresh_cart_side(ui: &MainWindow, st: &AppState, after_discount: i64) {
    remember_active_slot(st.active_slot);
    let f = features(&st.db);
    let g = ui.global::<CafeState>();
    if !f.is_cafe() {
        if !g.get_service_text().is_empty() {
            g.set_service_text("".into());
        }
        return;
    }
    let slot = st.active_slot;
    // Izoh qatorning o'zida: o'chirilgan qator izohi o'zi bilan ketadi.
    let notes: Vec<SharedString> = st.active_cart().iter().map(|l| SharedString::from(l.note.as_str())).collect();
    g.set_line_notes(ModelRc::new(VecModel::from(notes)));
    crate::callbacks::cafe_modifiers::refresh_line_flags(ui, st, &f);
    // Faol chekning o'z buyurtma turi (slot almashgan, chek sotilib keyingisi faol bo'lgan bo'lishi mumkin).
    let kind = current_order_type(&f, slot);
    if g.get_order_type().as_str() != kind {
        g.set_order_type(kind.into());
    }
    let service = service_charge_at(&st.db, slot, after_discount);
    g.set_subtotal_text(format!("{} so'm", format_uzs(after_discount)).into());
    g.set_service_label(format!("Xizmat haqi {}%", f.service_charge_pct).into());
    g.set_service_text(if service > 0 { format!("{} so'm", format_uzs(service)) } else { String::new() }.into());
    // Stollar (2-bosqich): stolga bog'langan savat bazaga saqlanadi. Modul o'chiq -> hech narsa.
    crate::callbacks::cafe_tables::on_cart_refreshed(ui, st);
}

/// Chek sloti yopilganda slot bo'yicha xaritani (buyurtma turlari) moslaydi: shu slot yozuvi o'chadi.
/// `slot_removed` bo'lsa (bir nechta chek bor edi, slot ro'yxatdan olib tashlandi) keyingi slotlar bittaga chapga
/// suriladi; aks holda yagona chek faqat tozalangan, boshqa slotlar joyida qoladi.
fn drop_slot_entry<V>(map: &mut HashMap<usize, V>, slot: usize, slot_removed: bool) {
    map.remove(&slot);
    if slot_removed {
        let shifted: HashMap<usize, V> = map.drain().map(|(k, v)| (if k > slot { k - 1 } else { k }, v)).collect();
        *map = shifted;
    }
}

/// Chek sloti yopiladigan HAR yo'lda chaqiriladi (sotuv, "Chekni bekor qilish", savatni tozalash), slot olib
/// tashlanishidan OLDIN: `carts_before` = o'sha paytdagi cheklar soni (`AppState::finish_active_cart` qoidasi:
/// > 1 bo'lsa slot o'chiriladi, aks holda tozalanadi). Faqat xotiradagi buyurtma turlari (taom izohlari savat
/// qatorida, chek bilan o'zi ketadi) — do'konda ular yo'q, inert.
pub(crate) fn forget_slot_notes(slot: usize, carts_before: usize) {
    CART.with(|c| {
        let mut c = c.borrow_mut();
        drop_slot_entry(&mut c.order_types, slot, carts_before > 1);
        c.note_line = None;
    });
    crate::callbacks::cafe_tables::on_slot_closed(slot, carts_before);
    crate::callbacks::cafe_loyalty::on_slot_closed(slot, carts_before);
    crate::callbacks::cafe_delivery::on_slot_closed(slot, carts_before);
    crate::callbacks::wholesale::on_slot_closed(slot, carts_before);
}

/// Hamma cheklar yangidan boshlanganda (`AppState::reset_carts`: kirish / smena): eski turlar qolmaydi.
pub(crate) fn forget_all_notes() {
    CART.with(|c| {
        let mut c = c.borrow_mut();
        c.order_types.clear();
        c.active_slot = 0;
        c.note_line = None;
    });
    crate::callbacks::cafe_tables::forget_all();
    crate::callbacks::cafe_loyalty::forget_all();
    crate::callbacks::cafe_delivery::forget_all();
    crate::callbacks::wholesale::forget_all();
}

/// Ekrandagi chekning kafe qatorlari: [buyurtma, buyurtma turi, xizmat haqi nomi, xizmat haqi summasi] —
/// hardware/printer.rs dagi bosma chek bilan bir xil. Kafe ma'lumoti yo'q (do'kon, vozvrat) -> hammasi "".
fn receipt_cafe_texts(sale: &SaleRecord) -> [String; 4] {
    let Some(order) = sale.cafe.as_ref() else { return Default::default() };
    let service = order.service_charge_uzs;
    let (label, amount) = if service > 0 {
        (
            crate::cafe::service_charge_label(service, sale.subtotal_uzs - sale.discount_uzs),
            format!("{} so'm", format_uzs(service)),
        )
    } else {
        (String::new(), String::new())
    };
    // Yetkazish: narxi turi yonida ("YETKAZIB BERISH · +10 000 so'm"), bosma chekda o'z qatori bor.
    let kind = match order.delivery.as_ref().filter(|d| d.fee_uzs > 0) {
        Some(d) => format!("{} · +{} so'm", crate::cafe::order_type_label(&order.order_type), format_uzs(d.fee_uzs)),
        None => crate::cafe::order_type_label(&order.order_type).to_string(),
    };
    [format!("BUYURTMA #{}", order.order_no), kind, label, amount]
}

/// `populate_receipt_preview` (sotuv cheki) va `populate_shift_report_preview` (`None`) chaqiradi.
pub(crate) fn fill_receipt_preview(ui: &MainWindow, sale: Option<&SaleRecord>) {
    let [order, kind, label, amount] = sale.map(receipt_cafe_texts).unwrap_or_default();
    let g = ui.global::<CafeState>();
    g.set_receipt_order(order.into());
    g.set_receipt_order_type(kind.into());
    g.set_receipt_service_label(label.into());
    g.set_receipt_service_text(amount.into());
}

/// "Cheklar" panelidagi chek: (raqamga qo'shimcha " · Buyurtma #N", xizmat haqi summasi). Do'konda ("", "").
pub(crate) fn receipt_detail_extras(sale: &SaleRecord) -> (String, String) {
    let Some(order) = sale.cafe.as_ref() else { return (String::new(), String::new()) };
    let service = if order.service_charge_uzs > 0 { format!("{} so'm", format_uzs(order.service_charge_uzs)) } else { String::new() };
    (format!(" · Buyurtma #{}", order.order_no), service)
}

/// Muvaffaqiyatli sotuvdan keyin (`finish_active_cart` dan so'ng): izohlarni tozalaydi, buyurtma raqamini ko'rsatadi
/// va oshxona chekini fon oqimida chop etadi. Printer xatosi sotuvni bekor qilmaydi — faqat ogohlantirish.
/// Sotilgan chekning turi `finish_active_cart` dan OLDIN [`forget_slot_notes`] bilan olib tashlangan (checkout.rs);
/// taom izohlari savat qatorlarida, chek bilan birga ketgan.
pub(crate) fn after_sale(ui: &MainWindow, st: &AppState, sale: &SaleRecord) {
    let f = features(&st.db);
    if !f.is_cafe() {
        return;
    }
    // Sotilgan chekning turi `forget_slot_notes` da o'chgan (keyingilari surilgan). Navbatdagi (kutayotgan) chek faol
    // bo'lishi mumkin: uning izohlari, O'Z buyurtma turi va shunga ko'ra xizmat haqi (refresh_cart_side yozadi).
    refresh_cart_ui(ui, st);
    refresh_menu(ui, st);
    crate::callbacks::cafe_tables::after_sale(ui, st);

    let Some(order) = sale.cafe.clone() else { return };
    if f.order_numbers {
        ui.set_done_receipt(
            format!(
                "Buyurtma #{} · {} · {}",
                order.order_no,
                crate::cafe::order_type_label(&order.order_type),
                ui.get_done_receipt()
            )
            .into(),
        );
    }
    // Oshxona bo'limlari oddiy oshxona printerisiz ham chop etadi.
    if !f.kitchen_printer && !crate::cafe::kitchen::stations_on(&st.db, &f) {
        return;
    }
    spawn_kitchen_print(ui, st.db.clone(), f, order, st.actor_name(), false);
}

fn spawn_kitchen_print(ui: &MainWindow, db: Database, f: CafeFeatures, order: CafeOrderRecord, cashier: String, announce_ok: bool) {
    let ui_weak = ui.as_weak();
    std::thread::spawn(move || {
        // Bloklaydi va kitchen_status ni o'zi yozadi.
        let res = crate::cafe::kitchen::print_kitchen_ticket(&db, &f, &order, &cashier);
        let printed = res.sent_to_hardware;
        let order_no = order.order_no;
        let msg = if res.sent_to_hardware {
            if !announce_ok {
                None
            } else {
                Some((false, format!("Buyurtma #{} oshxonaga chop etildi", order.order_no)))
            }
        } else if !crate::cafe::kitchen::has_kitchen_lines(&order) {
            // Faqat ichimliklar (yoki stolda hammasi oldin yuborilgan): oshxona cheki kerak emas.
            if announce_ok { Some((false, "Bu buyurtmada oshxonaga taom yo'q".to_string())) } else { None }
        } else {
            Some((true, format!("Oshxona cheki chiqmadi (#{}): {}. Sotuv saqlandi.", order.order_no, res.message)))
        };
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let g = ui.global::<CafeState>();
            if printed {
                g.set_kitchen_error("".into());
            }
            if let Some((is_err, text)) = msg {
                if is_err {
                    // Qizil belgi keyingi muvaffaqiyatli oshxona chekigacha turadi (toast tez yo'qoladi).
                    g.set_kitchen_error(format!("Oshxona printeri: xato (#{order_no})").into());
                }
                ui.set_toast_is_error(is_err);
                ui.set_toast_message(text.clone().into());
                if is_err && ui.get_receipt_print_state() == 1 {
                    // Mijoz cheki chop etilmoqda: uning holat xabari bu ogohlantirishni bosib ketadi -> keyin qayta.
                    reshow_after_receipt_print(ui.as_weak(), text, 25);
                }
            }
            if ui.global::<CafeState>().get_orders_open() {
                ui.global::<CafeState>().invoke_open_orders();
            }
        });
    });
}

/// "Bugungi buyurtmalar > Qayta chop": BUTUN buyurtma (oldin yuborilgan stol bosqichlari ham) "QAYTA CHOP" belgisi
/// bilan. `kitchen_status` hech qachon "printed" dan pastga tushmaydi va "skipped" yozilmaydi.
fn spawn_kitchen_reprint(ui: &MainWindow, db: Database, f: CafeFeatures, order: CafeOrderRecord, cashier: String) {
    let ui_weak = ui.as_weak();
    std::thread::spawn(move || {
        let res = crate::cafe::kitchen::reprint_kitchen_ticket(&db, &f, &order, &cashier);
        let printed = res.sent_to_hardware;
        let order_no = order.order_no;
        let (is_err, text) = if printed {
            (false, format!("Buyurtma #{order_no} oshxonaga qayta chop etildi"))
        } else if !crate::cafe::kitchen::has_reprint_lines(&order) {
            (false, "Bu buyurtmada oshxonaga taom yo'q".to_string())
        } else {
            (true, format!("Oshxona cheki chiqmadi (#{order_no}): {}", res.message))
        };
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let g = ui.global::<CafeState>();
            if printed {
                g.set_kitchen_error("".into());
            } else if is_err {
                g.set_kitchen_error(format!("Oshxona printeri: xato (#{order_no})").into());
            }
            ui.set_toast_is_error(is_err);
            ui.set_toast_message(text.into());
            if g.get_orders_open() {
                g.invoke_open_orders();
            }
        });
    });
}

/// Mijoz cheki chop etilayotganda (`receipt_print_state == 1`) oshxona ogohlantirishini chek holat xabaridan
/// KEYIN qayta ko'rsatadi (har 400 ms tekshiradi, `tries` marta, ~10 s dan oshmaydi).
pub(crate) fn reshow_after_receipt_print(ui_weak: slint::Weak<MainWindow>, text: String, tries: u32) {
    slint::Timer::single_shot(Duration::from_millis(400), move || {
        let Some(ui) = ui_weak.upgrade() else { return };
        if ui.get_receipt_print_state() == 1 && tries > 0 {
            reshow_after_receipt_print(ui.as_weak(), text, tries - 1);
            return;
        }
        ui.set_toast_is_error(true);
        ui.set_toast_message(text.into());
    });
}

// ------------------------------------------------------------------ menyu

fn parse_hex(s: &str) -> Option<slint::Color> {
    let h = s.trim().strip_prefix('#')?;
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some(slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

fn palette(i: usize) -> slint::Color {
    parse_hex(PALETTE[i % PALETTE.len()]).unwrap_or_else(|| slint::Color::from_rgb_u8(0x10, 0xB9, 0x81))
}

/// Menyu bazadan qayta o'qiladi va UI ga yoziladi.
fn refresh_menu(ui: &MainWindow, st: &AppState) {
    let f = features(&st.db);
    if !f.is_cafe() {
        return;
    }
    let tiles = match st.db.cafe_menu() {
        Ok(t) => t,
        Err(err) => {
            tracing::warn!(error = %err, "Kafe menyusini o'qib bo'lmadi");
            Vec::new()
        }
    };
    let stops = crate::callbacks::cafe_stop::stopped_map(&st.db);
    let mut cats: Vec<String> = Vec::new();
    let cache: Vec<TileCache> = tiles
        .into_iter()
        .map(|t| {
            let ci = match cats.iter().position(|c| c == &t.category) {
                Some(i) => i,
                None => {
                    cats.push(t.category.clone());
                    cats.len() - 1
                }
            };
            let no_stock_needed = !t.track_stock && f.sell_without_stock;
            let stop_text = stops.get(&t.product_id).map_or("", |r| r.label());
            TileCache {
                tint: parse_hex(&t.tile_color).unwrap_or_else(|| palette(ci)),
                unavailable: !stop_text.is_empty() || (!no_stock_needed && t.stock_qty <= 0),
                stop_text,
                product_id: t.product_id,
                name: t.name,
                category: t.category,
                price: t.sale_price,
            }
        })
        .collect();
    CART.with(|c| {
        let mut c = c.borrow_mut();
        if !c.category.is_empty() && !cats.contains(&c.category) {
            c.category = ALL_CATEGORIES.to_string();
        }
        c.tiles = cache;
    });
    render_menu(ui, &cats);
}

/// Keshdagi menyuni tanlangan kategoriya bo'yicha ko'rsatadi.
fn render_menu(ui: &MainWindow, cats: &[String]) {
    let (selected, tiles) = CART.with(|c| {
        let c = c.borrow();
        (c.category.clone(), c.tiles.clone())
    });
    let mut rows = vec![CafeCategoryRow {
        name: ALL_CATEGORIES.into(),
        label: "Hammasi".into(),
        active: selected.is_empty(),
        tint: slint::Color::from_rgb_u8(0x8B, 0x97, 0xA8),
    }];
    rows.extend(cats.iter().enumerate().map(|(i, name)| CafeCategoryRow {
        name: name.clone().into(),
        label: if name.trim().is_empty() { "Boshqa".into() } else { name.clone().into() },
        active: &selected == name,
        tint: palette(i),
    }));
    let tile_rows: Vec<CafeTileRow> = tiles
        .iter()
        .filter(|t| selected.is_empty() || t.category == selected)
        .map(|t| CafeTileRow {
            product_id: t.product_id.clone().into(),
            name: t.name.clone().into(),
            price_text: format!("{} so'm", format_uzs(t.price)).into(),
            tint: t.tint,
            unavailable: t.unavailable,
            stop_text: t.stop_text.into(),
        })
        .collect();
    let g = ui.global::<CafeState>();
    g.set_categories(ModelRc::new(VecModel::from(rows)));
    g.set_tiles(ModelRc::new(VecModel::from(tile_rows)));
}

fn cached_categories() -> Vec<String> {
    CART.with(|c| {
        let mut cats: Vec<String> = Vec::new();
        for t in &c.borrow().tiles {
            if !cats.contains(&t.category) {
                cats.push(t.category.clone());
            }
        }
        cats
    })
}

fn apply_features_to_ui(ui: &MainWindow, f: &CafeFeatures) {
    let cafe = f.is_cafe();
    let g = ui.global::<CafeState>();
    g.set_active(cafe);
    g.set_menu_grid(cafe && f.menu_grid);
    g.set_order_types(cafe && f.order_types);
    g.set_delivery(cafe && f.order_types && f.delivery);
    g.set_item_notes(cafe && f.item_notes);
    g.set_order_numbers(cafe && f.order_numbers);
    let stop_on = cafe && f.stop_list;
    g.set_stop_list_enabled(stop_on);
    if !stop_on {
        g.set_stop_mode(false);
    }
    if !cafe {
        g.set_service_text("".into());
        g.set_line_notes(ModelRc::new(VecModel::from(Vec::<SharedString>::new())));
    }
    if !cafe || (!f.kitchen_printer && !f.kitchen_stations) {
        g.set_kitchen_error("".into());
    }
    crate::callbacks::cafe_tables::apply_features(ui, f);
    crate::callbacks::cafe_screens::apply_features(ui, f);
    crate::callbacks::cafe_loyalty::apply_features(ui, f);
    crate::callbacks::cafe_delivery::apply_features(ui, f);
}

/// 250 ms status timeridan: sozlamalar boshqa kassa / bulutdan (`features::apply_remote`) yoki shu kassada
/// o'zgargan bo'lsa (versiya oshgan), UI, menyu va savat (xizmat haqi) yangilanadi. O'zgarmasa — faqat bitta atomik o'qish.
pub(crate) fn on_timer_tick(ui: &MainWindow, st: &AppState) {
    let ver = CafeFeatures::version();
    if APPLIED_VERSION.with(|v| v.get()) == ver {
        return;
    }
    reapply_features(ui, st);
}

/// UI, menyu va savatni versiyadan qat'i nazar qayta qo'llaydi: pull tranzaksiyasi commit bo'lgandan keyin
/// `sync::remote_refresh` chaqiradi (versiya commitdan oldin oshadi, timer eski holatni o'qib qolgan bo'lishi mumkin).
pub(crate) fn reapply_features(ui: &MainWindow, st: &AppState) {
    APPLIED_VERSION.with(|v| v.set(CafeFeatures::version()));
    let f = features(&st.db);
    apply_features_to_ui(ui, &f);
    refresh_menu(ui, st);
    refresh_cart_ui(ui, st);
}

fn mark_features_applied() {
    APPLIED_VERSION.with(|v| v.set(CafeFeatures::version()));
}

// ------------------------------------------------------------------ bugungi buyurtmalar

fn status_view(status: &str) -> (&'static str, i32) {
    match status {
        "printed" => ("Chiqdi", 0),
        "failed" => ("Xato", 2),
        "skipped" => ("Kerak emas", 3),
        _ => ("Kutilmoqda", 1),
    }
}

pub(crate) fn refresh_orders(ui: &MainWindow, st: &AppState) {
    let g = ui.global::<CafeState>();
    match st.db.cafe_orders_today(200) {
        Ok(list) => {
            let rows: Vec<CafeOrderRow> = list
                .into_iter()
                .map(|o| {
                    let total = st.db.get_sale_with_items(&o.sale_id).ok().flatten().map(|s| s.total_uzs).unwrap_or(0);
                    let lines = o
                        .lines
                        .iter()
                        .map(|l| format!("{}× {}", l.qty, l.name))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let (status_text, variant) = status_view(&o.kitchen_status);
                    CafeOrderRow {
                        sale_id: o.sale_id.clone().into(),
                        order_no: format!("#{}", o.order_no).into(),
                        time_text: format_tashkent_time(&o.created_at, true).into(),
                        type_text: crate::cafe::order_type_label(&o.order_type).into(),
                        lines_text: lines.into(),
                        total_text: format!("{} so'm", format_uzs(total)).into(),
                        status_text: status_text.into(),
                        status_variant: variant,
                        prep: st.db.cafe_prep_order_status(&o.id).map(|s| s.code()).unwrap_or(0),
                    }
                })
                .collect();
            g.set_orders_status("".into());
            g.set_orders(ModelRc::new(VecModel::from(rows)));
        }
        Err(err) => g.set_orders_status(format!("Buyurtmalarni o'qib bo'lmadi: {err}").into()),
    }
}

// ------------------------------------------------------------------ sozlash (biznes turi va modullar)

struct ModuleDef {
    key: &'static str,
    title: &'static str,
    detail: &'static str,
    soon: bool,
}

const MODULES: [ModuleDef; 21] = [
    ModuleDef { key: "menu_grid", title: "Menyu tugmalari", detail: "Kassada taomlar plitka ko'rinishida", soon: false },
    ModuleDef { key: "order_numbers", title: "Buyurtma raqami", detail: "Har kuni 1 dan, chekda katta", soon: false },
    ModuleDef { key: "order_types", title: "Shu yerda / Olib ketish", detail: "Buyurtma turi tanlovi", soon: false },
    ModuleDef { key: "delivery", title: "Yetkazib berish", detail: "Buyurtma turiga \"Yetkazish\" qo'shiladi", soon: false },
    ModuleDef { key: "item_notes", title: "Taomga izoh", detail: "piyozsiz, achchiq, sousiz...", soon: false },
    ModuleDef { key: "kitchen_printer", title: "Oshxona printeri", detail: "Oshpazga narxsiz chek", soon: false },
    ModuleDef { key: "sell_without_stock", title: "Qoldiqsiz taomlar", detail: "Taomlar ombor qoldig'isiz sotiladi", soon: false },
    ModuleDef { key: "modifiers", title: "Modifikatorlar", detail: "Katta / kichik, qo'shimchalar", soon: false },
    ModuleDef { key: "tables", title: "Stollar va zal", detail: "Stol bo'yicha ochiq buyurtma, oshxonaga bosqichma-bosqich", soon: false },
    ModuleDef { key: "waiter_app", title: "Ofitsiant telefoni", detail: "Buyurtma telefondan (Wi-Fi, stollar bilan)", soon: false },
    ModuleDef { key: "recipes", title: "Texnik karta", detail: "Retsept bo'yicha xomashyo ayirish", soon: false },
    ModuleDef { key: "stop_list", title: "Stop-list", detail: "Tugagan taom sotilmaydi (kassa va telefonda)", soon: false },
    ModuleDef { key: "stop_auto", title: "Stop-list: avto stop", detail: "Texnik karta xomashyosi tugasa taom o'zi \"xomashyo tugadi\"", soon: false },
    ModuleDef { key: "stop_daily_reset", title: "Stop-list: har kuni tozalash", detail: "Qo'lda qo'yilgan \"TUGADI\" ertasi kuni o'chadi", soon: false },
    ModuleDef { key: "combos", title: "Kombo to'plamlar", detail: "Burger + kartoshka + ichimlik bitta narxda", soon: false },
    ModuleDef { key: "kitchen_stations", title: "Oshxona bo'limlari", detail: "Har bo'lim o'z printeriga (gril, bar...)", soon: false },
    ModuleDef { key: "kds", title: "Oshxona ekrani", detail: "Planshetda buyurtmalar, oshpaz \"Tayyor\" bosadi", soon: false },
    ModuleDef { key: "order_board", title: "\"Buyurtma tayyor\" ekrani", detail: "Televizorda tayyor buyurtma raqamlari", soon: false },
    ModuleDef { key: "loyalty", title: "Bonus (keshbek)", detail: "Telefon raqami bo'yicha bonus yig'ish va to'lash", soon: false },
    ModuleDef { key: "qr_menu", title: "QR menyu", detail: "Mehmon stoldagi QR orqali menyuni telefonda ko'radi", soon: false },
    ModuleDef { key: "qr_call", title: "QR: ofitsiantni chaqirish", detail: "Stol QR'idan \"Ofitsiantni chaqirish\" / \"Hisobni so'rash\"", soon: false },
];

fn module_on(f: &CafeFeatures, key: &str) -> bool {
    match key {
        "menu_grid" => f.menu_grid,
        "order_numbers" => f.order_numbers,
        "order_types" => f.order_types,
        "delivery" => f.delivery,
        "item_notes" => f.item_notes,
        "kitchen_printer" => f.kitchen_printer,
        "sell_without_stock" => f.sell_without_stock,
        "modifiers" => f.modifiers,
        "tables" => f.tables,
        "waiter_app" => f.waiter_app,
        "recipes" => f.recipes,
        "stop_list" => f.stop_list,
        "stop_auto" => !f.stop_auto_off,
        "stop_daily_reset" => !f.stop_keep_overnight,
        "combos" => f.combos,
        "kitchen_stations" => f.kitchen_stations,
        "kds" => f.kds,
        "order_board" => f.order_board,
        "loyalty" => f.loyalty,
        "qr_menu" => f.qr_menu,
        "qr_call" => f.qr_call,
        _ => false,
    }
}

fn render_draft(ui: &MainWindow, f: &CafeFeatures) {
    let g = ui.global::<CafeState>();
    g.set_business_type(f.business_type.clone().into());
    let rows: Vec<CafeModuleRow> = MODULES
        .iter()
        .map(|m| CafeModuleRow {
            key: m.key.into(),
            title: m.title.into(),
            detail: m.detail.into(),
            on: !m.soon && module_on(f, m.key),
            soon: m.soon,
        })
        .collect();
    g.set_modules(ModelRc::new(VecModel::from(rows)));
    crate::callbacks::cafe_stations::set_module_on(ui, f.kitchen_stations);
    crate::callbacks::cafe_screens::render_draft(ui, f);
    crate::callbacks::cafe_loyalty::render_draft(ui, f);
    crate::callbacks::cafe_qr_menu::render_draft(ui, f);
}

/// Fiskal "Xizmat haqi" qatorining MXIK kodi saqlanadigan sozlama (`fiscal/queue.rs::SERVICE_MXIK_KEY` bilan bir xil).
const SERVICE_MXIK_SETTING: &str = "cafe_service_mxik";

/// Saqlangan sozlamalarni sozlash oynasiga yuklaydi.
fn load_setup(ui: &MainWindow, db: &Database) {
    let f = features(db);
    let g = ui.global::<CafeState>();
    g.set_kitchen_printer(f.kitchen_printer_name.clone().into());
    g.set_kitchen_copies(f.kitchen_copies.clamp(1, 3) as i32);
    g.set_kitchen_printer_language(if f.kitchen_tspl() { "tspl" } else { "" }.into());
    g.set_service_pct(f.service_charge_pct.min(30) as i32);
    g.set_service_dine_in_only(f.service_charge_dine_in_only);
    // Fiskal chekdagi "Xizmat haqi" qatorining MXIK kodi (`fiscal/queue.rs`). Standart kod yo'q.
    let service_mxik = match db.get_setting(SERVICE_MXIK_SETTING) {
        Ok(v) => v.unwrap_or_default(),
        Err(err) => {
            tracing::warn!(error = %err, "xizmat haqi MXIK sozlamasini o'qib bo'lmadi");
            String::new()
        }
    };
    g.set_service_mxik(service_mxik.trim().into());
    g.set_setup_status("".into());
    g.set_setup_status_error(false);
    render_draft(ui, &f);
    crate::callbacks::cafe_screens::load_urls(ui, db);
    crate::callbacks::cafe_qr_menu::load(ui, db, &f);
    DRAFT.with(|d| *d.borrow_mut() = Some(f));
    // Biznes turi va umumiy modullar (oziq-ovqat, kiyim, qurilish ...): o'z qoralamasi, SAQLASH bilan birga yoziladi.
    crate::callbacks::biz_modules::load_draft(ui, db);
}

fn draft() -> CafeFeatures {
    DRAFT.with(|d| d.borrow().clone()).unwrap_or_default()
}

fn set_setup_status(ui: &MainWindow, msg: &str, is_error: bool) {
    let g = ui.global::<CafeState>();
    g.set_setup_status_error(is_error);
    g.set_setup_status(msg.into());
}

/// Ekrandagi printer / nusxa / xizmat haqi maydonlarini qoralamaga yozadi.
fn draft_with_fields(ui: &MainWindow) -> CafeFeatures {
    let g = ui.global::<CafeState>();
    let mut f = draft();
    f.kitchen_printer_name = g.get_kitchen_printer().trim().to_string();
    f.kitchen_copies = g.get_kitchen_copies().clamp(1, 3) as u32;
    f.kitchen_printer_language = if g.get_kitchen_printer_language().trim() == "tspl" { "tspl" } else { "" }.to_string();
    f.service_charge_pct = g.get_service_pct().clamp(0, 30) as u32;
    f.service_charge_dine_in_only = g.get_service_dine_in_only();
    crate::callbacks::cafe_loyalty::read_fields(ui, &mut f);
    f
}

fn sample_kitchen_order() -> CafeOrderRecord {
    let now = crate::db::now_iso();
    CafeOrderRecord {
        id: "test".into(),
        sale_id: "test".into(),
        order_no: 0,
        order_day: now.chars().take(10).collect(),
        order_type: TAKEAWAY.into(),
        table_label: String::new(),
        note: "Test chek".into(),
        service_charge_uzs: 0,
        kitchen_status: "pending".into(),
        created_at: now,
        lines: vec![
            CafeOrderLine { product_id: "test-1".into(), name: "Lavash (test)".into(), qty: 2, note: "piyozsiz".into(), to_kitchen: true, kitchen_sent_qty: 0, components: Vec::new() },
            CafeOrderLine { product_id: "test-2".into(), name: "Hot-dog (test)".into(), qty: 1, note: String::new(), to_kitchen: true, kitchen_sent_qty: 0, components: Vec::new() },
        ],
        loyalty: None,
        delivery: None,
    }
}

// ------------------------------------------------------------------ ro'yxatdan o'tkazish

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    {
        let st = state.borrow();
        mark_features_applied();
        let f = features(&st.db);
        apply_features_to_ui(ui, &f);
        // Birinchi ishga tushish: sozlama hali yo'q -> egasiga bir marta taklif qilinadi ("Keyinroq" = do'kon).
        let missing = match st.db.get_setting("cafe_features") {
            Ok(None) => true,
            Ok(Some(s)) => s.trim().is_empty(),
            Err(_) => false,
        };
        if missing {
            load_setup(ui, &st.db);
        }
        ui.global::<CafeState>().set_first_run(missing);
        refresh_menu(ui, &st);
    }

    macro_rules! on {
        ($setter:ident, |$ui:ident, $st:ident $(, $arg:ident)*| $body:block) => {{
            let ui_weak = ui.as_weak();
            let st_rc = Rc::clone(state);
            ui.global::<CafeState>().$setter(move |$($arg),*| {
                let Some($ui) = ui_weak.upgrade() else { return };
                let Ok(mut $st) = st_rc.try_borrow_mut() else { return };
                $st.touch_activity();
                $body
            });
        }};
    }

    // Menyu ekrani ochilganda (init) chaqiriladi. Boshqa joyda holat band bo'lsa, keyingi aylanishda qayta urinadi.
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.global::<CafeState>().on_reload_menu(move || {
            let ui_weak = ui_weak.clone();
            let st_rc = Rc::clone(&st_rc);
            slint::Timer::single_shot(Duration::from_millis(0), move || {
                let Some(ui) = ui_weak.upgrade() else { return };
                let Ok(st) = st_rc.try_borrow() else { return };
                refresh_menu(&ui, &st);
                refresh_cart_side(&ui, &st, {
                    let subtotal = st.subtotal();
                    subtotal - parse_i64_digits(&ui.get_discount_input()).clamp(0, subtotal)
                });
            });
        });
    }

    on!(on_select_category, |ui, st, name| {
        let _ = &mut st;
        CART.with(|c| c.borrow_mut().category = name.to_string());
        render_menu(&ui, &cached_categories());
    });

    // Plitka = mavjud "savatga qo'shish" yo'li (skaner / qidiruv bilan bir xil qoidalar).
    on!(on_tile_clicked, |ui, st, product_id| {
        if !license::current_state(&st.db).allows_sales() {
            ui.set_license_modal_open(true);
            set_toast(&ui, &mut st, "Litsenziya kerak — savdo vaqtincha bloklangan", true);
            return;
        }
        let product = match st.db.get_product_by_id(&product_id) {
            Ok(p) if p.is_active => p,
            _ => {
                set_toast(&ui, &mut st, "Taom topilmadi yoki o'chirilgan", true);
                return;
            }
        };
        // Stop-list: "TUGADI" taom qo'shilmaydi (do'kon / modul o'chiq -> None, so'rovsiz).
        if let Some(msg) = crate::callbacks::cafe_stop::blocked(&st.db, &product.id, &product.name) {
            set_toast(&ui, &mut st, &msg, true);
            return;
        }
        // Kombo: tarkib tanlash oynasi yoki standart tarkib bilan qo'shiladi (do'kon / modul o'chiq -> false).
        if crate::callbacks::cafe_combos::on_tile(&ui, &mut st, &product) {
            return;
        }
        // Modifikatorli taom: avval variant tanlash oynasi (do'kon / modul o'chiq -> false).
        if crate::callbacks::cafe_modifiers::open_popup_if_needed(&ui, &mut st, &product) {
            return;
        }
        add_matched_product_to_cart(
            &ui,
            &mut st,
            crate::db::products::ScanMatch { product, matched_pack_barcode: false },
            None,
        );
    });

    on!(on_set_order_type, |ui, st, kind| {
        let kind = match kind.as_str() {
            TAKEAWAY => TAKEAWAY,
            DELIVERY => DELIVERY,
            _ => DINE_IN,
        };
        set_slot_order_type(st.active_slot, kind);
        remember_active_slot(st.active_slot);
        ui.global::<CafeState>().set_order_type(kind.into());
        // Xizmat haqi "faqat Shu yerda" bo'lishi mumkin: jami qayta hisoblanadi.
        refresh_cart_ui(&ui, &st);
        // Yetkazish: telefon / manzil hali kiritilmagan bo'lsa oyna ochiladi (modul o'chiq -> hech narsa).
        if kind == DELIVERY {
            crate::callbacks::cafe_delivery::on_delivery_chosen(&ui, &st);
        }
    });

    on!(on_open_note, |ui, st, idx| {
        let Some(i) = usize::try_from(idx).ok() else { return };
        let Some(line) = st.active_cart().get(i).cloned() else { return };
        let slot = st.active_slot;
        CART.with(|c| c.borrow_mut().note_line = Some((slot, i, line.product.id.clone())));
        let g = ui.global::<CafeState>();
        g.set_note_title(line.product.name.into());
        g.set_note_text(line.note.into());
        g.set_note_open(true);
    });

    on!(on_note_chip, |ui, st, chip| {
        let _ = &mut st;
        let g = ui.global::<CafeState>();
        let chip = chip.trim().to_string();
        let mut parts: Vec<String> = g
            .get_note_text()
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect();
        if let Some(pos) = parts.iter().position(|p| p.eq_ignore_ascii_case(&chip)) {
            parts.remove(pos);
        } else {
            parts.push(chip);
        }
        g.set_note_text(parts.join(", ").into());
    });

    on!(on_save_note, |ui, st| {
        let g = ui.global::<CafeState>();
        let text: String = g.get_note_text().trim().chars().take(NOTE_MAX_CHARS).collect();
        let target = CART.with(|c| c.borrow_mut().note_line.take());
        if let Some(target) = target {
            let slot = st.active_slot;
            if !set_line_note(&mut st.carts, slot, &target, text) {
                // Oyna ochiq turganda savat o'zgargan (qator o'chirilgan / telefon qo'shgan): izoh boshqa taomga tushmaydi.
                set_toast(&ui, &mut st, "Savat o'zgardi — izohni qayta yozing", true);
            }
        }
        g.set_note_open(false);
        ui.set_keyboard_open(false);
        refresh_cart_ui(&ui, &st);
    });

    on!(on_cancel_note, |ui, st| {
        let _ = &mut st;
        CART.with(|c| c.borrow_mut().note_line = None);
        ui.global::<CafeState>().set_note_open(false);
        ui.set_keyboard_open(false);
    });

    on!(on_open_orders, |ui, st| {
        refresh_orders(&ui, &st);
        ui.global::<CafeState>().set_orders_open(true);
    });

    on!(on_reprint_kitchen, |ui, st, sale_id| {
        let f = features(&st.db);
        if !crate::cafe::kitchen::printing_configured(&st.db, &f) {
            set_toast(&ui, &mut st, "Oshxona printeri sozlanmagan (Ombor > Sozlamalar > Biznes turi)", true);
            return;
        }
        match st.db.cafe_order_by_sale(&sale_id) {
            Ok(Some(order)) => {
                set_toast(&ui, &mut st, &format!("Buyurtma #{} oshxonaga yuborilmoqda...", order.order_no), false);
                let cashier = st.actor_name();
                spawn_kitchen_reprint(&ui, st.db.clone(), f, order, cashier);
            }
            Ok(None) => set_toast(&ui, &mut st, "Buyurtma topilmadi", true),
            Err(err) => set_toast(&ui, &mut st, &format!("Buyurtmani o'qib bo'lmadi: {err}"), true),
        }
    });

    on!(on_open_setup, |ui, st| {
        load_setup(&ui, &st.db);
        ui.global::<CafeState>().set_setup_open(true);
    });

    on!(on_choose_preset, |ui, st, kind| {
        let _ = &mut st;
        let kind = match kind.as_str() {
            "fastfood" => "fastfood",
            "cafe" => "cafe",
            _ => "shop",
        };
        // Printer nomi va nusxa soni presetda ham saqlanib qoladi.
        let typed = draft_with_fields(&ui);
        let mut f = CafeFeatures::preset(kind);
        f.kitchen_printer_name = typed.kitchen_printer_name;
        f.kitchen_printer_language = typed.kitchen_printer_language;
        f.kitchen_copies = typed.kitchen_copies;
        let g = ui.global::<CafeState>();
        g.set_service_pct(f.service_charge_pct.min(30) as i32);
        g.set_service_dine_in_only(f.service_charge_dine_in_only);
        render_draft(&ui, &f);
        DRAFT.with(|d| *d.borrow_mut() = Some(f));
        set_setup_status(&ui, "", false);
    });

    on!(on_toggle_module, |ui, st, key| {
        let _ = &mut st;
        let mut f = draft_with_fields(&ui);
        if !f.is_cafe() {
            set_setup_status(&ui, "Avval biznes turini tanlang: Fast-food yoki Kafe", true);
            return;
        }
        match key.as_str() {
            "menu_grid" => f.menu_grid = !f.menu_grid,
            "order_numbers" => f.order_numbers = !f.order_numbers,
            "order_types" => {
                f.order_types = !f.order_types;
                if !f.order_types {
                    f.delivery = false;
                }
            }
            "delivery" => {
                f.delivery = !f.delivery;
                if f.delivery {
                    f.order_types = true;
                }
            }
            "item_notes" => f.item_notes = !f.item_notes,
            "kitchen_printer" => f.kitchen_printer = !f.kitchen_printer,
            "sell_without_stock" => f.sell_without_stock = !f.sell_without_stock,
            "modifiers" => f.modifiers = !f.modifiers,
            "recipes" => f.recipes = !f.recipes,
            "tables" => f.tables = !f.tables,
            "waiter_app" => f.waiter_app = !f.waiter_app,
            "stop_list" => f.stop_list = !f.stop_list,
            "stop_auto" => f.stop_auto_off = !f.stop_auto_off,
            "stop_daily_reset" => f.stop_keep_overnight = !f.stop_keep_overnight,
            "combos" => f.combos = !f.combos,
            "kitchen_stations" => f.kitchen_stations = !f.kitchen_stations,
            "kds" => f.kds = !f.kds,
            "order_board" => f.order_board = !f.order_board,
            "loyalty" => f.loyalty = !f.loyalty,
            "qr_menu" => {
                f.qr_menu = !f.qr_menu;
                if !f.qr_menu {
                    f.qr_call = false; // guest calls ride on the QR menu page
                }
                crate::callbacks::cafe_qr_menu::on_module_toggled(&ui, &st.db, &f);
            }
            "qr_call" => {
                f.qr_call = !f.qr_call;
                if f.qr_call && !f.qr_menu {
                    f.qr_menu = true;
                    crate::callbacks::cafe_qr_menu::on_module_toggled(&ui, &st.db, &f);
                }
            }
            _ => return, // 2-bosqich modullari hozircha o'zgarmaydi
        }
        render_draft(&ui, &f);
        DRAFT.with(|d| *d.borrow_mut() = Some(f));
        set_setup_status(&ui, "", false);
    });

    on!(on_save_setup, |ui, st| {
        let f = draft_with_fields(&ui);
        if f.is_cafe() && f.kitchen_printer && f.kitchen_printer_name.is_empty() {
            set_setup_status(&ui, "Oshxona printerining nomini kiriting yoki ro'yxatdan tanlang", true);
            return;
        }
        // Xizmat haqi MXIK: faqat xizmat haqi yoqilgan kafe/fast-food rejimida (maydon shunda ko'rinadi). Mahsulot
        // MXIK'i bilan bir xil tekshiruv (17 ta raqam yoki bo'sh). Do'konda sozlamaga tegilmaydi.
        if f.is_cafe() && f.service_charge_pct > 0 {
            let typed = ui.global::<CafeState>().get_service_mxik();
            let mxik = match crate::db::product_tax::ProductTax::parse(typed.as_str(), "", "") {
                Ok(t) => t.mxik,
                Err(err) => {
                    set_setup_status(&ui, &err.to_string(), true);
                    return;
                }
            };
            if let Err(err) = st.db.set_setting(SERVICE_MXIK_SETTING, &mxik) {
                set_setup_status(&ui, &err.to_string(), true);
                return;
            }
        }
        if let Err(msg) = crate::callbacks::biz_modules::validate_draft() {
            set_setup_status(&ui, &msg, true);
            return;
        }
        match f.save(&st.db) {
            Ok(()) => {
                forget_features_cache();
                mark_features_applied();
                let saved = features(&st.db);
                apply_features_to_ui(&ui, &saved);
                // Umumiy modullar (biznes turi bilan): kafe sozlamalaridan keyin, tur ular bilan moslashtiriladi.
                if let Err(msg) = crate::callbacks::biz_modules::save_draft(&ui, &st.db) {
                    set_setup_status(&ui, &format!("Modullarni saqlab bo'lmadi: {msg}"), true);
                    return;
                }
                let g = ui.global::<CafeState>();
                g.set_first_run(false);
                g.set_setup_open(false);
                ui.set_keyboard_open(false);
                refresh_menu(&ui, &st);
                refresh_cart_ui(&ui, &st);
                let label = crate::callbacks::biz_modules::type_title(
                    ui.global::<Modules>().get_business_type().as_str(),
                );
                set_toast(&ui, &mut st, &format!("Saqlandi: {label} rejimi"), false);
            }
            Err(msg) => set_setup_status(&ui, &msg, true),
        }
    });

    on!(on_setup_later, |ui, st| {
        // "Keyinroq" = do'kon. Sozlama yozilgach taklif boshqa chiqmaydi.
        if let Err(msg) = CafeFeatures::default().save(&st.db) {
            tracing::warn!(error = %msg, "Biznes turini saqlab bo'lmadi");
        }
        forget_features_cache();
        mark_features_applied();
        let f = features(&st.db);
        apply_features_to_ui(&ui, &f);
        let g = ui.global::<CafeState>();
        g.set_first_run(false);
        g.set_setup_open(false);
        ui.set_keyboard_open(false);
    });

    on!(on_test_kitchen, |ui, st| {
        let name = ui.global::<CafeState>().get_kitchen_printer().trim().to_string();
        if name.is_empty() {
            set_setup_status(&ui, "Avval oshxona printerini tanlang", true);
            return;
        }
        let store = st
            .db
            .get_setting("store_name")
            .ok()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Bari Biz!".to_string());
        // Haqiqiy oshxona cheki bilan bir xil: ekranda tanlangan OSHXONA printeri tili (TSPL / ESC/POS; mijoz cheki
        // printerining tili emas) va doim nomli printer navbati orqali (USB-direct yo'li mijoz cheki printeriga yozardi).
        let tspl = ui.global::<CafeState>().get_kitchen_printer_language().trim() == "tspl";
        let bytes =
            crate::cafe::kitchen::kitchen_ticket_bytes_lang(&st.db, &store, &sample_kitchen_order(), "Test", 1, tspl);
        set_setup_status(&ui, &format!("Oshxona test cheki yuborilmoqda ({name})..."), false);
        let ui_weak = ui.as_weak();
        std::thread::spawn(move || {
            let res = crate::hardware::printer::send_raw_to_named_printer(&name, &bytes);
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_weak.upgrade() {
                    if res.sent_to_hardware {
                        set_setup_status(&ui, "Oshxona test cheki chiqarildi", false);
                    } else {
                        set_setup_status(&ui, "Printer ulanmagan yoki nomi noto'g'ri — chek chiqmadi", true);
                    }
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    type Slots = HashMap<usize, String>;

    fn slots(entries: &[(usize, &str)]) -> Slots {
        entries.iter().map(|(slot, v)| (*slot, v.to_string())).collect()
    }

    fn at(n: &Slots, slot: usize) -> Option<&str> {
        n.get(&slot).map(String::as_str)
    }

    #[test]
    fn closing_a_held_receipt_shifts_the_entries_of_the_later_ones() {
        // Three receipts; the middle one (slot 1) is cancelled / sold -> slot 2 becomes slot 1.
        let mut n = slots(&[(0, "takeaway"), (1, "delivery"), (2, "dine_in")]);
        drop_slot_entry(&mut n, 1, true);
        assert_eq!(at(&n, 0), Some("takeaway"));
        assert_eq!(at(&n, 1), Some("dine_in"), "the next receipt keeps ITS entry, not the cancelled one");
        assert_eq!(at(&n, 2), None);

        // The only receipt is cleared in place: its entry goes, nothing shifts.
        let mut n = slots(&[(0, "takeaway")]);
        drop_slot_entry(&mut n, 0, false);
        assert!(n.is_empty());

        // Last slot removed: earlier slots untouched.
        let mut n = slots(&[(0, "takeaway"), (1, "delivery")]);
        drop_slot_entry(&mut n, 1, true);
        assert_eq!((at(&n, 0), at(&n, 1)), (Some("takeaway"), None));
    }

    fn dish(id: &str) -> CartLine {
        CartLine { list_price: Default::default(),
            product: Product {
                id: id.into(),
                name: format!("Taom {id}"),
                barcode: format!("bc-{id}"),
                pack_barcode: None,
                category: "Taomlar".into(),
                pack_qty: 1,
                stock_qty: 10,
                min_stock_qty: 0,
                cost_price: 10_000,
                sale_price: 20_000,
                pack_sale_price: None,
                is_marked: false,
                is_active: true,
                created_at: String::new(),
                updated_at: String::new(),
                sku: "1".into(),
                is_weighed: false,
                unit: "dona".into(),
                min_qty: 0,
                max_qty: 0,
            },
            sold_as_pack: false,
            qty: 1,
            marking_code: None,
            note: String::new(),
            combo: None,
            variant_id: None,
        }
    }

    #[test]
    fn a_note_belongs_to_one_cart_line_not_to_the_product() {
        // Two lines of the same dish: one "piyozsiz", one plain.
        let mut carts = vec![vec![dish("lavash"), dish("lavash")]];
        assert!(set_line_note(&mut carts, 0, &(0, 0, "lavash".to_string()), "piyozsiz".into()));
        let notes: Vec<&str> = carts[0].iter().map(|l| l.note.as_str()).collect();
        assert_eq!(notes, ["piyozsiz", ""], "the second lavash keeps no note");

        // Removing the first line takes its note with it; the remaining line stays plain.
        carts[0].remove(0);
        assert_eq!(carts[0][0].note, "");

        // The line under the dialog changed meanwhile (other product / other receipt / gone): nothing is written.
        let mut carts = vec![vec![dish("burger")], vec![dish("lavash")]];
        assert!(!set_line_note(&mut carts, 0, &(0, 0, "lavash".to_string()), "achchiq".into()));
        assert!(!set_line_note(&mut carts, 0, &(1, 0, "lavash".to_string()), "achchiq".into()), "not the active receipt");
        assert!(!set_line_note(&mut carts, 0, &(0, 5, "burger".to_string()), "achchiq".into()));
        assert!(carts.iter().flatten().all(|l| l.note.is_empty()));

        // An empty text clears the note.
        let mut carts = vec![vec![dish("lavash")]];
        assert!(set_line_note(&mut carts, 0, &(0, 0, "lavash".to_string()), "sousiz".into()));
        assert!(set_line_note(&mut carts, 0, &(0, 0, "lavash".to_string()), String::new()));
        assert!(carts[0][0].is_plain());
    }

    #[test]
    fn slot_hooks_forget_the_open_note_dialog_target() {
        CART.with(|c| c.borrow_mut().note_line = Some((0, 1, "lavash".into())));
        forget_slot_notes(0, 3);
        CART.with(|c| assert!(c.borrow().note_line.is_none()));
        CART.with(|c| c.borrow_mut().note_line = Some((0, 1, "lavash".into())));
        forget_all_notes();
        CART.with(|c| assert!(c.borrow().note_line.is_none()));
    }

    #[test]
    fn order_type_is_per_receipt_slot_and_shifts_when_a_receipt_closes() {
        let mut f = CafeFeatures::preset("fastfood");
        f.delivery = true;
        forget_all_notes();
        set_slot_order_type(0, TAKEAWAY);
        set_slot_order_type(2, DELIVERY);
        let types = |f: &CafeFeatures| (0..3).map(|s| current_order_type(f, s)).collect::<Vec<_>>();
        assert_eq!(types(&f), [TAKEAWAY, DINE_IN, DELIVERY], "each held receipt keeps its own type");

        // Held receipt 1 sold / cancelled: receipt 2 becomes 1 and keeps ITS type.
        forget_slot_notes(1, 3);
        assert_eq!(types(&f), [TAKEAWAY, DELIVERY, DINE_IN]);
        // The last held receipt closed: earlier ones untouched.
        forget_slot_notes(1, 2);
        assert_eq!(types(&f), [TAKEAWAY, DINE_IN, DINE_IN]);
        // The only receipt cleared in place: its type goes back to "Shu yerda".
        forget_slot_notes(0, 1);
        assert_eq!(types(&f), [DINE_IN, DINE_IN, DINE_IN]);

        // Module switches still win over the stored choice.
        set_slot_order_type(0, DELIVERY);
        f.delivery = false;
        assert_eq!(current_order_type(&f, 0), DINE_IN, "delivery off");
        set_slot_order_type(0, TAKEAWAY);
        f.order_types = false;
        assert_eq!(current_order_type(&f, 0), DINE_IN, "order types off");
        set_slot_order_type(0, DINE_IN);
        CART.with(|c| assert!(c.borrow().order_types.is_empty(), "dine-in is the default, not stored"));

        set_slot_order_type(1, TAKEAWAY);
        forget_all_notes();
        CART.with(|c| assert!(c.borrow().order_types.is_empty(), "a new session starts with no types"));
    }

    fn sale(cafe: Option<CafeOrderRecord>) -> SaleRecord {
        SaleRecord {
            exchange_id: None,
            id: "s1".into(), receipt_number: 7, shift_id: String::new(), cashier_name: "k".into(),
            payment_method: crate::db::sales::PaymentMethod::Cash, customer_name: String::new(),
            subtotal_uzs: 32_000, discount_uzs: 2_000, total_uzs: 33_000, paid_uzs: 33_000, change_uzs: 0,
            cash_uzs: 33_000, card_uzs: 0, debt_uzs: 0, total_cost_uzs: 0, net_profit_uzs: 0, is_refund: false,
            created_at: crate::db::now_iso(), items: vec![], kassa_no: 0, cafe,
            price_list_id: String::new(), price_list_name: String::new(),
        }
    }

    fn order(service: i64) -> CafeOrderRecord {
        CafeOrderRecord {
            id: "o1".into(), sale_id: "s1".into(), order_no: 12, order_day: "2026-12-26".into(),
            order_type: TAKEAWAY.into(), table_label: String::new(), note: String::new(),
            service_charge_uzs: service, kitchen_status: "pending".into(), created_at: crate::db::now_iso(), lines: vec![], loyalty: None, delivery: None,
        }
    }

    #[test]
    fn on_screen_receipt_shows_order_and_service_charge_only_for_cafe_sales() {
        let shop: [String; 4] = Default::default();
        assert_eq!(receipt_cafe_texts(&sale(None)), shop);
        assert_eq!(receipt_detail_extras(&sale(None)), (String::new(), String::new()));

        let [order_text, kind, label, amount] = receipt_cafe_texts(&sale(Some(order(3_000))));
        assert_eq!(order_text, "BUYURTMA #12");
        assert_eq!(kind, "OLIB KETISH");
        // Base = 32 000 - 2 000 = 30 000 -> 10 %, as on the printed receipt.
        assert_eq!(label, "Xizmat haqi 10%");
        assert_eq!(amount, format!("{} so'm", format_uzs(3_000)));
        assert_eq!(receipt_detail_extras(&sale(Some(order(3_000)))).0, " · Buyurtma #12");

        let [_, _, label, amount] = receipt_cafe_texts(&sale(Some(order(0))));
        assert!(label.is_empty() && amount.is_empty(), "no service charge -> no line");
    }
}
