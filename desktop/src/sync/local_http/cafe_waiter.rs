//! Embedded Wi-Fi server: waiter phone API (cafe phase 3). Contract:
//! `docs/superpowers/specs/2026-12-26-cafe-phase3-waiter-analytics.md` ("Lokal server HTTP shartnomasi").
//!
//! - `GET  /api/v1/cafe/menu`        menu by category + the modifier groups the dishes use
//! - `GET  /api/v1/cafe/tables`      tables with their open order (id, total, opened_at, waiter)
//! - `GET  /api/v1/cafe/orders/{id}` one OPEN order (paid / cancelled / unknown -> 404)
//! - `POST /api/v1/cafe/orders`      append to the table's open order (opens one), idempotent by
//!   `client_request_id`, optional kitchen round -> order JSON + `"kitchen":"printed|failed|skipped"`. A combo line
//!   may carry optional `combo_picks: [{slot_no, product_id}]` (validated against the definition; absent = default
//!   components, so older phones keep working). The menu lists swappable slots in `combo_slots`.
//!
//! Only answered when the shop is cafe / fast-food with the `tables` AND `waiter_app` modules on; otherwise every
//! `/api/v1/cafe/*` path is 404 (the phone then says the kassa needs updating / the module is off).
//! Runs on a blocking thread (see `handle_http_connection`), so the kitchen print may block here.
#![allow(unused_imports)]
use super::*;
use crate::cafe::features::CafeFeatures;
use crate::cafe::modifiers::ModifierGroupWithOptions;
use crate::cafe::open_orders::{any_sent, unsent_lines, OpenOrder, STATUS_OPEN};
use crate::cafe::waiter::{
    WaiterAppend, WaiterAppendOutcome, WaiterLineInput, KITCHEN_FAILED, KITCHEN_PENDING, KITCHEN_PRINTED,
    KITCHEN_SKIPPED,
};
use crate::cafe::stop_list::{blocked_message, StopReason};
use crate::cafe::combos::ComboSlotPick;
use std::collections::{HashMap, HashSet};

