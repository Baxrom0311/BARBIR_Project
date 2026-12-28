//! Ombor -> AI yordamchi: sends the owner's question to the server, shows the reply and lets the owner confirm
//! or dismiss each proposed action. The request runs on its own thread; a timer on the UI thread picks up the
//! result, so the screen never freezes and no UI object crosses threads.

use crate::assistant::{self, Action, AssistantError, Reply};
use crate::*;
use std::sync::{Arc, Mutex};

type Slot = Arc<Mutex<Option<Result<Reply, AssistantError>>>>;

/// What the card says when the confirmed action did not go through.
pub(crate) fn action_failure_text(reason: &str) -> String {
    let short: String = reason.trim().chars().take(160).collect();
    format!("Bajarilmadi: {short}. Qayta urinib ko'ring yoki bekor qiling.")
}

/// Where a failed action goes back in the list (its old place, or the end if the list got shorter).
pub(crate) fn reinsert_position(old_pos: usize, len: usize) -> usize {
    old_pos.min(len)
}

#[cfg(test)]
mod failure_tests {
    use super::*;

    #[test]
    fn a_failed_action_keeps_its_place_and_says_why() {
        assert_eq!(reinsert_position(2, 5), 2);
        assert_eq!(reinsert_position(4, 1), 1);
        assert_eq!(reinsert_position(0, 0), 0);
        let t = action_failure_text("  Tovar topilmadi ");
        assert!(t.starts_with("Bajarilmadi: Tovar topilmadi."));
        assert!(t.contains("Qayta urinib"));
        assert!(action_failure_text(&"x".repeat(500)).len() < 260);
    }
}

pub(crate) fn refresh(ui: &MainWindow, st: &AppState) {
    let rows: Vec<ChatRow> = st
        .assistant_history
        .iter()
        .map(|(role, text)| ChatRow { mine: role == "user", text: text.clone().into() })
        .collect();
    ui.set_assistant_messages(slint::ModelRc::new(slint::VecModel::from(rows)));
    let acts: Vec<AssistantActionRow> = st
        .assistant_actions
        .iter()
        .map(|a| {
            let preview = assistant::describe_action(&st.db, a);
            let lines: Vec<KvRow> = preview
                .lines
                .iter()
                .map(|(l, v, k)| KvRow { label: l.as_str().into(), value: v.as_str().into(), kind: *k })
                .collect();
            AssistantActionRow {
                id: a.id.clone().into(),
                summary: a.summary.clone().into(),
                title: preview.title.into(),
                lines: slint::ModelRc::new(slint::VecModel::from(lines)),
                note: preview.note.into(),
            }
        })
        .collect();
    ui.set_assistant_actions(slint::ModelRc::new(slint::VecModel::from(acts)));
}

