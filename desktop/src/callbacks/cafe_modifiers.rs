//! Kafe modifikatorlari (2-bosqich, "M") — UI callbacklari: kassadagi tanlov oynasi, savatdagi `+ ` qatorlar,
//! mahsulot formasida taomga guruh biriktirish va "Modifikator guruhlari" paneli.
//!
//! Do'kon rejimida va "Modifikatorlar" moduli o'chiq bo'lsa hammasi inert: [`open_popup_if_needed`] `false` qaytaradi
//! (plitka odatdagidek qo'shiladi), `module-on = false` (formada bo'lim yo'q), savat belgilari bo'sh.
use crate::cafe::modifiers::{self, ModifierCandidate, ModifierGroupInput, ModifierGroupWithOptions};
use crate::cafe::CafeFeatures;
use crate::callbacks::cafe::{features, stockless};
use crate::db::DbError;
use crate::*;
use std::collections::HashSet;

const SEARCH_LIMIT: i64 = 30;

/// Ochiq tanlov oynasi.
struct Popup {
    product_id: String,
    dish_name: String,
    dish_price: i64,
    groups: Vec<ModifierGroupWithOptions>,
    selected: Vec<Vec<String>>,
    sell_without_stock: bool,
}

/// "Modifikator guruhlari" panelida tahrirlanayotgan guruh.
#[derive(Default)]
struct AdminDraft {
    /// `None` = yangi guruh.
    group_id: Option<String>,
    sort_order: i64,
    options: Vec<ModifierCandidate>,
    /// Oxirgi qidiruv natijalari ("+" bosilganda shu yerdan olinadi).
    results: Vec<ModifierCandidate>,
}

/// Mahsulot formasidagi guruh tanlovi (saqlanguncha xotirada).
#[derive(Clone)]
struct DishGroup {
    id: String,
    name: String,
    detail: String,
    on: bool,
}

thread_local! {
    static POPUP: RefCell<Option<Popup>> = RefCell::new(None);
    static ADMIN: RefCell<AdminDraft> = RefCell::new(AdminDraft::default());
    static DISH: RefCell<Vec<DishGroup>> = RefCell::new(Vec::new());
    /// Modifikator mahsulotlari id'lari (savat belgilari). Panelda guruh saqlanganda / o'chirilganda unutiladi.
    static MOD_IDS: RefCell<Option<HashSet<String>>> = RefCell::new(None);
}

fn module_on(f: &CafeFeatures) -> bool {
    f.is_cafe() && f.modifiers
}

fn modifier_ids(db: &Database) -> HashSet<String> {
    MOD_IDS.with(|cell| {
        let mut cell = cell.borrow_mut();
        if let Some(ids) = cell.as_ref() {
            return ids.clone();
        }
        let ids = match db.cafe_modifier_product_ids() {
            Ok(ids) => ids,
            Err(err) => {
                tracing::warn!(error = %err, "modifikator mahsulotlarini o'qib bo'lmadi");
                return HashSet::new();
            }
        };
        *cell = Some(ids.clone());
        ids
    })
}

fn forget_modifier_ids() {
    MOD_IDS.with(|cell| *cell.borrow_mut() = None);
}

fn group_detail(min_select: i64, max_select: i64, options: i64) -> String {
    format!("Kamida {min_select} · ko'pi bilan {max_select} · {options} ta variant")
}

// ------------------------------------------------------------------ ilgaklar (boshqa modullar chaqiradi)

