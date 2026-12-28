//! Oshxona ekrani (KDS) va "Buyurtma tayyor" tablosi — kassa tomoni (4-bosqich):
//! - "Bugungi buyurtmalar" da "Tayyor" / "Berildi" tugmalari (planshetsiz ham ishlaydi);
//! - "Biznes turi va modullar" oynasida ekran manzillari (`http://<kassa-ip>:8080/cafe/kds?k=...`) va "Yangi kalit".
//! Sahifalarning o'zi: `sync/local_http/cafe_screens.rs`; holat modeli: `cafe/prep.rs`.
//! Do'kon rejimida yoki modullar o'chiq bo'lsa hammasi yashirin.
#![allow(unused_imports)]
use crate::cafe::prep::PrepAction;
use crate::cafe::CafeFeatures;
use crate::*;

/// `apply_features_to_ui` dan: ro'yxatdagi "Tayyor" / "Berildi" ustuni faqat kafe + (ekran yoki tablo) yoqilganda.
pub(crate) fn apply_features(ui: &MainWindow, f: &CafeFeatures) {
    ui.global::<CafeState>().set_prep_enabled(crate::cafe::prep::screens_on(f));
}

/// `render_draft` dan: sozlash oynasidagi (hali saqlanmagan) tanlovga ko'ra manzillar bloki ko'rinadi.
pub(crate) fn render_draft(ui: &MainWindow, f: &CafeFeatures) {
    let g = ui.global::<CafeState>();
    g.set_screens_kds(f.is_cafe() && f.kds);
    g.set_screens_board(f.is_cafe() && f.order_board);
}

/// `load_setup` dan: kalitlar (birinchi marta yaratiladi) va kassaning Wi-Fi manzili.
pub(crate) fn load_urls(ui: &MainWindow, db: &Database) {
    match db.cafe_screen_keys() {
        Ok((kds, board)) => show_urls(ui, &kds, &board),
        Err(err) => tracing::warn!(error = %err, "Ekran kalitlarini o'qib bo'lmadi"),
    }
    ui.global::<CafeState>().set_kds_late_min(db.cafe_kds_late_min() as i32);
}

/// Next late threshold after a stepper tap: 1-minute steps up to 30, 5-minute steps above (3..=120).
fn late_step(current: i64, dir: i32) -> i64 {
    use crate::cafe::prep::clamp_late_min;
    let step = if dir > 0 { if current >= 30 { 5 } else { 1 } } else if current > 30 { 5 } else { 1 };
    clamp_late_min(if dir > 0 { current + step } else { current - step })
}

fn show_urls(ui: &MainWindow, kds_key: &str, board_key: &str) {
    let base = format!("http://{}:{}", crate::pairing::detect_lan_ip(), crate::sync::local_http::LOCAL_HTTP_PORT);
    let g = ui.global::<CafeState>();
    g.set_kds_url(format!("{base}/cafe/kds").into());
    g.set_board_url(format!("{base}/cafe/board").into());
    g.set_screens_key_kds(kds_key.into());
    g.set_screens_key_board(board_key.into());
    // QR: planshet / televizor kamerasi bilan skanerlanadi (to'liq manzil kalit bilan). Xato bo'lsa bo'sh rasm.
    let qr = |url: String| crate::pairing::render_qr_slint_image(&url, SCREEN_QR_PX).unwrap_or_default();
    g.set_kds_qr(qr(screen_url(&base, "/cafe/kds", kds_key)));
    g.set_board_qr(qr(screen_url(&base, "/cafe/board", board_key)));
}

/// Pixel size the screen QR codes are rendered at (4 px per module at version 4: 164 px, shown at 164 px, pixelated).
const SCREEN_QR_PX: u32 = 160;

/// Full screen address with its key (what the QR code holds): `http://ip:8080/cafe/kds?k=KEY`.
fn screen_url(base: &str, path: &str, key: &str) -> String {
    format!("{}{path}?k={}", base.trim_end_matches('/'), key.trim())
}

