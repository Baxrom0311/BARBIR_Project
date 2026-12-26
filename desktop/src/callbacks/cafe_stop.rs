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

/// Savatdagi hozir stop-listdagi taomlar nomi (takrorsiz, savat tartibida). `items` = (mahsulot id, nomi).
pub(crate) fn stopped_names<'a>(
    stops: &HashMap<String, StopReason>,
    items: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (id, name) in items {
        if stops.contains_key(id) && !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// To'lovdagi ogohlantirish (to'lovni TO'XTATMAYDI: taom savatga stop-listdan oldin qo'shilgan, balki tayyor ham).
pub(crate) fn checkout_warning_text(names: &[String]) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    let shown: Vec<&str> = names.iter().take(3).map(String::as_str).collect();
    let more = if names.len() > 3 { format!(" va yana {} ta", names.len() - 3) } else { String::new() };
    Some(format!(
        "Diqqat: stop-listdagi taom sotildi ({}{more}). Oshxona tayyorlay oladimi, tekshiring",
        shown.join(", ")
    ))
}

/// To'lovdan OLDIN (sotuv avto-stopni o'zgartirishi mumkin): savatda stop-listdagi taom bo'lsa ogohlantirish matni.
/// Do'konda / modul o'chiq: `None`, bazaga so'rovsiz.
pub(crate) fn checkout_warning(db: &Database, cart: &[CartLine]) -> Option<String> {
    let stops = stopped_map(db);
    if stops.is_empty() {
        return None;
    }
    checkout_warning_text(&stopped_names(&stops, cart.iter().map(|l| (l.product.id.as_str(), l.product.name.as_str()))))
}

/// Sotuvdan keyin ogohlantirishni ko'rsatadi; mijoz cheki chop etilayotgan bo'lsa, uning xabaridan keyin qayta.
pub(crate) fn show_checkout_warning(ui: &MainWindow, st: &mut AppState, text: String) {
    set_toast(ui, st, &text, true);
    if ui.get_receipt_print_state() == 1 {
        crate::callbacks::cafe::reshow_after_receipt_print(ui.as_weak(), text, 25);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkout_warning_lists_stopped_dishes_once() {
        let stops: HashMap<String, StopReason> =
            [("lavash".to_string(), StopReason::Manual), ("somsa".to_string(), StopReason::Auto)].into_iter().collect();
        let cart = [("lavash", "Lavash"), ("cola", "Cola"), ("lavash", "Lavash"), ("somsa", "Somsa")];
        let names = stopped_names(&stops, cart);
        assert_eq!(names, vec!["Lavash".to_string(), "Somsa".to_string()]);
        let text = checkout_warning_text(&names).expect("warning");
        assert!(text.contains("Lavash, Somsa") && text.contains("stop-list"), "{text}");
        assert_eq!(checkout_warning_text(&[]), None, "nothing stopped: no warning");
        let many: Vec<String> = (1..=5).map(|i| format!("Taom {i}")).collect();
        assert!(checkout_warning_text(&many).expect("warning").contains("va yana 2 ta"));
    }

    #[test]
    fn plus_button_uses_the_same_block_as_adding() {
        use crate::db::products::UpsertProductInput;
        let db = Database::open_in_memory().expect("db");
        let pid = db
            .upsert_product(UpsertProductInput {
                id: None,
                name: "Lavash".into(),
                barcode: "4780000801001".into(),
                pack_barcode: None,
                category: "Taomlar".into(),
                pack_qty: 1,
                stock_qty: 5,
                min_stock_qty: 0,
                cost_price: 10_000,
                sale_price: 25_000,
                pack_sale_price: None,
                is_marked: false,
            })
            .expect("product")
            .id;
        assert_eq!(blocked(&db, &pid, "Lavash"), None, "shop: inert");
        let mut f = crate::cafe::CafeFeatures::preset("cafe");
        f.stop_list = true;
        f.save(&db).expect("features");
        assert_eq!(blocked(&db, &pid, "Lavash"), None);
        db.cafe_stop_set(&pid, true, "Ali").expect("stop");
        let msg = blocked(&db, &pid, "Lavash").expect("blocked");
        assert_eq!(msg, blocked_message("Lavash", StopReason::Manual));
        assert!(!stopped_map(&db).is_empty());
    }
}
