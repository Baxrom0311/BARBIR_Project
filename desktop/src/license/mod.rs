//! 15-day trial + paid license.
//!
//! The *server* owns the trial clock (keyed by a hashed hardware fingerprint), so reinstalling or wiping
//! the local database never restarts it. This module only holds a signed token, verifies it offline with
//! the embedded Ed25519 public key, and decides what the POS is allowed to do.
pub(crate) mod client;
pub(crate) mod data_anchor;
pub(crate) mod fingerprint;
pub(crate) mod guard;
pub(crate) mod manager;
mod registry;
pub(crate) mod state;

#[cfg(test)]
mod tests;

pub(crate) use state::LicenseState;

use std::sync::atomic::{AtomicBool, Ordering};

// Public half of the license signing key (private half lives only on the server: LICENSE_SIGNING_KEY).
// Stored masked and integrity-checked so it is not a single greppable base64 string.
const KEY_MASKED: [u8; 32] = [0x30, 0xd0, 0xe4, 0x05, 0xca, 0x5a, 0x04, 0x50, 0xce, 0xf8, 0xc7, 0xe5, 0xd2, 0x10, 0xc0, 0x7d, 0x0f, 0x96, 0x5b, 0x15, 0xc4, 0x56, 0x06, 0x48, 0x1b, 0x6f, 0x51, 0x0d, 0xa1, 0x01, 0x94, 0xeb];
const KEY_MASK: [u8; 32] = [0xcf, 0x0a, 0x46, 0xef, 0xa9, 0xe9, 0x9c, 0x7c, 0x46, 0xce, 0x91, 0x2a, 0x1f, 0x2c, 0xb2, 0xa8, 0xf1, 0x4e, 0x4b, 0xac, 0xbf, 0x16, 0xc4, 0x1b, 0xdc, 0x22, 0x3e, 0x04, 0x65, 0xc5, 0xc6, 0xfa];
const KEY_SHA256: &str = "13e52f395dcfe7eae483fc4f7b451f9770df16f8184e4933539559ed78683810";

/// License server (not the user-editable sync URL, so a hijacked setting cannot redirect activation).
pub(crate) const LICENSE_SERVER: &str = "https://pos.baribiz.uz";

pub(crate) const SETTING_TOKEN: &str = "license_token";
pub(crate) const SETTING_GUARD: &str = "license_guard";
pub(crate) const SETTING_KEY: &str = "license_key";

/// Why a sale was refused. Only anti-piracy states block (see `LicenseState::allows_sales`): an expired
/// subscription never does.
pub(crate) const SALES_BLOCKED_MSG: &str =
    "Bu kompyuter uchun litsenziya tasdiqlanmadi (internetga ulaning va soatni tekshiring). Savdo vaqtincha bloklangan.";

/// A cloud feature (AI assistant, linking a new phone) refused because the subscription lapsed.
pub(crate) const CLOUD_LIMITED_MSG: &str =
    "Obuna muddati tugagan: bu bulut xizmati cheklangan. Savdo davom etadi.";

static SALES_ALLOWED: AtomicBool = AtomicBool::new(true);

/// Cheap process-wide gate re-checked at several independent points (UI callback and DB layer).
pub(crate) fn sales_allowed() -> bool {
    SALES_ALLOWED.load(Ordering::Relaxed)
}

pub(crate) fn set_sales_allowed(v: bool) {
    SALES_ALLOWED.store(v, Ordering::Relaxed);
}

/// Server URL / public key can be overridden ONLY in debug builds (for local end-to-end tests).
pub(crate) fn server_url() -> String {
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var("BARIBIZ_LICENSE_URL") {
        if !v.trim().is_empty() {
            return v.trim().trim_end_matches('/').to_string();
        }
    }
    LICENSE_SERVER.to_string()
}

pub(crate) fn public_key_b64() -> String {
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var("BARIBIZ_LICENSE_PUBKEY") {
        if !v.trim().is_empty() {
            return v.trim().to_string();
        }
    }
    use base64::Engine;
    use sha2::{Digest, Sha256};
    let mut key = [0u8; 32];
    for i in 0..32 {
        key[i] = KEY_MASKED[i] ^ KEY_MASK[i];
    }
    // Integrity check: a patched key makes every token invalid (empty key never verifies).
    if guard::hex(&Sha256::digest(key)) != KEY_SHA256 {
        return String::new();
    }
    base64::engine::general_purpose::STANDARD.encode(key)
}

// ---------- persistence: database + mirror file (+ registry on Windows), so wiping one resets nothing ----------
use crate::db::Database;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();
const MIRROR_FILE: &str = "license.dat";

pub(crate) fn set_data_dir(dir: PathBuf) {
    let _ = DATA_DIR.set(dir);
}

