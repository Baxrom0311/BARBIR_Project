//! Cafe orders: a row in `cafe_orders` (daily number, order type, note, service charge, kitchen status) and its
//! kitchen lines, written in the SAME transaction as the sale.
use crate::db::{new_id, tashkent_offset, Database, DbError, DbResult};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

/// What the till sends with a cafe sale ([`crate::db::sales::CheckoutInput::cafe`]).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CafeOrderMeta {
    /// dine_in | takeaway | delivery
    pub order_type: String,
    pub table_label: String,
    pub note: String,
    /// Computed at the till; ADDED to the receipt total (0 <= charge <= 30% of the total after discount).
    pub service_charge_uzs: i64,
    /// Dish notes (product_id + qty + note).
    pub lines: Vec<CafeLineMeta>,
    /// Phase 2 (tables): the open table order this sale pays. Marked `paid` in the SAME transaction as the sale.
    /// Empty for fast-food sales.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub open_order_id: String,
    /// Phase 4 (combos): the cashier's swaps per combo line (index into `CheckoutInput.items`). A combo line without
    /// an entry is sold with its default components. Empty without combos.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub combos: Vec<super::combos::ComboLineInput>,
    /// Phase 4 (loyalty): the customer's phone and the bonus spent on this sale. `None` without the module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loyalty: Option<super::loyalty::LoyaltyUse>,
    /// Delivery (module `delivery`): customer phone, address, fee and payment of a `delivery` order. The fee is ADDED
    /// to the receipt total. `None` for every other order (and without the module).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<super::delivery::DeliveryInfo>,
    /// Split bill ("Alohida chek"): the open order lines (and quantities) this sale pays — only part of
    /// `open_order_id`. Non-empty -> the order is NOT marked paid as a whole; the quantities are taken off it in the
    /// checkout transaction ([`super::table_split::take_part_tx`]) and it is paid once nothing is left. Empty (every
    /// other sale) is not serialized.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_order_take: Vec<super::table_split::OpenOrderTake>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CafeLineMeta {
    pub product_id: String,
    pub qty: i64,
    pub note: String,
    /// Phase 2 (tables): how much of `qty` (same unit) already went to the kitchen before payment ("Oshxonaga
    /// yuborish"). The ticket after checkout prints only `qty - kitchen_sent_qty`. Fast-food: 0 (everything prints).
    #[serde(default)]
    pub kitchen_sent_qty: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CafeOrderRecord {
    pub id: String,
    pub sale_id: String,
    pub order_no: i64,
    pub order_day: String,
    pub order_type: String,
    pub table_label: String,
    pub note: String,
    pub service_charge_uzs: i64,
    pub kitchen_status: String,
    pub created_at: String,
    pub lines: Vec<CafeOrderLine>,
    /// Phase 4 (loyalty): receipt lines of a sale with bonus (spent / earned / balance). Filled at checkout and on
    /// reload from `cafe_loyalty_entries`; never serialized (the ledger syncs as its own `loyalty_entry` events).
    #[serde(skip)]
    pub loyalty: Option<super::loyalty::LoyaltyReceipt>,
    /// Delivery details of a `delivery` order (receipt, kitchen ticket, fiscal fee line, sync payload `cafe.delivery`).
    /// Omitted when `None`, so payloads of other orders are unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<super::delivery::DeliveryInfo>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CafeOrderLine {
    pub product_id: String,
    pub name: String,
    pub qty: i64,
    pub note: String,
    pub to_kitchen: bool,
    /// Already printed on an earlier (unpaid) kitchen round; the kitchen ticket prints `qty - kitchen_sent_qty`.
    /// Omitted from the sync payload when 0, so fast-food payloads are unchanged.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub kitchen_sent_qty: i64,
    /// Phase 4 (combos): the components of a combo line (printed under it on the receipt and the kitchen ticket,
    /// unpriced). Omitted when empty, so payloads without combos are unchanged.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<super::combos::ComboComponentLine>,
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

impl CafeOrderLine {
    /// What the kitchen still has to cook from this line (0 for drinks and fully sent lines).
    pub fn kitchen_qty(&self) -> i64 {
        if self.to_kitchen {
            (self.qty - self.kitchen_sent_qty.clamp(0, self.qty.max(0))).max(0)
        } else {
            0
        }
    }
}

pub const ORDER_TYPES: [&str; 3] = ["dine_in", "takeaway", "delivery"];
pub const KITCHEN_STATUSES: [&str; 4] = ["pending", "printed", "failed", "skipped"];

/// Outbox event type of a kitchen ticket result (docs/SYNC_PROTOCOL.md "Cafe analytics links"). Only cafe orders
/// produce it; other kassas ignore it on pull.
pub const KITCHEN_STATUS_EVENT: &str = "cafe_kitchen_status";

/// Payload of [`KITCHEN_STATUS_EVENT`]: `{order_id, sale_id, kitchen_status, updated_at}`.
pub fn kitchen_status_payload(order_id: &str, sale_id: &str, status: &str, updated_at: &str) -> serde_json::Value {
    serde_json::json!({
        "order_id": order_id,
        "sale_id": sale_id,
        "kitchen_status": status,
        "updated_at": updated_at,
    })
}

const MAX_NOTE_CHARS: usize = 200;
const MAX_TABLE_CHARS: usize = 40;

/// Printed label of an order type (receipts and kitchen tickets).
pub fn order_type_label(order_type: &str) -> &'static str {
    match order_type {
        "takeaway" => "OLIB KETISH",
        "delivery" => "YETKAZIB BERISH",
        _ => "SHU YERDA",
    }
}

