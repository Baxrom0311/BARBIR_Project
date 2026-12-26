//! Phase 3: waiter phone orders ("Ofitsiant telefoni") arriving over the kassa's Wi-Fi server
//! (`POST /api/v1/cafe/orders`, see `sync::local_http::cafe_waiter`). The phone writes into the SAME
//! `cafe_open_orders` / `cafe_open_order_lines` rows the kassa's "Stollar" screen uses, so both see one open order
//! per table. `cafe_waiter_requests` makes a retried POST (same `client_request_id`) a no-op.
//! Contract: `docs/superpowers/specs/2026-12-26-cafe-phase3-waiter-analytics.md` ("Lokal server HTTP shartnomasi").
use crate::db::{new_id, now_iso, Database, DbError, DbResult};
use rusqlite::{params, Connection, OptionalExtension};
use std::sync::atomic::{AtomicU64, Ordering};

/// Kitchen result stored while the round is still printing (answered to a concurrent retry as `skipped`).
pub const KITCHEN_PENDING: &str = "pending";
pub const KITCHEN_PRINTED: &str = "printed";
pub const KITCHEN_FAILED: &str = "failed";
pub const KITCHEN_SKIPPED: &str = "skipped";

const MAX_WAITER_CHARS: usize = 60;
const MAX_NOTE_CHARS: usize = 200;
const MAX_GUESTS: i64 = 999;

/// Bumped after every phone order, so the kassa UI (tables map, bound receipt) refreshes on its next timer tick.
static VERSION: AtomicU64 = AtomicU64::new(1);

pub fn version() -> u64 {
    VERSION.load(Ordering::Relaxed)
}

pub fn bump_version() {
    VERSION.fetch_add(1, Ordering::Relaxed);
}

/// Idempotent: called from `cafe::schema::migrate` on every start.
pub fn migrate_waiter_requests(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS cafe_waiter_requests (
            id TEXT PRIMARY KEY,
            order_id TEXT NOT NULL,
            kitchen TEXT NOT NULL DEFAULT 'skipped',
            created_at TEXT NOT NULL
        );",
    )
}

/// One open-order line to append (a dish, or one of its modifier options right after it).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WaiterLineInput {
    pub product_id: String,
    /// Pieces.
    pub qty: i64,
    pub note: String,
    /// Combo dish: the validated slot picks (empty = default components; always empty for options / old phones).
    pub combo_picks: Vec<crate::cafe::combos::ComboSlotPick>,
}

/// An already validated phone order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WaiterAppend {
    pub client_request_id: String,
    pub table_id: String,
    pub waiter: String,
    /// Overwrites the order's guest count when > 0.
    pub guests: i64,
    /// Overwrites the order note when not empty.
    pub note: String,
    pub lines: Vec<WaiterLineInput>,
    pub send_to_kitchen: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WaiterAppendOutcome {
    /// Lines were added (a new order was opened when the table was free).
    Applied { order_id: String },
    /// The request id was seen before: nothing was added. `kitchen` is the originally recorded result.
    Repeated { order_id: String, kitchen: String },
}

/// Most UTF-8 bytes of one cafe text field: the server's limit (backend `models.maxCafeText`). 200 Cyrillic
/// characters are ~400 bytes, emoji up to 800, so the character limit alone is not enough.
const MAX_TEXT_BYTES: usize = 500;

/// Trimmed, at most `max` characters AND at most [`MAX_TEXT_BYTES`] bytes (cut at a character boundary).
fn clip(s: &str, max: usize) -> String {
    let mut out = String::new();
    for ch in s.trim().chars().take(max) {
        if out.len() + ch.len_utf8() > MAX_TEXT_BYTES {
            break;
        }
        out.push(ch);
    }
    out
}

