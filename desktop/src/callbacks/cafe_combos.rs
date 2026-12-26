//! Kombo to'plamlar (4-bosqich) — UI callbacklari: kassadagi tarkib tanlash oynasi, kombo savat qatori va Ombor
//! mahsulot formasidagi "Kombo tarkibi" muharriri. DB va qoidalar: `cafe/combos.rs`.
//!
//! Do'kon rejimida, "Kombo to'plamlar" moduli yoki "Qoldiqsiz taomlar" o'chiq bo'lsa hammasi inert: [`on_tile`]
//! `false` qaytaradi (plitka odatdagidek qo'shiladi), `CafeCombo.enabled = false` (tugma yo'q), checkout'ga hech
//! narsa qo'shilmaydi.
use crate::cafe::combos::{self, ComboCandidate, ComboDef, ComboLineInput, ComboPick, ComboSlotInput, ComboSlotPick, ComboSwapInput};
use crate::cafe::CafeFeatures;
use crate::callbacks::cafe::{features, stockless};
use crate::db::DbError;
use crate::*;

const PICK_LIMIT: i64 = 14;

/// Ochiq tanlov oynasi.
struct Popup {
    product: Product,
    def: ComboDef,
    picks: Vec<ComboSlotPick>,
}

/// Muharrirdagi bo'lim.
#[derive(Clone, Default)]
struct DraftSlot {
    name: String,
    qty: i64,
    default: Option<ComboCandidate>,
    /// (mahsulot, qo'shimcha narx matni)
    swaps: Vec<(ComboCandidate, String)>,
}

struct Draft {
    combo_id: String,
    slots: Vec<DraftSlot>,
    /// -1 = qidiruvdan tanlangan taom yangi bo'lim bo'ladi, aks holda shu bo'limga almashtirish.
    target: i32,
    results: Vec<ComboCandidate>,
}

thread_local! {
    static POPUP: RefCell<Option<Popup>> = RefCell::new(None);
    static DRAFT: RefCell<Option<Draft>> = RefCell::new(None);
}

/// Kombo sotish qoidasi bilan bir xil (`cafe::combos::combos_active`): kafe + kombo + qoldiqsiz taomlar.
fn module_on(f: &CafeFeatures) -> bool {
    f.is_cafe() && f.combos && f.sell_without_stock
}

// ------------------------------------------------------------------ ilgaklar

/// `callbacks/cafe.rs::checkout_meta` dan: savatdagi kombo qatorlarining tanlovi (`CafeOrderMeta.combos`).
pub(crate) fn checkout_combos(st: &AppState, f: &CafeFeatures) -> Vec<ComboLineInput> {
    if !module_on(f) {
        return Vec::new();
    }
    st.active_cart()
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            l.combo.as_ref().map(|c| ComboLineInput { item_index: i, product_id: l.product.id.clone(), picks: c.slot_picks() })
        })
        .collect()
}

/// `callbacks/cafe.rs::on_tile_clicked` dan: kombo plitkasi. Almashtiriladigan bo'limi bo'lsa tanlov oynasi
/// ochiladi, aks holda (yoki stol savatida) standart tarkib bilan qo'shiladi. `false` = kombo emas / modul o'chiq.
pub(crate) fn on_tile(ui: &MainWindow, st: &mut AppState, product: &Product) -> bool {
    let f = features(&st.db);
    if !module_on(&f) || product.is_weighed {
        return false;
    }
    let def = match st.db.cafe_combo(&product.id) {
        Ok(Some(d)) if !d.slots.is_empty() => d,
        Ok(_) => return false,
        Err(err) => {
            tracing::warn!(error = %err, product = %product.id, "kombo ta'rifini o'qib bo'lmadi");
            return false;
        }
    };
    let table_slot = crate::callbacks::cafe_tables::bound_slot() == Some(st.active_slot);
    if !def.has_swaps() || table_slot {
        let pick = combos::resolve_pick(&def, &[]);
        if table_slot && def.has_swaps() {
            set_toast(ui, st, "Stol buyurtmasida kombo standart tarkib bilan qo'shiladi", false);
        }
        add_combo_to_cart(ui, st, product.clone(), pick);
        return true;
    }
    POPUP.with(|p| *p.borrow_mut() = Some(Popup { product: product.clone(), def, picks: Vec::new() }));
    let g = ui.global::<CafeCombo>();
    g.set_popup_error("".into());
    render_popup(ui);
    g.set_popup_open(true);
    true
}

