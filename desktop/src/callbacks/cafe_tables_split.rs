//! Kafe stollari: "Hisobni bo'lish" (qator / miqdor bo'yicha "Alohida chek" va "Teng bo'lish"), "Birlashtirish" va
//! "Qatorni ko'chirish" — kassa UI. `cafe_tables` ning ichki moduli (bog'lanish, saqlash, birlashtirish
//! yordamchilaridan foydalanadi). Baza qismi: `cafe::table_split`. Spec: 2026-12-28-cafe-split-merge.md.
//!
//! - "Alohida chek": tanlangan qism yangi chek slotiga tushadi (`Part`). U odatdagi checkout bilan to'lanadi;
//!   `fill_checkout_meta` chek qatorlarini stol qatorlariga bog'laydi (`open_order_take`), sotuv tranzaksiyasi esa
//!   ularni stoldan ayiradi. Slot diskka yozilmaydi (taomlar stolda turibdi).
//! - "Teng bo'lish": faqat pul — N ulush (qoldiq oxirgisiga), har biri naqd / karta deb belgilanadi, "Yakunlash" =
//!   bitta odatdagi sotuv (karta maydoni = karta ulushlari). Holat faqat xotirada.
//! - Inert: `tables` moduli o'chiq bo'lsa ota modul ilgaklari bu yerga kelmaydi (hammasi `enabled()` dan keyin).
use super::*;
use crate::cafe::open_orders::OpenOrderLine;
use crate::cafe::table_split::{equal_parts, group_picks, line_groups, LinePick, OpenOrderTake, MAX_EQUAL_PARTS};
use std::ops::Range;

/// "Bo'lish" oynasidagi tanlov (bazadan yuklangan buyurtma surati).
struct Picker {
    order_id: String,
    table_label: String,
    /// Yuklangandagi qatorlar izi: tasdiqlashda o'zgargan bo'lsa tanlov qaytadan.
    fp: u64,
    lines: Vec<OpenOrderLine>,
    /// Guruhlar: taom + uning variant qatorlari (bitta qator bo'lib ko'rinadi).
    groups: Vec<Range<usize>>,
    /// Har guruh taomidan tanlangan miqdor.
    picks: Vec<i64>,
    /// Bo'linmaydigan guruh (tortiladigan yoki DataMatrix): hammasi yoki hech narsa.
    whole_only: Vec<bool>,
}

/// To'lanishi kutilayotgan "Alohida chek" sloti.
#[derive(Clone)]
struct Part {
    slot: usize,
    order_id: String,
    table_label: String,
    /// (stol qatori id, mahsulot, blok, miqdor) — chek qatorlari shu tartibda qurilgan.
    picks: Vec<(String, String, bool, i64)>,
}

/// "Teng bo'lish" holati (xotirada).
struct Equal {
    order_id: String,
    total: i64,
    /// Har ulush: 0 = olinmagan, 1 = naqd, 2 = karta.
    paid: Vec<i32>,
}

#[derive(Default)]
struct SplitUi {
    picker: Option<Picker>,
    part: Option<Part>,
    equal: Option<Equal>,
    /// "Ko'chirish": (manba buyurtma, tanlangan qatorlar) — xaritada stol bosilishini kutadi.
    moving: Option<(String, Vec<LinePick>)>,
}

thread_local! {
    static S: RefCell<SplitUi> = RefCell::new(SplitUi::default());
}

const METHOD_NONE: i32 = 0;
const METHOD_CASH: i32 = 1;
const METHOD_CARD: i32 = 2;

// ------------------------------------------------------------------ ota modul ilgaklari

pub(super) fn part_slot() -> Option<usize> {
    S.with(|s| s.borrow().part.as_ref().map(|p| p.slot))
}

/// Ajratilgan chek to'lanayotganda shu stol oshxonaga yuborilayotgan bo'lsa — kutiladi.
pub(super) fn checkout_blocked(ui: &MainWindow, st: &mut AppState) -> bool {
    let Some(p) = S.with(|s| s.borrow().part.clone()) else { return false };
    if p.slot != st.active_slot {
        return false;
    }
    if crate::cafe::kitchen::round_in_flight(&p.order_id) {
        let msg = format!("Stol {}: oshxonaga yuborilmoqda — chek chiqqach qayta bosing", p.table_label);
        set_toast(ui, st, &msg, true);
        return true;
    }
    false
}

