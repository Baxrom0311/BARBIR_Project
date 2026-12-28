//! First-run onboarding screen (auth stage 3): QR + 6-character code, countdown, automatic polling, Demo rejim and
//! Usta rejimi. The protocol and the state machine are in `device_onboarding.rs`; this file only wires them to the UI.
//!
//! A 1-second UI timer asks the [`Flow`] what to do. Every request runs on a short-lived background thread and posts
//! its result back with `invoke_from_event_loop`; the steps that need the app state (switching to the PIN setup)
//! are finished by the timer itself, on the UI thread. The UI thread never waits for the network.
#![allow(unused_imports)]
use crate::db::remote::SETTING_DEMO_MODE;
use crate::device_onboarding::{self as onb, Flow, OnboardError, Outcome, PollStatus, Step};
use crate::*;
use std::sync::{Arc, Mutex};

const ONBOARD_STAGE: i32 = 3;
/// How long "Kassa ulandi!" stays on screen before the PIN setup opens.
const APPROVED_PAUSE: Duration = Duration::from_millis(2500);

#[derive(Default)]
struct Inner {
    flow: Flow,
    /// Approved and stored: open the PIN setup at this moment (store name for the toast).
    finish_at: Option<(Instant, String)>,
    /// Demo data loaded: switch to the PIN setup on the next tick.
    demo_ready: bool,
}

type Shared = Arc<Mutex<Inner>>;

fn with<R>(s: &Shared, f: impl FnOnce(&mut Inner) -> R) -> Option<R> {
    s.lock().ok().map(|mut g| f(&mut g))
}

fn block_on<T>(fut: impl std::future::Future<Output = T>) -> Option<T> {
    tokio::runtime::Builder::new_current_thread().enable_all().build().ok().map(|rt| rt.block_on(fut))
}

/// Device id (UUID v7 from the settings) and a name the owner recognises on the website.
fn device_identity(db: &Database) -> (String, String) {
    let id = db.get_setting("device_id").ok().flatten().unwrap_or_default();
    let host = std::env::var("COMPUTERNAME").unwrap_or_default();
    let host = host.trim();
    let name = if host.is_empty() { "Kassa".to_string() } else { format!("Kassa ({host})") };
    (id, name)
}

fn set_status(ui: &MainWindow, text: &str, error: bool) {
    let g = ui.global::<OnboardState>();
    g.set_status(text.into());
    g.set_status_error(error);
}

fn spawn_request(ui: &MainWindow, db: Database, shared: &Shared) {
    let weak = ui.as_weak();
    let shared = Arc::clone(shared);
    std::thread::spawn(move || {
        let (device_id, device_name) = device_identity(&db);
        let fp = crate::license::fingerprint::collect();
        let base = crate::license::server_url();
        let res = block_on(onb::request_code(&base, &device_id, &device_name, &fp)).unwrap_or(Err(OnboardError::Network));
        let _ = slint::invoke_from_event_loop(move || {
            let now = Instant::now();
            let Some(ui) = weak.upgrade() else { return };
            let g = ui.global::<OnboardState>();
            match res {
                Ok(reply) => {
                    with(&shared, |i| i.flow.on_code(now, &reply));
                    if let Some(img) = crate::pairing::render_qr_slint_image(&reply.verification_url_complete, 240) {
                        g.set_qr(img);
                    }
                    g.set_code(onb::format_user_code(&reply.user_code).into());
                    g.set_url(onb::display_url(&reply.verification_url).into());
                    g.set_countdown(onb::countdown_text(reply.expires_in).into());
                    g.set_progress(1.0);
                    g.set_have_code(true);
                    set_status(
                        &ui,
                        "Telefon kamerasini QR kodga qarating. Tasdiqlaganingizdan keyin kassa o'zi davom etadi.",
                        false,
                    );
                }
                Err(e) => {
                    with(&shared, |i| i.flow.on_code_error(now));
                    g.set_have_code(false);
                    set_status(&ui, &e.user_message(), true);
                }
            }
        });
    });
}