/// Mahsulot formasi ochilganda (`cafe_menu_admin::load_form` dan): tugma holati va mahsulot id'si.
pub(crate) fn load_form(ui: &MainWindow, db: &Database, product_id: Option<&str>) {
    let f = features(db);
    let g = ui.global::<CafeCombo>();
    g.set_editor_open(false);
    g.set_enabled(f.is_cafe() && f.combos);
    g.set_product_id(product_id.unwrap_or("").into());
    DRAFT.with(|d| *d.borrow_mut() = None);
}

// ------------------------------------------------------------------ savat

/// Savatdagi `product_id` talabi: oddiy qatorlar + kombo qatorlari tarkibidagi shu mahsulot (dona).
pub(crate) fn component_demand(cart: &[CartLine], product_id: &str) -> i64 {
    cart.iter().fold(0i64, |acc, l| {
        let own = if l.product.id == product_id { l.base_qty() } else { 0 };
        let inner = l.combo.as_ref().map_or(0, |c| {
            c.items
                .iter()
                .filter(|i| i.product_id == product_id)
                .fold(0i64, |a, i| a.saturating_add(i.qty.saturating_mul(l.qty)))
        });
        acc.saturating_add(own).saturating_add(inner)
    })
}

/// Pure: bir xil tarkibli kombo qatori bo'lsa (izohsiz) uning soni oshadi, aks holda yangi qator. Qator indeksi.
pub(crate) fn push_combo(cart: &mut Vec<CartLine>, product: Product, pick: ComboPick) -> usize {
    if let Some(i) = cart.iter().position(|l| {
        l.product.id == product.id && !l.sold_as_pack && l.note.is_empty() && l.marking_code.is_none() && l.combo.as_ref() == Some(&pick)
    }) {
        cart[i].qty = cart[i].qty.saturating_add(1);
        return i;
    }
    cart.push(CartLine { product, sold_as_pack: false, qty: 1, marking_code: None, note: String::new(), combo: Some(pick) });
    cart.len() - 1
}

/// Komponentlar tekshiriladi, keyin savatga qo'shiladi. `true` = qo'shildi. O'chirilgan / topilmagan komponent
/// qo'shishni rad etadi (checkout ham rad etardi). Qoldiq yetmasa oddiy dona tovar kabi ogohlantirib qo'shiladi:
/// to'lovda egasi PIN so'raladi (`cart_oversold` komponentlarni ham hisoblaydi). Qoldiqsiz taomlar tekshirilmaydi.
fn add_combo_to_cart(ui: &MainWindow, st: &mut AppState, product: Product, pick: ComboPick) -> bool {
    let mut short: Option<String> = None;
    for item in &pick.items {
        let live = match st.db.get_product_by_id(&item.product_id) {
            Ok(p) => p,
            Err(_) => {
                set_toast(ui, st, &format!("Kombo tarkibidagi taom topilmadi: {}", item.name), true);
                return false;
            }
        };
        if let Some(msg) = component_problem(&live) {
            set_toast(ui, st, &msg, true);
            return false;
        }
        if short.is_some() || stockless(&st.db, &item.product_id) {
            continue;
        }
        let need = component_demand(st.active_cart(), &item.product_id).saturating_add(item.qty);
        if live.stock_qty < need {
            short = Some(format!("Qoldiq yetarli emas: {} (bor: {} dona). Egasi PIN kerak", live.name, live.stock_qty.max(0)));
        }
    }
    if let Some(msg) = &short {
        set_toast(ui, st, msg, true);
    }
    let price = combos::combo_unit_price(product.sale_price, &pick);
    ui.set_last_scanned_name(product.name.clone().into());
    ui.set_last_scanned_price(format!("{} so'm", format_uzs(price)).into());
    let idx = push_combo(st.active_cart_mut(), product, pick);
    st.last_scanned_idx = Some(idx);
    refresh_cart_ui(ui, st);
    true
}

/// Pure: kombo tarkibidagi mahsulot sotib bo'lmaydigan holatda bo'lsa xabar (o'chirilgan).
fn component_problem(p: &Product) -> Option<String> {
    (!p.is_active).then(|| format!("Kombo sotilmaydi: tarkibidagi «{}» o'chirilgan. Kombo tarkibini yangilang", p.name))
}

