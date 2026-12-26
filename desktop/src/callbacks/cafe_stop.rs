//! Stop-list (kafe moduli `stop_list`): kassa menyusida "Stop-list" rejimi (plitkaga bosish = "TUGADI" / qaytarish),
//! to'xtatilgan taomni savatga qo'shishni bloklash (plitka, skaner, katalog). Mantiq: `cafe/stop_list.rs`.
//!
//! Do'kon rejimida yoki modul o'chiq bo'lsa hammasi inert: `blocked` bazaga so'rov ham yubormaydi.
use crate::cafe::stop_list::{blocked_message, StopReason, StopSettings, StopToggle};
use crate::callbacks::cafe::features;
use crate::*;
use std::collections::HashMap;

/// Stop-list moduli hozir ishlayaptimi (kafe / fast-food + `stop_list`).
pub(crate) fn enabled(db: &Database) -> bool {
    StopSettings::from_features(&features(db)).enabled
}

/// Menyu plitkalari uchun: to'xtatilgan taomlar (modul o'chiq bo'lsa bo'sh, bazaga so'rov yo'q).
pub(crate) fn stopped_map(db: &Database) -> HashMap<String, StopReason> {
    if !enabled(db) {
        return HashMap::new();
    }
    db.cafe_stopped().unwrap_or_else(|err| {
        tracing::warn!(error = %err, "stop-listni o'qib bo'lmadi");
        HashMap::new()
    })
}

/// Taom savatga qo'shilmasligi kerak bo'lsa — toast matni. Do'konda / modul o'chiq: `None` (so'rovsiz).
pub(crate) fn blocked(db: &Database, product_id: &str, name: &str) -> Option<String> {
    if !enabled(db) {
        return None;
    }
    match db.cafe_stop_reason(product_id) {
        Ok(Some(reason)) => Some(blocked_message(name, reason)),
        Ok(None) => None,
        Err(err) => {
            // O'qib bo'lmasa sotuv to'xtamaydi (stop-list yordamchi vosita, kassani bloklamasin).
            tracing::warn!(error = %err, "stop-listni tekshirib bo'lmadi");
            None
        }
    }
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    let ui_weak = ui.as_weak();
    let st_rc = Rc::clone(state);
    ui.global::<CafeState>().on_toggle_stop(move |product_id| {
        let Some(ui) = ui_weak.upgrade() else { return };
        let Ok(mut st) = st_rc.try_borrow_mut() else { return };
        st.touch_activity();
        if !enabled(&st.db) {
            ui.global::<CafeState>().set_stop_mode(false);
            return;
        }
        let name = st.db.get_product_by_id(&product_id).map(|p| p.name).unwrap_or_else(|_| product_id.to_string());
        let current = st.db.cafe_stop_reason(&product_id).ok().flatten();
        if current == Some(StopReason::Auto) {
            set_toast(
                &ui,
                &mut st,
                &format!("\"{name}\": xomashyo tugadi (avtomatik). Kirim qiling yoki Biznes turi > \"Avto stop\" ni o'chiring"),
                true,
            );
            return;
        }
        let actor = st.actor_name();
        match st.db.cafe_stop_toggle(&product_id, &actor) {
            Ok(StopToggle::Stopped) => set_toast(&ui, &mut st, &format!("\"{name}\" stop-listga qo'shildi: TUGADI"), false),
            Ok(StopToggle::Resumed) => set_toast(&ui, &mut st, &format!("\"{name}\" yana sotuvda"), false),
            Err(err) => set_toast(&ui, &mut st, &format!("Stop-listni saqlab bo'lmadi: {err}"), true),
        }
        ui.global::<CafeState>().invoke_reload_menu();
    });
}
