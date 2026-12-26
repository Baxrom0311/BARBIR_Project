//! Kafe 2-bosqich (T): stollar xaritasi va ochiq (to'lanmagan) stol buyurtmalari — UI callbacklari.
//!
//! Oqim: "Stollar" -> stol tanlanadi -> uning ochiq buyurtmasi faol chek slotiga yuklanadi (savat stolga bog'lanadi)
//! -> har savat o'zgarishida bazaga saqlanadi (dastur qayta ishga tushsa ham yo'qolmaydi) -> "Oshxonaga yuborish"
//! (to'lovsiz, faqat yuborilmagan qoldiq) -> ... -> NAQD / KARTA = mavjud checkout; `CafeOrderMeta` ga stol nomi,
//! yuborilgan miqdorlar va `open_order_id` qo'shiladi, buyurtma sotuv tranzaksiyasi ichida `paid` bo'ladi.
//!
//! Inert: `tables` moduli o'chiq (do'kon, oddiy fast-food) bo'lsa hech qanday stol bog'lanmaydi, hamma ilgaklar
//! darhol qaytadi va bazaga murojaat qilinmaydi.
use crate::cafe::open_orders::{any_sent, unsent_lines, CafeTableInput, OpenOrder, OpenOrderLineInput, STATUS_OPEN};
use crate::cafe::{CafeFeatures, CafeOrderMeta};
use crate::*;
use std::collections::HashMap;

const MODE_NORMAL: i32 = 0;
const MODE_MOVE: i32 = 1;
const MODE_SETTINGS: i32 = 2;

/// Faol chek sloti qaysi stolga bog'langan.
#[derive(Clone, Debug, PartialEq)]
struct Binding {
    slot: usize,
    table_id: String,
    table_label: String,
    /// `None` = stol tanlangan, lekin hali taom qo'shilmagan (buyurtma birinchi taom bilan ochiladi).
    order_id: Option<String>,
    /// Oxirgi saqlangan savat izi (o'zgarmagan savat qayta yozilmaydi).
    last_sig: Option<u64>,
}

#[derive(Default)]
struct TablesUi {
    bound: Option<Binding>,
    zone: String,
    enabled: bool,
    /// Last seen `cafe::waiter::version()` (phone orders over Wi-Fi).
    waiter_seen: u64,
}

thread_local! {
    static T: RefCell<TablesUi> = RefCell::new(TablesUi::default());
}

fn bound() -> Option<Binding> {
    T.with(|t| t.borrow().bound.clone())
}

fn set_bound(b: Option<Binding>) {
    T.with(|t| t.borrow_mut().bound = b);
}

fn enabled() -> bool {
    T.with(|t| t.borrow().enabled)
}

// ------------------------------------------------------------------ ilgaklar (callbacks/cafe.rs chaqiradi)

/// `apply_features_to_ui` dan: modul faqat kafe/fast-food + menyu plitkalari + `tables` yoqilganda ishlaydi.
pub(crate) fn apply_features(ui: &MainWindow, f: &CafeFeatures) {
    let on = f.is_cafe() && f.menu_grid && f.tables;
    T.with(|t| {
        let mut t = t.borrow_mut();
        t.enabled = on;
        if !on {
            // Savat oddiy chek bo'lib qoladi; bazadagi ochiq buyurtma o'z joyida (modul qayta yoqilsa stol band).
            t.bound = None;
        }
    });
    let g = ui.global::<CafeTablesState>();
    g.set_enabled(on);
    g.set_kitchen_enabled(on && f.kitchen_printer && !f.kitchen_printer_name.trim().is_empty());
    if !on {
        g.set_open(false);
        g.set_cancel_open(false);
    }
    sync_bar(ui);
}

/// `checkout_meta` dan: stolga bog'langan chek to'lanayotganda stol nomi, yuborilgan miqdorlar (qator bo'yicha,
/// `CafeLineMeta.qty` birligida) va `open_order_id`. Bog'lanmagan chekda hech narsa o'zgarmaydi.
pub(crate) fn fill_checkout_meta(st: &AppState, meta: &mut CafeOrderMeta) {
    if !enabled() {
        return;
    }
    let Some(b) = bound() else { return };
    if b.slot != st.active_slot {
        return;
    }
    // Savatning oxirgi holati bazada bo'lsin (yuborilgan miqdor saqlangan qatorlardan olinadi).
    if let Err(err) = save_now(st) {
        tracing::warn!(error = %err, "Stol buyurtmasini to'lov oldidan saqlab bo'lmadi");
    }
    let Some(b) = bound() else { return };
    meta.table_label = b.table_label.clone();
    let Some(order_id) = b.order_id.clone() else { return };
    let order = match st.db.cafe_open_order(&order_id) {
        Ok(Some(o)) if o.status == STATUS_OPEN => o,
        _ => return,
    };
    meta.open_order_id = order.id.clone();
    let mut sent: HashMap<(String, bool), i64> = HashMap::new();
    for l in &order.lines {
        *sent.entry((l.product_id.clone(), l.sold_as_pack)).or_insert(0) += l.kitchen_sent_qty.clamp(0, l.qty.max(0));
    }
    for (line, m) in st.active_cart().iter().zip(meta.lines.iter_mut()) {
        let key = (line.product.id.clone(), line.sold_as_pack);
        let left = sent.get(&key).copied().unwrap_or(0);
        let take = left.min(line.qty).max(0);
        sent.insert(key, left - take);
        let mut part = line.clone();
        part.qty = take;
        m.kitchen_sent_qty = part.base_qty().clamp(0, m.qty.max(0));
    }
}

