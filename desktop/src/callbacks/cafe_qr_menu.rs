//! QR menyu (kafe moduli `qr_menu`) — kassa tomoni: "Biznes turi va modullar" oynasida mehmon menyusi havolasi, QR
//! rasmi, "QR'ni chop etish" (mijoz cheki printeriga ESC/POS QR karta) va "Yangi havola" (token almashadi).
//! Menyu sahifasining o'zi bulut serverda (`backend/internal/handlers/qrmenu.go`); token: `cafe/qr_menu.rs`.
//! Do'kon rejimida yoki modul o'chiq bo'lsa panel ko'rinmaydi va bu yerdagi hech narsa chaqirilmaydi.
#![allow(unused_imports)]
use crate::cafe::qr_menu::{menu_url, QrMenuSettings};
use crate::cafe::CafeFeatures;
use crate::*;

/// Pixel size the menu QR is rendered at (same as the kitchen screen QR codes).
const MENU_QR_PX: u32 = 160;

/// `render_draft` dan: panel faqat kafe / fast-food + modul (hali saqlanmagan qoralama) yoqilganda ko'rinadi.
pub(crate) fn render_draft(ui: &MainWindow, f: &CafeFeatures) {
    ui.global::<CafeQrMenu>().set_module_on(f.qr_menu_on());
    ui.global::<CafeQrMenu>().set_calls_on(f.qr_call_on());
}

/// `load_setup` dan: saqlangan modul yoqiq bo'lsa mavjud havola ko'rsatiladi (do'kon nomi o'zgargan bo'lsa sarlavha
/// yangilanadi). O'chiq bo'lsa hech narsa yozilmaydi.
// Oyna ochilganda token HECH QACHON yaratilmaydi: bu kassa do'konning tokenini hali pull qilmagan bo'lsa, raqobatchi
// token chop etilgan QR'larni o'ldirardi. Token faqat modul yoqilganda / "Yangi havola" da yaratiladi.
pub(crate) fn load(ui: &MainWindow, db: &Database, f: &CafeFeatures) {
    clear(ui);
    if !f.qr_menu_on() {
        return;
    }
    match db.cafe_qr_menu_refresh_title(&store_title(db)) {
        Ok(Some(s)) => show(ui, db, &s),
        Ok(None) => ui
            .global::<CafeQrMenu>()
            .set_note("Havola hali yo'q: boshqa kassadan sinxron kelishini kuting yoki \"Yangi havola\" ni bosing".into()),
        Err(err) => {
            tracing::warn!(error = %err, "QR menyu havolasini o'qib bo'lmadi");
            set_status(ui, &format!("QR menyu havolasini o'qib bo'lmadi: {err}"), true);
        }
    }
}

/// `on_toggle_module` dan: modul qoralamada yoqilganda havola darhol yaratiladi va ko'rsatiladi (server uni faqat
/// modul SAQLANGANDAN keyin ochadi).
pub(crate) fn on_module_toggled(ui: &MainWindow, db: &Database, f: &CafeFeatures) {
    if f.qr_menu_on() {
        ensure_and_show(ui, db);
    }
}

fn clear(ui: &MainWindow) {
    let g = ui.global::<CafeQrMenu>();
    g.set_url("".into());
    g.set_qr(slint::Image::default());
    g.set_note("".into());
    g.set_tables(ModelRc::new(VecModel::from(Vec::<QrTableCard>::new())));
}

/// Faol stollar (stol QR kartalari uchun), stollar ekranidagi tartibda.
fn table_cards(db: &Database) -> Vec<QrTableCard> {
    match db.cafe_tables(false) {
        Ok(tables) => tables
            .into_iter()
            .filter(|t| t.is_active)
            .map(|t| QrTableCard { id: t.id.into(), label: t.label.into() })
            .collect(),
        Err(err) => {
            tracing::warn!(error = %err, "stollarni o'qib bo'lmadi");
            Vec::new()
        }
    }
}

/// Menyu sahifasidagi sarlavha: chekdagi do'kon nomi.
fn store_title(db: &Database) -> String {
    db.get_setting("store_name").ok().flatten().unwrap_or_default().trim().to_string()
}

/// Sync worker ishlatadigan bulut manzili (yon ta'sirsiz o'qish).
fn server_base(db: &Database) -> String {
    crate::sync::worker::cloud_base_url_with(db, false)
}