// ------------------------------------------------------------------ tanlov oynasi

fn choice_available(c: &combos::ComboChoice) -> bool {
    !c.track_stock || c.stock_qty > 0
}

fn render_popup(ui: &MainWindow) {
    let view = POPUP.with(|p| {
        let p = p.borrow();
        let p = p.as_ref()?;
        let pick = combos::resolve_pick(&p.def, &p.picks);
        let mut body_px: i64 = 32;
        let rows: Vec<CafeComboSlotRow> = p
            .def
            .slots
            .iter()
            .map(|slot| {
                let chosen = pick.items.iter().find(|i| i.slot_no == slot.slot_no).map(|i| i.product_id.clone());
                let options: Vec<CafeComboOptionRow> = slot
                    .choices
                    .iter()
                    .enumerate()
                    .filter(|(i, c)| *i == 0 || c.is_active)
                    .map(|(i, c)| CafeComboOptionRow {
                        index: i32::try_from(i).unwrap_or(0),
                        name: c.name.clone().into(),
                        price_text: if c.surcharge > 0 { format!("+{}", format_uzs(c.surcharge)) } else { "Standart".to_string() }
                            .into(),
                        selected: chosen.as_deref() == Some(c.product_id.as_str()),
                        available: i == 0 || choice_available(c),
                    })
                    .collect();
                let rows = i32::try_from(options.len().div_ceil(3)).unwrap_or(1);
                body_px = body_px.saturating_add(32 + i64::from(rows) * 64 + 14);
                CafeComboSlotRow {
                    name: slot.label().into(),
                    hint: if slot.qty > 1 { format!("{} dona", slot.qty) } else { String::new() }.into(),
                    rows,
                    options: ModelRc::new(VecModel::from(options)),
                }
            })
            .collect();
        let total = combos::combo_unit_price(p.product.sale_price, &pick);
        Some((p.product.name.clone(), rows, body_px, total))
    });
    let Some((title, rows, body_px, total)) = view else { return };
    let g = ui.global::<CafeCombo>();
    g.set_popup_title(title.into());
    g.set_slots(ModelRc::new(VecModel::from(rows)));
    g.set_popup_body_px(i32::try_from(body_px).unwrap_or(i32::MAX));
    g.set_popup_total(format!("Qo'shish · {} so'm", format_uzs(total)).into());
}

fn close_popup(ui: &MainWindow) {
    POPUP.with(|p| *p.borrow_mut() = None);
    let g = ui.global::<CafeCombo>();
    g.set_popup_open(false);
    g.set_popup_error("".into());
    g.set_slots(ModelRc::new(VecModel::from(Vec::<CafeComboSlotRow>::new())));
}

fn confirm_popup(ui: &MainWindow, st: &mut AppState) {
    let pending = POPUP.with(|p| p.borrow().as_ref().map(|p| (p.product.id.clone(), combos::resolve_pick(&p.def, &p.picks))));
    let Some((product_id, pick)) = pending else {
        close_popup(ui);
        return;
    };
    let product = match st.db.get_product_by_id(&product_id) {
        Ok(p) if p.is_active => p,
        _ => {
            close_popup(ui);
            set_toast(ui, st, "Kombo topilmadi yoki o'chirilgan", true);
            return;
        }
    };
    close_popup(ui);
    add_combo_to_cart(ui, st, product, pick);
}

// ------------------------------------------------------------------ muharrir

fn set_status(ui: &MainWindow, msg: &str, is_error: bool) {
    let g = ui.global::<CafeCombo>();
    g.set_status_error(is_error);
    g.set_status(msg.into());
}

fn price_text(p: i64) -> String {
    format!("{} so'm", format_uzs(p))
}