/// `forget_slot_notes` dan (chek sloti yopilishidan OLDIN): sotilgan / bekor qilingan chek stoldan ajraladi
/// (bazadagi buyurtma: to'langan bo'lsa `paid`, aks holda ochiq qoladi), keyingi slotlar bittaga suriladi.
pub(crate) fn on_slot_closed(slot: usize, carts_before: usize) {
    T.with(|t| {
        let mut t = t.borrow_mut();
        let Some(b) = t.bound.as_mut() else { return };
        if b.slot == slot {
            t.bound = None;
        } else if carts_before > 1 && b.slot > slot {
            b.slot -= 1;
        }
    });
}

/// `forget_all_notes` dan (kirish / smena: hamma cheklar yangidan): stol bog'lanishi ham tushadi.
pub(crate) fn forget_all() {
    set_bound(None);
}

/// `refresh_cart_side` oxirida: bog'langan savat o'zgargan bo'lsa bazaga yoziladi, sarlavha yangilanadi.
pub(crate) fn on_cart_refreshed(ui: &MainWindow, st: &AppState) {
    if !enabled() {
        return;
    }
    if bound().is_some() {
        if let Err(err) = save_now(st) {
            tracing::warn!(error = %err, "Stol buyurtmasini saqlab bo'lmadi");
            ui.global::<CafeTablesState>().set_status(format!("Stol buyurtmasi saqlanmadi: {err}").into());
        }
    }
    sync_bar(ui);
}

/// Muvaffaqiyatli sotuvdan keyin (`after_sale`): sarlavha va (ochiq bo'lsa) xarita yangilanadi.
pub(crate) fn after_sale(ui: &MainWindow, st: &AppState) {
    if !enabled() {
        return;
    }
    sync_bar(ui);
    if ui.global::<CafeTablesState>().get_open() {
        refresh_map(ui, st);
    }
}

/// Holat taymeridan (250 ms): ofitsiant telefoni buyurtma qo'shgan bo'lsa (`cafe::waiter::version` o'zgardi) ochiq
/// xarita yangilanadi, faol slotga bog'langan stol savati esa bazadan qayta yuklanadi — aks holda kassaning keyingi
/// saqlashi telefon qo'shgan qatorlarni o'chirib yuborardi.
pub(crate) fn on_timer_tick(ui: &MainWindow, st: &mut AppState) {
    let v = crate::cafe::waiter::version();
    let changed = T.with(|t| {
        let mut t = t.borrow_mut();
        if t.waiter_seen == v {
            false
        } else {
            t.waiter_seen = v;
            true
        }
    });
    if !changed || !enabled() {
        return;
    }
    reload_bound_from_db(ui, st);
    if ui.global::<CafeTablesState>().get_open() {
        refresh_map(ui, st);
    } else {
        sync_bar(ui);
    }
}

/// Bog'langan (faol slotdagi) stol savati to'liq saqlangan bo'lsa va bazadagi ochiq buyurtma undan farq qilsa,
/// savat bazadagi holat bilan almashtiriladi (telefon qo'shgan taomlar kassada ko'rinadi).
fn reload_bound_from_db(ui: &MainWindow, st: &mut AppState) {
    let Some(mut b) = bound() else { return };
    if b.slot != st.active_slot {
        return;
    }
    let Some(cart) = st.carts.get(b.slot) else { return };
    let notes = crate::callbacks::cafe::slot_notes(b.slot);
    // Saqlanmagan kassa o'zgarishi bor: ustiga yozilmaydi (keyingi saqlash bilan birlashadi).
    let saved = match b.order_id {
        Some(_) => b.last_sig == Some(cart_sig(cart, &notes)),
        None => cart.is_empty(),
    };
    if !saved {
        return;
    }
    let order = match b.order_id.as_deref() {
        Some(id) => st.db.cafe_open_order(id).ok().flatten().filter(|o| o.status == STATUS_OPEN),
        None => st.db.cafe_open_order_for_table(&b.table_id).ok().flatten(),
    };
    let Some(order) = order else { return };
    let same = order.lines.len() == cart.len()
        && order
            .lines
            .iter()
            .zip(cart.iter())
            .all(|(l, c)| l.product_id == c.product.id && l.qty == c.qty && l.sold_as_pack == c.sold_as_pack);
    if same {
        return;
    }
    load_order_into_cart(st, &order);
    let notes = crate::callbacks::cafe::slot_notes(b.slot);
    b.order_id = Some(order.id.clone());
    b.last_sig = st.carts.get(b.slot).map(|c| cart_sig(c, &notes));
    let label = b.table_label.clone();
    set_bound(Some(b));
    refresh_cart_ui(ui, st);
    set_toast(ui, st, &format!("Stol {label}: telefondan taom qo'shildi"), false);
}