type RouteResult = (u16, &'static str, String);

const MAX_ORDER_LINES: usize = 100;
const MAX_LINE_QTY: i64 = 999;
const MAX_MODIFIERS_PER_LINE: usize = 40;
const MAX_REQUEST_ID_CHARS: usize = 64;
const MAX_COMBO_PICKS_PER_LINE: usize = 16;

fn not_found() -> RouteResult {
    (404, "Not Found", r#"{"error":"not found"}"#.to_string())
}

fn not_found_msg(message: &str) -> RouteResult {
    (404, "Not Found", serde_json::json!({"error": "not found", "message": message}).to_string())
}

fn validation(message: impl Into<String>) -> RouteResult {
    (
        422,
        "Unprocessable Entity",
        serde_json::json!({"error": "validation", "message": message.into()}).to_string(),
    )
}

fn internal(err: impl std::fmt::Display) -> RouteResult {
    (500, "Internal Server Error", serde_json::json!({"error": err.to_string()}).to_string())
}

/// cafe / fast-food + `tables` + `waiter_app`.
pub(crate) fn waiter_api_enabled(db: &Database) -> bool {
    let f = CafeFeatures::load(db);
    f.is_cafe() && f.tables && f.waiter_app
}

/// Every `/api/v1/cafe/*` request. Unknown paths and a disabled module are 404.
pub(crate) fn route_cafe_request(method: &str, path: &str, body: &[u8], db: &Database) -> RouteResult {
    if !waiter_api_enabled(db) {
        return not_found();
    }
    // Guest calls from table QR cards (module qr_call): `cafe_calls.rs`.
    if let Some(r) = super::cafe_calls::route_calls(method, path, db) {
        return r;
    }
    match (method, path) {
        ("GET", "/api/v1/cafe/menu") => menu_response(db),
        ("GET", "/api/v1/cafe/tables") => tables_response(db),
        ("POST", "/api/v1/cafe/orders") => post_order(body, db),
        ("GET", p) => match p.strip_prefix("/api/v1/cafe/orders/") {
            Some(raw) if !raw.is_empty() && !raw.contains('/') => order_response(db, &percent_decode(raw)),
            _ => not_found(),
        },
        _ => not_found(),
    }
}

/// RFC 3339 in Tashkent time (`2026-12-26T12:05:00+05:00`); an unparsable value is passed through.
pub(crate) fn tashkent_rfc3339(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|dt| {
            dt.with_timezone(&crate::db::tashkent_offset())
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
        })
        .unwrap_or_else(|_| iso.to_string())
}

/// The combo pick of a line with stored slot picks, resolved like checkout does (live definition, the picks'
/// add-time surcharges). `None` = no picks, not a combo, or combos off: the line is priced as a plain product, exactly
/// as before.
fn line_combo(db: &Database, product_id: &str, picks: &[ComboSlotPick], as_pack: bool) -> Option<crate::cafe::combos::ComboPick> {
    if picks.is_empty() {
        return None;
    }
    db.cafe_combo_live_pick(product_id, picks, as_pack).ok().flatten()
}

/// `(name, unit price, line total)` of an open-order line at today's catalog price (same rule as the kassa cart,
/// combo swaps' surcharges included). A product that disappeared shows its id and costs 0.
fn priced_line(db: &Database, product_id: &str, sold_as_pack: bool, qty: i64, picks: &[ComboSlotPick]) -> (String, i64, i64) {
    match db.get_product_by_id(product_id) {
        Ok(p) => {
            let as_pack = sold_as_pack && !p.is_weighed && p.pack_qty > 1;
            let name = p.name.clone();
            let combo = line_combo(db, product_id, picks, as_pack);
            let line = crate::app_state::CartLine { list_price: Default::default(), product: p, sold_as_pack: as_pack, qty, marking_code: None, note: String::new(), combo, variant_id: None };
            (name, line.unit_price(), line.line_total())
        }
        Err(_) => (product_id.to_string(), 0, 0),
    }
}

fn order_total(db: &Database, order: &OpenOrder) -> i64 {
    order.lines.iter().fold(0i64, |acc, l| {
        acc.saturating_add(priced_line(db, &l.product_id, l.sold_as_pack, l.qty, &l.combo_picks).2)
    })
}

pub(crate) fn order_json(db: &Database, order: &OpenOrder, kitchen: Option<&str>) -> serde_json::Value {
    let modifiers = db.cafe_modifier_product_ids().unwrap_or_default();
    let mut total = 0i64;
    let mut lines = Vec::with_capacity(order.lines.len());
    for l in &order.lines {
        let (name, price, line_total) = priced_line(db, &l.product_id, l.sold_as_pack, l.qty, &l.combo_picks);
        total = total.saturating_add(line_total);
        let mut line = serde_json::json!({
            "id": l.id,
            "product_id": l.product_id,
            "name": name,
            "qty": l.qty,
            "price": price,
            "note": l.note,
            "kitchen_sent_qty": l.kitchen_sent_qty.clamp(0, l.qty.max(0)),
            "is_modifier": modifiers.contains(&l.product_id),
        });
        // Combo line with picks: the chosen components (additive fields; plain lines keep the old shape).
        if let Some(pick) = line_combo(db, &l.product_id, &l.combo_picks, l.sold_as_pack) {
            line["combo_items"] = serde_json::json!(combo_names(&pick.components()));
            line["combo_picks"] = serde_json::json!(l.combo_picks);
        }
        lines.push(line);
    }
    let mut v = serde_json::json!({
        "id": order.id,
        "table_id": order.table_id.clone().unwrap_or_default(),
        "table_label": order.table_label,
        "waiter": order.waiter,
        "guests": order.guests,
        "note": order.note,
        "opened_at": tashkent_rfc3339(&order.opened_at),
        "total": total,
        "lines": lines,
    });
    if let (Some(k), Some(obj)) = (kitchen, v.as_object_mut()) {
        obj.insert("kitchen".into(), serde_json::Value::from(k));
    }
    v
}

// ------------------------------------------------------------------ GET menu

/// Stop-list fields of a menu item / option: `available: false` and `stop_reason` ("manual" | "auto") + `stop_label`
/// ("TUGADI" | "xomashyo tugadi") when the product is stopped. Not stopped (or module off): nothing is added.
fn mark_stopped(item: &mut serde_json::Value, stops: &HashMap<String, StopReason>, product_id: &str) {
    let (Some(reason), Some(obj)) = (stops.get(product_id), item.as_object_mut()) else { return };
    obj.insert("available".into(), serde_json::Value::from(false));
    obj.insert("stop_reason".into(), serde_json::Value::from(reason.wire()));
    obj.insert("stop_label".into(), serde_json::Value::from(reason.label()));
}

/// Stopped products for the phone (module off / shop / read error: empty, the phone then sees today's behaviour).
fn stopped_now(db: &Database) -> HashMap<String, StopReason> {
    db.cafe_stopped().unwrap_or_else(|err| {
        warn!(error = %err, "Stop-listni o'qib bo'lmadi");
        HashMap::new()
    })
}

fn group_json(g: &ModifierGroupWithOptions, stops: &HashMap<String, StopReason>) -> serde_json::Value {
    let options: Vec<serde_json::Value> = g
        .options
        .iter()
        .map(|o| {
            let mut v = serde_json::json!({
                "product_id": o.product_id,
                "name": o.name,
                "price": o.price,
                "available": !o.track_stock || o.stock_qty > 0,
            });
            mark_stopped(&mut v, stops, &o.product_id);
            v
        })
        .collect();
    serde_json::json!({
        "id": g.group.id,
        "name": g.group.name,
        "min_select": g.group.min_select,
        "max_select": g.group.max_select,
        "options": options,
    })
}

fn weighed_product_ids(db: &Database) -> HashSet<String> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare("SELECT id FROM products WHERE is_weighed = 1")?;
        let ids = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<HashSet<_>, _>>()?;
        Ok(ids)
    })
    .unwrap_or_default()
}