/// A guest phone can not open a loopback / plain-LAN server address: warn the owner (the page is still shown).
pub(crate) fn server_note(base: &str) -> &'static str {
    let b = base.trim().to_ascii_lowercase();
    if b.is_empty() {
        "Server manzili sozlanmagan: menyu ochilmaydi"
    } else if b.starts_with("http://127.") || b.starts_with("http://localhost") {
        "Server manzili kompyuterning o'zi (localhost): mehmon telefoni ocha olmaydi"
    } else {
        ""
    }
}

fn ensure_and_show(ui: &MainWindow, db: &Database) {
    match db.cafe_qr_menu_ensure(&store_title(db)) {
        Ok(s) => show(ui, db, &s),
        Err(err) => {
            tracing::warn!(error = %err, "QR menyu havolasini yaratib bo'lmadi");
            set_status(ui, &format!("QR menyu havolasini yaratib bo'lmadi: {err}"), true);
        }
    }
}

fn show(ui: &MainWindow, db: &Database, s: &QrMenuSettings) {
    let base = server_base(db);
    let url = menu_url(&base, &s.token);
    let g = ui.global::<CafeQrMenu>();
    g.set_qr(crate::pairing::render_qr_slint_image(&url, MENU_QR_PX).unwrap_or_default());
    g.set_url(url.into());
    g.set_note(server_note(&base).into());
    g.set_tables(ModelRc::new(VecModel::from(table_cards(db))));
}

fn set_status(ui: &MainWindow, msg: &str, is_error: bool) {
    let g = ui.global::<CafeState>();
    g.set_setup_status_error(is_error);
    g.set_setup_status(msg.into());
}

/// Chek printeri nomi (mijoz cheki bilan bir xil).
fn receipt_printer(db: &Database) -> String {
    db.get_setting("printer_name")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "XP-80C".to_string())
}

/// Tayyor ESC/POS baytlarni fon oqimida printerga yuboradi va natijani sozlash oynasida ko'rsatadi.
fn send_cards(ui: &MainWindow, printer_name: String, bytes: Vec<u8>, ok_msg: String) {
    set_status(ui, &format!("QR karta yuborilmoqda ({printer_name})..."), false);
    let ui_bg = ui.as_weak();
    std::thread::spawn(move || {
        let res = crate::hardware::printer::send_raw_to_printer(&printer_name, &bytes);
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = ui_bg.upgrade() {
                if res.sent_to_hardware {
                    set_status(&ui, &ok_msg, false);
                } else {
                    set_status(&ui, "Printer ulanmagan yoki nomi noto'g'ri — QR karta chiqmadi", true);
                }
            }
        });
    });
}