fn spawn_poll(ui: &MainWindow, db: Database, shared: &Shared, device_code: String, generation: u64) {
    let weak = ui.as_weak();
    let shared = Arc::clone(shared);
    std::thread::spawn(move || {
        let (device_id, _) = device_identity(&db);
        let fp = crate::license::fingerprint::collect();
        let base = crate::license::server_url();
        let res = block_on(onb::poll(&base, &device_code, &device_id, &fp)).unwrap_or(Err(OnboardError::Network));
        // The credentials are stored right here (database only, no UI), so an approval is never lost.
        let stored: Option<Result<String, String>> = match &res {
            Ok(PollStatus::Approved(a)) => Some(onb::apply_approval(&db, a).map(|_| a.store_name.clone())),
            _ => None,
        };
        let _ = slint::invoke_from_event_loop(move || {
            let now = Instant::now();
            let Some(ui) = weak.upgrade() else { return };
            let g = ui.global::<OnboardState>();
            let status = match res {
                Ok(s) => s,
                Err(e) => {
                    with(&shared, |i| i.flow.on_poll_error(now, generation));
                    set_status(&ui, &e.user_message(), true);
                    return;
                }
            };
            let outcome = with(&shared, |i| i.flow.on_poll(now, generation, status)).flatten();
            match (outcome, stored) {
                (Some(Outcome::Approved(_)), Some(Ok(store))) => {
                    g.set_approved(true);
                    g.set_approved_store(store.clone().into());
                    set_status(&ui, "Tasdiqlandi!", false);
                    with(&shared, |i| i.finish_at = Some((now + APPROVED_PAUSE, store)));
                }
                (Some(Outcome::Approved(_)), _) => {
                    // Could not store the credentials: start over with a new code (nothing half-saved is used).
                    with(&shared, |i| i.flow = Flow::new());
                    g.set_have_code(false);
                    set_status(&ui, "Ma'lumotni saqlab bo'lmadi. Yangi kod olinmoqda...", true);
                }
                (Some(Outcome::Denied), _) => {
                    g.set_have_code(false);
                    set_status(&ui, "Egasi rad etdi. Yangi kod olinmoqda...", true);
                }
                (Some(Outcome::Expired), _) => {
                    g.set_have_code(false);
                    set_status(&ui, "Kod muddati tugadi. Yangi kod olinmoqda...", false);
                }
                (None, _) => {}
            }
        });
    });
}

/// Leaves the onboarding screen for the owner's PIN setup (auth stage 1), like a successful activation does.
fn open_pin_setup(ui: &MainWindow, st: &mut AppState, toast: &str) {
    remove_activation_code_file(&st.data_dir);
    ui.set_activation_code_hint("".into());
    load_settings_into_ui(ui, &st.db);
    refresh_shift_and_receipts(ui, st);
    refresh_products_and_kpis(ui, st, "");
    refresh_analytics_and_suppliers(ui, st);
    refresh_recent_intakes(ui, st);
    refresh_nasiya_customers(ui, st);
    st.auth_pin_buffer.clear();
    st.auth_pin_first.clear();
    ui.set_auth_pin_length(0);
    ui.set_auth_pin_confirm_step(false);
    ui.set_login_error("".into());
    ui.set_keyboard_open(false);
    st.sync_state.retry_now();
    ui.set_auth_stage(1);
    set_toast(ui, st, toast, false);
}