/// `callbacks/cafe.rs::on_tile_clicked` dan (litsenziya va mahsulot tekshiruvidan keyin): taomga modifikator guruhi
/// biriktirilgan bo'lsa tanlov oynasini ochadi va `true` qaytaradi (plitka hali savatga qo'shilmaydi).
/// Do'kon, modul o'chiq, tarozi tovari yoki guruhsiz taom -> `false` (odatiy yo'l).
pub(crate) fn open_popup_if_needed(ui: &MainWindow, st: &mut AppState, product: &Product) -> bool {
    let f = features(&st.db);
    if !module_on(&f) || product.is_weighed {
        return false;
    }
    let mut groups = match st.db.modifier_groups_for(&product.id) {
        Ok(g) => g,
        Err(err) => {
            tracing::warn!(error = %err, product = %product.id, "modifikator guruhlarini o'qib bo'lmadi");
            return false;
        }
    };
    if groups.is_empty() {
        return false;
    }
    // Stop-list: to'xtatilgan variant "Tugagan" bo'lib ko'rinadi va tanlanmaydi (modul o'chiq -> bo'sh ro'yxat).
    let stops = crate::callbacks::cafe_stop::stopped_map(&st.db);
    modifiers::apply_stop_list(&mut groups, |id| stops.contains_key(id));
    let selected = groups.iter().map(|g| modifiers::default_selection(g, f.sell_without_stock)).collect();
    POPUP.with(|p| {
        *p.borrow_mut() = Some(Popup {
            product_id: product.id.clone(),
            dish_name: product.name.clone(),
            dish_price: product.sale_price,
            groups,
            selected,
            sell_without_stock: f.sell_without_stock,
        })
    });
    let g = ui.global::<CafeModifierState>();
    g.set_popup_error("".into());
    render_popup(ui);
    g.set_popup_open(true);
    true
}

/// `callbacks/cafe.rs::plain_merge_modifiers` dan: savatda variant (`+ `) qatori deb ko'riladigan mahsulotlar
/// (modul o'chiq bo'lsa bo'sh — savat belgilari bilan bir xil qoida).
pub(crate) fn cart_modifier_ids(db: &Database, f: &CafeFeatures) -> HashSet<String> {
    if module_on(f) {
        modifier_ids(db)
    } else {
        HashSet::new()
    }
}

/// `callbacks/cafe.rs::refresh_cart_side` dan (kafe rejimida): savat qatorlariga parallel "modifikator" belgilari.
pub(crate) fn refresh_line_flags(ui: &MainWindow, st: &AppState, f: &CafeFeatures) {
    let g = ui.global::<CafeModifierState>();
    let ids = if module_on(f) { modifier_ids(&st.db) } else { HashSet::new() };
    let flags: Vec<bool> = if ids.is_empty() {
        Vec::new()
    } else {
        st.active_cart().iter().map(|l| ids.contains(&l.product.id)).collect()
    };
    g.set_line_flags(ModelRc::new(VecModel::from(flags)));
}

/// `callbacks/cafe_menu_admin.rs::load_form` dan: formadagi "Modifikatorlar" bo'limi (`product_id = None` yangi taom).
pub(crate) fn load_dish_groups(ui: &MainWindow, db: &Database, product_id: Option<&str>) {
    let f = features(db);
    let g = ui.global::<CafeModifierState>();
    g.set_admin_open(false);
    g.set_module_on(module_on(&f));
    if !module_on(&f) {
        DISH.with(|d| d.borrow_mut().clear());
        g.set_dish_groups(ModelRc::new(VecModel::from(Vec::<CafeModAssignRow>::new())));
        return;
    }
    let linked: Vec<String> = match product_id {
        Some(id) => db.cafe_product_modifier_group_ids(id).unwrap_or_else(|err| {
            tracing::warn!(error = %err, "taom guruhlarini o'qib bo'lmadi");
            Vec::new()
        }),
        None => Vec::new(),
    };
    let rows = build_dish_groups(db, |id| linked.iter().any(|l| l == id));
    DISH.with(|d| *d.borrow_mut() = rows);
    render_dish_groups(ui);
}

/// `callbacks/cafe_menu_admin.rs::save_form` dan (mahsulot saqlangach): taomning guruhlari o'zgargan bo'lsa yoziladi.
/// Xato matni qaytadi (chaqiruvchi umumiy xatolar ro'yxatiga qo'shadi).
pub(crate) fn save_dish_groups(ui: &MainWindow, db: &Database, product_id: &str) -> Option<String> {
    if !ui.global::<CafeModifierState>().get_module_on() || !module_on(&features(db)) {
        return None;
    }
    let wanted: Vec<String> = DISH.with(|d| d.borrow().iter().filter(|g| g.on).map(|g| g.id.clone()).collect());
    let current = match db.cafe_product_modifier_group_ids(product_id) {
        Ok(v) => v,
        Err(err) => return Some(err.to_string()),
    };
    if current == wanted {
        return None;
    }
    db.cafe_set_product_modifier_groups(product_id, &wanted).err().map(|e| e.to_string())
}

// ------------------------------------------------------------------ tanlov oynasi

