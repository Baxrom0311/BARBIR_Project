//! Kafe 2-bosqich (T): stollar xaritasi va ochiq (to'lanmagan) stol buyurtmalari — UI callbacklari.
//!
//! Oqim: "Stollar" -> stol tanlanadi -> uning ochiq buyurtmasi faol chek slotiga yuklanadi (savat stolga bog'lanadi)
//! -> har savat o'zgarishida bazaga saqlanadi (dastur qayta ishga tushsa ham yo'qolmaydi) -> "Oshxonaga yuborish"
//! (to'lovsiz, faqat yuborilmagan qoldiq) -> ... -> NAQD / KARTA = mavjud checkout; `CafeOrderMeta` ga stol nomi,
//! yuborilgan miqdorlar va `open_order_id` qo'shiladi, buyurtma sotuv tranzaksiyasi ichida `paid` bo'ladi.
//!
//! Ofitsiant telefoni (Wi-Fi) xuddi shu ochiq buyurtmaga qator qo'shadi. Kassa savati buyurtmani bazadan oxirgi
//! yuklagan / saqlagandagi qatorlar izini (`lines_fingerprint`) eslab qoladi: saqlash shu iz bilan shartli
//! (`cafe_open_order_save_lines_checked`), to'lovdan oldin ham tekshiriladi — iz o'zgargan bo'lsa telefon qo'shgan
//! taomlar savatga birlashtiriladi (kassaning saqlanmagan o'zgarishi ham saqlanadi) va saqlash / to'lov rad etiladi.
//! Oxirgi to'siq: `insert_order_tx` chekda yo'q taomli ochiq buyurtmani `paid` qilmaydi (sotuv bekor bo'ladi).
//!
//! Izohlar va DataMatrix: har savat qatorining o'z izohi (`CartLine::note`) va markirovka kodi bor; ular ochiq
//! buyurtma qatorida saqlanadi (`note`, `marking_code`) va savat qayta qurilganda qatorga qaytadi. Bir taomning
//! telefondan kelgan turli izohli qatorlari savatda ham, oshxona chekida ham alohida qator bo'lib qoladi.
//! Birlashtirishda qator kaliti = (mahsulot, blok, izoh, kod): izohli / kodli qatorga boshqa qator qo'shilmaydi.
//!
//! Inert: `tables` moduli o'chiq (do'kon, oddiy fast-food) bo'lsa hech qanday stol bog'lanmaydi, hamma ilgaklar
//! darhol qaytadi va bazaga murojaat qilinmaydi.
use crate::cafe::kitchen::{RoundInFlight, RoundResult};
use crate::cafe::open_orders::{
    any_sent, lines_fingerprint, unsent_lines, CafeTableInput, OpenOrder, OpenOrderLineInput, STATUS_OPEN,
};
use crate::cafe::{CafeFeatures, CafeOrderMeta};
use crate::*;
use std::collections::{HashMap, HashSet};

const MODE_NORMAL: i32 = 0;
const MODE_MOVE: i32 = 1;
const MODE_SETTINGS: i32 = 2;
/// "Birlashtirish": band stol bosilsa uning buyurtmasi kassadagi stolga qo'shiladi.
const MODE_MERGE: i32 = 3;
/// "Qatorni ko'chirish": "Bo'lish" oynasida tanlangan qatorlar bosilgan stolga ko'chadi.
const MODE_MOVE_LINES: i32 = 4;

/// Hisobni bo'lish / birlashtirish / qatorni ko'chirish (spec: 2026-12-28-cafe-split-merge.md).
#[path = "cafe_tables_split.rs"]
mod split;

/// Saqlash / to'lov telefon qo'shgan taom sababli rad etilganda.
pub(crate) const PHONE_ADDED_MSG: &str = "Stolga telefondan yangi taom qo'shildi — tekshirib qayta bosing";

/// (mahsulot, blok, izoh, DataMatrix kodi, kombo tanlovi) — savat qatori kaliti. Izohi, kodi yoki kombo tarkibi
/// boshqa qator boshqa kalit. Kombo tanlovi = `combos::picks_key` matni ("" = standart tarkib / kombo emas).
type Key = (String, bool, String, Option<String>, String);
/// (mahsulot, blok, miqdor, izoh, DataMatrix kodi, kombo tanlovi) — miqdor savat birligida.
type LineT = (String, bool, i64, String, Option<String>, String);

fn key_of(l: &LineT) -> Key {
    (l.0.clone(), l.1, l.3.clone(), l.4.clone(), l.5.clone())
}

fn is_key(l: &LineT, k: &Key) -> bool {
    l.0 == k.0 && l.1 == k.1 && l.3 == k.2 && l.4 == k.3 && l.5 == k.4
}

/// `l` qatorining nusxasi boshqa miqdor bilan.
fn with_qty(l: &LineT, qty: i64) -> LineT {
    (l.0.clone(), l.1, qty, l.3.clone(), l.4.clone(), l.5.clone())
}

/// Savat qatorining kombo tanlovi kaliti ("" = oddiy qator yoki standart tarkib).
fn combo_key_of(l: &CartLine) -> String {
    l.combo.as_ref().map(|c| crate::cafe::combos::picks_key(&c.slot_picks())).unwrap_or_default()
}

/// Faol chek sloti qaysi stolga bog'langan.
#[derive(Clone, Debug, Default, PartialEq)]
struct Binding {
    slot: usize,
    table_id: String,
    table_label: String,
    /// `None` = stol tanlangan, lekin hali taom qo'shilmagan (buyurtma birinchi taom bilan ochiladi).
    order_id: Option<String>,
    /// Oxirgi saqlangan savat izi (o'zgarmagan savat qayta yozilmaydi).
    last_sig: Option<u64>,
    /// Buyurtma qatorlarining bazadagi izi — shu savat oxirgi marta yuklagan / saqlagan holat.
    db_fp: Option<u64>,
    /// O'sha holatdagi miqdorlar (telefon qo'shganini kassaning saqlanmagan o'zgarishi bilan birlashtirish asosi).
    base: HashMap<Key, i64>,
}

impl Binding {
    fn new(slot: usize, table_id: &str, table_label: &str) -> Self {
        Binding { slot, table_id: table_id.to_string(), table_label: table_label.to_string(), ..Default::default() }
    }

    /// Bazadagi buyurtma holatini eslab qoladi (yuklash / saqlashdan keyin).
    fn adopt(&mut self, order: &OpenOrder) {
        self.order_id = Some(order.id.clone());
        self.db_fp = Some(lines_fingerprint(&order.lines));
        self.base = qty_map(&order_tuples(order));
    }

    fn forget_order(&mut self) {
        self.order_id = None;
        self.db_fp = None;
        self.base.clear();
    }
}

