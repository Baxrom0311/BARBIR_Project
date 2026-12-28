//! Split bill, merge tables and move lines between open table orders (spec:
//! `docs/superpowers/specs/2026-12-28-cafe-split-merge.md`).
//!
//! - **Partial payment** ("Alohida chek"): an ordinary sale whose `CafeOrderMeta.open_order_take` names the open order
//!   lines (and quantities) it pays. [`take_part_tx`] runs INSIDE the checkout transaction: it takes those quantities off
//!   the open order (kitchen-sent amounts go with the paid part first), and marks the order `paid` once nothing is left.
//! - **Equal split** ("Teng bo'lish"): money only — [`equal_parts`]; the till collects N shares and finishes ONE sale.
//! - **Merge** / **move lines**: lines go to another open order by the till's cart key rules (product, pack, note,
//!   DataMatrix code, combo picks); kitchen-sent amounts travel with them, so nothing is cooked twice.
//!
//! Open orders stay local (no sync events); every partial receipt is an ordinary `sale`. Inert without the `tables`
//! module: nothing calls these functions and `open_order_take` is empty (not serialized).
use super::open_orders::{
    active_table, clip, kitchen_units, load_lines, open_order_id_of_table, order_by_id, require_open, OpenOrder,
    OpenOrderLine, MAX_NOTE_CHARS, STATUS_OPEN, STATUS_PAID,
};
use crate::db::{new_id, now_iso, Database, DbError, DbResult};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// An open order whose lines all went to another open order (merge, or every line moved).
pub const STATUS_MERGED: &str = "merged";
/// Most guests "Teng bo'lish" splits into.
pub const MAX_EQUAL_PARTS: i64 = 20;

/// One open order line (part of) a partial receipt pays: `item_index` = the receipt line (index into
/// `CheckoutInput.items`, cart order), `qty` in the line's own unit (packs / grams / pieces).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct OpenOrderTake {
    pub item_index: usize,
    pub line_id: String,
    pub qty: i64,
}

/// A stored line (part of) picked to move: quantity in the line's own unit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinePick {
    pub line_id: String,
    pub qty: i64,
}

/// [`Database::cafe_open_order_move_lines`] result.
#[derive(Debug, Clone, PartialEq)]
pub struct MoveOutcome {
    /// The order the lines went to (as stored now).
    pub target: OpenOrder,
    /// The source order had nothing left and is now `merged`.
    pub source_closed: bool,
}

/// [`take_part_tx`] result.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct PartOutcome {
    /// Kitchen-sent amount per receipt line (index into the sale items), in the kitchen's unit.
    pub sent_by_item: HashMap<usize, i64>,
    /// Nothing is left on the open order: it is `paid` now.
    pub closed: bool,
}

// ------------------------------------------------------------------ pure helpers

/// "Teng bo'lish": `n` shares of `total` (so'm). Every share is `total / n`, the remainder goes to the last one, so the
/// shares always add up to `total`. `n` is clamped to 1..=[`MAX_EQUAL_PARTS`]; a negative total counts as 0.
pub fn equal_parts(total: i64, n: i64) -> Vec<i64> {
    let total = total.max(0);
    let n = n.clamp(1, MAX_EQUAL_PARTS);
    let base = total / n;
    let mut parts = vec![base; n as usize];
    if let Some(last) = parts.last_mut() {
        *last = total - base * (n - 1);
    }
    parts
}

/// How much of a modifier line (`mod_qty`) goes with `k` of its dish's `head_qty`: proportional, rounded to the
/// nearest (half up); everything when the whole dish goes. Never above `mod_qty`, never negative.
pub fn group_take(head_qty: i64, k: i64, mod_qty: i64) -> i64 {
    let mod_qty = mod_qty.max(0);
    if head_qty <= 0 || k <= 0 {
        return 0;
    }
    if k >= head_qty {
        return mod_qty;
    }
    let num = (mod_qty as i128) * (k as i128) * 2 + head_qty as i128;
    let share = num / (2 * head_qty as i128);
    (share as i64).clamp(0, mod_qty)
}