/// Visible menu (same as the kassa tiles) by category. Unavailable items are listed with `available: false`
/// (a stockless dish is always available, a tracked item while stock > 0). Weighed goods are left out (a phone
/// cannot weigh).
fn menu_response(db: &Database) -> RouteResult {
    let tiles = match db.cafe_menu() {
        Ok(t) => t,
        Err(err) => return internal(err),
    };
    let weighed = weighed_product_ids(db);
    let stops = stopped_now(db);
    let mut categories: Vec<(String, Vec<serde_json::Value>)> = Vec::new();
    let mut groups: Vec<serde_json::Value> = Vec::new();
    let mut seen_groups: HashSet<String> = HashSet::new();
    for t in tiles.iter().filter(|t| !weighed.contains(&t.product_id)) {
        let item_groups = db.modifier_groups_for(&t.product_id).unwrap_or_default();
        let group_ids: Vec<String> = item_groups.iter().map(|g| g.group.id.clone()).collect();
        for g in &item_groups {
            if seen_groups.insert(g.group.id.clone()) {
                groups.push(group_json(g, &stops));
            }
        }
        let mut item = serde_json::json!({
            "product_id": t.product_id,
            "name": t.name,
            "price": t.sale_price,
            "available": !t.track_stock || t.stock_qty > 0,
            "modifier_group_ids": group_ids,
        });
        mark_stopped(&mut item, &stops, &t.product_id);
        // Kombo: telefonda oddiy taom (standart tarkib bilan sotiladi, almashtirish faqat kassada). Tarkib nomlari
        // ma'lumot uchun; modul o'chiq / kombo emas -> maydon yo'q (javob avvalgidek).
        let comps = db
            .with_conn(|conn| Ok(crate::cafe::combos::default_components_conn(conn, &t.product_id)))
            .unwrap_or_default();
        if !comps.is_empty() {
            item["combo_items"] = serde_json::json!(combo_names(&comps));
            // Swappable slots for phones that can pick components (`combo_picks` in POST). Old phones ignore it and
            // keep ordering the default components.
            if let Ok(Some(def)) = db.cafe_combo(&t.product_id) {
                if def.has_swaps() {
                    item["combo_slots"] = combo_slots_json(&def, &stops);
                }
            }
        }
        let category = if t.category.trim().is_empty() { "Boshqa".to_string() } else { t.category.trim().to_string() };
        match categories.iter_mut().find(|(name, _)| *name == category) {
            Some((_, items)) => items.push(item),
            None => categories.push((category, vec![item])),
        }
    }
    let categories: Vec<serde_json::Value> = categories
        .into_iter()
        .map(|(name, items)| serde_json::json!({"name": name, "items": items}))
        .collect();
    (200, "OK", serde_json::json!({"categories": categories, "modifier_groups": groups}).to_string())
}

fn combo_names(comps: &[crate::cafe::combos::ComboComponentLine]) -> Vec<String> {
    comps.iter().map(|c| if c.qty > 1 { format!("{} x{}", c.name, c.qty) } else { c.name.clone() }).collect()
}

