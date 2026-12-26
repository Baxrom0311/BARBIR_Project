//! Second, independent clock anchor: the business records already in SQLite.
//!
//! Sales, shifts and intakes are all stamped with this PC's own clock, so a clock far behind the newest
//! one went backwards, even when every copy of the guard was deleted.
//!
//! A shop must never stay locked because of rows stamped by a clock that was once wrong in the FUTURE.
//! So whenever we learn a trusted time we remember, per column, the last row that is dated beyond it;
//! those rows (and older ones) stop counting as evidence. Rows written afterwards count again.
use super::guard::hex;
use crate::db::{Database, DbResult};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Generous on purpose: an honest clock mistake of a day or so must not lock a shop.
pub(crate) const TOLERANCE_SECS: i64 = 48 * 3600;
pub(crate) const SETTING: &str = "license_data_anchor";

const SOURCES: [(&str, &str); 4] = [
    ("sales", "created_at"),
    ("stock_intakes", "created_at"),
    ("shifts", "opened_at"),
    ("shifts", "closed_at"),
];

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Record {
    /// Signed server time of the last successful contact (0 = never).
    verified: i64,
    /// Per source: rows up to this rowid are ignored.
    skip: [i64; 4],
}

enum Stored {
    Absent,
    Invalid,
    Valid(Record),
}

fn seal(payload: &str, fp: &BTreeMap<String, String>) -> String {
    let mut h = Sha256::new();
    h.update(b"baribiz-data-anchor|v1|");
    h.update(payload.as_bytes());
    h.update(b"|machine=");
    if let Some(v) = fp.get("machine_guid") {
        h.update(v.as_bytes());
    }
    format!("{payload}:{}", hex(&h.finalize()))
}

fn stored(db: &Database, fp: &BTreeMap<String, String>) -> Stored {
    let raw = match db.get_setting(SETTING) {
        Ok(Some(v)) => v,
        Ok(None) => return Stored::Absent,
        Err(_) => return Stored::Invalid,
    };
    let Some((payload, _)) = raw.split_once(':') else { return Stored::Invalid };
    if seal(payload, fp) != raw {
        return Stored::Invalid;
    }
    let nums: Vec<i64> = payload.split(',').filter_map(|n| n.parse().ok()).collect();
    match nums.as_slice() {
        [verified, a, b, c, d] => Stored::Valid(Record { verified: *verified, skip: [*a, *b, *c, *d] }),
        _ => Stored::Invalid,
    }
}

/// Record that disregards everything dated beyond `trusted` (plus tolerance).
fn baseline(db: &Database, trusted: i64, verified: i64) -> DbResult<Record> {
    let mut rec = Record { verified, skip: [0; 4] };
    let Some(limit) = chrono::DateTime::from_timestamp(trusted.saturating_add(TOLERANCE_SECS), 0) else {
        return Ok(rec);
    };
    let limit = limit.to_rfc3339();
    db.with_conn(|conn| {
        for (slot, (table, column)) in rec.skip.iter_mut().zip(SOURCES) {
            let sql = format!("SELECT COALESCE(MAX(rowid), 0) FROM {table} WHERE {column} > ?1");
            *slot = conn.query_row(&sql, [&limit], |r| r.get(0))?;
        }
        Ok(())
    })?;
    Ok(rec)
}

fn save(db: &Database, rec: Record, fp: &BTreeMap<String, String>) {
    let [a, b, c, d] = rec.skip;
    let payload = format!("{},{a},{b},{c},{d}", rec.verified);
    let _ = db.set_setting(SETTING, &seal(&payload, fp));
}

fn newest_after(db: &Database, table: &str, column: &str, skip: i64) -> Option<i64> {
    // `+rowid` keeps SQLite on the timestamp index: this runs on every cart add.
    let sql = format!("SELECT {column} FROM {table} WHERE +rowid > ?1 AND {column} IS NOT NULL ORDER BY {column} DESC LIMIT 1");
    let text: String = db.with_conn(|conn| Ok(conn.query_row(&sql, [skip], |r| r.get(0))?)).ok()?;
    chrono::DateTime::parse_from_rfc3339(&text).ok().map(|t| t.timestamp())
}

/// The earliest time the clock may plausibly show (before tolerance), if the database says anything.
///
/// `guard_mark` is only used before the first record exists (an upgraded install): rows that are already
/// dated beyond a valid guard come from an old clock mistake that was since repaired, not from a rollback.
pub(crate) fn floor(db: &Database, fp: &BTreeMap<String, String>, guard_mark: Option<i64>) -> Option<i64> {
    let rec = match (stored(db, fp), guard_mark) {
        (Stored::Valid(r), _) => r,
        (Stored::Absent, Some(mark)) => baseline(db, mark, 0).unwrap_or_default(),
        _ => Record::default(),
    };
    SOURCES
        .iter()
        .zip(rec.skip)
        .filter_map(|((table, column), skip)| newest_after(db, table, column, skip))
        .chain((rec.verified > 0).then_some(rec.verified))
        .max()
}

/// Writes the first record once the clock has been accepted.
pub(crate) fn ensure_initialised(db: &Database, fp: &BTreeMap<String, String>, guard_mark: i64) {
    if matches!(stored(db, fp), Stored::Absent) {
        if let Ok(rec) = baseline(db, guard_mark, 0) {
            save(db, rec, fp);
        }
    }
}

/// Call ONLY with a time taken from a signature-verified server token.
pub(crate) fn server_verified(db: &Database, fp: &BTreeMap<String, String>, server_time: i64) {
    match baseline(db, server_time, server_time) {
        Ok(rec) => save(db, rec, fp),
        Err(e) => tracing::warn!(error = %e, "litsenziya vaqt langarini yangilab bo'lmadi"),
    }
}