impl Database {
    /// The recorded `(order_id, kitchen)` of a phone request, if it was applied before.
    pub fn cafe_waiter_request(&self, request_id: &str) -> DbResult<Option<(String, String)>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT order_id, kitchen FROM cafe_waiter_requests WHERE id = ?1",
                    params![request_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?)
        })
    }

    /// Appends a phone order to the table's open order (opens one on a free table) and records the request id, all
    /// in one transaction. A known request id adds nothing. Unknown / removed table -> `NotFound`.
    pub fn cafe_waiter_append(&self, req: &WaiterAppend) -> DbResult<WaiterAppendOutcome> {
        let now = now_iso();
        let request_id = req.client_request_id.trim().to_string();
        if request_id.is_empty() {
            return Err(DbError::Validation("client_request_id kerak".into()));
        }
        let waiter = clip(&req.waiter, MAX_WAITER_CHARS);
        let note = clip(&req.note, MAX_NOTE_CHARS);
        let guests = req.guests.clamp(0, MAX_GUESTS);
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let seen: Option<(String, String)> = tx
                .query_row(
                    "SELECT order_id, kitchen FROM cafe_waiter_requests WHERE id = ?1",
                    params![request_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((order_id, kitchen)) = seen {
                return Ok(WaiterAppendOutcome::Repeated { order_id, kitchen });
            }
            let label: Option<String> = tx
                .query_row(
                    "SELECT label FROM cafe_tables WHERE id = ?1 AND is_active = 1",
                    params![req.table_id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(label) = label else {
                return Err(DbError::NotFound("Stol topilmadi".into()));
            };
            // Same rule as open_orders::open_order_id_of_table (one open order per table, oldest wins).
            let existing: Option<String> = tx
                .query_row(
                    "SELECT id FROM cafe_open_orders WHERE table_id = ?1 AND status = 'open' ORDER BY opened_at LIMIT 1",
                    params![req.table_id],
                    |r| r.get(0),
                )
                .optional()?;
            let order_id = match existing {
                Some(id) => {
                    if guests > 0 {
                        tx.execute("UPDATE cafe_open_orders SET guests = ?1 WHERE id = ?2", params![guests, id])?;
                    }
                    if !waiter.is_empty() {
                        tx.execute(
                            "UPDATE cafe_open_orders SET waiter = ?1 WHERE id = ?2 AND waiter = ''",
                            params![waiter, id],
                        )?;
                    }
                    if !note.is_empty() {
                        tx.execute("UPDATE cafe_open_orders SET note = ?1 WHERE id = ?2", params![note, id])?;
                    }
                    id
                }
                None => {
                    let id = new_id();
                    tx.execute(
                        "INSERT INTO cafe_open_orders (id, table_id, table_label, order_type, waiter, guests, note,
                                                       opened_at, updated_at, status)
                         VALUES (?1, ?2, ?3, 'dine_in', ?4, ?5, ?6, ?7, ?7, 'open')",
                        params![id, req.table_id, label, waiter, guests, note, now],
                    )?;
                    id
                }
            };
            for l in req.lines.iter().filter(|l| l.qty > 0 && !l.product_id.trim().is_empty()) {
                tx.execute(
                    "INSERT INTO cafe_open_order_lines (id, order_id, product_id, sold_as_pack, qty, note,
                                                        kitchen_sent_qty, added_at, combo_picks)
                     VALUES (?1, ?2, ?3, 0, ?4, ?5, 0, ?6, ?7)",
                    params![
                        new_id(),
                        order_id,
                        l.product_id.trim(),
                        l.qty,
                        clip(&l.note, MAX_NOTE_CHARS),
                        now,
                        crate::cafe::combos::picks_key(&l.combo_picks)
                    ],
                )?;
            }
            tx.execute("UPDATE cafe_open_orders SET updated_at = ?1 WHERE id = ?2", params![now, order_id])?;
            let kitchen = if req.send_to_kitchen { KITCHEN_PENDING } else { KITCHEN_SKIPPED };
            tx.execute(
                "INSERT INTO cafe_waiter_requests (id, order_id, kitchen, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![request_id, order_id, kitchen, now],
            )?;
            tx.commit()?;
            Ok(WaiterAppendOutcome::Applied { order_id })
        })
    }

    /// Stores the kitchen result (`printed|failed|skipped`) of an applied phone request.
    pub fn cafe_waiter_set_kitchen(&self, request_id: &str, kitchen: &str) -> DbResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE cafe_waiter_requests SET kitchen = ?1 WHERE id = ?2",
                params![kitchen, request_id.trim()],
            )?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod clip_tests {
    use super::*;

    #[test]
    fn clip_keeps_characters_and_the_server_byte_limit() {
        assert_eq!(clip("  piyozsiz  ", MAX_NOTE_CHARS), "piyozsiz");
        assert_eq!(clip(&"a".repeat(300), MAX_NOTE_CHARS).len(), 200);
        // 200 Cyrillic letters = 400 bytes: the character limit decides
        assert_eq!(clip(&"ш".repeat(300), MAX_NOTE_CHARS).chars().count(), 200);
        // 4-byte emoji: cut at 500 bytes, on a character boundary
        let e = clip(&"\u{1F600}".repeat(200), MAX_NOTE_CHARS);
        assert_eq!((e.len(), e.chars().count()), (500, 125));
    }
}