fn render_popup(ui: &MainWindow) {
    let g = ui.global::<CafeModifierState>();
    let view = POPUP.with(|p| {
        let p = p.borrow();
        let p = p.as_ref()?;
        let mut body_px: i64 = 32;
        let rows: Vec<CafeModGroupRow> = p
            .groups
            .iter()
            .enumerate()
            .map(|(gi, grp)| {
                let picked: &[String] = p.selected.get(gi).map(Vec::as_slice).unwrap_or(&[]);
                let options: Vec<CafeModOptionRow> = grp
                    .options
                    .iter()
                    .map(|o| CafeModOptionRow {
                        product_id: o.product_id.clone().into(),
                        name: o.name.clone().into(),
                        price_text: modifiers::price_delta_text(o.price).into(),
                        selected: picked.contains(&o.product_id),
                        available: o.available(p.sell_without_stock),
                    })
                    .collect();
                let rows = i32::try_from(options.len().div_ceil(3)).unwrap_or(i32::MAX / 64);
                body_px = body_px.saturating_add(32 + i64::from(rows) * 64);
                CafeModGroupRow {
                    id: grp.group.id.clone().into(),
                    name: grp.group.name.clone().into(),
                    hint: modifiers::selection_hint(grp.group.min_select, grp.group.max_select).into(),
                    rows,
                    options: ModelRc::new(VecModel::from(options)),
                }
            })
            .collect();
        let gaps = i64::try_from(rows.len().saturating_sub(1)).unwrap_or(0) * 14;
        let total = p.dish_price.saturating_add(modifiers::selection_total(&p.groups, &p.selected));
        Some((p.dish_name.clone(), rows, body_px.saturating_add(gaps), total))
    });
    let Some((title, rows, body_px, total)) = view else { return };
    g.set_popup_title(title.into());
    g.set_groups(ModelRc::new(VecModel::from(rows)));
    g.set_popup_body_px(i32::try_from(body_px).unwrap_or(i32::MAX));
    g.set_popup_total(format!("Qo'shish · {} so'm", format_uzs(total)).into());
}

fn close_popup(ui: &MainWindow) {
    POPUP.with(|p| *p.borrow_mut() = None);
    let g = ui.global::<CafeModifierState>();
    g.set_popup_open(false);
    g.set_popup_error("".into());
    g.set_groups(ModelRc::new(VecModel::from(Vec::<CafeModGroupRow>::new())));
}

/// "Qo'shish": tanlov tekshiriladi, keyin taom va tanlangan variantlar savatga yangi qatorlar guruhi bo'lib qo'shiladi.
fn confirm_popup(ui: &MainWindow, st: &mut AppState) {
    let pending = POPUP.with(|p| p.borrow().as_ref().map(|p| (p.product_id.clone(), p.groups.clone(), p.selected.clone())));
    let Some((dish_id, groups, selected)) = pending else {
        close_popup(ui);
        return;
    };
    let g = ui.global::<CafeModifierState>();
    if let Err(msg) = modifiers::validate_selection(&groups, &selected) {
        g.set_popup_error(msg.into());
        return;
    }
    // Variantlar qoldig'i taom qo'shilishidan OLDIN tekshiriladi: yarim buyurtma savatga tushmasin.
    let mut option_products: Vec<Product> = Vec::new();
    for opt in modifiers::selected_in_order(&groups, &selected) {
        match st.db.get_product_by_id(&opt.product_id) {
            Ok(p) if p.is_active && !p.is_weighed => {
                // oyna ochilgandan keyin stop-listga tushgan bo'lishi mumkin
                if let Some(msg) = crate::callbacks::cafe_stop::blocked(&st.db, &p.id, &p.name) {
                    g.set_popup_error(msg.into());
                    return;
                }
                let in_cart = cart_base_qty_for_product(st.active_cart(), &p.id);
                if !stockless(&st.db, &p.id) && p.stock_qty.saturating_sub(in_cart) < 1 {
                    g.set_popup_error(format!("Omborda qolmagan: {}", p.name).into());
                    return;
                }
                option_products.push(p);
            }
            _ => {
                g.set_popup_error(format!("Variant topilmadi yoki o'chirilgan: {}", opt.name).into());
                return;
            }
        }
    }
    let dish = match st.db.get_product_by_id(&dish_id) {
        Ok(p) if p.is_active => p,
        _ => {
            close_popup(ui);
            set_toast(ui, st, "Taom topilmadi yoki o'chirilgan", true);
            return;
        }
    };
    close_popup(ui);
    // Taom + variantlar yangi qatorlar sifatida ketma-ket (boshqa taomning variantlariga qo'shilmaydi). Biror narsa
    // qo'shilmasa (qoldiq tugagan va h.k.) sabab toast'da, hech narsa qo'shilmaydi.
    crate::cart_logic::add_dish_with_options_to_cart(ui, st, dish, option_products);
}

