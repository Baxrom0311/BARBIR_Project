use super::fingerprint::{clean_value, hash, hash_all};
use super::guard::{decode, effective_now, encode, Guard};
use super::state::{evaluate, fingerprint_matches, verify_token, Claims, LicenseState};
use base64::Engine;
use ed25519_dalek::{Signer, SigningKey};
use std::collections::BTreeMap;

const DAY: i64 = 86_400;

fn keys(seed: u8) -> (SigningKey, String) {
    let sk = SigningKey::from_bytes(&[seed; 32]);
    let pk = base64::engine::general_purpose::STANDARD.encode(sk.verifying_key().to_bytes());
    (sk, pk)
}

fn fp(a: &str, b: &str, c: &str) -> BTreeMap<String, String> {
    hash_all(vec![("machine_guid", a.into()), ("bios", b.into()), ("disk", c.into())])
}

fn sign(sk: &SigningKey, c: &Claims) -> String {
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let payload = serde_json::to_vec(c).unwrap();
    let sig = sk.sign(&payload);
    format!("{}.{}", b64.encode(&payload), b64.encode(sig.to_bytes()))
}

fn claims(kind: &str, f: &BTreeMap<String, String>, iat: i64, valid: i64, refresh: i64, grace: i64) -> Claims {
    Claims {
        version: 1,
        kind: kind.into(),
        key: "BARI-TEST".into(),
        customer: "Do'kon".into(),
        device_id: "d".into(),
        fingerprint: f.clone(),
        issued_at: iat,
        valid_until: valid,
        refresh_by: refresh,
        grace_until: grace,
        profile: None,
    }
}

#[test]
fn trial_counts_down_then_expires() {
    let (sk, pk) = keys(1);
    let f = fp("guid-1111", "bios-1111", "disk-1111");
    let t = sign(&sk, &claims("trial", &f, 1000, 1000 + 15 * DAY, 1000 + 15 * DAY, 1000 + 15 * DAY));
    assert_eq!(evaluate(Some(&t), &pk, &f, 1000), LicenseState::Trial { days_left: 15 });
    assert_eq!(evaluate(Some(&t), &pk, &f, 1000 + 14 * DAY + 5), LicenseState::Trial { days_left: 1 });
    assert_eq!(evaluate(Some(&t), &pk, &f, 1000 + 15 * DAY), LicenseState::TrialExpired);
    // billing policy: an expired trial keeps selling; only cloud features stop
    let after = evaluate(Some(&t), &pk, &f, 1000 + 16 * DAY);
    assert!(after.allows_sales());
    assert!(!after.allows_cloud());
    assert!(after.is_lapsed());
}

#[test]
fn missing_forged_or_foreign_tokens_are_rejected() {
    let (sk, pk) = keys(1);
    let (evil, _) = keys(2);
    let f = fp("guid-1111", "bios-1111", "disk-1111");
    assert_eq!(evaluate(None, &pk, &f, 0), LicenseState::Unregistered);
    assert!(!LicenseState::Unregistered.allows_sales());

    let good = sign(&sk, &claims("trial", &f, 0, 10 * DAY, 10 * DAY, 10 * DAY));
    // signed by a different key
    let forged = sign(&evil, &claims("trial", &f, 0, 999 * DAY, 999 * DAY, 999 * DAY));
    assert!(matches!(evaluate(Some(&forged), &pk, &f, 1), LicenseState::Invalid(_)));
    // payload swapped but old signature kept
    let sig = good.split_once('.').unwrap().1;
    let new_payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(serde_json::to_vec(&claims("trial", &f, 0, 999 * DAY, 999 * DAY, 999 * DAY)).unwrap());
    assert!(matches!(evaluate(Some(&format!("{new_payload}.{sig}")), &pk, &f, 1), LicenseState::Invalid(_)));
    assert!(matches!(evaluate(Some("garbage"), &pk, &f, 1), LicenseState::Invalid(_)));
}

