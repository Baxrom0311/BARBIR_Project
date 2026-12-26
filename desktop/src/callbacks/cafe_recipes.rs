//! Texnik karta muharriri (V2, 2-bosqich): Ombor mahsulot formasidagi "Texnik karta" tugmasi.
//!
//! Do'kon rejimida yoki "Texnik karta" moduli o'chiq bo'lsa `CafeRecipe.enabled = false`: tugma ham, muharrir ham
//! ko'rinmaydi. Tannarx / marja faqat egasi sessiyasida (`is-owner-session`) hisoblanadi va ko'rsatiladi.
//! Qoralama (tahrir qilinayotgan retsept) shu faylning thread-local holatida; saqlash `cafe_set_recipe` orqali.
use crate::cafe::recipes::{self, RecipeIngredient, RecipeLineInput};
use crate::callbacks::cafe::features;
use crate::*;
use slint::Model;

/// Ro'yxatdagi qidiruv natijalari soni.
const PICK_LIMIT: i64 = 12;

struct Draft {
    product_id: String,
    sale_price: i64,
    show_cost: bool,
    lines: Vec<RecipeIngredient>,
    /// Kassir yozgan matn (qatorlar qayta qurilganda ham saqlanadi).
    qty_text: Vec<String>,
}

thread_local! {
    static DRAFT: RefCell<Option<Draft>> = RefCell::new(None);
}

/// Mahsulot formasi ochilganda (`cafe_menu_admin::load_form` dan): tugma holati va mahsulot id'si.
pub(crate) fn load_form(ui: &MainWindow, db: &Database, product_id: Option<&str>) {
    let f = features(db);
    let g = ui.global::<CafeRecipe>();
    g.set_editor_open(false);
    g.set_enabled(f.is_cafe() && f.recipes);
    g.set_product_id(product_id.unwrap_or("").into());
    DRAFT.with(|d| *d.borrow_mut() = None);
}

fn default_qty(l: &RecipeIngredient) -> i64 {
    if l.is_weighed {
        100
    } else {
        1
    }
}

fn row_of(l: &RecipeIngredient, qty_text: &str, show_cost: bool) -> CafeRecipeRow {
    let valid = recipes::parse_qty_base(qty_text).is_some_and(|q| q > 0);
    CafeRecipeRow {
        ingredient_id: l.ingredient_id.clone().into(),
        name: l.name.clone().into(),
        unit: recipes::qty_unit_label(&l.unit).into(),
        qty: qty_text.into(),
        cost_text: if show_cost {
            format!("{} so'm", format_uzs(recipes::ingredient_cost(l.cost_price, l.qty_base, l.is_weighed))).into()
        } else {
            SharedString::new()
        },
        stock_text: crate::weight::stock_label_unit(&l.unit, l.stock_qty, 1).into(),
        bad: !valid,
    }
}

fn pick_of(l: &RecipeIngredient, show_cost: bool) -> CafeRecipePick {
    let stock = crate::weight::stock_label_unit(&l.unit, l.stock_qty, 1);
    let detail = if show_cost {
        format!(
            "{stock} · {} so'm{}",
            format_uzs(l.cost_price),
            crate::weight::price_suffix(&l.unit)
        )
    } else {
        stock
    };
    CafeRecipePick { product_id: l.ingredient_id.clone().into(), name: l.name.clone().into(), detail: detail.into() }
}

/// Jami: porsiya tannarxi, sotuv narxi, marja (faqat egasiga).
fn render_totals(ui: &MainWindow, d: &Draft) {
    let g = ui.global::<CafeRecipe>();
    if !d.show_cost {
        g.set_sale_text("".into());
        g.set_cost_text("".into());
        g.set_margin_text("".into());
        g.set_margin_ok(true);
        return;
    }
    let cost = recipes::portion_cost(d.lines.iter().map(|l| (l.cost_price, l.qty_base, l.is_weighed)));
    let margin = d.sale_price - cost;
    g.set_sale_text(format!("{} so'm", format_uzs(d.sale_price)).into());
    g.set_cost_text(format!("{} so'm", format_uzs(cost)).into());
    let pct = if d.sale_price > 0 {
        format!(" ({}%)", i128::from(margin) * 100 / i128::from(d.sale_price))
    } else {
        String::new()
    };
    g.set_margin_text(format!("{} so'm{pct}", format_uzs(margin)).into());
    g.set_margin_ok(margin >= 0);
}

/// Qatorlar modelini butunlay qayta quradi (qo'shish / o'chirish / ochish).
fn render_rows(ui: &MainWindow, d: &Draft) {
    let rows: Vec<CafeRecipeRow> =
        d.lines.iter().zip(d.qty_text.iter()).map(|(l, t)| row_of(l, t, d.show_cost)).collect();
    ui.global::<CafeRecipe>().set_rows(ModelRc::new(VecModel::from(rows)));
    render_totals(ui, d);
}

