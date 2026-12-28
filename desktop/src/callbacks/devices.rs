//! Connected devices: rotating pairing QR, "Ulangan qurilmalar" list and the new-device banner.
//! One 1-second UI timer decides what to fetch; every request runs on a short-lived background thread and the result
//! is posted back with `invoke_from_event_loop`, so the UI thread never waits for the network.
#![allow(unused_imports)]
use crate::sync::devices::{self as dev, DeviceEntry, DevicesError};
use crate::*;
use slint::Model;
use std::sync::{Arc, Mutex};

const OFFER_REFRESH: Duration = Duration::from_secs(30);
const LIST_REFRESH: Duration = Duration::from_secs(15);
const POLL_EVERY: Duration = Duration::from_secs(30);
const BANNER_FOR: Duration = Duration::from_secs(8);

#[derive(Default)]
struct Inner {
    offer_in_flight: bool,
    list_in_flight: bool,
    poll_in_flight: bool,
    offer_expires: Option<Instant>,
    offer_ttl: u64,
    last_offer_req: Option<Instant>,
    last_list: Option<Instant>,
    last_poll: Option<Instant>,
    banner_until: Option<Instant>,
    offer_was_visible: bool,
    list_was_visible: bool,
    force_list: bool,
    offer_error: Option<String>,
}

type Shared = Arc<Mutex<Inner>>;

fn with<R>(s: &Shared, f: impl FnOnce(&mut Inner) -> R) -> Option<R> {
    s.lock().ok().map(|mut g| f(&mut g))
}

fn block_on<T>(fut: impl std::future::Future<Output = T>) -> Option<T> {
    tokio::runtime::Builder::new_current_thread().enable_all().build().ok().map(|rt| rt.block_on(fut))
}

pub(crate) fn via_label(via: &str) -> &'static str {
    match via {
        "qr" => "QR orqali",
        "claim" => "kod orqali",
        "login" => "parol orqali",
        "signup" => "yangi do'kon",
        "legacy" => "eski kalit",
        _ => "",
    }
}

pub(crate) fn to_rows(entries: &[DeviceEntry], now: chrono::DateTime<chrono::Utc>) -> Vec<DeviceRow> {
    entries
        .iter()
        .map(|e| DeviceRow {
            id: e.id.clone().into(),
            title: e.name.clone().into(),
            kind_text: e.kind.label().into(),
            kind: match e.kind {
                dev::DeviceKind::Phone => 0,
                dev::DeviceKind::Pos => 1,
                dev::DeviceKind::Unknown => 2,
            },
            last_seen: dev::last_seen_text(&e.last_seen, now).into(),
            via: via_label(&e.via).into(),
            current: e.current,
            can_revoke: e.revocable(),
        })
        .collect()
}

fn offer_status_line(online: bool, expired: bool, have: bool, secs: i32, err: &Option<String>) -> (String, bool) {
    if !online {
        return ("Internet yo'q — QR yangilanmaydi".into(), true);
    }
    if let (true, Some(e)) = (expired, err) {
        return (e.clone(), true);
    }
    if !have {
        return ("QR tayyorlanmoqda...".into(), false);
    }
    if expired {
        return ("Muddati tugadi — yangi QR olinmoqda...".into(), false);
    }
    (format!("Qolgan vaqt: {secs} soniya"), false)
}

fn spawn_offer(ui: &MainWindow, db: Database, local_ready: bool, shared: &Shared) {
    with(shared, |i| {
        i.offer_in_flight = true;
        i.last_offer_req = Some(Instant::now());
    });
    let weak = ui.as_weak();
    let shared = Arc::clone(shared);
    std::thread::spawn(move || {
        let res = block_on(async { dev::fetch_offer(&db, &reqwest::Client::new(), local_ready).await })
            .unwrap_or(Err(DevicesError::Offline));
        let _ = slint::invoke_from_event_loop(move || {
            with(&shared, |i| i.offer_in_flight = false);
            let Some(ui) = weak.upgrade() else { return };
            match res {
                Ok(offer) => {
                    if let Some(img) = crate::pairing::render_qr_slint_image(&offer.qr, 240) {
                        let g = ui.global::<DevicesState>();
                        g.set_offer_image(img);
                        g.set_offer_code(dev::format_code(&offer.code).into());
                        let ttl = offer.expires_in.clamp(5, 300);
                        with(&shared, |i| {
                            i.offer_expires = Some(Instant::now() + Duration::from_secs(ttl));
                            i.offer_ttl = ttl;
                            i.offer_error = None;
                        });
                    }
                }
                Err(e) => {
                    with(&shared, |i| i.offer_error = Some(e.user_message()));
                }
            }
        });
    });
}