#[test]
fn token_copied_to_another_computer_is_invalid() {
    let (sk, pk) = keys(1);
    let mine = fp("guid-1111", "bios-1111", "disk-1111");
    let other = fp("guid-9999", "bios-9999", "disk-9999");
    let t = sign(&sk, &claims("license", &mine, 0, 300 * DAY, 7 * DAY, 14 * DAY));
    assert!(evaluate(Some(&t), &pk, &mine, 1).allows_sales());
    assert_eq!(evaluate(Some(&t), &pk, &other, 1), LicenseState::Invalid("other computer"));
}

#[test]
fn replacing_one_component_keeps_the_license() {
    let (sk, pk) = keys(1);
    let before = fp("guid-1111", "bios-1111", "disk-1111");
    let after = fp("guid-1111", "bios-1111", "disk-NEW-2222");
    let t = sign(&sk, &claims("license", &before, 0, 300 * DAY, 7 * DAY, 14 * DAY));
    assert!(evaluate(Some(&t), &pk, &after, 1).allows_sales());
    assert!(fingerprint_matches(&before, &after));
    let two_changed = fp("guid-1111", "bios-NEW", "disk-NEW-2222");
    assert!(!fingerprint_matches(&before, &two_changed));
}

#[test]
fn license_refresh_grace_and_expiry() {
    let (sk, pk) = keys(1);
    let f = fp("guid-1111", "bios-1111", "disk-1111");
    let t = sign(&sk, &claims("license", &f, 0, 100 * DAY, 7 * DAY, 14 * DAY));
    assert!(matches!(evaluate(Some(&t), &pk, &f, 3 * DAY), LicenseState::Licensed { .. }));
    // offline past the refresh window: grace
    assert!(matches!(evaluate(Some(&t), &pk, &f, 8 * DAY), LicenseState::Grace { .. }));
    assert!(evaluate(Some(&t), &pk, &f, 8 * DAY).allows_sales());
    // grace over without contacting the server: expired, but the kassa keeps selling (cloud features stop)
    assert!(matches!(evaluate(Some(&t), &pk, &f, 15 * DAY), LicenseState::Expired { .. }));
    assert!(evaluate(Some(&t), &pk, &f, 15 * DAY).allows_sales());
    assert!(!evaluate(Some(&t), &pk, &f, 15 * DAY).allows_cloud());
    // license end
    let ends = sign(&sk, &claims("license", &f, 0, 5 * DAY, 5 * DAY, 5 * DAY));
    assert!(matches!(evaluate(Some(&ends), &pk, &f, 6 * DAY), LicenseState::Expired { .. }));
}

/// Billing policy (docs/legal/oferta-billing-draft.md section 4): expiry never blocks selling; only the
/// anti-piracy states do. This table is the single place that documents exactly what still blocks.
#[test]
fn only_anti_piracy_states_block_selling() {
    let c = || "Do'kon".to_string();
    let table: Vec<(LicenseState, bool, bool, bool)> = vec![
        // state, sells, cloud, lapsed banner
        (LicenseState::Trial { days_left: 3 }, true, true, false),
        (LicenseState::Licensed { days_left: 90, customer: c() }, true, true, false),
        (LicenseState::Grace { days_left: 2, customer: c() }, true, true, false),
        (LicenseState::TrialExpired, true, false, true),
        (LicenseState::Expired { customer: c() }, true, false, true),
        // anti-piracy: never registered, forged / copied token, clock rolled back
        (LicenseState::Unregistered, false, false, false),
        (LicenseState::Invalid("other computer"), false, false, false),
        (LicenseState::Invalid("bad signature"), false, false, false),
        (LicenseState::ClockTampered, false, false, false),
    ];
    for (st, sells, cloud, lapsed) in table {
        assert_eq!(st.allows_sales(), sells, "allows_sales {st:?}");
        assert_eq!(st.allows_cloud(), cloud, "allows_cloud {st:?}");
        assert_eq!(st.is_lapsed(), lapsed, "is_lapsed {st:?}");
    }
}

/// A token copied to another computer stays invalid even after it expired (expiry must not become a way
/// around the device binding).
#[test]
fn expired_token_on_another_computer_is_still_invalid() {
    let (sk, pk) = keys(1);
    let mine = fp("guid-1111", "bios-1111", "disk-1111");
    let other = fp("guid-9999", "bios-9999", "disk-9999");
    let t = sign(&sk, &claims("license", &mine, 0, 5 * DAY, 5 * DAY, 5 * DAY));
    assert!(evaluate(Some(&t), &pk, &mine, 30 * DAY).allows_sales());
    assert!(!evaluate(Some(&t), &pk, &other, 30 * DAY).allows_sales());
}