/// Faol slot ajratilgan chek bo'lsa: stol nomi, `open_order_id` va `open_order_take`. `true` = shu chek ajratilgan
/// chek (ota modulning stol qoidasi qo'llanmaydi).
pub(super) fn fill_checkout_meta(st: &AppState, meta: &mut CafeOrderMeta) -> bool {
    let Some(p) = S.with(|s| s.borrow().part.clone()) else { return false };
    if p.slot != st.active_slot {
        return false;
    }
    meta.table_label = p.table_label.clone();
    let takes = takes_for_cart(st.active_cart(), &p.picks);
    if !takes.is_empty() {
        meta.open_order_id = p.order_id.clone();
        meta.open_order_take = takes;
    }
    // Oshxonaga yuborilgan miqdorni sotuv tranzaksiyasi o'zi hisoblaydi (`take_part_tx`).
    true
}

pub(super) fn on_slot_closed(slot: usize, carts_before: usize) {
    S.with(|s| {
        let mut s = s.borrow_mut();
        let Some(p) = s.part.as_mut() else { return };
        if p.slot == slot {
            s.part = None;
        } else if carts_before > 1 && p.slot > slot {
            p.slot -= 1;
        }
    });
}

pub(super) fn forget_all() {
    S.with(|s| *s.borrow_mut() = SplitUi::default());
}

pub(super) fn forget_move() {
    S.with(|s| s.borrow_mut().moving = None);
}

/// Sotuvdan keyin: "Teng bo'lish" buyurtmasi yopilgan bo'lsa holat tozalanadi.
pub(super) fn after_sale(ui: &MainWindow, st: &AppState) {
    let order_id = S.with(|s| s.borrow().equal.as_ref().map(|e| e.order_id.clone()));
    if let Some(id) = order_id {
        let open = matches!(st.db.cafe_open_order(&id), Ok(Some(o)) if o.status == STATUS_OPEN);
        if !open {
            S.with(|s| s.borrow_mut().equal = None);
            ui.global::<CafeTablesState>().set_equal_shares(ModelRc::new(VecModel::from(Vec::<CafeEqualShare>::new())));
        }
    }
}

// ------------------------------------------------------------------ sof yordamchilar

/// Ajratilgan chek qatorlari -> stol qatorlaridan olinadigan miqdorlar. Avval shu indeksdagi tanlov (chek tanlov
/// tartibida qurilgan), keyin shu mahsulotning qolgan tanlovlari. Kassir qo'shgan boshqa taom yoki oshirilgan
/// miqdorning ortig'i stoldan hech narsa olmaydi (oddiy sotuv).
fn takes_for_cart(cart: &[CartLine], picks: &[(String, String, bool, i64)]) -> Vec<OpenOrderTake> {
    let mut left: Vec<i64> = picks.iter().map(|p| p.3.max(0)).collect();
    let mut want: Vec<i64> = cart.iter().map(|l| l.qty.max(0)).collect();
    let mut out = Vec::new();
    let matches = |l: &CartLine, p: &(String, String, bool, i64)| l.product.id == p.1 && l.sold_as_pack == p.2;
    for (i, l) in cart.iter().enumerate() {
        if let Some(p) = picks.get(i).filter(|p| matches(l, p)) {
            let q = want[i].min(left[i]);
            if q > 0 {
                out.push(OpenOrderTake { item_index: i, line_id: p.0.clone(), qty: q });
                want[i] -= q;
                left[i] -= q;
            }
        }
    }
    for (i, l) in cart.iter().enumerate() {
        for (j, p) in picks.iter().enumerate() {
            if want[i] <= 0 {
                break;
            }
            if left[j] <= 0 || !matches(l, p) {
                continue;
            }
            let q = want[i].min(left[j]);
            out.push(OpenOrderTake { item_index: i, line_id: p.0.clone(), qty: q });
            want[i] -= q;
            left[j] -= q;
        }
    }
    out.sort_by_key(|t| t.item_index);
    out
}

/// Stol qatorining `qty` qismi savat qatori sifatida (mahsulot faol bo'lmasa `None`).
fn cart_line_for(db: &Database, line: &OpenOrderLine, qty: i64) -> Option<CartLine> {
    let p = db.get_product_by_id(&line.product_id).ok().filter(|p| p.is_active)?;
    let as_pack = line.sold_as_pack && !p.is_weighed && p.pack_qty > 1;
    let combo = table_combo(db, &line.product_id, &crate::cafe::combos::picks_key(&line.combo_picks), as_pack);
    Some(CartLine { list_price: Default::default(),
        product: p,
        sold_as_pack: as_pack,
        qty: qty.max(1),
        marking_code: marking_of(&line.marking_code),
        note: line.note.clone(),
        combo,
        variant_id: None,
    })
}

