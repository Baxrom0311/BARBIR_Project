//! PIN / activation-code verification, brute-force lockout and secret generation.
#![allow(unused_imports)]
use super::*;
use sha2::{Digest, Sha256};

pub(crate) const PIN_MAX_FAILURES: u32 = 5;
pub(crate) const PIN_LOCK_SECS: u64 = 30;
pub(crate) static PIN_GUARD: std::sync::Mutex<(u32, Option<std::time::Instant>)> = std::sync::Mutex::new((0, None));

/// The guard above is process-wide, so tests that verify PINs take this to avoid locking each other out.
#[cfg(test)]
pub(crate) static PIN_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Random 8-digit activation code (from UUIDv4 entropy).
pub fn generate_activation_code() -> String {
    let n = Uuid::new_v4().as_u128() % 100_000_000;
    format!("{n:08}")
}

/// Cryptographically random 256-bit hex secret (two UUIDv4).
pub fn generate_secret() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// Constant-time byte comparison (no early exit on the first differing byte).
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() ^ b.len()) as u8 as usize;
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= (x ^ y) as usize;
    }
    diff == 0 && a.len() == b.len()
}

const SETTING_OMBOR_PIN: &str = "ombor_pin";
const SETTING_PIN_FAILS: &str = "pin_fail_count";
const SETTING_PIN_LOCK_UNTIL: &str = "pin_lock_until";
/// Failures older than this no longer count (a cashier's typo of this morning is not held against them).
const PIN_FAIL_WINDOW_SECS: i64 = 600;

/// What a PIN attempt is aimed at. Each target has its OWN failure counter: a successful cashier login proves
/// nothing about someone who is guessing the owner's PIN, so it must not wipe that counter.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PinTarget {
    /// The single owner/Ombor PIN (`verify_ombor_pin`).
    Owner,
    /// "Whose PIN is this?" on the lock screen and PIN dialogs (`authenticate_pin`): matches every active person.
    Login,
    /// The shop activation code.
    Shop,
}

impl PinTarget {
    fn fails_key(self) -> &'static str {
        match self {
            PinTarget::Owner => SETTING_PIN_FAILS,
            PinTarget::Login => "pin_fail_count_login",
            PinTarget::Shop => "pin_fail_count_shop",
        }
    }
    fn at_key(self) -> &'static str {
        match self {
            PinTarget::Owner => "pin_fail_at",
            PinTarget::Login => "pin_fail_at_login",
            PinTarget::Shop => "pin_fail_at_shop",
        }
    }
    /// A correct single secret ends the guessing. A correct login only proves that SOME person's PIN was
    /// typed (possibly the guesser's own), so it never clears the counter: failures just age out.
    fn resets_on_success(self) -> bool {
        !matches!(self, PinTarget::Login)
    }
}

// ---------- PIN hashing ----------
// Stored form: `pbkdf2-sha256$<iterations>$<salt hex>$<hash hex>`. A 4-digit PIN has only 10 000 values, so
// no hash makes a stolen database safe; this keeps the PIN from being readable (screen, DB viewer, backups)
// and makes guessing it cost real work. On-screen guessing is stopped by the persisted lockout.
const PIN_HASH_SCHEME: &str = "pbkdf2-sha256";
const PIN_HASH_ITERATIONS: u32 = 100_000;
const PIN_HASH_MAX_ITERATIONS: u32 = 5_000_000;