fn spawn_demo(ui: &MainWindow, db: Database, data_dir: std::path::PathBuf, shared: &Shared) {
    let g = ui.global::<OnboardState>();
    g.set_demo_busy(true);
    set_status(ui, "Demo ma'lumotlar yuklanmoqda...", false);
    let weak = ui.as_weak();
    let shared = Arc::clone(shared);
    std::thread::spawn(move || {
        // Demo first, so the sync worker never sends a single demo record.
        let res = db
            .set_setting(SETTING_DEMO_MODE, "true")
            .map_err(|e| e.to_string())
            .and_then(|_| db.seed_demo_shop(Some(&data_dir.join("backups"))).map_err(|e| e.to_string()));
        match &res {
            Ok(summary) => {
                // The random demo PINs are shown once, in a file the owner deletes: never in the log.
                let pins: Vec<&str> = summary.lines().skip(1).collect();
                if !pins.is_empty() {
                    let note = format!(
                        "Demo xodimlar PIN-kodlari (o'qib bo'lgach bu faylni o'chiring):\r\n{}\r\n",
                        pins.join("\r\n")
                    );
                    let _ = crate::fsutil::atomic_write(&data_dir.join("demo_pins.txt"), note.as_bytes());
                }
                let _ = db.set_setting("store_name", "Demo do'kon");
                let _ = db.set_setting("shop_activated", "true");
                let _ = db.set_setting("auth_logged_in", "true");
            }
            Err(_) => {
                let _ = db.set_setting(SETTING_DEMO_MODE, "false");
            }
        }
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            let g = ui.global::<OnboardState>();
            g.set_demo_busy(false);
            match res {
                Ok(_) => {
                    with(&shared, |i| i.demo_ready = true);
                }
                Err(e) => {
                    g.set_demo_confirm(false);
                    set_status(&ui, &format!("Demo ma'lumotlarni yuklab bo'lmadi: {e}"), true);
                }
            }
        });
    });
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    let shared: Shared = Arc::new(Mutex::new(Inner::default()));
    let g = ui.global::<OnboardState>();

    {
        let weak = ui.as_weak();
        let shared = Arc::clone(&shared);
        g.on_renew(move || {
            let Some(ui) = weak.upgrade() else { return };
            with(&shared, |i| i.flow.renew());
            ui.global::<OnboardState>().set_have_code(false);
            set_status(&ui, "Yangi kod olinmoqda...", false);
        });
    }
    {
        let weak = ui.as_weak();
        g.on_use_activation_code(move || {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_login_error(
                "Internetsiz faollashtirish: do'kon egasining ismi, telefon raqami va o'rnatishda berilgan aktivatsiya kodini kiriting."
                    .into(),
            );
            ui.set_auth_stage(0);
        });
    }
    {
        let weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        let shared = Arc::clone(&shared);
        g.on_start_demo(move || {
            let Some(ui) = weak.upgrade() else { return };
            if ui.global::<OnboardState>().get_demo_busy() {
                return;
            }
            let Ok(st) = st_rc.try_borrow() else { return };
            let (db, dir) = (st.db.clone(), st.data_dir.clone());
            drop(st);
            spawn_demo(&ui, db, dir, &shared);
        });
    }

    let weak = ui.as_weak();
    let st_rc = Rc::clone(state);
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_secs(1), move || {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_is_authenticated() || ui.get_auth_stage() != ONBOARD_STAGE || ui.get_splash_visible() {
            return;
        }
        let now = Instant::now();
        let g = ui.global::<OnboardState>();

        // Approved (credentials already stored) or demo loaded: continue to the owner's PIN setup. The app state is
        // borrowed BEFORE the flag is taken, so a busy tick only postpones the switch.
        let due = with(&shared, |i| i.demo_ready || i.finish_at.as_ref().is_some_and(|(at, _)| now >= *at)).unwrap_or(false);
        if due {
            let Ok(mut st) = st_rc.try_borrow_mut() else { return };
            let finish = with(&shared, |i| {
                let ready = i.finish_at.as_ref().is_some_and(|(at, _)| now >= *at);
                if ready {
                    i.finish_at.take().map(|(_, store)| store)
                } else {
                    None
                }
            })
            .flatten();
            let demo = with(&shared, |i| std::mem::take(&mut i.demo_ready)).unwrap_or(false);
            if let Some(store) = finish {
                let shown = if store.trim().is_empty() { "do'kon".to_string() } else { store };
                open_pin_setup(&ui, &mut st, &format!("Kassa «{shown}» do'koniga ulandi. Endi shaxsiy PIN-kod yarating."));
            } else if demo {
                g.set_demo_mode(true);
                g.set_demo_confirm(false);
                open_pin_setup(
                    &ui,
                    &mut st,
                    "Demo rejim yoqildi: sinov ma'lumotlari. Demo xodimlar PIN-kodlari demo_pins.txt faylida.",
                );
            }
            return;
        }

        // The database handle first: once the flow hands out a step, that request must really be sent.
        let db = match st_rc.try_borrow() {
            Ok(st) => st.db.clone(),
            Err(_) => return,
        };
        let step = with(&shared, |i| {
            match i.flow.remaining(now) {
                Some((secs, frac)) => {
                    g.set_countdown(onb::countdown_text(secs).into());
                    g.set_progress(frac);
                }
                None => {
                    if g.get_have_code() && !g.get_approved() {
                        g.set_have_code(false);
                    }
                }
            }
            i.flow.step(now)
        })
        .unwrap_or(Step::Idle);
        match step {
            Step::Idle => {}
            Step::RequestCode => spawn_request(&ui, db, &shared),
            Step::Poll { device_code, generation } => spawn_poll(&ui, db, &shared, device_code, generation),
        }
    });
    // The timer must live as long as the app.
    std::mem::forget(timer);
}