#[test]
fn clock_rollback_cannot_extend_the_trial() {
    let f = fp("guid-1111", "bios-1111", "disk-1111");
    let stored = encode(100 * DAY, &f);
    let g = decode(Some(&stored), &f);
    // user sets the clock back 30 days
    let (now, tampered) = effective_now(&g, 70 * DAY);
    assert!(tampered);
    assert_eq!(now, 100 * DAY);
    // small NTP drift is fine
    let (_, tampered) = effective_now(&g, 100 * DAY - 120);
    assert!(!tampered);
    // normal forward time
    let (now, tampered) = effective_now(&g, 101 * DAY);
    assert!(!tampered && now == 101 * DAY);
}

#[test]
fn edited_or_copied_guard_is_detected() {
    let f = fp("guid-1111", "bios-1111", "disk-1111");
    let other = fp("guid-9999", "bios-9999", "disk-9999");
    let stored = encode(100 * DAY, &f);
    // hand-edited number
    let edited = stored.replacen("8640000", "1", 1);
    assert!(matches!(decode(Some(&edited), &f), Guard::Tampered));
    // copied from another PC
    assert!(matches!(decode(Some(&stored), &other), Guard::Tampered));
    assert!(matches!(decode(Some("nonsense"), &f), Guard::Tampered));
    assert!(matches!(decode(None, &f), Guard::Empty));
    assert!(matches!(decode(Some(&stored), &f), Guard::Valid(_)));
}

#[test]
fn fingerprint_hashes_hide_values_and_skip_junk() {
    assert!(clean_value("To Be Filled By O.E.M.").is_none());
    assert!(clean_value("00000000-0000-0000-0000-000000000000").is_none());
    assert!(clean_value("abc").is_none());
    let map = hash_all(vec![("bios", "To be filled by O.E.M.".into()), ("machine_guid", "ABCD-1234".into())]);
    assert_eq!(map.len(), 1);
    let h = &map["machine_guid"];
    assert_eq!(h.len(), 64);
    assert!(!h.contains("abcd"));
    // case/whitespace insensitive, field-salted
    assert_eq!(*h, hash("machine_guid", "abcd-1234"));
    assert_ne!(hash("bios", "abcd-1234"), hash("machine_guid", "abcd-1234"));
}

#[test]
fn production_public_key_parses() {
    // Guards against a typo in the embedded key (would lock every customer out).
    let c = claims("trial", &BTreeMap::new(), 0, 1, 1, 1);
    let (sk, _) = keys(5);
    let t = sign(&sk, &c);
    assert!(verify_token(&super::public_key_b64(), &t).is_err());
    let err = verify_token(&super::public_key_b64(), &t).unwrap_err();
    assert_eq!(err, "bad signature", "embedded key must be a valid 32-byte Ed25519 key");
    // the masked key must decode to exactly the key whose SHA-256 is pinned in the binary
    assert!(!super::public_key_b64().is_empty(), "masked key failed its integrity check");
}

