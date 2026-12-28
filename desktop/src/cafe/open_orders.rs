//! Phase 2 (T): tables ("Stollar") and open, still unpaid table orders. The table map syncs (`cafe_config` `table`
//! events, [`super::config_sync`]); open orders are local only (no sync events): an open order lives in SQLite so it
//! survives an app restart, and becomes an ordinary sale when it is paid
//! ([`super::orders::CafeOrderMeta::open_order_id`] marks it `paid` inside the checkout transaction).
//!
//! Kitchen rounds: "Oshxonaga yuborish" prints only the unsent remainder of every line (`qty - kitchen_sent_qty`) and
//! then records it as sent, so the next round (and the ticket after payment) prints only what was added since.
//! Inert for shops and fast-food without the `tables` module: the tables just stay empty.
use super::orders::{order_day_of, CafeOrderLine, CafeOrderRecord};
use crate::db::{new_id, now_iso, Database, DbError, DbResult};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const STATUS_OPEN: &str = "open";
pub const STATUS_PAID: &str = "paid";
pub const STATUS_CANCELLED: &str = "cancelled";

pub(crate) const MAX_LABEL_CHARS: usize = 20;
pub(crate) const MAX_ZONE_CHARS: usize = 30;
pub(crate) const MAX_NOTE_CHARS: usize = 200;
pub(crate) const MAX_SEATS: i64 = 99;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CafeTable {
    pub id: String,
    pub label: String,
    pub zone: String,
    pub seats: i64,
    pub sort_order: i64,
    pub is_active: bool,
}

/// New table (`id = None`) or an edit of an existing one. `sort_order = None` puts a new table last / keeps the
/// order of an edited one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CafeTableInput {
    pub id: Option<String>,
    pub label: String,
    pub zone: String,
    pub seats: i64,
    pub sort_order: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct OpenOrderLine {
    pub id: String,
    pub product_id: String,
    pub sold_as_pack: bool,
    /// Same unit as the cart line (packs when `sold_as_pack`, grams for weighed goods, otherwise pieces).
    pub qty: i64,
    pub note: String,
    /// How much of `qty` already went to the kitchen (same unit), 0..=qty.
    pub kitchen_sent_qty: i64,
    pub added_at: String,
    /// DataMatrix ("Asl belgisi") code of a marked bottle scanned onto the table (`qty` is then 1). `None` for
    /// ordinary lines and phone lines. Restored on the cart line when the table cart is rebuilt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marking_code: Option<String>,
    /// Combo line: the component picked per slot (till picker or waiter phone). Empty = not a combo, or the default
    /// components (old phones, scanned combos). Re-resolved against the live definition when sold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub combo_picks: Vec<super::combos::ComboSlotPick>,
}

impl OpenOrderLine {
    /// What the kitchen has not seen yet.
    pub fn unsent_qty(&self) -> i64 {
        (self.qty - self.kitchen_sent_qty.clamp(0, self.qty.max(0))).max(0)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct OpenOrder {
    pub id: String,
    pub table_id: Option<String>,
    pub table_label: String,
    pub order_type: String,
    pub waiter: String,
    pub guests: i64,
    pub note: String,
    pub opened_at: String,
    pub updated_at: String,
    /// open | paid | cancelled
    pub status: String,
    pub cancel_reason: String,
    pub lines: Vec<OpenOrderLine>,
}

/// One cart line as the till stores it on the table. The kitchen-sent amount is NOT taken from here: it is carried
/// over from the stored lines (see [`Database::cafe_open_order_save_lines`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OpenOrderLineInput {
    pub product_id: String,
    pub sold_as_pack: bool,
    pub qty: i64,
    pub note: String,
    /// DataMatrix code of the cart line (`None` = not marked).
    pub marking_code: Option<String>,
    /// Combo slot picks of the cart line (empty = default components / not a combo).
    pub combo_picks: Vec<super::combos::ComboSlotPick>,
}

/// Lines with something the kitchen has not seen yet, with that remainder (same unit as the line).
pub fn unsent_lines(order: &OpenOrder) -> Vec<(&OpenOrderLine, i64)> {
    order.lines.iter().map(|l| (l, l.unsent_qty())).filter(|(_, q)| *q > 0).collect()
}

/// One open line of a kitchen round recorded as sent: the stored line's id (so a modifier option or a dish that
/// appears twice is marked on the RIGHT line), with (product, pack) as the fallback when that line was replaced in
/// the meantime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentLine {
    pub line_id: String,
    pub product_id: String,
    pub sold_as_pack: bool,
    pub qty: i64,
}

impl SentLine {
    /// The whole unsent remainder of `line`.
    pub fn of(line: &OpenOrderLine, qty: i64) -> Self {
        SentLine { line_id: line.id.clone(), product_id: line.product_id.clone(), sold_as_pack: line.sold_as_pack, qty }
    }
}

/// Every line with something unsent, as a snapshot to record after the print (see [`SentLine`]).
pub fn unsent_snapshot(order: &OpenOrder) -> Vec<SentLine> {
    unsent_lines(order).into_iter().map(|(l, q)| SentLine::of(l, q)).collect()
}

/// Adds `sent` to the stored `lines` (kept up to date in memory, so two entries of one product never count the
/// same unsent amount twice). An entry whose line id is still stored goes to that line; otherwise it is spread
/// over the lines of its (product, pack) in order. Never above a line's quantity.
fn add_sent_tx(conn: &Connection, lines: &mut [OpenOrderLine], sent: &[SentLine]) -> rusqlite::Result<()> {
    fn bump(conn: &Connection, l: &mut OpenOrderLine, want: i64) -> rusqlite::Result<i64> {
        let take = l.unsent_qty().min(want.max(0));
        if take > 0 {
            conn.execute(
                "UPDATE cafe_open_order_lines SET kitchen_sent_qty = MIN(qty, kitchen_sent_qty + ?1) WHERE id = ?2",
                params![take, l.id],
            )?;
            l.kitchen_sent_qty = (l.kitchen_sent_qty.clamp(0, l.qty.max(0)) + take).min(l.qty);
        }
        Ok(take.max(0))
    }
    let mut fallback: Vec<&SentLine> = Vec::new();
    for s in sent {
        let exact = lines.iter_mut().find(|l| {
            !s.line_id.is_empty() && l.id == s.line_id && l.product_id == s.product_id && l.sold_as_pack == s.sold_as_pack
        });
        match exact {
            Some(l) => {
                bump(conn, l, s.qty)?;
            }
            None => fallback.push(s),
        }
    }
    for s in fallback {
        let mut left = s.qty.max(0);
        for l in lines.iter_mut().filter(|l| l.product_id == s.product_id && l.sold_as_pack == s.sold_as_pack) {
            if left == 0 {
                break;
            }
            left -= bump(conn, l, left)?;
        }
    }
    Ok(())
}