/// Stol QR kartalari: `ids` bo'sh = barcha faol stollar. Do'kon rejimida / modul o'chiq bo'lsa panel ko'rinmaydi.
fn print_table_cards(ui: &MainWindow, db: &Database, only: Option<&str>) {
    if crate::hardware::printer::tspl_receipts_enabled() {
        set_status(ui, "Chek printeri TSPL rejimida: QR chop etib bo'lmaydi", true);
        return;
    }
    let settings = match db.cafe_qr_menu() {
        Ok(Some(s)) => s,
        Ok(None) => {
            set_status(ui, "Avval QR menyu modulini yoqing", true);
            return;
        }
        Err(err) => {
            set_status(ui, &format!("QR menyu havolasini o'qib bo'lmadi: {err}"), true);
            return;
        }
    };
    let tables: Vec<QrTableCard> = table_cards(db).into_iter().filter(|t| only.map_or(true, |id| t.id.as_str() == id)).collect();
    if tables.is_empty() {
        set_status(ui, "Faol stol topilmadi", true);
        return;
    }
    let base = server_base(db);
    let calls = CafeFeatures::load(db).qr_call_on();
    let store = Some(store_title(db)).filter(|s| !s.is_empty()).unwrap_or_else(|| "Bari Biz!".to_string());
    let cfg = crate::hardware::receipt_config::ReceiptConfig::load(db);
    let mut bytes = Vec::new();
    for t in &tables {
        let url = crate::cafe::qr_call::table_menu_url(&base, &settings.token, t.id.as_str());
        bytes.extend(crate::hardware::printer::build_qr_table_card_escpos(&store, t.label.as_str(), &url, calls, &cfg));
    }
    let ok_msg = if tables.len() == 1 {
        format!("Stol {} QR kartasi chop etildi: stolga qo'ying", tables[0].label)
    } else {
        format!("{} ta stol QR kartasi chop etildi", tables.len())
    };
    send_cards(ui, receipt_printer(db), bytes, ok_msg);
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    // Bitta stol kartasi / "Hammasini chop etish".
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.global::<CafeQrMenu>().on_print_table(move |id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Ok(mut st) = st_rc.try_borrow_mut() else { return };
            st.touch_activity();
            print_table_cards(&ui, &st.db, Some(id.as_str()));
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.global::<CafeQrMenu>().on_print_all_tables(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Ok(mut st) = st_rc.try_borrow_mut() else { return };
            st.touch_activity();
            print_table_cards(&ui, &st.db, None);
        });
    }

    // "QR'ni chop etish": mijoz cheki printeriga (ESC/POS) kichik karta. TSPL printer QR chiqarmaydi -> rad etiladi.
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.global::<CafeQrMenu>().on_print_card(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Ok(mut st) = st_rc.try_borrow_mut() else { return };
            st.touch_activity();
            if crate::hardware::printer::tspl_receipts_enabled() {
                set_status(&ui, "Chek printeri TSPL rejimida: QR chop etib bo'lmaydi. Havolani telefonda oching yoki QR rasmini boshqa printerda chiqaring", true);
                return;
            }
            let settings = match st.db.cafe_qr_menu() {
                Ok(Some(s)) => s,
                Ok(None) => {
                    set_status(&ui, "Avval QR menyu modulini yoqing", true);
                    return;
                }
                Err(err) => {
                    set_status(&ui, &format!("QR menyu havolasini o'qib bo'lmadi: {err}"), true);
                    return;
                }
            };
            let url = menu_url(&server_base(&st.db), &settings.token);
            let store = Some(store_title(&st.db)).filter(|s| !s.is_empty()).unwrap_or_else(|| "Bari Biz!".to_string());
            let cfg = crate::hardware::receipt_config::ReceiptConfig::load(&st.db);
            let printer_name = st
                .db
                .get_setting("printer_name")
                .ok()
                .flatten()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "XP-80C".to_string());
            let bytes = crate::hardware::printer::build_qr_menu_card_escpos(&store, &url, &cfg);
            set_status(&ui, &format!("QR karta yuborilmoqda ({printer_name})..."), false);
            let ui_bg = ui.as_weak();
            std::thread::spawn(move || {
                let res = crate::hardware::printer::send_raw_to_printer(&printer_name, &bytes);
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_bg.upgrade() {
                        if res.sent_to_hardware {
                            set_status(&ui, "QR karta chop etildi: stolga qo'ying", false);
                        } else {
                            set_status(&ui, "Printer ulanmagan yoki nomi noto'g'ri — QR karta chiqmadi", true);
                        }
                    }
                });
            });
        });
    }

    // "Yangi havola": yangi token (eski QR kartalar sinxrondan keyin ishlamaydi).
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.global::<CafeQrMenu>().on_rotate(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Ok(mut st) = st_rc.try_borrow_mut() else { return };
            st.touch_activity();
            match st.db.cafe_qr_menu_rotate(&store_title(&st.db)) {
                Ok(s) => {
                    show(&ui, &st.db, &s);
                    set_status(&ui, "Yangi havola yaratildi: eski QR kartalar ishlamaydi, yangisini chop eting", false);
                }
                Err(err) => set_status(&ui, &format!("Yangi havola yaratib bo'lmadi: {err}"), true),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_note_warns_only_for_unreachable_addresses() {
        assert_eq!(server_note("https://pos.baribiz.uz"), "");
        assert!(!server_note("http://127.0.0.1:8080").is_empty());
        assert!(!server_note("http://localhost:8080").is_empty());
        assert!(!server_note("  ").is_empty());
    }

    #[test]
    fn menu_url_renders_as_a_qr_image() {
        let url = menu_url("https://pos.baribiz.uz", &crate::cafe::qr_menu::new_token());
        let img = crate::pairing::render_qr_slint_image(&url, MENU_QR_PX).expect("qr");
        assert!(img.size().width >= MENU_QR_PX / 2);
    }
}