/// Menu `combo_slots`: every slot with its choices (index 0 = the default, surcharge 0). Deactivated swaps are left
/// out; a sold-out / stopped swap is listed with `available: false` (the POST refuses it).
fn combo_slots_json(def: &crate::cafe::combos::ComboDef, stops: &HashMap<String, StopReason>) -> serde_json::Value {
    let slots: Vec<serde_json::Value> = def
        .slots
        .iter()
        .map(|slot| {
            let choices: Vec<serde_json::Value> = slot
                .choices
                .iter()
                .enumerate()
                .filter(|(i, c)| *i == 0 || c.is_active)
                .map(|(i, c)| {
                    let mut v = serde_json::json!({
                        "product_id": c.product_id,
                        "name": c.name,
                        "surcharge": c.surcharge.max(0),
                        "is_default": i == 0,
                        "available": i == 0 || !c.track_stock || c.stock_qty > 0,
                    });
                    mark_stopped(&mut v, stops, &c.product_id);
                    v
                })
                .collect();
            serde_json::json!({"slot_no": slot.slot_no, "name": slot.label(), "qty": slot.qty, "choices": choices})
        })
        .collect();
    serde_json::Value::Array(slots)
}

// ------------------------------------------------------------------ GET tables / order

fn tables_response(db: &Database) -> RouteResult {
    let tables = match db.cafe_tables(false) {
        Ok(t) => t,
        Err(err) => return internal(err),
    };
    let orders = match db.cafe_open_orders() {
        Ok(o) => o,
        Err(err) => return internal(err),
    };
    let list: Vec<serde_json::Value> = tables
        .iter()
        .map(|t| match orders.iter().find(|o| o.table_id.as_deref() == Some(t.id.as_str())) {
            Some(o) => serde_json::json!({
                "id": t.id,
                "label": t.label,
                "zone": t.zone,
                "seats": t.seats,
                "open_order_id": o.id,
                "total": order_total(db, o),
                "opened_at": tashkent_rfc3339(&o.opened_at),
                "waiter": o.waiter,
            }),
            None => serde_json::json!({
                "id": t.id,
                "label": t.label,
                "zone": t.zone,
                "seats": t.seats,
                "open_order_id": serde_json::Value::Null,
                "total": 0,
                "opened_at": serde_json::Value::Null,
                "waiter": "",
            }),
        })
        .collect();
    (200, "OK", serde_json::json!({"tables": list}).to_string())
}

/// Only an OPEN order: a paid or cancelled one is gone for the waiter (404).
fn order_response(db: &Database, order_id: &str) -> RouteResult {
    match db.cafe_open_order(order_id.trim()) {
        Ok(Some(o)) if o.status == STATUS_OPEN => (200, "OK", order_json(db, &o, None).to_string()),
        Ok(_) => not_found_msg("Buyurtma topilmadi yoki yopilgan"),
        Err(err) => internal(err),
    }
}

// ------------------------------------------------------------------ POST order

#[derive(Debug, Deserialize)]
struct PostOrderBody {
    #[serde(default)]
    client_request_id: String,
    #[serde(default)]
    table_id: String,
    #[serde(default)]
    waiter: String,
    #[serde(default)]
    guests: i64,
    #[serde(default)]
    note: String,
    #[serde(default)]
    lines: Vec<PostOrderLine>,
    #[serde(default)]
    send_to_kitchen: bool,
}

#[derive(Debug, Deserialize)]
struct PostOrderLine {
    #[serde(default)]
    product_id: String,
    #[serde(default)]
    qty: i64,
    #[serde(default)]
    note: String,
    #[serde(default)]
    modifier_product_ids: Vec<String>,
    /// Combo dish only, optional: `[{slot_no, product_id}]`. Absent / empty = default components (old phones).
    #[serde(default)]
    combo_picks: Vec<ComboSlotPick>,
}

/// Upper limit of a group as the phone app reads it: `max_select <= 0` = no limit, never above the option count.
fn max_allowed(g: &ModifierGroupWithOptions) -> i64 {
    let n = i64::try_from(g.options.len()).unwrap_or(i64::MAX);
    if g.group.max_select <= 0 || g.group.max_select > n {
        n
    } else {
        g.group.max_select
    }
}

/// Lower limit as the phone app reads it: never negative, a `min > max` group is lowered to max.
fn min_allowed(g: &ModifierGroupWithOptions) -> i64 {
    g.group.min_select.max(0).min(max_allowed(g))
}