/// Tanlangan qatorlar summasi (joriy narxlarda, savat qoidasi bilan).
fn picks_total(db: &Database, lines: &[OpenOrderLine], picks: &[LinePick]) -> i64 {
    picks
        .iter()
        .filter_map(|p| lines.iter().find(|l| l.id == p.line_id).and_then(|l| cart_line_for(db, l, p.qty)))
        .fold(0i64, |acc, c| acc.saturating_add(c.line_total()))
}

fn picker_picks(p: &Picker) -> Vec<LinePick> {
    p.groups
        .iter()
        .zip(p.picks.iter())
        .flat_map(|(g, k)| group_picks(&p.lines, g.clone(), *k))
        .collect()
}

fn build_picker(db: &Database, order: &OpenOrder) -> Picker {
    let mods = db.cafe_modifier_product_ids().unwrap_or_default();
    let groups = line_groups(&order.lines, &mods);
    let whole_only = groups
        .iter()
        .map(|g| match order.lines.get(g.start) {
            Some(head) => {
                marking_of(&head.marking_code).is_some()
                    || db.get_product_by_id(&head.product_id).map(|p| p.is_weighed).unwrap_or(false)
            }
            None => true,
        })
        .collect();
    Picker {
        order_id: order.id.clone(),
        table_label: order.table_label.clone(),
        fp: lines_fingerprint(&order.lines),
        lines: order.lines.clone(),
        picks: vec![0; groups.len()],
        groups,
        whole_only,
    }
}

// ------------------------------------------------------------------ ko'rsatish

fn product_name(db: &Database, product_id: &str) -> String {
    db.get_product_by_id(product_id).map(|p| p.name).unwrap_or_else(|_| product_id.to_string())
}

fn render_picker(ui: &MainWindow, db: &Database) {
    let g = ui.global::<CafeTablesState>();
    let (rows, total) = S.with(|s| {
        let s = s.borrow();
        let Some(p) = s.picker.as_ref() else { return (Vec::new(), 0) };
        let mut rows = Vec::with_capacity(p.groups.len());
        for (gi, grp) in p.groups.iter().enumerate() {
            let Some(head) = p.lines.get(grp.start) else { continue };
            let product = db.get_product_by_id(&head.product_id).ok();
            let weighed = product.as_ref().is_some_and(|x| x.is_weighed);
            let mut name = product.as_ref().map(|x| x.name.clone()).unwrap_or_else(|| head.product_id.clone());
            if head.sold_as_pack && product.as_ref().is_some_and(|x| x.pack_qty > 1 && !x.is_weighed) {
                name.push_str(" (blok)");
            }
            let mut sub: Vec<String> = Vec::new();
            if !head.note.trim().is_empty() {
                sub.push(format!("\"{}\"", head.note.trim()));
            }
            for l in p.lines.iter().take(grp.end).skip(grp.start + 1) {
                sub.push(format!("+ {} ×{}", product_name(db, &l.product_id), l.qty));
            }
            let whole: Vec<LinePick> = group_picks(&p.lines, grp.clone(), head.qty);
            let qty_text = if weighed { format!("{} g", head.qty) } else { format!("{} ta", head.qty) };
            rows.push(CafeSplitRow {
                name: name.into(),
                sub: sub.join("  ").into(),
                qty_text: qty_text.into(),
                qty: head.qty.clamp(0, i32::MAX as i64) as i32,
                pick: p.picks.get(gi).copied().unwrap_or(0).clamp(0, i32::MAX as i64) as i32,
                whole_only: p.whole_only.get(gi).copied().unwrap_or(true),
                price_text: format!("{} so'm", format_uzs(picks_total(db, &p.lines, &whole))).into(),
            });
        }
        (rows, picks_total(db, &p.lines, &picker_picks(p)))
    });
    g.set_split_rows(ModelRc::new(VecModel::from(rows)));
    g.set_split_total_text(
        if total > 0 { format!("Tanlangan: {} so'm (xizmat haqisiz)", format_uzs(total)) } else { "Taom tanlanmagan".to_string() }
            .into(),
    );
}

/// Bog'langan stol chekining to'lov summasi (checkout qoidasi: chegirma, bonus, xizmat haqi).
fn table_total(ui: &MainWindow, st: &AppState) -> Result<i64, String> {
    let discount = validation::parse_strict_uzs(&ui.get_discount_input(), "Chegirma", true).map_err(|e| e.to_string())?;
    let subtotal = st.subtotal();
    let after_manual = subtotal - discount.clamp(0, subtotal);
    let bonus = crate::callbacks::cafe_loyalty::bonus_for(st, after_manual);
    let after = after_manual - bonus;
    Ok(after
        + crate::callbacks::cafe::service_charge_at(&st.db, st.active_slot, after)
        + crate::callbacks::cafe_delivery::fee_at(st))
}

