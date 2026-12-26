//! UI callbacks: keyboard. Moved verbatim out of main.rs (no behaviour change).
#![allow(unused_imports)]
use crate::*;

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {


    // 2d. Instant 0ms Built-in Universal POS Touch Keyboard (SendInput) (the Windows keyboard is never used)
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(&state);
        ui.on_open_os_keyboard(move || {
            if let Some(ui) = ui_weak.upgrade() {
                st_rc.borrow_mut().touch_activity();
                let next = !ui.get_keyboard_open();
                ui.set_keyboard_open(next);
                kick_keyboard_guard();
            }
        });
    }

    {
        let st_rc = Rc::clone(&state);
        ui.on_kb_key_char(move |ch| {
            st_rc.borrow_mut().touch_activity();
            send_unicode_text(&ch);
            kick_keyboard_guard();
        });
    }

    {
        let st_rc = Rc::clone(&state);
        ui.on_kb_backspace(move || {
            st_rc.borrow_mut().touch_activity();
            send_backspace();
        });
    }

    {
        let st_rc = Rc::clone(&state);
        ui.on_kb_clear(move || {
            st_rc.borrow_mut().touch_activity();
            send_select_all_and_delete();
        });
    }

    {
        let st_rc = Rc::clone(&state);
        ui.on_kb_enter(move || {
            st_rc.borrow_mut().touch_activity();
            send_enter();
        });
    }
}
