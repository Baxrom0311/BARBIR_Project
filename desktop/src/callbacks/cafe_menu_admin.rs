//! Kafe menyusi boshqaruvi (V2): Ombor mahsulot formasidagi "Kafe menyusi" bo'limi (menyuda ko'rsatish,
//! oshxonaga yuborish, qoldiqsiz taom, plitka rangi), "Menyu tartibi" ro'yxati va Ombor jadvalidagi "Taom" qatori.
//!
//! Do'kon rejimida (`business_type == "shop"`) hammasi inert: `CafeMenuForm.enabled = false` (bo'lim ko'rinmaydi),
//! `save_form` hech narsa yozmaydi, `mark_dish_rows` qatorlarni o'zgartirmaydi.
use crate::cafe::CafeMenuItemInput;
use crate::callbacks::cafe::features;
use crate::*;

/// Mahsulot formasi ochilganda (`load_tax_into_ui` yonida): `product_id = None` yangi mahsulot.
pub(crate) fn load_form(ui: &MainWindow, db: &Database, product_id: Option<&str>) {
    let f = features(db);
    let g = ui.global::<CafeMenuForm>();
    g.set_order_open(false);
    g.set_enabled(f.is_cafe());
    // Modifikator guruhlari bo'limi (do'kon / modul o'chiq -> ko'rinmaydi).
    crate::callbacks::cafe_modifiers::load_dish_groups(ui, db, product_id);
    crate::callbacks::cafe_recipes::load_form(ui, db, product_id);
    crate::callbacks::cafe_combos::load_form(ui, db, product_id);
    if !f.is_cafe() {
        return;
    }
    g.set_mxik_open(false);
    refresh_mxik_warning(ui, db);
    match product_id {
        Some(id) => {
            let item = match db.cafe_menu_item(id) {
                Ok(v) => v.unwrap_or_default(),
                Err(err) => {
                    tracing::warn!(error = %err, "kafe menyu sozlamasini o'qib bo'lmadi");
                    CafeMenuItemInput::default()
                }
            };
            let tracked = db.product_tracks_stock(id).unwrap_or(true);
            g.set_show_in_menu(item.is_visible);
            g.set_to_kitchen(item.send_to_kitchen);
            g.set_stockless(!tracked);
            g.set_tile_color(item.tile_color.trim().to_ascii_uppercase().into());
        }
        None => {
            // Yangi mahsulot kafe rejimida: menyuda, oshxonaga, "Qoldiqsiz taomlar" moduli yoqilgan bo'lsa qoldiqsiz.
            g.set_show_in_menu(true);
            g.set_to_kitchen(true);
            g.set_stockless(f.sell_without_stock);
            g.set_tile_color("".into());
        }
    }
}

/// Mahsulot saqlangandan keyin (id ma'lum): menyu sozlamasi va `track_stock` yoziladi, kassa menyusi qayta o'qiladi.
/// Xato bo'lsa matni qaytadi (chaqiruvchi toast'da ko'rsatadi); mahsulotning o'zi baribir saqlangan.
pub(crate) fn save_form(ui: &MainWindow, db: &Database, product_id: &str) -> Option<String> {
    let g = ui.global::<CafeMenuForm>();
    if !g.get_enabled() || !features(db).is_cafe() {
        return None;
    }
    let mut errors: Vec<String> = Vec::new();
    // Tartib raqami saqlanib qoladi ("Menyu tartibi" da o'zgaradi).
    let sort_order = match db.cafe_menu_item(product_id) {
        Ok(v) => v.map_or(0, |i| i.sort_order),
        Err(err) => {
            errors.push(err.to_string());
            0
        }
    };
    if errors.is_empty() {
        let item = CafeMenuItemInput {
            product_id: product_id.to_string(),
            sort_order,
            tile_color: g.get_tile_color().to_string(),
            is_visible: g.get_show_in_menu(),
            send_to_kitchen: g.get_to_kitchen(),
        };
        if let Err(err) = db.cafe_menu_upsert(&item) {
            errors.push(err.to_string());
        }
    }
    let track = !g.get_stockless();
    let current = db.product_tracks_stock(product_id).unwrap_or(true);
    // Qoldiqsiz taom har saqlashda qayta yuboriladi: oddiy product_upsert hodisasida `track_stock` yo'q.
    if track != current || !track {
        if let Err(err) = db.set_track_stock(product_id, track) {
            errors.push(err.to_string());
        }
    }
    if let Some(err) = crate::callbacks::cafe_modifiers::save_dish_groups(ui, db, product_id) {
        errors.push(err);
    }
    // Kassa menyusi keyingi aylanishda qayta o'qiladi (callback o'zi Timer bilan kechiktiradi).
    ui.global::<CafeState>().invoke_reload_menu();
    if errors.is_empty() {
        None
    } else {
        Some(errors.join("; "))
    }
}