fn render_editor(ui: &MainWindow, d: &Draft) {
    let mut body: i64 = 8;
    let rows: Vec<CafeComboEditSlot> = d
        .slots
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mut choices: Vec<CafeComboEditChoice> = Vec::new();
            if let Some(def) = &s.default {
                choices.push(CafeComboEditChoice {
                    name: def.name.clone().into(),
                    detail: format!("Standart · {}", price_text(def.price)).into(),
                    surcharge: "".into(),
                    is_default: true,
                });
            }
            for (c, t) in &s.swaps {
                choices.push(CafeComboEditChoice {
                    name: c.name.clone().into(),
                    detail: format!("Almashtirish · {}", price_text(c.price)).into(),
                    surcharge: t.clone().into(),
                    is_default: false,
                });
            }
            let height = 60 + i64::try_from(choices.len()).unwrap_or(0) * 52 + 56;
            body = body.saturating_add(height + 10);
            CafeComboEditSlot {
                name: s.name.clone().into(),
                qty: i32::try_from(s.qty).unwrap_or(1),
                height_px: i32::try_from(height).unwrap_or(200),
                targeted: d.target == i32::try_from(i).unwrap_or(-2),
                choices: ModelRc::new(VecModel::from(choices)),
            }
        })
        .collect();
    let g = ui.global::<CafeCombo>();
    g.set_edit_slots(ModelRc::new(VecModel::from(rows)));
    g.set_edit_body_px(i32::try_from(body).unwrap_or(i32::MAX));
    g.set_target(d.target);
    g.set_target_text(if d.target < 0 {
        "Tanlangan taom yangi bo'lim bo'ladi".to_string()
    } else {
        format!("Tanlangan taom {}-bo'limga almashtirish bo'ladi", d.target + 1)
    }
    .into());
}

fn render_picks(ui: &MainWindow, db: &Database, d: &mut Draft, query: &str) {
    let found = match db.cafe_combo_candidates(query, &d.combo_id, PICK_LIMIT) {
        Ok(f) => f,
        Err(err) => {
            tracing::warn!(error = %err, "kombo: qidiruv ishlamadi");
            Vec::new()
        }
    };
    let rows: Vec<CafeComboPickRow> = found
        .iter()
        .map(|c| CafeComboPickRow { product_id: c.product_id.clone().into(), name: c.name.clone().into(), detail: price_text(c.price).into() })
        .collect();
    d.results = found;
    ui.global::<CafeCombo>().set_picks(ModelRc::new(VecModel::from(rows)));
}

fn with_draft<R>(f: impl FnOnce(&mut Draft) -> R) -> Option<R> {
    DRAFT.with(|d| d.borrow_mut().as_mut().map(f))
}

fn open_editor(ui: &MainWindow, db: &Database) -> Result<(), String> {
    let f = features(db);
    if !(f.is_cafe() && f.combos) {
        return Err("Kombo moduli o'chiq (Sozlamalar > Biznes turi va modullar)".into());
    }
    let g = ui.global::<CafeCombo>();
    let combo_id = g.get_product_id().to_string();
    if combo_id.is_empty() {
        return Err("Avval mahsulotni (masalan \"Kombo 1\") saqlang, keyin tarkibini kiriting".into());
    }
    let product = db.get_product_by_id(&combo_id).map_err(|e| e.to_string())?;
    if product.is_weighed || product.is_marked {
        return Err("Tarozi yoki markirovkali mahsulot kombo bo'la olmaydi".into());
    }
    let def = db.cafe_combo(&combo_id).map_err(|e| e.to_string())?;
    let off_def = def.clone();
    let cand = |c: &combos::ComboChoice| ComboCandidate { product_id: c.product_id.clone(), name: c.name.clone(), price: 0 };
    let slots: Vec<DraftSlot> = def
        .map(|d| {
            d.slots
                .iter()
                .map(|s| DraftSlot {
                    name: s.name.clone(),
                    qty: s.qty,
                    default: s.choices.first().map(&cand),
                    swaps: s.choices.iter().skip(1).map(|c| (cand(c), if c.surcharge > 0 { c.surcharge.to_string() } else { String::new() })).collect(),
                })
                .collect()
        })
        .unwrap_or_default();
    let mut draft = Draft { combo_id, slots, target: -1, results: Vec::new() };
    // Ro'yxatdagi narxlar (ta'rifda narx yo'q): joriy sotuv narxi.
    for s in &mut draft.slots {
        if let Some(d) = s.default.as_mut() {
            d.price = db.get_product_by_id(&d.product_id).map(|p| p.sale_price).unwrap_or(0);
        }
        for (c, _) in &mut s.swaps {
            c.price = db.get_product_by_id(&c.product_id).map(|p| p.sale_price).unwrap_or(0);
        }
    }
    g.set_dish_name(product.name.clone().into());
    g.set_price_text(format!("Kombo narxi: {}", price_text(product.sale_price)).into());
    g.set_query("".into());
    // O'chirilgan komponent: kassada kombo sotilmaydi (checkout rad etadi) — darhol ogohlantiramiz.
    let off = off_def.as_ref().map(combos::inactive_names).unwrap_or_default();
    if off.is_empty() {
        set_status(ui, "", false);
    } else {
        set_status(ui, &format!("Diqqat: tarkibdagi {} o'chirilgan — kombo sotilmaydi. Almashtiring yoki olib tashlang", off.iter().map(|n| format!("«{n}»")).collect::<Vec<_>>().join(", ")), true);
    }
    render_editor(ui, &draft);
    render_picks(ui, db, &mut draft, "");
    DRAFT.with(|d| *d.borrow_mut() = Some(draft));
    g.set_editor_open(true);
    Ok(())
}

