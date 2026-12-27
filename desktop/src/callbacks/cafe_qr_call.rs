//! Mehmon chaqiruvlari (kafe moduli `qr_call`) — kassa tomoni: o'ng yuqoridagi kichik kartalar ("Stol 5: ofitsiant
//! chaqirilmoqda" / "Stol 5: hisob so'ralmoqda") va "OK". Holat `cafe/qr_call.rs` dagi xotiradagi taxtada (sync
//! worker serverdan ~10 s da oladi). Modul o'chiq bo'lsa taxta bo'sh, demak hech narsa ko'rinmaydi.
#![allow(unused_imports)]
use crate::cafe::qr_call::{self, QrCall, KIND_BILL};
use crate::*;
use std::cell::Cell;

/// Kassa ekranida bir vaqtda ko'rsatiladigan kartalar.
const MAX_SHOWN: usize = 3;
/// "N daq oldin" yozuvi shu oraliqda yangilanadi.
const AGE_REFRESH_SECS: i64 = 15;

thread_local! {
    /// (taxta versiyasi, oxirgi chizish vaqti, ko'rsatilgan kartalar soni)
    static SHOWN: Cell<(u64, i64, usize)> = const { Cell::new((0, 0, 0)) };
}

/// "hozirgina" / "3 daq oldin".
pub(crate) fn age_text(created_at: &str, now: i64) -> String {
    let Some(t) = chrono::DateTime::parse_from_rfc3339(created_at.trim()).ok().map(|d| d.timestamp()) else {
        return String::new();
    };
    let mins = (now - t).max(0) / 60;
    if mins == 0 {
        "hozirgina".to_string()
    } else {
        format!("{mins} daq oldin")
    }
}

pub(crate) fn rows(calls: &[QrCall], now: i64) -> (Vec<QrCallRow>, i32) {
    let shown: Vec<QrCallRow> = calls
        .iter()
        .take(MAX_SHOWN)
        .map(|c| QrCallRow {
            id: c.id.clone().into(),
            text: qr_call::call_text(&c.table_label, &c.kind).into(),
            bill: c.kind == KIND_BILL,
            age: age_text(&c.created_at, now).into(),
        })
        .collect();
    let more = calls.len().saturating_sub(MAX_SHOWN) as i32;
    (shown, more)
}

/// 250 ms taymerdan: taxta o'zgarganda (yoki yosh yozuvi eskirganda) kartalarni qayta chizadi; yangi chaqiruvda bir
/// marta ovoz chiqaradi.
pub(crate) fn on_timer_tick(ui: &MainWindow) {
    let now = chrono::Utc::now().timestamp();
    let (seen_version, drawn_at, shown_count) = SHOWN.with(Cell::get);
    let empty_now = shown_count == 0;
    if qr_call::version() == seen_version && (empty_now || now - drawn_at < AGE_REFRESH_SECS) {
        return;
    }
    let calls = qr_call::live_calls();
    let (shown, more) = rows(&calls, now);
    let count = shown.len();
    let g = ui.global::<CafeQrCall>();
    g.set_calls(ModelRc::new(VecModel::from(shown)));
    g.set_more(more);
    SHOWN.with(|s| s.set((qr_call::version(), now, count)));
    if qr_call::take_new_call_alert() && !calls.is_empty() {
        beep();
    }
}

/// Windows tizim ovozi (asinxron, xato bo'lsa jim). Boshqa OT'da hech narsa.
fn beep() {
    #[cfg(windows)]
    {
        use windows::Win32::System::Diagnostics::Debug::MessageBeep;
        use windows::Win32::UI::WindowsAndMessaging::MB_ICONEXCLAMATION;
        // SAFETY: MessageBeep has no pointer arguments; it only queues the system sound.
        let _ = unsafe { MessageBeep(MB_ICONEXCLAMATION) };
    }
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    let ui_weak = ui.as_weak();
    let st_rc = Rc::clone(state);
    ui.global::<CafeQrCall>().on_dismiss(move |id| {
        let Some(ui) = ui_weak.upgrade() else { return };
        qr_call::dismiss(id.as_str());
        if let Ok(mut st) = st_rc.try_borrow_mut() {
            st.touch_activity();
            // ack the call to the server (and so to the other kassas / phones) right away
            st.sync_state.trigger_now();
        }
        on_timer_tick(&ui);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(id: &str, kind: &str) -> QrCall {
        QrCall { id: id.into(), table_label: "5".into(), kind: kind.into(), created_at: "2026-12-27T12:00:00Z".into(), ..Default::default() }
    }

    #[test]
    fn age_texts() {
        let t = chrono::DateTime::parse_from_rfc3339("2026-12-27T12:00:00Z").expect("ts").timestamp();
        assert_eq!(age_text("2026-12-27T12:00:00Z", t + 30), "hozirgina");
        assert_eq!(age_text("2026-12-27T12:00:00Z", t + 185), "3 daq oldin");
        assert_eq!(age_text("bad", t), "");
    }

    #[test]
    fn at_most_three_cards_and_a_more_counter() {
        let t = chrono::DateTime::parse_from_rfc3339("2026-12-27T12:00:00Z").expect("ts").timestamp();
        let calls: Vec<QrCall> = (0..5).map(|i| call(&format!("c{i}"), if i == 1 { KIND_BILL } else { "waiter" })).collect();
        let (shown, more) = rows(&calls, t);
        assert_eq!(shown.len(), 3);
        assert_eq!(more, 2);
        assert_eq!(shown[0].text.as_str(), "Stol 5: ofitsiant chaqirilmoqda");
        assert!(shown[1].bill);
        assert_eq!(shown[1].text.as_str(), "Stol 5: hisob so'ralmoqda");
        let (none, zero) = rows(&[], t);
        assert!(none.is_empty() && zero == 0);
    }
}
