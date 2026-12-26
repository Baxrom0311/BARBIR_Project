//! UI callbacks: updates. Moved verbatim out of main.rs (no behaviour change).
#![allow(unused_imports)]
use crate::*;

/// An update restarts the program: it must not run while a receipt is open or a sale is being paid.
/// `cart_lines` = lines in every open (held or active) receipt. The wording lives in `updater::update_allowed`.
pub(crate) fn update_blocker(cart_lines: usize, checkout_in_progress: bool) -> Option<&'static str> {
    crate::updater::update_allowed(cart_lines, checkout_in_progress).err()
}

/// The technical reason stays in the diagnostics file; the owner reads a short Uzbek sentence.
pub(crate) fn friendly_update_error(raw: &str) -> String {
    let low = raw.to_lowercase();
    let text = if low.contains("sha-256") {
        "Yangilanish fayli tekshiruvdan o'tmadi. Keyinroq qayta urinib ko'ring"
    } else if low.contains("yuklash xatosi") || low.contains("server javobi") || low.contains("oqim xatosi") {
        "Yangilanish yuklanmadi. Internetni tekshirib, qayta urinib ko'ring"
    } else if low.contains("joylashtirishda") || low.contains("almashtirishda") || low.contains("yozish xatosi") {
        "Yangi fayl o'rnatilmadi. Dasturni yopib qayta oching va yana urinib ko'ring"
    } else {
        "Yangilanish bajarilmadi. Internetni tekshirib, qayta urinib ko'ring"
    };
    text.to_string()
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {


    // 2e. Dual-Source Verified OTA Self-Updater Trigger (Go Server + GitHub fallback)
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_install_update(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let (update_opt, token_opt, db_clone, dir_clone) = {
                    let st = st_rc.borrow();
                    if let Some(msg) = update_blocker(st.carts.iter().map(|c| c.len()).sum::<usize>(), ui.get_mixed_open()) {
                        ui.set_toast_is_error(true);
                        ui.set_toast_message(msg.into());
                        return;
                    }
                    (
                        st.updater_state.get_available(),
                        Some(st.db.effective_sync_token()),
                        st.db.clone(),
                        st.data_dir.clone(),
                    )
                };
                let Some(update) = update_opt else {
                    return;
                };
                ui.set_loading_message(format!("Bari Biz! v{} yuklanmoqda...", update.version).into());
                ui.set_is_loading(true);

                let ui_bg = ui.as_weak();
                std::thread::spawn(move || {
                    // The database is backed up before the exe is swapped (a failed backup aborts the update).
                    let backup_dir = dir_clone.join("backups");
                    let backup_db = || {
                        db_clone
                            .backup_database(&backup_dir)
                            .map(|_| ())
                            .map_err(|e| e.to_string())
                    };
                    let res = download_and_install_update(&update, token_opt.as_deref(), &backup_db);
                    if let Err(ref err) = res {
                        diagnostics::record_operational_error(
                            &db_clone,
                            &dir_clone,
                            "error",
                            "OTA Update Failed",
                            err,
                            &format!("target_version={}", update.version),
                        );
                    }
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_bg.upgrade() {
                            match res {
                                Ok(_) => {
                                    let _ = ui.hide();
                                }
                                Err(err) => {
                                    ui.set_is_loading(false);
                                    ui.set_toast_is_error(true);
                                    ui.set_toast_message(friendly_update_error(&err).into());
                                }
                            }
                        }
                    });
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_receipt_blocks_the_update() {
        assert!(update_blocker(1, false).is_some());
        assert!(update_blocker(0, true).is_some());
        assert!(update_blocker(0, false).is_none());
    }

    #[test]
    fn update_errors_are_short_uzbek_sentences_without_hashes() {
        let sha = friendly_update_error("SHA-256 xavfsizlik tekshiruvi mos kelmadi! Kutilgan: abc, Olingan: def");
        assert!(!sha.contains("abc") && !sha.contains("def"));
        assert!(sha.contains("tekshiruv"));
        assert!(friendly_update_error("Server javobi: 502 Bad Gateway").contains("Internet"));
        assert!(friendly_update_error("Yuklash xatosi: dns error").contains("Internet"));
        assert!(friendly_update_error("Yangi faylni joylashtirishda xato: denied").contains("o'rnatilmadi"));
        assert!(friendly_update_error("something odd").contains("bajarilmadi"));
    }
}
