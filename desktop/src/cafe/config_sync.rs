//! Cafe configuration sync: menu tiles, modifier groups, dish <-> group links, recipes and tables travel as ONE generic
//! outbox event type `cafe_config`, so a dead kassa can be rebuilt from the cloud and a second kassa of the same shop
//! gets the same setup through the ordinary pull. Open (unpaid) orders are NOT part of it (they stay per kassa).
//!
//! Payload (`docs/SYNC_PROTOCOL.md`, "Cafe configuration"):
//! `{"kind": "menu_item"|"modifier_group"|"dish_modifiers"|"recipe"|"table"|"stop"|"combo"|"qr_menu"|"courier", "key": "<id>",
//!   "data": {...full current state of that entity...} | null, "updated_at": "<rfc3339>"}`
//! `data = null` means deleted. Last writer wins per `(kind, key)` by `updated_at`: every kassa keeps the newest
//! timestamp it has stored for an entity in `cafe_config_versions` (local edits AND applied remote events), an older
//! event changes nothing. A local edit is always stamped later than the version this kassa already holds, so a kassa
//! whose clock is a bit behind still wins with its own newer edit.
//!
//! Keys: `menu_item` / `dish_modifiers` / `recipe` / `stop` (stop-list, [`super::stop_list`]) = the dish product id, `modifier_group` = group id, `table` = table
//! id. Product ids are shared by every kassa of a shop (products sync), so references hold. An event that refers to a
//! product (or a modifier group) this kassa does not know yet is DEFERRED like a stock event of an unknown product:
//! nothing is written, it is retried after the next product update and at the start of every pull cycle (dropped with
//! a WARN entry after 30 days). Applying never queues anything (no echo).
use crate::db::remote::RemoteOutcome;
use crate::db::{enqueue_outbox, DbError, DbResult};
use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::collections::HashSet;

pub const EVENT_TYPE: &str = "cafe_config";
pub const KIND_MENU_ITEM: &str = "menu_item";
pub const KIND_MODIFIER_GROUP: &str = "modifier_group";
pub const KIND_DISH_MODIFIERS: &str = "dish_modifiers";
pub const KIND_RECIPE: &str = "recipe";
pub const KIND_TABLE: &str = "table";
/// Stop-list entry of a dish ([`super::stop_list`]); `data = null` = not stopped.
pub const KIND_STOP: &str = "stop";
/// Combo set definition (key = combo product id), see [`super::combos`].
pub const KIND_COMBO: &str = "combo";
/// Public QR menu settings (key "menu", data `{token, title}`), see [`super::qr_menu`].
pub const KIND_QR_MENU: &str = "qr_menu";
/// Delivery courier (key = lowercased name, data `{name, sort_order}`), see [`super::delivery`]. Older kassas do not
/// know this kind: their pull reports the event as malformed (WARN entry) and skips it, nothing else happens.
pub const KIND_COURIER: &str = "courier";
/// Same limit as the server.
pub const MAX_KEY_CHARS: usize = 100;

/// Idempotent: called from `cafe::schema::migrate` on every start.
pub fn migrate_config_sync(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS cafe_config_versions (
            kind TEXT NOT NULL,
            key TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (kind, key)
        );",
    )
}

pub fn known_kind(kind: &str) -> bool {
    matches!(kind, KIND_MENU_ITEM | KIND_MODIFIER_GROUP | KIND_DISH_MODIFIERS | KIND_RECIPE | KIND_TABLE | KIND_STOP | KIND_COMBO | KIND_QR_MENU | KIND_COURIER)
}

// ------------------------------------------------------------------ versions

fn parse_ts(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw.trim()).ok().map(|d| d.with_timezone(&Utc))
}

fn stored_version(conn: &Connection, kind: &str, key: &str) -> DbResult<Option<DateTime<Utc>>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT updated_at FROM cafe_config_versions WHERE kind = ?1 AND key = ?2",
            params![kind, key],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw.as_deref().and_then(parse_ts))
}

fn set_version(conn: &Connection, kind: &str, key: &str, ts: &str) -> DbResult<()> {
    conn.execute(
        "INSERT INTO cafe_config_versions (kind, key, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(kind, key) DO UPDATE SET updated_at = excluded.updated_at",
        params![kind, key, ts],
    )?;
    Ok(())
}

// ------------------------------------------------------------------ outgoing

/// Queues a `cafe_config` event for one entity inside the caller's transaction (`data = None` = deleted) and records
/// its version locally. `updated_at` = now, or 1 ms after the version this kassa already holds when the clock is
/// behind it (a local edit must win over everything this kassa has seen).
pub(crate) fn enqueue_tx(tx: &Connection, kind: &str, key: &str, data: Option<Value>) -> DbResult<()> {
    if !known_kind(kind) {
        return Err(DbError::Validation(format!("cafe_config: noma'lum tur {kind}")));
    }
    let now = Utc::now();
    let stamp = match stored_version(tx, kind, key)? {
        Some(v) if v >= now => v + Duration::milliseconds(1),
        _ => now,
    };
    let updated_at = stamp.to_rfc3339();
    set_version(tx, kind, key, &updated_at)?;
    let payload = json!({
        "kind": kind,
        "key": key,
        "data": data.unwrap_or(Value::Null),
        "updated_at": updated_at,
    });
    enqueue_outbox(tx, EVENT_TYPE, &format!("{kind}:{key}"), &payload)
}