fn render_equal(ui: &MainWindow, st: &AppState) {
    let g = ui.global::<CafeTablesState>();
    let n = (g.get_equal_n() as i64).clamp(2, MAX_EQUAL_PARTS);
    g.set_equal_n(n as i32);
    let order_id = bound().and_then(|b| b.order_id).unwrap_or_default();
    let total = match table_total(ui, st) {
        Ok(t) => t,
        Err(err) => {
            g.set_equal_status_text(err.into());
            return;
        }
    };
    let changed = S.with(|s| {
        let mut s = s.borrow_mut();
        let keep = s.equal.as_ref().is_some_and(|e| e.order_id == order_id && e.total == total && e.paid.len() == n as usize);
        if keep {
            return false;
        }
        let had_marks = s.equal.as_ref().is_some_and(|e| e.paid.iter().any(|m| *m != METHOD_NONE));
        s.equal = Some(Equal { order_id: order_id.clone(), total, paid: vec![METHOD_NONE; n as usize] });
        had_marks
    });
    let parts = equal_parts(total, n);
    let paid = S.with(|s| s.borrow().equal.as_ref().map(|e| e.paid.clone()).unwrap_or_default());
    let shares: Vec<CafeEqualShare> = parts
        .iter()
        .enumerate()
        .map(|(i, amount)| CafeEqualShare {
            label: format!("{}-mehmon", i + 1).into(),
            amount_text: format!("{} so'm", format_uzs(*amount)).into(),
            method: paid.get(i).copied().unwrap_or(METHOD_NONE),
        })
        .collect();
    let done: i64 = parts.iter().zip(paid.iter()).filter(|(_, m)| **m != METHOD_NONE).map(|(a, _)| *a).sum();
    g.set_equal_shares(ModelRc::new(VecModel::from(shares)));
    g.set_equal_total_text(format!("Jami {} so'm · {n} ulush", format_uzs(total)).into());
    g.set_equal_status_text(
        if changed {
            "Summa o'zgardi: ulushlarni qaytadan belgilang".to_string()
        } else {
            format!("Olindi: {} / {} so'm", format_uzs(done), format_uzs(total))
        }
        .into(),
    );
}

// ------------------------------------------------------------------ amallar

/// "Bo'lish" oynasi: stol saqlanadi va buyurtma bazadan yuklanadi.
fn open_split(ui: &MainWindow, st: &mut AppState) {
    let g = ui.global::<CafeTablesState>();
    let Some(b) = bound() else {
        set_toast(ui, st, "Avval stolni tanlang", true);
        return;
    };
    if b.slot != st.active_slot {
        set_toast(ui, st, &format!("Avval STOL {} chekini oching", b.table_label), true);
        return;
    }
    if let Err(err) = save_now(st) {
        set_toast(ui, st, &format!("Stol buyurtmasi saqlanmadi: {err}"), true);
        return;
    }
    let Some(order_id) = bound().and_then(|b| b.order_id) else {
        set_toast(ui, st, "Bu stolda ochiq buyurtma yo'q", true);
        return;
    };
    let order = match st.db.cafe_open_order(&order_id) {
        Ok(Some(o)) if o.status == STATUS_OPEN && !o.lines.is_empty() => o,
        _ => {
            set_toast(ui, st, "Bu stolda ochiq buyurtma yo'q", true);
            return;
        }
    };
    let picker = build_picker(&st.db, &order);
    S.with(|s| s.borrow_mut().picker = Some(picker));
    render_picker(ui, &st.db);
    if g.get_equal_n() < 2 {
        g.set_equal_n(order.guests.clamp(2, MAX_EQUAL_PARTS) as i32);
    }
    render_equal(ui, st);
    g.set_split_error("".into());
    g.set_split_tab(0);
    g.set_split_open(true);
}

fn close_split(ui: &MainWindow) {
    S.with(|s| s.borrow_mut().picker = None);
    let g = ui.global::<CafeTablesState>();
    g.set_split_open(false);
    g.set_split_error("".into());
}