/// True once any line of the order has been to the kitchen (the next round is a "QO'SHIMCHA").
pub fn any_sent(order: &OpenOrder) -> bool {
    order.lines.iter().any(|l| l.kitchen_sent_qty > 0)
}

/// Fingerprint of an order's line set (product, pack, qty, note, DataMatrix code — in stored order). The till
/// remembers it when it loads / saves a table, and compares before overwriting: a different value means a waiter
/// phone added dishes in between. The kitchen-sent amounts are left out on purpose (a kitchen round does not change what is billed).
/// Only compared within one running process.
pub fn lines_fingerprint(lines: &[OpenOrderLine]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    lines.len().hash(&mut h);
    for l in lines {
        l.product_id.hash(&mut h);
        l.sold_as_pack.hash(&mut h);
        l.qty.hash(&mut h);
        l.note.hash(&mut h);
        l.marking_code.hash(&mut h);
        super::combos::picks_key(&l.combo_picks).hash(&mut h);
    }
    h.finish()
}

pub(crate) fn clip(s: &str, max: usize) -> String {
    s.trim().chars().take(max).collect()
}

fn table_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<CafeTable> {
    Ok(CafeTable {
        id: r.get(0)?,
        label: r.get(1)?,
        zone: r.get(2)?,
        seats: r.get(3)?,
        sort_order: r.get(4)?,
        is_active: r.get::<_, i64>(5)? != 0,
    })
}

const TABLE_COLS: &str = "id, label, zone, seats, sort_order, is_active";
const ORDER_COLS: &str =
    "id, table_id, table_label, order_type, waiter, guests, note, opened_at, updated_at, status, cancel_reason";

fn order_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<OpenOrder> {
    Ok(OpenOrder {
        id: r.get(0)?,
        table_id: r.get(1)?,
        table_label: r.get(2)?,
        order_type: r.get(3)?,
        waiter: r.get(4)?,
        guests: r.get(5)?,
        note: r.get(6)?,
        opened_at: r.get(7)?,
        updated_at: r.get(8)?,
        status: r.get(9)?,
        cancel_reason: r.get(10)?,
        lines: Vec::new(),
    })
}