/// "Xizmat haqi 10%" label of a receipt (printed and on-screen): the percent is recomputed from the stored charge
/// and the base (total after discount), rounded to the nearest whole percent. No base -> plain "Xizmat haqi".
pub fn service_charge_label(service_uzs: i64, base_uzs: i64) -> String {
    if base_uzs > 0 && service_uzs > 0 {
        format!("Xizmat haqi {}%", (service_uzs.saturating_mul(100) + base_uzs / 2) / base_uzs)
    } else {
        "Xizmat haqi".to_string()
    }
}

/// Unknown or empty order types are stored as `dine_in`.
pub fn normalize_order_type(order_type: &str) -> &'static str {
    match order_type.trim() {
        "takeaway" => "takeaway",
        "delivery" => "delivery",
        _ => "dine_in",
    }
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

/// Local (Asia/Tashkent) calendar day `YYYY-MM-DD` of an RFC3339 timestamp; today when it cannot be parsed.
/// Order numbers restart at 1 on every new local day.
pub fn order_day_of(now: &str) -> String {
    let tz = tashkent_offset();
    match DateTime::parse_from_rfc3339(now) {
        Ok(dt) => dt.with_timezone(&tz).format("%Y-%m-%d").to_string(),
        Err(_) => Utc::now().with_timezone(&tz).format("%Y-%m-%d").to_string(),
    }
}

/// Called INSIDE the checkout transaction (after the `sales` and `sale_items` rows are written, before the outbox).
/// The kitchen lines are the sale's own items (in cart order); dish notes from `meta.lines` are matched to them by
/// product (and quantity when several lines have the same product). `to_kitchen` comes from `cafe_menu_items`
/// (no menu row = goes to the kitchen, the column default).
///
/// Paying an open table order (`meta.open_order_id`): when the stored order still has dishes the sale does not
/// cover (a waiter phone added them after the till loaded the table) the whole sale is refused and rolls back,
/// instead of marking unbilled dishes paid.
pub fn insert_order_tx(
    tx: &rusqlite::Transaction,
    sale_id: &str,
    meta: &CafeOrderMeta,
    now: &str,
) -> rusqlite::Result<CafeOrderRecord> {
    insert_order_tx_with_components(tx, sale_id, meta, now, &[])
}