fn step(ui: &MainWindow, db: &Database, row: i32, delta: i32, all: bool) {
    S.with(|s| {
        let mut s = s.borrow_mut();
        let Some(p) = s.picker.as_mut() else { return };
        let Ok(i) = usize::try_from(row) else { return };
        let (Some(grp), Some(whole)) = (p.groups.get(i).cloned(), p.whole_only.get(i).copied()) else { return };
        let qty = p.lines.get(grp.start).map(|l| l.qty.max(0)).unwrap_or(0);
        let Some(cur) = p.picks.get_mut(i) else { return };
        *cur = if all {
            // "Hammasi": hammasi tanlangan bo'lsa bekor, aks holda hammasi.
            if *cur >= qty { 0 } else { qty }
        } else if whole {
            // Bo'linmaydigan qator: + = hammasi, - = hech narsa.
            if delta > 0 { qty } else { 0 }
        } else {
            (*cur + i64::from(delta)).clamp(0, qty)
        };
    });
    ui.global::<CafeTablesState>().set_split_error("".into());
    render_picker(ui, db);
}

/// Tanlov hali bazadagi holatga mosmi. Mos bo'lmasa tanlov qaytadan yuklanadi va `Err(xabar)`.
fn checked_picks(ui: &MainWindow, db: &Database) -> Result<(Picker, Vec<LinePick>), String> {
    let Some(p) = S.with(|s| s.borrow_mut().picker.take()) else { return Err("Oyna eskirgan: qayta oching".into()) };
    let picks = picker_picks(&p);
    let current = match db.cafe_open_order(&p.order_id) {
        Ok(Some(o)) if o.status == STATUS_OPEN => o,
        _ => return Err("Stol buyurtmasi yopilgan".into()),
    };
    if lines_fingerprint(&current.lines) != p.fp {
        S.with(|s| s.borrow_mut().picker = Some(build_picker(db, &current)));
        render_picker(ui, db);
        return Err("Stolga o'zgarish kiritildi (telefon yoki kassa) — qaytadan tanlang".into());
    }
    if picks.is_empty() {
        S.with(|s| s.borrow_mut().picker = Some(p));
        return Err("Avval taom tanlang (+ tugmasi)".into());
    }
    Ok((p, picks))
}

/// "Alohida chek": tanlangan qism yangi chek slotiga.
fn split_pay(ui: &MainWindow, st: &mut AppState) {
    let g = ui.global::<CafeTablesState>();
    if S.with(|s| s.borrow().part.is_some()) {
        g.set_split_error("Avval oldingi ajratilgan chekni to'lang yoki tozalang".into());
        return;
    }
    let (p, picks) = match checked_picks(ui, &st.db) {
        Ok(v) => v,
        Err(err) => {
            g.set_split_error(err.into());
            return;
        }
    };
    let mut cart: Vec<CartLine> = Vec::with_capacity(picks.len());
    let mut part_picks = Vec::with_capacity(picks.len());
    for pick in &picks {
        let line = p.lines.iter().find(|l| l.id == pick.line_id);
        match line.and_then(|l| cart_line_for(&st.db, l, pick.qty)) {
            Some(c) => {
                part_picks.push((pick.line_id.clone(), c.product.id.clone(), c.sold_as_pack, pick.qty));
                cart.push(c);
            }
            None => {
                let name = line.map(|l| product_name(&st.db, &l.product_id)).unwrap_or_default();
                S.with(|s| s.borrow_mut().picker = Some(p));
                g.set_split_error(format!("\"{name}\" menyudan o'chirilgan: uni tanlamang").into());
                return;
            }
        }
    }
    let total = cart.iter().fold(0i64, |a, c| a.saturating_add(c.line_total()));
    if !st.new_cart() {
        S.with(|s| s.borrow_mut().picker = Some(p));
        g.set_split_error("Cheklar soni chegarasida: avval kutayotgan chekni yoping".into());
        return;
    }
    *st.active_cart_mut() = cart;
    let slot = st.active_slot;
    let label = p.table_label.clone();
    S.with(|s| {
        s.borrow_mut().part = Some(Part { slot, order_id: p.order_id.clone(), table_label: label.clone(), picks: part_picks })
    });
    g.set_split_open(false);
    g.set_open(false);
    refresh_cart_ui(ui, st);
    // Yangi slot "Shu yerda" (xizmat haqi stol qoidasi bilan).
    crate::callbacks::cafe::set_dine_in(ui);
    refresh_cart_ui(ui, st);
    let msg = format!("STOL {label}: alohida chek {} so'm — NAQD / KARTA bilan to'lang", format_uzs(total));
    set_toast(ui, st, &msg, false);
}

/// "Ko'chirish": tanlangan qatorlar uchun xaritada maqsad stol kutiladi.
fn split_move(ui: &MainWindow, st: &mut AppState) {
    let g = ui.global::<CafeTablesState>();
    let (p, picks) = match checked_picks(ui, &st.db) {
        Ok(v) => v,
        Err(err) => {
            g.set_split_error(err.into());
            return;
        }
    };
    S.with(|s| s.borrow_mut().moving = Some((p.order_id.clone(), picks)));
    g.set_split_open(false);
    g.set_mode(MODE_MOVE_LINES);
    g.set_status("Tanlangan taomlar qaysi stolga? Stolni bosing".into());
    refresh_map(ui, st);
    g.set_open(true);
}