/// [`enqueue_tx`] with the entity's CURRENT state read from the local tables (call it after the change, inside the
/// same transaction).
pub(crate) fn enqueue_current_tx(tx: &Connection, kind: &str, key: &str) -> DbResult<()> {
    let data = match kind {
        KIND_MENU_ITEM => menu_item_data(tx, key)?,
        KIND_MODIFIER_GROUP => modifier_group_data(tx, key)?,
        KIND_DISH_MODIFIERS => Some(dish_modifiers_data(tx, key)?),
        KIND_RECIPE => recipe_data(tx, key)?,
        KIND_TABLE => table_data(tx, key)?,
        KIND_STOP => super::stop_list::stop_data(tx, key)?,
        KIND_COMBO => super::combos::combo_data(tx, key)?,
        KIND_QR_MENU => super::qr_menu::qr_menu_data(tx, key)?,
        KIND_COURIER => super::delivery::courier_data(tx, key)?,
        _ => return Err(DbError::Validation(format!("cafe_config: noma'lum tur {kind}"))),
    };
    enqueue_tx(tx, kind, key, data)
}

/// `cafe_menu_items` row of a product; `None` = no row (menu defaults).
fn menu_item_data(conn: &Connection, product_id: &str) -> DbResult<Option<Value>> {
    let row = conn
        .query_row(
            "SELECT sort_order, tile_color, is_visible, send_to_kitchen FROM cafe_menu_items WHERE product_id = ?1",
            params![product_id],
            |r| {
                Ok(json!({
                    "product_id": product_id,
                    "sort_order": r.get::<_, i64>(0)?,
                    "tile_color": r.get::<_, String>(1)?,
                    "is_visible": r.get::<_, i64>(2)? != 0,
                    "send_to_kitchen": r.get::<_, i64>(3)? != 0,
                }))
            },
        )
        .optional()?;
    Ok(row)
}

/// A group with its options (in order); `None` = the group does not exist.
fn modifier_group_data(conn: &Connection, group_id: &str) -> DbResult<Option<Value>> {
    let group = conn
        .query_row(
            "SELECT name, min_select, max_select, sort_order, is_active FROM cafe_modifier_groups WHERE id = ?1",
            params![group_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)? != 0,
                ))
            },
        )
        .optional()?;
    let Some((name, min_select, max_select, sort_order, is_active)) = group else { return Ok(None) };
    let mut stmt = conn.prepare(
        "SELECT product_id, sort_order FROM cafe_modifier_options WHERE group_id = ?1 ORDER BY sort_order, product_id",
    )?;
    let options = stmt
        .query_map(params![group_id], |r| {
            Ok(json!({"product_id": r.get::<_, String>(0)?, "sort_order": r.get::<_, i64>(1)?}))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some(json!({
        "id": group_id,
        "name": name,
        "min_select": min_select,
        "max_select": max_select,
        "sort_order": sort_order,
        "is_active": is_active,
        "options": options,
    })))
}

/// Groups attached to a dish, in popup order (empty list = none).
fn dish_modifiers_data(conn: &Connection, product_id: &str) -> DbResult<Value> {
    let mut stmt = conn.prepare(
        "SELECT group_id FROM cafe_product_modifier_groups WHERE product_id = ?1 ORDER BY sort_order, rowid",
    )?;
    let ids = stmt.query_map(params![product_id], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    Ok(json!({"product_id": product_id, "group_ids": ids}))
}

/// Recipe lines of a dish; `None` = no recipe.
fn recipe_data(conn: &Connection, product_id: &str) -> DbResult<Option<Value>> {
    let mut stmt = conn.prepare(
        "SELECT ingredient_id, qty_base FROM cafe_recipes WHERE product_id = ?1 ORDER BY ingredient_id",
    )?;
    let lines = stmt
        .query_map(params![product_id], |r| {
            Ok(json!({"ingredient_id": r.get::<_, String>(0)?, "qty_base": r.get::<_, i64>(1)?}))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if lines.is_empty() {
        return Ok(None);
    }
    Ok(Some(json!({"product_id": product_id, "lines": lines})))
}

/// A table row (a removed table is sent with `is_active: false`, it is never deleted); `None` = unknown id.
fn table_data(conn: &Connection, table_id: &str) -> DbResult<Option<Value>> {
    let row = conn
        .query_row(
            "SELECT label, zone, seats, sort_order, is_active FROM cafe_tables WHERE id = ?1",
            params![table_id],
            |r| {
                Ok(json!({
                    "id": table_id,
                    "label": r.get::<_, String>(0)?,
                    "zone": r.get::<_, String>(1)?,
                    "seats": r.get::<_, i64>(2)?,
                    "sort_order": r.get::<_, i64>(3)?,
                    "is_active": r.get::<_, i64>(4)? != 0,
                }))
            },
        )
        .optional()?;
    Ok(row)
}

// ------------------------------------------------------------------ incoming

/// A parsed, validated envelope.
struct Envelope<'a> {
    kind: &'a str,
    key: &'a str,
    updated_at: DateTime<Utc>,
    /// `None` = deleted.
    data: Option<&'a Map<String, Value>>,
}

fn bad(msg: impl Into<String>) -> DbError {
    DbError::Validation(format!("cafe_config: {}", msg.into()))
}

fn parse_envelope(payload: &Value) -> DbResult<Envelope<'_>> {
    let kind = payload.get("kind").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if !known_kind(kind) {
        return Err(bad(format!("noma'lum tur {kind:?}")));
    }
    let key = payload.get("key").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if key.is_empty() || key.chars().count() > MAX_KEY_CHARS {
        return Err(bad("key bo'sh yoki juda uzun"));
    }
    let updated_at = payload
        .get("updated_at")
        .and_then(Value::as_str)
        .and_then(parse_ts)
        .ok_or_else(|| bad("updated_at RFC3339 emas"))?;
    let data = match payload.get("data") {
        None => return Err(bad("data yo'q (o'chirish uchun null yuboriladi)")),
        Some(Value::Null) => None,
        Some(Value::Object(m)) => Some(m),
        Some(_) => return Err(bad("data obyekt yoki null bo'lishi kerak")),
    };
    Ok(Envelope { kind, key, updated_at, data })
}

fn d_str<'a>(d: &'a Map<String, Value>, k: &str) -> &'a str {
    d.get(k).and_then(Value::as_str).unwrap_or("")
}