// ------------------------------------------------------------------ saqlash va yuklash

/// Savat + izohlar izi (izoh o'zgarsa ham saqlanadi).
fn cart_sig(cart: &[CartLine], notes: &HashMap<String, String>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for l in cart {
        l.product.id.hash(&mut h);
        l.sold_as_pack.hash(&mut h);
        l.qty.hash(&mut h);
        notes.get(&l.product.id).hash(&mut h);
    }
    h.finish()
}

/// Bog'langan slot savatini stol buyurtmasiga yozadi. Birinchi taom bilan buyurtma ochiladi; savat bo'shab qolsa
/// va oshxonaga hali hech narsa ketmagan bo'lsa buyurtma o'zi bekor bo'ladi (stol bo'shaydi). Qaytaradi: order id.
fn save_now(st: &AppState) -> Result<Option<String>, String> {
    let Some(mut b) = bound() else { return Ok(None) };
    let Some(cart) = st.carts.get(b.slot) else { return Ok(b.order_id) };
    let notes = crate::callbacks::cafe::slot_notes(b.slot);
    let sig = cart_sig(cart, &notes);
    if b.last_sig == Some(sig) {
        return Ok(b.order_id);
    }
    let lines: Vec<OpenOrderLineInput> = cart
        .iter()
        .map(|l| OpenOrderLineInput {
            product_id: l.product.id.clone(),
            sold_as_pack: l.sold_as_pack,
            qty: l.qty,
            note: notes.get(&l.product.id).cloned().unwrap_or_default(),
        })
        .collect();
    let db = &st.db;
    let open_new = |b: &mut Binding| -> Result<(), String> {
        let o = db.cafe_open_order_create(&b.table_id, &st.actor_name()).map_err(|e| e.to_string())?;
        db.cafe_open_order_save_lines(&o.id, &lines).map_err(|e| e.to_string())?;
        b.order_id = Some(o.id);
        Ok(())
    };
    match b.order_id.clone() {
        None if lines.is_empty() => {}
        None => open_new(&mut b)?,
        Some(id) => {
            let current = db.cafe_open_order(&id).map_err(|e| e.to_string())?;
            match current {
                Some(o) if o.status == STATUS_OPEN => {
                    if lines.is_empty() && !any_sent(&o) {
                        db.cafe_open_order_cancel(&id, "Bo'sh buyurtma (avtomatik)").map_err(|e| e.to_string())?;
                        b.order_id = None;
                    } else {
                        db.cafe_open_order_save_lines(&id, &lines).map_err(|e| e.to_string())?;
                    }
                }
                // Buyurtma boshqa yo'l bilan yopilgan: savatda taom bo'lsa yangisi ochiladi.
                _ => {
                    b.order_id = None;
                    if !lines.is_empty() {
                        open_new(&mut b)?;
                    }
                }
            }
        }
    }
    b.last_sig = Some(sig);
    let id = b.order_id.clone();
    set_bound(Some(b));
    Ok(id)
}

/// Ochiq buyurtma qatorlarini faol savatga yuklaydi (savat bo'sh bo'lishi kerak). O'chirilgan mahsulotlar
/// o'tkazib yuboriladi — ularning soni qaytariladi.
fn load_order_into_cart(st: &mut AppState, order: &OpenOrder) -> usize {
    let slot = st.active_slot;
    let mut skipped = 0usize;
    let mut notes: HashMap<String, String> = HashMap::new();
    let mut cart: Vec<CartLine> = Vec::with_capacity(order.lines.len());
    for l in &order.lines {
        match st.db.get_product_by_id(&l.product_id) {
            Ok(p) if p.is_active => {
                if !l.note.trim().is_empty() {
                    notes.entry(p.id.clone()).or_insert_with(|| l.note.clone());
                }
                let as_pack = l.sold_as_pack && !p.is_weighed && p.pack_qty > 1;
                cart.push(CartLine { product: p, sold_as_pack: as_pack, qty: l.qty.max(1), marking_code: None });
            }
            _ => skipped += 1,
        }
    }
    *st.active_cart_mut() = cart;
    st.last_scanned_idx = None;
    crate::callbacks::cafe::set_slot_notes(slot, notes);
    skipped
}