fn mirror_read() -> (Option<String>, Option<String>) {
    let Some(dir) = DATA_DIR.get() else { return (None, None) };
    let Ok(text) = std::fs::read_to_string(dir.join(MIRROR_FILE)) else { return (None, None) };
    let mut token = None;
    let mut guard = None;
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("t=") {
            token = Some(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("g=") {
            guard = Some(v.trim().to_string());
        }
    }
    (token, guard)
}

fn mirror_write(token: Option<&str>, guard_value: Option<&str>) {
    let Some(dir) = DATA_DIR.get() else { return };
    let (old_t, old_g) = mirror_read();
    let t = token.map(str::to_string).or(old_t).unwrap_or_default();
    let g = guard_value.map(str::to_string).or(old_g).unwrap_or_default();
    // Temp file + fsync + rename: a power cut can never leave a torn `license.dat` (which reads as "clock tampered").
    let _ = crate::fsutil::atomic_write(&dir.join(MIRROR_FILE), format!("t={t}\ng={g}\n").as_bytes());
}

/// Token + clock guard from all stores. Deleting one store never helps: the others still hold the state,
/// and the guards are combined (a bad checksum in the database or the mirror = tampered).
pub(crate) fn load(db: &Database, fp: &BTreeMap<String, String>) -> (Option<String>, guard::Guard) {
    let db_token = db.get_setting(SETTING_TOKEN).ok().flatten().filter(|t| !t.trim().is_empty());
    let db_guard = db.get_setting(SETTING_GUARD).ok().flatten();
    let (file_token, file_guard) = mirror_read();
    let token = db_token.or(file_token.filter(|t| !t.is_empty()));
    let g1 = guard::decode(db_guard.as_deref(), fp);
    let g2 = guard::decode(file_guard.as_deref(), fp);
    use guard::Guard::*;
    let merged = match (g1, g2) {
        (Tampered, _) | (_, Tampered) => Tampered,
        (Valid(a), Valid(b)) => Valid(a.max(b)),
        (Valid(a), Empty) | (Empty, Valid(a)) => Valid(a),
        (Empty, Empty) => Empty,
    };
    // The registry copy can only raise the mark: an unreadable or foreign value is ignored.
    let merged = match (merged, guard::decode(registry::read().as_deref(), fp)) {
        (Valid(a), Valid(b)) => Valid(a.max(b)),
        (Empty, Valid(b)) => Valid(b),
        (g, _) => g,
    };
    (token, merged)
}

pub(crate) fn persist_token(db: &Database, token: &str) {
    let _ = db.set_setting(SETTING_TOKEN, token);
    mirror_write(Some(token), None);
}

pub(crate) fn persist_guard(db: &Database, mark: i64, fp: &BTreeMap<String, String>) {
    let enc = guard::encode(mark, fp);
    let _ = db.set_setting(SETTING_GUARD, &enc);
    mirror_write(None, Some(&enc));
    registry::write(mark, &enc);
}

/// `(effective_now, clock_tampered)` from the stored guard AND the business data in the database.
pub(crate) fn clock_verdict(db: &Database, fp: &BTreeMap<String, String>, g: &guard::Guard, real_now: i64) -> (i64, bool) {
    let (now, tampered) = guard::effective_now(g, real_now);
    if tampered {
        return (now, true);
    }
    let guard_mark = match g {
        guard::Guard::Valid(m) => Some(*m),
        _ => None,
    };
    // `now` is deliberately not raised to the data floor: persisting it would shrink the 48h tolerance
    // to the guard's 10 minutes and lock out a shop with a slightly wrong clock.
    let behind = data_anchor::floor(db, fp, guard_mark)
        .is_some_and(|floor| real_now.saturating_add(data_anchor::TOLERANCE_SECS) < floor);
    (now, behind)
}

/// Full, side-effect-free license check used at independent checkpoints (checkout, cart add, ...).
/// It does NOT read the cached `sales_allowed` flag, so flipping that flag alone cannot unlock selling.
pub(crate) fn current_state(db: &Database) -> LicenseState {
    let fp = fingerprint::collect();
    let (token, g) = load(db, &fp);
    let (now, tampered) = clock_verdict(db, &fp, &g, chrono::Utc::now().timestamp());
    if tampered {
        return LicenseState::ClockTampered;
    }
    let key = public_key_b64();
    if key.is_empty() {
        return LicenseState::Invalid("integrity");
    }
    if fp.len() < state::MIN_FP_MATCH && token.is_some() {
        return LicenseState::Invalid("fingerprint unavailable");
    }
    state::evaluate(token.as_deref(), &key, &fp, now)
}

/// Hashed fingerprint components as JSON (for the `X-Device-Fingerprint` header on sync requests).
pub(crate) fn fingerprint_header() -> String {
    serde_json::to_string(&*fingerprint::collect()).unwrap_or_default()
}

/// Raw stored token (for the `X-License-Token` header on sync requests).
pub(crate) fn stored_token(db: &Database) -> String {
    let fp = fingerprint::collect();
    load(db, &fp).0.unwrap_or_default()
}