/// [`insert_order_tx`] where `components[i]` are the combo components of the sale's i-th item (cart order; empty =
/// not a combo). Stored with the kitchen line (`cafe_order_lines.components`).
pub(crate) fn insert_order_tx_with_components(
    tx: &rusqlite::Transaction,
    sale_id: &str,
    meta: &CafeOrderMeta,
    now: &str,
    components: &[Vec<super::combos::ComboComponentLine>],
) -> rusqlite::Result<CafeOrderRecord> {
    let open_order_id = meta.open_order_id.trim();
    // Split bill: only the named lines are paid (the rest stays on the table); otherwise the whole order.
    let partial = !open_order_id.is_empty() && !meta.open_order_take.is_empty();
    let part = if partial {
        Some(super::table_split::take_part_tx(tx, open_order_id, sale_id, &meta.open_order_take, now)?)
    } else {
        None
    };
    if !open_order_id.is_empty() && !partial {
        if let Some(message) = super::open_orders::uncovered_open_order_tx(tx, sale_id, open_order_id)? {
            return Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_ABORT),
                Some(message),
            ));
        }
    }
    let order_day = order_day_of(now);
    let order_no: i64 = tx.query_row(
        "SELECT COALESCE(MAX(order_no), 0) + 1 FROM cafe_orders WHERE order_day = ?1",
        params![order_day],
        |r| r.get(0),
    )?;
    let id = new_id();
    let order_type = normalize_order_type(&meta.order_type).to_string();
    let table_label = clip(&meta.table_label, MAX_TABLE_CHARS);
    let note = clip(&meta.note, MAX_NOTE_CHARS);
    let service_charge_uzs = meta.service_charge_uzs.max(0);
    // Delivery details only on a `delivery` order (checkout validated them already; normalized again here so a
    // direct caller cannot store a bad phone / empty address).
    let delivery = match meta.delivery.as_ref().filter(|_| order_type == "delivery") {
        Some(d) => Some(super::delivery::normalize(d).map_err(|e| {
            rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT), Some(e.to_string()))
        })?),
        None => None,
    };

    let items: Vec<(String, String, i64, bool)> = {
        let mut stmt = tx.prepare(
            "SELECT si.product_id, si.product_name,
                    CASE WHEN si.is_weighed = 1 THEN si.input_qty ELSE si.base_qty END,
                    COALESCE(m.send_to_kitchen, 1)
             FROM sale_items si
             LEFT JOIN cafe_menu_items m ON m.product_id = si.product_id
             WHERE si.sale_id = ?1
             ORDER BY si.rowid",
        )?;
        let rows = stmt
            .query_map(params![sale_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)? != 0))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };

    let mut used = vec![false; meta.lines.len()];
    let mut lines: Vec<CafeOrderLine> = Vec::with_capacity(items.len());
    for (idx, (product_id, name, qty, to_kitchen)) in items.into_iter().enumerate() {
        let pick = (0..meta.lines.len())
            .find(|&i| !used[i] && meta.lines[i].product_id == product_id && meta.lines[i].qty == qty)
            .or_else(|| (0..meta.lines.len()).find(|&i| !used[i] && meta.lines[i].product_id == product_id));
        let (line_note, mut sent) = match pick {
            Some(i) => {
                used[i] = true;
                (clip(&meta.lines[i].note, MAX_NOTE_CHARS), meta.lines[i].kitchen_sent_qty.clamp(0, qty.max(0)))
            }
            None => (String::new(), 0),
        };
        if let Some(p) = part.as_ref() {
            // Partial receipt: what was sent is decided in this transaction (sent units go with the paid part first).
            sent = p.sent_by_item.get(&idx).copied().unwrap_or(0).clamp(0, qty.max(0));
        }
        let comps = components.get(idx).cloned().unwrap_or_default();
        lines.push(CafeOrderLine { product_id, name, qty, note: line_note, to_kitchen, kitchen_sent_qty: sent, components: comps });
    }

    tx.execute(
        "INSERT INTO cafe_orders (
            id, sale_id, order_no, order_day, order_type, table_label, note,
            service_charge_uzs, kitchen_status, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', ?9)",
        params![id, sale_id, order_no, order_day, order_type, table_label, note, service_charge_uzs, now],
    )?;
    for line in &lines {
        tx.execute(
            "INSERT INTO cafe_order_lines (id, order_id, product_id, name, qty, note, to_kitchen, kitchen_sent_qty, components)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                new_id(),
                id,
                line.product_id,
                line.name,
                line.qty,
                line.note,
                i64::from(line.to_kitchen),
                line.kitchen_sent_qty,
                super::combos::components_to_db(&line.components)
            ],
        )?;
    }
    if let Some(d) = delivery.as_ref() {
        super::delivery::insert_tx(tx, sale_id, &id, d, now)?;
    }
    if !meta.open_order_id.trim().is_empty() && !partial {
        // The table is free the moment its order is paid (same transaction: no paid-but-still-open table).
        tx.execute(
            "UPDATE cafe_open_orders SET status = 'paid', updated_at = ?1 WHERE id = ?2 AND status = 'open'",
            params![now, meta.open_order_id.trim()],
        )?;
    }

    let record = CafeOrderRecord {
        id,
        sale_id: sale_id.to_string(),
        order_no,
        order_day,
        order_type,
        table_label,
        note,
        service_charge_uzs,
        kitchen_status: "pending".into(),
        created_at: now.to_string(),
        lines,
        loyalty: None,
        delivery,
    };
    // Kitchen screen / order board (phase 4): inert unless those modules are on; never fails the sale.
    // Earlier round cards follow the paid order only when the whole table is paid (a partial receipt leaves them).
    let relink = if part.as_ref().is_some_and(|p| !p.closed) { "" } else { meta.open_order_id.trim() };
    super::prep::on_paid_order_tx(tx, &record, relink);
    Ok(record)
}

const ORDER_COLS: &str = "id, sale_id, order_no, order_day, order_type, table_label, note,
    service_charge_uzs, kitchen_status, created_at";