/// Bog'langan savatni bazadagi buyurtma bilan darhol moslaydi (birlashtirish / ko'chirishdan keyin).
fn resync_bound(ui: &MainWindow, st: &mut AppState) {
    if let Err(err) = reconcile_bound(st) {
        tracing::warn!(error = %err, "Stol buyurtmasini bazadan o'qib bo'lmadi");
        request_recheck();
    }
    refresh_cart_ui(ui, st);
    sync_bar(ui);
}

/// Xaritada (ko'chirish rejimi) stol bosildi: tanlangan qatorlar shu stolga.
pub(super) fn move_lines_to(ui: &MainWindow, st: &mut AppState, table_id: &str) {
    let g = ui.global::<CafeTablesState>();
    let Some((order_id, picks)) = S.with(|s| s.borrow().moving.clone()) else {
        g.set_mode(MODE_NORMAL);
        g.set_status("".into());
        return;
    };
    if bound().is_some_and(|b| b.table_id == table_id) {
        g.set_status("Boshqa stolni tanlang (yoki \"Ko'chirmaslik\")".into());
        return;
    }
    if crate::cafe::kitchen::round_in_flight(&order_id) {
        g.set_status("Oshxonaga yuborilmoqda — chek chiqqach qayta bosing".into());
        return;
    }
    if let Err(err) = save_now(st) {
        g.set_status(format!("Stol buyurtmasi saqlanmadi: {err}").into());
        return;
    }
    match st.db.cafe_open_order_move_lines(&order_id, table_id, &picks) {
        Ok(out) => {
            S.with(|s| s.borrow_mut().moving = None);
            g.set_mode(MODE_NORMAL);
            g.set_status("".into());
            resync_bound(ui, st);
            refresh_map(ui, st);
            let mut msg = format!("Tanlangan taomlar Stol {} ga ko'chirildi", out.target.table_label);
            if out.source_closed {
                msg.push_str(" · eski stol bo'shadi");
            }
            set_toast(ui, st, &msg, false);
        }
        Err(err) => g.set_status(err.to_string().into()),
    }
}

/// Xaritada (birlashtirish rejimi) band stol bosildi: uning buyurtmasi kassadagi stolga qo'shiladi.
pub(super) fn merge_into_bound(ui: &MainWindow, st: &mut AppState, table_id: &str) {
    let g = ui.global::<CafeTablesState>();
    let Some(b) = bound() else {
        g.set_mode(MODE_NORMAL);
        return;
    };
    if b.table_id == table_id {
        g.set_mode(MODE_NORMAL);
        g.set_status("".into());
        return;
    }
    let Some(into_id) = b.order_id.clone() else {
        g.set_status("Kassadagi stolda hali buyurtma yo'q".into());
        return;
    };
    let other = match st.db.cafe_open_order_for_table(table_id) {
        Ok(Some(o)) => o,
        Ok(None) => {
            g.set_status("Bu stol bo'sh — birlashtirish uchun band stolni tanlang".into());
            return;
        }
        Err(err) => {
            g.set_status(err.to_string().into());
            return;
        }
    };
    if crate::cafe::kitchen::round_in_flight(&other.id) || crate::cafe::kitchen::round_in_flight(&into_id) {
        g.set_status("Oshxonaga yuborilmoqda — chek chiqqach qayta bosing".into());
        return;
    }
    if let Err(err) = save_now(st) {
        g.set_status(format!("Stol buyurtmasi saqlanmadi: {err}").into());
        return;
    }
    match st.db.cafe_open_order_merge(&other.id, &into_id) {
        Ok(_) => {
            g.set_mode(MODE_NORMAL);
            g.set_status("".into());
            resync_bound(ui, st);
            refresh_map(ui, st);
            let msg = format!("Stol {} -> Stol {} birlashtirildi", other.table_label, b.table_label);
            set_toast(ui, st, &msg, false);
        }
        Err(err) => g.set_status(err.to_string().into()),
    }
}

fn equal_step(ui: &MainWindow, st: &AppState, delta: i32) {
    let g = ui.global::<CafeTablesState>();
    if S.with(|s| s.borrow().equal.as_ref().is_some_and(|e| e.paid.iter().any(|m| *m != METHOD_NONE))) {
        g.set_split_error("Avval belgilangan ulushlarni \"Qaytarish\" bilan bekor qiling".into());
        return;
    }
    let n = (i64::from(g.get_equal_n()) + i64::from(delta)).clamp(2, MAX_EQUAL_PARTS);
    g.set_equal_n(n as i32);
    g.set_split_error("".into());
    render_equal(ui, st);
}