/// PBKDF2-HMAC-SHA256 with a single 32-byte output block.
fn pbkdf2_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut key = [0u8; 64];
    if password.len() > key.len() {
        key[..32].copy_from_slice(&Sha256::digest(password));
    } else {
        key[..password.len()].copy_from_slice(password);
    }
    let inner = Sha256::new_with_prefix(key.map(|b| b ^ 0x36));
    let outer = Sha256::new_with_prefix(key.map(|b| b ^ 0x5c));
    let hmac = |head: &[u8], tail: &[u8]| -> [u8; 32] {
        let mut i = inner.clone();
        i.update(head);
        i.update(tail);
        let mut o = outer.clone();
        o.update(i.finalize());
        o.finalize().into()
    };
    let mut u = hmac(salt, &1u32.to_be_bytes());
    let mut out = u;
    for _ in 1..iterations {
        u = hmac(&u, &[]);
        out.iter_mut().zip(u).for_each(|(o, b)| *o ^= b);
    }
    out
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    if s.is_empty() || s.len() % 2 != 0 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

pub(super) fn hash_pin(pin: &str) -> String {
    let salt = Uuid::new_v4().into_bytes();
    let hash = pbkdf2_sha256(pin.as_bytes(), &salt, PIN_HASH_ITERATIONS);
    format!("{PIN_HASH_SCHEME}${PIN_HASH_ITERATIONS}${}${}", to_hex(&salt), to_hex(&hash))
}