pub(crate) fn load_lines(conn: &Connection, order_id: &str) -> rusqlite::Result<Vec<OpenOrderLine>> {
    let mut stmt = conn.prepare(
        "SELECT id, product_id, sold_as_pack, qty, note, kitchen_sent_qty, added_at, marking_code, combo_picks
         FROM cafe_open_order_lines WHERE order_id = ?1 ORDER BY rowid",
    )?;
    let rows = stmt
        .query_map(params![order_id], |r| {
            Ok(OpenOrderLine {
                id: r.get(0)?,
                product_id: r.get(1)?,
                sold_as_pack: r.get::<_, i64>(2)? != 0,
                qty: r.get(3)?,
                note: r.get(4)?,
                kitchen_sent_qty: r.get(5)?,
                added_at: r.get(6)?,
                marking_code: r.get(7)?,
                combo_picks: super::combos::picks_from_key(&r.get::<_, String>(8)?),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub(crate) fn order_by_id(conn: &Connection, order_id: &str) -> rusqlite::Result<Option<OpenOrder>> {
    let order = conn
        .query_row(&format!("SELECT {ORDER_COLS} FROM cafe_open_orders WHERE id = ?1"), params![order_id], order_from_row)
        .optional()?;
    match order {
        Some(mut o) => {
            o.lines = load_lines(conn, &o.id)?;
            Ok(Some(o))
        }
        None => Ok(None),
    }
}

pub(crate) fn open_order_id_of_table(conn: &Connection, table_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT id FROM cafe_open_orders WHERE table_id = ?1 AND status = 'open' ORDER BY opened_at LIMIT 1",
        params![table_id],
        |r| r.get(0),
    )
    .optional()
}

pub(crate) fn active_table(conn: &Connection, table_id: &str) -> DbResult<CafeTable> {
    conn.query_row(
        &format!("SELECT {TABLE_COLS} FROM cafe_tables WHERE id = ?1 AND is_active = 1"),
        params![table_id],
        table_from_row,
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound("Stol topilmadi".into()))
}

pub(crate) fn require_open(conn: &Connection, order_id: &str) -> DbResult<()> {
    let status: Option<String> = conn
        .query_row("SELECT status FROM cafe_open_orders WHERE id = ?1", params![order_id], |r| r.get(0))
        .optional()?;
    match status.as_deref() {
        Some(STATUS_OPEN) => Ok(()),
        Some(_) => Err(DbError::Validation("Bu buyurtma yopilgan (to'langan yoki bekor qilingan)".into())),
        None => Err(DbError::NotFound("Ochiq buyurtma topilmadi".into())),
    }
}

/// Quantity in the kitchen's unit (the same rule as `CartLine::base_qty`): packs become pieces, weighed goods stay
/// in grams.
pub(crate) fn kitchen_units(qty: i64, sold_as_pack: bool, pack_qty: i64, is_weighed: bool) -> i64 {
    if is_weighed {
        qty
    } else if sold_as_pack && pack_qty > 1 {
        qty.saturating_mul(pack_qty)
    } else {
        qty
    }
}

/// Replaces the stored lines of an open order (`old` = the lines stored now) with the till's cart; see
/// [`Database::cafe_open_order_save_lines`] for the kitchen-sent carry-over rule.
fn replace_lines_tx(
    conn: &Connection,
    order_id: &str,
    old: &[OpenOrderLine],
    lines: &[OpenOrderLineInput],
    now: &str,
) -> rusqlite::Result<()> {
    let mut sent: HashMap<(String, bool), i64> = HashMap::new();
    let mut added: HashMap<(String, bool), String> = HashMap::new();
    for l in old {
        let key = (l.product_id.clone(), l.sold_as_pack);
        *sent.entry(key.clone()).or_insert(0) += l.kitchen_sent_qty.clamp(0, l.qty.max(0));
        added.entry(key).or_insert_with(|| l.added_at.clone());
    }
    conn.execute("DELETE FROM cafe_open_order_lines WHERE order_id = ?1", params![order_id])?;
    let kept: Vec<&OpenOrderLineInput> = lines.iter().filter(|l| l.qty > 0 && !l.product_id.trim().is_empty()).collect();
    // A line still at the same position with the same (product, pack) keeps ITS OWN sent amount: a modifier option
    // ("+ Pishloq") under two dishes, or one dish on two lines, must not swap "sent" between its lines. The rest of
    // the pool is spread first-lines-first as before. The total per (product, pack) never grows.
    let mut own: Vec<Option<i64>> = vec![None; kept.len()];
    for (i, l) in kept.iter().enumerate() {
        let key = (l.product_id.trim().to_string(), l.sold_as_pack);
        if let Some(o) = old.get(i).filter(|o| o.product_id == key.0 && o.sold_as_pack == key.1) {
            let pool = sent.get(&key).copied().unwrap_or(0);
            let take = o.kitchen_sent_qty.clamp(0, o.qty.max(0)).min(l.qty).min(pool).max(0);
            sent.insert(key, pool - take);
            own[i] = Some(take);
        }
    }
    for (i, l) in kept.iter().enumerate() {
        let key = (l.product_id.trim().to_string(), l.sold_as_pack);
        let line_sent = match own[i] {
            Some(take) => take,
            None => {
                let left = sent.get(&key).copied().unwrap_or(0);
                let take = left.min(l.qty).max(0);
                sent.insert(key.clone(), left - take);
                take
            }
        };
        let added_at = added.get(&key).cloned().unwrap_or_else(|| now.to_string());
        // Stored exactly as scanned (GS1 separators included); a blank code means "not marked".
        let marking_code = l.marking_code.as_deref().filter(|c| !c.trim().is_empty());
        conn.execute(
            "INSERT INTO cafe_open_order_lines (id, order_id, product_id, sold_as_pack, qty, note,
                                                kitchen_sent_qty, added_at, marking_code, combo_picks)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                new_id(),
                order_id,
                key.0,
                i64::from(l.sold_as_pack),
                l.qty,
                clip(&l.note, MAX_NOTE_CHARS),
                line_sent,
                added_at,
                marking_code,
                super::combos::picks_key(&l.combo_picks)
            ],
        )?;
    }
    conn.execute("UPDATE cafe_open_orders SET updated_at = ?1 WHERE id = ?2", params![now, order_id])?;
    Ok(())
}

/// Backstop INSIDE the checkout transaction (called by `insert_order_tx` before the open order is marked paid):
/// every dish still stored on the open order must be covered by the sale's items (per product, in kitchen units).
/// A dish a waiter phone added after the till last loaded the table would otherwise be marked paid without being
/// billed. Products removed from the catalog are ignored (the till cannot sell them). Not open -> nothing to check.
/// Returns the Uzbek message for the cashier when something is not covered.
pub(crate) fn uncovered_open_order_tx(conn: &Connection, sale_id: &str, open_order_id: &str) -> rusqlite::Result<Option<String>> {
    let status: Option<String> = conn
        .query_row("SELECT status FROM cafe_open_orders WHERE id = ?1", params![open_order_id], |r| r.get(0))
        .optional()?;
    if status.as_deref() != Some(STATUS_OPEN) {
        return Ok(None);
    }
    let mut sold: HashMap<String, i64> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT product_id, CASE WHEN is_weighed = 1 THEN input_qty ELSE base_qty END
             FROM sale_items WHERE sale_id = ?1",
        )?;
        let rows = stmt.query_map(params![sale_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (pid, q) = row?;
            let e = sold.entry(pid).or_insert(0);
            *e = e.saturating_add(q.max(0));
        }
    }
    let mut needed: Vec<(String, String, i64)> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT l.product_id, p.name, l.sold_as_pack, l.qty, p.pack_qty, p.is_weighed
             FROM cafe_open_order_lines l JOIN products p ON p.id = l.product_id
             WHERE l.order_id = ?1 AND p.is_active = 1
             ORDER BY l.rowid",
        )?;
        let rows = stmt.query_map(params![open_order_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)? != 0,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)? != 0,
            ))
        })?;
        for row in rows {
            let (pid, name, as_pack, qty, pack_qty, weighed) = row?;
            let units = kitchen_units(qty.max(0), as_pack, pack_qty, weighed);
            match needed.iter_mut().find(|(p, _, _)| p == &pid) {
                Some(n) => n.2 = n.2.saturating_add(units),
                None => needed.push((pid, name, units)),
            }
        }
    }
    for (pid, name, units) in needed {
        if units > sold.get(&pid).copied().unwrap_or(0) {
            return Ok(Some(format!(
                "Stolga telefondan yangi taom qo'shilgan (\"{name}\"), u chekda yo'q. Stolni qayta oching, tekshirib qayta to'lang"
            )));
        }
    }
    Ok(None)
}

impl Database {
    // ------------------------------------------------------------------ tables