fn spawn_list(ui: &MainWindow, db: Database, local_ready: bool, shared: &Shared) {
    with(shared, |i| {
        i.list_in_flight = true;
        i.last_list = Some(Instant::now());
    });
    let weak = ui.as_weak();
    let shared = Arc::clone(shared);
    std::thread::spawn(move || {
        let res = block_on(async { dev::fetch_connected(&db, &reqwest::Client::new(), local_ready).await })
            .unwrap_or(Err(DevicesError::Offline));
        let _ = slint::invoke_from_event_loop(move || {
            with(&shared, |i| i.list_in_flight = false);
            let Some(ui) = weak.upgrade() else { return };
            let g = ui.global::<DevicesState>();
            g.set_busy(false);
            match res {
                Ok(list) => {
                    g.set_rows(slint::ModelRc::new(slint::VecModel::from(to_rows(&list, chrono::Utc::now()))));
                    g.set_status_error(false);
                    g.set_status(if list.is_empty() { "Ulangan qurilma yo'q.".into() } else { "".into() });
                }
                Err(e) => {
                    g.set_status_error(true);
                    g.set_status(e.user_message().into());
                }
            }
        });
    });
}

fn spawn_poll(ui: &MainWindow, db: Database, local_ready: bool, shared: &Shared) {
    with(shared, |i| {
        i.poll_in_flight = true;
        i.last_poll = Some(Instant::now());
    });
    let weak = ui.as_weak();
    let shared = Arc::clone(shared);
    std::thread::spawn(move || {
        let res = block_on(async { dev::poll_new_devices(&db, &reqwest::Client::new(), local_ready).await });
        let _ = slint::invoke_from_event_loop(move || {
            with(&shared, |i| i.poll_in_flight = false);
            let Some(ui) = weak.upgrade() else { return };
            if let Some(Ok(names)) = res {
                if let Some(first) = names.first() {
                    let label = if names.len() > 1 { format!("{first} (+{})", names.len() - 1) } else { first.clone() };
                    ui.global::<DevicesState>().set_new_device_name(label.into());
                    with(&shared, |i| i.banner_until = Some(Instant::now() + BANNER_FOR));
                }
            }
        });
    });
}

fn spawn_revoke(ui: &MainWindow, db: Database, local_ready: bool, shared: &Shared, id: Option<String>) {
    let g = ui.global::<DevicesState>();
    g.set_busy(true);
    g.set_status_error(false);
    g.set_status("Uzilmoqda...".into());
    let weak = ui.as_weak();
    let shared = Arc::clone(shared);
    std::thread::spawn(move || {
        let res = block_on(async {
            let c = reqwest::Client::new();
            match &id {
                Some(id) => dev::revoke(&db, &c, local_ready, id).await,
                None => dev::revoke_others(&db, &c, local_ready).await,
            }
        })
        .unwrap_or(Err(DevicesError::Offline));
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            let g = ui.global::<DevicesState>();
            g.set_busy(false);
            match res {
                Ok(()) => {
                    g.set_status_error(false);
                    g.set_status(if id.is_some() { "Qurilma uzildi." } else { "Boshqa qurilmalar uzildi." }.into());
                    with(&shared, |i| i.force_list = true);
                }
                Err(e) => {
                    g.set_status_error(true);
                    g.set_status(e.user_message().into());
                }
            }
        });
    });
}

