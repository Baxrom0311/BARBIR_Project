//! Keeps the license state fresh: evaluates the stored token, talks to the server, updates the gate.
use super::client::{self, ClientError};
use super::{guard, state, LicenseState};
use crate::db::Database;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub(crate) struct Snapshot {
    pub(crate) state: LicenseState,
    pub(crate) busy: bool,
    /// Last user-facing message (activation result, network problem, ...).
    pub(crate) message: String,
    pub(crate) checked: bool,
}

#[derive(Clone)]
pub(crate) struct LicenseHandle {
    db: Database,
    inner: Arc<Mutex<Snapshot>>,
}

fn now_unix() -> i64 {
    chrono::Utc::now().timestamp()
}

impl LicenseHandle {
    pub(crate) fn new(db: Database) -> Self {
        // Until the first evaluation (fingerprint collection) finishes, selling is not allowed.
        super::set_sales_allowed(false);
        Self {
            db,
            inner: Arc::new(Mutex::new(Snapshot {
                state: LicenseState::Unregistered,
                busy: false,
                message: String::new(),
                checked: false,
            })),
        }
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        self.inner.lock().map(|s| s.clone()).unwrap_or(Snapshot {
            state: LicenseState::Invalid("lock"),
            busy: false,
            message: String::new(),
            checked: true,
        })
    }

    /// Cloud features (AI assistant, linking new phones) need a live subscription. Before the first evaluation
    /// this answers true: the server gates these features too (402 `subscription_required`), so a startup race
    /// never shows a wrong refusal. Syncing sales never asks this.
    pub(crate) fn cloud_allowed(&self) -> bool {
        let s = self.snapshot();
        !s.checked || s.state.allows_cloud()
    }

    /// Tests only: pretend the background evaluation produced `state` (the real one needs a signed token).
    #[cfg(test)]
    pub(crate) fn force_state_for_test(&self, state: LicenseState) {
        if let Ok(mut s) = self.inner.lock() {
            s.state = state;
            s.checked = true;
        }
    }

    fn set_message(&self, msg: impl Into<String>) {
        if let Ok(mut s) = self.inner.lock() {
            s.message = msg.into();
        }
    }

    fn set_busy(&self, busy: bool) {
        if let Ok(mut s) = self.inner.lock() {
            s.busy = busy;
        }
    }

    /// Re-evaluates the stored token (no network) and updates the global sales gate.
    pub(crate) fn evaluate_now(&self) -> LicenseState {
        let fp = super::fingerprint::collect();
        let real_now = now_unix();
        let st = super::current_state(&self.db);
        if !matches!(st, LicenseState::ClockTampered) {
            // advance the high-water mark (including the server's issue time)
            let (token, g) = super::load(&self.db, &fp);
            let (now, _) = guard::effective_now(&g, real_now);
            let mut mark = real_now.max(now);
            if let Some(t) = token.as_deref() {
                if let Ok(c) = state::verify_token(&super::public_key_b64(), t) {
                    mark = mark.max(c.issued_at);
                }
            }
            super::persist_guard(&self.db, mark, &fp);
            super::data_anchor::ensure_initialised(&self.db, &fp, mark);
        }
        super::set_sales_allowed(st.allows_sales());
        if let Ok(mut s) = self.inner.lock() {
            s.state = st.clone();
            s.checked = true;
        }
        st
    }

    async fn contact(&self, path: &str, key: Option<&str>) -> Result<(), ClientError> {
        let fp = super::fingerprint::collect();
        let device_id = self.db.get_setting("device_id").ok().flatten().unwrap_or_default();
        let reply = client::call(path, key, &device_id, &fp).await?;
        let st_real = now_unix();
        // Re-read on every trial/activate/refresh so a rotated shop token reaches the sync worker and the QR. A kassa
        // the owner linked to their account (device onboarding) keeps that shop: the license reply would point back
        // at this machine's own trial shop.
        if !self.db.shop_bound_to_account() {
            self.db.store_shop_credentials(reply.shop_id.as_deref(), reply.sync_token.as_deref());
        }
        if let Some(token) = reply.token.as_deref() {
            // never store a token we could not verify ourselves
            let claims = state::verify_token(&super::public_key_b64(), token)
                .map_err(|e| ClientError::Network(format!("server token rejected: {e}")))?;
            super::persist_token(&self.db, token);
            if let Some(profile) = &claims.profile {
                if let Err(e) = crate::profile::ShopProfile::apply_json(&self.db, &profile.to_string()) {
                    tracing::warn!(error = %e, "serverdan kelgan do'kon profili qo'llanmadi");
                }
            }
            if let Some(k) = key {
                let _ = self.db.set_setting(super::SETTING_KEY, k);
            }
            // a successful server contact repairs a tampered/stale clock guard using the server's time
            let mark = st_real.max(reply.server_time).max(claims.issued_at);
            super::persist_guard(&self.db, mark, &fp);
            // `issued_at` is signed, so it also clears a lock caused by future-dated records
            super::data_anchor::server_verified(&self.db, &fp, claims.issued_at);
        } else if reply.status == "trial_expired" {
            // The server says the trial is over although we may hold no token: remember that.
            super::persist_guard(&self.db, st_real.max(reply.server_time), &fp);
        }
        Ok(())
    }

    /// Manual activation from the UI.
    pub(crate) async fn activate(&self, key: &str) -> Result<(), String> {
        if key.trim().len() < 8 {
            return Err("Litsenziya kalitini kiriting (BARI-XXXX-XXXX-XXXX-XXXX).".into());
        }
        self.set_busy(true);
        let res = self.contact("activate", Some(key.trim())).await;
        self.set_busy(false);
        match res {
            Ok(()) => {
                let st = self.evaluate_now();
                if st.allows_cloud() {
                    self.set_message("Litsenziya faollashtirildi. Rahmat!");
                    Ok(())
                } else {
                    Err("Token qabul qilinmadi. Qayta urinib ko'ring.".into())
                }
            }
            Err(e) => {
                let msg = e.user_message();
                self.set_message(msg.clone());
                Err(msg)
            }
        }
    }

    /// One automatic server sync (trial start / refresh). Returns how long to wait before the next one.
    pub(crate) async fn auto_sync(&self) -> Duration {
        self.evaluate_now();
        let stored_key = self.db.get_setting(super::SETTING_KEY).ok().flatten().filter(|k| !k.is_empty());
        // A stored key means this PC was activated: refresh (never adds a device). Otherwise (re)join the trial.
        let (path, key): (&str, Option<String>) = match stored_key {
            Some(k) => ("refresh", Some(k)),
            None => ("trial", None),
        };
        let result = self.contact(path, key.as_deref()).await;
        match result {
            Ok(()) => {
                self.evaluate_now();
                self.set_message("");
                Duration::from_secs(12 * 3600)
            }
            Err(e) => {
                self.set_message(e.user_message());
                self.evaluate_now();
                match e {
                    ClientError::Network(_) => Duration::from_secs(60),
                    ClientError::Server { .. } => Duration::from_secs(10 * 60),
                }
            }
        }
    }
}

/// Background loop: evaluate every 30s, hit the server when due.
pub(crate) fn spawn(handle: LicenseHandle) {
    tokio::spawn(async move {
        let mut next_sync = Instant::now();
        loop {
            if Instant::now() >= next_sync {
                let wait = handle.auto_sync().await;
                next_sync = Instant::now() + wait;
            } else if handle.evaluate_now() == LicenseState::ClockTampered {
                // Only the server can clear this: do not make a shop wait for the 12h refresh.
                next_sync = next_sync.min(Instant::now() + Duration::from_secs(60));
            }
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });
}
