//! Splash animation + 250ms status timer. Moved out of main.rs (no behaviour change).
#![allow(unused_imports)]
use crate::*;

/// Pulling other kassas' sales must not refresh this till's screens more often than this.
const REMOTE_REFRESH_MIN_GAP: Duration = Duration::from_secs(3);

/// `true` when enough time has passed since the last refresh caused by remote events.
pub(crate) fn remote_refresh_due(last: Option<Instant>, now: Instant) -> bool {
    last.map_or(true, |t| now.saturating_duration_since(t) >= REMOTE_REFRESH_MIN_GAP)
}

/// Timers stop when dropped, so the caller must keep this value alive until the event loop ends.
pub(crate) struct UiTimers {
    _splash: Rc<Timer>,
    _status: Timer,
}

pub(crate) fn start(ui: &MainWindow, state: &Rc<RefCell<AppState>>) -> UiTimers {
    // The Windows touch keyboard must never appear (only our in-app keyboard is allowed): auto-invoke off
    // in HKCU + a small background guard that hides TabTip / TextInputHost / osk if one shows up anyway.
    spawn_keyboard_guard();

    // 11c. Ultra-fast Native Splash Driver (~420ms total) — STOPS ITSELF COMPLETELY after boot (0% idle CPU!)
    let splash_timer = Rc::new(Timer::default());
    {
        let ui_weak = ui.as_weak();
        let timer_ref = Rc::clone(&splash_timer);
        let step = Rc::new(RefCell::new(0u8));
        splash_timer.start(TimerMode::Repeated, Duration::from_millis(35), move || {
            let Some(ui) = ui_weak.upgrade() else {
                timer_ref.stop();
                return;
            };
            let mut s = step.borrow_mut();
            *s += 1;
            let progress = (*s as f32 / 12.0).min(1.0);
            ui.set_splash_progress(progress);
            if *s == 4 {
                ui.set_splash_status("Kassa va Ombor tayyorlanmoqda...".into());
            } else if *s == 9 {
                ui.set_splash_status("BARI BIZ! ishga tayyor!".into());
            } else if *s >= 12 {
                ui.set_splash_visible(false);
                timer_ref.stop();
            }
        });
    }

    // 12. Lightweight 500ms UI Status Timer (pure memory atomics ONLY — ZERO EnumWindows polling!)
    let status_timer = Timer::default();
    let window_styled_once = Rc::new(RefCell::new(false));
    let last_catalog_rev = Rc::new(RefCell::new(0u64));
    let last_remote_refresh: Rc<RefCell<Option<Instant>>> = Rc::new(RefCell::new(None));
    let last_drift = Rc::new(std::cell::Cell::new(0usize));
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        let styled_rc = Rc::clone(&window_styled_once);
        let rev_rc = Rc::clone(&last_catalog_rev);
        let refresh_rc = Rc::clone(&last_remote_refresh);
        let drift_rc = Rc::clone(&last_drift);
        status_timer.start(TimerMode::Repeated, Duration::from_millis(250), move || {
            if let Some(ui) = ui_weak.upgrade() {
                // Keep the UI scaled to the window so the 1024x768 design canvas always fits
                responsive::apply(&ui);

                // Apply frameless rcWork sizing & Edge Gesture protection ONCE after HWND is visible
                // (NEVER call EnumWindows on every tick — eliminates UI thread stutter completely!)
                if !*styled_rc.borrow() {
                    let frameless_ok = enforce_frameless_window_for_current_app(false);
                    let edge_ok = disable_edge_gestures_for_current_app();
                    if frameless_ok || edge_ok {
                        *styled_rc.borrow_mut() = true;
                        info!("To'liq ekran monoblok kiosk rejimi va Edge Gesture himoyasi yoqildi");
                    }
                }

                let mut st = st_rc.borrow_mut();
                // "Kassa 1 · 14:32" for the dark bar of the shift screens (set only when the minute changes)
                {
                    let clock = format!(
                        "Kassa {} · {}",
                        ui.global::<ReceiptCfg>().get_kassa_no().max(1),
                        crate::callbacks::shift_screens::hhmm(&chrono::Utc::now().to_rfc3339())
                    );
                    if ui.get_clock_text().as_str() != clock {
                        ui.set_clock_text(clock.into());
                        // Once a minute: a shift may have become "forgotten" while this cashier works.
                        if ui.get_is_authenticated() && !ui.global::<Theme>().get_is_ombor() {
                            crate::callbacks::shift::refresh_stale_card(&ui, &st);
                        }
                    }
                }
                callbacks::license_refresh_ui(&ui, &st.license);
                // Waiter phone orders (Wi-Fi): refresh the tables map / bound table receipt.
                crate::callbacks::cafe_tables::on_timer_tick(&ui, &mut st);
                // Cafe features changed by another kassa / the cloud (or here): re-apply UI, menu and cart totals.
                crate::callbacks::cafe::on_timer_tick(&ui, &st);
                // Business type / modules changed (pulled, saved here, or the cafe profile they alias).
                crate::callbacks::biz_modules::on_timer_tick(&ui, &st);
                // Guest calls from table QR cards (module qr_call; empty board = nothing drawn).
                crate::callbacks::cafe_qr_call::on_timer_tick(&ui);
                if st.profile_seen != crate::profile::version() {
                    st.profile_seen = crate::profile::version();
                    callbacks::receipt_cfg::refresh_profile_summary(&ui, &st.db);
                }

                // Auto-dismiss any toast after 2.5 seconds (even toasts triggered from background threads)
                // (a sticky toast, a failed print, stays until the cashier taps it)
                if ui.get_toast_sticky() {
                    st.toast_expires_at = None;
                } else if let Some(exp) = st.toast_expires_at {
                    if Instant::now() >= exp {
                        st.toast_expires_at = None;
                        ui.set_toast_message("".into());
                    }
                } else if !ui.get_toast_message().is_empty() {
                    // a toast shown straight from the UI or a background thread: errors wait to be tapped
                    let msg = ui.get_toast_message().to_string();
                    st.toast_expires_at = crate::view::refresh::toast_duration_ms(&msg, ui.get_toast_is_error())
                        .map(|ms| Instant::now() + Duration::from_millis(ms));
                }

                // Surface available remote GitHub update pill when detected
                if let Some(upd) = st.updater_state.get_available() {
                    if ui.get_update_version().as_str() != upd.version.as_str() {
                        ui.set_update_version(upd.version.into());
                    }
                }

                // Update badges ONLY when values actually change (avoids unnecessary repaints)
                let online = st.sync_state.is_online();
                if ui.get_is_online() != online {
                    ui.set_is_online(online);
                }
                let sync_time = st.sync_state.last_ok_text();
                if ui.get_sync_time().as_str() != sync_time {
                    ui.set_sync_time(sync_time.into());
                }
                let pending = st.sync_state.pending_count() as i32;
                if ui.get_pending_sync() != pending {
                    ui.set_pending_sync(pending);
                }
                // Parked (failed) sync events: count + last reason for the sync pill and Sozlamalar > Sinxronizatsiya.
                let failed = st.sync_state.failed_count() as i32;
                let health = ui.global::<SyncHealth>();
                if health.get_failed_count() != failed {
                    health.set_failed_count(failed);
                    let reason = if failed > 0 { st.db.failed_outbox_reason().unwrap_or_default() } else { String::new() };
                    health.set_failed_reason(reason.into());
                }
                if health.get_pending_count() != pending {
                    health.set_pending_count(pending);
                }
                // The server was restored from a backup: the sync worker re-queued the recent events (once per change).
                let resent = st.sync_state.take_restore_resent();
                if resent > 0 {
                    let msg = format!("Server tiklandi: {resent} ta hodisa qayta yuborilmoqda");
                    set_toast(&ui, &mut st, &msg, false);
                }

                // Live two-way catalog refresh when Mobile adds a product, Kirim, or Inventarizatsiya!
                let cur_rev = st.sync_state.catalog_revision();
                // At most once per few seconds (3 kassas sell all day), and the open receipt is NEVER rewritten here:
                // it is only checked, and the cashier is told when a line no longer matches the stock or price.
                if cur_rev != *rev_rc.borrow() && remote_refresh_due(*refresh_rc.borrow(), Instant::now()) {
                    *rev_rc.borrow_mut() = cur_rev;
                    *refresh_rc.borrow_mut() = Some(Instant::now());
                    let is_ombor = ui.global::<Theme>().get_is_ombor();
                    let q = if is_ombor { ui.get_search_text().to_string() } else { String::new() };
                    refresh_products_and_kpis(&ui, &st, &q);
                    refresh_analytics_and_suppliers(&ui, &st);
                    refresh_recent_intakes(&ui, &st);
                    // Kafe: boshqa kassaning stop-listi / menyusi / xomashyo qoldig'i (do'konda refresh_menu inert).
                    ui.global::<CafeState>().invoke_reload_menu();
                    let drift = cart_drift(&st.db, st.active_cart());
                    if drift > 0 && drift != drift_rc.get() {
                        let msg = format!(
                            "Boshqa kassa yoki telefon: savatdagi {drift} ta tovarning qoldig'i yoki narxi o'zgargan. To'lovdan oldin tekshiring"
                        );
                        set_toast(&ui, &mut st, &msg, true);
                    } else if is_ombor {
                        set_toast(&ui, &mut st, "Ombor Mobil/Serverdan yangilandi", false);
                    }
                    drift_rc.set(drift);
                }
                // Tags printed on the label thread: clear the selection once they really went out
                if st.tags_printed.swap(false, Ordering::Relaxed) {
                    st.tag_selection.clear();
                    crate::callbacks::tags::refresh_tags_ui(&ui, &st);
                }
                let printer_ok = st.hw_state.printer_online.load(Ordering::Relaxed);
                if ui.get_printer_online() != printer_ok {
                    ui.set_printer_online(printer_ok);
                }
                let scanner_ok = st.hw_state.scanner_online.load(Ordering::Relaxed);
                if ui.get_scanner_online() != scanner_ok {
                    ui.set_scanner_online(scanner_ok);
                }

                // Auto-lock Ombor mode back to Kassa after 5 minutes of inactivity
                if ui.global::<Theme>().get_is_ombor()
                    && st.last_activity.elapsed() >= Duration::from_secs(300)
                {
                    // Same path as the manual lock: the owner / clerk is signed out, a cashier returns to their till.
                    crate::callbacks::shift::lock_ombor(&ui, &mut st);
                    set_toast(&ui, &mut st, "5 daqiqa faolsizlik: qulflandi", false);
                }
            }
        });
    }

    UiTimers {
        _splash: splash_timer,
        _status: status_timer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn remote_refreshes_are_spaced_out() {
        let t = Instant::now();
        assert!(remote_refresh_due(None, t));
        assert!(!remote_refresh_due(Some(t), t + Duration::from_millis(500)));
        assert!(!remote_refresh_due(Some(t), t + Duration::from_millis(2_900)));
        assert!(remote_refresh_due(Some(t), t + Duration::from_secs(3)));
        // a clock that went backwards must not panic or block refreshes forever
        assert!(!remote_refresh_due(Some(t + Duration::from_secs(10)), t));
    }
}