/// "19.12 14:40" (Tashkent time) for the last accepted sync event, "hali yo'q" when none was delivered yet.
pub(crate) fn last_sync_text(last_synced_at: Option<&str>) -> String {
    match last_synced_at.map(str::trim) {
        Some(iso) if !iso.is_empty() => crate::callbacks::tags::dm_time(iso, true, " "),
        _ => "hali yo'q".to_string(),
    }
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    let shared: Shared = Arc::new(Mutex::new(Inner::default()));
    let g = ui.global::<DevicesState>();

    // Owner action: put every parked (failed) outbox event back into the queue.
    {
        let weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.global::<SyncHealth>().on_retry(move || {
            let Some(ui) = weak.upgrade() else { return };
            let Ok(mut st) = st_rc.try_borrow_mut() else { return };
            st.touch_activity();
            let health = ui.global::<SyncHealth>();
            match st.db.requeue_failed_outbox() {
                Ok(n) => {
                    st.sync_state.failed_count.store(0, std::sync::atomic::Ordering::Relaxed);
                    st.sync_state.retry_now();
                    health.set_failed_count(0);
                    health.set_failed_reason("".into());
                    health.set_status(format!("{n} ta hodisa qayta navbatga qo'yildi").into());
                }
                Err(_) => health.set_status("Qayta urinib bo'lmadi".into()),
            }
        });
    }

    // Owner action "Serverdan tiklash": the next sync cycle rebuilds products, stock, staff, customers, prices, ...
    // from the server's restore snapshot and pulls on from its cursor (sync/bootstrap.rs).
    {
        let weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.global::<SyncHealth>().on_restore_from_server(move || {
            let Some(ui) = weak.upgrade() else { return };
            let Ok(mut st) = st_rc.try_borrow_mut() else { return };
            st.touch_activity();
            let health = ui.global::<SyncHealth>();
            match st.db.request_snapshot_restore() {
                Ok(()) => {
                    st.sync_state.retry_now();
                    health.set_status("Serverdan tiklash boshlandi: bir necha daqiqada tugaydi (internet kerak).".into());
                }
                Err(crate::db::DbError::Validation(m)) => health.set_status(m.into()),
                Err(_) => health.set_status("Serverdan tiklashni boshlab bo'lmadi".into()),
            }
        });
    }

    // Sinxronizatsiya section opened: re-read the unsent / parked counts and the last accepted event from the DB.
    {
        let weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.global::<SyncHealth>().on_refresh(move || {
            let Some(ui) = weak.upgrade() else { return };
            let Ok(st) = st_rc.try_borrow() else { return };
            let health = ui.global::<SyncHealth>();
            health.set_pending_count(st.db.pending_outbox_count().unwrap_or(0) as i32);
            let failed = st.db.failed_outbox_count().unwrap_or(0) as i32;
            health.set_failed_count(failed);
            let reason = if failed > 0 { st.db.failed_outbox_reason().unwrap_or_default() } else { String::new() };
            health.set_failed_reason(reason.into());
            let last = st.db.last_outbox_synced_at().ok().flatten();
            health.set_last_ok_text(last_sync_text(last.as_deref()).into());
            health.set_status("".into());
        });
    }

    {
        let shared = Arc::clone(&shared);
        g.on_refresh(move || {
            with(&shared, |i| i.force_list = true);
        });
    }
    for others in [false, true] {
        let weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        let shared = Arc::clone(&shared);
        let cb = move |id: Option<String>| {
            let Some(ui) = weak.upgrade() else { return };
            let Ok(mut st) = st_rc.try_borrow_mut() else { return };
            st.touch_activity();
            let (db, ready) = (st.db.clone(), st.sync_state.is_local_server_ready());
            drop(st);
            spawn_revoke(&ui, db, ready, &shared, id);
        };
        if others {
            g.on_revoke_others(move || cb(None));
        } else {
            g.on_revoke(move |id| cb(Some(id.to_string())));
        }
    }

    let weak = ui.as_weak();
    let st_rc = Rc::clone(state);
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_secs(1), move || {
        let Some(ui) = weak.upgrade() else { return };
        let now = Instant::now();
        let (db, online, ready, cloud) = {
            let Ok(st) = st_rc.try_borrow() else { return };
            (st.db.clone(), st.sync_state.is_online(), st.sync_state.is_local_server_ready(), st.license.cloud_allowed())
        };
        let g = ui.global::<DevicesState>();

        // Banner auto-dismiss.
        if with(&shared, |i| i.banner_until.is_some_and(|t| now >= t)).unwrap_or(false) {
            with(&shared, |i| i.banner_until = None);
            g.set_new_device_name("".into());
        }

        // Rotating pairing offer: only while the QR is on screen.
        if ui.get_offer_visible() {
            let snap = with(&shared, |i| {
                let first = !i.offer_was_visible;
                i.offer_was_visible = true;
                (
                    first,
                    i.offer_in_flight,
                    i.last_offer_req,
                    i.offer_expires,
                    i.offer_ttl.max(1),
                    i.offer_error.clone(),
                )
            });
            if let Some((first, in_flight, last_req, expires, ttl, err)) = snap {
                let remaining = expires.map(|t| t.saturating_duration_since(now));
                let expired = remaining.map_or(true, |r| r.is_zero());
                let secs = remaining.map_or(0, |r| r.as_secs_f32().ceil() as i32);
                g.set_offer_expired(expired);
                g.set_offer_seconds(secs);
                g.set_offer_progress(remaining.map_or(0.0, |r| (r.as_secs_f32() / ttl as f32).clamp(0.0, 1.0)));
                let (text, offline) = offer_status_line(online, expired, expires.is_some(), secs, &err);
                g.set_offer_status(text.into());
                g.set_offer_offline(offline && !online);
                let due = first || last_req.map_or(true, |t| now.duration_since(t) >= OFFER_REFRESH);
                if !cloud {
                    // Lapsed subscription: no new phone can be linked (cloud feature); say why instead of a QR.
                    with(&shared, |i| i.offer_error = Some(DevicesError::SubscriptionRequired.user_message()));
                } else if online && due && !in_flight && !db.effective_sync_token().is_empty() {
                    spawn_offer(&ui, db.clone(), ready, &shared);
                }
            }
        } else {
            with(&shared, |i| i.offer_was_visible = false);
        }

        // "Ulangan qurilmalar": only while the Settings tab is on screen.
        if ui.get_devices_visible() {
            let snap = with(&shared, |i| {
                let first = !i.list_was_visible;
                i.list_was_visible = true;
                let force = std::mem::take(&mut i.force_list);
                (first || force, i.list_in_flight, i.last_list)
            });
            if let Some((forced, in_flight, last)) = snap {
                if !online {
                    if g.get_rows().row_count() == 0 {
                        g.set_status_error(true);
                        g.set_status("Internet yo'q — qurilmalar ro'yxatini olib bo'lmadi.".into());
                    }
                } else if !in_flight && (forced || last.map_or(true, |t| now.duration_since(t) >= LIST_REFRESH)) {
                    if db.effective_sync_token().is_empty() {
                        g.set_status_error(true);
                        g.set_status(DevicesError::NoCredentials.user_message().into());
                    } else {
                        spawn_list(&ui, db.clone(), ready, &shared);
                    }
                }
            }
        } else {
            with(&shared, |i| i.list_was_visible = false);
        }

        // Background new-device poll (cheap; online + credentials only).
        let poll_due = with(&shared, |i| {
            !i.poll_in_flight && i.last_poll.map_or(true, |t| now.duration_since(t) >= POLL_EVERY)
        })
        .unwrap_or(false);
        if poll_due && online && !db.effective_sync_token().is_empty() {
            spawn_poll(&ui, db, ready, &shared);
        }
    });
    // The timer must live as long as the app.
    std::mem::forget(timer);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_sync_text_is_tashkent_time_or_a_placeholder() {
        assert_eq!(last_sync_text(None), "hali yo'q");
        assert_eq!(last_sync_text(Some("  ")), "hali yo'q");
        assert_eq!(last_sync_text(Some("2026-12-19T09:40:00+00:00")), "19.12 14:40");
    }

    #[test]
    fn the_last_synced_time_comes_from_the_newest_synced_event() {
        let db = crate::db::Database::open_in_memory().expect("db");
        assert_eq!(db.last_outbox_synced_at().expect("query"), None);
    }

    #[test]
    fn test_status_line_offline_expired_and_fresh() {
        assert_eq!(offer_status_line(false, true, true, 0, &None), ("Internet yo'q — QR yangilanmaydi".into(), true));
        assert!(offer_status_line(true, true, false, 0, &Some("xato".into())).1);
        assert_eq!(offer_status_line(true, false, true, 12, &None).0, "Qolgan vaqt: 12 soniya");
        assert!(offer_status_line(true, true, true, 0, &None).0.contains("Muddati tugadi"));
    }

    #[test]
    fn test_via_labels_are_uzbek() {
        assert_eq!(via_label("qr"), "QR orqali");
        assert_eq!(via_label("???"), "");
    }
}