#[derive(Default)]
struct TablesUi {
    bound: Option<Binding>,
    zone: String,
    enabled: bool,
    /// Last seen `cafe::waiter::version()` (phone orders over Wi-Fi). Updated only after the bound cart caught up.
    waiter_seen: u64,
    /// A save was refused (the stored lines changed) or a reload failed: merge on the next timer tick.
    recheck: bool,
    /// The recheck follows the till's own change (a split receipt was paid): no "phone added" toast.
    quiet: bool,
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

fn request_recheck() {
    T.with(|t| t.borrow_mut().recheck = true);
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
    // "Oshxonaga yuborish": oddiy oshxona printeri, oshxona bo'limlari (sozlanmagan bo'lsa bosilganda xabar) yoki
    // oshxona ekrani bilan.
    g.set_kitchen_enabled(on && (crate::cafe::kitchen::main_printer_on(f) || f.kitchen_stations || f.kds));
    if !on {
        g.set_open(false);
        g.set_cancel_open(false);
    }
    sync_bar(ui);
}

/// `persist_carts` dan: ochiq stol buyurtmasiga bog'langan slot "kutayotgan chek" sifatida diskka yozilmaydi —
/// buyurtma o'zi SQLite da. Aks holda qayta ishga tushish / qayta kirishda u oddiy chek bo'lib tiklanardi va stol
/// buyurtmasi ochiq qolgani holda ikki marta sotilardi. Stol xaritadan qayta tanlansa buyurtma bazadan yuklanadi.
pub(crate) fn open_order_slot() -> Option<usize> {
    if !enabled() {
        return None;
    }
    bound().filter(|b| b.order_id.is_some()).map(|b| b.slot)
}

/// `persist_carts` dan: "Alohida chek" (hisobni bo'lish) sloti ham diskka yozilmaydi — taomlar stol buyurtmasida
/// turibdi; qayta ishga tushganda ajratilgan chek yo'qoladi, taomlar stolda qoladi (ikki marta sotilmaydi).
pub(crate) fn split_part_slot() -> Option<usize> {
    if !enabled() {
        return None;
    }
    split::part_slot()
}

/// `checkout_clicked` dan (to'lovdan OLDIN): stolga bog'langan chekni to'lash mumkinmi. `true` = rad etildi
/// (sabab toast bilan aytildi). Oshxona bosqichi chop etilayotgan bo'lsa yoki telefon yangi taom qo'shgan bo'lsa
/// (savat bazadagi holat bilan birlashtiriladi) to'lov qilinmaydi.
pub(crate) fn checkout_blocked(ui: &MainWindow, st: &mut AppState) -> bool {
    if !enabled() {
        return false;
    }
    if split::checkout_blocked(ui, st) {
        return true;
    }
    let Some(b) = bound() else { return false };
    if b.slot != st.active_slot {
        return false;
    }
    if let Some(order_id) = b.order_id.as_deref() {
        if crate::cafe::kitchen::round_in_flight(order_id) {
            let msg = format!("Stol {}: oshxonaga yuborilmoqda — chek chiqqach qayta bosing", b.table_label);
            set_toast(ui, st, &msg, true);
            return true;
        }
    }
    match reconcile_bound(st) {
        Ok(Some(_)) => {
            refresh_cart_ui(ui, st);
            set_toast(ui, st, PHONE_ADDED_MSG, true);
            true
        }
        Ok(None) => false,
        Err(err) => {
            set_toast(ui, st, &format!("Stol buyurtmasini tekshirib bo'lmadi: {err}"), true);
            true
        }
    }
}

/// `checkout_meta` dan: stolga bog'langan chek to'lanayotganda stol nomi, yuborilgan miqdorlar (qator bo'yicha,
/// `CafeLineMeta.qty` birligida) va `open_order_id`. Bog'lanmagan chekda hech narsa o'zgarmaydi.
pub(crate) fn fill_checkout_meta(st: &AppState, meta: &mut CafeOrderMeta) {
    if !enabled() {
        return;
    }
    // "Alohida chek": stol buyurtmasining tanlangan qismi (`open_order_take`).
    if split::fill_checkout_meta(st, meta) {
        return;
    }
    let Some(b) = bound() else { return };
    if b.slot != st.active_slot {
        return;
    }
    // Savatning oxirgi holati bazada bo'lsin (yuborilgan miqdor saqlangan qatorlardan olinadi). Telefon shu orada
    // taom qo'shgan bo'lsa saqlash rad etiladi, lekin `open_order_id` baribir beriladi: `insert_order_tx` chekda
    // yo'q taomni ko'rib sotuvni bekor qiladi (to'lanmagan taom `paid` bo'lmaydi).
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
    // Izohlar `checkout_meta` da qatorning o'zidan olingan (`CartLine::note`); bu yerda faqat yuborilgan miqdor.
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
    split::on_slot_closed(slot, carts_before);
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
    split::forget_all();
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
    // Ajratilgan chek to'lanishi stol buyurtmasini o'zgartirgan (yoki yopgan) bo'lishi mumkin: bog'langan savat
    // keyingi taymer tikida bazadan qayta quriladi.
    if bound().is_some_and(|b| b.order_id.is_some()) {
        T.with(|t| {
            let mut t = t.borrow_mut();
            t.recheck = true;
            t.quiet = true;
        });
    }
    split::after_sale(ui, st);
    sync_bar(ui);
    if ui.global::<CafeTablesState>().get_open() {
        refresh_map(ui, st);
    }
}

/// Chek sloti almashtirilganda (`select_cart_slot`, `refresh_cart_ui` dan OLDIN): stolga bog'langan slotga
/// qaytilganda bazadagi buyurtma o'zgargan bo'lsa (telefon taom qo'shgan) savat birlashtiriladi.
pub(crate) fn on_slot_entered(ui: &MainWindow, st: &mut AppState) {
    if !enabled() || bound().map(|b| b.slot) != Some(st.active_slot) {
        return;
    }
    match reconcile_bound(st) {
        Ok(Some(label)) => set_toast(ui, st, &format!("Stol {label}: telefondan taom qo'shildi"), false),
        Ok(None) => {}
        Err(err) => {
            tracing::warn!(error = %err, "Stol buyurtmasini bazadan o'qib bo'lmadi");
            request_recheck();
        }
    }
}

/// Holat taymeridan (250 ms): ofitsiant telefoni buyurtma qo'shgan bo'lsa (`cafe::waiter::version` o'zgardi) yoki
/// saqlash rad etilgan bo'lsa, stolga bog'langan savat (qaysi slotda bo'lmasin) bazadagi holat bilan birlashtiriladi
/// va ochiq xarita yangilanadi. Versiya faqat birlashtirish muvaffaqiyatli bo'lgandan keyin "ko'rildi" deb
/// belgilanadi — o'qish xatosi keyingi tikda qayta urinadi.
pub(crate) fn on_timer_tick(ui: &MainWindow, st: &mut AppState) {
    let v = crate::cafe::waiter::version();
    let (seen, recheck) = T.with(|t| {
        let t = t.borrow();
        (t.waiter_seen, t.recheck)
    });
    if seen == v && !recheck {
        return;
    }
    if !enabled() {
        T.with(|t| {
            let mut t = t.borrow_mut();
            t.waiter_seen = v;
            t.recheck = false;
        });
        return;
    }
    // Saqlash shu tikda yana rad etilsa (`refresh_cart_ui` -> `save_now`) bayroq qaytadan yoqiladi.
    let quiet = T.with(|t| {
        let mut t = t.borrow_mut();
        t.recheck = false;
        std::mem::take(&mut t.quiet)
    });
    match reconcile_bound(st) {
        Ok(changed) => {
            T.with(|t| t.borrow_mut().waiter_seen = v);
            if let Some(label) = changed {
                refresh_cart_ui(ui, st);
                let msg = if quiet {
                    format!("Stol {label}: to'langan qism stoldan olindi")
                } else {
                    format!("Stol {label}: telefondan taom qo'shildi")
                };
                set_toast(ui, st, &msg, false);
            }
        }
        Err(err) => {
            tracing::warn!(error = %err, "Stol buyurtmasini bazadan o'qib bo'lmadi");
            request_recheck();
        }
    }
    if seen != v {
        if ui.global::<CafeTablesState>().get_open() {
            refresh_map(ui, st);
        } else {
            sync_bar(ui);
        }
    }
}

/// Bog'langan stol savatini bazadagi ochiq buyurtma bilan moslaydi (qaysi slotda bo'lmasin). Qaytaradi: savat
/// o'zgargan bo'lsa stol nomi (chaqiruvchi UI ni yangilab, toast chiqaradi).
fn reconcile_bound(st: &mut AppState) -> Result<Option<String>, String> {
    let Some(b) = bound() else { return Ok(None) };
    let Some(cart) = st.carts.get(b.slot) else { return Ok(None) };
    let Some(r) = reconcile_cart(&st.db, &b, cart)? else { return Ok(None) };
    let slot = b.slot;
    let label = r.binding.table_label.clone();
    if let Some(c) = st.carts.get_mut(slot) {
        *c = r.cart;
    }
    if slot == st.active_slot {
        st.last_scanned_idx = None;
    }
    set_bound(Some(r.binding));
    Ok(r.changed.then_some(label))
}

/// [`reconcile_cart`] natijasi.
struct Reconciled {
    binding: Binding,
    cart: Vec<CartLine>,
    /// Savat (qatorlar, miqdorlar, izohlar) haqiqatan o'zgardimi.
    changed: bool,
}

/// Bazadagi buyurtma shu savat oxirgi ko'rgan holatdan farq qilsa (iz boshqa, yoki stolda telefon ochgan buyurtma
/// paydo bo'lgan): yangi savat = bazadagi qatorlar + kassaning saqlanmagan o'zgarishi (savat − asos). `None` =
/// hech narsa o'zgarmagan (yoki buyurtma yopilgan — keyingi saqlash yangisini ochadi).
fn reconcile_cart(db: &Database, b: &Binding, cart: &[CartLine]) -> Result<Option<Reconciled>, String> {
    let order = match b.order_id.as_deref() {
        Some(id) => db.cafe_open_order(id).map_err(|e| e.to_string())?.filter(|o| o.status == STATUS_OPEN),
        None => db.cafe_open_order_for_table(&b.table_id).map_err(|e| e.to_string())?,
    };
    let Some(order) = order else {
        // Bog'langan buyurtma boshqa yo'l bilan yopildi (oxirgi ajratilgan chek to'landi, boshqa stolga
        // birlashtirildi, hamma qator ko'chdi): savatda faqat kassaning saqlanmagan qo'shimchasi qoladi — eskirgan
        // qatorlar yangi buyurtma bo'lib qayta ochilmaydi.
        return Ok(b.order_id.is_some().then(|| closed_order_cart(db, b, cart)));
    };
    let same_order = b.order_id.as_deref() == Some(order.id.as_str());
    if same_order && b.db_fp == Some(lines_fingerprint(&order.lines)) {
        return Ok(None);
    }
    let mut binding = b.clone();
    if !same_order {
        binding.forget_order();
    }
    let local = cart_tuples(cart);
    let local_changed = qty_map(&local) != binding.base;
    // Variant (`+ `) qatorlari o'z taomidan keyin qolsin.
    let mods = db.cafe_modifier_product_ids().unwrap_or_default();
    // Kassir shu orada yozgan izoh ham kalitning bir qismi: eski izohli qator kamayadi, yangisi qo'shiladi.
    let merged = merge_lines(&order_tuples(&order), &binding.base, &local, &mods);
    let (new_cart, _skipped) = cart_from_tuples(db, &merged);
    let changed = cart_tuples(&new_cart) != local;
    let sig = cart_sig(&new_cart);
    binding.adopt(&order);
    // Kassaning o'zgarishi hali bazada yo'q: keyingi `save_now` uni yozadi.
    binding.last_sig = if local_changed { None } else { Some(sig) };
    Ok(Some(Reconciled { binding, cart: new_cart, changed }))
}

/// [`reconcile_cart`]: bog'langan buyurtma yopilgan. Yangi savat = savat − asos (bazada bo'lmagan qo'shimcha),
/// bog'lanish buyurtmasiz (stol tanlangan holda) qoladi.
fn closed_order_cart(db: &Database, b: &Binding, cart: &[CartLine]) -> Reconciled {
    let local = cart_tuples(cart);
    let mods = db.cafe_modifier_product_ids().unwrap_or_default();
    let rest = merge_lines(&[], &b.base, &local, &mods);
    let (new_cart, _skipped) = cart_from_tuples(db, &rest);
    let changed = cart_tuples(&new_cart) != local;
    let mut binding = b.clone();
    binding.forget_order();
    binding.last_sig = None;
    Reconciled { binding, cart: new_cart, changed }
}

// ------------------------------------------------------------------ savat <-> buyurtma

/// Bo'sh kod = kod yo'q (eski / telefon qatorlari). Kodning o'zi o'zgartirilmaydi (GS1 belgilari bilan aynan).
fn marking_of(code: &Option<String>) -> Option<String> {
    code.as_ref().filter(|c| !c.trim().is_empty()).cloned()
}

fn order_tuples(order: &OpenOrder) -> Vec<LineT> {
    order
        .lines
        .iter()
        .map(|l| {
            (
                l.product_id.clone(),
                l.sold_as_pack,
                l.qty,
                l.note.trim().to_string(),
                marking_of(&l.marking_code),
                crate::cafe::combos::picks_key(&l.combo_picks),
            )
        })
        .collect()
}

fn cart_tuples(cart: &[CartLine]) -> Vec<LineT> {
    cart.iter()
        .map(|l| (l.product.id.clone(), l.sold_as_pack, l.qty, l.note.trim().to_string(), marking_of(&l.marking_code), combo_key_of(l)))
        .collect()
}

fn qty_map(lines: &[LineT]) -> HashMap<Key, i64> {
    let mut m: HashMap<Key, i64> = HashMap::new();
    for l in lines {
        if l.2 > 0 {
            let e = m.entry(key_of(l)).or_insert(0);
            *e = e.saturating_add(l.2);
        }
    }
    m
}

/// Savat qatorlari -> ochiq buyurtma qatorlari: har qatorning o'z izohi va DataMatrix kodi bilan.
fn cart_inputs(cart: &[CartLine]) -> Vec<OpenOrderLineInput> {
    cart.iter()
        .map(|l| OpenOrderLineInput {
            product_id: l.product.id.clone(),
            sold_as_pack: l.sold_as_pack,
            qty: l.qty,
            note: l.note.clone(),
            marking_code: marking_of(&l.marking_code),
            combo_picks: l.combo.as_ref().map(|c| c.slot_picks()).unwrap_or_default(),
        })
        .collect()
}

/// Indeks: `start` dan boshlangan guruhning ("taom + uning `+ ` variant qatorlari") oxirgi qatoridan keyingisi.
/// `start` dan keyingi ketma-ket modifikator qatorlari shu guruhga tegishli.
fn group_end(lines: &[LineT], start: usize, mods: &HashSet<String>) -> usize {
    let mut end = start.saturating_add(1);
    while end < lines.len() && mods.contains(&lines[end].0) {
        end += 1;
    }
    end
}

/// `lines` dagi `key` taom qatorining (variant emas) `nth`-uchrashuvi; shuncha bo'lmasa birinchisi.
fn find_dish(lines: &[LineT], key: &Key, nth: usize, mods: &HashSet<String>) -> Option<usize> {
    let hits: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| !mods.contains(&l.0) && is_key(l, key))
        .map(|(i, _)| i)
        .collect();
    hits.get(nth).or(hits.first()).copied()
}

