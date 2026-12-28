//! UI callbacks and status rendering for the trial / license dialog.
#![allow(unused_imports)]
use crate::license::manager::{LicenseHandle, Snapshot};
use crate::license::LicenseState;
use crate::*;
use std::sync::atomic::{AtomicBool, Ordering};

static AUTO_OPENED: AtomicBool = AtomicBool::new(false);

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    {
        let st_rc = Rc::clone(state);
        let ui_weak = ui.as_weak();
        ui.on_license_activate(move |key| {
            let handle = st_rc.borrow().license.clone();
            st_rc.borrow_mut().touch_activity();
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_license_message("".into());
            }
            run_blocking(move |rt| {
                let _ = rt.block_on(handle.activate(key.as_str()));
            });
        });
    }
    {
        let st_rc = Rc::clone(state);
        ui.on_license_retry(move || {
            let handle = st_rc.borrow().license.clone();
            run_blocking(move |rt| {
                rt.block_on(async {
                    let _ = handle.auto_sync().await;
                });
            });
        });
    }
}

/// Network work happens on a short-lived thread so the UI never freezes.
fn run_blocking(job: impl FnOnce(&tokio::runtime::Runtime) + Send + 'static) {
    std::thread::spawn(move || {
        if let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
            job(&rt);
        }
    });
}

struct View {
    badge: String,
    warn: bool,
    blocking: bool,
    title: &'static str,
    status: String,
    /// Persistent non-blocking strip (expired subscription); empty = hidden.
    banner: &'static str,
}

fn describe(snap: &Snapshot) -> View {
    let v = |badge: String, warn: bool, blocking: bool, title: &'static str, status: String| View {
        badge,
        warn,
        blocking,
        title,
        status,
        banner: if snap.state.is_lapsed() { crate::license::state::LAPSED_BANNER } else { "" },
    };
    match &snap.state {
        LicenseState::Trial { days_left } => v(
            format!("Sinov: {days_left} kun"),
            *days_left <= 3,
            false,
            "Sinov muddati",
            format!("Dastur sinov rejimida: {days_left} kun qoldi. Doimiy ishlatish uchun litsenziya kalitini kiriting."),
        ),
        LicenseState::Licensed { days_left, customer } => v(
            if *days_left <= 30 { format!("Litsenziya: {days_left} kun") } else { String::new() },
            *days_left <= 7,
            false,
            "Litsenziya faol",
            format!("{customer} — litsenziya amal qiladi, {days_left} kun qoldi."),
        ),
        LicenseState::Grace { days_left, .. } => v(
            format!("Internet kerak ({days_left} kun)"),
            true,
            false,
            "Litsenziyani yangilang",
            format!("Litsenziyani yangilash uchun internetga ulaning. Aks holda {days_left} kundan keyin bulut xizmatlari cheklanadi (savdo davom etadi)."),
        ),
        // Billing policy: expiry is never blocking. Selling, refunds, shifts, X/Z reports and syncing sales go on;
        // only cloud features (AI assistant, pairing new phones) stop until the subscription is renewed.
        LicenseState::TrialExpired => v(
            "Sinov tugadi".into(),
            true,
            false,
            "Sinov muddati tugadi",
            "Bepul sinov tugadi. Savdo, qaytarish, smena va hisobotlar ishlashda davom etadi. Bulut xizmatlari (AI yordamchi, yangi telefon ulash) uchun litsenziya kalitini kiriting.".into(),
        ),
        LicenseState::Expired { .. } => v(
            "Obuna tugadi".into(),
            true,
            false,
            "Obuna muddati tugadi",
            "Obuna muddati tugagan. Savdo, qaytarish, smena va hisobotlar ishlashda davom etadi, sotuvlar serverga yuboriladi. Bulut xizmatlari cheklangan: yangi kalit kiriting yoki sotuvchi bilan bog'laning.".into(),
        ),
        LicenseState::Unregistered => v(
            "Sinov tekshirilmoqda".into(),
            false,
            true,
            "Sinov ro'yxatdan o'tmoqda",
            "Sinov muddati serverda ro'yxatga olinmoqda. Birinchi ishga tushirishda internet kerak.".into(),
        ),
        LicenseState::Invalid(_) => v(
            "Litsenziya kerak".into(),
            true,
            true,
            "Litsenziya topilmadi",
            "Bu kompyuter uchun litsenziya topilmadi. Kalitni kiriting yoki internetga ulaning.".into(),
        ),
        LicenseState::ClockTampered => v(
            "Soat xato".into(),
            true,
            true,
            "Kompyuter soati noto'g'ri",
            "Kompyuter soati orqaga surilgan. To'g'ri vaqtni o'rnating va internetga ulaning.".into(),
        ),
    }
}