fn d_i64(d: &Map<String, Value>, k: &str, default: i64) -> i64 {
    d.get(k).and_then(Value::as_i64).unwrap_or(default)
}

fn d_bool(d: &Map<String, Value>, k: &str, default: bool) -> bool {
    d.get(k).and_then(Value::as_bool).unwrap_or(default)
}

fn d_array<'a>(d: &'a Map<String, Value>, k: &str) -> &'a [Value] {
    d.get(k).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

fn product_exists(conn: &Connection, id: &str) -> DbResult<bool> {
    Ok(conn.query_row("SELECT EXISTS(SELECT 1 FROM products WHERE id = ?1)", params![id], |r| r.get(0))?)
}

fn group_exists(conn: &Connection, id: &str) -> DbResult<bool> {
    Ok(conn.query_row("SELECT EXISTS(SELECT 1 FROM cafe_modifier_groups WHERE id = ?1)", params![id], |r| r.get(0))?)
}

/// Pulled `cafe_config` event: writes the local tables (never queues anything). An event older than the stored
/// version is `Ignored`; one that refers to a product / group this kassa does not know yet is `Deferred` (its payload
/// pushed to `defer`, nothing written); an invalid payload is a `Validation` error (reported as malformed by the
/// caller). Every reference is checked BEFORE the first write, so a deferred event leaves no partial state.
pub(crate) fn apply_remote(conn: &Connection, payload: &Value, defer: &mut Vec<Value>) -> DbResult<RemoteOutcome> {
    let env = parse_envelope(payload)?;
    if env.kind == KIND_QR_MENU {
        // Not plain LWW: the token rotated last wins even from an older event (see qr_menu::apply_remote_qr_menu).
        let title_wins = stored_version(conn, env.kind, env.key)?.map_or(true, |local| local <= env.updated_at);
        let changed = super::qr_menu::apply_remote_qr_menu(conn, env.key, env.data, title_wins)?;
        if title_wins {
            set_version(conn, env.kind, env.key, &env.updated_at.to_rfc3339())?;
        }
        return Ok(if changed {
            RemoteOutcome::Applied { catalog_changed: true, warnings: Vec::new() }
        } else {
            RemoteOutcome::Ignored
        });
    }
    if let Some(local) = stored_version(conn, env.kind, env.key)? {
        if local > env.updated_at {
            return Ok(RemoteOutcome::Ignored);
        }
    }
    let applied = match env.kind {
        KIND_MENU_ITEM => apply_menu_item(conn, env.key, env.data)?,
        KIND_MODIFIER_GROUP => apply_modifier_group(conn, env.key, env.data)?,
        KIND_DISH_MODIFIERS => apply_dish_modifiers(conn, env.key, env.data)?,
        KIND_RECIPE => apply_recipe(conn, env.key, env.data)?,
        KIND_TABLE => apply_table(conn, env.key, env.data)?,
        KIND_STOP => super::stop_list::apply_remote_stop(conn, env.key, env.data)?,
        KIND_COMBO => super::combos::apply_remote_combo(conn, env.key, env.data)?,
        KIND_QR_MENU => super::qr_menu::apply_remote_qr_menu(conn, env.key, env.data, true)?,
        KIND_COURIER => super::delivery::apply_remote_courier(conn, env.key, env.data)?,
        _ => return Err(bad(format!("noma'lum tur {:?}", env.kind))),
    };
    if !applied {
        defer.push(payload.clone());
        return Ok(RemoteOutcome::Deferred);
    }
    set_version(conn, env.kind, env.key, &env.updated_at.to_rfc3339())?;
    // `catalog_changed` makes the kassa screens reload (menu tiles, popups, tables).
    Ok(RemoteOutcome::Applied { catalog_changed: true, warnings: Vec::new() })
}

/// Own-event recovery (restore from a backup): an own `cafe_config` event is re-applied when this kassa holds no
/// version of that entity or an older one. Unusable payloads are never recovered.
pub(crate) fn own_missing(conn: &Connection, payload: &Value) -> DbResult<bool> {
    let Ok(env) = parse_envelope(payload) else { return Ok(false) };
    Ok(match stored_version(conn, env.kind, env.key)? {
        Some(local) => local < env.updated_at,
        None => true,
    })
}

