//! "Oshxona bo'limlari" oynasi (modul `kitchen_stations`): bo'limlar (nom, Windows printeri, tili, nusxasi) va
//! kategoriya -> bo'lim bog'lanishi. Sozlama SHU kompyuterniki (`cafe::stations::KEY_KITCHEN_STATIONS`, sinxron
//! qilinmaydi). Oyna "Biznes turi va modullar" ichidan ochiladi; o'z SAQLASH tugmasi bor.
use crate::cafe::stations::{self, KitchenStation, KitchenStations, MAX_STATIONS};
use crate::*;

thread_local! {
    /// Ochiq oynadagi (saqlanmagan) bo'limlar.
    static DRAFT: RefCell<KitchenStations> = RefCell::new(KitchenStations::default());
    /// Oynadagi kategoriyalar ro'yxati (ochilganda o'qiladi).
    static CATEGORIES: RefCell<Vec<String>> = RefCell::new(Vec::new());
}

const NAME_MAX_CHARS: usize = 24;

fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// `render_draft` (cafe.rs) dan: sozlash oynasidagi modul holati (tugma va ogohlantirish uchun).
pub(crate) fn set_module_on(ui: &MainWindow, on: bool) {
    ui.global::<CafeStationsState>().set_module_on(on);
}

fn selected(ui: &MainWindow) -> usize {
    usize::try_from(ui.global::<CafeStationsState>().get_selected()).unwrap_or(0)
}

/// Ekrandagi nom maydonini tanlangan bo'limga yozadi (har amal boshida).
fn commit_name(ui: &MainWindow) {
    let name: String = ui.global::<CafeStationsState>().get_name_text().chars().take(NAME_MAX_CHARS).collect();
    let sel = selected(ui);
    DRAFT.with(|d| {
        if let Some(s) = d.borrow_mut().stations.get_mut(sel) {
            s.name = name;
        }
    });
}

fn with_selected(ui: &MainWindow, f: impl FnOnce(&mut KitchenStation)) {
    commit_name(ui);
    let sel = selected(ui);
    DRAFT.with(|d| {
        if let Some(s) = d.borrow_mut().stations.get_mut(sel) {
            f(s);
        }
    });
    render(ui);
}

fn set_status(ui: &MainWindow, msg: &str, is_error: bool) {
    let g = ui.global::<CafeStationsState>();
    g.set_status_error(is_error);
    g.set_status(msg.into());
}

fn render(ui: &MainWindow) {
    let d = DRAFT.with(|d| d.borrow().clone());
    let g = ui.global::<CafeStationsState>();
    let sel = selected(ui).min(d.stations.len().saturating_sub(1));
    g.set_selected(sel as i32);
    let rows: Vec<CafeStationRow> = d
        .stations
        .iter()
        .map(|s| CafeStationRow {
            name: s.name.clone().into(),
            printer: s.printer_name.clone().into(),
            tspl: s.tspl(),
            copies: s.copies.clamp(1, 3) as i32,
        })
        .collect();
    g.set_stations(ModelRc::new(VecModel::from(rows)));
    g.set_name_text(d.stations.get(sel).map(|s| s.name.clone()).unwrap_or_default().into());
    let cats = CATEGORIES.with(|c| c.borrow().clone());
    let cat_rows: Vec<CafeStationCatRow> = cats
        .iter()
        .map(|c| {
            let owner = d.station_for(c);
            CafeStationCatRow {
                name: c.clone().into(),
                mine: owner == Some(sel),
                other: match owner {
                    Some(i) if i != sel => d.stations.get(i).map(|s| s.name.clone()).unwrap_or_default().into(),
                    _ => "".into(),
                },
            }
        })
        .collect();
    g.set_categories(ModelRc::new(VecModel::from(cat_rows)));
}