/// `qty` ni `key` ning birinchi qatoriga qo'shadi, yo'q bo'lsa oxiriga yangi qator.
fn add_to_first(out: &mut Vec<LineT>, key: &Key, qty: i64) {
    match out.iter().position(|l| is_key(l, key)) {
        Some(i) => out[i].2 = out[i].2.saturating_add(qty),
        None => out.push((key.0.clone(), key.1, qty, key.2.clone(), key.3.clone(), key.4.clone())),
    }
}

/// Kassir qatorning izohini yozgan / o'zgartirgan (kalit (L, "") -> (L, "piyozsiz")), shu orada telefon stolga
/// taom qo'shgan: kalit bo'yicha bu "eski izohli qator −1, yangi izohli +1" ko'rinadi va oddiy birlashtirish eski
/// qatorni o'chirib, yangisini OXIRIGA qo'shardi — taom o'z variant (`+ `) qatorlaridan ajralib qolardi. Bu yerda
/// shunday juftlar (bir mahsulot, blok va DataMatrix kodi, izoh boshqa; yangi kalit ortgan, eski kamaygan) bazadagi
/// o'sha qatorning JOYIDA yangi izohga o'tkaziladi: tartib va guruh saqlanadi, `deltas` shuncha kamayadi.
/// Qaysi qator: savatda shu qatordan oldin eski kalitli nechta taom qatori bo'lsa, bazadagi eski kalitning shu
/// tartibdagisi (izoh yozilganda boshqa qatorlar o'z kalitida qolgan). Bazadagi qator kattaroq bo'lsa (telefon
/// qo'shgan miqdor) faqat izohlangan qism yangi izoh oladi, qoldiq eski izoh bilan guruhdan keyin turadi.
fn rekey_noted_lines(out: &mut Vec<LineT>, deltas: &mut HashMap<Key, i64>, local: &[LineT], mods: &HashSet<String>) {
    for (i, l) in local.iter().enumerate() {
        if mods.contains(&l.0) {
            continue;
        }
        let new_k = key_of(l);
        let want = deltas.get(&new_k).copied().unwrap_or(0).min(l.2);
        if want <= 0 {
            continue;
        }
        let old_k = deltas
            .iter()
            .filter(|(k, d)| **d < 0 && k.0 == new_k.0 && k.1 == new_k.1 && k.3 == new_k.3 && k.4 == new_k.4 && k.2 != new_k.2)
            .map(|(k, _)| k.clone())
            .min();
        let Some(old_k) = old_k else { continue };
        let nth = local[..i].iter().filter(|x| !mods.contains(&x.0) && is_key(x, &old_k)).count();
        let Some(x) = find_dish(out, &old_k, nth, mods) else { continue };
        let removed = deltas.get(&old_k).copied().unwrap_or(0).saturating_neg();
        let take = want.min(removed).min(out[x].2);
        if take <= 0 {
            continue;
        }
        let rest = out[x].2 - take;
        let old_line = out[x].clone();
        out[x].2 = take;
        out[x].3 = new_k.2.clone();
        if rest > 0 {
            let g_end = group_end(out, x, mods);
            out.insert(g_end, with_qty(&old_line, rest));
        }
        if let Some(d) = deltas.get_mut(&new_k) {
            *d -= take;
        }
        if let Some(d) = deltas.get_mut(&old_k) {
            *d += take;
        }
    }
}