/// Qoralamadan saqlash uchun kiritma (bo'sh qo'shimcha narx = 0).
fn draft_inputs(d: &Draft) -> Result<Vec<ComboSlotInput>, String> {
    let mut out = Vec::with_capacity(d.slots.len());
    for (i, s) in d.slots.iter().enumerate() {
        let Some(def) = &s.default else { return Err(format!("{}-bo'lim: asosiy taomni tanlang", i + 1)) };
        let mut swaps = Vec::with_capacity(s.swaps.len());
        for (c, t) in &s.swaps {
            let surcharge = if t.trim().is_empty() {
                0
            } else {
                crate::cafe::recipes::parse_qty_base(t).ok_or_else(|| format!("«{}»: qo'shimcha narx butun son bo'lsin", c.name))?
            };
            swaps.push(ComboSwapInput { product_id: c.product_id.clone(), surcharge });
        }
        out.push(ComboSlotInput { name: s.name.trim().to_string(), qty: s.qty, default_product_id: def.product_id.clone(), swaps });
    }
    Ok(out)
}

fn save(ui: &MainWindow, db: &Database) -> Result<String, String> {
    let (combo_id, inputs) = DRAFT
        .with(|d| d.borrow().as_ref().map(|d| draft_inputs(d).map(|i| (d.combo_id.clone(), i))))
        .ok_or_else(|| "Muharrir ochilmagan".to_string())??;
    match db.cafe_combo_save(&combo_id, &inputs) {
        Ok(()) => {}
        Err(DbError::Validation(m)) => return Err(m),
        Err(err) => return Err(format!("Saqlab bo'lmadi: {err}")),
    }
    ui.global::<CafeState>().invoke_reload_menu();
    if inputs.is_empty() {
        return Ok("Kombo tarkibi o'chirildi: mahsulot oddiy taom bo'lib sotiladi".into());
    }
    // Kombo o'z qoldig'isiz sotiladi (qoldig'i tarkibidan ayiriladi): formadagi "Qoldiqsiz" ham yoqiladi.
    ui.global::<CafeMenuForm>().set_stockless(true);
    let mut msg = format!("Kombo saqlandi: {} ta bo'lim", inputs.len());
    if !features(db).sell_without_stock {
        msg.push_str(". Diqqat: kombo sotilishi uchun \"Qoldiqsiz taomlar\" modulini yoqing");
    }
    Ok(msg)
}