/// Ombor jadvali (kafe rejimi): qoldiqsiz taomlar qoldiq o'rniga "Taom" deb ko'rsatiladi, "Kam" / "Tugagan"
/// filtrlariga va ogohlantirishlariga tushmaydi. Do'konda qatorlar o'zgarmaydi.
pub(crate) fn mark_dish_rows(db: &Database, filter: ProductFilter, rows: Vec<ProductRow>) -> Vec<ProductRow> {
    if !features(db).is_cafe() {
        return rows;
    }
    let dishes = match db.stockless_product_ids() {
        Ok(d) if !d.is_empty() => d,
        _ => return rows,
    };
    let stock_filter = matches!(filter, ProductFilter::LowStock | ProductFilter::OutOfStock);
    rows.into_iter()
        .filter_map(|mut r| {
            if !dishes.contains(r.id.as_str()) {
                return Some(r);
            }
            if stock_filter {
                return None;
            }
            r.stock_status = 0;
            r.stock_plain = "Taom".into();
            r.total_plain = "".into();
            r.stock_packs_text = "Taom".into();
            r.stock_total_text = "".into();
            Some(r)
        })
        .collect()
}

/// "Menyu tartibi" ro'yxati (faqat menyuda ko'rinadigan tovarlar, kassadagi tartibda).
fn load_order_rows(ui: &MainWindow, db: &Database) -> Result<(), String> {
    let tiles = db.cafe_menu().map_err(|e| e.to_string())?;
    let rows: Vec<CafeMenuOrderRow> = tiles
        .iter()
        .enumerate()
        .map(|(i, t)| CafeMenuOrderRow {
            product_id: t.product_id.clone().into(),
            name: t.name.clone().into(),
            category: t.category.clone().into(),
            first: i == 0 || tiles[i - 1].category != t.category,
            last: tiles.get(i + 1).map_or(true, |n| n.category != t.category),
        })
        .collect();
    ui.global::<CafeMenuForm>().set_order_rows(ModelRc::new(VecModel::from(rows)));
    Ok(())
}

// ------------------------------------------------------------------ umumiy ovqatlanish MXIK

fn fiscal_on(db: &Database) -> bool {
    crate::profile::ShopProfile::load(db).fiscal.provider != "off"
}

/// Kodsiz taomlar ro'yxati qisqa matnda: "Lavash, Cola, Somsa va yana 4 ta".
fn names_preview(names: &[String], max: usize) -> String {
    let mut text = names.iter().take(max).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > max {
        text.push_str(&format!(" va yana {} ta", names.len() - max));
    }
    text
}

/// Formadagi ogohlantirish: fiskal chek yoqilgan va menyuda MXIK kodi yo'q taom bor bo'lsa (bloklamaydi).
fn refresh_mxik_warning(ui: &MainWindow, db: &Database) {
    let g = ui.global::<CafeMenuForm>();
    if !fiscal_on(db) {
        g.set_mxik_warning("".into());
        g.set_mxik_missing_text("".into());
        return;
    }
    let missing: Vec<String> = match db.cafe_menu_without_mxik() {
        Ok(v) => v.into_iter().map(|d| d.name).collect(),
        Err(err) => {
            tracing::warn!(error = %err, "MXIK kodsiz taomlarni o'qib bo'lmadi");
            Vec::new()
        }
    };
    if missing.is_empty() {
        g.set_mxik_warning("".into());
        g.set_mxik_missing_text("".into());
    } else {
        g.set_mxik_warning(format!("Fiskal chek: {} ta taomda MXIK kodi yo'q", missing.len()).into());
        g.set_mxik_missing_text(format!("MXIK kodi yo'q: {}", names_preview(&missing, 12)).into());
    }
}