#[test]
fn state_survives_wiping_either_store_and_detects_tampering() {
    use super::guard::Guard;
    let dir = std::env::temp_dir().join(format!("baribiz-lic-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    super::set_data_dir(dir.clone());
    let f = fp("guid-1111", "bios-1111", "disk-1111");

    let db = crate::db::Database::open_in_memory().unwrap();
    super::persist_token(&db, "tok-abc");
    super::persist_guard(&db, 5000, &f);

    // database wiped (reinstall that kept the data folder): the mirror file still has everything
    let fresh = crate::db::Database::open_in_memory().unwrap();
    let (tok, g) = super::load(&fresh, &f);
    assert_eq!(tok.as_deref(), Some("tok-abc"));
    assert!(matches!(g, Guard::Valid(5000)));

    // mirror deleted but database intact
    std::fs::remove_file(dir.join("license.dat")).unwrap();
    let (tok, g) = super::load(&db, &f);
    assert_eq!(tok.as_deref(), Some("tok-abc"));
    assert!(matches!(g, Guard::Valid(5000)));

    // someone edits the mirror's guard by hand
    super::persist_guard(&db, 5000, &f);
    let text = std::fs::read_to_string(dir.join("license.dat")).unwrap().replace("g=5000", "g=1");
    std::fs::write(dir.join("license.dat"), text).unwrap();
    assert!(matches!(super::load(&db, &f).1, Guard::Tampered));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn signed_profile_claim_deserializes_and_applies() {
    let json = r#"{"v":1,"kind":"license","iat":1,"valid_until":9,"refresh_by":5,"grace_until":9,
        "profile":{"fiscal":{"provider":"mock","tin":"305"},"enforce_marking":false}}"#;
    let c: Claims = serde_json::from_str(json).unwrap();
    let raw = c.profile.expect("profile present").to_string();
    let db = crate::db::Database::open_in_memory().unwrap();
    let p = crate::profile::ShopProfile::apply_json(&db, &raw).unwrap();
    assert_eq!(p.fiscal.provider, "mock");
    assert_eq!(crate::profile::ShopProfile::load(&db), p);
    // tokens without a profile (older server / trial) still parse
    let old: Claims = serde_json::from_str(r#"{"v":1,"kind":"trial","iat":1,"valid_until":9,"refresh_by":5,"grace_until":9}"#).unwrap();
    assert!(old.profile.is_none());
}

#[test]
fn guard_survives_hardware_part_changes_but_not_another_machine() {
    let f = fp("guid-1111", "bios-1111", "disk-1111");
    let stored = encode(100 * DAY, &f);
    // NIC/disk replaced, or PowerShell parts missing: same machine id, still valid.
    let swapped = fp("guid-1111", "bios-2222", "disk-2222");
    assert!(matches!(decode(Some(&stored), &swapped), Guard::Valid(_)));
    let degraded = hash_all(vec![("machine_guid", "guid-1111".into())]);
    assert!(matches!(decode(Some(&stored), &degraded), Guard::Valid(_)));
}

#[test]
fn token_issued_in_the_future_means_clock_rollback() {
    let (sk, pk) = keys(7);
    let f = fp("guid-1111", "bios-1111", "disk-1111");
    let c = claims("trial", &f, 50 * DAY, 60 * DAY, 60 * DAY, 60 * DAY);
    let t = sign(&sk, &c);
    assert!(matches!(evaluate(Some(&t), &pk, &f, 10 * DAY), LicenseState::ClockTampered));
    assert!(matches!(evaluate(Some(&t), &pk, &f, 51 * DAY), LicenseState::Trial { .. }));
}

// ---------- database clock anchor ----------

const T0: i64 = 1_800_000_000;
const HOUR: i64 = 3600;

fn rfc(secs: i64) -> String {
    chrono::DateTime::from_timestamp(secs, 0).unwrap().to_rfc3339()
}

fn add_shift(db: &crate::db::Database, id: &str, opened: i64, closed: Option<i64>) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO shifts (id, shift_number, cashier_name, opened_at, closed_at, status) VALUES (?1, 1, 'k', ?2, ?3, ?4)",
            rusqlite::params![id, rfc(opened), closed.map(rfc), if closed.is_some() { "closed" } else { "open" }],
        )?;
        Ok(())
    })
    .unwrap();
}

fn add_sale(db: &crate::db::Database, id: &str, at: i64) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO sales (id, receipt_number, shift_id, cashier_name, payment_method, subtotal_uzs, total_uzs, paid_uzs, created_at)
             VALUES (?1, 1, 's1', 'k', 'cash', 1, 1, 1, ?2)",
            rusqlite::params![id, rfc(at)],
        )?;
        Ok(())
    })
    .unwrap();
}

/// A database whose newest sale is at `newest`.
fn shop(newest: i64) -> crate::db::Database {
    let db = crate::db::Database::open_in_memory().unwrap();
    add_shift(&db, "s1", newest - HOUR, None);
    add_sale(&db, "a", newest);
    db
}

fn locked(db: &crate::db::Database, g: &Guard, now: i64) -> bool {
    super::clock_verdict(db, &fp("guid-1111", "bios-1111", "disk-1111"), g, now).1
}