/// Bazadagi qatorlar + kassaning o'zgarishi (`local - base`, kalit bo'yicha). Kamaytirilgani birinchi qatorlardan
/// olinadi. Qo'shilgani (har kalitning savatdagi OXIRGI qatorlariga tegishli deb olinadi — yangi qatorlar oxiriga
/// qo'shiladi) savat guruhlari bo'yicha joylanadi: guruh = taom + undan keyingi ketma-ket modifikator (`mods`)
/// qatorlari. Butunlay yangi taom variantlari bilan bitta blok bo'lib oxiriga qo'shiladi; variantsiz yangi taom
/// shu taomning variantsiz qatoriga (yo'q bo'lsa oxiriga); mavjud taomga qo'shilgan variant shu taom guruhining
/// oxiriga (taom topilmasa oxiriga). Telefon qo'shgan qatorlar (o'z izohi bilan) shu bilan saqlanib qoladi.
/// Kalit izoh va DataMatrix kodini ham o'z ichiga oladi: izohli qatorga oddiy qator qo'shilmaydi, kodli qator hech
/// qachon boshqasiga qo'shilmaydi (bitta kod = bitta dona).
fn merge_lines(db_lines: &[LineT], base: &HashMap<Key, i64>, local: &[LineT], mods: &HashSet<String>) -> Vec<LineT> {
    let local_map = qty_map(local);
    let mut keys: Vec<Key> = Vec::new();
    for l in local {
        let k = key_of(l);
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    let mut rest: Vec<Key> = base.keys().filter(|k| !keys.contains(k)).cloned().collect();
    rest.sort();
    keys.extend(rest);
    let mut out: Vec<LineT> = db_lines.iter().filter(|l| l.2 > 0).cloned().collect();
    let mut deltas: HashMap<Key, i64> = keys
        .iter()
        .map(|k| (k.clone(), local_map.get(k).copied().unwrap_or(0) - base.get(k).copied().unwrap_or(0)))
        .collect();
    // Izohi o'zgargan qator joyida qoladi (o'chirib, oxiriga qo'shilmaydi): variantlari undan ajralmaydi.
    rekey_noted_lines(&mut out, &mut deltas, local, mods);
    let mut surplus: HashMap<Key, i64> = HashMap::new();
    for k in keys {
        let delta = deltas.get(&k).copied().unwrap_or(0);
        if delta > 0 {
            surplus.insert(k, delta);
        } else if delta < 0 {
            let mut left = -delta;
            while left > 0 {
                let Some(i) = out.iter().position(|l| is_key(l, &k)) else { break };
                let take = out[i].2.min(left);
                out[i].2 -= take;
                left -= take;
                if out[i].2 <= 0 {
                    out.remove(i);
                }
            }
        }
    }
    if surplus.is_empty() {
        return out;
    }
    // Har savat qatorining yangi (bazada yo'q) qismi: kalitning oxirgi qatorlaridan boshlab.
    let mut fresh = vec![0i64; local.len()];
    for (i, l) in local.iter().enumerate().rev() {
        if let Some(left) = surplus.get_mut(&key_of(l)) {
            let take = l.2.max(0).min(*left);
            fresh[i] = take;
            *left -= take;
        }
    }
    let mut seen: HashMap<Key, usize> = HashMap::new();
    let mut i = 0usize;
    while i < local.len() {
        let end = group_end(local, i, mods);
        let head: Key = key_of(&local[i]);
        if mods.contains(&head.0) {
            // Savat boshidagi taomsiz variantlar: bazadagi boshlang'ich taomsiz qatorlarga, aks holda oxiriga.
            for j in i..end {
                if fresh[j] <= 0 {
                    continue;
                }
                let lead = out.iter().position(|l| !mods.contains(&l.0)).unwrap_or(out.len());
                let kj = key_of(&local[j]);
                match (0..lead).find(|&y| kj.3.is_none() && is_key(&out[y], &kj)) {
                    Some(y) => out[y].2 = out[y].2.saturating_add(fresh[j]),
                    None => out.push(with_qty(&local[j], fresh[j])),
                }
            }
            i = end;
            continue;
        }
        let nth = {
            let n = seen.entry(head.clone()).or_insert(0);
            let v = *n;
            *n += 1;
            v
        };
        let whole_new = fresh[i] > 0 && fresh[i] >= local[i].2;
        let new_opts: Vec<usize> = (i + 1..end).filter(|&j| fresh[j] > 0).collect();
        if whole_new && !new_opts.is_empty() {
            // Yangi taom + variantlari — bitta blok.
            out.push(with_qty(&local[i], fresh[i]));
            for j in new_opts {
                out.push(with_qty(&local[j], fresh[j]));
            }
        } else if whole_new {
            // Kodli (DataMatrix) qator hech qachon qo'shilmaydi: bitta kod = bitta dona.
            let plain = (0..out.len()).find(|&x| {
                head.3.is_none() && !mods.contains(&out[x].0) && is_key(&out[x], &head) && group_end(&out, x, mods) == x + 1
            });
            match plain {
                Some(x) => out[x].2 = out[x].2.saturating_add(fresh[i]),
                None => out.push(with_qty(&local[i], fresh[i])),
            }
        } else {
            let dish = find_dish(&out, &head, nth, mods);
            if fresh[i] > 0 {
                match dish {
                    _ if head.3.is_some() => out.push(with_qty(&local[i], fresh[i])),
                    Some(x) => out[x].2 = out[x].2.saturating_add(fresh[i]),
                    None => add_to_first(&mut out, &head, fresh[i]),
                }
            }
            for j in new_opts {
                let qty = fresh[j];
                match dish {
                    Some(x) => {
                        // Variant shu taomdan keyin qo'yiladi: taom indeksi o'zgarmaydi.
                        let g_end = group_end(&out, x, mods);
                        let kj = key_of(&local[j]);
                        match (x + 1..g_end).find(|&y| kj.3.is_none() && is_key(&out[y], &kj)) {
                            Some(y) => out[y].2 = out[y].2.saturating_add(qty),
                            None => out.insert(g_end, with_qty(&local[j], qty)),
                        }
                    }
                    None => out.push(with_qty(&local[j], qty)),
                }
            }
        }
        i = end;
    }
    out
}

/// Qatorlardan savat (o'chirilgan / topilmagan mahsulotlar o'tkazib yuboriladi — ularning soni qaytariladi). Har
/// qatorning izohi, DataMatrix kodi va kombo tanlovi qatorga qaytadi.
fn cart_from_tuples(db: &Database, lines: &[LineT]) -> (Vec<CartLine>, usize) {
    let mut skipped = 0usize;
    let mut cart: Vec<CartLine> = Vec::with_capacity(lines.len());
    for (pid, as_pack, qty, note, marking, combo_key) in lines {
        match db.get_product_by_id(pid) {
            Ok(p) if p.is_active => {
                let as_pack = *as_pack && !p.is_weighed && p.pack_qty > 1;
                let combo = table_combo(db, pid, combo_key, as_pack);
                cart.push(CartLine { list_price: Default::default(),
                    product: p,
                    sold_as_pack: as_pack,
                    qty: (*qty).max(1),
                    marking_code: marking.clone(),
                    note: note.clone(),
                    combo,
                    variant_id: None,
                });
            }
            _ => skipped += 1,
        }
    }
    (cart, skipped)
}

/// Stol qatorining kombo tarkibi (tanlov saqlangan bo'lsa), checkout kabi jonli ta'rifdan, lekin almashtirish
/// narxi qator QO'SHILGANDAGI narx (`ComboSlotPick.surcharge`, checkout ham shuni oladi). Tanlovsiz qator (standart
/// tarkib, eski telefon, skaner) `None` bo'lib qoladi — u standart tarkib bilan sotiladi (avvalgidek). Kombo endi
/// aniqlanmasa (modul o'chgan, ta'rif o'chirilgan, o'qish xatosi) saqlangan tanlov o'zgarmasdan qoladi
/// (`unresolved_pick`): savat saqlanganda u `''` bo'lib yo'qolmaydi; narxga qo'shimcha qo'shilmaydi (checkout ham
/// oddiy mahsulot sifatida sotadi).
fn table_combo(db: &Database, product_id: &str, combo_key: &str, as_pack: bool) -> Option<crate::cafe::combos::ComboPick> {
    let picks = crate::cafe::combos::picks_from_key(combo_key);
    if picks.is_empty() {
        return None;
    }
    match db.cafe_combo_live_pick(product_id, &picks, as_pack) {
        Ok(Some(pick)) => Some(pick),
        Ok(None) | Err(_) => crate::cafe::combos::unresolved_pick(&picks, |id| db.get_product_by_id(id).ok().map(|p| p.name)),
    }
}

// ------------------------------------------------------------------ saqlash va yuklash

/// Savat izi: qatorlar, miqdorlar, izohlar va DataMatrix kodlari (izoh o'zgarsa ham saqlanadi).
fn cart_sig(cart: &[CartLine]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for l in cart {
        l.product.id.hash(&mut h);
        l.sold_as_pack.hash(&mut h);
        l.qty.hash(&mut h);
        l.note.hash(&mut h);
        l.marking_code.hash(&mut h);
        combo_key_of(l).hash(&mut h);
    }
    h.finish()
}

/// Bog'langan slot savatini stol buyurtmasiga yozadi. Birinchi taom bilan buyurtma ochiladi; savat bo'shab qolsa
/// va oshxonaga hali hech narsa ketmagan bo'lsa buyurtma o'zi bekor bo'ladi (stol bo'shaydi). Qaytaradi: order id.
/// Bazadagi qatorlar shu savat oxirgi ko'rgan holatdan farq qilsa (telefon taom qo'shgan) hech narsa yozilmaydi:
/// `Err(PHONE_ADDED_MSG)`, keyingi taymer tikida savat birlashtiriladi va qayta saqlanadi.
fn save_now(st: &AppState) -> Result<Option<String>, String> {
    let Some(b) = bound() else { return Ok(None) };
    let Some(cart) = st.carts.get(b.slot) else { return Ok(b.order_id) };
    let sig = cart_sig(cart);
    if b.last_sig == Some(sig) {
        return Ok(b.order_id);
    }
    let (mut b, conflict) = save_cart(&st.db, &st.actor_name(), b, cart)?;
    if conflict {
        // `last_sig` eskicha qoladi: birlashtirilgandan keyin yana saqlanadi.
        set_bound(Some(b));
        request_recheck();
        return Err(PHONE_ADDED_MSG.to_string());
    }
    b.last_sig = Some(sig);
    let id = b.order_id.clone();
    set_bound(Some(b));
    Ok(id)
}

/// [`save_now`] ning bazaga yozish qismi. Qaytaradi: yangilangan bog'lanish va `true` = bazadagi qatorlar o'zgargan
/// (hech narsa yozilmadi). Xato bo'lsa bog'lanish o'zgarmaydi.
fn save_cart(db: &Database, actor: &str, mut b: Binding, cart: &[CartLine]) -> Result<(Binding, bool), String> {
    let lines = cart_inputs(cart);
    let mut conflict = false;
    match b.order_id.clone() {
        None if lines.is_empty() => {}
        None => conflict = open_new(db, actor, &mut b, &lines)?,
        Some(id) => match db.cafe_open_order(&id).map_err(|e| e.to_string())? {
            Some(o) if o.status == STATUS_OPEN => {
                let fp = lines_fingerprint(&o.lines);
                if b.db_fp != Some(fp) {
                    conflict = true;
                } else if lines.is_empty() && !any_sent(&o) {
                    db.cafe_open_order_cancel(&id, "Bo'sh buyurtma (avtomatik)").map_err(|e| e.to_string())?;
                    b.forget_order();
                } else {
                    match db.cafe_open_order_save_lines_checked(&id, fp, &lines).map_err(|e| e.to_string())? {
                        Some(saved) => b.adopt(&saved),
                        None => conflict = true,
                    }
                }
            }
            // Savat shu buyurtma bilan mos edi, u esa boshqa yo'l bilan yopilgan (ajratilgan chek / birlashtirish):
            // hech narsa yozilmaydi, keyingi taymer tikida savat bazadan qayta quriladi (`closed_order_cart`).
            _ if b.db_fp.is_some() => conflict = true,
            // Buyurtma boshqa yo'l bilan yopilgan: savatda taom bo'lsa yangisi ochiladi.
            _ => {
                b.forget_order();
                if !lines.is_empty() {
                    conflict = open_new(db, actor, &mut b, &lines)?;
                }
            }
        },
    }
    Ok((b, conflict))
}

/// Bog'langan stolga yangi buyurtma ochib, qatorlarni yozadi. `Ok(true)` = telefon shu orada yangi buyurtmaga
/// yozib ulgurdi (qatorlar yozilmadi, birlashtiriladi).
fn open_new(db: &Database, actor: &str, b: &mut Binding, lines: &[OpenOrderLineInput]) -> Result<bool, String> {
    let o = db.cafe_open_order_create(&b.table_id, actor).map_err(|e| e.to_string())?;
    b.adopt(&o);
    match db.cafe_open_order_save_lines_checked(&o.id, lines_fingerprint(&o.lines), lines).map_err(|e| e.to_string())? {
        Some(saved) => {
            b.adopt(&saved);
            Ok(false)
        }
        None => Ok(true),
    }
}

/// Ochiq buyurtma qatorlarini `slot` savatiga yuklaydi (avvalgi savat almashtiriladi). Har qator o'z izohi va
/// DataMatrix kodi bilan alohida qator bo'lib qoladi. O'chirilgan mahsulotlar o'tkazib yuboriladi — ularning soni
/// qaytariladi.
fn load_order_into_slot(st: &mut AppState, slot: usize, order: &OpenOrder) -> usize {
    let (cart, skipped) = cart_from_tuples(&st.db, &order_tuples(order));
    if let Some(c) = st.carts.get_mut(slot) {
        *c = cart;
    }
    // Bonus mijozi avvalgi chekka tegishli edi: yangi stolga o'tmaydi.
    crate::callbacks::cafe_loyalty::forget_slot(slot);
    if slot == st.active_slot {
        st.last_scanned_idx = None;
    }
    skipped
}

/// Bog'langan stolni saqlab, savatni tozalaydi va stoldan ajraladi ("Saqlash" / boshqa stolga o'tish). Saqlab
/// bo'lmasa (masalan telefon taom qo'shgan) savat va bog'lanish o'z joyida qoladi — hech narsa yo'qolmaydi.
fn detach_and_clear(st: &mut AppState) -> Result<(), String> {
    save_now(st)?;
    if let Some(b) = bound() {
        if let Some(cart) = st.carts.get_mut(b.slot) {
            cart.clear();
        }
        // Saqlangan stolning bonus mijozi bo'shagan slotda qolmasin (keyingi stol uni olib ketmasin).
        crate::callbacks::cafe_loyalty::forget_slot(b.slot);
        st.last_scanned_idx = None;
    }
    set_bound(None);
    Ok(())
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
            if matches!(g.get_mode(), MODE_MOVE | MODE_MERGE | MODE_MOVE_LINES) {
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
            let combo = table_combo(db, &l.product_id, &crate::cafe::combos::picks_key(&l.combo_picks), as_pack);
            let line = CartLine { list_price: Default::default(), product: p, sold_as_pack: as_pack, qty: l.qty, marking_code: None, note: String::new(), combo, variant_id: None };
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
    // "Alohida chek" taomlari stol buyurtmasida turibdi: ular boshqa stolga yangi buyurtma bo'lib tushmasin.
    if split::part_slot() == Some(st.active_slot) {
        set_toast(ui, st, "Bu ajratilgan chek: avval to'lang yoki tozalang", true);
        return;
    }
    let current = bound();
    if let Some(b) = &current {
        if b.table_id == table.id && b.slot == st.active_slot {
            g.set_open(false);
            return;
        }
    }
    // Faol chekda stolsiz (yoki boshqa slotdagi stolga tegishli bo'lmagan) taomlar bor: ular hech qachon ustiga
    // yozilmaydi — faqat BO'SH stolga biriktiriladi, band stol rad etiladi.
    let walk_in = !st.active_cart().is_empty() && current.as_ref().map(|b| b.slot) != Some(st.active_slot);
    if walk_in {
        match st.db.cafe_open_order_for_table(&table.id) {
            Ok(None) => {}
            Ok(Some(_)) => {
                set_toast(ui, st, &format!("Stol {} band. Joriy buyurtmani to'lang yoki bo'sh stolni tanlang", table.label), true);
                return;
            }
            Err(err) => {
                set_toast(ui, st, &format!("Stolni o'qib bo'lmadi: {err}"), true);
                return;
            }
        }
        // Boshqa slotdagi stol saqlanib, o'sha slotdan ajraladi (faol chekka tegilmaydi).
        if let Some(b) = &current {
            if let Err(err) = detach_and_clear(st) {
                set_toast(ui, st, &format!("Stol {} saqlanmadi: {err}", b.table_label), true);
                refresh_cart_ui(ui, st);
                return;
            }
        }
        set_bound(Some(Binding::new(st.active_slot, &table.id, &table.label)));
        crate::callbacks::cafe::set_dine_in(ui);
        g.set_open(false);
        refresh_cart_ui(ui, st);
        let msg = format!("Buyurtma Stol {} ga biriktirildi", table.label);
        set_toast(ui, st, &msg, false);
        return;
    }
    if let Some(b) = &current {
        // Avvalgi stol saqlanadi, uning savati bo'shatiladi (faol chek bo'sh yoki o'sha stolning o'zi).
        if let Err(err) = detach_and_clear(st) {
            set_toast(ui, st, &format!("Stol {} saqlanmadi: {err}", b.table_label), true);
            refresh_cart_ui(ui, st);
            return;
        }
    }

    let slot = st.active_slot;
    match st.db.cafe_open_order_for_table(&table.id) {
        Ok(Some(order)) => {
            let skipped = load_order_into_slot(st, slot, &order);
            let mut b = Binding::new(slot, &table.id, &table.label);
            b.adopt(&order);
            // O'chirilgan mahsulot bo'lsa keyingi o'zgarishda bazadan ham tushadi.
            b.last_sig = st.carts.get(slot).map(|c| cart_sig(c.as_slice()));
            set_bound(Some(b));
            if skipped > 0 {
                set_toast(ui, st, &format!("Stol {}: {skipped} ta taom menyudan o'chirilgan, savatga qo'shilmadi", table.label), true);
            }
        }
        Ok(None) => set_bound(Some(Binding::new(slot, &table.id, &table.label))),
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
    split::register(ui, state);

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
            MODE_MERGE if bound().is_some_and(|b| b.order_id.is_some()) => MODE_MERGE,
            MODE_SETTINGS => MODE_SETTINGS,
            _ => MODE_NORMAL,
        };
        if mode != MODE_MOVE_LINES {
            split::forget_move();
        }
        g.set_mode(mode);
        g.set_status(
            match mode {
                MODE_MOVE => "Qaysi bo'sh stolga ko'chiramiz? Stolni bosing",
                MODE_MERGE => "Qaysi band stolni shu stolga qo'shamiz? Stolni bosing",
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
            MODE_MERGE => split::merge_into_bound(&ui, &mut st, &table_id),
            MODE_MOVE_LINES => split::move_lines_to(&ui, &mut st, &table_id),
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
        let screen_only = f.is_cafe() && f.kds;
        if !crate::cafe::kitchen::printing_configured(&st.db, &f) && !screen_only {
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
        // Faqat tezkor oldindan tekshiruv: haqiqiy surat (nima yuborilmagan) fon oqimida, umumiy oshxona qulfi
        // ICHIDA olinadi, chop etiladi va "yuborildi" deb yoziladi — telefon bilan bir vaqtda ikki marta chiqmaydi.
        if unsent_lines(&order).is_empty() {
            set_toast(&ui, &mut st, "Oshxonaga yangi taom yo'q", false);
            return;
        }
        let to_kitchen = match st.db.cafe_open_order_kitchen_round(&order) {
            Ok(r) => crate::cafe::kitchen::has_kitchen_lines(&r),
            Err(err) => {
                set_toast(&ui, &mut st, &format!("Oshxona chekini tayyorlab bo'lmadi: {err}"), true);
                return;
            }
        };
        let label = order.table_label.clone();
        g.set_sending(true);
        if to_kitchen {
            set_toast(&ui, &mut st, &format!("Stol {label}: oshxonaga yuborilmoqda..."), false);
        }
        // Shu paytdan bosqich yozilguncha bu stolni to'lab bo'lmaydi (`checkout_blocked`).
        let flight = RoundInFlight::begin(&order_id);
        let db = st.db.clone();
        let cashier = st.actor_name();
        let ui_weak = ui.as_weak();
        std::thread::spawn(move || {
            let res = crate::cafe::kitchen::send_open_order_round(&db, &f, &order_id, &cashier);
            drop(flight);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = ui_weak.upgrade() else { return };
                ui.global::<CafeTablesState>().set_sending(false);
                let cg = ui.global::<CafeState>();
                let (is_err, text) = match res {
                    RoundResult::Printed { record_err: None } => {
                        cg.set_kitchen_error("".into());
                        (false, format!("Stol {label}: oshxonaga chop etildi"))
                    }
                    RoundResult::Printed { record_err: Some(e) } => {
                        cg.set_kitchen_error("".into());
                        (true, format!("Stol {label}: chek chiqdi, lekin belgilanmadi: {e}"))
                    }
                    RoundResult::ToScreen { record_err: None } => (false, format!("Stol {label}: oshxona ekraniga yuborildi")),
                    RoundResult::ToScreen { record_err: Some(e) } => {
                        (true, format!("Stol {label}: oshxona ekraniga yuborilmadi: {e}. Qayta yuboring"))
                    }
                    RoundResult::DrinksOnly => (false, "Bu bosqichda oshxonaga taom yo'q (faqat ichimlik)".to_string()),
                    RoundResult::Nothing => (false, format!("Stol {label}: oshxonaga yangi taom yo'q")),
                    RoundResult::NotConfigured => {
                        (true, "Oshxona printeri sozlanmagan (Ombor > Sozlamalar > Biznes turi)".to_string())
                    }
                    RoundResult::Failed(message) => {
                        cg.set_kitchen_error(format!("Oshxona printeri: xato (Stol {label})").into());
                        (true, format!("Stol {label}: oshxona cheki chiqmadi ({message}). Qayta yuboring"))
                    }
                };
                ui.set_toast_is_error(is_err);
                ui.set_toast_message(text.into());
            });
        });
        if !to_kitchen {
            // Faqat ichimliklar: chek chiqmaydi (fon oqimi faqat "yuborildi" deb yozadi), kassir stolda qoladi.
            return;
        }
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
                crate::callbacks::cafe_loyalty::forget_slot(st.active_slot);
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
    use crate::cafe::waiter::{WaiterAppend, WaiterLineInput};
    use crate::db::products::UpsertProductInput;

    fn product(db: &Database, name: &str, barcode: &str) -> crate::db::products::Product {
        db.upsert_product(UpsertProductInput {
            id: None,
            name: name.into(),
            barcode: barcode.into(),
            pack_barcode: None,
            category: "Taomlar".into(),
            pack_qty: 1,
            stock_qty: 50,
            min_stock_qty: 0,
            cost_price: 10_000,
            sale_price: 20_000,
            pack_sale_price: None,
            is_marked: false,
        })
        .expect("product")
    }

    fn cl(p: &crate::db::products::Product, qty: i64) -> CartLine {
        CartLine { list_price: Default::default(), product: p.clone(), sold_as_pack: false, qty, marking_code: None, note: String::new(), combo: None, variant_id: None }
    }

    fn table(db: &Database, label: &str) -> crate::cafe::open_orders::CafeTable {
        db.cafe_table_upsert(&CafeTableInput { label: label.into(), seats: 4, ..Default::default() }).expect("table")
    }

    fn phone(db: &Database, table_id: &str, request: &str, lines: &[(&str, i64, &str)]) {
        db.cafe_waiter_append(&WaiterAppend {
            client_request_id: request.into(),
            table_id: table_id.into(),
            waiter: "Ofitsiant".into(),
            lines: lines
                .iter()
                .map(|(pid, qty, note)| WaiterLineInput { product_id: pid.to_string(), qty: *qty, note: note.to_string(), ..Default::default() })
                .collect(),
            ..Default::default()
        })
        .expect("phone order");
    }

    fn t(pid: &str, qty: i64) -> LineT {
        (pid.to_string(), false, qty, String::new(), None, String::new())
    }

    /// A line with a dish note.
    fn tn(pid: &str, qty: i64, note: &str) -> LineT {
        (pid.to_string(), false, qty, note.to_string(), None, String::new())
    }

    /// A DataMatrix-marked line.
    fn tm(pid: &str, code: &str) -> LineT {
        (pid.to_string(), false, 1, String::new(), Some(code.to_string()), String::new())
    }

    #[test]
    fn slot_hooks_follow_the_bound_receipt() {
        let b = |slot| Binding::new(slot, "t", "5");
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

    #[test]
    fn a_slot_bound_to_an_open_order_is_not_persisted_as_a_held_receipt() {
        T.with(|x| x.borrow_mut().enabled = true);
        set_bound(Some(Binding::new(1, "t", "5")));
        assert_eq!(open_order_slot(), None, "no order yet: the walk-in receipt is still persisted");
        let mut b = Binding::new(1, "t", "5");
        b.order_id = Some("o".into());
        set_bound(Some(b));
        assert_eq!(open_order_slot(), Some(1), "the open order lives in SQLite: not a held receipt");
        T.with(|x| x.borrow_mut().enabled = false);
        assert_eq!(open_order_slot(), None, "module off: inert");
        forget_all();
    }

    #[test]
    fn merge_keeps_phone_lines_and_the_cashiers_unsaved_change() {
        // phone added a cola; the cashier (unsaved) went from 2 to 3 lavash
        let base = qty_map(&[t("L", 2)]);
        let merged = merge_lines(&[t("L", 2), t("C", 1)], &base, &[t("L", 3)], &HashSet::new());
        assert_eq!(merged, vec![t("L", 3), t("C", 1)]);
        // the cashier removed the hot-dog; the phone's cola stays
        let base = qty_map(&[t("L", 2), t("H", 1)]);
        let merged = merge_lines(&[t("L", 2), t("H", 1), t("C", 1)], &base, &[t("L", 2)], &HashSet::new());
        assert_eq!(merged, vec![t("L", 2), t("C", 1)]);
        // a reduction comes off the first (the till's) line, the phone's own line (with its note) stays
        let base = qty_map(&[t("L", 2)]);
        let merged = merge_lines(&[t("L", 2), tn("L", 1, "piyozsiz")], &base, &[t("L", 1)], &HashSet::new());
        assert_eq!(merged, vec![t("L", 1), tn("L", 1, "piyozsiz")]);
        // nothing local: exactly the stored lines
        let merged = merge_lines(&[t("L", 2), t("C", 1)], &HashMap::new(), &[], &HashSet::new());
        assert_eq!(merged, vec![t("L", 2), t("C", 1)]);
    }

    fn base_of(lines: &[LineT]) -> HashMap<Key, i64> {
        qty_map(lines)
    }

    fn mods(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn an_option_added_to_a_dish_on_the_order_stays_right_after_that_dish() {
        let m = mods(&["Ch", "S"]);
        // the order had a lavash, the phone added a cola; the cashier (unsaved) added cheese to the lavash
        let merged = merge_lines(&[t("L", 1), t("C", 1)], &base_of(&[t("L", 1)]), &[t("L", 1), t("Ch", 1)], &m);
        assert_eq!(merged, vec![t("L", 1), t("Ch", 1), t("C", 1)]);
        // an option on the SECOND lavash goes after that lavash's group
        let stored = [t("L", 1), t("Ch", 1), t("L", 1), t("C", 1)];
        let local = [t("L", 1), t("Ch", 1), t("L", 1), t("S", 1)];
        let merged = merge_lines(&stored, &base_of(&stored[..3]), &local, &m);
        assert_eq!(merged, vec![t("L", 1), t("Ch", 1), t("L", 1), t("S", 1), t("C", 1)]);
        // one more of an option the dish already has: same line
        let stored = [t("L", 1), t("Ch", 1), t("C", 1)];
        let merged = merge_lines(&stored, &base_of(&stored[..2]), &[t("L", 1), t("Ch", 2)], &m);
        assert_eq!(merged, vec![t("L", 1), t("Ch", 2), t("C", 1)]);
        // the dish is gone from the stored order: the option goes to the end
        let merged = merge_lines(&[t("C", 1)], &base_of(&[t("L", 1)]), &[t("L", 1), t("Ch", 1)], &m);
        assert_eq!(merged, vec![t("C", 1), t("Ch", 1)]);
    }

    #[test]
    fn a_new_dish_with_options_is_merged_as_one_group() {
        let m = mods(&["Ch"]);
        // a second lavash with cheese (new group) next to the stored plain lavash and the phone's cola
        let merged = merge_lines(&[t("L", 1), t("C", 1)], &base_of(&[t("L", 1)]), &[t("L", 1), t("L", 1), t("Ch", 1)], &m);
        assert_eq!(merged, vec![t("L", 1), t("C", 1), t("L", 1), t("Ch", 1)]);
        // a plain lavash does not join the lavash-with-cheese line
        let stored = [t("L", 1), t("Ch", 1), t("C", 1)];
        let merged = merge_lines(&stored, &base_of(&stored[..2]), &[t("L", 1), t("Ch", 1), t("L", 1)], &m);
        assert_eq!(merged, vec![t("L", 1), t("Ch", 1), t("C", 1), t("L", 1)]);
        // ...but joins a plain lavash line
        let stored = [t("L", 1), t("Ch", 1), t("L", 2), t("C", 1)];
        let local = [t("L", 1), t("Ch", 1), t("L", 2), t("L", 1)];
        let merged = merge_lines(&stored, &base_of(&stored[..3]), &local, &m);
        assert_eq!(merged, vec![t("L", 1), t("Ch", 1), t("L", 3), t("C", 1)]);
        // no modifiers known: the old key-only merge
        let merged = merge_lines(&[t("L", 1), t("C", 1)], &base_of(&[t("L", 1)]), &[t("L", 2)], &HashSet::new());
        assert_eq!(merged, vec![t("L", 2), t("C", 1)]);
    }

    #[test]
    fn a_stale_cart_never_deletes_phone_dishes() {
        let db = Database::open_in_memory().expect("db");
        let tb = table(&db, "5");
        let lavash = product(&db, "Lavash", "4780000002001");
        let cola = product(&db, "Cola", "4780000002002");
        // the kassa opens the table with 2 lavash
        let (b, conflict) = save_cart(&db, "Ali", Binding::new(0, &tb.id, &tb.label), &[cl(&lavash, 2)]).expect("save");
        assert!(!conflict);
        let order_id = b.order_id.clone().expect("order opened");
        // a waiter phone adds a cola
        phone(&db, &tb.id, "r1", &[(cola.id.as_str(), 1, "")]);

        // the cashier adds a lavash on the stale cart: refused, the cola stays in the database
        let cart = vec![cl(&lavash, 3)];
        let (b2, conflict) = save_cart(&db, "Ali", b.clone(), &cart).expect("save");
        assert!(conflict);
        let stored = db.cafe_open_order(&order_id).expect("read").expect("order");
        assert_eq!(order_tuples(&stored), vec![t(&lavash.id, 2), t(&cola.id, 1)]);

        // merged: the stored lines + the cashier's unsaved +1 lavash
        let r = reconcile_cart(&db, &b2, &cart).expect("reconcile").expect("changed");
        assert!(r.changed);
        assert_eq!(cart_tuples(&r.cart), vec![t(&lavash.id, 3), t(&cola.id, 1)]);
        assert_eq!(r.binding.last_sig, None, "the cashier's +1 still has to be written");
        let (b3, conflict) = save_cart(&db, "Ali", r.binding, &r.cart).expect("save");
        assert!(!conflict);
        let stored = db.cafe_open_order(&order_id).expect("read").expect("order");
        assert_eq!(order_tuples(&stored), vec![t(&lavash.id, 3), t(&cola.id, 1)]);
        // nothing changed since: no reload
        assert!(reconcile_cart(&db, &b3, &r.cart).expect("reconcile").is_none());

        // the kitchen marking a round sent does not count as a change
        db.cafe_open_order_add_sent(&order_id, &[(lavash.id.clone(), false, 3)]).expect("sent");
        assert!(reconcile_cart(&db, &b3, &r.cart).expect("reconcile").is_none());
    }

    #[test]
    fn a_phone_order_on_a_chosen_table_joins_the_walk_in_cart() {
        let db = Database::open_in_memory().expect("db");
        let tb = table(&db, "6");
        let lavash = product(&db, "Lavash", "4780000002011");
        let cola = product(&db, "Cola", "4780000002012");
        // the table was chosen for a walk-in cart (no order yet), then a phone opened the order on it
        let b = Binding::new(0, &tb.id, &tb.label);
        phone(&db, &tb.id, "r2", &[(cola.id.as_str(), 2, "")]);
        let r = reconcile_cart(&db, &b, &[cl(&lavash, 1)]).expect("reconcile").expect("changed");
        assert_eq!(cart_tuples(&r.cart), vec![t(&cola.id, 2), t(&lavash.id, 1)]);
        assert!(r.binding.order_id.is_some() && r.binding.last_sig.is_none());
        let (_, conflict) = save_cart(&db, "Ali", r.binding, &r.cart).expect("save");
        assert!(!conflict);
        let stored = db.cafe_open_order_for_table(&tb.id).expect("read").expect("order");
        assert_eq!(order_tuples(&stored), vec![t(&cola.id, 2), t(&lavash.id, 1)]);
    }

    #[test]
    fn every_line_keeps_its_own_note_through_load_save_and_rebuild() {
        let db = Database::open_in_memory().expect("db");
        let tb = table(&db, "7");
        let lavash = product(&db, "Lavash", "4780000002021");
        let cola = product(&db, "Cola", "4780000002022");
        phone(&db, &tb.id, "r3", &[(lavash.id.as_str(), 1, "piyozsiz"), (lavash.id.as_str(), 1, "achchiq"), (lavash.id.as_str(), 1, "")]);
        let r = reconcile_cart(&db, &Binding::new(0, &tb.id, &tb.label), &[]).expect("reconcile").expect("loaded");
        let cart_notes = |cart: &[CartLine]| cart.iter().map(|l| l.note.clone()).collect::<Vec<_>>();
        assert_eq!(cart_notes(r.cart.as_slice()), ["piyozsiz", "achchiq", ""], "each cart line carries its own note");

        // the cashier adds a cola: every lavash line keeps its own note
        let mut cart = r.cart.clone();
        cart.push(cl(&cola, 1));
        let (b, conflict) = save_cart(&db, "Ali", r.binding, &cart).expect("save");
        assert!(!conflict);
        let stored = db.cafe_open_order_for_table(&tb.id).expect("read").expect("order");
        let notes: Vec<&str> = stored.lines.iter().map(|l| l.note.as_str()).collect();
        assert_eq!(notes, vec!["piyozsiz", "achchiq", "", ""]);

        // the cashier rewrites the note of the SECOND lavash only: the other lines are untouched
        cart[1].note = "achchiq emas".into();
        let (b, conflict) = save_cart(&db, "Ali", b, &cart).expect("save");
        assert!(!conflict);
        let stored = db.cafe_open_order_for_table(&tb.id).expect("read").expect("order");
        let notes: Vec<&str> = stored.lines.iter().map(|l| l.note.as_str()).collect();
        assert_eq!(notes, vec!["piyozsiz", "achchiq emas", "", ""]);

        // the table is re-opened (cart rebuilt from the open order): the notes come back per line
        let (rebuilt, skipped) = cart_from_tuples(&db, &order_tuples(&stored));
        assert_eq!(skipped, 0);
        assert_eq!(cart_notes(rebuilt.as_slice()), ["piyozsiz", "achchiq emas", "", ""]);
        assert_eq!(cart_sig(&rebuilt), cart_sig(&cart), "rebuilt cart = saved cart: no needless re-save");

        // the kitchen round and the paid ticket see one line per note
        let round = db.cafe_open_order_kitchen_round(&stored).expect("round");
        let ticket: Vec<(&str, i64, &str)> = round.lines.iter().map(|l| (l.name.as_str(), l.qty, l.note.as_str())).collect();
        assert_eq!(ticket, vec![("Lavash", 1, "piyozsiz"), ("Lavash", 1, "achchiq emas"), ("Lavash", 1, ""), ("Cola", 1, "")]);

        // a phone adds a plain lavash while the cashier (unsaved) noted the third one: both survive, separately
        phone(&db, &tb.id, "r4", &[(lavash.id.as_str(), 1, "")]);
        let mut local = cart.clone();
        local[2].note = "sousiz".into();
        let r = reconcile_cart(&db, &b, &local).expect("reconcile").expect("merged");
        let got: Vec<(String, String)> = r.cart.iter().map(|l| (l.product.name.clone(), l.note.clone())).collect();
        // the noted lavash stays in its place (it is not moved to the end of the order)
        let want: Vec<(String, String)> = [("Lavash", "piyozsiz"), ("Lavash", "achchiq emas"), ("Lavash", "sousiz"), ("Cola", ""), ("Lavash", "")]
            .iter()
            .map(|(n, note)| (n.to_string(), note.to_string()))
            .collect();
        assert_eq!(got, want);
        assert_eq!(r.binding.last_sig, None, "the cashier's note still has to be written");
    }

    #[test]
    fn a_note_edited_while_a_phone_adds_keeps_the_dish_with_its_options_and_in_place() {
        let m = mods(&["Ch", "S"]);
        // stored: lavash + cheese, cola; the phone then added a hot-dog. The cashier (unsaved) noted the lavash.
        let stored = [t("L", 1), t("Ch", 1), t("C", 1), t("H", 1)];
        let merged = merge_lines(&stored, &base_of(&stored[..3]), &[tn("L", 1, "piyozsiz"), t("Ch", 1), t("C", 1)], &m);
        assert_eq!(merged, vec![tn("L", 1, "piyozsiz"), t("Ch", 1), t("C", 1), t("H", 1)]);
        // the SECOND of two plain lavash groups is noted: that group gets the note, the first is untouched
        let stored = [t("L", 1), t("Ch", 1), t("L", 1), t("S", 1), t("H", 1)];
        let local = [t("L", 1), t("Ch", 1), tn("L", 1, "achchiq"), t("S", 1)];
        let merged = merge_lines(&stored, &base_of(&stored[..4]), &local, &m);
        assert_eq!(merged, vec![t("L", 1), t("Ch", 1), tn("L", 1, "achchiq"), t("S", 1), t("H", 1)]);
        // a note rewritten ("a" -> "b") behaves the same
        let stored = [tn("L", 1, "a"), t("Ch", 1), t("H", 1)];
        let merged = merge_lines(&stored, &base_of(&stored[..2]), &[tn("L", 1, "b"), t("Ch", 1)], &m);
        assert_eq!(merged, vec![tn("L", 1, "b"), t("Ch", 1), t("H", 1)]);
        // the note removed again ("a" -> "") also stays in place
        let merged = merge_lines(&stored, &base_of(&stored[..2]), &[t("L", 1), t("Ch", 1)], &m);
        assert_eq!(merged, vec![t("L", 1), t("Ch", 1), t("H", 1)]);
        // the stored line is bigger than the noted cart line: only the noted part changes, the rest follows the group
        let stored = [t("L", 3), t("Ch", 1)];
        let merged = merge_lines(&stored, &base_of(&[t("L", 2), t("Ch", 1)]), &[tn("L", 2, "sousiz"), t("Ch", 1)], &m);
        assert_eq!(merged, vec![tn("L", 2, "sousiz"), t("Ch", 1), t("L", 1)]);
        // no modifiers known: still in place
        let stored = [t("L", 1), t("C", 1), t("H", 1)];
        let merged = merge_lines(&stored, &base_of(&stored[..2]), &[tn("L", 1, "x"), t("C", 1)], &HashSet::new());
        assert_eq!(merged, vec![tn("L", 1, "x"), t("C", 1), t("H", 1)]);
        // a note AND one more piece: the noted line is renamed in place, the extra is an ordinary addition
        let stored = [t("L", 1), t("Ch", 1), t("H", 1)];
        let merged = merge_lines(&stored, &base_of(&stored[..2]), &[tn("L", 2, "x"), t("Ch", 1)], &m);
        assert_eq!(merged, vec![tn("L", 2, "x"), t("Ch", 1), t("H", 1)]);
    }

    #[test]
    fn a_plain_addition_never_joins_a_line_with_a_note() {
        // stored: a "piyozsiz" lavash (phone) and a cola; the cashier (unsaved) added a plain lavash
        let merged = merge_lines(&[tn("L", 1, "piyozsiz"), t("C", 1)], &qty_map(&[t("C", 1)]), &[t("C", 1), t("L", 1)], &HashSet::new());
        assert_eq!(merged, vec![tn("L", 1, "piyozsiz"), t("C", 1), t("L", 1)]);
        // ...but one more "piyozsiz" joins the "piyozsiz" line
        let stored = [tn("L", 1, "piyozsiz"), t("C", 1)];
        let merged = merge_lines(&stored, &qty_map(&stored[..1]), &[tn("L", 2, "piyozsiz")], &HashSet::new());
        assert_eq!(merged, vec![tn("L", 2, "piyozsiz"), t("C", 1)]);
    }

    #[test]
    fn marked_lines_keep_their_code_and_are_never_merged() {
        // stored: a marked beer (code A) and a phone cola; the cashier (unsaved) scanned a second beer (code B)
        let stored = [tm("B", "A1"), t("C", 1)];
        let merged = merge_lines(&stored, &qty_map(&stored[..1]), &[tm("B", "A1"), tm("B", "B2")], &HashSet::new());
        assert_eq!(merged, vec![tm("B", "A1"), t("C", 1), tm("B", "B2")]);
        // removing code A takes exactly that line away
        let merged = merge_lines(&stored, &qty_map(&stored[..1]), &[], &HashSet::new());
        assert_eq!(merged, vec![t("C", 1)]);
    }

    #[test]
    fn a_marking_code_survives_saving_and_rebuilding_the_table_cart() {
        let db = Database::open_in_memory().expect("db");
        let tb = table(&db, "8");
        let beer = product(&db, "Pivo", "4780000002031");
        let mut a = cl(&beer, 1);
        a.marking_code = Some("0104780000002031215abc".into());
        let mut b2 = cl(&beer, 1);
        b2.marking_code = Some("0104780000002031215xyz".into());
        let cart = vec![a, b2, cl(&beer, 2)];
        let (b, conflict) = save_cart(&db, "Ali", Binding::new(0, &tb.id, &tb.label), &cart).expect("save");
        assert!(!conflict);
        let stored = db.cafe_open_order(&b.order_id.clone().expect("order")).expect("read").expect("order");
        let codes: Vec<Option<&str>> = stored.lines.iter().map(|l| l.marking_code.as_deref()).collect();
        assert_eq!(codes, vec![Some("0104780000002031215abc"), Some("0104780000002031215xyz"), None]);

        // rebuilt from the open order: the codes come back on their own one-piece lines
        let (rebuilt, _) = cart_from_tuples(&db, &order_tuples(&stored));
        let got: Vec<(i64, Option<&str>)> = rebuilt.iter().map(|l| (l.qty, l.marking_code.as_deref())).collect();
        assert_eq!(got, vec![(1, Some("0104780000002031215abc")), (1, Some("0104780000002031215xyz")), (2, None)]);
        assert!(reconcile_cart(&db, &b, &rebuilt).expect("reconcile").is_none(), "nothing changed in the database");
    }

    #[test]
    fn combo_picks_survive_saving_and_rebuilding_the_table_cart_and_stay_separate_lines() {
        use crate::cafe::combos::{ComboSlotInput, ComboSwapInput};
        let db = Database::open_in_memory().expect("db");
        let mut f = CafeFeatures::preset("fastfood");
        f.combos = true;
        f.sell_without_stock = true;
        f.tables = true;
        f.save(&db).expect("features");
        let tb = table(&db, "9");
        let burger = product(&db, "Burger", "4780000300014");
        let cola = product(&db, "Cola", "4780000300021");
        let fanta = product(&db, "Fanta", "4780000300038");
        let kombo = product(&db, "Kombo", "4780000300045");
        db.cafe_combo_save(
            &kombo.id,
            &[
                ComboSlotInput { name: String::new(), qty: 1, default_product_id: burger.id.clone(), swaps: vec![] },
                ComboSlotInput {
                    name: "Ichimlik".into(),
                    qty: 1,
                    default_product_id: cola.id.clone(),
                    swaps: vec![ComboSwapInput { product_id: fanta.id.clone(), surcharge: 3_000 }],
                },
            ],
        )
        .expect("combo");
        let kombo = db.get_product_by_id(&kombo.id).expect("kombo");
        let def = db.cafe_combo(&kombo.id).expect("read").expect("def");
        let with_fanta = crate::cafe::combos::resolve_pick(
            &def,
            &[crate::cafe::combos::ComboSlotPick { slot_no: def.slots[1].slot_no, product_id: fanta.id.clone(), surcharge: None }],
        );
        let mut picked = cl(&kombo, 2);
        picked.combo = Some(with_fanta.clone());
        let mut plain = cl(&kombo, 1);
        plain.combo = Some(crate::cafe::combos::resolve_pick(&def, &[]));
        // A till combo confirmed with every default (explicitly) keys like a phone line without picks: one line.
        let mut explicit = cl(&kombo, 1);
        explicit.combo = Some(crate::cafe::combos::resolve_pick(
            &def,
            &[
                crate::cafe::combos::ComboSlotPick { slot_no: def.slots[0].slot_no, product_id: burger.id.clone(), surcharge: None },
                crate::cafe::combos::ComboSlotPick { slot_no: def.slots[1].slot_no, product_id: cola.id.clone(), surcharge: None },
            ],
        ));
        assert_eq!(combo_key_of(&plain), "");
        assert_eq!(combo_key_of(&explicit), "");
        let cart = vec![picked, plain];
        let (b, conflict) = save_cart(&db, "Ali", Binding::new(0, &tb.id, &tb.label), &cart).expect("save");
        assert!(!conflict);
        let stored = db.cafe_open_order(&b.order_id.clone().expect("order")).expect("read").expect("order");
        assert_eq!(stored.lines.len(), 2, "different picks are different lines");
        assert_eq!(stored.lines[0].combo_picks, with_fanta.slot_picks());

        // rebuilt: the pick (and its surcharge) comes back, nothing looks changed
        let (rebuilt, _) = cart_from_tuples(&db, &order_tuples(&stored));
        assert_eq!(rebuilt[0].combo.as_ref(), Some(&with_fanta));
        assert_eq!(rebuilt[0].unit_price(), 20_000 + 3_000);
        assert_eq!(rebuilt[1].unit_price(), 20_000);
        assert_eq!(cart_sig(&rebuilt), cart_sig(&cart));
        assert!(reconcile_cart(&db, &b, &rebuilt).expect("reconcile").is_none(), "nothing changed in the database");
        // the kitchen round prints the picked drink
        let round = db.cafe_open_order_kitchen_round(&stored).expect("round");
        assert_eq!(round.lines[0].components.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Burger", "Fanta"]);
        assert_eq!(round.lines[1].components.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Burger", "Cola"]);

        // The owner raises the Fanta surcharge later: the table line keeps the price it was added with (the pick
        // carries the snapshot, checkout charges the same), the stored text does not change.
        db.cafe_combo_save(
            &kombo.id,
            &[
                ComboSlotInput { name: String::new(), qty: 1, default_product_id: burger.id.clone(), swaps: vec![] },
                ComboSlotInput {
                    name: "Ichimlik".into(),
                    qty: 1,
                    default_product_id: cola.id.clone(),
                    swaps: vec![ComboSwapInput { product_id: fanta.id.clone(), surcharge: 5_000 }],
                },
            ],
        )
        .expect("combo");
        let (rebuilt, _) = cart_from_tuples(&db, &order_tuples(&stored));
        assert_eq!(rebuilt[0].unit_price(), 20_000 + 3_000, "add-time surcharge");
        assert_eq!(order_total(&db, &stored).0, 2 * 23_000 + 20_000);
        assert_eq!(cart_tuples(&rebuilt), order_tuples(&stored), "same keys: nothing to re-save");

        // Combos switched off: the line is priced plainly (as checkout sells it), but its stored pick survives a
        // save instead of being written back as ''.
        f.combos = false;
        f.save(&db).expect("features");
        let (rebuilt, _) = cart_from_tuples(&db, &order_tuples(&stored));
        assert_eq!(rebuilt[0].unit_price(), 20_000);
        assert_eq!(combo_key_of(&rebuilt[0]), crate::cafe::combos::picks_key(&stored.lines[0].combo_picks));
        assert_eq!(cart_inputs(&rebuilt)[0].combo_picks, stored.lines[0].combo_picks);
    }
}