/// Kitchen-sent part of `take` units out of a line with `sent` already sent: the part that goes (paid / moved) takes
/// the sent units first. The line keeps `sent - result`, which never exceeds what stays on it.
pub fn sent_taken(take: i64, qty: i64, sent: i64) -> i64 {
    let sent = sent.clamp(0, qty.max(0));
    take.clamp(0, qty.max(0)).min(sent)
}

/// Groups of an order's lines: a dish and the modifier lines (`mods`) right after it. A modifier line with no dish
/// before it starts its own group.
pub fn line_groups(lines: &[OpenOrderLine], mods: &HashSet<String>) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < lines.len() {
        let mut end = i + 1;
        while end < lines.len() && mods.contains(&lines[end].product_id) {
            end += 1;
        }
        out.push(i..end);
        i = end;
    }
    out
}

/// Picks for `k` of the group's dish (`lines[range.start]`), its modifier lines by [`group_take`].
pub fn group_picks(lines: &[OpenOrderLine], range: Range<usize>, k: i64) -> Vec<LinePick> {
    let Some(head) = lines.get(range.start) else { return Vec::new() };
    let k = k.clamp(0, head.qty.max(0));
    if k == 0 {
        return Vec::new();
    }
    let mut picks = vec![LinePick { line_id: head.id.clone(), qty: k }];
    for l in lines.iter().take(range.end).skip(range.start + 1) {
        let q = group_take(head.qty, k, l.qty);
        if q > 0 {
            picks.push(LinePick { line_id: l.id.clone(), qty: q });
        }
    }
    picks
}

fn marking_key(code: &Option<String>) -> Option<String> {
    code.as_ref().filter(|c| !c.trim().is_empty()).cloned()
}

/// The till's cart key (product, pack, note, DataMatrix code, combo picks).
fn same_key(a: &OpenOrderLine, b: &OpenOrderLine) -> bool {
    a.product_id == b.product_id
        && a.sold_as_pack == b.sold_as_pack
        && a.note.trim() == b.note.trim()
        && marking_key(&a.marking_code) == marking_key(&b.marking_code)
        && super::combos::picks_key(&a.combo_picks) == super::combos::picks_key(&b.combo_picks)
}

/// A line that may absorb / be absorbed by another one with the same key: no DataMatrix code (one code = one
/// bottle), not a modifier option itself, and not followed by modifier lines (its options would end up under a
/// different quantity).
fn plain_at(lines: &[OpenOrderLine], i: usize, mods: &HashSet<String>) -> bool {
    let Some(l) = lines.get(i) else { return false };
    marking_key(&l.marking_code).is_none()
        && !mods.contains(&l.product_id)
        && !lines.get(i + 1).is_some_and(|n| mods.contains(&n.product_id))
}

// ------------------------------------------------------------------ transaction helpers

fn abort(message: impl Into<String>) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_ABORT), Some(message.into()))
}

const STALE_MSG: &str = "Stol buyurtmasi o'zgargan (taom o'chirilgan yoki to'langan). Stolni qayta oching va qayta bo'ling";

fn modifier_ids(conn: &Connection) -> rusqlite::Result<HashSet<String>> {
    let mut stmt = conn.prepare("SELECT DISTINCT product_id FROM cafe_modifier_options")?;
    let ids = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<HashSet<_>, _>>()?;
    Ok(ids)
}

