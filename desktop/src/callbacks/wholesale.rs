//! Ulgurji narx (modul `wholesale`) — UI callbacklari: kassadagi "Narx turi" (ro'yxat yoki ro'yxat biriktirilgan mijoz)
//! va savatni qayta narxlash, Ombordagi "Narx ro'yxatlari" oynasi (ro'yxatlar, tovar narxlari va miqdor narxlari,
//! mijozlar). DB va narx qoidalari: `crate::wholesale`.
//!
//! Modul o'chiq (oziq-ovqat do'koni): [`reprice_active`] bazaga so'rovsiz, [`checkout_list_id`] "" — sotuv o'zgarmaydi.
use crate::wholesale::{self as ws, PriceBook, PriceTier, RETAIL_LIST, RETAIL_NAME};
use crate::*;
use std::cell::Cell;
use std::collections::HashMap;

/// Chekning narx turi: ro'yxat ("" = Chakana) va (ixtiyoriy) mijoz.
#[derive(Clone, Debug, Default, PartialEq)]
struct Choice {
    list_id: String,
    list_name: String,
    customer_id: String,
    customer_name: String,
}

thread_local! {
    /// Modul yoqiqmi ([`apply_state`] yozadi): savat har yangilanganda bazaga so'rov yubormaslik uchun.
    static ON: Cell<bool> = const { Cell::new(false) };
    /// Chek sloti -> tanlangan narx turi. Chek yopilganda keyingilari suriladi.
    static SLOTS: RefCell<HashMap<usize, Choice>> = RefCell::new(HashMap::new());
    /// Ombor oynasida tanlangan ro'yxat ("" = Chakana: faqat miqdor narxlari).
    static ADMIN_LIST: RefCell<(String, String)> = RefCell::new((String::new(), RETAIL_NAME.to_string()));
    /// Tahrirlanayotgan tovar: (id, o'lchanadimi).
    static EDIT: RefCell<Option<(String, bool)>> = const { RefCell::new(None) };
}

fn on() -> bool {
    ON.with(Cell::get)
}

// ------------------------------------------------------------------ sof yordamchilar

/// "60 000" / "60000" -> Some(60000); "" -> None (chakana narx). Harf / manfiy -> xato.
pub(crate) fn parse_price(raw: &str) -> Result<Option<i64>, String> {
    let clean: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    if clean.is_empty() {
        return Ok(None);
    }
    if !clean.chars().all(|c| c.is_ascii_digit()) {
        return Err("Narx faqat raqamlardan iborat bo'lsin".into());
    }
    clean
        .parse::<i64>()
        .ok()
        .filter(|v| *v <= ws::MAX_PRICE)
        .map(Some)
        .ok_or_else(|| "Narx juda katta".to_string())
}

/// Miqdor -> asosiy birlik: dona butun son; o'lchanadigan (kg / litr / metr) "2,5" -> 2500 (mingdan bir).
pub(crate) fn parse_qty(raw: &str, weighed: bool) -> Result<i64, String> {
    let clean: String = raw.chars().filter(|c| !c.is_whitespace()).collect::<String>().replace(',', ".");
    let bad = || "Miqdor noto'g'ri".to_string();
    let value = if weighed {
        let (int, frac) = clean.split_once('.').unwrap_or((clean.as_str(), ""));
        if int.is_empty() && frac.is_empty() || frac.len() > 3 || !int.chars().chain(frac.chars()).all(|c| c.is_ascii_digit()) {
            return Err(bad());
        }
        let whole: i64 = if int.is_empty() { 0 } else { int.parse().map_err(|_| bad())? };
        let frac_val: i64 = if frac.is_empty() { 0 } else { format!("{frac:0<3}").parse().map_err(|_| bad())? };
        whole.checked_mul(1000).and_then(|w| w.checked_add(frac_val)).ok_or_else(bad)?
    } else {
        if clean.is_empty() || !clean.chars().all(|c| c.is_ascii_digit()) {
            return Err(bad());
        }
        clean.parse::<i64>().map_err(|_| bad())?
    };
    if value <= 0 {
        return Err("Miqdor 0 dan katta bo'lsin".into());
    }
    Ok(value)
}