/// Bog'langan stolni saqlab, savatni tozalaydi va stoldan ajraladi ("Saqlash" / boshqa stolga o'tish).
fn detach_and_clear(st: &mut AppState) -> Result<(), String> {
    let saved = save_now(st);
    if let Some(b) = bound() {
        if let Some(cart) = st.carts.get_mut(b.slot) {
            cart.clear();
        }
        crate::callbacks::cafe::set_slot_notes(b.slot, HashMap::new());
        st.last_scanned_idx = None;
    }
    set_bound(None);
    saved.map(|_| ())
}

/// Sarlavhadagi stol belgisi ("STOL 5") va tugmalar holati.
fn sync_bar(ui: &MainWindow) {
    let g = ui.global::<CafeTablesState>();
    match bound().filter(|_| enabled()) {
        Some(b) => {
            g.set_bound_label(b.table_label.into());
            g.set_bound_has_order(b.order_id.is_some());
        }
        None => {
            g.set_bound_label("".into());
            g.set_bound_has_order(false);
            if g.get_mode() == MODE_MOVE {
                g.set_mode(MODE_NORMAL);
            }
        }
    }
}

// ------------------------------------------------------------------ xarita

/// "14:05 · 35 daq" (ochilgan vaqt va o'tgan daqiqalar).
fn opened_text(opened_at: &str) -> String {
    let full = format_tashkent_time(opened_at, true);
    let hhmm: String = full.chars().rev().take(5).collect::<Vec<_>>().into_iter().rev().collect();
    let mins = chrono::DateTime::parse_from_rfc3339(opened_at)
        .ok()
        .map(|dt| (chrono::Utc::now() - dt.with_timezone(&chrono::Utc)).num_minutes().max(0));
    match mins {
        Some(m) if m >= 60 => format!("{hhmm} · {} soat {} daq", m / 60, m % 60),
        Some(m) => format!("{hhmm} · {m} daq"),
        None => hhmm,
    }
}

/// Ochiq buyurtma jami (joriy katalog narxlarida, savat qoidasi bilan).
fn order_total(db: &Database, order: &OpenOrder) -> (i64, i64) {
    let mut total = 0i64;
    let mut count = 0i64;
    for l in &order.lines {
        if let Ok(p) = db.get_product_by_id(&l.product_id) {
            let as_pack = l.sold_as_pack && !p.is_weighed && p.pack_qty > 1;
            let weighed = p.is_weighed;
            let line = CartLine { product: p, sold_as_pack: as_pack, qty: l.qty, marking_code: None };
            total = total.saturating_add(line.line_total());
            count += if weighed { 1 } else { l.qty.max(0) };
        }
    }
    (total, count)
}

fn refresh_map(ui: &MainWindow, st: &AppState) {
    let g = ui.global::<CafeTablesState>();
    let tables = match st.db.cafe_tables(false) {
        Ok(t) => t,
        Err(err) => {
            g.set_status(format!("Stollarni o'qib bo'lmadi: {err}").into());
            Vec::new()
        }
    };
    let orders = st.db.cafe_open_orders().unwrap_or_else(|err| {
        tracing::warn!(error = %err, "Ochiq buyurtmalarni o'qib bo'lmadi");
        Vec::new()
    });
    let current = bound().map(|b| b.table_id);
    let mut zones: Vec<String> = Vec::new();
    for t in &tables {
        if !t.zone.trim().is_empty() && !zones.contains(&t.zone) {
            zones.push(t.zone.clone());
        }
    }
    let selected = T.with(|t| {
        let mut t = t.borrow_mut();
        if !t.zone.is_empty() && !zones.contains(&t.zone) {
            t.zone.clear();
        }
        t.zone.clone()
    });
    let mut chips = vec![CafeZoneChip { name: "".into(), label: "Hammasi".into(), active: selected.is_empty() }];
    chips.extend(zones.iter().map(|z| CafeZoneChip { name: z.clone().into(), label: z.clone().into(), active: &selected == z }));
    let busy = orders.len();
    let tiles: Vec<CafeTableTile> = tables
        .iter()
        .filter(|t| selected.is_empty() || t.zone == selected)
        .map(|t| {
            let order = orders.iter().find(|o| o.table_id.as_deref() == Some(t.id.as_str()));
            let (total_text, time_text, items_text) = match order {
                Some(o) => {
                    let (total, count) = order_total(&st.db, o);
                    (format!("{} so'm", format_uzs(total)), opened_text(&o.opened_at), format!("{count} ta"))
                }
                None => (String::new(), String::new(), String::new()),
            };
            CafeTableTile {
                id: t.id.clone().into(),
                label: t.label.clone().into(),
                zone: t.zone.clone().into(),
                seats: t.seats.clamp(0, 99) as i32,
                busy: order.is_some(),
                current: current.as_deref() == Some(t.id.as_str()),
                total_text: total_text.into(),
                time_text: time_text.into(),
                items_text: items_text.into(),
            }
        })
        .collect();
    g.set_summary(format!("{} ta stol · {} band", tables.len(), busy).into());
    g.set_zones(ModelRc::new(VecModel::from(chips)));
    g.set_tiles(ModelRc::new(VecModel::from(tiles)));
    sync_bar(ui);
}