fn equal_mark(ui: &MainWindow, st: &AppState, idx: i32, method: i32) {
    let method = match method {
        METHOD_CASH => METHOD_CASH,
        METHOD_CARD => METHOD_CARD,
        _ => METHOD_NONE,
    };
    S.with(|s| {
        let mut s = s.borrow_mut();
        if let (Some(e), Ok(i)) = (s.equal.as_mut(), usize::try_from(idx)) {
            if let Some(m) = e.paid.get_mut(i) {
                *m = method;
            }
        }
    });
    ui.global::<CafeTablesState>().set_split_error("".into());
    render_equal(ui, st);
}

/// "Yakunlash": hamma ulush belgilangan bo'lsa odatdagi checkout (karta = karta ulushlari, qolgani naqd). `true` =
/// checkout chaqirilsin (chaqiruvchi holat qarzini bo'shatgach).
fn equal_finish(ui: &MainWindow, st: &mut AppState) -> bool {
    let g = ui.global::<CafeTablesState>();
    let total = match table_total(ui, st) {
        Ok(t) => t,
        Err(err) => {
            g.set_split_error(err.into());
            return false;
        }
    };
    let state = S.with(|s| s.borrow().equal.as_ref().map(|e| (e.order_id.clone(), e.total, e.paid.clone())));
    let Some((order_id, saved_total, paid)) = state else {
        g.set_split_error("Ulushlar yo'q: qayta oching".into());
        return false;
    };
    if bound().and_then(|b| b.order_id).as_deref() != Some(order_id.as_str()) || bound().map(|b| b.slot) != Some(st.active_slot) {
        g.set_split_error("Stol cheki faol emas: oynani qayta oching".into());
        return false;
    }
    if saved_total != total {
        render_equal(ui, st);
        g.set_split_error("Summa o'zgardi: ulushlarni qaytadan belgilang".into());
        return false;
    }
    if paid.iter().any(|m| *m == METHOD_NONE) {
        g.set_split_error("Hamma ulush belgilanmagan (Naqd yoki Karta)".into());
        return false;
    }
    let parts = equal_parts(total, paid.len() as i64);
    let card: i64 = parts.iter().zip(paid.iter()).filter(|(_, m)| **m == METHOD_CARD).map(|(a, _)| *a).sum();
    ui.set_cash_input("".into());
    ui.set_card_input(if card > 0 { card.to_string() } else { String::new() }.into());
    ui.set_debt_input("".into());
    g.set_split_open(false);
    g.set_open(false);
    S.with(|s| s.borrow_mut().picker = None);
    true
}

// ------------------------------------------------------------------ ro'yxatdan o'tkazish