fn load_mxik_rows(ui: &MainWindow, db: &Database) -> Result<(), String> {
    let rows = db.cafe_mxik_overview().map_err(|e| e.to_string())?;
    let rows: Vec<CafeMxikRow> = rows
        .into_iter()
        .map(|r| CafeMxikRow {
            label: if r.category.trim().is_empty() { "Boshqa".into() } else { r.category.clone().into() },
            detail: if r.missing > 0 {
                format!("{} ta taom · {} tasida kod yo'q", r.dishes, r.missing).into()
            } else {
                format!("{} ta taom · hammasida kod bor", r.dishes).into()
            },
            code: r.default_code.into(),
            missing: i32::try_from(r.missing).unwrap_or(i32::MAX),
            category: r.category.into(),
        })
        .collect();
    ui.global::<CafeMenuForm>().set_mxik_rows(ModelRc::new(VecModel::from(rows)));
    refresh_mxik_warning(ui, db);
    Ok(())
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.global::<CafeMenuForm>().on_open_mxik(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Ok(mut st) = st_rc.try_borrow_mut() else { return };
            st.touch_activity();
            let g = ui.global::<CafeMenuForm>();
            g.set_mxik_guidance(crate::cafe::mxik::guidance_text().into());
            g.set_mxik_combo_code(crate::cafe::mxik::COMBO_MXIK.into());
            g.set_mxik_category("".into());
            g.set_mxik_category_label("".into());
            g.set_mxik_code("".into());
            g.set_mxik_status("".into());
            g.set_mxik_status_error(false);
            match load_mxik_rows(&ui, &st.db) {
                Ok(()) => g.set_mxik_open(true),
                Err(err) => set_toast(&ui, &mut st, &format!("Menyuni o'qib bo'lmadi: {err}"), true),
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.global::<CafeMenuForm>().on_mxik_apply(move |category, code| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Ok(mut st) = st_rc.try_borrow_mut() else { return };
            st.touch_activity();
            let g = ui.global::<CafeMenuForm>();
            let status = |msg: &str, err: bool| {
                g.set_mxik_status_error(err);
                g.set_mxik_status(msg.into());
            };
            if g.get_mxik_category_label().is_empty() {
                status("Avval kategoriyani tanlang", true);
                return;
            }
            let saved = match st.db.cafe_set_category_mxik(&category, &code) {
                Ok(saved) => saved,
                Err(err) => {
                    status(&err.to_string(), true);
                    return;
                }
            };
            if saved.is_empty() {
                // Bo'sh kod = standart kod o'chirildi; taomlarga qo'yadigan narsa yo'q (xato emas).
                match load_mxik_rows(&ui, &st.db) {
                    Ok(()) => status("Standart kod o'chirildi", false),
                    Err(err) => status(&format!("Standart kod o'chirildi, lekin ro'yxatni o'qib bo'lmadi: {err}"), true),
                }
                return;
            }
            let updated = match st.db.cafe_apply_category_mxik(&category, &code) {
                Ok(ids) => ids,
                Err(err) => {
                    status(&err.to_string(), true);
                    return;
                }
            };
            // Ochiq mahsulot formasidagi bo'sh MXIK maydoni ham to'ladi: aks holda "Saqlash" kodni bo'sh qilib yozardi.
            let pid = ui.get_intake_product_id().to_string();
            let tax = ui.global::<ProductTax>();
            if !pid.is_empty() && updated.iter().any(|id| *id == pid) && tax.get_mxik().trim().is_empty() {
                tax.set_mxik(code.trim().into());
            }
            if let Err(err) = load_mxik_rows(&ui, &st.db) {
                status(&format!("Saqlandi, lekin ro'yxatni o'qib bo'lmadi: {err}"), true);
                return;
            }
            if updated.is_empty() {
                status("Standart kod saqlandi. Bu kategoriyada kodsiz taom yo'q", false);
            } else {
                status(&format!("Standart kod saqlandi va {} ta taomga qo'yildi", updated.len()), false);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.global::<CafeMenuForm>().on_open_order(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Ok(mut st) = st_rc.try_borrow_mut() else { return };
            st.touch_activity();
            match load_order_rows(&ui, &st.db) {
                Ok(()) => ui.global::<CafeMenuForm>().set_order_open(true),
                Err(err) => set_toast(&ui, &mut st, &format!("Menyuni o'qib bo'lmadi: {err}"), true),
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.global::<CafeMenuForm>().on_move_item(move |product_id, up| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Ok(mut st) = st_rc.try_borrow_mut() else { return };
            st.touch_activity();
            match st.db.cafe_menu_move(product_id.as_str(), up) {
                Ok(true) => {
                    if let Err(err) = load_order_rows(&ui, &st.db) {
                        set_toast(&ui, &mut st, &format!("Menyuni o'qib bo'lmadi: {err}"), true);
                    }
                    ui.global::<CafeState>().invoke_reload_menu();
                }
                Ok(false) => {}
                Err(err) => set_toast(&ui, &mut st, &format!("Tartibni saqlab bo'lmadi: {err}"), true),
            }
        });
    }
}