/// Partial payment, INSIDE the checkout transaction (called by `orders::insert_order_tx_with_components` after the
/// sale items are written): takes every [`OpenOrderTake`] off the open order. Each take must name a line of THIS open
/// order with the same product (and pack) as its receipt line and enough quantity, and the takes of one receipt line
/// never exceed its quantity — otherwise the whole sale rolls back with a message for the cashier. The sent amount
/// goes with the paid part first ([`sent_taken`]); emptied lines are removed; no line left -> the order is `paid`.
pub(crate) fn take_part_tx(
    conn: &Connection,
    open_order_id: &str,
    sale_id: &str,
    takes: &[OpenOrderTake],
    now: &str,
) -> rusqlite::Result<PartOutcome> {
    let status: Option<String> = conn
        .query_row("SELECT status FROM cafe_open_orders WHERE id = ?1", params![open_order_id], |r| r.get(0))
        .optional()?;
    if status.as_deref() != Some(STATUS_OPEN) {
        return Err(abort(STALE_MSG));
    }
    // (product, sold_as_pack, input_qty, pack_qty, is_weighed) in receipt order.
    let items: Vec<(String, bool, i64, i64, bool)> = {
        let mut stmt = conn.prepare(
            "SELECT product_id, sold_as_pack, input_qty, pack_qty, is_weighed FROM sale_items WHERE sale_id = ?1 ORDER BY rowid",
        )?;
        let rows = stmt
            .query_map(params![sale_id], |r| {
                Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, r.get(2)?, r.get(3)?, r.get::<_, i64>(4)? != 0))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    let mut used: HashMap<usize, i64> = HashMap::new();
    let mut out = PartOutcome::default();
    for t in takes.iter().filter(|t| t.qty > 0) {
        let Some((pid, as_pack, input_qty, pack_qty, weighed)) = items.get(t.item_index) else {
            return Err(abort(STALE_MSG));
        };
        let line: Option<(String, bool, i64, i64)> = conn
            .query_row(
                "SELECT product_id, sold_as_pack, qty, kitchen_sent_qty FROM cafe_open_order_lines WHERE id = ?1 AND order_id = ?2",
                params![t.line_id, open_order_id],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((line_pid, line_pack, line_qty, line_sent)) = line else {
            return Err(abort(STALE_MSG));
        };
        // The till normalizes "pack" the same way (only a real pack of a piece product).
        let line_pack = line_pack && !*weighed && *pack_qty > 1;
        if &line_pid != pid || line_pack != *as_pack || t.qty > line_qty {
            return Err(abort(STALE_MSG));
        }
        let total_used = used.get(&t.item_index).copied().unwrap_or(0).saturating_add(t.qty);
        if total_used > *input_qty {
            return Err(abort(STALE_MSG));
        }
        used.insert(t.item_index, total_used);
        let sent_part = sent_taken(t.qty, line_qty, line_sent);
        let left = line_qty - t.qty;
        if left <= 0 {
            conn.execute("DELETE FROM cafe_open_order_lines WHERE id = ?1", params![t.line_id])?;
        } else {
            let left_sent = (line_sent.clamp(0, line_qty) - sent_part).clamp(0, left);
            conn.execute(
                "UPDATE cafe_open_order_lines SET qty = ?1, kitchen_sent_qty = ?2 WHERE id = ?3",
                params![left, left_sent, t.line_id],
            )?;
        }
        let units = kitchen_units(sent_part, *as_pack, *pack_qty, *weighed);
        let e = out.sent_by_item.entry(t.item_index).or_insert(0);
        *e = e.saturating_add(units);
    }
    let left: i64 =
        conn.query_row("SELECT COUNT(*) FROM cafe_open_order_lines WHERE order_id = ?1", params![open_order_id], |r| r.get(0))?;
    if left == 0 {
        conn.execute(
            "UPDATE cafe_open_orders SET status = ?1, updated_at = ?2 WHERE id = ?3 AND status = 'open'",
            params![STATUS_PAID, now, open_order_id],
        )?;
        out.closed = true;
    } else {
        conn.execute("UPDATE cafe_open_orders SET updated_at = ?1 WHERE id = ?2", params![now, open_order_id])?;
    }
    Ok(out)
}

/// Appends `incoming` (lines in source order, quantities / sent amounts as they go) to the open order `target_id`
/// whose stored lines are `target`. A one-line plain group joins a plain target line with the same key (sent amounts
/// add up, never above the quantity); everything else is appended as a block at the end (a dish stays with its
/// options). `target` is kept up to date in memory.
fn append_lines_tx(
    conn: &Connection,
    target_id: &str,
    target: &mut Vec<OpenOrderLine>,
    incoming: &[OpenOrderLine],
    mods: &HashSet<String>,
    now: &str,
) -> rusqlite::Result<()> {
    for g in line_groups(incoming, mods) {
        let group = &incoming[g.clone()];
        if group.len() == 1 && plain_at(incoming, g.start, mods) {
            let src = &group[0];
            let hit = (0..target.len()).find(|&i| plain_at(target, i, mods) && same_key(&target[i], src));
            if let Some(i) = hit {
                let t = &mut target[i];
                let qty = t.qty.saturating_add(src.qty.max(0));
                let sent = (t.kitchen_sent_qty.clamp(0, t.qty.max(0)) + src.kitchen_sent_qty.clamp(0, src.qty.max(0))).min(qty);
                conn.execute(
                    "UPDATE cafe_open_order_lines SET qty = ?1, kitchen_sent_qty = ?2 WHERE id = ?3",
                    params![qty, sent, t.id],
                )?;
                t.qty = qty;
                t.kitchen_sent_qty = sent;
                continue;
            }
        }
        for src in group {
            if src.qty <= 0 {
                continue;
            }
            let id = new_id();
            let sent = src.kitchen_sent_qty.clamp(0, src.qty);
            let added_at = if src.added_at.trim().is_empty() { now.to_string() } else { src.added_at.clone() };
            let marking = marking_key(&src.marking_code);
            conn.execute(
                "INSERT INTO cafe_open_order_lines (id, order_id, product_id, sold_as_pack, qty, note,
                                                    kitchen_sent_qty, added_at, marking_code, combo_picks)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    id,
                    target_id,
                    src.product_id,
                    i64::from(src.sold_as_pack),
                    src.qty,
                    clip(&src.note, MAX_NOTE_CHARS),
                    sent,
                    added_at,
                    marking,
                    super::combos::picks_key(&src.combo_picks)
                ],
            )?;
            let mut stored = src.clone();
            stored.id = id;
            stored.kitchen_sent_qty = sent;
            stored.marking_code = marking;
            target.push(stored);
        }
    }
    conn.execute("UPDATE cafe_open_orders SET updated_at = ?1 WHERE id = ?2", params![now, target_id])?;
    Ok(())
}