#[test]
fn wiping_the_guard_does_not_hide_a_rollback_behind_business_data() {
    let db = shop(T0);
    assert!(locked(&db, &Guard::Empty, T0 - 30 * DAY));
    // an honest mistake inside 48h, a correct clock and a long holiday are all fine
    assert!(!locked(&db, &Guard::Empty, T0 - 47 * HOUR));
    assert!(!locked(&db, &Guard::Empty, T0 + 60));
    assert!(!locked(&db, &Guard::Empty, T0 + 90 * DAY));
    assert!(locked(&db, &Guard::Empty, T0 - 49 * HOUR));
    // an empty database says nothing
    let empty = crate::db::Database::open_in_memory().unwrap();
    assert!(!locked(&empty, &Guard::Empty, 1000));
}

#[test]
fn closed_shifts_and_intakes_anchor_the_clock_too() {
    let db = crate::db::Database::open_in_memory().unwrap();
    add_shift(&db, "s1", T0 - 10 * DAY, Some(T0));
    assert!(locked(&db, &Guard::Empty, T0 - 5 * DAY));

    let db = crate::db::Database::open_in_memory().unwrap();
    db.with_conn(|c| {
        c.execute_batch("PRAGMA foreign_keys = OFF;")?;
        c.execute(
            "INSERT INTO stock_intakes (id, supplier_name, product_id, product_name, total_base_qty, unit_cost, pack_cost, total_cost, created_by, created_at)
             VALUES ('i', 's', 'p', 'n', 1, 1, 1, 1, 'k', ?1)",
            [rfc(T0)],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(locked(&db, &Guard::Empty, T0 - 5 * DAY));
}

#[test]
fn server_contact_recovers_from_future_dated_records_without_disarming_the_anchor() {
    let f = fp("guid-1111", "bios-1111", "disk-1111");
    // the clock was once a year ahead
    let db = shop(T0 + 365 * DAY);
    assert!(locked(&db, &Guard::Empty, T0));
    super::data_anchor::server_verified(&db, &f, T0);
    assert!(!locked(&db, &Guard::Empty, T0 + 60));
    assert!(!locked(&db, &Guard::Valid(T0), T0 + 60));
    // the server time itself is now an anchor
    assert!(locked(&db, &Guard::Empty, T0 - 3 * DAY));
    // and records made after the contact count again
    add_sale(&db, "b", T0 + 20 * DAY);
    assert!(locked(&db, &Guard::Empty, T0 + 10 * DAY));
    assert!(!locked(&db, &Guard::Empty, T0 + 21 * DAY));
}

#[test]
fn upgraded_install_with_old_future_records_is_not_locked() {
    let f = fp("guid-1111", "bios-1111", "disk-1111");
    // guard was already repaired by the server, but an old future-dated sale is still there
    let db = shop(T0 + 365 * DAY);
    assert!(!locked(&db, &Guard::Valid(T0), T0 + 60));
    super::data_anchor::ensure_initialised(&db, &f, T0 + 60);
    assert!(!locked(&db, &Guard::Valid(T0 + 60), T0 + 120));

    // a normal install records nothing to ignore, and is never re-baselined later
    let db = shop(T0);
    super::data_anchor::ensure_initialised(&db, &f, T0 + 60);
    super::data_anchor::ensure_initialised(&db, &f, T0 - 30 * DAY);
    assert!(locked(&db, &Guard::Empty, T0 - 30 * DAY));
    // an old guard value pasted back does not hide newer sales either
    assert!(locked(&db, &Guard::Valid(T0 - 30 * DAY), T0 - 30 * DAY));
}

#[test]
fn edited_data_anchor_is_ignored() {
    let f = fp("guid-1111", "bios-1111", "disk-1111");
    let db = shop(T0);
    db.set_setting(super::data_anchor::SETTING, "0,999999,999999,999999,999999:forged").unwrap();
    assert!(locked(&db, &Guard::Empty, T0 - 30 * DAY));
    // the next server contact replaces it
    super::data_anchor::server_verified(&db, &f, T0);
    assert!(!locked(&db, &Guard::Empty, T0));
}
