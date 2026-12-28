//! Pure license evaluation (no I/O) so every rule is unit-testable.
use base64::Engine;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) const MIN_FP_MATCH: usize = 2;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct Claims {
    #[serde(rename = "v")]
    pub(crate) version: i64,
    pub(crate) kind: String,
    #[serde(default)]
    pub(crate) key: String,
    #[serde(default)]
    pub(crate) customer: String,
    #[serde(default)]
    pub(crate) device_id: String,
    #[serde(rename = "fp", default)]
    pub(crate) fingerprint: BTreeMap<String, String>,
    #[serde(rename = "iat")]
    pub(crate) issued_at: i64,
    pub(crate) valid_until: i64,
    pub(crate) refresh_by: i64,
    pub(crate) grace_until: i64,
    /// Per-shop settings chosen by the vendor; trusted because the whole token is signed.
    #[serde(default)]
    pub(crate) profile: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LicenseState {
    /// No token yet: the trial has not been registered with the server.
    Unregistered,
    Trial { days_left: i64 },
    TrialExpired,
    Licensed { days_left: i64, customer: String },
    /// Past the refresh window but inside the offline grace: still works, must go online soon.
    Grace { days_left: i64, customer: String },
    /// License ended or grace ran out.
    Expired { customer: String },
    /// Token missing/forged, or it belongs to another computer (copied database).
    Invalid(&'static str),
    /// The system clock moved backwards / local guard was edited.
    ClockTampered,
}

/// Shown under the top bar while the subscription is expired (never blocks anything).
pub(crate) const LAPSED_BANNER: &str = "Obuna muddati tugagan: bulut xizmatlari cheklangan. Savdo davom etadi.";

impl LicenseState {
    /// May the kassa sell, refund, open/close shifts and print X/Z reports?
    ///
    /// Billing policy (docs/legal/oferta-billing-draft.md section 4): an unpaid / expired shop KEEPS SELLING
    /// offline, so `TrialExpired` and `Expired` allow sales. What still blocks is anti-piracy, not billing:
    /// - `Unregistered`: the install never reached the license server (no trial token yet), so the server-owned
    ///   trial clock could be dodged by reinstalling offline;
    /// - `Invalid`: forged / malformed token, or a token (database) copied from another computer;
    /// - `ClockTampered`: the clock was rolled back or the local guard was edited (receipts would carry false
    ///   times).
    pub(crate) fn allows_sales(&self) -> bool {
        matches!(
            self,
            LicenseState::Trial { .. }
                | LicenseState::Licensed { .. }
                | LicenseState::Grace { .. }
                | LicenseState::TrialExpired
                | LicenseState::Expired { .. }
        )
    }

    /// Cloud features (AI assistant, pairing NEW phones / devices) need a live subscription. Syncing sales is
    /// not a cloud feature: the sync worker never consults this.
    pub(crate) fn allows_cloud(&self) -> bool {
        matches!(
            self,
            LicenseState::Trial { .. } | LicenseState::Licensed { .. } | LicenseState::Grace { .. }
        )
    }

    /// The subscription ran out (trial or paid): sell on, show the non-blocking banner.
    pub(crate) fn is_lapsed(&self) -> bool {
        matches!(self, LicenseState::TrialExpired | LicenseState::Expired { .. })
    }
}

pub(crate) fn verify_token(pub_key_b64: &str, token: &str) -> Result<Claims, &'static str> {
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let std_b64 = base64::engine::general_purpose::STANDARD;
    let key_bytes = std_b64.decode(pub_key_b64.trim()).map_err(|_| "bad public key")?;
    let key_arr: [u8; 32] = key_bytes.try_into().map_err(|_| "bad public key")?;
    let key = VerifyingKey::from_bytes(&key_arr).map_err(|_| "bad public key")?;

    let (payload_b64, sig_b64) = token.split_once('.').ok_or("malformed token")?;
    let payload = b64.decode(payload_b64).map_err(|_| "malformed token")?;
    let sig_bytes = b64.decode(sig_b64).map_err(|_| "malformed token")?;
    let sig_arr: [u8; 64] = sig_bytes.try_into().map_err(|_| "malformed token")?;
    key.verify(&payload, &Signature::from_bytes(&sig_arr)).map_err(|_| "bad signature")?;
    serde_json::from_slice::<Claims>(&payload).map_err(|_| "malformed token")
}

/// True when both fingerprints describe the same computer (>=2 identical components, or all of them
/// when fewer exist). Mirrors the server's rule so replacing one disk/NIC does not lock a shop out.
pub(crate) fn fingerprint_matches(a: &BTreeMap<String, String>, b: &BTreeMap<String, String>) -> bool {
    let mut same = 0;
    let mut common = 0;
    for (k, av) in a {
        if let Some(bv) = b.get(k) {
            common += 1;
            if av == bv {
                same += 1;
            }
        }
    }
    same >= MIN_FP_MATCH || (common > 0 && common < MIN_FP_MATCH && same == common)
}

fn days_left(now: i64, end: i64) -> i64 {
    if end <= now {
        0
    } else {
        (end - now + 86_399) / 86_400
    }
}

/// Decide the license state. `now` must already be clock-guarded (monotonic, see `guard`).
pub(crate) fn evaluate(
    token: Option<&str>,
    pub_key_b64: &str,
    local_fp: &BTreeMap<String, String>,
    now: i64,
) -> LicenseState {
    let Some(token) = token.filter(|t| !t.trim().is_empty()) else {
        return LicenseState::Unregistered;
    };
    let claims = match verify_token(pub_key_b64, token) {
        Ok(c) => c,
        Err(reason) => return LicenseState::Invalid(reason),
    };
    if !fingerprint_matches(&claims.fingerprint, local_fp) {
        return LicenseState::Invalid("other computer");
    }
    // A token cannot be older than "now": a clock set before its issue time (rollback after wiping the
    // guard) is rejected instead of extending a trial/licence.
    if now + crate::license::guard::TOLERANCE_SECS < claims.issued_at {
        return LicenseState::ClockTampered;
    }
    match claims.kind.as_str() {
        "trial" => {
            if now < claims.valid_until {
                LicenseState::Trial { days_left: days_left(now, claims.valid_until) }
            } else {
                LicenseState::TrialExpired
            }
        }
        "license" => {
            if now >= claims.valid_until {
                LicenseState::Expired { customer: claims.customer }
            } else if now < claims.refresh_by {
                LicenseState::Licensed {
                    days_left: days_left(now, claims.valid_until),
                    customer: claims.customer,
                }
            } else if now < claims.grace_until {
                LicenseState::Grace {
                    days_left: days_left(now, claims.grace_until),
                    customer: claims.customer,
                }
            } else {
                LicenseState::Expired { customer: claims.customer }
            }
        }
        _ => LicenseState::Invalid("unknown token kind"),
    }
}
