//! Ombor -> Chiqim (board O12): pick a product, quantity from the keypad, reason, then write it off.
#![allow(unused_imports)]
use crate::*;

fn qty_of(is_weighed: bool, raw: &str) -> Result<i64, String> {
    if is_weighed {
        crate::weight::parse_kg_positive(raw)
    } else {
        match validation::parse_strict_qty(raw, "Miqdor", false) {
            Ok(v) if v > 0 => Ok(v),
            Ok(_) => Err("Miqdor 0 dan katta bo'lishi kerak".to_string()),
            Err(e) => Err(e.to_string()),
        }
    }
}

fn qty_label(unit: &str, qty_base: i64) -> String {
    if crate::weight::is_measured_unit(unit) {
        crate::weight::format_qty_stock(qty_base, unit)
    } else {
        format!("{qty_base} dona")
    }
}

/// "15 000 so'm" lost at purchase price, or "—" while the quantity is not a valid number.
fn loss_label(p: &crate::db::products::Product, raw_qty: &str) -> String {
    qty_of(p.is_weighed, raw_qty)
        .ok()
        .and_then(|q| crate::weight::line_amount(p.is_weighed, p.cost_price, q))
        .map(|v| format!("{} so'm", format_uzs(v)))
        .unwrap_or_else(|| "—".to_string())
}

pub(crate) fn refresh_writeoff_ui(ui: &MainWindow, st: &AppState) {
    let (since, until, _) = crate::callbacks::tags::day_bounds_utc(0, 1);
    let list = st.db.list_writeoffs(&since, &until, 100).unwrap_or_default();
    let total: i64 = list.iter().map(|w| w.total_loss).sum();
    let rows: Vec<WriteoffRow> = list
        .into_iter()
        .map(|w| WriteoffRow {
            time: crate::callbacks::tags::dm_time(&w.created_at, false, "").into(),
            name: w.product_name.into(),
            reason: w.reason.into(),
            qty_text: qty_label(crate::weight::unit_of(w.is_weighed, &w.unit), w.qty_base).into(),
        })
        .collect();
    ui.set_wo_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
    ui.set_wo_total_text(format!("\u{2212}{} so'm", format_uzs(total)).into());
}

fn clear_product(ui: &MainWindow) {
    ui.set_wo_product_id("".into());
    ui.set_wo_product_name("".into());
    ui.set_wo_product_info("".into());
    ui.set_wo_product_price("".into());
    ui.set_wo_loss_text("".into());
    ui.set_wo_note("".into());
    ui.set_writeoff_qty("1".into());
}

fn select_product(ui: &MainWindow, p: &crate::db::products::Product) {
    let stock = qty_label(p.unit_code(), p.stock_qty);
    let block = if p.pack_qty > 1 && !p.is_weighed { format!(" · 1 blok = {}", p.pack_qty) } else { String::new() };
    ui.set_wo_product_id(p.id.clone().into());
    ui.set_wo_product_name(p.name.clone().into());
    ui.set_wo_product_info(format!("Omborda {stock}{block}").into());
    ui.set_wo_product_price(price_text(p).into());
    ui.set_wo_unit(p.unit_code().into());
    ui.set_writeoff_qty("1".into());
    ui.set_wo_note("".into());
    ui.set_wo_loss_text(loss_label(p, "1").into());
    ui.set_wo_results(slint::ModelRc::new(slint::VecModel::from(Vec::<QuickItemRow>::new())));
    ui.set_writeoff_barcode("".into());
    ui.set_wo_error("".into());
}

fn price_text(p: &crate::db::products::Product) -> String {
    format!("{} so'm{}", format_uzs(p.sale_price), crate::weight::price_suffix(p.unit_code()))
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    macro_rules! on {
        ($setter:ident, |$ui:ident, $st:ident $(, $arg:ident)*| $body:block) => {{
            let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
            ui.$setter(move |$($arg),*| {
                let Some($ui) = ui_weak.upgrade() else { return };
                let mut $st = st_rc.borrow_mut();
                $st.touch_activity();
                $body
            });
        }};
    }
    on!(on_wo_search_edited, |ui, st, text| {
        ui.set_wo_error("".into());
        let q = text.trim().to_string();
        let found = if q.is_empty() {
            Vec::new()
        } else {
            st.db.search_products(&q, crate::db::products::ProductFilter::All, None, 5).unwrap_or_default()
        };
        let rows: Vec<QuickItemRow> = found
            .iter()
            .map(|p| QuickItemRow { id: p.id.clone().into(), barcode: p.barcode.clone().into(), name: p.name.clone().into(), price_text: price_text(p).into() })
            .collect();
        ui.set_wo_results(slint::ModelRc::new(slint::VecModel::from(rows)));
    });
    on!(on_wo_search_accepted, |ui, st, text| {
        let q = text.trim().to_string();
        if q.is_empty() {
            return;
        }
        // a scanned barcode (or SKU) picks the product at once; typed names pick when only one product matches
        if let Ok(Some(m)) = st.db.resolve_scanned_code(&q) {
            select_product(&ui, &m.product);
            return;
        }
        let found = st.db.search_products(&q, crate::db::products::ProductFilter::All, None, 5).unwrap_or_default();
        match found.as_slice() {
            [only] => select_product(&ui, only),
            [] => ui.set_wo_error("Tovar topilmadi".into()),
            _ => {}
        }
    });
    on!(on_wo_pick, |ui, st, id| {
        match st.db.get_product_by_id(&id) {
            Ok(p) => select_product(&ui, &p),
            Err(e) => ui.set_wo_error(e.to_string().into()),
        }
    });
    on!(on_wo_qty_changed, |ui, st, qty| {
        let id = ui.get_wo_product_id().to_string();
        if let Ok(p) = st.db.get_product_by_id(&id) {
            ui.set_wo_loss_text(loss_label(&p, &qty).into());
        }
    });
    ui.on_wo_strip_last(|s| {
        let mut t = s.to_string();
        t.pop();
        t.into()
    });
    on!(on_wo_submit, |ui, st, id, qty, reason| {
        let p = match st.db.get_product_by_id(&id) {
            Ok(p) => p,
            Err(_) => {
                ui.set_wo_error("Avval tovarni tanlang".into());
                return;
            }
        };
        let qty_base = match qty_of(p.is_weighed, &qty) {
            Ok(v) => v,
            Err(msg) => {
                ui.set_wo_error(msg.into());
                return;
            }
        };
        let user = ui.get_active_user().to_string();
        match st.db.record_writeoff(&p.id, qty_base, &reason, &user) {
            Ok(w) => {
                clear_product(&ui);
                ui.set_wo_error("".into());
                refresh_products_and_kpis(&ui, &st, "");
                refresh_writeoff_ui(&ui, &st);
                st.sync_state.trigger_now();
                set_toast(&ui, &mut st, &format!("Hisobdan chiqarildi: {} (-{})", w.product_name, qty_label(p.unit_code(), w.qty_base)), false);
            }
            Err(err) => {
                ui.set_wo_error(err.to_string().into());
                set_toast(&ui, &mut st, &err.to_string(), true);
            }
        }
    });
}