fn clear_edit(ui: &MainWindow) {
    let g = ui.global::<CafeTablesState>();
    g.set_edit_id("".into());
    g.set_edit_label("".into());
    g.set_edit_zone("".into());
    g.set_edit_seats("4".into());
    g.set_edit_error("".into());
}

/// Stol tanlandi (oddiy rejim).
fn choose_table(ui: &MainWindow, st: &mut AppState, table_id: &str) {
    let g = ui.global::<CafeTablesState>();
    let table = match st.db.cafe_table(table_id) {
        Ok(Some(t)) if t.is_active => t,
        _ => {
            set_toast(ui, st, "Stol topilmadi", true);
            return;
        }
    };
    if let Some(b) = bound() {
        if b.table_id == table.id {
            g.set_open(false);
            return;
        }
        // Avvalgi stol saqlanadi, savat bo'shatiladi.
        if let Err(err) = detach_and_clear(st) {
            set_toast(ui, st, &format!("Stol {} saqlanmadi: {err}", b.table_label), true);
            refresh_cart_ui(ui, st);
            return;
        }
    } else if !st.active_cart().is_empty() {
        // Stolsiz yig'ilgan buyurtma tanlangan BO'SH stolga biriktiriladi.
        match st.db.cafe_open_order_for_table(&table.id) {
            Ok(None) => {
                set_bound(Some(Binding {
                    slot: st.active_slot,
                    table_id: table.id.clone(),
                    table_label: table.label.clone(),
                    order_id: None,
                    last_sig: None,
                }));
                crate::callbacks::cafe::set_dine_in(ui);
                g.set_open(false);
                refresh_cart_ui(ui, st);
                let msg = format!("Buyurtma Stol {} ga biriktirildi", table.label);
                set_toast(ui, st, &msg, false);
                return;
            }
            Ok(Some(_)) => {
                set_toast(ui, st, &format!("Stol {} band. Joriy buyurtmani to'lang yoki bo'sh stolni tanlang", table.label), true);
                return;
            }
            Err(err) => {
                set_toast(ui, st, &format!("Stolni o'qib bo'lmadi: {err}"), true);
                return;
            }
        }
    }

    match st.db.cafe_open_order_for_table(&table.id) {
        Ok(Some(order)) => {
            let skipped = load_order_into_cart(st, &order);
            let notes = crate::callbacks::cafe::slot_notes(st.active_slot);
            let sig = cart_sig(st.active_cart(), &notes);
            set_bound(Some(Binding {
                slot: st.active_slot,
                table_id: table.id.clone(),
                table_label: table.label.clone(),
                order_id: Some(order.id.clone()),
                // O'chirilgan mahsulot bo'lsa keyingi o'zgarishda bazadan ham tushadi.
                last_sig: Some(sig),
            }));
            if skipped > 0 {
                set_toast(ui, st, &format!("Stol {}: {skipped} ta taom menyudan o'chirilgan, savatga qo'shilmadi", table.label), true);
            }
        }
        Ok(None) => set_bound(Some(Binding {
            slot: st.active_slot,
            table_id: table.id.clone(),
            table_label: table.label.clone(),
            order_id: None,
            last_sig: None,
        })),
        Err(err) => {
            set_toast(ui, st, &format!("Stol buyurtmasini o'qib bo'lmadi: {err}"), true);
            return;
        }
    }
    crate::callbacks::cafe::set_dine_in(ui);
    g.set_open(false);
    refresh_cart_ui(ui, st);
}