/// Checks the chosen options of one dish against its groups (the same rules and messages as the phone app):
/// every option must belong to one of the dish's groups, no option twice, each group within min..=max.
/// An option that sits in two groups of the dish counts for the first one that still has room.
pub(crate) fn validate_waiter_modifiers(
    dish: &str,
    groups: &[ModifierGroupWithOptions],
    picked: &[String],
) -> Result<(), String> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut counts = vec![0i64; groups.len()];
    for id in picked.iter().map(|s| s.trim()) {
        if !seen.insert(id) {
            return Err(format!("\"{dish}\": bir qo'shimcha ikki marta tanlangan"));
        }
        let candidates: Vec<usize> = groups
            .iter()
            .enumerate()
            .filter(|(_, g)| g.options.iter().any(|o| o.product_id == id))
            .map(|(i, _)| i)
            .collect();
        let Some(&first) = candidates.first() else {
            return Err(format!("\"{dish}\" taomiga bu qo'shimcha tegishli emas (menyuni yangilang)"));
        };
        let slot = candidates
            .iter()
            .copied()
            .find(|&i| counts.get(i).copied().unwrap_or(0) < max_allowed(&groups[i]))
            .unwrap_or(first);
        if let Some(c) = counts.get_mut(slot) {
            *c += 1;
        }
    }
    for (i, g) in groups.iter().enumerate() {
        let count = counts.get(i).copied().unwrap_or(0);
        let (min, max) = (min_allowed(g), max_allowed(g));
        if count < min {
            return Err(if min == 1 {
                format!("\"{}\": bittasini tanlang", g.group.name)
            } else {
                format!("\"{}\": kamida {min} ta tanlang", g.group.name)
            });
        }
        if count > max {
            return Err(format!("\"{}\": ko'pi bilan {max} ta tanlash mumkin", g.group.name));
        }
    }
    Ok(())
}

/// Validates the body against the catalog and expands it into open-order lines (dish, then its options with the
/// dish's quantity). `Err` = the 422 message.
fn expand_lines(db: &Database, lines: &[PostOrderLine]) -> Result<Vec<WaiterLineInput>, RouteResult> {
    if lines.is_empty() {
        return Err(validation("Buyurtmada taom yo'q"));
    }
    if lines.len() > MAX_ORDER_LINES {
        return Err(validation(format!("Bir buyurtmada ko'pi bilan {MAX_ORDER_LINES} ta qator bo'ladi")));
    }
    let stops = stopped_now(db);
    let mut out = Vec::new();
    for l in lines {
        let product_id = l.product_id.trim();
        if product_id.is_empty() {
            return Err(validation("Taom tanlanmagan"));
        }
        let product = match db.get_product_by_id(product_id) {
            Ok(p) => p,
            Err(DbError::NotFound(_)) | Err(DbError::Sqlite(rusqlite::Error::QueryReturnedNoRows)) => {
                return Err(validation("Taom topilmadi (menyuni yangilang)"));
            }
            Err(err) => return Err(internal(err)),
        };
        if !product.is_active {
            return Err(validation(format!("\"{}\" sotuvda yo'q (menyuni yangilang)", product.name)));
        }
        if product.is_weighed {
            return Err(validation(format!("\"{}\" tarozida sotiladi: kassada qo'shing", product.name)));
        }
        if !(1..=MAX_LINE_QTY).contains(&l.qty) {
            return Err(validation(format!("\"{}\": miqdor 1 dan {MAX_LINE_QTY} gacha bo'lishi kerak", product.name)));
        }
        if l.modifier_product_ids.len() > MAX_MODIFIERS_PER_LINE {
            return Err(validation(format!("\"{}\": qo'shimchalar juda ko'p", product.name)));
        }
        let groups = match db.modifier_groups_for(product_id) {
            Ok(g) => g,
            Err(err) => return Err(internal(err)),
        };
        validate_waiter_modifiers(&product.name, &groups, &l.modifier_product_ids).map_err(|m| validation(m))?;
        // Stop-list: a dish (or a chosen option) marked "TUGADI" since the phone loaded its menu is refused.
        if let Some(msg) = stop_rejection(db, &stops, product_id, &product.name, &l.modifier_product_ids) {
            return Err(validation(msg));
        }
        let combo_picks = waiter_combo_picks(db, &stops, product_id, &product.name, &l.combo_picks).map_err(|m| validation(m))?;
        out.push(WaiterLineInput { product_id: product_id.to_string(), qty: l.qty, note: l.note.clone(), combo_picks });
        for m in &l.modifier_product_ids {
            out.push(WaiterLineInput { product_id: m.trim().to_string(), qty: l.qty, note: String::new(), ..Default::default() });
        }
    }
    Ok(out)
}

