//! UI callbacks: ombor. Moved verbatim out of main.rs (no behaviour change).
#![allow(unused_imports)]
use crate::*;

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {


    // 10. Ombor actions (filter, print TSPL label, edit product, quick intake, new product)
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_select_ombor_filter(move |fidx| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                st.ombor_filter = match fidx {
                    1 => ProductFilter::LowStock,
                    2 => ProductFilter::OutOfStock,
                    _ => ProductFilter::All,
                };
                st.dead_only = fidx == 3;
                st.expiry_only = fidx == 4;
                // 5 = "Buyurtma" (order list); it has its own rows and needs no product filter
                ui.set_ombor_filter(fidx);
                refresh_products_and_kpis(&ui, &st, &ui.get_search_text());
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_print_label(move |prod_id| {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow_mut();
                if let Ok(p) = st.db.get_product_by_id(&prod_id) {
                    let (printer, separate) = crate::callbacks::tags::label_printer(&st.db);
                    let tspl = build_price_tag_tspl(&p.name, &p.barcode, p.sale_price, p.unit_code());
                    let name = p.name.clone();
                    let ui_bg = ui.as_weak();
                    std::thread::spawn(move || {
                        let res = crate::callbacks::tags::send_label_bytes(&printer, &tspl, separate);
                        let ok = res.sent_to_hardware && !res.fallback_used;
                        let msg = format!("Etiketka ({name}): {}", res.message);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = ui_bg.upgrade() {
                                ui.set_toast_is_error(!ok);
                                ui.set_toast_message(msg.into());
                            }
                        });
                    });
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_quick_intake(move |prod_id| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                crate::callbacks::kirim::select_for_kirim(&ui, &mut st, &prod_id);
                ui.set_product_form_open(false);
                ui.set_ombor_tab(1);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_select_kirim_product(move |prod_id| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                select_product_for_kirim(&ui, &mut st, &prod_id);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_delete_product(move |prod_id| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                match st.db.delete_product(&prod_id) {
                    Ok(name) => {
                        for cart in &mut st.carts {
                            cart.retain(|l| l.product.id != prod_id.as_str());
                        }
                        if ui.get_intake_product_id().as_str() == prod_id.as_str() {
                            ui.set_intake_product_id("".into());
                            ui.set_intake_product_name("".into());
                        }
                        refresh_cart_ui(&ui, &st);
                        refresh_products_and_kpis(&ui, &st, &ui.get_search_text());
                        refresh_analytics_and_suppliers(&ui, &st);
                        st.sync_state.trigger_now();
                        set_toast(&ui, &mut st, &format!("Tovar o'chirildi: {name}"), false);
                    }
                    Err(err) => set_toast(&ui, &mut st, &format!("O'chirish xatosi: {err}"), true),
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_edit_product(move |prod_id| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                if let Ok(p) = st.db.get_product_by_id(&prod_id) {
                    ui.set_intake_product_id(p.id.clone().into());
                    ui.set_intake_product_name(p.name.clone().into());
                    ui.set_intake_barcode(p.barcode.clone().into());
                    ui.set_intake_category(p.category.clone().into());
                    ui.set_intake_pack_qty(p.pack_qty as i32);
                    ui.set_intake_initial_stock(
                        if p.is_weighed { crate::weight::kg_edit_text(p.stock_qty) } else { p.stock_qty.to_string() }.into(),
                    );
                    ui.set_intake_cost_price(p.cost_price.to_string().into());
                    ui.set_intake_sale_price(p.sale_price.to_string().into());
                    ui.set_intake_pack_sale_price(
                        p.pack_sale_price.map(|v| v.to_string()).unwrap_or_default().into(),
                    );
                    ui.set_intake_is_marked(p.is_marked);
                    ui.set_intake_sku(p.sku.clone().into());
                    ui.set_intake_is_weighed(p.is_weighed);
                    ui.set_intake_unit(p.unit_code().into());
                    ui.set_intake_min_qty(crate::db::reorder::limit_edit_text(p.min_qty, p.is_weighed).into());
                    ui.set_intake_max_qty(crate::db::reorder::limit_edit_text(p.max_qty, p.is_weighed).into());
                    load_tax_into_ui(&ui, &st.db, Some(&p.id));
                    crate::callbacks::cafe_menu_admin::load_form(&ui, &st.db, Some(&p.id));
                    ui.set_intake_error("".into());
                    ui.set_kirim_return(false);
                    crate::callbacks::kirim::prepare_form(&ui, &st, Some(&p));
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_open_new_product(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                let search_s = ui.get_search_text().to_string();
                let search_trim = search_s.trim();
                let barcode = if looks_like_barcode(search_trim) { search_trim } else { "" };
                begin_new_product(&ui, &st, barcode);
                ui.set_kirim_return(false);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_recalculate_intake(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                recalculate_intake_preview(&ui, &mut st);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_intake_mode_changed(move |mode| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                let pid = ui.get_intake_product_id().to_string();
                if pid.is_empty() {
                    return;
                }
                if mode == 0 {
                    // Switching from Edit (unit cost) -> Kirim (pack cost)
                    select_product_for_kirim(&ui, &mut st, &pid);
                } else if let Ok(p) = st.db.get_product_by_id(&pid) {
                    // Switching from Kirim (pack cost) -> Edit (unit cost)
                    ui.set_intake_is_weighed(p.is_weighed);
                    ui.set_intake_unit(p.unit_code().into());
                    ui.set_intake_cost_price(p.cost_price.to_string().into());
                    ui.set_intake_sale_price(p.sale_price.to_string().into());
                    ui.set_intake_pack_sale_price(
                        p.pack_sale_price.map(|v| v.to_string()).unwrap_or_default().into(),
                    );
                    ui.set_intake_error("".into());
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_generate_barcode(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let ts = chrono::Utc::now().timestamp_millis() % 1_000_000_000;
                let code = format!("200{:09}", ts);
                ui.set_intake_barcode(code.into());
                ui.set_intake_error("".into());
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_save_intake(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                let pid = ui.get_intake_product_id().to_string();
                if pid.is_empty() {
                    ui.set_intake_error("Avval ombor jadvalidan tovar tanlang ('+')".into());
                    return;
                }
                // The database decides the unit: weighed goods are typed in kg and stored in grams.
                let unit_code = st.db.get_product_by_id(&pid).map(|p| p.unit_code()).unwrap_or("dona");
                let weighed = unit_code != "dona";
                let (packs_qty, units_qty) = if weighed {
                    match crate::weight::parse_kg_positive(ui.get_intake_units().as_str()) {
                        Ok(grams) => (0, grams),
                        Err(msg) => {
                            ui.set_intake_error(format!("Miqdor ({unit_code}): {msg}").into());
                            return;
                        }
                    }
                } else {
                    let packs_qty = match validation::parse_strict_qty(
                        &ui.get_intake_packs(),
                        "Blok soni",
                        true,
                    ) {
                        Ok(v) => v,
                        Err(err) => {
                            ui.set_intake_error(err.to_string().into());
                            return;
                        }
                    };
                    let units_qty = match validation::parse_strict_qty(
                        &ui.get_intake_units(),
                        "Dona soni",
                        true,
                    ) {
                        Ok(v) => v,
                        Err(err) => {
                            ui.set_intake_error(err.to_string().into());
                            return;
                        }
                    };
                    (packs_qty, units_qty)
                };
                let entered_price = match validation::parse_strict_uzs(
                    &ui.get_intake_cost_price(),
                    "Kelish narxi",
                    true,
                ) {
                    Ok(v) => v,
                    Err(err) => {
                        ui.set_intake_error(err.to_string().into());
                        return;
                    }
                };
                let paid_uzs = match validation::parse_strict_uzs(
                    &ui.get_intake_paid(),
                    "To'langan summa",
                    true,
                ) {
                    Ok(v) => v,
                    Err(err) => {
                        ui.set_intake_error(err.to_string().into());
                        return;
                    }
                };
                let input = IntakeInput {
                    supplier_id: None,
                    supplier_name: ui.get_intake_supplier_name().to_string(),
                    product_id: pid,
                    packs_qty,
                    units_qty,
                    entered_as_pack_cost: ui.get_intake_price_by_pack() && !weighed,
                    entered_price,
                    paid_uzs,
                    notes: String::new(),
                    created_by: crate::callbacks::kirim::actor_name(&ui, &st),
                };
                match st.db.record_intake(input) {
                    Ok(rec) => {
                        ui.set_intake_modal_open(false);
                        refresh_products_and_kpis(&ui, &st, &ui.get_search_text());
                        refresh_analytics_and_suppliers(&ui, &st);
                        refresh_recent_intakes(&ui, &st);
                        st.sync_state.trigger_now();
                        set_toast(
                            &ui,
                            &mut st,
                            &format!(
                                "Kirim saqlandi: {} (+{}, {} so'm)",
                                rec.product_name,
                                if rec.is_weighed {
                                    crate::weight::format_qty_stock(rec.total_base_qty, crate::weight::unit_of(true, &rec.unit))
                                } else {
                                    format!("{} dona", rec.total_base_qty)
                                },
                                format_uzs(rec.total_cost)
                            ),
                            false,
                        );
                    }
                    Err(err) => ui.set_intake_error(err.to_string().into()),
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_save_product(move || {
            if let Some(ui) = ui_weak.upgrade() {
                save_product_impl(&ui, &st_rc, false);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_save_product_and_kirim(move || {
            if let Some(ui) = ui_weak.upgrade() {
                save_product_impl(&ui, &st_rc, true);
            }
        });
    }

}


/// `true` when the text typed in a search box is a barcode (4 or more digits, nothing else).
pub(crate) fn looks_like_barcode(text: &str) -> bool {
    text.len() >= 4 && text.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod barcode_tests {
    use super::*;

    #[test]
    fn only_four_or_more_digits_count_as_a_barcode() {
        assert!(looks_like_barcode("4780000000011"));
        assert!(looks_like_barcode("1234"));
        assert!(!looks_like_barcode("123"));
        assert!(!looks_like_barcode("coca cola"));
        assert!(!looks_like_barcode("4780 0000"));
        assert!(!looks_like_barcode(""));
    }
}

/// Opens an empty product form. A new product starts with NO category and no pack (Qadoqsiz, 1 dona): the clerk
/// chooses what applies instead of a silent "Ichimliklar" / 6.
pub(crate) fn begin_new_product(ui: &MainWindow, st: &AppState, barcode: &str) {
    ui.set_intake_modal_open(false);
    ui.set_intake_product_id("".into());
    ui.set_intake_product_name("".into());
    ui.set_intake_barcode(barcode.into());
    ui.set_intake_category("".into());
    ui.set_intake_pack_qty(1);
    ui.set_intake_initial_stock("".into());
    ui.set_intake_supplier_name("".into());
    ui.set_intake_paid("".into());
    ui.set_intake_cost_price("".into());
    ui.set_intake_sale_price("".into());
    ui.set_intake_pack_sale_price("".into());
    ui.set_intake_is_marked(false);
    ui.set_intake_sku("".into());
    ui.set_intake_is_weighed(false);
    ui.set_intake_unit("dona".into());
    ui.set_intake_min_qty("".into());
    ui.set_intake_max_qty("".into());
    load_tax_into_ui(ui, &st.db, None);
    crate::callbacks::cafe_menu_admin::load_form(ui, &st.db, None);
    ui.set_intake_error("".into());
    crate::callbacks::kirim::prepare_form(ui, st, None);
}

/// Fills the optional tax fields of the product form; they are only visible when fiscal mode is on.
fn load_tax_into_ui(ui: &MainWindow, db: &Database, product_id: Option<&str>) {
    let g = ui.global::<ProductTax>();
    g.set_enabled(crate::profile::ShopProfile::load(db).fiscal.provider != "off");
    let tax = product_id.and_then(|id| db.get_product_tax(id).ok().flatten()).unwrap_or_default();
    g.set_mxik(tax.mxik.into());
    g.set_package_code(tax.package_code.into());
    g.set_vat(tax.vat_percent.to_string().into());
}

/// Saves the product form (O3). With `then_kirim` the saved product is opened in Kirim (the board's
/// "Saqlash va kirim qilish"); otherwise the form closes back to the product list.
fn save_product_impl(ui: &MainWindow, st_rc: &Rc<RefCell<AppState>>, then_kirim: bool) {
    let mut st = st_rc.borrow_mut();
    st.touch_activity();
        let pid = ui.get_intake_product_id().to_string();
        let form_weighed = ui.get_intake_is_weighed();
        let form_unit: &'static str = if form_weighed { crate::weight::unit_of(true, ui.get_intake_unit().as_str()) } else { "dona" };
        let stock_qty = if form_weighed {
            // Weighed goods: kg with up to 3 decimals, stored as grams (empty = 0).
            let raw = ui.get_intake_initial_stock();
            let parsed = if raw.trim().is_empty() { Ok(0) } else { crate::weight::parse_kg(raw.as_str()) };
            match parsed {
                Ok(v) => v,
                Err(msg) => {
                    ui.set_intake_error(format!("Boshlang'ich qoldiq ({form_unit}): {msg}").into());
                    return;
                }
            }
        } else {
            match validation::parse_strict_qty(
                &ui.get_intake_initial_stock(),
                "Boshlang'ich qoldiq",
                true,
            ) {
                Ok(v) => v,
                Err(err) => {
                    ui.set_intake_error(err.to_string().into());
                    return;
                }
            }
        };
        let raw_barcode = ui.get_intake_barcode().to_string();
        let barcode = if raw_barcode.trim().is_empty() {
            let ts = chrono::Utc::now().timestamp_millis() % 1_000_000_000;
            format!("200{:09}", ts)
        } else {
            raw_barcode.trim().to_string()
        };
        let cost_price = match validation::parse_strict_uzs(
            &ui.get_intake_cost_price(),
            "Kelish narxi",
            true,
        ) {
            Ok(v) => v,
            Err(err) => {
                ui.set_intake_error(err.to_string().into());
                return;
            }
        };
        let sale_price = match validation::parse_strict_uzs(
            &ui.get_intake_sale_price(),
            "Sotish narxi",
            false,
        ) {
            Ok(v) => v,
            Err(err) => {
                ui.set_intake_error(err.to_string().into());
                return;
            }
        };
        let pack_sale = match validation::parse_strict_uzs(
            &ui.get_intake_pack_sale_price(),
            "Blok sotish narxi",
            true,
        ) {
            Ok(v) => v,
            Err(err) => {
                ui.set_intake_error(err.to_string().into());
                return;
            }
        };
        // Preserve existing pack_barcode & min_stock_qty when editing an existing product!
        let existing = if pid.is_empty() {
            None
        } else {
            st.db.get_product_by_id(&pid).ok()
        };
        // The form has no stock field: editing a product keeps the stock the database holds right now (never the
        // number that was on screen when the form was opened).
        let stock_qty = existing.as_ref().map(|p| p.stock_qty).unwrap_or(stock_qty);
        let supplier_name = ui.get_intake_supplier_name().trim().to_string();
        let paid_input_raw = ui.get_intake_paid().trim().to_string();
        let paid_uzs_checked = match validation::parse_strict_uzs(
            &paid_input_raw,
            "To'langan summa",
            true,
        ) {
            Ok(v) => v,
            Err(err) => {
                ui.set_intake_error(err.to_string().into());
                return;
            }
        };
        // Order thresholds (optional; empty = not set), in the product's own unit.
        let min_limit = match crate::db::reorder::parse_limit(&ui.get_intake_min_qty(), "Minimal qoldiq", form_weighed) {
            Ok(v) => v,
            Err(err) => {
                ui.set_intake_error(err.to_string().into());
                return;
            }
        };
        let max_limit = match crate::db::reorder::parse_limit(&ui.get_intake_max_qty(), "Maksimal qoldiq", form_weighed) {
            Ok(v) => v,
            Err(err) => {
                ui.set_intake_error(err.to_string().into());
                return;
            }
        };
        if max_limit > 0 && min_limit > 0 && max_limit < min_limit {
            ui.set_intake_error("Maksimal qoldiq minimaldan kam bo'lishi mumkin emas".into());
            return;
        }
        let is_new_product = pid.is_empty();
        let link_supplier_intake = is_new_product && !supplier_name.is_empty() && stock_qty > 0;
        let initial_value = crate::weight::line_amount(form_weighed, cost_price, stock_qty).unwrap_or(i64::MAX);
        if link_supplier_intake && paid_uzs_checked > initial_value {
            ui.set_intake_error(
                "To'langan summa boshlang'ich kirim umumiy qiymatidan katta bo'lishi mumkin emas!"
                    .into(),
            );
            return;
        }

        // Optional tax identifiers: validated up front so a bad MXIK never half-saves a product.
        let tax = if ui.global::<ProductTax>().get_enabled() {
            let g = ui.global::<ProductTax>();
            match crate::db::product_tax::ProductTax::parse(
                g.get_mxik().as_str(),
                g.get_package_code().as_str(),
                g.get_vat().as_str(),
            ) {
                Ok(t) => Some(t),
                Err(err) => {
                    ui.set_intake_error(err.to_string().into());
                    return;
                }
            }
        } else {
            None
        };
        let input = UpsertProductInput {
            id: if is_new_product { None } else { Some(pid) },
            name: ui.get_intake_product_name().to_string(),
            barcode,
            pack_barcode: if form_weighed { None } else { existing.as_ref().and_then(|p| p.pack_barcode.clone()) },
            category: ui.get_intake_category().to_string(),
            pack_qty: if form_weighed { 1 } else { (ui.get_intake_pack_qty() as i64).max(1) },
            stock_qty: if link_supplier_intake { 0 } else { stock_qty },
            // Min stock is in the product's own unit: dona normally, thousandths for measured goods (5 kg / litr / metr default).
            min_stock_qty: match existing.as_ref() {
                Some(p) if p.unit_code() == form_unit => p.min_stock_qty,
                _ if form_weighed => 5_000,
                _ => 12,
            },
            cost_price,
            sale_price,
            pack_sale_price: if pack_sale > 0 && !form_weighed { Some(pack_sale) } else { None },
            is_marked: ui.get_intake_is_marked(),
        };
        let extras = crate::db::products::ProductExtras {
            // a new product always takes the next free number inside the save itself (never a stale one)
            sku: if is_new_product { None } else { Some(ui.get_intake_sku().to_string()) },
            is_weighed: Some(ui.get_intake_is_weighed()),
        };
        match st.db.upsert_product_unit_actor(input, extras, Some(form_unit), crate::callbacks::kirim::actor_name(ui, &st).as_str()) {
            Ok(p) => {
                let mut tax_save_failed = false;
                if let Some(t) = &tax {
                    if let Err(e) = st.db.set_product_tax(&p.id, t) {
                        tracing::warn!(error = %e, "soliq ma'lumotini saqlab bo'lmadi");
                        tax_save_failed = true;
                    }
                }
                let mut toast_msg = format!("Mahsulot saqlandi: {} (SKU {})", p.name, p.sku);
                if let Err(e) = st.db.set_product_order_limits(&p.id, min_limit, max_limit) {
                    tracing::warn!(error = %e, "buyurtma chegarasini saqlab bo'lmadi");
                    toast_msg = format!("{} saqlandi, LEKIN minimal/maksimal qoldiq saqlanmadi", p.name);
                }
                // Kind of pack and the usual supplier stay on this kassa (not part of the synced product).
                let kind = if form_weighed { "Qadoqsiz".to_string() } else { ui.get_intake_pack_kind().to_string() };
                let _ = st.db.set_product_form_meta(&p.id, &kind, &supplier_name);
                // Kafe / fast-food: menyu sozlamasi va qoldiqsiz taom (do'konda None, hech narsa yozilmaydi).
                let cafe_err = crate::callbacks::cafe_menu_admin::save_form(ui, &st.db, &p.id);
                if link_supplier_intake {
                    let intake_res = st.db.record_intake(IntakeInput {
                        supplier_id: None,
                        supplier_name: supplier_name.clone(),
                        product_id: p.id.clone(),
                        packs_qty: 0,
                        units_qty: stock_qty, // grams for weighed goods
                        entered_as_pack_cost: false,
                        entered_price: cost_price,
                        paid_uzs: paid_uzs_checked,
                        notes: "Yangi mahsulot boshlang'ich kirimi".to_string(),
                        created_by: crate::callbacks::kirim::actor_name(ui, &st),
                    });
                    if let Ok(rec) = intake_res {
                        if rec.debt_uzs > 0 {
                            toast_msg = format!(
                                "{} saqlandi • {} (+{} so'm qarz)",
                                p.name,
                                rec.supplier_name,
                                format_uzs(rec.debt_uzs)
                            );
                        } else {
                            toast_msg = format!(
                                "{} saqlandi • {}",
                                p.name, rec.supplier_name
                            );
                        }
                    }
                } else if !supplier_name.is_empty() {
                    let _ = st.db.ensure_supplier_by_name(&supplier_name);
                }

                ui.set_product_form_open(false);
                // Clear inline add-product inputs cleanly so user can add the next product immediately!
                ui.set_intake_product_id("".into());
                ui.set_intake_product_name("".into());
                ui.set_intake_barcode("".into());
                ui.set_intake_sku("".into());
                ui.set_intake_is_weighed(false);
                ui.set_intake_unit("dona".into());
                ui.set_intake_supplier_name("".into());
                ui.set_intake_paid("".into());
                ui.set_intake_initial_stock("".into());
                ui.set_intake_cost_price("".into());
                ui.set_intake_sale_price("".into());
                ui.set_intake_pack_sale_price("".into());
                ui.set_intake_min_qty("".into());
                ui.set_intake_max_qty("".into());
                ui.set_intake_error("".into());
                // Never carry this product's MXIK/VAT into the next form.
                load_tax_into_ui(&ui, &st.db, None);
                refresh_products_and_kpis(&ui, &st, &ui.get_search_text());
                refresh_analytics_and_suppliers(&ui, &st);
                refresh_recent_intakes(&ui, &st);
                st.sync_state.trigger_now();
                if tax_save_failed {
                    toast_msg = format!(
                        "{} saqlandi, LEKIN soliq ma'lumoti (MXIK/QQS) saqlanmadi — mahsulotni qayta ochib kiriting",
                        p.name
                    );
                }
                if let Some(err) = &cafe_err {
                    toast_msg = format!("{} saqlandi, LEKIN kafe menyusi sozlamasi saqlanmadi: {err}", p.name);
                }
                set_toast(&ui, &mut st, &toast_msg, tax_save_failed || cafe_err.is_some());
                // "Saqlash va kirim qilish", or the form was opened from Kirim for an unknown barcode: back to Kirim
                if then_kirim || ui.get_kirim_return() {
                    ui.set_kirim_return(false);
                    crate::callbacks::kirim::select_for_kirim(ui, &mut st, &p.id);
                    ui.set_ombor_tab(1);
                }
            }
            Err(err) => ui.set_intake_error(err.to_string().into()),
        }
}