/// `false` for an unset, malformed or non-hashed stored value.
pub(super) fn pin_matches_hash(stored: &str, pin: &str) -> bool {
    let mut parts = stored.split('$');
    let (Some(PIN_HASH_SCHEME), Some(iterations), Some(salt), Some(hash), None) =
        (parts.next(), parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let Some(iterations) = iterations.parse::<u32>().ok().filter(|n| (1..=PIN_HASH_MAX_ITERATIONS).contains(n)) else {
        return false;
    };
    let (Some(salt), Some(hash)) = (from_hex(salt), from_hex(hash)) else {
        return false;
    };
    constant_time_eq(&pbkdf2_sha256(pin.as_bytes(), &salt, iterations), &hash)
}

/// One-time upgrade of a PIN that an older build stored as plain text. Idempotent.
pub(super) fn migrate_plaintext_pin(conn: &Connection) -> DbResult<()> {
    let stored: String = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", params![SETTING_OMBOR_PIN], |r| r.get(0))
        .optional()?
        .unwrap_or_default();
    if stored.is_empty() || stored.starts_with(&format!("{PIN_HASH_SCHEME}$")) {
        return Ok(());
    }
    // Overwrite the freed bytes and fold the WAL back, so the old plain text does not linger in the files.
    conn.execute_batch("PRAGMA secure_delete = ON;")?;
    conn.execute(
        "UPDATE settings SET value = ?2 WHERE key = ?1",
        params![SETTING_OMBOR_PIN, hash_pin(stored.trim())],
    )?;
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA secure_delete = OFF;")?;
    Ok(())
}

impl Database {
    /// Stores a new 4-digit PIN (app unlock and Ombor share it) as a salted hash.
    pub fn set_ombor_pin(&self, pin: &str) -> DbResult<()> {
        let pin = crate::validation::validate_pin(pin)?;
        if self.pin_taken_by_staff(&pin, super::staff::OWNER_STAFF_ID)? {
            return Err(DbError::Validation("Bu PIN boshqa xodimda band, boshqa PIN tanlang".into()));
        }
        self.set_setting(SETTING_OMBOR_PIN, &hash_pin(&pin))?;
        self.sync_owner_staff()
    }

    /// The settings form: an empty "new PIN" field keeps the current PIN. Returns whether it changed.
    pub fn change_ombor_pin(&self, new_pin: &str) -> DbResult<bool> {
        if new_pin.trim().is_empty() {
            return Ok(false);
        }
        self.set_ombor_pin(new_pin)?;
        self.set_setting("pin_configured", "true")?;
        Ok(true)
    }

    pub fn has_ombor_pin(&self) -> bool {
        self.get_setting(SETTING_OMBOR_PIN).ok().flatten().is_some_and(|v| !v.is_empty())
    }

    fn stored_pin_state(&self) -> (u32, i64) {
        let num = |k: &str| self.get_setting(k).ok().flatten().and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(0);
        (num(SETTING_PIN_FAILS).max(0) as u32, num(SETTING_PIN_LOCK_UNTIL))
    }

    /// Records one PIN/activation attempt. The failure counter and lock deadline are ALSO stored in the
    /// database, so restarting the app does not give an attacker a fresh set of tries.
    pub(super) fn note_pin_attempt(&self, target: PinTarget, ok: bool) {
        let mut guard = PIN_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        if ok {
            if target.resets_on_success() {
                *guard = (0, None);
                let _ = self.set_setting(target.fails_key(), "0");
                let _ = self.set_setting(SETTING_PIN_LOCK_UNTIL, "0");
            }
            return;
        }
        let now = chrono::Utc::now().timestamp();
        let mut fails = self.stored_target_fails(target, now) + 1;
        let mut until_unix = 0;
        if fails >= PIN_MAX_FAILURES {
            fails = 0;
            guard.1 = Some(std::time::Instant::now() + std::time::Duration::from_secs(PIN_LOCK_SECS));
            until_unix = now + PIN_LOCK_SECS as i64;
        }
        guard.0 = fails;
        let _ = self.set_setting(target.fails_key(), &fails.to_string());
        let _ = self.set_setting(target.at_key(), &now.to_string());
        if until_unix > 0 {
            let _ = self.set_setting(SETTING_PIN_LOCK_UNTIL, &until_unix.to_string());
        }
    }

    /// Failures of one target within the last [`PIN_FAIL_WINDOW_SECS`] (older ones have aged out).
    fn stored_target_fails(&self, target: PinTarget, now: i64) -> u32 {
        let num = |k: &str| self.get_setting(k).ok().flatten().and_then(|v| v.trim().parse::<i64>().ok());
        let fails = num(target.fails_key()).unwrap_or(0).max(0) as u32;
        match num(target.at_key()) {
            Some(at) if now - at > PIN_FAIL_WINDOW_SECS => 0,
            _ => fails,
        }
    }

    /// Checks the shop activation code (constant time, same brute-force lockout window as the PIN).
    pub fn verify_shop_password(&self, candidate: &str) -> DbResult<bool> {
        if self.pin_lock_remaining_secs() > 0 {
            return Ok(false);
        }
        let expected = self.get_setting("shop_password")?.unwrap_or_default();
        let ok = !expected.is_empty() && constant_time_eq(expected.as_bytes(), candidate.trim().as_bytes());
        self.note_pin_attempt(PinTarget::Shop, ok);
        Ok(ok)
    }

    /// Recovering a forgotten PIN on an ALREADY activated shop needs the owner's phone number as well as the
    /// activation code (a cashier may find one of them, rarely both). First activation, or a shop without a stored
    /// owner phone, has nothing to compare and passes.
    pub fn owner_phone_matches(&self, phone: &str) -> bool {
        let activated = self.get_setting("shop_activated").ok().flatten().as_deref() == Some("true");
        let digits = |s: &str| s.chars().filter(char::is_ascii_digit).collect::<String>();
        let stored = digits(&self.get_setting("owner_phone").ok().flatten().unwrap_or_default());
        !activated || stored.is_empty() || stored == digits(phone)
    }

    /// Seconds left of the PIN brute-force lockout (0 = not locked). Survives an app restart.
    pub fn pin_lock_remaining_secs(&self) -> u64 {
        let mem = {
            let guard = PIN_GUARD.lock().unwrap_or_else(|e| e.into_inner());
            match guard.1 {
                Some(until) => until
                    .checked_duration_since(std::time::Instant::now())
                    .map(|d| d.as_secs() + 1)
                    .unwrap_or(0),
                None => 0,
            }
        };
        let (_, until_unix) = self.stored_pin_state();
        let stored = (until_unix - chrono::Utc::now().timestamp()).clamp(0, PIN_LOCK_SECS as i64 * 2) as u64;
        mem.max(stored)
    }

    /// Verifies the PIN in constant time with a brute-force lockout (5 failures -> 30s lock).
    /// An unset PIN never matches.
    pub fn verify_ombor_pin(&self, pin: &str) -> DbResult<bool> {
        if self.pin_lock_remaining_secs() > 0 {
            return Ok(false);
        }
        let stored = self.get_setting(SETTING_OMBOR_PIN)?.unwrap_or_default();
        let ok = pin_matches_hash(&stored, pin);
        self.note_pin_attempt(PinTarget::Owner, ok);
        Ok(ok)
    }
}

#[cfg(test)]
mod pin_tests {
    use super::*;

    #[test]
    fn pbkdf2_matches_published_vectors() {
        for (n, want) in [
            (1, "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"),
            (2, "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43"),
            (4096, "c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a"),
        ] {
            assert_eq!(to_hex(&pbkdf2_sha256(b"password", b"salt", n)), want, "iterations={n}");
        }
    }

    #[test]
    fn hash_is_salted_and_malformed_values_never_match() {
        let (a, b) = (hash_pin("4821"), hash_pin("4821"));
        assert_ne!(a, b, "same PIN, different salt");
        assert!(a.starts_with("pbkdf2-sha256$100000$"));
        assert!(pin_matches_hash(&a, "4821") && pin_matches_hash(&b, "4821"));
        assert!(!pin_matches_hash(&a, "4822") && !pin_matches_hash(&a, ""));
        for bad in [
            "",
            "4821",
            "pbkdf2-sha256$0$00$00",
            "pbkdf2-sha256$x$00$00",
            "pbkdf2-sha256$1$zz$00",
            "pbkdf2-sha256$99999999$00$00",
            "pbkdf2-sha256$1$00$00$00",
        ] {
            assert!(!pin_matches_hash(bad, "4821"), "{bad}");
        }
    }

    #[test]
    fn set_change_and_empty_keeps_current() {
        let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let db = Database::open_in_memory().unwrap();
        *PIN_GUARD.lock().unwrap() = (0, None);
        assert!(!db.has_ombor_pin());
        db.set_ombor_pin("4821").unwrap();
        assert!(db.has_ombor_pin());
        assert!(db.get_setting("ombor_pin").unwrap().unwrap().starts_with("pbkdf2-sha256$"));
        assert!(db.verify_ombor_pin("4821").unwrap());
        assert!(db.change_ombor_pin("1357").unwrap());
        assert!(!db.verify_ombor_pin("4821").unwrap());
        assert!(db.verify_ombor_pin("1357").unwrap());
        // empty keeps the current PIN; malformed input is refused and also leaves it in place
        for empty in ["", "  "] {
            assert!(!db.change_ombor_pin(empty).unwrap());
        }
        for bad in ["12", "12345", "abcd"] {
            assert!(db.change_ombor_pin(bad).is_err(), "{bad:?}");
        }
        assert!(db.verify_ombor_pin("1357").unwrap());
    }

    #[test]
    fn plaintext_pin_is_migrated_when_the_database_is_opened() {
        let _serial = PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = std::env::temp_dir().join(format!("baribiz-pin-{}", Uuid::new_v4().simple()));
        let path = dir.join("t.db");
        Database::open(&path).unwrap().set_setting("ombor_pin", "7410").unwrap();

        let db = Database::open(&path).unwrap();
        let stored = db.get_setting("ombor_pin").unwrap().unwrap();
        assert!(stored.starts_with("pbkdf2-sha256$"), "{stored}");
        *PIN_GUARD.lock().unwrap() = (0, None);
        assert!(db.verify_ombor_pin("7410").unwrap());
        drop(db);
        // idempotent: a second start does not hash the hash
        let db = Database::open(&path).unwrap();
        assert_eq!(db.get_setting("ombor_pin").unwrap().unwrap(), stored);
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }
}