// ------------------------------------------------------------------ mahsulot formasi

/// Hamma faol guruhlar; `is_on(id)` = taomga biriktirilganmi.
fn build_dish_groups(db: &Database, is_on: impl Fn(&str) -> bool) -> Vec<DishGroup> {
    match db.cafe_modifier_groups() {
        Ok(list) => list
            .into_iter()
            .filter(|g| g.is_active)
            .map(|g| DishGroup {
                on: is_on(&g.id),
                detail: group_detail(g.min_select, g.max_select, g.option_count),
                id: g.id,
                name: g.name,
            })
            .collect(),
        Err(err) => {
            tracing::warn!(error = %err, "modifikator guruhlarini o'qib bo'lmadi");
            Vec::new()
        }
    }
}

fn render_dish_groups(ui: &MainWindow) {
    let rows: Vec<CafeModAssignRow> = DISH.with(|d| {
        d.borrow()
            .iter()
            .map(|g| CafeModAssignRow { id: g.id.clone().into(), name: g.name.clone().into(), detail: g.detail.clone().into(), on: g.on })
            .collect()
    });
    ui.global::<CafeModifierState>().set_dish_groups(ModelRc::new(VecModel::from(rows)));
}

/// Panel yopilganda: yangi / o'chirilgan guruhlar formaga tushadi, saqlanmagan belgilashlar saqlanib qoladi.
fn refresh_dish_groups_keep(ui: &MainWindow, db: &Database) {
    let on: Vec<String> = DISH.with(|d| d.borrow().iter().filter(|g| g.on).map(|g| g.id.clone()).collect());
    let rows = build_dish_groups(db, |id| on.iter().any(|o| o == id));
    DISH.with(|d| *d.borrow_mut() = rows);
    render_dish_groups(ui);
}

// ------------------------------------------------------------------ "Modifikator guruhlari" paneli

fn set_admin_status(ui: &MainWindow, msg: &str, is_error: bool) {
    let g = ui.global::<CafeModifierState>();
    g.set_admin_status_error(is_error);
    g.set_admin_status(msg.into());
}

fn price_text(price: i64) -> String {
    format!("{} so'm", format_uzs(price))
}