/// The phone's optional combo choices of one dish, validated against the live definition
/// ([`crate::cafe::combos::validate_picks`]) and the stop-list. Returns the canonical pick the till's own picker
/// stores ([`crate::cafe::combos::ComboPick::slot_picks`]): only the swapped slots, each with its surcharge snapshot
/// taken NOW (the line keeps that price); defaults are dropped, so an all-default choice is `[]` and merges with a
/// phone line without picks and a till-added default combo. Empty when nothing was sent (default components, old
/// phones). Choices for a dish that is no combo (or combos off) are refused.
///
/// One stop rule with or without picks: every component the combo would be made of (the picked swap, or the slot
/// default where nothing was picked) must not be on the stop-list, else 422. A phone that sends no picks (an old app,
/// or a combo without swaps) is refused too when a default part is stopped: selling a stopped component is what the
/// stop-list exists to prevent; the message tells the waiter what to do (the till, or the updated app, can swap it).
fn waiter_combo_picks(
    db: &Database,
    stops: &HashMap<String, StopReason>,
    product_id: &str,
    dish: &str,
    picks: &[ComboSlotPick],
) -> Result<Vec<ComboSlotPick>, String> {
    if picks.len() > MAX_COMBO_PICKS_PER_LINE {
        return Err(format!("\"{dish}\": kombo tanlovlari juda ko'p"));
    }
    if picks.is_empty() && stops.is_empty() {
        return Ok(Vec::new()); // nothing to check: no combo reads for ordinary dishes
    }
    let def = if db.cafe_combos_active() { db.cafe_combo(product_id).ok().flatten() } else { None };
    let def = def.filter(|d| !d.slots.is_empty());
    let Some(def) = def else {
        if picks.is_empty() {
            return Ok(Vec::new()); // not a combo (or combos off): a plain dish, checked by `stop_rejection`
        }
        return Err(format!("\"{dish}\" kombo emas: tarkib tanlab bo'lmaydi (menyuni yangilang)"));
    };
    let valid = crate::cafe::combos::validate_picks(dish, &def, picks, |c| !c.track_stock || c.stock_qty > 0)?;
    let resolved = crate::cafe::combos::resolve_pick(&def, &valid);
    for item in &resolved.items {
        if let Some(reason) = stops.get(&item.product_id) {
            let hint = if !def.has_swaps() {
                "Buyurtmadan olib tashlang (menyuni yangilang)"
            } else if picks.is_empty() {
                "Kassada boshqa tarkib bilan qo'shing yoki ilovani yangilang"
            } else {
                "Boshqasini tanlang (menyuni yangilang)"
            };
            return Err(format!("{} (\"{dish}\" tarkibi). {hint}", blocked_message(&item.name, *reason)));
        }
    }
    Ok(resolved.slot_picks())
}

/// The 422 message when the dish or one of its options is on the stop-list (`None` = all sellable).
pub(crate) fn stop_rejection(
    db: &Database,
    stops: &HashMap<String, StopReason>,
    dish_id: &str,
    dish_name: &str,
    option_ids: &[String],
) -> Option<String> {
    if let Some(reason) = stops.get(dish_id) {
        return Some(format!("{}. Buyurtmadan olib tashlang (menyuni yangilang)", blocked_message(dish_name, *reason)));
    }
    for id in option_ids.iter().map(|s| s.trim()) {
        if let Some(reason) = stops.get(id) {
            let name = db.get_product_by_id(id).map(|p| p.name).unwrap_or_else(|_| id.to_string());
            return Some(format!(
                "{} (\"{dish_name}\" qo'shimchasi). Boshqasini tanlang (menyuni yangilang)",
                blocked_message(&name, *reason)
            ));
        }
    }
    None
}