/// Called from the 250ms status timer. Only touches properties that actually changed.
pub(crate) fn refresh_ui(ui: &MainWindow, handle: &LicenseHandle) {
    let snap = handle.snapshot();
    if !snap.checked {
        return;
    }
    let view = describe(&snap);
    if ui.get_license_badge() != view.badge.as_str() {
        ui.set_license_badge(view.badge.clone().into());
    }
    if ui.get_license_badge_warn() != view.warn {
        ui.set_license_badge_warn(view.warn);
    }
    if ui.get_license_blocking() != view.blocking {
        ui.set_license_blocking(view.blocking);
    }
    if ui.get_license_lapsed_banner() != view.banner {
        ui.set_license_lapsed_banner(view.banner.into());
    }
    if ui.get_license_busy() != snap.busy {
        ui.set_license_busy(snap.busy);
    }
    if ui.get_license_title() != view.title {
        ui.set_license_title(view.title.into());
    }
    let status = view.status;
    if ui.get_license_status() != status.as_str() {
        ui.set_license_status(status.into());
    }
    if ui.get_license_message() != snap.message.as_str() {
        ui.set_license_message(snap.message.clone().into());
    }
    if ui.get_license_device().is_empty() {
        let fp = crate::license::fingerprint::collect();
        let short: String = fp
            .get("machine_guid")
            .or_else(|| fp.values().next())
            .map(|h| h.chars().take(10).collect())
            .unwrap_or_default();
        ui.set_license_device(format!("Qurilma: {short}  •  Savol bo'lsa sotuvchiga shu kodni ayting").into());
    }
    // Blocking states pop the dialog once after login; the cashier can still close it to reach reports.
    if view.blocking && ui.get_is_authenticated() && !AUTO_OPENED.swap(true, Ordering::Relaxed) {
        ui.set_license_modal_open(true);
    }
    if !view.blocking {
        AUTO_OPENED.store(false, Ordering::Relaxed);
        if snap.state.allows_sales() && ui.get_license_modal_open() && snap.message.starts_with("Litsenziya faollashtirildi") {
            ui.set_license_modal_open(false);
            ui.set_license_key_input("".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(state: LicenseState) -> Snapshot {
        Snapshot { state, busy: false, message: String::new(), checked: true }
    }

    #[test]
    fn expired_subscription_is_a_banner_not_a_block() {
        for st in [LicenseState::TrialExpired, LicenseState::Expired { customer: "x".into() }] {
            let v = describe(&snap(st.clone()));
            assert!(!v.blocking, "{st:?} must not block");
            assert!(v.warn);
            assert_eq!(v.banner, crate::license::state::LAPSED_BANNER);
            assert!(v.status.contains("Savdo"), "{st:?}: {}", v.status);
        }
    }

    #[test]
    fn healthy_states_show_no_banner_and_anti_piracy_states_still_block() {
        for st in [
            LicenseState::Trial { days_left: 5 },
            LicenseState::Licensed { days_left: 100, customer: "x".into() },
            LicenseState::Grace { days_left: 3, customer: "x".into() },
        ] {
            let v = describe(&snap(st.clone()));
            assert!(!v.blocking && v.banner.is_empty(), "{st:?}");
        }
        for st in [LicenseState::Unregistered, LicenseState::Invalid("other computer"), LicenseState::ClockTampered] {
            let v = describe(&snap(st.clone()));
            assert!(v.blocking, "{st:?} must still block");
            assert!(v.banner.is_empty());
        }
    }
}