/// Fills the journal card ("Amallar jurnali") with the newest 50 entries.
pub(crate) fn refresh_log(ui: &MainWindow, st: &AppState) {
    let rows: Vec<AssistantLogRow> = st
        .db
        .list_assistant_log(50)
        .unwrap_or_default()
        .into_iter()
        .map(|e| AssistantLogRow {
            time: crate::callbacks::tags::dm_time(&e.created_at, true, " ").into(),
            who: e.actor.into(),
            summary: e.summary.into(),
            detail: e.detail.into(),
            outcome: match e.outcome.as_str() {
                "done" => 0,
                "dismissed" => 1,
                _ => 2,
            },
        })
        .collect();
    ui.set_assistant_log(slint::ModelRc::new(slint::VecModel::from(rows)));
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_assistant_open_log(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let st = st_rc.borrow();
            refresh_log(&ui, &st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_assistant_send(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let question = ui.get_assistant_draft().trim().to_string();
            if question.is_empty() || ui.get_assistant_busy() {
                return;
            }
            let (db, local_ready, history) = {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                if st.ombor_owner().is_none() {
                    return;
                }
                // Cloud feature: a lapsed subscription stops the assistant (selling is unaffected).
                if !st.license.cloud_allowed() {
                    ui.set_assistant_error(crate::license::CLOUD_LIMITED_MSG.into());
                    return;
                }
                st.assistant_history.push(("user".into(), question.clone()));
                st.assistant_actions.clear();
                refresh(&ui, &st);
                (st.db.clone(), st.sync_state.is_local_server_ready(), st.assistant_history.clone())
            };
            ui.set_assistant_draft("".into());
            ui.set_assistant_error("".into());
            ui.set_assistant_busy(true);
            let slot: Slot = Arc::new(Mutex::new(None));
            let slot_bg = Arc::clone(&slot);
            std::thread::spawn(move || {
                let result = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    Ok(rt) => rt.block_on(async {
                        let client = reqwest::Client::new();
                        assistant::ask(&db, &client, local_ready, &history).await
                    }),
                    Err(_) => Err(AssistantError::Offline),
                };
                if let Ok(mut g) = slot_bg.lock() {
                    *g = Some(result);
                }
            });
            // Poll on the UI thread until the worker has left its result.
            let timer = Rc::new(slint::Timer::default());
            let timer_keep = Rc::clone(&timer);
            let (ui_weak2, st_rc2) = (ui.as_weak(), Rc::clone(&st_rc));
            timer.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(250), move || {
                let taken = slot.lock().ok().and_then(|mut g| g.take());
                let Some(result) = taken else { return };
                timer_keep.stop();
                let Some(ui) = ui_weak2.upgrade() else { return };
                ui.set_assistant_busy(false);
                let mut st = st_rc2.borrow_mut();
                match result {
                    Ok(reply) => {
                        let text = if reply.text.trim().is_empty() { "(javob bo'sh)".to_string() } else { reply.text };
                        st.assistant_history.push(("assistant".into(), text));
                        st.assistant_actions = reply.actions;
                    }
                    Err(e) => ui.set_assistant_error(e.user_message().into()),
                }
                refresh(&ui, &st);
            });
            std::mem::forget(timer);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_assistant_confirm(move |id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.touch_activity();
            let Some(owner) = st.ombor_owner() else { return };
            let Some(pos) = st.assistant_actions.iter().position(|a| a.id == id.as_str()) else { return };
            let action: Action = st.assistant_actions.remove(pos);
            let applied = assistant::apply_action(&st.db, &action, &owner.full_name);
            let _ = match &applied {
                Ok(done) => st.db.log_assistant_action(&owner.full_name, &action.tool, &action.summary, "done", done),
                Err(e) => st.db.log_assistant_action(&owner.full_name, &action.tool, &action.summary, "failed", e),
            };
            match applied {
                Ok(done) => {
                    ui.set_assistant_error("".into());
                    ui.set_assistant_failed_id("".into());
                    ui.set_assistant_failed_text("".into());
                    st.assistant_history.push(("assistant".into(), format!("Bajarildi: {done}")));
                    refresh_log(&ui, &st);
                    refresh_products_and_kpis(&ui, &st, "");
                }
                Err(e) => {
                    // The card stays, with the reason inside it and a retry: the owner never has to ask the AI again.
                    ui.set_assistant_error("".into());
                    ui.set_assistant_failed_text(action_failure_text(&e).into());
                    ui.set_assistant_failed_id(action.id.clone().into());
                    let at = reinsert_position(pos, st.assistant_actions.len());
                    st.assistant_actions.insert(at, action);
                }
            }
            refresh(&ui, &st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_assistant_dismiss(move |id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            if let Some(a) = st.assistant_actions.iter().find(|a| a.id == id.as_str()) {
                let who = st.ombor_owner().map(|o| o.full_name).unwrap_or_default();
                let _ = st.db.log_assistant_action(&who, &a.tool, &a.summary, "dismissed", "");
            }
            st.assistant_actions.retain(|a| a.id != id.as_str());
            refresh(&ui, &st);
        });
    }
    {
        let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
        ui.on_assistant_clear(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = st_rc.borrow_mut();
            st.assistant_history.clear();
            st.assistant_actions.clear();
            ui.set_assistant_error("".into());
            refresh(&ui, &st);
        });
    }
}