/// `Ok(false)` = deferred (unknown product).
fn apply_menu_item(conn: &Connection, product_id: &str, data: Option<&Map<String, Value>>) -> DbResult<bool> {
    let Some(d) = data else {
        conn.execute("DELETE FROM cafe_menu_items WHERE product_id = ?1", params![product_id])?;
        return Ok(true);
    };
    let color = d_str(d, "tile_color").trim();
    if !super::menu::valid_color(color) {
        return Err(bad(format!("tile_color {color:?}")));
    }
    if !product_exists(conn, product_id)? {
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO cafe_menu_items (product_id, sort_order, tile_color, is_visible, send_to_kitchen)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(product_id) DO UPDATE SET
            sort_order = excluded.sort_order,
            tile_color = excluded.tile_color,
            is_visible = excluded.is_visible,
            send_to_kitchen = excluded.send_to_kitchen",
        params![
            product_id,
            d_i64(d, "sort_order", 0),
            color,
            i64::from(d_bool(d, "is_visible", true)),
            i64::from(d_bool(d, "send_to_kitchen", true))
        ],
    )?;
    Ok(true)
}

/// `Ok(false)` = deferred (an option product is unknown). Hiding the option products from the menu travels as their
/// own `menu_item` events.
fn apply_modifier_group(conn: &Connection, group_id: &str, data: Option<&Map<String, Value>>) -> DbResult<bool> {
    let Some(d) = data else {
        conn.execute("DELETE FROM cafe_product_modifier_groups WHERE group_id = ?1", params![group_id])?;
        conn.execute("DELETE FROM cafe_modifier_options WHERE group_id = ?1", params![group_id])?;
        conn.execute("DELETE FROM cafe_modifier_groups WHERE id = ?1", params![group_id])?;
        return Ok(true);
    };
    let name = d_str(d, "name").trim();
    let min_select = d_i64(d, "min_select", 0);
    let max_select = d_i64(d, "max_select", 1);
    let mut options: Vec<(&str, i64)> = Vec::new();
    for o in d_array(d, "options") {
        let pid = o.get("product_id").and_then(Value::as_str).map(str::trim).unwrap_or("");
        if pid.is_empty() || options.iter().any(|(p, _)| *p == pid) {
            continue;
        }
        options.push((pid, o.get("sort_order").and_then(Value::as_i64).unwrap_or(0)));
    }
    super::modifiers::validate_group(name, min_select, max_select, options.len()).map_err(bad)?;
    for (pid, _) in &options {
        if !product_exists(conn, pid)? {
            return Ok(false);
        }
    }
    conn.execute(
        "INSERT INTO cafe_modifier_groups (id, name, min_select, max_select, sort_order, is_active)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            min_select = excluded.min_select,
            max_select = excluded.max_select,
            sort_order = excluded.sort_order,
            is_active = excluded.is_active",
        params![
            group_id,
            name,
            min_select,
            max_select,
            d_i64(d, "sort_order", 0),
            i64::from(d_bool(d, "is_active", true))
        ],
    )?;
    conn.execute("DELETE FROM cafe_modifier_options WHERE group_id = ?1", params![group_id])?;
    for (pid, sort_order) in &options {
        conn.execute(
            "INSERT INTO cafe_modifier_options (group_id, product_id, sort_order) VALUES (?1, ?2, ?3)",
            params![group_id, pid, sort_order],
        )?;
    }
    Ok(true)
}

/// `Ok(false)` = deferred (the dish or one of the groups is unknown).
fn apply_dish_modifiers(conn: &Connection, product_id: &str, data: Option<&Map<String, Value>>) -> DbResult<bool> {
    let mut ids: Vec<&str> = Vec::new();
    if let Some(d) = data {
        for g in d_array(d, "group_ids") {
            let gid = g.as_str().map(str::trim).unwrap_or("");
            if !gid.is_empty() && !ids.contains(&gid) {
                ids.push(gid);
            }
        }
    }
    if !ids.is_empty() {
        if !product_exists(conn, product_id)? {
            return Ok(false);
        }
        for gid in &ids {
            if !group_exists(conn, gid)? {
                return Ok(false);
            }
        }
    }
    conn.execute("DELETE FROM cafe_product_modifier_groups WHERE product_id = ?1", params![product_id])?;
    for (i, gid) in ids.iter().enumerate() {
        let order = i64::try_from(i).unwrap_or(i64::MAX / 10).saturating_mul(10);
        conn.execute(
            "INSERT INTO cafe_product_modifier_groups (product_id, group_id, sort_order) VALUES (?1, ?2, ?3)",
            params![product_id, gid, order],
        )?;
    }
    Ok(true)
}