fn order_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<CafeOrderRecord> {
    Ok(CafeOrderRecord {
        id: r.get(0)?,
        sale_id: r.get(1)?,
        order_no: r.get(2)?,
        order_day: r.get(3)?,
        order_type: r.get(4)?,
        table_label: r.get(5)?,
        note: r.get(6)?,
        service_charge_uzs: r.get(7)?,
        kitchen_status: r.get(8)?,
        created_at: r.get(9)?,
        lines: Vec::new(),
        loyalty: None,
        delivery: None,
    })
}

fn load_lines(conn: &Connection, order_id: &str) -> rusqlite::Result<Vec<CafeOrderLine>> {
    let mut stmt = conn.prepare(
        "SELECT product_id, name, qty, note, to_kitchen, kitchen_sent_qty, components FROM cafe_order_lines
         WHERE order_id = ?1 ORDER BY rowid",
    )?;
    let rows = stmt
        .query_map(params![order_id], |r| {
            Ok(CafeOrderLine {
                product_id: r.get(0)?,
                name: r.get(1)?,
                qty: r.get(2)?,
                note: r.get(3)?,
                to_kitchen: r.get::<_, i64>(4)? != 0,
                kitchen_sent_qty: r.get(5)?,
                components: super::combos::components_from_db(&r.get::<_, String>(6)?),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// The order of a sale (with lines), on an open connection. `None` for shop sales.
pub(crate) fn order_by_sale_conn(conn: &Connection, sale_id: &str) -> rusqlite::Result<Option<CafeOrderRecord>> {
    let order = conn
        .query_row(
            &format!("SELECT {ORDER_COLS} FROM cafe_orders WHERE sale_id = ?1"),
            params![sale_id],
            order_from_row,
        )
        .optional()?;
    match order {
        Some(mut o) => {
            o.lines = load_lines(conn, &o.id)?;
            // Loyalty receipt lines (reprint). A read problem only drops those lines, never the order.
            o.loyalty = super::loyalty::receipt_for_sale_conn(conn, sale_id).ok().flatten();
            // Delivery details (reprint, fiscal fee line). Same rule: a read problem only drops them.
            o.delivery = super::delivery::info_for_sale_conn(conn, sale_id).ok().flatten();
            Ok(Some(o))
        }
        None => Ok(None),
    }
}

impl Database {
    pub fn cafe_order_by_sale(&self, sale_id: &str) -> DbResult<Option<CafeOrderRecord>> {
        self.with_conn(|conn| Ok(order_by_sale_conn(conn, sale_id)?))
    }

    /// Today's (Tashkent day) orders, newest first.
    pub fn cafe_orders_today(&self, limit: i64) -> DbResult<Vec<CafeOrderRecord>> {
        let day = order_day_of(&crate::db::now_iso());
        self.with_conn(|conn| {
            let mut orders = {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {ORDER_COLS} FROM cafe_orders WHERE order_day = ?1
                     ORDER BY order_no DESC LIMIT ?2"
                ))?;
                let rows = stmt
                    .query_map(params![day, limit.max(1)], order_from_row)?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            };
            for o in &mut orders {
                o.lines = load_lines(conn, &o.id)?;
            }
            Ok(orders)
        })
    }

    /// `pending` | `printed` | `failed` | `skipped`; `printed` also stamps `kitchen_printed_at`.
    ///
    /// The sale (with `kitchen_status = "pending"`) is already in the outbox when the kitchen ticket is printed, so
    /// a CHANGED status is queued as its own `cafe_kitchen_status` event in the same transaction (see
    /// [`kitchen_status_payload`]); the server keeps the newest one (cafe analytics `kitchen_failed`).
    pub fn cafe_set_kitchen_status(&self, order_id: &str, status: &str) -> DbResult<()> {
        if !KITCHEN_STATUSES.contains(&status) {
            return Err(DbError::Validation(format!("Noma'lum oshxona holati: {status}")));
        }
        let now = crate::db::now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let prev: Option<(String, String)> = tx
                .query_row(
                    "SELECT sale_id, kitchen_status FROM cafe_orders WHERE id = ?1",
                    params![order_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((sale_id, prev_status)) = prev else {
                return Err(DbError::NotFound(format!("Buyurtma topilmadi: {order_id}")));
            };
            tx.execute(
                "UPDATE cafe_orders
                 SET kitchen_status = ?1,
                     kitchen_printed_at = CASE WHEN ?1 = 'printed' THEN ?2 ELSE kitchen_printed_at END
                 WHERE id = ?3",
                params![status, now, order_id],
            )?;
            if prev_status != status {
                crate::db::enqueue_outbox(
                    &tx,
                    KITCHEN_STATUS_EVENT,
                    order_id,
                    &kitchen_status_payload(order_id, &sale_id, status, &now),
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }
}