// ------------------------------------------------------------------ ro'yxatdan o'tkazish

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    clear_edit(ui);

    macro_rules! on {
        ($setter:ident, |$ui:ident, $st:ident $(, $arg:ident)*| $body:block) => {{
            let ui_weak = ui.as_weak();
            let st_rc = Rc::clone(state);
            ui.global::<CafeTablesState>().$setter(move |$($arg),*| {
                let Some($ui) = ui_weak.upgrade() else { return };
                let Ok(mut $st) = st_rc.try_borrow_mut() else { return };
                $st.touch_activity();
                $body
            });
        }};
    }

    on!(on_open_map, |ui, st| {
        if !enabled() {
            return;
        }
        // Bog'langan stolning oxirgi holati xaritada ko'rinsin.
        if let Err(err) = save_now(&st) {
            set_toast(&ui, &mut st, &format!("Stol buyurtmasi saqlanmadi: {err}"), true);
        }
        let g = ui.global::<CafeTablesState>();
        g.set_status("".into());
        g.set_mode(MODE_NORMAL);
        refresh_map(&ui, &st);
        g.set_open(true);
    });

    on!(on_close_map, |ui, st| {
        let _ = &mut st;
        let g = ui.global::<CafeTablesState>();
        g.set_open(false);
        g.set_mode(MODE_NORMAL);
        ui.set_keyboard_open(false);
    });

    on!(on_select_zone, |ui, st, name| {
        T.with(|t| t.borrow_mut().zone = name.to_string());
        refresh_map(&ui, &st);
    });

    on!(on_set_mode, |ui, st, mode| {
        let g = ui.global::<CafeTablesState>();
        let mode = match mode {
            MODE_MOVE if bound().is_some() => MODE_MOVE,
            MODE_SETTINGS => MODE_SETTINGS,
            _ => MODE_NORMAL,
        };
        g.set_mode(mode);
        g.set_status(
            match mode {
                MODE_MOVE => "Qaysi bo'sh stolga ko'chiramiz? Stolni bosing",
                MODE_SETTINGS => "Tahrirlash uchun stolni bosing yoki yangi stol qo'shing",
                _ => "",
            }
            .into(),
        );
        clear_edit(&ui);
        ui.set_keyboard_open(false);
        refresh_map(&ui, &st);
    });

    on!(on_tile_clicked, |ui, st, table_id| {
        let g = ui.global::<CafeTablesState>();
        match g.get_mode() {
            MODE_SETTINGS => match st.db.cafe_table(&table_id) {
                Ok(Some(t)) => {
                    g.set_edit_id(t.id.into());
                    g.set_edit_label(t.label.into());
                    g.set_edit_zone(t.zone.into());
                    g.set_edit_seats(t.seats.to_string().into());
                    g.set_edit_error("".into());
                }
                _ => g.set_edit_error("Stol topilmadi".into()),
            },
            MODE_MOVE => {
                let Some(mut b) = bound() else {
                    g.set_mode(MODE_NORMAL);
                    return;
                };
                if b.table_id == table_id.as_str() {
                    g.set_mode(MODE_NORMAL);
                    g.set_status("".into());
                    return;
                }
                let target = match st.db.cafe_table(&table_id) {
                    Ok(Some(t)) if t.is_active => t,
                    _ => {
                        g.set_status("Stol topilmadi".into());
                        return;
                    }
                };
                let result = match b.order_id.clone() {
                    Some(order_id) => st.db.cafe_open_order_move(&order_id, &target.id).map(|_| ()).map_err(|e| e.to_string()),
                    None => match st.db.cafe_open_order_for_table(&target.id) {
                        Ok(None) => Ok(()),
                        Ok(Some(_)) => Err(format!("Stol {} band", target.label)),
                        Err(e) => Err(e.to_string()),
                    },
                };
                match result {
                    Ok(()) => {
                        let from = std::mem::replace(&mut b.table_label, target.label.clone());
                        b.table_id = target.id.clone();
                        set_bound(Some(b));
                        g.set_mode(MODE_NORMAL);
                        g.set_status("".into());
                        refresh_map(&ui, &st);
                        let msg = format!("Stol {from} -> Stol {} ko'chirildi", target.label);
                        set_toast(&ui, &mut st, &msg, false);
                    }
                    Err(err) => g.set_status(err.into()),
                }
            }
            _ => choose_table(&ui, &mut st, &table_id),
        }
    });

    on!(on_leave_table, |ui, st| {
        let Some(b) = bound() else {
            ui.global::<CafeTablesState>().set_open(false);
            return;
        };
        let res = detach_and_clear(&mut st);
        refresh_cart_ui(&ui, &st);
        if ui.global::<CafeTablesState>().get_open() {
            refresh_map(&ui, &st);
        }
        match res {
            Ok(()) => set_toast(&ui, &mut st, &format!("Stol {} saqlandi", b.table_label), false),
            Err(err) => set_toast(&ui, &mut st, &format!("Stol {} saqlanmadi: {err}", b.table_label), true),
        }
    });

    on!(on_send_kitchen, |ui, st| {
        let g = ui.global::<CafeTablesState>();
        if g.get_sending() {
            return;
        }
        let Some(_) = bound() else {
            set_toast(&ui, &mut st, "Avval stolni tanlang", true);
            return;
        };
        let f = crate::callbacks::cafe::features(&st.db);
        if !f.kitchen_printer || f.kitchen_printer_name.trim().is_empty() {
            set_toast(&ui, &mut st, "Oshxona printeri sozlanmagan (Ombor > Sozlamalar > Biznes turi)", true);
            return;
        }
        let order_id = match save_now(&st) {
            Ok(Some(id)) => id,
            Ok(None) => {
                set_toast(&ui, &mut st, "Buyurtma bo'sh: avval taom qo'shing", true);
                return;
            }
            Err(err) => {
                set_toast(&ui, &mut st, &format!("Stol buyurtmasi saqlanmadi: {err}"), true);
                return;
            }
        };
        let order = match st.db.cafe_open_order(&order_id) {
            Ok(Some(o)) if o.status == STATUS_OPEN => o,
            _ => {
                set_toast(&ui, &mut st, "Ochiq buyurtma topilmadi", true);
                return;
            }
        };
        // Chop etishdan OLDINGI surat: faqat shu chiqqan miqdor "yuborildi" deb yoziladi.
        let snapshot: Vec<(String, bool, i64)> =
            unsent_lines(&order).iter().map(|(l, q)| (l.product_id.clone(), l.sold_as_pack, *q)).collect();
        if snapshot.is_empty() {
            set_toast(&ui, &mut st, "Oshxonaga yangi taom yo'q", false);
            return;
        }
        let extra = any_sent(&order);
        let round = match st.db.cafe_open_order_kitchen_round(&order) {
            Ok(r) => r,
            Err(err) => {
                set_toast(&ui, &mut st, &format!("Oshxona chekini tayyorlab bo'lmadi: {err}"), true);
                return;
            }
        };
        let label = order.table_label.clone();
        if !crate::cafe::kitchen::has_kitchen_lines(&round) {
            // Faqat ichimliklar: chek kerak emas, lekin keyingi bosqichda qayta chiqmasin.
            if let Err(err) = st.db.cafe_open_order_add_sent(&order_id, &snapshot) {
                tracing::warn!(error = %err, "Yuborilgan miqdorni yozib bo'lmadi");
            }
            set_toast(&ui, &mut st, "Bu bosqichda oshxonaga taom yo'q (faqat ichimlik)", false);
            return;
        }
        g.set_sending(true);
        set_toast(&ui, &mut st, &format!("Stol {label}: oshxonaga yuborilmoqda..."), false);
        let db = st.db.clone();
        let cashier = st.actor_name();
        let ui_weak = ui.as_weak();
        std::thread::spawn(move || {
            let res = crate::cafe::kitchen::print_kitchen_round(&db, &f, &round, extra, &cashier);
            let mut record_err = None;
            if res.sent_to_hardware {
                if let Err(err) = db.cafe_open_order_add_sent(&order_id, &snapshot) {
                    record_err = Some(err.to_string());
                }
            }
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = ui_weak.upgrade() else { return };
                ui.global::<CafeTablesState>().set_sending(false);
                let cg = ui.global::<CafeState>();
                let (is_err, text) = if res.sent_to_hardware {
                    cg.set_kitchen_error("".into());
                    match record_err {
                        None => (false, format!("Stol {label}: oshxonaga chop etildi")),
                        Some(e) => (true, format!("Stol {label}: chek chiqdi, lekin belgilanmadi: {e}")),
                    }
                } else {
                    cg.set_kitchen_error(format!("Oshxona printeri: xato (Stol {label})").into());
                    (true, format!("Stol {label}: oshxona cheki chiqmadi ({}). Qayta yuboring", res.message))
                };
                ui.set_toast_is_error(is_err);
                ui.set_toast_message(text.into());
            });
        });
        // Stol saqlangan: savat bo'shaydi, keyingi stol uchun xarita ochiladi.
        if let Err(err) = detach_and_clear(&mut st) {
            tracing::warn!(error = %err, "Stoldan chiqishda saqlab bo'lmadi");
        }
        refresh_cart_ui(&ui, &st);
        g.set_mode(MODE_NORMAL);
        refresh_map(&ui, &st);
        g.set_open(true);
    });

    // ---- bekor qilish (sabab + Ombor PIN)

    on!(on_open_cancel, |ui, st| {
        let has_order = bound().and_then(|b| b.order_id).is_some();
        if !has_order {
            set_toast(&ui, &mut st, "Bu stolda ochiq buyurtma yo'q", true);
            return;
        }
        let g = ui.global::<CafeTablesState>();
        g.set_cancel_reason("".into());
        g.set_cancel_pin("".into());
        g.set_cancel_error("".into());
        g.set_cancel_open(true);
    });

    on!(on_close_cancel, |ui, st| {
        let _ = &mut st;
        let g = ui.global::<CafeTablesState>();
        g.set_cancel_open(false);
        g.set_cancel_pin("".into());
        ui.set_keyboard_open(false);
    });

    on!(on_confirm_cancel, |ui, st| {
        let g = ui.global::<CafeTablesState>();
        let reason = g.get_cancel_reason().trim().to_string();
        let pin = g.get_cancel_pin().trim().to_string();
        g.set_cancel_pin("".into());
        if reason.is_empty() {
            g.set_cancel_error("Bekor qilish sababini yozing".into());
            return;
        }
        let Some(b) = bound() else {
            g.set_cancel_open(false);
            return;
        };
        let Some(order_id) = b.order_id.clone() else {
            g.set_cancel_open(false);
            return;
        };
        // Ombor PIN: egasi yoki omborchi (kassir emas). Noto'g'ri urinishlar umumiy qulflash hisobiga kiradi.
        let who = st.db.authenticate_pin(&pin).unwrap_or(None);
        let Some(who) = who.filter(|w| w.role != crate::db::staff::ROLE_CASHIER) else {
            let wait = st.db.pin_lock_remaining_secs();
            g.set_cancel_error(
                if wait > 0 {
                    format!("Juda ko'p noto'g'ri urinish! {wait} soniyadan keyin qayta urining.")
                } else {
                    "PIN noto'g'ri yoki ruxsat yo'q (egasi yoki omborchi PIN kerak)".to_string()
                }
                .into(),
            );
            return;
        };
        let full_reason = format!("{reason} — {}", who.full_name);
        match st.db.cafe_open_order_cancel(&order_id, &full_reason) {
            Ok(()) => {
                tracing::info!(order = %order_id, table = %b.table_label, approver = %who.full_name, "Stol buyurtmasi bekor qilindi");
                // Bekor qilingan buyurtma qayta saqlanmasin: avval ajratamiz, keyin savatni tozalaymiz.
                set_bound(None);
                st.active_cart_mut().clear();
                crate::callbacks::cafe::set_slot_notes(st.active_slot, HashMap::new());
                st.last_scanned_idx = None;
                g.set_cancel_open(false);
                ui.set_keyboard_open(false);
                refresh_cart_ui(&ui, &st);
                if g.get_open() {
                    refresh_map(&ui, &st);
                }
                set_toast(&ui, &mut st, &format!("Stol {} buyurtmasi bekor qilindi", b.table_label), false);
            }
            Err(err) => g.set_cancel_error(err.to_string().into()),
        }
    });

    // ---- stollarni sozlash

    on!(on_new_table, |ui, st| {
        let _ = &mut st;
        clear_edit(&ui);
    });

    on!(on_save_table, |ui, st| {
        let g = ui.global::<CafeTablesState>();
        let id = g.get_edit_id().trim().to_string();
        let seats_raw: String = g.get_edit_seats().chars().filter(char::is_ascii_digit).take(2).collect();
        let input = CafeTableInput {
            id: if id.is_empty() { None } else { Some(id) },
            label: g.get_edit_label().to_string(),
            zone: g.get_edit_zone().to_string(),
            seats: seats_raw.parse::<i64>().unwrap_or(4),
            sort_order: None,
        };
        match st.db.cafe_table_upsert(&input) {
            Ok(t) => {
                // Bog'langan stol nomi o'zgargan bo'lsa sarlavha ham.
                if let Some(mut b) = bound() {
                    if b.table_id == t.id {
                        b.table_label = t.label.clone();
                        set_bound(Some(b));
                    }
                }
                clear_edit(&ui);
                ui.set_keyboard_open(false);
                refresh_map(&ui, &st);
                set_toast(&ui, &mut st, &format!("Stol {} saqlandi", t.label), false);
            }
            Err(err) => g.set_edit_error(err.to_string().into()),
        }
    });

    on!(on_delete_table, |ui, st| {
        let g = ui.global::<CafeTablesState>();
        let id = g.get_edit_id().to_string();
        if id.is_empty() {
            g.set_edit_error("Avval o'chiriladigan stolni bosing".into());
            return;
        }
        if bound().is_some_and(|b| b.table_id == id) {
            g.set_edit_error("Bu stol hozir kassada ochiq: avval \"Saqlash\" bilan chiqing".into());
            return;
        }
        match st.db.cafe_table_delete(&id) {
            Ok(()) => {
                clear_edit(&ui);
                refresh_map(&ui, &st);
                set_toast(&ui, &mut st, "Stol o'chirildi", false);
            }
            Err(err) => g.set_edit_error(err.to_string().into()),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_hooks_follow_the_bound_receipt() {
        let b = |slot| Binding { slot, table_id: "t".into(), table_label: "5".into(), order_id: None, last_sig: None };
        set_bound(Some(b(2)));
        on_slot_closed(0, 3);
        assert_eq!(bound().map(|x| x.slot), Some(1), "an earlier receipt closed: the binding shifts left");
        on_slot_closed(1, 2);
        assert!(bound().is_none(), "the bound receipt was sold / cancelled");
        set_bound(Some(b(0)));
        on_slot_closed(0, 1);
        assert!(bound().is_none());
        set_bound(Some(b(1)));
        forget_all();
        assert!(bound().is_none());
    }
}