fn item_rows(items: &[ModifierCandidate]) -> ModelRc<CafeModItemRow> {
    let rows: Vec<CafeModItemRow> = items
        .iter()
        .map(|c| CafeModItemRow { product_id: c.product_id.clone().into(), name: c.name.clone().into(), price_text: price_text(c.price).into() })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

fn render_admin_groups(ui: &MainWindow, db: &Database) {
    let selected = ADMIN.with(|a| a.borrow().group_id.clone());
    let rows: Vec<CafeModAdminGroupRow> = match db.cafe_modifier_groups() {
        Ok(list) => list
            .into_iter()
            .map(|g| CafeModAdminGroupRow {
                selected: selected.as_deref() == Some(g.id.as_str()),
                detail: group_detail(g.min_select, g.max_select, g.option_count).into(),
                id: g.id.into(),
                name: g.name.into(),
            })
            .collect(),
        Err(err) => {
            set_admin_status(ui, &format!("Guruhlarni o'qib bo'lmadi: {err}"), true);
            Vec::new()
        }
    };
    ui.global::<CafeModifierState>().set_admin_groups(ModelRc::new(VecModel::from(rows)));
}

/// Variantlar va qidiruv natijalari (allaqachon qo'shilganlar natijada ko'rinmaydi).
fn render_admin_items(ui: &MainWindow) {
    let (options, results) = ADMIN.with(|a| {
        let a = a.borrow();
        let results: Vec<ModifierCandidate> =
            a.results.iter().filter(|r| !a.options.iter().any(|o| o.product_id == r.product_id)).cloned().collect();
        (a.options.clone(), results)
    });
    let g = ui.global::<CafeModifierState>();
    g.set_edit_options(item_rows(&options));
    g.set_search_results(item_rows(&results));
}

fn run_search(ui: &MainWindow, db: &Database, query: &str) {
    let results = match db.cafe_modifier_candidates(query, SEARCH_LIMIT) {
        Ok(r) => r,
        Err(err) => {
            set_admin_status(ui, &format!("Qidiruv xatosi: {err}"), true);
            Vec::new()
        }
    };
    ADMIN.with(|a| a.borrow_mut().results = results);
    render_admin_items(ui);
}

/// Tahrirlash maydonini guruh (yoki yangi guruh) bilan to'ldiradi.
fn open_editor(ui: &MainWindow, db: &Database, group_id: Option<&str>) {
    let g = ui.global::<CafeModifierState>();
    let mut draft = AdminDraft::default();
    let (name, min_select, max_select) = match group_id {
        Some(id) => match db.cafe_modifier_group(id) {
            Ok(Some(grp)) => {
                draft.group_id = Some(grp.id.clone());
                draft.sort_order = grp.sort_order;
                draft.options = match db.cafe_modifier_options(&grp.id) {
                    Ok(opts) => opts
                        .into_iter()
                        .map(|o| ModifierCandidate { product_id: o.product_id, name: o.name, price: o.price })
                        .collect(),
                    Err(err) => {
                        set_admin_status(ui, &format!("Variantlarni o'qib bo'lmadi: {err}"), true);
                        Vec::new()
                    }
                };
                (grp.name, grp.min_select, grp.max_select)
            }
            Ok(None) => {
                set_admin_status(ui, "Guruh topilmadi", true);
                return;
            }
            Err(err) => {
                set_admin_status(ui, &format!("Guruhni o'qib bo'lmadi: {err}"), true);
                return;
            }
        },
        None => {
            // Yangi guruh ro'yxat oxiriga.
            draft.sort_order = db
                .cafe_modifier_groups()
                .map(|l| l.iter().map(|g| g.sort_order).max().map_or(0, |m| m.saturating_add(10)))
                .unwrap_or(0);
            (String::new(), 0, 1)
        }
    };
    let is_new = draft.group_id.is_none();
    ADMIN.with(|a| *a.borrow_mut() = draft);
    g.set_edit_name(name.into());
    g.set_edit_min(i32::try_from(min_select).unwrap_or(0));
    g.set_edit_max(i32::try_from(max_select).unwrap_or(1));
    g.set_edit_is_new(is_new);
    g.set_search_text("".into());
    g.set_edit_visible(true);
    run_search(ui, db, "");
    render_admin_groups(ui, db);
}

fn save_group(ui: &MainWindow, db: &Database) {
    let g = ui.global::<CafeModifierState>();
    let (group_id, sort_order, option_ids) = ADMIN.with(|a| {
        let a = a.borrow();
        (a.group_id.clone(), a.sort_order, a.options.iter().map(|o| o.product_id.clone()).collect::<Vec<_>>())
    });
    let input = ModifierGroupInput {
        id: group_id,
        name: g.get_edit_name().to_string(),
        min_select: i64::from(g.get_edit_min()),
        max_select: i64::from(g.get_edit_max()),
        sort_order,
    };
    match db.cafe_modifier_group_save(&input, &option_ids) {
        Ok(id) => {
            forget_modifier_ids();
            ADMIN.with(|a| a.borrow_mut().group_id = Some(id));
            g.set_edit_is_new(false);
            g.set_edit_name(input.name.trim().to_string().into());
            set_admin_status(ui, "Saqlandi. Variantlar kassa menyusidan yashirildi.", false);
            render_admin_groups(ui, db);
            // Variant mahsulotlari menyudan yashirildi: kassa menyusi keyingi aylanishda qayta o'qiladi.
            ui.global::<CafeState>().invoke_reload_menu();
        }
        Err(DbError::Validation(msg)) => set_admin_status(ui, &msg, true),
        Err(err) => set_admin_status(ui, &format!("Saqlab bo'lmadi: {err}"), true),
    }
}

fn delete_group(ui: &MainWindow, db: &Database) {
    let Some(id) = ADMIN.with(|a| a.borrow().group_id.clone()) else {
        ui.global::<CafeModifierState>().set_edit_visible(false);
        return;
    };
    match db.cafe_modifier_group_delete(&id) {
        Ok(()) => {
            forget_modifier_ids();
            ADMIN.with(|a| *a.borrow_mut() = AdminDraft::default());
            ui.global::<CafeModifierState>().set_edit_visible(false);
            set_admin_status(ui, "Guruh o'chirildi (variant mahsulotlari o'z joyida qoldi)", false);
            render_admin_groups(ui, db);
        }
        Err(err) => set_admin_status(ui, &format!("O'chirib bo'lmadi: {err}"), true),
    }
}

// ------------------------------------------------------------------ ro'yxatdan o'tkazish

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    macro_rules! on {
        ($setter:ident, |$ui:ident, $st:ident $(, $arg:ident)*| $body:block) => {{
            let ui_weak = ui.as_weak();
            let st_rc = Rc::clone(state);
            ui.global::<CafeModifierState>().$setter(move |$($arg),*| {
                let Some($ui) = ui_weak.upgrade() else { return };
                let Ok(mut $st) = st_rc.try_borrow_mut() else { return };
                $st.touch_activity();
                $body
            });
        }};
    }

    // ---- kassa: tanlov oynasi
    on!(on_toggle_option, |ui, st, gi, oi| {
        let _ = &mut st;
        let (Ok(gi), Ok(oi)) = (usize::try_from(gi), usize::try_from(oi)) else { return };
        let res = POPUP.with(|p| {
            let mut p = p.borrow_mut();
            let Some(p) = p.as_mut() else { return Ok(()) };
            let sell_without_stock = p.sell_without_stock;
            let (Some(group), Some(sel)) = (p.groups.get(gi), p.selected.get_mut(gi)) else { return Ok(()) };
            modifiers::toggle_option(group, sel, oi, sell_without_stock)
        });
        let g = ui.global::<CafeModifierState>();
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

    // ---- mahsulot formasi
    on!(on_toggle_dish_group, |ui, st, idx| {
        let _ = &mut st;
        let Ok(idx) = usize::try_from(idx) else { return };
        DISH.with(|d| {
            if let Some(g) = d.borrow_mut().get_mut(idx) {
                g.on = !g.on;
            }
        });
        render_dish_groups(&ui);
    });

    // ---- "Modifikator guruhlari" paneli
    on!(on_open_admin, |ui, st| {
        ADMIN.with(|a| *a.borrow_mut() = AdminDraft::default());
        let g = ui.global::<CafeModifierState>();
        g.set_edit_visible(false);
        g.set_search_text("".into());
        set_admin_status(&ui, "", false);
        render_admin_groups(&ui, &st.db);
        g.set_admin_open(true);
    });

    on!(on_close_admin, |ui, st| {
        ui.global::<CafeModifierState>().set_admin_open(false);
        ui.set_keyboard_open(false);
        refresh_dish_groups_keep(&ui, &st.db);
    });

    on!(on_select_group, |ui, st, id| {
        set_admin_status(&ui, "", false);
        open_editor(&ui, &st.db, Some(id.as_str()));
    });

    on!(on_new_group, |ui, st| {
        set_admin_status(&ui, "", false);
        open_editor(&ui, &st.db, None);
    });

    on!(on_save_group, |ui, st| {
        ui.set_keyboard_open(false);
        save_group(&ui, &st.db);
    });

    on!(on_delete_group, |ui, st| {
        delete_group(&ui, &st.db);
    });

    on!(on_search, |ui, st, text| {
        run_search(&ui, &st.db, text.as_str());
    });

    on!(on_add_option, |ui, st, product_id| {
        let _ = &mut st;
        ADMIN.with(|a| {
            let mut a = a.borrow_mut();
            if a.options.iter().any(|o| o.product_id == product_id.as_str()) {
                return;
            }
            let found = a.results.iter().find(|r| r.product_id == product_id.as_str()).cloned();
            if let Some(c) = found {
                a.options.push(c);
            }
        });
        render_admin_items(&ui);
    });

    on!(on_remove_option, |ui, st, product_id| {
        let _ = &mut st;
        ADMIN.with(|a| a.borrow_mut().options.retain(|o| o.product_id != product_id.as_str()));
        render_admin_items(&ui);
    });
}