/// Asosiy birlik -> ko'rsatiladigan miqdor ("2.5" metr, "24" dona).
pub(crate) fn fmt_qty(base: i64, weighed: bool) -> String {
    if !weighed {
        return base.to_string();
    }
    let whole = base / 1000;
    let frac = (base % 1000).abs();
    if frac == 0 {
        whole.to_string()
    } else {
        format!("{whole}.{}", format!("{frac:03}").trim_end_matches('0'))
    }
}

/// Miqdor narxlari matni: "50+ dona: 52 000 · 100+ dona: 50 000".
pub(crate) fn tiers_text(tiers: &[PriceTier], weighed: bool, unit: &str) -> String {
    tiers
        .iter()
        .map(|t| format!("{}+ {unit}: {}", fmt_qty(t.min_qty, weighed), format_uzs(t.price)))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Tahrir oynasining 3 pog'onasi (miqdor, narx) -> pog'onalar. Ikkalasi bo'sh qator tashlanadi.
pub(crate) fn parse_tiers(pairs: &[(String, String)], weighed: bool) -> Result<Vec<PriceTier>, String> {
    let mut out = Vec::new();
    for (qty, price) in pairs {
        let (q, p) = (qty.trim(), price.trim());
        if q.is_empty() && p.is_empty() {
            continue;
        }
        if q.is_empty() || p.is_empty() {
            return Err("Miqdor narxi uchun miqdor va narxni birga kiriting".into());
        }
        let min_qty = parse_qty(q, weighed)?;
        let price = parse_price(p)?.ok_or_else(|| "Narxni kiriting".to_string())?;
        out.push(PriceTier { min_qty, price });
    }
    Ok(out)
}

/// Chip / ko'rsatkich matni: (chip, banner, faol).
fn choice_texts(c: Option<&Choice>) -> (String, String, bool) {
    let Some(c) = c else { return (RETAIL_NAME.to_string(), String::new(), false) };
    let list = if c.list_id.is_empty() { RETAIL_NAME.to_string() } else { c.list_name.clone() };
    let chip = if c.customer_name.is_empty() { list.clone() } else { format!("{list} · {}", c.customer_name) };
    let active = !c.list_id.is_empty();
    let banner = if active { format!("Narx turi: {chip} — narxlar shu ro'yxat bo'yicha") } else { String::new() };
    (chip, banner, active)
}

// ------------------------------------------------------------------ ilgaklar (boshqa modullar chaqiradi)

/// `biz_modules::apply_to_ui` dan: modul holati.
pub(crate) fn apply_state(ui: &MainWindow, db: &Database) {
    let enabled = crate::modules::effective_now(db).contains("wholesale");
    ON.with(|c| c.set(enabled));
    let g = ui.global::<Wholesale>();
    g.set_enabled(enabled);
    if !enabled {
        g.set_picker_open(false);
        g.set_admin_open(false);
        g.set_editor_open(false);
        g.set_chip_active(false);
        g.set_chip_text(RETAIL_NAME.into());
        g.set_banner_text("".into());
    }
}

/// `CheckoutInput.price_list_id`: faol chekning ro'yxati ("" = Chakana / modul o'chiq).
pub(crate) fn checkout_list_id(st: &AppState) -> String {
    if !on() {
        return String::new();
    }
    SLOTS.with(|s| s.borrow().get(&st.active_slot).map(|c| c.list_id.clone()).unwrap_or_default())
}

/// Almashtirish (clothing `exchange`): the new goods are priced at the list of the receipt they replace (the same
/// rule as `Database::complete_exchange`), so the active receipt shows that list while the exchange runs. "" or a
/// deleted list / module off = Chakana.
pub(crate) fn use_exchange_list(st: &AppState, original_sale_id: &str) {
    if !on() {
        return;
    }
    let list_id = st.db.with_conn(|c| Ok(ws::exchange_list_id(c, original_sale_id))).unwrap_or_default();
    let list_name = if list_id.is_empty() {
        String::new()
    } else {
        st.db.price_lists().ok().and_then(|ls| ls.into_iter().find(|l| l.id == list_id)).map(|l| l.name).unwrap_or_default()
    };
    let slot = st.active_slot;
    SLOTS.with(|s| {
        let mut s = s.borrow_mut();
        if list_id.is_empty() {
            s.remove(&slot);
        } else {
            s.insert(slot, Choice { list_id, list_name, ..Default::default() });
        }
    });
}

/// `refresh_cart_ui` boshida: faol chek qatorlarining narxi ro'yxat / miqdor narxi bo'yicha (checkout bilan bir xil
/// qoida). Modul o'chiq: hamma qator chakana (bazaga so'rovsiz).
pub(crate) fn reprice_active(ui: &MainWindow, st: &AppState) {
    let cart = st.active_cart();
    if !on() {
        for l in cart {
            if l.list_price.get().is_some() {
                l.list_price.set(None);
            }
        }
        return;
    }
    let slot = st.active_slot;
    let mut choice = SLOTS.with(|s| s.borrow().get(&slot).cloned());
    // Boshqa kassada o'chirilgan ro'yxat: chek Chakanaga qaytadi (mijoz qoladi).
    if let Some(c) = choice.as_mut().filter(|c| !c.list_id.is_empty()) {
        match st.db.price_lists() {
            Ok(lists) => match lists.iter().find(|l| l.id == c.list_id) {
                Some(l) => c.list_name = l.name.clone(),
                None => {
                    c.list_id.clear();
                    c.list_name.clear();
                }
            },
            Err(err) => tracing::warn!(error = %err, "ulgurji: ro'yxatlarni o'qib bo'lmadi"),
        }
        let updated = c.clone();
        SLOTS.with(|s| s.borrow_mut().insert(slot, updated));
    }
    let list_id = choice.as_ref().map(|c| c.list_id.clone()).unwrap_or_default();
    let mut ids: Vec<String> = Vec::new();
    let mut totals: HashMap<String, i64> = HashMap::new();
    for l in cart {
        if !ids.contains(&l.product.id) {
            ids.push(l.product.id.clone());
        }
        let e = totals.entry(l.product.id.clone()).or_insert(0);
        *e = e.saturating_add(l.base_qty());
    }
    let book = if ids.is_empty() {
        PriceBook::default()
    } else {
        st.db
            .with_conn(|c| Ok(PriceBook::load_conn(c, &list_id, &ids)?))
            .unwrap_or_else(|err| {
                tracing::warn!(error = %err, "ulgurji: narxlarni o'qib bo'lmadi");
                PriceBook::default()
            })
    };
    for l in cart {
        let price = if l.combo.is_some() {
            None
        } else {
            book.rule(&l.product.id).map(|rule| {
                let weighed = l.product.is_weighed;
                let pq = if weighed { 1 } else { l.product.pack_qty.max(1) };
                let as_pack = l.sold_as_pack && !weighed && l.product.pack_qty > 1;
                let qty = totals.get(&l.product.id).copied().unwrap_or_else(|| l.base_qty());
                ws::line_unit_price(l.product.sale_price, l.product.pack_sale_price, pq, as_pack, Some(rule), qty)
            })
        };
        l.list_price.set(price);
    }
    let (chip, banner, active) = choice_texts(choice.as_ref());
    let g = ui.global::<Wholesale>();
    g.set_chip_text(chip.into());
    g.set_banner_text(banner.into());
    g.set_chip_active(active);
}

/// `callbacks/cafe.rs::forget_slot_notes` dan: chek yopildi (sotuv, bekor qilish). `carts_before > 1` -> keyingi slotlar
/// chapga suriladi.
pub(crate) fn on_slot_closed(slot: usize, carts_before: usize) {
    SLOTS.with(|s| {
        let mut map = s.borrow_mut();
        map.remove(&slot);
        if carts_before > 1 {
            let shifted: HashMap<usize, Choice> = map.drain().map(|(k, v)| (if k > slot { k - 1 } else { k }, v)).collect();
            *map = shifted;
        }
    });
}

/// Kirish / smena: hamma cheklar yangidan.
pub(crate) fn forget_all() {
    SLOTS.with(|s| s.borrow_mut().clear());
}

// ------------------------------------------------------------------ kassa: narx turi oynasi

fn list_rows(db: &Database, selected: &str, with_counts: bool) -> Vec<WsListRow> {
    let counts = if with_counts { db.price_list_counts().unwrap_or_default() } else { HashMap::new() };
    let count_text = |id: &str| -> String {
        match counts.get(id).copied().unwrap_or(0) {
            0 => String::new(),
            n => format!("{n} ta tovar"),
        }
    };
    let mut rows = vec![WsListRow {
        id: "".into(),
        name: RETAIL_NAME.into(),
        detail: if with_counts { count_text(RETAIL_LIST) } else { "Asosiy narx".to_string() }.into(),
        selected: selected.is_empty(),
    }];
    for l in db.price_lists().unwrap_or_default() {
        rows.push(WsListRow {
            detail: if with_counts { count_text(&l.id) } else { String::new() }.into(),
            selected: l.id == selected,
            id: l.id.into(),
            name: l.name.into(),
        });
    }
    rows
}

fn customer_rows(db: &Database, query: &str, limit: i64) -> Vec<WsCustomerRow> {
    let names: HashMap<String, String> = db.price_lists().unwrap_or_default().into_iter().map(|l| (l.id, l.name)).collect();
    db.price_list_customers(query, limit)
        .unwrap_or_default()
        .into_iter()
        .map(|c| {
            let list_name = names.get(&c.price_list_id).cloned();
            WsCustomerRow {
                id: c.id.into(),
                name: c.name.into(),
                phone: c.phone.into(),
                list_id: if list_name.is_some() { c.price_list_id.into() } else { "".into() },
                list_name: list_name.unwrap_or_else(|| RETAIL_NAME.to_string()).into(),
            }
        })
        .collect()
}

fn render_picker(ui: &MainWindow, st: &AppState) {
    let g = ui.global::<Wholesale>();
    let selected = SLOTS.with(|s| s.borrow().get(&st.active_slot).map(|c| c.list_id.clone()).unwrap_or_default());
    g.set_lists(ModelRc::new(VecModel::from(list_rows(&st.db, &selected, false))));
    let q = g.get_customer_query().to_string();
    g.set_customers(ModelRc::new(VecModel::from(customer_rows(&st.db, &q, 40))));
}

// ------------------------------------------------------------------ Ombor: narx ro'yxatlari oynasi

fn admin_list() -> (String, String) {
    ADMIN_LIST.with(|a| a.borrow().clone())
}

fn set_admin_status(ui: &MainWindow, msg: &str, error: bool) {
    let g = ui.global::<Wholesale>();
    g.set_admin_status(msg.into());
    g.set_admin_error(error);
}

fn render_admin_lists(ui: &MainWindow, db: &Database) {
    let g = ui.global::<Wholesale>();
    let (id, name) = admin_list();
    // Tanlangan ro'yxat boshqa kassada o'chirilgan bo'lishi mumkin: Chakanaga qaytadi.
    let lists = db.price_lists().unwrap_or_default();
    let (id, name) = match lists.iter().find(|l| l.id == id) {
        Some(l) => (l.id.clone(), l.name.clone()),
        None if id.is_empty() => (id, name),
        None => (String::new(), RETAIL_NAME.to_string()),
    };
    ADMIN_LIST.with(|a| *a.borrow_mut() = (id.clone(), name.clone()));
    g.set_selected_list_id(id.clone().into());
    g.set_selected_list_name(name.into());
    g.set_admin_lists(ModelRc::new(VecModel::from(list_rows(db, &id, true))));
}

fn render_prices(ui: &MainWindow, db: &Database) {
    let g = ui.global::<Wholesale>();
    let (list_id, _) = admin_list();
    let key = if list_id.is_empty() { RETAIL_LIST.to_string() } else { list_id.clone() };
    let query = g.get_product_query().to_string();
    let products = db.search_products(&query, ProductFilter::All, None, 60).unwrap_or_default();
    let rows: Vec<WsPriceRow> = products
        .into_iter()
        .filter(|p| p.is_active)
        .map(|p| {
            let own = db.product_price(&p.id, &key).ok().flatten();
            let unit = p.unit_code();
            let per = if p.is_weighed { format!("/{unit}") } else { String::new() };
            let price_text = if list_id.is_empty() {
                String::new()
            } else {
                match own.as_ref().and_then(|o| o.price) {
                    Some(v) => format!("{} so'm{per}", format_uzs(v)),
                    None => "—".to_string(),
                }
            };
            let detail = if p.pack_qty > 1 && !p.is_weighed {
                format!("{} · {unit} · blok {} ta", p.barcode, p.pack_qty)
            } else {
                format!("{} · {unit}", p.barcode)
            };
            WsPriceRow {
                product_id: p.id.clone().into(),
                name: p.name.clone().into(),
                detail: detail.into(),
                retail_text: format!("{} so'm{per}", format_uzs(p.sale_price)).into(),
                price_text: price_text.into(),
                tiers_text: own.as_ref().map(|o| tiers_text(&o.tiers, p.is_weighed, unit)).unwrap_or_default().into(),
                has_own: own.is_some(),
            }
        })
        .collect();
    g.set_price_rows(ModelRc::new(VecModel::from(rows)));
}

fn render_admin_customers(ui: &MainWindow, db: &Database) {
    let g = ui.global::<Wholesale>();
    let q = g.get_admin_customer_query().to_string();
    g.set_admin_customers(ModelRc::new(VecModel::from(customer_rows(db, &q, 100))));
}

fn render_admin(ui: &MainWindow, db: &Database) {
    render_admin_lists(ui, db);
    render_prices(ui, db);
    render_admin_customers(ui, db);
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    macro_rules! on {
        ($setter:ident, |$ui:ident, $st:ident $(, $arg:ident)*| $body:block) => {{
            let ui_weak = ui.as_weak();
            let st_rc = Rc::clone(state);
            ui.global::<Wholesale>().$setter(move |$($arg),*| {
                let Some($ui) = ui_weak.upgrade() else { return };
                let Ok(mut $st) = st_rc.try_borrow_mut() else { return };
                $st.touch_activity();
                $body
            });
        }};
    }

    // ---- kassa
    on!(on_open_picker, |ui, st| {
        if !on() {
            return;
        }
        let g = ui.global::<Wholesale>();
        g.set_customer_query("".into());
        render_picker(&ui, &st);
        g.set_picker_open(true);
    });

    on!(on_close_picker, |ui, st| {
        let _ = &mut st;
        ui.global::<Wholesale>().set_picker_open(false);
        ui.set_keyboard_open(false);
    });

    on!(on_search_customers, |ui, st, query| {
        let g = ui.global::<Wholesale>();
        g.set_customers(ModelRc::new(VecModel::from(customer_rows(&st.db, query.as_str(), 40))));
    });

    on!(on_pick_list, |ui, st, id| {
        let slot = st.active_slot;
        let id = id.to_string();
        let name = if id.is_empty() {
            String::new()
        } else {
            match st.db.price_lists().ok().and_then(|l| l.into_iter().find(|x| x.id == id)) {
                Some(l) => l.name,
                None => {
                    set_toast(&ui, &mut st, "Narx ro'yxati topilmadi", true);
                    return;
                }
            }
        };
        SLOTS.with(|s| {
            let mut map = s.borrow_mut();
            let mut c = map.get(&slot).cloned().unwrap_or_default();
            c.list_id = id;
            c.list_name = name;
            if c == Choice::default() {
                map.remove(&slot);
            } else {
                map.insert(slot, c);
            }
        });
        ui.global::<Wholesale>().set_picker_open(false);
        ui.set_keyboard_open(false);
        refresh_cart_ui(&ui, &st);
    });

    on!(on_pick_customer, |ui, st, id| {
        let found = st.db.price_list_customers("", 10_000).ok().and_then(|all| all.into_iter().find(|c| c.id == id.as_str()));
        let Some(c) = found else {
            set_toast(&ui, &mut st, "Mijoz topilmadi", true);
            return;
        };
        let list = st.db.price_lists().ok().and_then(|l| l.into_iter().find(|x| x.id == c.price_list_id));
        let slot = st.active_slot;
        SLOTS.with(|s| {
            s.borrow_mut().insert(
                slot,
                Choice {
                    list_id: list.as_ref().map(|l| l.id.clone()).unwrap_or_default(),
                    list_name: list.as_ref().map(|l| l.name.clone()).unwrap_or_default(),
                    customer_id: c.id.clone(),
                    customer_name: c.name.clone(),
                },
            );
        });
        // Chekdagi mijoz (nasiya, chek) ham shu.
        ui.set_customer_name(c.name.clone().into());
        ui.set_customer_phone(c.phone.clone().into());
        ui.global::<Wholesale>().set_picker_open(false);
        ui.set_keyboard_open(false);
        refresh_cart_ui(&ui, &st);
    });

    // ---- Ombor
    on!(on_open_admin, |ui, st| {
        if !on() {
            return;
        }
        let g = ui.global::<Wholesale>();
        g.set_admin_tab(0);
        g.set_list_name("".into());
        g.set_product_query("".into());
        g.set_admin_customer_query("".into());
        g.set_editor_open(false);
        set_admin_status(&ui, "", false);
        render_admin(&ui, &st.db);
        g.set_admin_open(true);
    });

    on!(on_close_admin, |ui, st| {
        let g = ui.global::<Wholesale>();
        g.set_admin_open(false);
        g.set_editor_open(false);
        ui.set_keyboard_open(false);
        // Kassa savati yangi narxlarni ko'rsin.
        refresh_cart_ui(&ui, &st);
    });

    on!(on_select_list, |ui, st, id| {
        let name = if id.is_empty() {
            RETAIL_NAME.to_string()
        } else {
            st.db.price_lists().ok().and_then(|l| l.into_iter().find(|x| x.id == id.as_str())).map(|l| l.name).unwrap_or_default()
        };
        ADMIN_LIST.with(|a| *a.borrow_mut() = (id.to_string(), name.clone()));
        let g = ui.global::<Wholesale>();
        g.set_list_name(if id.is_empty() { String::new() } else { name }.into());
        set_admin_status(&ui, "", false);
        render_admin(&ui, &st.db);
    });

    on!(on_add_list, |ui, st| {
        let g = ui.global::<Wholesale>();
        match st.db.save_price_list(None, g.get_list_name().as_str()) {
            Ok(l) => {
                ADMIN_LIST.with(|a| *a.borrow_mut() = (l.id.clone(), l.name.clone()));
                g.set_list_name("".into());
                ui.set_keyboard_open(false);
                set_admin_status(&ui, &format!("«{}» qo'shildi", l.name), false);
                render_admin(&ui, &st.db);
            }
            Err(err) => set_admin_status(&ui, &err.to_string(), true),
        }
    });

    on!(on_rename_list, |ui, st| {
        let g = ui.global::<Wholesale>();
        let (id, _) = admin_list();
        if id.is_empty() {
            set_admin_status(&ui, "Chakana nomi o'zgarmaydi", true);
            return;
        }
        match st.db.save_price_list(Some(&id), g.get_list_name().as_str()) {
            Ok(l) => {
                ADMIN_LIST.with(|a| *a.borrow_mut() = (l.id.clone(), l.name.clone()));
                ui.set_keyboard_open(false);
                set_admin_status(&ui, "Nomi saqlandi", false);
                render_admin(&ui, &st.db);
            }
            Err(err) => set_admin_status(&ui, &err.to_string(), true),
        }
    });

    on!(on_delete_list, |ui, st, id| {
        match st.db.delete_price_list(id.as_str()) {
            Ok(()) => {
                ADMIN_LIST.with(|a| *a.borrow_mut() = (String::new(), RETAIL_NAME.to_string()));
                ui.global::<Wholesale>().set_list_name("".into());
                set_admin_status(&ui, "Ro'yxat o'chirildi: uning mijozlari chakana narxda oladi", false);
                render_admin(&ui, &st.db);
            }
            Err(err) => set_admin_status(&ui, &err.to_string(), true),
        }
    });

    on!(on_search_products, |ui, st, _query| {
        render_prices(&ui, &st.db);
    });

    on!(on_edit_price, |ui, st, product_id| {
        let Ok(p) = st.db.get_product_by_id(product_id.as_str()) else {
            set_admin_status(&ui, "Tovar topilmadi", true);
            return;
        };
        let (list_id, list_name) = admin_list();
        let key = if list_id.is_empty() { RETAIL_LIST.to_string() } else { list_id.clone() };
        let own = st.db.product_price(&p.id, &key).ok().flatten();
        let g = ui.global::<Wholesale>();
        let unit = p.unit_code();
        g.set_editor_title(format!("{} — {list_name}", p.name).into());
        let pack = if p.pack_qty > 1 && !p.is_weighed {
            format!(" · blok {} ta: {} so'm", p.pack_qty, format_uzs(p.effective_pack_sale_price()))
        } else {
            String::new()
        };
        g.set_editor_hint(format!("Chakana: {} so'm / 1 {unit}{pack}", format_uzs(p.sale_price)).into());
        g.set_editor_retail(list_id.is_empty());
        g.set_editor_unit(unit.into());
        g.set_editor_price(own.as_ref().and_then(|o| o.price).map(|v| v.to_string()).unwrap_or_default().into());
        let tiers = own.map(|o| o.tiers).unwrap_or_default();
        let cell = |i: usize| -> (SharedString, SharedString) {
            match tiers.get(i) {
                Some(t) => (fmt_qty(t.min_qty, p.is_weighed).into(), t.price.to_string().into()),
                None => ("".into(), "".into()),
            }
        };
        let (q1, p1) = cell(0);
        let (q2, p2) = cell(1);
        let (q3, p3) = cell(2);
        g.set_tier1_qty(q1);
        g.set_tier1_price(p1);
        g.set_tier2_qty(q2);
        g.set_tier2_price(p2);
        g.set_tier3_qty(q3);
        g.set_tier3_price(p3);
        g.set_editor_error("".into());
        EDIT.with(|e| *e.borrow_mut() = Some((p.id.clone(), p.is_weighed)));
        g.set_editor_open(true);
    });

    on!(on_save_price, |ui, st| {
        let g = ui.global::<Wholesale>();
        let Some((pid, weighed)) = EDIT.with(|e| e.borrow().clone()) else { return };
        let (list_id, _) = admin_list();
        let key = if list_id.is_empty() { RETAIL_LIST.to_string() } else { list_id };
        let price = if key == RETAIL_LIST {
            Ok(None)
        } else {
            parse_price(g.get_editor_price().as_str())
        };
        let pairs = [
            (g.get_tier1_qty().to_string(), g.get_tier1_price().to_string()),
            (g.get_tier2_qty().to_string(), g.get_tier2_price().to_string()),
            (g.get_tier3_qty().to_string(), g.get_tier3_price().to_string()),
        ];
        let parsed = price.and_then(|price| parse_tiers(&pairs, weighed).map(|tiers| (price, tiers)));
        let (price, tiers) = match parsed {
            Ok(v) => v,
            Err(msg) => {
                g.set_editor_error(msg.into());
                return;
            }
        };
        match st.db.set_product_price(&pid, &key, price, &tiers) {
            Ok(_) => {
                g.set_editor_open(false);
                ui.set_keyboard_open(false);
                set_admin_status(&ui, "Narx saqlandi", false);
                render_admin_lists(&ui, &st.db);
                render_prices(&ui, &st.db);
                refresh_cart_ui(&ui, &st);
            }
            Err(err) => g.set_editor_error(err.to_string().into()),
        }
    });

    on!(on_clear_price, |ui, st| {
        let g = ui.global::<Wholesale>();
        let Some((pid, _)) = EDIT.with(|e| e.borrow().clone()) else { return };
        let (list_id, _) = admin_list();
        let key = if list_id.is_empty() { RETAIL_LIST.to_string() } else { list_id };
        match st.db.set_product_price(&pid, &key, None, &[]) {
            Ok(_) => {
                g.set_editor_open(false);
                ui.set_keyboard_open(false);
                set_admin_status(&ui, "Narx olib tashlandi: chakana narxda sotiladi", false);
                render_admin_lists(&ui, &st.db);
                render_prices(&ui, &st.db);
                refresh_cart_ui(&ui, &st);
            }
            Err(err) => g.set_editor_error(err.to_string().into()),
        }
    });

    on!(on_close_editor, |ui, st| {
        let _ = &mut st;
        ui.global::<Wholesale>().set_editor_open(false);
        ui.set_keyboard_open(false);
    });

    on!(on_search_admin_customers, |ui, st, _query| {
        render_admin_customers(&ui, &st.db);
    });

    on!(on_assign_customer, |ui, st, customer_id| {
        let (list_id, list_name) = admin_list();
        match st.db.assign_customer_price_list(customer_id.as_str(), &list_id) {
            Ok(()) => set_admin_status(&ui, &format!("Mijozga «{list_name}» berildi"), false),
            Err(err) => set_admin_status(&ui, &err.to_string(), true),
        }
        render_admin_customers(&ui, &st.db);
    });

    on!(on_unassign_customer, |ui, st, customer_id| {
        match st.db.assign_customer_price_list(customer_id.as_str(), "") {
            Ok(()) => set_admin_status(&ui, "Mijoz chakana narxda oladi", false),
            Err(err) => set_admin_status(&ui, &err.to_string(), true),
        }
        render_admin_customers(&ui, &st.db);
    });

    on!(on_add_customer, |ui, st| {
        let g = ui.global::<Wholesale>();
        let actor = st.actor_name();
        match st.db.create_customer(g.get_new_customer_name().as_str(), g.get_new_customer_phone().as_str(), 0, "", &actor) {
            Ok(c) => {
                let (list_id, list_name) = admin_list();
                let msg = if list_id.is_empty() {
                    format!("«{}» qo'shildi", c.full_name)
                } else {
                    match st.db.assign_customer_price_list(&c.id, &list_id) {
                        Ok(()) => format!("«{}» qo'shildi va «{list_name}» berildi", c.full_name),
                        Err(err) => err.to_string(),
                    }
                };
                g.set_new_customer_name("".into());
                g.set_new_customer_phone("".into());
                ui.set_keyboard_open(false);
                set_admin_status(&ui, &msg, false);
                render_admin_customers(&ui, &st.db);
            }
            Err(err) => set_admin_status(&ui, &err.to_string(), true),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prices_and_quantities_parse_for_both_units() {
        assert_eq!(parse_price(" 60 000 "), Ok(Some(60_000)));
        assert_eq!(parse_price(""), Ok(None));
        assert!(parse_price("12a").is_err());
        assert!(parse_price("-5").is_err());
        assert_eq!(parse_qty("24", false), Ok(24));
        assert!(parse_qty("2.5", false).is_err(), "pieces are whole");
        assert_eq!(parse_qty("2,5", true), Ok(2_500));
        assert_eq!(parse_qty("100", true), Ok(100_000));
        assert_eq!(parse_qty("0.125", true), Ok(125));
        assert!(parse_qty("0.1234", true).is_err());
        assert!(parse_qty("0", false).is_err());
        assert!(parse_qty("", true).is_err());
        assert_eq!(fmt_qty(2_500, true), "2.5");
        assert_eq!(fmt_qty(100_000, true), "100");
        assert_eq!(fmt_qty(24, false), "24");
    }

    #[test]
    fn tier_rows_need_both_fields() {
        let row = |q: &str, p: &str| (q.to_string(), p.to_string());
        let t = parse_tiers(&[row("10", "8500"), row("", ""), row("100", "8 000")], false).unwrap();
        assert_eq!(t, vec![PriceTier { min_qty: 10, price: 8_500 }, PriceTier { min_qty: 100, price: 8_000 }]);
        assert!(parse_tiers(&[row("10", "")], false).is_err());
        let m = parse_tiers(&[row("50", "3500")], true).unwrap();
        assert_eq!(m[0].min_qty, 50_000);
        assert_eq!(tiers_text(&m, true, "metr"), format!("50+ metr: {}", format_uzs(3_500)));
    }

    #[test]
    fn chip_shows_the_list_and_customer() {
        assert_eq!(choice_texts(None), ("Chakana".to_string(), String::new(), false));
        let c = Choice { list_id: "l".into(), list_name: "Usta".into(), customer_id: "c".into(), customer_name: "Karim".into() };
        let (chip, banner, active) = choice_texts(Some(&c));
        assert_eq!(chip, "Usta · Karim");
        assert!(active && banner.contains("Usta · Karim"));
        let retail_customer = Choice { customer_name: "Ali".into(), customer_id: "a".into(), ..Choice::default() };
        let (chip, banner, active) = choice_texts(Some(&retail_customer));
        assert_eq!(chip, "Chakana · Ali");
        assert!(!active && banner.is_empty());
    }

    #[test]
    fn closing_a_slot_shifts_the_choices() {
        forget_all();
        let c = |n: &str| Choice { list_id: n.into(), list_name: n.into(), ..Choice::default() };
        SLOTS.with(|s| {
            let mut m = s.borrow_mut();
            m.insert(0, c("A"));
            m.insert(1, c("B"));
            m.insert(2, c("C"));
        });
        on_slot_closed(1, 3);
        let get = |i: usize| SLOTS.with(|s| s.borrow().get(&i).map(|x| x.list_id.clone()));
        assert_eq!(get(0), Some("A".into()));
        assert_eq!(get(1), Some("C".into()));
        assert_eq!(get(2), None);
        forget_all();
        assert_eq!(get(0), None);
    }
}