// ------------------------------------------------------------------ ro'yxatdan o'tkazish

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    macro_rules! on {
        ($setter:ident, |$ui:ident, $st:ident $(, $arg:ident)*| $body:block) => {{
            let ui_weak = ui.as_weak();
            let st_rc = Rc::clone(state);
            ui.global::<CafeCombo>().$setter(move |$($arg),*| {
                let Some($ui) = ui_weak.upgrade() else { return };
                let Ok(mut $st) = st_rc.try_borrow_mut() else { return };
                $st.touch_activity();
                $body
            });
        }};
    }

    // ---- kassa: tanlov oynasi
    on!(on_pick, |ui, st, si, ci| {
        let _ = &mut st;
        let (Ok(si), Ok(ci)) = (usize::try_from(si), usize::try_from(ci)) else { return };
        let res = POPUP.with(|p| {
            let mut p = p.borrow_mut();
            let Some(p) = p.as_mut() else { return Ok(()) };
            let Popup { def, picks, .. } = p;
            combos::pick_choice(def, picks, si, ci, choice_available)
        });
        let g = ui.global::<CafeCombo>();
        match res {
            Ok(()) => g.set_popup_error("".into()),
            Err(msg) => g.set_popup_error(msg.into()),
        }
        render_popup(&ui);
    });

    on!(on_confirm, |ui, st| {
        confirm_popup(&ui, &mut st);
    });

    on!(on_cancel, |ui, st| {
        let _ = &mut st;
        close_popup(&ui);
    });

    // ---- muharrir
    on!(on_open_editor, |ui, st| {
        if let Err(msg) = open_editor(&ui, &st.db) {
            set_toast(&ui, &mut st, &msg, true);
        }
    });

    on!(on_close_editor, |ui, st| {
        let _ = &mut st;
        ui.global::<CafeCombo>().set_editor_open(false);
        ui.set_keyboard_open(false);
        DRAFT.with(|d| *d.borrow_mut() = None);
    });

    on!(on_search, |ui, st, query| {
        let db = st.db.clone();
        DRAFT.with(|d| {
            if let Some(d) = d.borrow_mut().as_mut() {
                render_picks(&ui, &db, d, query.as_str());
            }
        });
    });

    on!(on_set_target, |ui, st, idx| {
        let _ = &mut st;
        with_draft(|d| {
            d.target = if idx >= 0 && usize::try_from(idx).is_ok_and(|i| i < d.slots.len()) && d.target != idx { idx } else { -1 };
            render_editor(&ui, d);
        });
    });

    on!(on_add_pick, |ui, st, product_id| {
        let _ = &mut st;
        let res = with_draft(|d| -> Result<(), String> {
            let Some(c) = d.results.iter().find(|r| r.product_id == product_id.as_str()).cloned() else { return Ok(()) };
            match usize::try_from(d.target).ok().filter(|i| *i < d.slots.len()) {
                Some(i) => {
                    let s = &mut d.slots[i];
                    let dup = s.default.as_ref().is_some_and(|x| x.product_id == c.product_id)
                        || s.swaps.iter().any(|(x, _)| x.product_id == c.product_id);
                    if dup {
                        return Err(format!("«{}» bu bo'limda bor", c.name));
                    }
                    if s.swaps.len() >= combos::MAX_SWAPS {
                        return Err(format!("Bo'limda ko'pi bilan {} ta almashtirish", combos::MAX_SWAPS));
                    }
                    s.swaps.push((c, String::new()));
                }
                None => {
                    if d.slots.len() >= combos::MAX_SLOTS {
                        return Err(format!("Komboda ko'pi bilan {} ta bo'lim", combos::MAX_SLOTS));
                    }
                    d.slots.push(DraftSlot { name: String::new(), qty: 1, default: Some(c), swaps: Vec::new() });
                }
            }
            render_editor(&ui, d);
            Ok(())
        });
        match res {
            Some(Err(msg)) => set_status(&ui, &msg, true),
            _ => set_status(&ui, "", false),
        }
    });

    on!(on_remove_slot, |ui, st, idx| {
        let _ = &mut st;
        with_draft(|d| {
            let Ok(i) = usize::try_from(idx) else { return };
            if i < d.slots.len() {
                d.slots.remove(i);
                d.target = -1;
                render_editor(&ui, d);
            }
        });
    });

    on!(on_slot_qty, |ui, st, idx, delta| {
        let _ = &mut st;
        with_draft(|d| {
            let Some(s) = usize::try_from(idx).ok().and_then(|i| d.slots.get_mut(i)) else { return };
            s.qty = (s.qty + i64::from(delta)).clamp(1, combos::MAX_SLOT_QTY);
            render_editor(&ui, d);
        });
    });

    // Matn yozilganda model qayta qurilmaydi (fokus qoladi): faqat qoralama yangilanadi.
    on!(on_slot_name_edited, |ui, st, idx, text| {
        let _ = (&ui, &mut st);
        with_draft(|d| {
            if let Some(s) = usize::try_from(idx).ok().and_then(|i| d.slots.get_mut(i)) {
                s.name = text.to_string();
            }
        });
    });

    on!(on_surcharge_edited, |ui, st, si, ci, text| {
        let _ = (&ui, &mut st);
        with_draft(|d| {
            let Some(s) = usize::try_from(si).ok().and_then(|i| d.slots.get_mut(i)) else { return };
            // choice 0 = standart (qo'shimcha narxi yo'q), 1.. = almashtirishlar
            if let Some((_, t)) = usize::try_from(ci).ok().and_then(|c| c.checked_sub(1)).and_then(|c| s.swaps.get_mut(c)) {
                *t = text.to_string();
            }
        });
    });

    on!(on_remove_choice, |ui, st, si, ci| {
        let _ = &mut st;
        with_draft(|d| {
            let Ok(si) = usize::try_from(si) else { return };
            let Ok(ci) = usize::try_from(ci) else { return };
            let Some(s) = d.slots.get_mut(si) else { return };
            if ci == 0 {
                // Standart o'chsa birinchi almashtirish standart bo'ladi; almashtirish bo'lmasa bo'lim o'chadi.
                if s.swaps.is_empty() {
                    d.slots.remove(si);
                    d.target = -1;
                } else {
                    let (first, _) = s.swaps.remove(0);
                    s.default = Some(first);
                }
            } else if ci - 1 < s.swaps.len() {
                s.swaps.remove(ci - 1);
            }
            render_editor(&ui, d);
        });
    });

    on!(on_save, |ui, st| {
        ui.set_keyboard_open(false);
        match save(&ui, &st.db) {
            Ok(msg) => {
                ui.global::<CafeCombo>().set_editor_open(false);
                DRAFT.with(|d| *d.borrow_mut() = None);
                set_toast(&ui, &mut st, &msg, false);
            }
            Err(msg) => set_status(&ui, &msg, true),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::combos::ComboPickItem;

    fn product(id: &str, price: i64) -> Product {
        Product {
            id: id.into(),
            name: format!("T {id}"),
            barcode: format!("bc-{id}"),
            pack_barcode: None,
            category: "Kombo".into(),
            pack_qty: 1,
            stock_qty: 0,
            min_stock_qty: 0,
            cost_price: 0,
            sale_price: price,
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
        }
    }

    fn pick(drink: &str, surcharge: i64) -> ComboPick {
        ComboPick {
            items: vec![
                ComboPickItem { slot_no: 0, product_id: "burger".into(), name: "Burger".into(), qty: 1, surcharge: 0 },
                ComboPickItem { slot_no: 1, product_id: drink.into(), name: drink.into(), qty: 2, surcharge },
            ],
        }
    }

    #[test]
    fn same_combo_merges_other_swaps_are_their_own_line() {
        let mut cart: Vec<CartLine> = Vec::new();
        let k = product("kombo1", 45_000);
        assert_eq!(push_combo(&mut cart, k.clone(), pick("cola", 0)), 0);
        assert_eq!(push_combo(&mut cart, k.clone(), pick("cola", 0)), 0);
        assert_eq!(cart[0].qty, 2, "identical combo = one line");
        assert_eq!(push_combo(&mut cart, k.clone(), pick("fanta", 3_000)), 1, "another swap = own line");
        assert_eq!(cart[1].unit_price(), 48_000, "combo price + surcharge");
        assert_eq!(cart[0].line_total(), 90_000);
        assert!(!cart[0].is_plain(), "a scanned plain combo never joins a picked combo line");
        assert_eq!(cart[1].display_name(), "T kombo1 (Burger, fanta x2 (+3 000))");
        // components count toward stock demand: 2 combos x 2 cola + 1 x 2 fanta
        assert_eq!(component_demand(&cart, "cola"), 4);
        assert_eq!(component_demand(&cart, "fanta"), 2);
        assert_eq!(component_demand(&cart, "burger"), 3);
        // a plain line of the same product counts too
        cart.push(CartLine { product: product("cola", 8_000), sold_as_pack: false, qty: 3, marking_code: None, note: String::new(), combo: None });
        assert_eq!(component_demand(&cart, "cola"), 7);
        // a deactivated component refuses the add (checkout would refuse the sale)
        let mut gone = product("cola", 8_000);
        assert!(component_problem(&gone).is_none());
        gone.is_active = false;
        assert!(component_problem(&gone).is_some_and(|m| m.contains("o'chirilgan")));
        // a noted combo line is not merged into
        cart[0].note = "sousiz".into();
        assert_eq!(push_combo(&mut cart, k, pick("cola", 0)), 3);
    }
}