/// Mahsulot kategoriyalari + bo'limlarda yozilgan, lekin hozir mahsuloti yo'q kategoriyalar (olib tashlash uchun).
fn categories_for(db: &Database, d: &KitchenStations) -> Vec<String> {
    let mut list = match db.list_categories() {
        Ok(v) => v,
        Err(err) => {
            tracing::warn!(error = %err, "Kategoriyalarni o'qib bo'lmadi");
            Vec::new()
        }
    };
    for c in d.stations.iter().flat_map(|s| s.categories.iter()) {
        if !list.iter().any(|x| same(x, c)) {
            list.push(c.clone());
        }
    }
    list
}

/// Tanlangan bo'lim uchun kategoriyani almashtiradi: unga tegishli bo'lsa olib tashlanadi (asosiy oshxona
/// printeriga qaytadi), aks holda boshqa bo'limdan olinib shu bo'limga qo'shiladi.
fn toggle_category(d: &mut KitchenStations, sel: usize, category: &str) {
    if sel >= d.stations.len() || category.trim().is_empty() {
        return;
    }
    let mine = d.station_for(category) == Some(sel);
    for s in &mut d.stations {
        s.categories.retain(|c| !same(c, category));
    }
    if !mine {
        d.stations[sel].categories.push(category.trim().to_string());
    }
}