/// Bugungi buyurtma (sale id) uchun tayyorlash amali; ro'yxat yangilanadi.
fn order_action(ui: &MainWindow, st: &mut AppState, sale_id: &str, action: PrepAction) {
    let order = match st.db.cafe_order_by_sale(sale_id) {
        Ok(Some(o)) => o,
        Ok(None) => {
            set_toast(ui, st, "Buyurtma topilmadi", true);
            return;
        }
        Err(err) => {
            set_toast(ui, st, &format!("Buyurtmani o'qib bo'lmadi: {err}"), true);
            return;
        }
    };
    match st.db.cafe_prep_order_action(&order.id, action) {
        Ok(0) => set_toast(ui, st, &format!("Buyurtma #{}: holat allaqachon o'zgargan", order.order_no), false),
        Ok(_) => {
            let text = match action {
                PrepAction::Ready => format!("Buyurtma #{} tayyor (tabloda)", order.order_no),
                PrepAction::Served => format!("Buyurtma #{} berildi", order.order_no),
                PrepAction::Undo => format!("Buyurtma #{} qaytarildi", order.order_no),
            };
            set_toast(ui, st, &text, false);
        }
        Err(err) => set_toast(ui, st, &format!("Holatni yozib bo'lmadi: {err}"), true),
    }
    // Directly, not via `invoke_open_orders()`: that handler would try to borrow the AppState we are holding
    // mutably here, fail, and leave the list stale.
    if ui.global::<CafeState>().get_orders_open() {
        crate::callbacks::cafe::refresh_orders(ui, st);
    }
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    macro_rules! on {
        ($setter:ident, |$ui:ident, $st:ident $(, $arg:ident)*| $body:block) => {{
            let ui_weak = ui.as_weak();
            let st_rc = Rc::clone(state);
            ui.global::<CafeState>().$setter(move |$($arg),*| {
                let Some($ui) = ui_weak.upgrade() else { return };
                let Ok(mut $st) = st_rc.try_borrow_mut() else { return };
                $st.touch_activity();
                $body
            });
        }};
    }

    on!(on_prep_ready, |ui, st, sale_id| {
        order_action(&ui, &mut st, sale_id.as_str(), PrepAction::Ready);
    });

    on!(on_prep_served, |ui, st, sale_id| {
        order_action(&ui, &mut st, sale_id.as_str(), PrepAction::Served);
    });

    on!(on_kds_late_step, |ui, st, dir| {
        let _ = &mut st;
        let next = late_step(st.db.cafe_kds_late_min(), dir);
        match st.db.cafe_set_kds_late_min(next) {
            Ok(v) => ui.global::<CafeState>().set_kds_late_min(v as i32),
            Err(err) => {
                let g = ui.global::<CafeState>();
                g.set_setup_status(format!("Kechikish chegarasini saqlab bo'lmadi: {err}").into());
                g.set_setup_status_error(true);
            }
        }
    });

    on!(on_regen_screen_keys, |ui, st| {
        let _ = &mut st;
        match st.db.cafe_screen_keys_regenerate() {
            Ok((kds, board)) => {
                show_urls(&ui, &kds, &board);
                let g = ui.global::<CafeState>();
                g.set_setup_status("Yangi kalit yaratildi: planshet va televizorda yangi manzilni oching".into());
                g.set_setup_status_error(false);
            }
            Err(err) => {
                let g = ui.global::<CafeState>();
                g.set_setup_status(format!("Kalit yaratib bo'lmadi: {err}").into());
                g.set_setup_status_error(true);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_url_matches_the_two_line_text_and_renders_as_qr() {
        assert_eq!(late_step(15, 1), 16);
        assert_eq!(late_step(30, 1), 35);
        assert_eq!(late_step(35, -1), 30);
        assert_eq!(late_step(30, -1), 29);
        assert_eq!(late_step(3, -1), 3);
        assert_eq!(late_step(120, 1), 120);
        let url = screen_url("http://192.168.1.10:8080/", "/cafe/kds", " abc123 ");
        assert_eq!(url, "http://192.168.1.10:8080/cafe/kds?k=abc123");
        assert_eq!(screen_url("http://10.0.0.2:8080", "/cafe/board", "k9"), "http://10.0.0.2:8080/cafe/board?k=k9");
        let img = crate::pairing::render_qr_slint_image(&url, SCREEN_QR_PX).expect("qr");
        assert!(img.size().width >= SCREEN_QR_PX / 2);
    }
}