/// The source order is empty now: `merged` into `target` (its earlier kitchen-screen cards follow the dishes).
fn close_as_merged_tx(conn: &Connection, source_id: &str, target: &OpenOrder, now: &str) -> rusqlite::Result<()> {
    let reason = format!("Stol {} ga birlashtirildi", target.table_label);
    conn.execute(
        "UPDATE cafe_open_orders SET status = ?1, cancel_reason = ?2, updated_at = ?3 WHERE id = ?4 AND status = 'open'",
        params![STATUS_MERGED, clip(&reason, MAX_NOTE_CHARS), now, source_id],
    )?;
    conn.execute(
        "UPDATE cafe_prep_tickets SET order_ref = ?1, table_label = ?2 WHERE order_ref = ?3",
        params![target.id, target.table_label.trim(), source_id],
    )?;
    Ok(())
}

fn open_order_tx(conn: &Connection, order_id: &str) -> DbResult<OpenOrder> {
    require_open(conn, order_id)?;
    order_by_id(conn, order_id)?.ok_or_else(|| DbError::NotFound("Ochiq buyurtma topilmadi".into()))
}

impl Database {
    /// "Stollarni birlashtirish": every line of the open order `from_id` goes to the open order `into_id` (cart key
    /// rules, kitchen-sent amounts kept); `from_id` becomes `merged` and its table is free. Guests add up; the note
    /// of `into` is kept (or taken from `from` when empty). Returns `into` as stored now.
    pub fn cafe_open_order_merge(&self, from_id: &str, into_id: &str) -> DbResult<OpenOrder> {
        if from_id.trim() == into_id.trim() {
            return Err(DbError::Validation("Stolni o'zi bilan birlashtirib bo'lmaydi".into()));
        }
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let from = open_order_tx(&tx, from_id)?;
            let into = open_order_tx(&tx, into_id)?;
            let mods = modifier_ids(&tx)?;
            let mut target = into.lines.clone();
            append_lines_tx(&tx, &into.id, &mut target, &from.lines, &mods, &now)?;
            tx.execute("DELETE FROM cafe_open_order_lines WHERE order_id = ?1", params![from.id])?;
            tx.execute(
                "UPDATE cafe_open_orders SET guests = MIN(99, guests + ?1),
                        note = CASE WHEN trim(note) = '' THEN ?2 ELSE note END
                 WHERE id = ?3",
                params![from.guests.max(0), from.note, into.id],
            )?;
            close_as_merged_tx(&tx, &from.id, &into, &now)?;
            let stored = order_by_id(&tx, &into.id)?.ok_or_else(|| DbError::NotFound("Ochiq buyurtma topilmadi".into()))?;
            tx.commit()?;
            Ok(stored)
        })
    }

    /// "Qatorni ko'chirish": the picked lines / quantities of the open order `from_id` go to the table `to_table_id`
    /// (its open order, or a new one on a free table, same waiter). Kitchen-sent amounts go with the moved part first.
    /// A pick naming a line that is gone or has less than asked refuses the whole move. Nothing left on the source ->
    /// it becomes `merged` (its table is free).
    pub fn cafe_open_order_move_lines(&self, from_id: &str, to_table_id: &str, picks: &[LinePick]) -> DbResult<MoveOutcome> {
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let from = open_order_tx(&tx, from_id)?;
            let table = active_table(&tx, to_table_id)?;
            if from.table_id.as_deref() == Some(table.id.as_str()) {
                return Err(DbError::Validation("Boshqa stolni tanlang".into()));
            }
            // Wanted quantity per line (two picks of one line add up).
            let mut want: HashMap<String, i64> = HashMap::new();
            for p in picks.iter().filter(|p| p.qty > 0) {
                let e = want.entry(p.line_id.clone()).or_insert(0);
                *e = e.saturating_add(p.qty);
            }
            if want.is_empty() {
                return Err(DbError::Validation("Ko'chirish uchun taom tanlang".into()));
            }
            let mut incoming: Vec<OpenOrderLine> = Vec::new();
            for l in &from.lines {
                let Some(q) = want.remove(&l.id) else { continue };
                if q > l.qty {
                    return Err(DbError::Validation(STALE_MSG.into()));
                }
                let moved_sent = sent_taken(q, l.qty, l.kitchen_sent_qty);
                let left = l.qty - q;
                if left <= 0 {
                    tx.execute("DELETE FROM cafe_open_order_lines WHERE id = ?1", params![l.id])?;
                } else {
                    let left_sent = (l.kitchen_sent_qty.clamp(0, l.qty) - moved_sent).clamp(0, left);
                    tx.execute(
                        "UPDATE cafe_open_order_lines SET qty = ?1, kitchen_sent_qty = ?2 WHERE id = ?3",
                        params![left, left_sent, l.id],
                    )?;
                }
                let mut part = l.clone();
                part.qty = q;
                part.kitchen_sent_qty = moved_sent;
                incoming.push(part);
            }
            if !want.is_empty() {
                // A picked line is not on this order any more.
                return Err(DbError::Validation(STALE_MSG.into()));
            }
            let target_id = match open_order_id_of_table(&tx, &table.id)? {
                Some(id) => id,
                None => {
                    let id = new_id();
                    tx.execute(
                        "INSERT INTO cafe_open_orders (id, table_id, table_label, order_type, waiter, guests, note,
                                                       opened_at, updated_at, status)
                         VALUES (?1, ?2, ?3, 'dine_in', ?4, 0, '', ?5, ?5, 'open')",
                        params![id, table.id, table.label, from.waiter, now],
                    )?;
                    id
                }
            };
            let mut target_lines = load_lines(&tx, &target_id)?;
            let mods = modifier_ids(&tx)?;
            append_lines_tx(&tx, &target_id, &mut target_lines, &incoming, &mods, &now)?;
            let target = order_by_id(&tx, &target_id)?.ok_or_else(|| DbError::NotFound("Ochiq buyurtma topilmadi".into()))?;
            let left: i64 =
                tx.query_row("SELECT COUNT(*) FROM cafe_open_order_lines WHERE order_id = ?1", params![from.id], |r| r.get(0))?;
            let source_closed = left == 0;
            if source_closed {
                close_as_merged_tx(&tx, &from.id, &target, &now)?;
            } else {
                tx.execute("UPDATE cafe_open_orders SET updated_at = ?1 WHERE id = ?2", params![now, from.id])?;
            }
            tx.commit()?;
            Ok(MoveOutcome { target, source_closed })
        })
    }
}

#[cfg(test)]
#[path = "table_split_tests.rs"]
mod tests;