/// `Ok(false)` = deferred (the dish or an ingredient is unknown).
fn apply_recipe(conn: &Connection, product_id: &str, data: Option<&Map<String, Value>>) -> DbResult<bool> {
    let mut lines: Vec<(&str, i64)> = Vec::new();
    if let Some(d) = data {
        let raw = d_array(d, "lines");
        if raw.len() > super::recipes::MAX_INGREDIENTS {
            return Err(bad("texnik kartada xomashyo juda ko'p"));
        }
        let mut seen: HashSet<&str> = HashSet::new();
        for l in raw {
            let iid = l.get("ingredient_id").and_then(Value::as_str).map(str::trim).unwrap_or("");
            let qty = l.get("qty_base").and_then(Value::as_i64).unwrap_or(0);
            if iid.is_empty() || iid == product_id || qty <= 0 || !seen.insert(iid) {
                return Err(bad(format!("texnik karta qatori noto'g'ri: {iid:?} x {qty}")));
            }
            lines.push((iid, qty));
        }
    }
    if !lines.is_empty() {
        if !product_exists(conn, product_id)? {
            return Ok(false);
        }
        for (iid, _) in &lines {
            if !product_exists(conn, iid)? {
                return Ok(false);
            }
        }
    }
    conn.execute("DELETE FROM cafe_recipes WHERE product_id = ?1", params![product_id])?;
    for (iid, qty) in &lines {
        conn.execute(
            "INSERT INTO cafe_recipes (product_id, ingredient_id, qty_base) VALUES (?1, ?2, ?3)",
            params![product_id, iid, qty],
        )?;
    }
    Ok(true)
}