fn render_picks(ui: &MainWindow, db: &Database, d: &Draft, query: &str) {
    let g = ui.global::<CafeRecipe>();
    match db.cafe_recipe_candidates(query, &d.product_id, PICK_LIMIT + d.lines.len() as i64) {
        Ok(found) => {
            let picks: Vec<CafeRecipePick> = found
                .iter()
                .filter(|c| !d.lines.iter().any(|l| l.ingredient_id == c.ingredient_id))
                .take(PICK_LIMIT as usize)
                .map(|c| pick_of(c, d.show_cost))
                .collect();
            g.set_picks(ModelRc::new(VecModel::from(picks)));
        }
        Err(err) => {
            tracing::warn!(error = %err, "texnik karta: xomashyo qidiruvi ishlamadi");
            g.set_picks(ModelRc::new(VecModel::from(Vec::<CafeRecipePick>::new())));
        }
    }
}

fn set_status(ui: &MainWindow, msg: &str, is_error: bool) {
    let g = ui.global::<CafeRecipe>();
    g.set_status_error(is_error);
    g.set_status(msg.into());
}

/// Muharrirni ochadi. Xato bo'lsa matni qaytadi (toast).
fn open_editor(ui: &MainWindow, db: &Database) -> Result<(), String> {
    let g = ui.global::<CafeRecipe>();
    let f = features(db);
    if !(f.is_cafe() && f.recipes) {
        return Err("Texnik karta moduli o'chiq (Sozlamalar > Biznes turi va modullar)".into());
    }
    let product_id = g.get_product_id().to_string();
    if product_id.is_empty() {
        return Err("Avval mahsulotni saqlang, keyin texnik kartani to'ldiring".into());
    }
    let product = db.get_product_by_id(&product_id).map_err(|e| e.to_string())?;
    if product.is_weighed {
        return Err("Tarozida (kg / litr) sotiladigan taomga texnik karta qo'yib bo'lmaydi".into());
    }
    let lines = db.cafe_recipe(&product_id).map_err(|e| e.to_string())?;
    let qty_text: Vec<String> = lines.iter().map(|l| l.qty_base.to_string()).collect();
    let draft = Draft {
        product_id,
        sale_price: product.sale_price,
        // Kassir hech qachon Ombor formasini ko'rmaydi; omborchi (egasi emas) ham tannarxni ko'rmaydi.
        show_cost: ui.get_is_owner_session(),
        lines,
        qty_text,
    };
    g.set_dish_name(product.name.clone().into());
    g.set_show_cost(draft.show_cost);
    g.set_query("".into());
    set_status(ui, "", false);
    render_rows(ui, &draft);
    render_picks(ui, db, &draft, "");
    DRAFT.with(|d| *d.borrow_mut() = Some(draft));
    g.set_editor_open(true);
    Ok(())
}

