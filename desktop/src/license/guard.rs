//! Clock-rollback guard: the POS never trusts a clock that went backwards.
//!
//! We persist the highest timestamp ever seen (local clock and server-issued token times) with a
//! checksum bound to this machine. Editing the value by hand, or copying it from another PC, makes the
//! checksum fail, which is reported as `ClockTampered` until the next successful server contact.
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Allowed backwards drift (NTP corrections, DST mishaps do not apply to UTC unix time).
pub(crate) const TOLERANCE_SECS: i64 = 10 * 60;

fn checksum(max_seen: i64, local_fp: &BTreeMap<String, String>) -> String {
    let mut h = Sha256::new();
    h.update(b"baribiz-guard|v1|");
    h.update(max_seen.to_string().as_bytes());
    // Bound to the Windows machine id only. NIC/disk parts change when a cable is swapped for Wi-Fi or a
    // disk is replaced, and a failed PowerShell run drops them: none of that may look like tampering.
    h.update(b"|machine=");
    if let Some(v) = local_fp.get("machine_guid") {
        h.update(v.as_bytes());
    }
    hex(&h.finalize())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn encode(max_seen: i64, local_fp: &BTreeMap<String, String>) -> String {
    format!("{max_seen}:{}", checksum(max_seen, local_fp))
}

pub(crate) enum Guard {
    /// Fresh install or nothing stored yet.
    Empty,
    Valid(i64),
    Tampered,
}

pub(crate) fn decode(stored: Option<&str>, local_fp: &BTreeMap<String, String>) -> Guard {
    let Some(raw) = stored.filter(|s| !s.trim().is_empty()) else {
        return Guard::Empty;
    };
    let Some((num, sum)) = raw.split_once(':') else {
        return Guard::Tampered;
    };
    let Ok(max_seen) = num.parse::<i64>() else {
        return Guard::Tampered;
    };
    if checksum(max_seen, local_fp) == sum {
        Guard::Valid(max_seen)
    } else {
        Guard::Tampered
    }
}

/// Returns `(effective_now, clock_tampered)`. `effective_now` never goes below the highest time seen.
pub(crate) fn effective_now(guard: &Guard, real_now: i64) -> (i64, bool) {
    match guard {
        Guard::Empty => (real_now, false),
        Guard::Tampered => (real_now, true),
        Guard::Valid(max_seen) => {
            if real_now + TOLERANCE_SECS < *max_seen {
                (*max_seen, true)
            } else {
                (real_now.max(*max_seen), false)
            }
        }
    }
}