/// Tables are never deleted (open orders and history refer to them): `data = null` or `is_active: false` hides one.
/// A rename also renames this kassa's open order on that table. Never deferred.
fn apply_table(conn: &Connection, table_id: &str, data: Option<&Map<String, Value>>) -> DbResult<bool> {
    let Some(d) = data else {
        conn.execute("UPDATE cafe_tables SET is_active = 0 WHERE id = ?1", params![table_id])?;
        return Ok(true);
    };
    let label: String = d_str(d, "label").trim().chars().take(super::open_orders::MAX_LABEL_CHARS).collect();
    if label.is_empty() {
        return Err(bad("stol nomi bo'sh"));
    }
    let zone: String = d_str(d, "zone").trim().chars().take(super::open_orders::MAX_ZONE_CHARS).collect();
    let seats = d_i64(d, "seats", 4).clamp(0, super::open_orders::MAX_SEATS);
    conn.execute(
        "INSERT INTO cafe_tables (id, label, zone, seats, sort_order, is_active) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(id) DO UPDATE SET
            label = excluded.label,
            zone = excluded.zone,
            seats = excluded.seats,
            sort_order = excluded.sort_order,
            is_active = excluded.is_active",
        params![table_id, label, zone, seats, d_i64(d, "sort_order", 0), i64::from(d_bool(d, "is_active", true))],
    )?;
    conn.execute(
        "UPDATE cafe_open_orders SET table_label = ?1 WHERE table_id = ?2 AND status = 'open'",
        params![label, table_id],
    )?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::menu::CafeMenuItemInput;
    use crate::cafe::modifiers::ModifierGroupInput;
    use crate::cafe::open_orders::CafeTableInput;
    use crate::cafe::recipes::RecipeLineInput;
    use crate::db::products::UpsertProductInput;
    use crate::db::remote::RemoteEvent;
    use crate::db::{Database, OutboxEvent};

    fn product(db: &Database, name: &str, barcode: &str) -> String {
        db.upsert_product(UpsertProductInput {
            id: None,
            name: name.into(),
            barcode: barcode.into(),
            pack_barcode: None,
            category: "Taomlar".into(),
            pack_qty: 1,
            stock_qty: 10,
            min_stock_qty: 0,
            cost_price: 1_000,
            sale_price: 3_000,
            pack_sale_price: None,
            is_marked: false,
        })
        .expect("product")
        .id
    }

    fn config_events(db: &Database) -> Vec<OutboxEvent> {
        db.fetch_pending_outbox(1000)
            .expect("outbox")
            .into_iter()
            .filter(|e| e.event_type == EVENT_TYPE)
            .collect()
    }

    fn last_config(db: &Database, kind: &str, key: &str) -> Value {
        config_events(db)
            .into_iter()
            .filter(|e| e.payload["kind"] == kind && e.payload["key"] == key)
            .last()
            .expect("cafe_config event")
            .payload
    }

    /// Replays every pending outbox event of `from` into `to` as pulled events of another kassa.
    fn replay(from: &Database, to: &Database) {
        for (i, e) in from.fetch_pending_outbox(1000).expect("outbox").into_iter().enumerate() {
            let ev = RemoteEvent {
                seq: i64::try_from(i).unwrap_or(0) + 1,
                event_id: e.id,
                device_id: "kassa-a".into(),
                event_type: e.event_type,
                entity_id: e.entity_id,
                payload: e.payload,
                created_at: e.created_at,
            };
            to.apply_remote_event(&ev, "kassa-b").expect("apply");
        }
    }

    fn apply(db: &Database, payload: &Value) -> RemoteOutcome {
        db.with_conn(|c| {
            let mut defer = Vec::new();
            apply_remote(c, payload, &mut defer)
        })
        .expect("apply_remote")
    }

    fn outbox_len(db: &Database) -> usize {
        db.fetch_pending_outbox(1000).expect("outbox").len()
    }

    #[test]
    fn every_config_save_queues_its_current_state() {
        let db = Database::open_in_memory().expect("db");
        let lavash = product(&db, "Lavash", "4780000009001");
        let cheese = product(&db, "Pishloq", "4780000009002");
        let meat = product(&db, "Go'sht", "4780000009003");

        db.cafe_menu_upsert(&CafeMenuItemInput {
            product_id: lavash.clone(),
            sort_order: 5,
            tile_color: "#FF0000".into(),
            ..Default::default()
        })
        .expect("menu");
        let p = last_config(&db, KIND_MENU_ITEM, &lavash);
        assert_eq!(p["data"]["tile_color"], "#FF0000");
        assert_eq!(p["data"]["sort_order"], 5);
        assert!(parse_ts(p["updated_at"].as_str().unwrap_or("")).is_some(), "{p}");

        let gid = db
            .cafe_modifier_group_save(
                &ModifierGroupInput { id: None, name: "Qo'shimcha".into(), min_select: 0, max_select: 1, sort_order: 0 },
                &[cheese.clone()],
            )
            .expect("group");
        let g = last_config(&db, KIND_MODIFIER_GROUP, &gid);
        assert_eq!(g["data"]["name"], "Qo'shimcha");
        assert_eq!(g["data"]["options"][0]["product_id"], cheese.as_str());
        // the option product is hidden from the menu: that travels too
        assert_eq!(last_config(&db, KIND_MENU_ITEM, &cheese)["data"]["is_visible"], false);

        db.cafe_set_product_modifier_groups(&lavash, &[gid.clone()]).expect("link");
        assert_eq!(last_config(&db, KIND_DISH_MODIFIERS, &lavash)["data"]["group_ids"][0], gid.as_str());

        db.cafe_set_recipe(&lavash, &[RecipeLineInput { ingredient_id: meat.clone(), qty_base: 2 }]).expect("recipe");
        assert_eq!(last_config(&db, KIND_RECIPE, &lavash)["data"]["lines"][0]["qty_base"], 2);
        db.cafe_set_recipe(&lavash, &[]).expect("clear recipe");
        assert!(last_config(&db, KIND_RECIPE, &lavash)["data"].is_null(), "cleared recipe = deleted");

        let t = db.cafe_table_upsert(&CafeTableInput { label: "5".into(), seats: 4, ..Default::default() }).expect("table");
        assert_eq!(last_config(&db, KIND_TABLE, &t.id)["data"]["label"], "5");
        db.cafe_table_delete(&t.id).expect("delete table");
        assert_eq!(last_config(&db, KIND_TABLE, &t.id)["data"]["is_active"], false);

        db.cafe_modifier_group_delete(&gid).expect("delete group");
        assert!(last_config(&db, KIND_MODIFIER_GROUP, &gid)["data"].is_null());
        assert_eq!(
            last_config(&db, KIND_DISH_MODIFIERS, &lavash)["data"]["group_ids"].as_array().map(Vec::len),
            Some(0),
            "the dish lost its link"
        );

        // a failed save queues nothing
        let before = config_events(&db).len();
        assert!(db.cafe_menu_upsert(&CafeMenuItemInput { product_id: "nope".into(), ..Default::default() }).is_err());
        assert!(db.cafe_table_upsert(&CafeTableInput { label: " ".into(), ..Default::default() }).is_err());
        assert_eq!(config_events(&db).len(), before);
    }

    #[test]
    fn a_second_kassa_gets_the_whole_setup_without_echo() {
        let a = Database::open_in_memory().expect("a");
        let b = Database::open_in_memory().expect("b");
        let lavash = product(&a, "Lavash", "4780000009101");
        let cola = product(&a, "Cola", "4780000009102");
        let cheese = product(&a, "Pishloq", "4780000009103");
        let meat = product(&a, "Go'sht", "4780000009104");
        a.cafe_menu_upsert(&CafeMenuItemInput { product_id: lavash.clone(), tile_color: "#00FF00".into(), ..Default::default() })
            .expect("menu");
        a.cafe_menu_upsert(&CafeMenuItemInput { product_id: cola.clone(), ..Default::default() }).expect("menu");
        assert!(a.cafe_menu_move(&cola, true).expect("move") || a.cafe_menu_move(&cola, false).expect("move"));
        let gid = a
            .cafe_modifier_group_save(
                &ModifierGroupInput { id: None, name: "Sous".into(), min_select: 1, max_select: 1, sort_order: 0 },
                &[cheese.clone()],
            )
            .expect("group");
        a.cafe_set_product_modifier_groups(&lavash, &[gid.clone()]).expect("link");
        a.cafe_set_recipe(&lavash, &[RecipeLineInput { ingredient_id: meat.clone(), qty_base: 3 }]).expect("recipe");
        let t = a.cafe_table_upsert(&CafeTableInput { label: "Ayvon-1".into(), zone: "Ayvon".into(), seats: 6, ..Default::default() })
            .expect("table");

        replay(&a, &b);
        assert_eq!(b.cafe_menu_item(&lavash).expect("read").map(|m| m.tile_color), Some("#00FF00".to_string()));
        assert_eq!(
            a.cafe_menu().expect("menu a").iter().map(|t| t.product_id.clone()).collect::<Vec<_>>(),
            b.cafe_menu().expect("menu b").iter().map(|t| t.product_id.clone()).collect::<Vec<_>>(),
            "same tiles in the same order"
        );
        assert_eq!(b.cafe_modifier_groups().expect("groups").len(), 1);
        assert_eq!(b.cafe_modifier_options(&gid).expect("options").len(), 1);
        assert_eq!(b.cafe_product_modifier_group_ids(&lavash).expect("links"), vec![gid.clone()]);
        assert_eq!(b.cafe_recipe(&lavash).expect("recipe").first().map(|l| l.qty_base), Some(3));
        let bt = b.cafe_table(&t.id).expect("table").expect("exists");
        assert_eq!((bt.label.as_str(), bt.zone.as_str(), bt.seats), ("Ayvon-1", "Ayvon", 6));
        assert!(config_events(&b).is_empty(), "applied config is never queued again");

        // replaying the same events again changes nothing (event ids are known)
        let before = outbox_len(&b);
        replay(&a, &b);
        assert_eq!(outbox_len(&b), before);
        assert_eq!(b.cafe_modifier_groups().expect("groups").len(), 1);
    }

    #[test]
    fn apply_remote_is_idempotent_last_writer_wins_and_never_queues() {
        let db = Database::open_in_memory().expect("db");
        let lavash = product(&db, "Lavash", "4780000009201");
        let base = outbox_len(&db);
        let ev = |color: &str, ts: &str| {
            json!({"kind": "menu_item", "key": lavash, "updated_at": ts,
                   "data": {"product_id": lavash, "sort_order": 1, "tile_color": color, "is_visible": true, "send_to_kitchen": false}})
        };
        let color = || db.cafe_menu_item(&lavash).expect("read").map(|m| m.tile_color);

        assert!(matches!(apply(&db, &ev("#111111", "2026-12-26T10:00:00Z")), RemoteOutcome::Applied { .. }));
        assert_eq!(color(), Some("#111111".to_string()));
        assert_eq!(db.cafe_menu_item(&lavash).expect("read").map(|m| m.send_to_kitchen), Some(false));
        // same event again: same state
        assert!(matches!(apply(&db, &ev("#111111", "2026-12-26T10:00:00Z")), RemoteOutcome::Applied { .. }));
        assert_eq!(color(), Some("#111111".to_string()));
        // older: ignored
        assert_eq!(apply(&db, &ev("#222222", "2026-12-26T09:00:00Z")), RemoteOutcome::Ignored);
        assert_eq!(color(), Some("#111111".to_string()));
        // newer (other offset, same instant + 1 h): wins
        assert!(matches!(apply(&db, &ev("#333333", "2026-12-26T16:00:00+05:00")), RemoteOutcome::Applied { .. }));
        assert_eq!(color(), Some("#333333".to_string()));
        assert_eq!(outbox_len(&db), base, "remote config is never queued");

        // a local edit after it is stamped later than the stored version, even with a remote clock far ahead
        assert!(matches!(apply(&db, &ev("#444444", "2099-01-01T00:00:00Z")), RemoteOutcome::Applied { .. }));
        db.cafe_menu_upsert(&CafeMenuItemInput { product_id: lavash.clone(), tile_color: "#555555".into(), ..Default::default() })
            .expect("local edit");
        let stamp = last_config(&db, KIND_MENU_ITEM, &lavash)["updated_at"].as_str().and_then(parse_ts);
        assert!(stamp.is_some_and(|s| s > parse_ts("2099-01-01T00:00:00Z").unwrap_or_else(Utc::now)), "{stamp:?}");
        assert_eq!(apply(&db, &ev("#444444", "2099-01-01T00:00:00Z")), RemoteOutcome::Ignored, "own newer edit stays");
        assert_eq!(color(), Some("#555555".to_string()));
    }

    #[test]
    fn remote_deletes_malformed_payloads_and_unknown_products() {
        let db = Database::open_in_memory().expect("db");
        let lavash = product(&db, "Lavash", "4780000009301");
        let cheese = product(&db, "Pishloq", "4780000009302");

        // group + link, then the group is deleted remotely: options and links go with it
        let group = json!({"kind": "modifier_group", "key": "g1", "updated_at": "2026-12-26T10:00:00Z",
            "data": {"id": "g1", "name": "Sous", "min_select": 0, "max_select": 1, "sort_order": 0, "is_active": true,
                     "options": [{"product_id": cheese, "sort_order": 0}]}});
        assert!(matches!(apply(&db, &group), RemoteOutcome::Applied { .. }));
        let link = json!({"kind": "dish_modifiers", "key": lavash, "updated_at": "2026-12-26T10:00:01Z",
            "data": {"product_id": lavash, "group_ids": ["g1"]}});
        assert!(matches!(apply(&db, &link), RemoteOutcome::Applied { .. }));
        assert_eq!(db.cafe_product_modifier_group_ids(&lavash).expect("links"), vec!["g1".to_string()]);
        let gone = json!({"kind": "modifier_group", "key": "g1", "updated_at": "2026-12-26T10:00:02Z", "data": null});
        assert!(matches!(apply(&db, &gone), RemoteOutcome::Applied { .. }));
        assert!(db.cafe_modifier_groups().expect("groups").is_empty());
        assert!(db.cafe_product_modifier_group_ids(&lavash).expect("links").is_empty());
        // the stale create arriving late does not resurrect it
        assert_eq!(apply(&db, &group), RemoteOutcome::Ignored);
        assert!(db.cafe_modifier_groups().expect("groups").is_empty());

        // menu tile delete
        let tile = json!({"kind": "menu_item", "key": lavash, "updated_at": "2026-12-26T10:00:00Z",
            "data": {"product_id": lavash, "sort_order": 0, "tile_color": "", "is_visible": false, "send_to_kitchen": true}});
        assert!(matches!(apply(&db, &tile), RemoteOutcome::Applied { .. }));
        assert!(db.cafe_menu_item(&lavash).expect("read").is_some());
        let tile_gone = json!({"kind": "menu_item", "key": lavash, "updated_at": "2026-12-26T10:00:05Z", "data": null});
        assert!(matches!(apply(&db, &tile_gone), RemoteOutcome::Applied { .. }));
        assert!(db.cafe_menu_item(&lavash).expect("read").is_none());

        // remote table removal hides it (kept for history)
        let table = json!({"kind": "table", "key": "t1", "updated_at": "2026-12-26T10:00:00Z",
            "data": {"id": "t1", "label": "7", "zone": "", "seats": 4, "sort_order": 1, "is_active": true}});
        assert!(matches!(apply(&db, &table), RemoteOutcome::Applied { .. }));
        assert_eq!(db.cafe_tables(false).expect("tables").len(), 1);
        let table_gone = json!({"kind": "table", "key": "t1", "updated_at": "2026-12-26T10:01:00Z", "data": null});
        assert!(matches!(apply(&db, &table_gone), RemoteOutcome::Applied { .. }));
        assert!(db.cafe_tables(false).expect("tables").is_empty());
        assert_eq!(db.cafe_tables(true).expect("tables").len(), 1);

        // unknown product: deferred, nothing written, no version stored (a later retry can still apply it)
        let unknown = json!({"kind": "recipe", "key": lavash, "updated_at": "2026-12-26T11:00:00Z",
            "data": {"product_id": lavash, "lines": [{"ingredient_id": "not-here-yet", "qty_base": 5}]}});
        let (out, deferred) = db
            .with_conn(|c| {
                let mut defer = Vec::new();
                let out = apply_remote(c, &unknown, &mut defer)?;
                Ok((out, defer.len()))
            })
            .expect("apply");
        assert_eq!((out, deferred), (RemoteOutcome::Deferred, 1));
        assert!(db.cafe_recipe(&lavash).expect("recipe").is_empty());

        // malformed payloads are validation errors (the pull reports them as malformed, the cursor moves on)
        for bad_payload in [
            json!({"kind": "wifi", "key": "x", "updated_at": "2026-12-26T10:00:00Z", "data": null}),
            json!({"kind": "table", "key": "", "updated_at": "2026-12-26T10:00:00Z", "data": null}),
            json!({"kind": "table", "key": "t1", "updated_at": "kecha", "data": null}),
            json!({"kind": "table", "key": "t1", "updated_at": "2026-12-26T10:00:00Z"}),
            json!({"kind": "table", "key": "t1", "updated_at": "2026-12-26T12:00:00Z", "data": [1]}),
            json!({"kind": "table", "key": "t1", "updated_at": "2026-12-26T12:00:00Z", "data": {"label": " "}}),
            json!({"kind": "menu_item", "key": lavash, "updated_at": "2026-12-26T12:00:00Z", "data": {"tile_color": "red"}}),
        ] {
            let res = db.with_conn(|c| {
                let mut defer = Vec::new();
                apply_remote(c, &bad_payload, &mut defer)
            });
            assert!(matches!(res, Err(DbError::Validation(_))), "{bad_payload} -> {res:?}");
        }
    }

    #[test]
    fn pulled_config_for_an_unknown_product_is_applied_once_the_product_arrives() {
        let a = Database::open_in_memory().expect("a");
        let b = Database::open_in_memory().expect("b");
        let lavash = product(&a, "Lavash", "4780000009401");
        a.cafe_menu_upsert(&CafeMenuItemInput { product_id: lavash.clone(), tile_color: "#ABCDEF".into(), ..Default::default() })
            .expect("menu");
        let events = a.fetch_pending_outbox(1000).expect("outbox");
        let to_remote = |e: &OutboxEvent, seq: i64| RemoteEvent {
            seq,
            event_id: e.id.clone(),
            device_id: "kassa-a".into(),
            event_type: e.event_type.clone(),
            entity_id: e.entity_id.clone(),
            payload: e.payload.clone(),
            created_at: e.created_at.clone(),
        };
        // the config event arrives BEFORE the product (out of order)
        let config = events.iter().find(|e| e.event_type == EVENT_TYPE).expect("config event");
        assert_eq!(b.apply_remote_event(&to_remote(config, 10), "kassa-b").expect("apply"), RemoteOutcome::Deferred);
        assert!(b.cafe_menu_item(&lavash).expect("read").is_none());
        let upsert = events.iter().find(|e| e.event_type == "product_upsert").expect("product event");
        b.apply_remote_event(&to_remote(upsert, 11), "kassa-b").expect("apply product");
        assert_eq!(b.cafe_menu_item(&lavash).expect("read").map(|m| m.tile_color), Some("#ABCDEF".to_string()));
        assert!(config_events(&b).is_empty(), "no echo");
    }

    #[test]
    fn own_recovery_reapplies_only_missing_or_older_versions() {
        let db = Database::open_in_memory().expect("db");
        let p = json!({"kind": "table", "key": "t9", "updated_at": "2026-12-26T10:00:00Z",
            "data": {"id": "t9", "label": "9", "zone": "", "seats": 2, "sort_order": 0, "is_active": true}});
        assert!(db.with_conn(|c| own_missing(c, &p)).expect("check"), "no local version");
        assert!(matches!(apply(&db, &p), RemoteOutcome::Applied { .. }));
        assert!(!db.with_conn(|c| own_missing(c, &p)).expect("check"), "already there");
        assert!(!db.with_conn(|c| own_missing(c, &json!({"kind": "x"}))).expect("check"), "unusable payload");
    }
}