fn sample_order() -> crate::cafe::CafeOrderRecord {
    let now = crate::db::now_iso();
    crate::cafe::CafeOrderRecord {
        id: "test".into(),
        sale_id: "test".into(),
        order_no: 0,
        order_day: now.chars().take(10).collect(),
        order_type: "takeaway".into(),
        table_label: String::new(),
        note: "Test chek".into(),
        service_charge_uzs: 0,
        kitchen_status: "pending".into(),
        created_at: now,
        lines: vec![crate::cafe::CafeOrderLine {
            product_id: "test-1".into(),
            name: "Taom (test)".into(),
            qty: 1,
            note: String::new(),
            to_kitchen: true,
            kitchen_sent_qty: 0,
            components: Vec::new(),
        }],
        loyalty: None,
        delivery: None,
    }
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    macro_rules! on {
        ($setter:ident, |$ui:ident, $st:ident $(, $arg:ident)*| $body:block) => {{
            let ui_weak = ui.as_weak();
            let st_rc = Rc::clone(state);
            ui.global::<CafeStationsState>().$setter(move |$($arg),*| {
                let Some($ui) = ui_weak.upgrade() else { return };
                let Ok(mut $st) = st_rc.try_borrow_mut() else { return };
                $st.touch_activity();
                $body
            });
        }};
    }

    on!(on_open_stations, |ui, st| {
        let d = KitchenStations::load(&st.db);
        let cats = categories_for(&st.db, &d);
        DRAFT.with(|x| *x.borrow_mut() = d);
        CATEGORIES.with(|c| *c.borrow_mut() = cats);
        let g = ui.global::<CafeStationsState>();
        g.set_selected(0);
        set_status(&ui, "", false);
        render(&ui);
        g.set_open(true);
    });

    on!(on_close_stations, |ui, st| {
        let _ = &mut st;
        ui.global::<CafeStationsState>().set_open(false);
        ui.set_keyboard_open(false);
    });

    on!(on_add_station, |ui, st| {
        let _ = &mut st;
        commit_name(&ui);
        let added = DRAFT.with(|d| {
            let mut d = d.borrow_mut();
            if d.stations.len() >= MAX_STATIONS {
                return None;
            }
            let n = d.stations.len();
            d.stations.push(KitchenStation { name: format!("Bo'lim {}", n + 1), ..KitchenStation::default() });
            Some(n)
        });
        match added {
            Some(i) => {
                ui.global::<CafeStationsState>().set_selected(i as i32);
                set_status(&ui, "", false);
            }
            None => set_status(&ui, &format!("Ko'pi bilan {MAX_STATIONS} ta bo'lim"), true),
        }
        render(&ui);
    });

    on!(on_remove_station, |ui, st| {
        let _ = &mut st;
        commit_name(&ui);
        let sel = selected(&ui);
        DRAFT.with(|d| {
            let mut d = d.borrow_mut();
            if sel < d.stations.len() {
                d.stations.remove(sel);
            }
        });
        ui.global::<CafeStationsState>().set_selected(sel.saturating_sub(1) as i32);
        set_status(&ui, "Bo'lim o'chirildi (SAQLASH dan keyin)", false);
        render(&ui);
    });

    on!(on_select_station, |ui, st, idx| {
        let _ = &mut st;
        commit_name(&ui);
        ui.global::<CafeStationsState>().set_selected(idx.max(0));
        render(&ui);
    });

    on!(on_set_printer, |ui, st, name| {
        let _ = &mut st;
        let name = name.trim().to_string();
        with_selected(&ui, |s| s.printer_name = name);
    });

    on!(on_set_language, |ui, st, tspl| {
        let _ = &mut st;
        with_selected(&ui, |s| s.printer_language = if tspl { "tspl".into() } else { String::new() });
    });

    on!(on_change_copies, |ui, st, delta| {
        let _ = &mut st;
        with_selected(&ui, |s| s.copies = (s.copies as i64 + delta as i64).clamp(1, 3) as u32);
    });

    on!(on_toggle_category, |ui, st, name| {
        let _ = &mut st;
        commit_name(&ui);
        let sel = selected(&ui);
        DRAFT.with(|d| toggle_category(&mut d.borrow_mut(), sel, &name));
        render(&ui);
    });

    on!(on_test_station, |ui, st| {
        commit_name(&ui);
        let sel = selected(&ui);
        let Some(station) = DRAFT.with(|d| d.borrow().stations.get(sel).cloned()) else { return };
        let printer = station.printer_name.trim().to_string();
        if printer.is_empty() {
            set_status(&ui, "Avval bo'lim printerini tanlang", true);
            return;
        }
        let bytes = stations::station_test_bytes(&st.db, &sample_order(), &station);
        set_status(&ui, &format!("\"{}\" test cheki yuborilmoqda ({printer})...", station.name.trim()), false);
        let ui_weak = ui.as_weak();
        std::thread::spawn(move || {
            let res = crate::hardware::printer::send_raw_to_named_printer(&printer, &bytes);
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_weak.upgrade() {
                    if res.sent_to_hardware {
                        set_status(&ui, "Test cheki chiqarildi", false);
                    } else {
                        set_status(&ui, "Printer ulanmagan yoki nomi noto'g'ri — chek chiqmadi", true);
                    }
                }
            });
        });
    });

    on!(on_save_stations, |ui, st| {
        commit_name(&ui);
        let d = DRAFT.with(|d| d.borrow().clone());
        match d.save(&st.db) {
            Ok(()) => {
                ui.global::<CafeStationsState>().set_open(false);
                ui.set_keyboard_open(false);
                let g = ui.global::<CafeState>();
                g.set_setup_status_error(false);
                g.set_setup_status(format!("Oshxona bo'limlari saqlandi ({} ta)", d.stations.len()).into());
            }
            Err(msg) => set_status(&ui, &msg, true),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(name: &str, cats: &[&str]) -> KitchenStation {
        KitchenStation { name: name.into(), printer_name: "XP".into(), categories: cats.iter().map(|c| c.to_string()).collect(), ..Default::default() }
    }

    #[test]
    fn tapping_a_category_moves_it_to_the_selected_station_or_back_to_the_kitchen() {
        let mut d = KitchenStations { stations: vec![st("Gril", &["Shashlik"]), st("Bar", &[])] };
        toggle_category(&mut d, 1, "shashlik");
        assert_eq!(d.station_for("Shashlik"), Some(1), "moved from the grill to the bar");
        assert!(d.stations[0].categories.is_empty());
        toggle_category(&mut d, 1, "Shashlik");
        assert_eq!(d.station_for("Shashlik"), None, "second tap: back to the ordinary kitchen printer");
        toggle_category(&mut d, 5, "Shashlik");
        assert_eq!(d.station_for("Shashlik"), None, "no such station: nothing changes");
    }
}