pub(super) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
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

    on!(on_open_split, |ui, st| {
        if super::enabled() {
            open_split(&ui, &mut st);
        }
    });
    on!(on_close_split, |ui, st| {
        let _ = &mut st;
        close_split(&ui);
    });
    on!(on_split_set_tab, |ui, st, tab| {
        let _ = &mut st;
        let g = ui.global::<CafeTablesState>();
        g.set_split_error("".into());
        g.set_split_tab(if tab == 1 { 1 } else { 0 });
        if tab == 1 {
            render_equal(&ui, &st);
        }
    });
    on!(on_split_step, |ui, st, row, delta| {
        let _ = &mut st;
        step(&ui, &st.db, row, delta, false);
    });
    on!(on_split_all, |ui, st, row| {
        let _ = &mut st;
        step(&ui, &st.db, row, 0, true);
    });
    on!(on_split_pay, |ui, st| {
        split_pay(&ui, &mut st);
    });
    on!(on_split_move, |ui, st| {
        split_move(&ui, &mut st);
    });
    on!(on_equal_step, |ui, st, delta| {
        let _ = &mut st;
        equal_step(&ui, &st, delta);
    });
    on!(on_equal_mark, |ui, st, idx, method| {
        let _ = &mut st;
        equal_mark(&ui, &st, idx, method);
    });
    on!(on_equal_finish, |ui, st| {
        if equal_finish(&ui, &mut st) {
            // Checkout o'zi `AppState` ni oladi: avval qarzni bo'shatamiz.
            drop(st);
            ui.invoke_checkout_clicked();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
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
            cost_price: 1_000,
            sale_price: 5_000,
            pack_sale_price: None,
            is_marked: false,
        })
        .expect("product")
    }

    fn cl(p: &crate::db::products::Product, qty: i64) -> CartLine {
        CartLine { list_price: Default::default(), product: p.clone(), sold_as_pack: false, qty, marking_code: None, note: String::new(), combo: None, variant_id: None }
    }

    #[test]
    fn partial_receipt_lines_map_back_to_the_picked_table_lines() {
        let db = Database::open_in_memory().unwrap();
        let tea = product(&db, "Choy", "4780000003001");
        let plov = product(&db, "Osh", "4780000003002");
        let cola = product(&db, "Cola", "4780000003003");
        let picks = vec![
            ("L1".to_string(), tea.id.clone(), false, 2),
            ("L2".to_string(), plov.id.clone(), false, 1),
            ("L3".to_string(), tea.id.clone(), false, 1),
        ];
        // built in pick order: one take per line
        let takes = takes_for_cart(&[cl(&tea, 2), cl(&plov, 1), cl(&tea, 1)], &picks);
        assert_eq!(
            takes,
            vec![
                OpenOrderTake { item_index: 0, line_id: "L1".into(), qty: 2 },
                OpenOrderTake { item_index: 1, line_id: "L2".into(), qty: 1 },
                OpenOrderTake { item_index: 2, line_id: "L3".into(), qty: 1 },
            ]
        );
        // the cashier added a cola and raised the plov: the extra part is an ordinary sale, never taken off the table
        let takes = takes_for_cart(&[cl(&tea, 2), cl(&plov, 3), cl(&tea, 1), cl(&cola, 1)], &picks);
        assert_eq!(takes.iter().map(|t| (t.item_index, t.qty)).collect::<Vec<_>>(), vec![(0, 2), (1, 1), (2, 1)]);
        // the cashier merged the two tea lines into one line of 3: it takes from both picked tea lines
        let takes = takes_for_cart(&[cl(&tea, 3), cl(&plov, 1)], &picks);
        assert_eq!(
            takes.iter().map(|t| (t.item_index, t.line_id.as_str(), t.qty)).collect::<Vec<_>>(),
            vec![(0, "L1", 2), (0, "L3", 1), (1, "L2", 1)]
        );
        // a line removed from the receipt takes nothing
        let takes = takes_for_cart(&[cl(&plov, 1)], &picks);
        assert_eq!(takes, vec![OpenOrderTake { item_index: 0, line_id: "L2".into(), qty: 1 }]);
    }

    #[test]
    fn a_bound_cart_whose_order_was_closed_elsewhere_is_rebuilt_not_reopened() {
        let db = Database::open_in_memory().unwrap();
        let t = db.cafe_table_upsert(&CafeTableInput { label: "5".into(), seats: 4, ..Default::default() }).unwrap();
        let tea = product(&db, "Choy", "4780000003011");
        let (b, conflict) = save_cart(&db, "Ali", Binding::new(0, &t.id, &t.label), &[cl(&tea, 2)]).expect("save");
        assert!(!conflict);
        let order_id = b.order_id.clone().expect("order opened");
        // the last split receipt paid it (or it was merged into another table)
        db.cafe_open_order_mark_paid(&order_id).unwrap();
        // a save of the stale cart writes nothing: no new order with the already paid teas
        let (b2, conflict) = save_cart(&db, "Ali", b.clone(), &[cl(&tea, 2)]).expect("save");
        assert!(conflict);
        assert!(db.cafe_open_order_for_table(&t.id).unwrap().is_none());
        // rebuilt: only the cashier's unsaved addition stays, the table is chosen but has no order
        let r = reconcile_cart(&db, &b2, &[cl(&tea, 3)]).expect("reconcile").expect("rebuilt");
        assert_eq!(r.binding.order_id, None);
        assert_eq!(r.cart.iter().map(|l| l.qty).collect::<Vec<_>>(), vec![1]);
        assert!(r.changed);
        let r = reconcile_cart(&db, &b2, &[cl(&tea, 2)]).expect("reconcile").expect("rebuilt");
        assert!(r.cart.is_empty(), "nothing new: the paid cart empties");
    }

    #[test]
    fn split_part_slot_follows_closed_slots_and_is_inert_when_unset() {
        forget_all();
        assert_eq!(part_slot(), None);
        S.with(|s| {
            s.borrow_mut().part =
                Some(Part { slot: 2, order_id: "o".into(), table_label: "5".into(), picks: Vec::new() })
        });
        on_slot_closed(0, 3);
        assert_eq!(part_slot(), Some(1), "an earlier receipt closed: shifted left");
        on_slot_closed(1, 2);
        assert_eq!(part_slot(), None, "the part itself was paid / cleared");
        forget_all();
    }
}