/// Saqlaydi. `Ok(xabar)` muvaffaqiyat (muharrir yopiladi), `Err(xabar)` muharrirda ko'rsatiladi.
fn save(ui: &MainWindow, db: &Database) -> Result<String, String> {
    let (product_id, inputs) = DRAFT.with(|d| {
        let d = d.borrow();
        let Some(d) = d.as_ref() else { return Err("Muharrir ochilmagan".to_string()) };
        let mut inputs = Vec::with_capacity(d.lines.len());
        for (l, t) in d.lines.iter().zip(d.qty_text.iter()) {
            match recipes::parse_qty_base(t) {
                Some(q) if q > 0 => inputs.push(RecipeLineInput { ingredient_id: l.ingredient_id.clone(), qty_base: q }),
                _ => {
                    return Err(format!(
                        "«{}» miqdorini kiriting ({}, butun son)",
                        l.name,
                        recipes::qty_unit_label(&l.unit)
                    ))
                }
            }
        }
        Ok((d.product_id.clone(), inputs))
    })?;
    db.cafe_set_recipe(&product_id, &inputs).map_err(|e| e.to_string())?;
    if inputs.is_empty() {
        return Ok("Texnik karta o'chirildi".into());
    }
    // Texnik kartali taom o'z qoldig'isiz sotiladi: qoldig'i xomashyodan ayiriladi (aks holda ikki marta ayiriladi
    // yoki 0 qoldiqda sotuv rad etiladi). Formadagi "Qoldiqsiz (taom)" ham yoqiladi, keyingi saqlash uni qaytarmasin.
    let mut msg = format!("Texnik karta saqlandi: {} ta xomashyo", inputs.len());
    if db.product_tracks_stock(&product_id).unwrap_or(true) {
        match db.set_track_stock(&product_id, false) {
            Ok(()) => msg.push_str(" · taom qoldiqsiz qilindi"),
            Err(err) => tracing::warn!(error = %err, "texnik karta: taomni qoldiqsiz qilib bo'lmadi"),
        }
    }
    ui.global::<CafeMenuForm>().set_stockless(true);
    ui.global::<CafeState>().invoke_reload_menu();
    Ok(msg)
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    macro_rules! on {
        ($setter:ident, |$ui:ident, $st:ident $(, $arg:ident)*| $body:block) => {{
            let ui_weak = ui.as_weak();
            let st_rc = Rc::clone(state);
            ui.global::<CafeRecipe>().$setter(move |$($arg),*| {
                let Some($ui) = ui_weak.upgrade() else { return };
                let Ok(mut $st) = st_rc.try_borrow_mut() else { return };
                $st.touch_activity();
                $body
            });
        }};
    }

    on!(on_open_editor, |ui, st| {
        if let Err(msg) = open_editor(&ui, &st.db) {
            set_toast(&ui, &mut st, &msg, true);
        }
    });

    on!(on_close_editor, |ui, st| {
        let _ = &mut st;
        ui.global::<CafeRecipe>().set_editor_open(false);
        DRAFT.with(|d| *d.borrow_mut() = None);
    });

    on!(on_search, |ui, st, query| {
        DRAFT.with(|d| {
            if let Some(d) = d.borrow().as_ref() {
                render_picks(&ui, &st.db, d, query.as_str());
            }
        });
    });

    on!(on_add_ingredient, |ui, st, ingredient_id| {
        let id = ingredient_id.to_string();
        let (product_id, already, count) = DRAFT.with(|d| {
            d.borrow().as_ref().map_or((String::new(), true, 0), |d| {
                (d.product_id.clone(), d.lines.iter().any(|l| l.ingredient_id == id), d.lines.len())
            })
        });
        if product_id.is_empty() {
            return;
        }
        if already {
            set_status(&ui, "Bu xomashyo retseptda bor", true);
            return;
        }
        if count >= recipes::MAX_INGREDIENTS {
            set_status(&ui, &format!("Ko'pi bilan {} ta xomashyo", recipes::MAX_INGREDIENTS), true);
            return;
        }
        // Qidiruvdagi bilan bir xil tekshiruv (qoldiqli, taomning o'zi emas); saqlashda DB yana tekshiradi.
        let found = match st.db.get_product_by_id(&id) {
            Ok(p) => p,
            Err(err) => {
                set_status(&ui, &format!("Xomashyo topilmadi: {err}"), true);
                return;
            }
        };
        if !st.db.product_tracks_stock(&id).unwrap_or(true) || id == product_id {
            set_status(&ui, "Bu mahsulot xomashyo bo'la olmaydi", true);
            return;
        }
        let mut line = RecipeIngredient {
            unit: crate::weight::unit_of(found.is_weighed, &found.unit).to_string(),
            ingredient_id: found.id,
            name: found.name,
            is_weighed: found.is_weighed,
            qty_base: 0,
            cost_price: found.cost_price,
            stock_qty: found.stock_qty,
        };
        line.qty_base = default_qty(&line);
        let query = ui.global::<CafeRecipe>().get_query().to_string();
        DRAFT.with(|d| {
            let mut d = d.borrow_mut();
            if let Some(d) = d.as_mut() {
                d.qty_text.push(line.qty_base.to_string());
                d.lines.push(line);
                render_rows(&ui, d);
                render_picks(&ui, &st.db, d, &query);
            }
        });
        set_status(&ui, "", false);
    });

    on!(on_remove_line, |ui, st, index| {
        let query = ui.global::<CafeRecipe>().get_query().to_string();
        DRAFT.with(|d| {
            let mut d = d.borrow_mut();
            let Some(d) = d.as_mut() else { return };
            let Ok(i) = usize::try_from(index) else { return };
            if i >= d.lines.len() {
                return;
            }
            d.lines.remove(i);
            d.qty_text.remove(i);
            render_rows(&ui, d);
            render_picks(&ui, &st.db, d, &query);
        });
        set_status(&ui, "", false);
    });

    // Miqdor yozilganda: faqat shu qator va jami yangilanadi (model qayta qurilmaydi, fokus qoladi).
    on!(on_qty_edited, |ui, st, index, text| {
        let _ = &mut st;
        DRAFT.with(|d| {
            let mut d = d.borrow_mut();
            let Some(d) = d.as_mut() else { return };
            let Ok(i) = usize::try_from(index) else { return };
            if i >= d.lines.len() || i >= d.qty_text.len() {
                return;
            }
            let qty = recipes::parse_qty_base(text.as_str()).unwrap_or(0).max(0);
            d.lines[i].qty_base = qty;
            d.qty_text[i] = text.to_string();
            let row = row_of(&d.lines[i], text.as_str(), d.show_cost);
            let rows = ui.global::<CafeRecipe>().get_rows();
            if i < rows.row_count() {
                rows.set_row_data(i, row);
            }
            render_totals(&ui, d);
        });
    });

    on!(on_save, |ui, st| {
        match save(&ui, &st.db) {
            Ok(msg) => {
                ui.global::<CafeRecipe>().set_editor_open(false);
                DRAFT.with(|d| *d.borrow_mut() = None);
                set_toast(&ui, &mut st, &msg, false);
            }
            Err(msg) => set_status(&ui, &msg, true),
        }
    });
}
