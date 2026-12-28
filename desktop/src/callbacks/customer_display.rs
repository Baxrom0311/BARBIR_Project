//! "Mijoz ekrani" sozlamalari (Ombor -> Sozlamalar -> Kassa va printer): yoqish/o'chirish, manzil + QR, "Yangi kalit",
//! reklama matni, oq/qora fon. Jonli savat: `crate::customer_display` (HUB), sahifa: `sync/local_http/customer_display.rs`.
#![allow(unused_imports)]
use crate::customer_display as cd;
use crate::*;

/// Pixel size of the QR code (same as the kitchen screen QR).
const QR_PX: u32 = 160;

fn status(ui: &MainWindow, text: &str, error: bool) {
    let g = ui.global::<CustomerDisplay>();
    g.set_status(text.into());
    g.set_status_error(error);
}

/// Address + QR of the page with `key` (the kassa's current Wi-Fi IP).
fn show_url(ui: &MainWindow, key: &str) {
    let base = format!("http://{}:{}", crate::pairing::detect_lan_ip(), crate::sync::local_http::LOCAL_HTTP_PORT);
    let url = cd::page_url(&base, key);
    let g = ui.global::<CustomerDisplay>();
    g.set_qr(crate::pairing::render_qr_slint_image(&url, QR_PX).unwrap_or_default());
    g.set_url(url.into());
}

/// Settings into the UI, and the live hub switched on/off to match (called once at start-up).
pub(crate) fn load(ui: &MainWindow, db: &Database) {
    let on = cd::is_enabled_in_db(db);
    cd::HUB.set_enabled(on);
    let g = ui.global::<CustomerDisplay>();
    g.set_enabled(on);
    match cd::DisplaySettings::load(db) {
        Ok(s) => {
            g.set_light(s.light);
            g.set_promo(s.promo.into());
        }
        Err(err) => tracing::warn!(error = %err, "Mijoz ekrani sozlamalarini o'qib bo'lmadi"),
    }
    if on {
        match cd::display_key(db) {
            Ok(key) => show_url(ui, &key),
            Err(err) => tracing::warn!(error = %err, "Mijoz ekrani kalitini o'qib bo'lmadi"),
        }
    }
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    load(ui, &state.borrow().db);

    macro_rules! on {
        ($setter:ident, |$ui:ident, $st:ident| $body:block) => {{
            let ui_weak = ui.as_weak();
            let st_rc = Rc::clone(state);
            ui.global::<CustomerDisplay>().$setter(move || {
                let Some($ui) = ui_weak.upgrade() else { return };
                let Ok(mut $st) = st_rc.try_borrow_mut() else { return };
                $st.touch_activity();
                $body
            });
        }};
    }

    on!(on_toggle, |ui, st| {
        let next = !ui.global::<CustomerDisplay>().get_enabled();
        if next {
            // The key first: a page address must exist before the screen can be opened.
            let key = match cd::display_key(&st.db) {
                Ok(k) => k,
                Err(err) => {
                    status(&ui, &format!("Kalit yaratib bo'lmadi: {err}"), true);
                    return;
                }
            };
            show_url(&ui, &key);
        }
        if let Err(err) = cd::set_enabled_in_db(&st.db, next) {
            status(&ui, &format!("Saqlab bo'lmadi: {err}"), true);
            return;
        }
        cd::HUB.set_enabled(next);
        ui.global::<CustomerDisplay>().set_enabled(next);
        if next {
            // Publish the receipt that is on the kassa right now (otherwise the page waits for the next scan).
            refresh_cart_ui(&ui, &st);
            status(&ui, "Mijoz ekrani yoqildi: planshetda manzilni oching", false);
        } else {
            status(&ui, "Mijoz ekrani o'chirildi", false);
        }
    });

    on!(on_toggle_light, |ui, st| {
        let next = !ui.global::<CustomerDisplay>().get_light();
        match cd::set_light_in_db(&st.db, next) {
            Ok(()) => {
                ui.global::<CustomerDisplay>().set_light(next);
                status(&ui, if next { "Oq fon tanlandi" } else { "Qora fon tanlandi" }, false);
            }
            Err(err) => status(&ui, &format!("Saqlab bo'lmadi: {err}"), true),
        }
    });

    on!(on_regen_key, |ui, st| {
        match cd::regenerate_key(&st.db) {
            Ok(key) => {
                show_url(&ui, &key);
                status(&ui, "Yangi kalit yaratildi: planshetda yangi manzilni oching", false);
            }
            Err(err) => status(&ui, &format!("Kalit yaratib bo'lmadi: {err}"), true),
        }
    });

    on!(on_save_promo, |ui, st| {
        let raw = ui.global::<CustomerDisplay>().get_promo().to_string();
        match cd::save_promo(&st.db, &raw) {
            Ok(text) => {
                ui.global::<CustomerDisplay>().set_promo(text.into());
                status(&ui, "Reklama matni saqlandi", false);
            }
            Err(err) => status(&ui, &format!("Saqlab bo'lmadi: {err}"), true),
        }
    });
}