    /// Tables in display order (zone, sort order, label). `include_inactive` also lists deleted ones.
    pub fn cafe_tables(&self, include_inactive: bool) -> DbResult<Vec<CafeTable>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {TABLE_COLS} FROM cafe_tables WHERE is_active = 1 OR ?1 = 1
                 ORDER BY sort_order, zone, label"
            ))?;
            let rows = stmt
                .query_map(params![i64::from(include_inactive)], table_from_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn cafe_table(&self, table_id: &str) -> DbResult<Option<CafeTable>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    &format!("SELECT {TABLE_COLS} FROM cafe_tables WHERE id = ?1"),
                    params![table_id],
                    table_from_row,
                )
                .optional()?)
        })
    }

    /// Adds or edits a table. The label is required and unique among active tables (case-insensitive). Renaming a
    /// table also renames its open order.
    pub fn cafe_table_upsert(&self, input: &CafeTableInput) -> DbResult<CafeTable> {
        let label = clip(&input.label, MAX_LABEL_CHARS);
        if label.is_empty() {
            return Err(DbError::Validation("Stol nomini kiriting (masalan: 5 yoki Ayvon-2)".into()));
        }
        let zone = clip(&input.zone, MAX_ZONE_CHARS);
        let seats = input.seats.clamp(0, MAX_SEATS);
        let id = input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let clash: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM cafe_tables WHERE is_active = 1 AND lower(label) = lower(?1) AND id <> ?2)",
                params![label, id.as_deref().unwrap_or("")],
                |r| r.get(0),
            )?;
            if clash {
                return Err(DbError::Validation(format!("\"{label}\" nomli stol allaqachon bor")));
            }
            let table_id = match &id {
                Some(existing) => {
                    let current = active_table(&tx, existing)?;
                    let sort_order = input.sort_order.unwrap_or(current.sort_order);
                    tx.execute(
                        "UPDATE cafe_tables SET label = ?1, zone = ?2, seats = ?3, sort_order = ?4 WHERE id = ?5",
                        params![label, zone, seats, sort_order, existing],
                    )?;
                    tx.execute(
                        "UPDATE cafe_open_orders SET table_label = ?1 WHERE table_id = ?2 AND status = 'open'",
                        params![label, existing],
                    )?;
                    existing.clone()
                }
                None => {
                    let sort_order = match input.sort_order {
                        Some(v) => v,
                        None => tx.query_row("SELECT COALESCE(MAX(sort_order), 0) + 1 FROM cafe_tables", [], |r| r.get(0))?,
                    };
                    let new = new_id();
                    tx.execute(
                        "INSERT INTO cafe_tables (id, label, zone, seats, sort_order, is_active)
                         VALUES (?1, ?2, ?3, ?4, ?5, 1)",
                        params![new, label, zone, seats, sort_order],
                    )?;
                    new
                }
            };
            let table = active_table(&tx, &table_id)?;
            super::config_sync::enqueue_current_tx(&tx, super::config_sync::KIND_TABLE, &table_id)?;
            tx.commit()?;
            Ok(table)
        })
    }

    /// Removes a table from the map (kept in the database for the history of its orders). A busy table cannot be
    /// removed: pay, move or cancel its order first.
    pub fn cafe_table_delete(&self, table_id: &str) -> DbResult<()> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            if open_order_id_of_table(&tx, table_id)?.is_some() {
                return Err(DbError::Validation("Stol band: avval buyurtmani yoping yoki boshqa stolga ko'chiring".into()));
            }
            let n = tx.execute("UPDATE cafe_tables SET is_active = 0 WHERE id = ?1 AND is_active = 1", params![table_id])?;
            if n == 0 {
                return Err(DbError::NotFound("Stol topilmadi".into()));
            }
            super::config_sync::enqueue_current_tx(&tx, super::config_sync::KIND_TABLE, table_id)?;
            tx.commit()?;
            Ok(())
        })
    }

    // ------------------------------------------------------------------ open orders

    /// Every open (unpaid) order with its lines, oldest first.
    pub fn cafe_open_orders(&self) -> DbResult<Vec<OpenOrder>> {
        self.with_conn(|conn| {
            let mut orders = {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {ORDER_COLS} FROM cafe_open_orders WHERE status = 'open' ORDER BY opened_at"
                ))?;
                let rows = stmt.query_map([], order_from_row)?.collect::<Result<Vec<_>, _>>()?;
                rows
            };
            for o in &mut orders {
                o.lines = load_lines(conn, &o.id)?;
            }
            Ok(orders)
        })
    }

    /// Any order (open, paid or cancelled) with its lines.
    pub fn cafe_open_order(&self, order_id: &str) -> DbResult<Option<OpenOrder>> {
        self.with_conn(|conn| Ok(order_by_id(conn, order_id)?))
    }

    /// The open order sitting on a table, if any.
    pub fn cafe_open_order_for_table(&self, table_id: &str) -> DbResult<Option<OpenOrder>> {
        self.with_conn(|conn| match open_order_id_of_table(conn, table_id)? {
            Some(id) => Ok(order_by_id(conn, &id)?),
            None => Ok(None),
        })
    }

    /// Opens a new (empty) order on a free table. A busy table is refused (one open order per table).
    pub fn cafe_open_order_create(&self, table_id: &str, waiter: &str) -> DbResult<OpenOrder> {
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let table = active_table(&tx, table_id)?;
            if open_order_id_of_table(&tx, table_id)?.is_some() {
                return Err(DbError::Validation(format!("Stol {} band", table.label)));
            }
            let id = new_id();
            tx.execute(
                "INSERT INTO cafe_open_orders (id, table_id, table_label, order_type, waiter, guests, note,
                                               opened_at, updated_at, status)
                 VALUES (?1, ?2, ?3, 'dine_in', ?4, 0, '', ?5, ?5, 'open')",
                params![id, table.id, table.label, clip(waiter, 60), now],
            )?;
            let order = order_by_id(&tx, &id)?.ok_or_else(|| DbError::NotFound("Ochiq buyurtma topilmadi".into()))?;
            tx.commit()?;
            Ok(order)
        })
    }

    /// Replaces the lines of an open order with the till's cart (lines with `qty <= 0` are skipped). The
    /// kitchen-sent amount is carried over from the stored lines per (product, pack) — a line at the same position
    /// keeps its own amount, the rest goes first lines first, never more than the new quantity — so editing the cart
    /// can never make the kitchen cook a dish twice. `added_at`
    /// of a product already on the order is kept.
    pub fn cafe_open_order_save_lines(&self, order_id: &str, lines: &[OpenOrderLineInput]) -> DbResult<()> {
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            require_open(&tx, order_id)?;
            let old = load_lines(&tx, order_id)?;
            replace_lines_tx(&tx, order_id, &old, lines, &now)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// [`Self::cafe_open_order_save_lines`], but only while the stored lines still have the [`lines_fingerprint`]
    /// `expected` (what the till last loaded / saved), checked in the same transaction: a waiter phone order that
    /// arrived in between is never overwritten. `Ok(None)` = the lines changed meanwhile, nothing was written;
    /// `Ok(Some(order))` = saved, the order as it is stored now.
    pub fn cafe_open_order_save_lines_checked(
        &self,
        order_id: &str,
        expected: u64,
        lines: &[OpenOrderLineInput],
    ) -> DbResult<Option<OpenOrder>> {
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            require_open(&tx, order_id)?;
            let old = load_lines(&tx, order_id)?;
            if lines_fingerprint(&old) != expected {
                return Ok(None);
            }
            replace_lines_tx(&tx, order_id, &old, lines, &now)?;
            let order = order_by_id(&tx, order_id)?.ok_or_else(|| DbError::NotFound("Ochiq buyurtma topilmadi".into()))?;
            tx.commit()?;
            Ok(Some(order))
        })
    }

    /// Records a kitchen round: every line of the order counts as fully sent.
    pub fn cafe_open_order_mark_sent(&self, order_id: &str) -> DbResult<()> {
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            require_open(&tx, order_id)?;
            tx.execute("UPDATE cafe_open_order_lines SET kitchen_sent_qty = qty WHERE order_id = ?1", params![order_id])?;
            tx.execute("UPDATE cafe_open_orders SET updated_at = ?1 WHERE id = ?2", params![now, order_id])?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Records a kitchen round that printed exactly `sent` = [(product, pack, qty)] (a snapshot taken before the
    /// print; the cart may have changed while the printer worked). Added to the lines of that product in order, never
    /// above a line's quantity.
    pub fn cafe_open_order_add_sent(&self, order_id: &str, sent: &[(String, bool, i64)]) -> DbResult<()> {
        let by_product: Vec<SentLine> = sent
            .iter()
            .map(|(p, pack, q)| SentLine { line_id: String::new(), product_id: p.clone(), sold_as_pack: *pack, qty: *q })
            .collect();
        self.cafe_open_order_add_sent_lines(order_id, &by_product)
    }

    /// Records a kitchen round that printed exactly `sent` (a snapshot of open lines taken before the print), each
    /// entry on its own stored line (see [`SentLine`]).
    pub fn cafe_open_order_add_sent_lines(&self, order_id: &str, sent: &[SentLine]) -> DbResult<()> {
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            require_open(&tx, order_id)?;
            let mut lines = load_lines(&tx, order_id)?;
            add_sent_tx(&tx, &mut lines, sent)?;
            tx.execute("UPDATE cafe_open_orders SET updated_at = ?1 WHERE id = ?2", params![now, order_id])?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Moves an open order to another (free, active) table.
    pub fn cafe_open_order_move(&self, order_id: &str, to_table_id: &str) -> DbResult<OpenOrder> {
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            require_open(&tx, order_id)?;
            let table = active_table(&tx, to_table_id)?;
            if let Some(busy) = open_order_id_of_table(&tx, to_table_id)? {
                if busy != order_id {
                    return Err(DbError::Validation(format!("Stol {} band", table.label)));
                }
            }
            tx.execute(
                "UPDATE cafe_open_orders SET table_id = ?1, table_label = ?2, updated_at = ?3 WHERE id = ?4",
                params![table.id, table.label, now, order_id],
            )?;
            // Kitchen screen cards of earlier rounds show the new table.
            super::prep::on_open_order_moved_tx(&tx, order_id, &table.label)?;
            let order = order_by_id(&tx, order_id)?.ok_or_else(|| DbError::NotFound("Ochiq buyurtma topilmadi".into()))?;
            tx.commit()?;
            Ok(order)
        })
    }

    /// Cancels an open order (the caller has checked the Ombor PIN). A reason is required.
    pub fn cafe_open_order_cancel(&self, order_id: &str, reason: &str) -> DbResult<()> {
        let reason = clip(reason, MAX_NOTE_CHARS);
        if reason.is_empty() {
            return Err(DbError::Validation("Bekor qilish sababini yozing".into()));
        }
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            require_open(&tx, order_id)?;
            tx.execute(
                "UPDATE cafe_open_orders SET status = ?1, cancel_reason = ?2, updated_at = ?3 WHERE id = ?4",
                params![STATUS_CANCELLED, reason, now, order_id],
            )?;
            // Its round cards leave the kitchen screen: nobody cooks a cancelled table.
            super::prep::on_open_order_cancelled_tx(&tx, order_id, &now)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Paid outside the normal checkout hook (the checkout itself marks it paid in its transaction).
    pub fn cafe_open_order_mark_paid(&self, order_id: &str) -> DbResult<()> {
        self.set_open_order_status(order_id, STATUS_PAID, "")
    }

    fn set_open_order_status(&self, order_id: &str, status: &str, reason: &str) -> DbResult<()> {
        let now = now_iso();
        self.with_conn(|conn| {
            require_open(conn, order_id)?;
            conn.execute(
                "UPDATE cafe_open_orders SET status = ?1, cancel_reason = ?2, updated_at = ?3 WHERE id = ?4",
                params![status, reason, now, order_id],
            )?;
            Ok(())
        })
    }

    /// The unsent remainder of an open order as a kitchen ticket record (no order number: `order_no = 0`, the
    /// ticket shows the table). Names and the "send to kitchen" flag come from the catalog / menu; quantities are in
    /// the kitchen's unit (packs as pieces). Lines already fully sent keep `qty == kitchen_sent_qty` (not printed).
    pub fn cafe_open_order_kitchen_round(&self, order: &OpenOrder) -> DbResult<CafeOrderRecord> {
        let now = now_iso();
        self.with_conn(|conn| {
            let mut lines = Vec::with_capacity(order.lines.len());
            for l in &order.lines {
                let info: Option<(String, i64, bool, bool)> = conn
                    .query_row(
                        "SELECT p.name, p.pack_qty, p.is_weighed, COALESCE(m.send_to_kitchen, 1)
                         FROM products p LEFT JOIN cafe_menu_items m ON m.product_id = p.id
                         WHERE p.id = ?1",
                        params![l.product_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0, r.get::<_, i64>(3)? != 0)),
                    )
                    .optional()?;
                let (name, pack_qty, weighed, to_kitchen) = info.unwrap_or_else(|| (l.product_id.clone(), 1, false, true));
                lines.push(CafeOrderLine {
                    product_id: l.product_id.clone(),
                    name,
                    qty: kitchen_units(l.qty, l.sold_as_pack, pack_qty, weighed),
                    note: l.note.clone(),
                    to_kitchen,
                    kitchen_sent_qty: kitchen_units(l.kitchen_sent_qty.clamp(0, l.qty.max(0)), l.sold_as_pack, pack_qty, weighed),
                    // Kombo: kassir / ofitsiant tanlagan tarkib (tanlovsiz -> standart; modul o'chiq yoki kombo emas -> bo'sh).
                    components: super::combos::components_for_conn(conn, &l.product_id, &l.combo_picks),
                });
            }
            Ok(CafeOrderRecord {
                id: order.id.clone(),
                sale_id: String::new(),
                order_no: 0,
                order_day: order_day_of(&now),
                order_type: order.order_type.clone(),
                table_label: order.table_label.clone(),
                note: order.note.clone(),
                service_charge_uzs: 0,
                kitchen_status: "pending".into(),
                created_at: now,
                lines,
                loyalty: None,
                delivery: None,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::orders::{CafeLineMeta, CafeOrderMeta};
    use crate::db::products::UpsertProductInput;
    use crate::db::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod};

    fn product(db: &Database, name: &str, barcode: &str, price: i64) -> String {
        db.upsert_product(UpsertProductInput {
            id: None,
            name: name.into(),
            barcode: barcode.into(),
            pack_barcode: None,
            category: "Taomlar".into(),
            pack_qty: 1,
            stock_qty: 50,
            min_stock_qty: 0,
            cost_price: price / 2,
            sale_price: price,
            pack_sale_price: None,
            is_marked: false,
        })
        .expect("product")
        .id
    }

    fn table(db: &Database, label: &str) -> CafeTable {
        db.cafe_table_upsert(&CafeTableInput { label: label.into(), seats: 4, ..Default::default() }).expect("table")
    }

    fn line(pid: &str, qty: i64) -> OpenOrderLineInput {
        OpenOrderLineInput { product_id: pid.into(), qty, ..Default::default() }
    }

    #[test]
    fn tables_crud_and_validation() {
        let db = Database::open_in_memory().unwrap();
        assert!(db.cafe_tables(false).unwrap().is_empty(), "shops have no tables");
        let t1 = table(&db, "1");
        let t2 = db
            .cafe_table_upsert(&CafeTableInput { label: " Ayvon-2 ".into(), zone: "Ayvon".into(), seats: 6, ..Default::default() })
            .unwrap();
        assert_eq!((t2.label.as_str(), t2.zone.as_str(), t2.seats), ("Ayvon-2", "Ayvon", 6));
        assert!(t2.sort_order > t1.sort_order, "new tables go last");
        assert!(db.cafe_table_upsert(&CafeTableInput { label: "  ".into(), ..Default::default() }).is_err());
        assert!(db.cafe_table_upsert(&CafeTableInput { label: "ayvon-2".into(), ..Default::default() }).is_err(), "duplicate label");

        let renamed = db
            .cafe_table_upsert(&CafeTableInput { id: Some(t1.id.clone()), label: "1A".into(), seats: 2, ..Default::default() })
            .unwrap();
        assert_eq!((renamed.id.as_str(), renamed.label.as_str(), renamed.seats), (t1.id.as_str(), "1A", 2));
        assert_eq!(db.cafe_tables(false).unwrap().len(), 2);

        // a busy table cannot be removed
        let o = db.cafe_open_order_create(&t2.id, "Ali").unwrap();
        assert!(db.cafe_table_delete(&t2.id).is_err());
        db.cafe_open_order_cancel(&o.id, "mijoz ketdi").unwrap();
        db.cafe_table_delete(&t2.id).unwrap();
        assert_eq!(db.cafe_tables(false).unwrap().len(), 1);
        assert_eq!(db.cafe_tables(true).unwrap().len(), 2, "kept for history");
        assert!(db.cafe_table_delete(&t2.id).is_err(), "already removed");
        // the label of a removed table can be used again
        table(&db, "Ayvon-2");
    }

    #[test]
    fn open_order_lifecycle_move_and_cancel() {
        let db = Database::open_in_memory().unwrap();
        let t5 = table(&db, "5");
        let t6 = table(&db, "6");
        let lavash = product(&db, "Lavash", "4780000001001", 28_000);

        let o = db.cafe_open_order_create(&t5.id, "Ali").unwrap();
        assert_eq!((o.table_label.as_str(), o.status.as_str(), o.order_type.as_str()), ("5", "open", "dine_in"));
        assert!(db.cafe_open_order_create(&t5.id, "Vali").is_err(), "one open order per table");
        assert_eq!(db.cafe_open_order_for_table(&t5.id).unwrap().map(|x| x.id), Some(o.id.clone()));

        db.cafe_open_order_save_lines(&o.id, &[line(&lavash, 2)]).unwrap();
        let moved = db.cafe_open_order_move(&o.id, &t6.id).unwrap();
        assert_eq!((moved.table_id.as_deref(), moved.table_label.as_str()), (Some(t6.id.as_str()), "6"));
        assert_eq!(moved.lines.len(), 1, "lines move with the order");
        assert!(db.cafe_open_order_for_table(&t5.id).unwrap().is_none(), "old table is free");

        // cannot move onto a busy table
        let other = db.cafe_open_order_create(&t5.id, "Vali").unwrap();
        assert!(db.cafe_open_order_move(&o.id, &t5.id).is_err());

        assert!(db.cafe_open_order_cancel(&other.id, "  ").is_err(), "reason required");
        db.cafe_open_order_cancel(&other.id, "xato ochilgan").unwrap();
        let c = db.cafe_open_order(&other.id).unwrap().unwrap();
        assert_eq!((c.status.as_str(), c.cancel_reason.as_str()), ("cancelled", "xato ochilgan"));
        assert!(db.cafe_open_order_save_lines(&other.id, &[line(&lavash, 1)]).is_err(), "closed orders are read-only");
        assert!(db.cafe_open_order_cancel(&other.id, "yana").is_err());

        db.cafe_open_order_mark_paid(&o.id).unwrap();
        assert_eq!(db.cafe_open_order(&o.id).unwrap().unwrap().status, "paid");
        assert!(db.cafe_open_orders().unwrap().is_empty());
    }

    #[test]
    fn unsent_delta_and_mark_sent() {
        let db = Database::open_in_memory().unwrap();
        let t = table(&db, "3");
        let lavash = product(&db, "Lavash", "4780000001002", 28_000);
        let hotdog = product(&db, "Hot-dog", "4780000001003", 15_000);
        let o = db.cafe_open_order_create(&t.id, "").unwrap();

        db.cafe_open_order_save_lines(&o.id, &[line(&lavash, 2), line(&hotdog, 1)]).unwrap();
        let cur = db.cafe_open_order(&o.id).unwrap().unwrap();
        assert!(!any_sent(&cur));
        let unsent: Vec<i64> = unsent_lines(&cur).iter().map(|(_, q)| *q).collect();
        assert_eq!(unsent, vec![2, 1]);

        // first round goes out
        db.cafe_open_order_mark_sent(&o.id).unwrap();
        let cur = db.cafe_open_order(&o.id).unwrap().unwrap();
        assert!(any_sent(&cur) && unsent_lines(&cur).is_empty());

        // one more lavash and a note: only the extra lavash is unsent; the sent amount survives the re-save
        let mut more = line(&lavash, 3);
        more.note = "piyozsiz".into();
        db.cafe_open_order_save_lines(&o.id, &[more, line(&hotdog, 1)]).unwrap();
        let cur = db.cafe_open_order(&o.id).unwrap().unwrap();
        let unsent: Vec<(String, i64)> = unsent_lines(&cur).iter().map(|(l, q)| (l.product_id.clone(), *q)).collect();
        assert_eq!(unsent, vec![(lavash.clone(), 1)]);
        assert_eq!(cur.lines[0].note, "piyozsiz");

        // the kitchen ticket record prints only the remainder
        let round = db.cafe_open_order_kitchen_round(&cur).unwrap();
        assert_eq!(round.order_no, 0);
        assert_eq!(round.table_label, "3");
        assert_eq!((round.lines[0].name.as_str(), round.lines[0].kitchen_qty()), ("Lavash", 1));
        assert_eq!(round.lines[1].kitchen_qty(), 0, "hot-dog was already cooked");
        let cfg = crate::hardware::receipt_config::ReceiptConfig::default();
        let text = String::from_utf8_lossy(&crate::cafe::kitchen::build_kitchen_round_escpos(&round, true, "Ali", &cfg)).to_string();
        assert!(text.contains("STOL 3") && text.contains("QO'SHIMCHA"), "{text}");
        assert!(text.contains(" 1 x  Lavash") && !text.contains("Hot-dog"), "{text}");
        assert!(!text.contains("BUYURTMA #0"), "unpaid round shows the table, not order 0: {text}");

        // a round recorded from a snapshot: only what was printed counts
        db.cafe_open_order_add_sent(&o.id, &[(lavash.clone(), false, 1)]).unwrap();
        assert!(unsent_lines(&db.cafe_open_order(&o.id).unwrap().unwrap()).is_empty());

        // reducing below the sent amount clamps it (never negative, never above qty)
        db.cafe_open_order_save_lines(&o.id, &[line(&lavash, 1), line(&hotdog, 1)]).unwrap();
        let cur = db.cafe_open_order(&o.id).unwrap().unwrap();
        assert_eq!((cur.lines[0].qty, cur.lines[0].kitchen_sent_qty), (1, 1));
        // removing a line and adding it back does not resurrect the sent amount
        db.cafe_open_order_save_lines(&o.id, &[line(&hotdog, 1)]).unwrap();
        db.cafe_open_order_save_lines(&o.id, &[line(&hotdog, 1), line(&lavash, 1)]).unwrap();
        let cur = db.cafe_open_order(&o.id).unwrap().unwrap();
        assert_eq!(unsent_lines(&cur).len(), 1);
    }

    #[test]
    fn sent_amounts_land_on_the_right_line() {
        let db = Database::open_in_memory().unwrap();
        let t = table(&db, "8");
        let lavash = product(&db, "Lavash", "4780000001102", 28_000);
        let cheese = product(&db, "Pishloq", "4780000001103", 3_000);
        let o = db.cafe_open_order_create(&t.id, "").unwrap();
        let cart = [line(&lavash, 1), line(&cheese, 1), line(&lavash, 1), line(&cheese, 2)];
        db.cafe_open_order_save_lines(&o.id, &cart).unwrap();
        let sent = |db: &Database| -> Vec<i64> {
            db.cafe_open_order(&o.id).unwrap().unwrap().lines.iter().map(|l| l.kitchen_sent_qty).collect()
        };
        let cur = db.cafe_open_order(&o.id).unwrap().unwrap();
        // by line id: only the SECOND cheese (the one under the second lavash)
        db.cafe_open_order_add_sent_lines(&o.id, &[SentLine::of(&cur.lines[3], 2)]).unwrap();
        assert_eq!(sent(&db), vec![0, 0, 0, 2]);
        // by product: two entries of one product never count the same unsent amount twice
        db.cafe_open_order_add_sent(&o.id, &[(lavash.clone(), false, 1), (lavash.clone(), false, 1)]).unwrap();
        assert_eq!(sent(&db), vec![1, 0, 1, 2]);
        // re-saving the same cart keeps each line's own amount (not first-cheese-first)
        db.cafe_open_order_save_lines(&o.id, &cart).unwrap();
        assert_eq!(sent(&db), vec![1, 0, 1, 2]);
        // a line id that no longer exists falls back to the product
        let gone = SentLine { line_id: "gone".into(), product_id: cheese.clone(), sold_as_pack: false, qty: 1 };
        db.cafe_open_order_add_sent_lines(&o.id, &[gone]).unwrap();
        assert_eq!(sent(&db), vec![1, 1, 1, 2]);
        assert!(unsent_snapshot(&db.cafe_open_order(&o.id).unwrap().unwrap()).is_empty());
    }

    #[test]
    fn paying_marks_the_order_paid_in_the_sale_transaction_and_prints_only_the_rest() {
        let db = Database::open_in_memory().unwrap();
        let t = table(&db, "7");
        let lavash = product(&db, "Lavash", "4780000001004", 28_000);
        let o = db.cafe_open_order_create(&t.id, "").unwrap();
        db.cafe_open_order_save_lines(&o.id, &[line(&lavash, 3)]).unwrap();
        db.cafe_open_order_add_sent(&o.id, &[(lavash.clone(), false, 2)]).unwrap();

        let shift = db.ensure_open_shift("Ali", 0).unwrap();
        let sale = db
            .complete_sale(CheckoutInput { price_list_id: String::new(),
                split: None,
                shift_id: shift.id,
                cashier_name: "Ali".into(),
                payment_method: PaymentMethod::Cash,
                customer_name: String::new(),
                customer_phone: String::new(),
                discount_uzs: 0,
                paid_uzs: 0,
                items: vec![CheckoutItemInput { product_id: lavash.clone(), sold_as_pack: false, input_qty: 3, marking_code: None, variant_id: None }],
                cafe: Some(CafeOrderMeta {
                    order_type: "dine_in".into(),
                    table_label: "7".into(),
                    lines: vec![CafeLineMeta { product_id: lavash.clone(), qty: 3, note: String::new(), kitchen_sent_qty: 2 }],
                    open_order_id: o.id.clone(),
                    ..CafeOrderMeta::default()
                }),
            })
            .unwrap();
        let rec = sale.cafe.clone().expect("cafe order");
        assert_eq!(rec.table_label, "7");
        assert_eq!((rec.lines[0].qty, rec.lines[0].kitchen_sent_qty, rec.lines[0].kitchen_qty()), (3, 2, 1));
        assert_eq!(db.cafe_open_order(&o.id).unwrap().unwrap().status, "paid");
        assert!(db.cafe_open_order_for_table(&t.id).unwrap().is_none(), "table is free after payment");
        // stored with the order: a later reprint prints only the rest too
        let stored = db.cafe_order_by_sale(&sale.id).unwrap().unwrap();
        assert_eq!(stored.lines[0].kitchen_sent_qty, 2);
        let text = String::from_utf8_lossy(&crate::cafe::kitchen::build_kitchen_ticket_escpos(
            "",
            &stored,
            "Ali",
            &crate::hardware::receipt_config::ReceiptConfig::default(),
        ))
        .to_string();
        assert!(text.contains(" 1 x  Lavash") && text.contains("QO'SHIMCHA") && text.contains("Stol: 7"), "{text}");

        // everything already cooked: nothing left for the kitchen
        let mut all_sent = stored.clone();
        all_sent.lines[0].kitchen_sent_qty = 3;
        assert!(!crate::cafe::kitchen::has_kitchen_lines(&all_sent));
    }

    fn phone_adds(db: &Database, table_id: &str, request: &str, pid: &str, qty: i64) {
        db.cafe_waiter_append(&crate::cafe::waiter::WaiterAppend {
            client_request_id: request.into(),
            table_id: table_id.into(),
            lines: vec![crate::cafe::waiter::WaiterLineInput { product_id: pid.into(), qty, ..Default::default() }],
            ..Default::default()
        })
        .expect("phone order");
    }

    #[test]
    fn checked_save_never_overwrites_lines_a_phone_added() {
        let db = Database::open_in_memory().unwrap();
        let t = table(&db, "8");
        let lavash = product(&db, "Lavash", "4780000001011", 28_000);
        let cola = product(&db, "Cola", "4780000001012", 9_000);
        let o = db.cafe_open_order_create(&t.id, "").unwrap();
        db.cafe_open_order_save_lines(&o.id, &[line(&lavash, 2)]).unwrap();
        let seen = lines_fingerprint(&db.cafe_open_order(&o.id).unwrap().unwrap().lines);

        phone_adds(&db, &t.id, "r-checked", &cola, 1);
        assert!(db.cafe_open_order_save_lines_checked(&o.id, seen, &[line(&lavash, 3)]).unwrap().is_none(), "stale: refused");
        let cur = db.cafe_open_order(&o.id).unwrap().unwrap();
        assert_eq!(cur.lines.len(), 2, "the phone's cola is still there");

        // a kitchen round does not change the fingerprint (nothing billed changed)
        let fp = lines_fingerprint(&cur.lines);
        db.cafe_open_order_add_sent(&o.id, &[(lavash.clone(), false, 1)]).unwrap();
        assert_eq!(lines_fingerprint(&db.cafe_open_order(&o.id).unwrap().unwrap().lines), fp);

        let saved = db.cafe_open_order_save_lines_checked(&o.id, fp, &[line(&lavash, 3), line(&cola, 1)]).unwrap().expect("saved");
        assert_eq!(saved.lines.iter().map(|l| (l.qty, l.kitchen_sent_qty)).collect::<Vec<_>>(), vec![(3, 1), (1, 0)]);
        assert_eq!(saved.id, o.id);
        assert!(db.cafe_open_order_save_lines_checked(&o.id, fp, &[line(&lavash, 1)]).unwrap().is_none(), "fp moved on");
    }

    #[test]
    fn paying_refuses_an_open_order_with_unbilled_phone_dishes() {
        let db = Database::open_in_memory().unwrap();
        let t = table(&db, "8");
        let lavash = product(&db, "Lavash", "4780000001021", 28_000);
        let cola = product(&db, "Cola", "4780000001022", 9_000);
        let o = db.cafe_open_order_create(&t.id, "").unwrap();
        db.cafe_open_order_save_lines(&o.id, &[line(&lavash, 2)]).unwrap();
        // the till loaded the table, then a phone added a cola
        phone_adds(&db, &t.id, "r-pay", &cola, 1);

        let shift = db.ensure_open_shift("Ali", 0).unwrap();
        let sell = |items: Vec<(String, i64)>| {
            db.complete_sale(CheckoutInput { price_list_id: String::new(),
                split: None,
                shift_id: shift.id.clone(),
                cashier_name: "Ali".into(),
                payment_method: PaymentMethod::Cash,
                customer_name: String::new(),
                customer_phone: String::new(),
                discount_uzs: 0,
                paid_uzs: 0,
                items: items
                    .into_iter()
                    .map(|(product_id, qty)| CheckoutItemInput { product_id, sold_as_pack: false, input_qty: qty, marking_code: None, variant_id: None })
                    .collect(),
                cafe: Some(CafeOrderMeta {
                    order_type: "dine_in".into(),
                    table_label: "8".into(),
                    open_order_id: o.id.clone(),
                    ..CafeOrderMeta::default()
                }),
            })
        };
        let err = sell(vec![(lavash.clone(), 2)]).expect_err("the cola is not on the receipt");
        assert!(err.to_string().contains("telefondan"), "{err}");
        assert_eq!(db.cafe_open_order(&o.id).unwrap().unwrap().status, "open", "the table stays open");
        assert_eq!(db.get_product_by_id(&lavash).unwrap().stock_qty, 50, "the whole sale rolled back");

        sell(vec![(lavash.clone(), 2), (cola.clone(), 1)]).expect("everything billed");
        assert_eq!(db.cafe_open_order(&o.id).unwrap().unwrap().status, "paid");
    }

    #[test]
    fn kitchen_rounds_share_one_lock_and_mark_the_order_in_flight() {
        use crate::cafe::kitchen::{round_in_flight, send_open_order_round, RoundInFlight, RoundResult};
        let db = Database::open_in_memory().unwrap();
        let t = table(&db, "9");
        let lavash = product(&db, "Lavash", "4780000001031", 28_000);
        let o = db.cafe_open_order_create(&t.id, "").unwrap();
        db.cafe_open_order_save_lines(&o.id, &[line(&lavash, 2)]).unwrap();

        assert!(!round_in_flight(&o.id));
        {
            let _kassa = RoundInFlight::begin(&o.id);
            let phone = RoundInFlight::begin(&o.id);
            assert!(round_in_flight(&o.id));
            drop(phone);
            assert!(round_in_flight(&o.id), "the other sender is still printing");
        }
        assert!(!round_in_flight(&o.id));

        let mut f = crate::cafe::features::CafeFeatures::preset("cafe");
        f.kitchen_printer = false;
        assert_eq!(send_open_order_round(&db, &f, &o.id, "Ali"), RoundResult::NotConfigured);
        assert_eq!(unsent_lines(&db.cafe_open_order(&o.id).unwrap().unwrap()).len(), 1, "nothing recorded");
        db.cafe_open_order_mark_sent(&o.id).unwrap();
        assert_eq!(send_open_order_round(&db, &f, &o.id, "Ali"), RoundResult::Nothing, "the snapshot is read inside the lock");
        assert!(!round_in_flight(&o.id), "released after the round");
    }

    #[test]
    fn open_orders_survive_a_reopen_of_the_database() {
        let dir = std::env::temp_dir().join(format!("baribiz-open-orders-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pos.db");
        let (order_id, lavash) = {
            let db = Database::open(&path).unwrap();
            let t = table(&db, "9");
            let lavash = product(&db, "Lavash", "4780000001005", 28_000);
            let o = db.cafe_open_order_create(&t.id, "Ali").unwrap();
            let mut l = line(&lavash, 2);
            l.note = "achchiq".into();
            db.cafe_open_order_save_lines(&o.id, &[l]).unwrap();
            db.cafe_open_order_mark_sent(&o.id).unwrap();
            (o.id, lavash)
        };
        let db = Database::open(&path).unwrap();
        let open = db.cafe_open_orders().unwrap();
        assert_eq!(open.len(), 1);
        let o = &open[0];
        assert_eq!(o.id, order_id);
        assert_eq!((o.table_label.as_str(), o.waiter.as_str()), ("9", "Ali"));
        assert_eq!(o.lines.len(), 1);
        let l = &o.lines[0];
        assert_eq!((l.product_id.as_str(), l.qty, l.kitchen_sent_qty, l.note.as_str()), (lavash.as_str(), 2, 2, "achchiq"));
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