/// The repeated / applied answer: the CURRENT order (whatever its status) + the kitchen result.
fn order_with_kitchen(db: &Database, order_id: &str, kitchen: &str) -> RouteResult {
    // A retry that arrives while the first request is still printing: nothing more to tell yet.
    let kitchen = if kitchen == KITCHEN_PENDING { KITCHEN_SKIPPED } else { kitchen };
    match db.cafe_open_order(order_id) {
        Ok(Some(o)) => (200, "OK", order_json(db, &o, Some(kitchen)).to_string()),
        Ok(None) => not_found_msg("Buyurtma topilmadi"),
        Err(err) => internal(err),
    }
}

fn post_order(body: &[u8], db: &Database) -> RouteResult {
    let req: PostOrderBody = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(err) => {
            return (
                400,
                "Bad Request",
                serde_json::json!({"error": "bad_request", "message": format!("Buyurtma ma'lumoti noto'g'ri: {err}")})
                    .to_string(),
            );
        }
    };
    let request_id = req.client_request_id.trim().to_string();
    if request_id.is_empty() || request_id.chars().count() > MAX_REQUEST_ID_CHARS {
        return validation("client_request_id noto'g'ri");
    }
    // A request seen before is answered as it was, even if the menu changed since (nothing is added again).
    match db.cafe_waiter_request(&request_id) {
        Ok(Some((order_id, kitchen))) => return order_with_kitchen(db, &order_id, &kitchen),
        Ok(None) => {}
        Err(err) => return internal(err),
    }
    let table_id = req.table_id.trim().to_string();
    if table_id.is_empty() {
        return validation("Stol tanlanmagan");
    }
    let lines = match expand_lines(db, &req.lines) {
        Ok(l) => l,
        Err(resp) => return resp,
    };
    let append = WaiterAppend {
        client_request_id: request_id.clone(),
        table_id,
        waiter: req.waiter.clone(),
        guests: req.guests,
        note: req.note.clone(),
        lines,
        send_to_kitchen: req.send_to_kitchen,
    };
    let order_id = match db.cafe_waiter_append(&append) {
        Ok(WaiterAppendOutcome::Applied { order_id }) => order_id,
        // Lost the race against the same request on another connection: answer like a retry.
        Ok(WaiterAppendOutcome::Repeated { order_id, kitchen }) => return order_with_kitchen(db, &order_id, &kitchen),
        Err(DbError::NotFound(msg)) => return not_found_msg(&msg),
        Err(DbError::Validation(msg)) => return validation(msg),
        Err(err) => return internal(err),
    };
    crate::cafe::waiter::bump_version();
    let kitchen = if req.send_to_kitchen { send_kitchen_round(db, &order_id, req.waiter.trim()) } else { KITCHEN_SKIPPED };
    if let Err(err) = db.cafe_waiter_set_kitchen(&request_id, kitchen) {
        warn!(error = %err, request = %request_id, "Ofitsiant so'rovining oshxona holatini yozib bo'lmadi");
    }
    crate::cafe::waiter::bump_version();
    order_with_kitchen(db, &order_id, kitchen)
}

/// The kassa's "Oshxonaga yuborish" for a phone order: prints the unsent remainder of EVERY line of the order and
/// records it as sent only when the ticket really went out. `skipped` = nothing new, no kitchen printer configured,
/// or drinks only (then recorded as sent without a ticket, like the kassa does). Blocking (spooler I/O).
/// Shares the kitchen lock with the kassa's button (`cafe::kitchen::send_open_order_round`): a phone and the kassa
/// sending the same table never print a line twice, and the kassa refuses payment while the round prints.
fn send_kitchen_round(db: &Database, order_id: &str, waiter: &str) -> &'static str {
    use crate::cafe::kitchen::RoundResult;
    let features = CafeFeatures::load(db);
    match crate::cafe::kitchen::send_open_order_round(db, &features, order_id, waiter) {
        RoundResult::Printed { .. } | RoundResult::ToScreen { record_err: None } => KITCHEN_PRINTED,
        RoundResult::ToScreen { record_err: Some(message) } => {
            warn!(order = %order_id, message = %message, "Ofitsiant buyurtmasi: oshxona ekraniga yozilmadi");
            KITCHEN_FAILED
        }
        RoundResult::Failed(message) => {
            warn!(order = %order_id, message = %message, "Ofitsiant buyurtmasi: oshxona cheki chiqmadi");
            KITCHEN_FAILED
        }
        RoundResult::Nothing | RoundResult::NotConfigured | RoundResult::DrinksOnly => KITCHEN_SKIPPED,
    }
}
