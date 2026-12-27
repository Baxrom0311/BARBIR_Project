//! Cafe modifiers (phase 2, "M"): "Katta / kichik", "+ Pishloq" ... A modifier option is an ordinary product
//! (price, stock or stockless, fiscal data, profit all work through the existing paths) that is hidden from the
//! menu (`cafe_menu_items.is_visible = 0`). Groups of options are attached to dishes; tapping such a dish on the
//! kassa opens a popup and the chosen options are added to the cart as ordinary lines (shown as `+ Pishloq`).
//! Every change queues `cafe_config` events (`modifier_group`, `dish_modifiers`, `menu_item`, see
//! [`super::config_sync`]) in its transaction; inert for shops (tables stay empty, nothing reads them).
//! Contract: `docs/superpowers/specs/2026-12-26-cafe-phase2-design.md` ("M — Modifikatorlar").
use crate::db::{format_uzs, new_id, Database, DbError, DbResult};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Most options one group may require / allow.
pub const MAX_SELECT_LIMIT: i64 = 20;
const MAX_GROUP_NAME_CHARS: usize = 60;

/// Idempotent: called from `cafe::schema::migrate` on every start.
pub fn migrate_modifiers(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS cafe_modifier_groups (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            min_select INTEGER NOT NULL DEFAULT 0,
            max_select INTEGER NOT NULL DEFAULT 1,
            sort_order INTEGER NOT NULL DEFAULT 0,
            is_active INTEGER NOT NULL DEFAULT 1
        );

        CREATE TABLE IF NOT EXISTS cafe_modifier_options (
            group_id TEXT NOT NULL REFERENCES cafe_modifier_groups(id),
            product_id TEXT NOT NULL REFERENCES products(id),
            sort_order INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (group_id, product_id)
        );

        CREATE TABLE IF NOT EXISTS cafe_product_modifier_groups (
            product_id TEXT NOT NULL REFERENCES products(id),
            group_id TEXT NOT NULL REFERENCES cafe_modifier_groups(id),
            sort_order INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (product_id, group_id)
        );

        CREATE INDEX IF NOT EXISTS idx_cafe_modifier_options_product ON cafe_modifier_options(product_id);
        CREATE INDEX IF NOT EXISTS idx_cafe_product_modifier_groups_group ON cafe_product_modifier_groups(group_id);",
    )
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModifierGroup {
    pub id: String,
    pub name: String,
    pub min_select: i64,
    pub max_select: i64,
    pub sort_order: i64,
    pub is_active: bool,
    /// Number of options (any state) in the group.
    pub option_count: i64,
}

/// One option of a group (a product).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModifierOption {
    pub product_id: String,
    pub name: String,
    /// Price per piece, added to the receipt as its own line.
    pub price: i64,
    pub sort_order: i64,
    pub track_stock: bool,
    pub stock_qty: i64,
    /// On the stop-list (kassa popup only, set by [`apply_stop_list`]; never read from the database or JSON).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
}

impl ModifierOption {
    /// Can be sold right now: not stopped, and stock left or a stockless product while "Qoldiqsiz taomlar" is on.
    pub fn available(&self, sell_without_stock: bool) -> bool {
        !self.stopped && ((!self.track_stock && sell_without_stock) || self.stock_qty > 0)
    }
}

/// Kassa popup: options whose product is on the stop-list become unsellable (shown "Tugagan", can not be picked,
/// never pre-selected). `is_stopped` is empty / always false while the stop-list module is off.
pub fn apply_stop_list(groups: &mut [ModifierGroupWithOptions], is_stopped: impl Fn(&str) -> bool) {
    for g in groups.iter_mut() {
        for o in g.options.iter_mut() {
            o.stopped = is_stopped(&o.product_id);
        }
    }
}

/// A group with its sellable options (kassa popup).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModifierGroupWithOptions {
    pub group: ModifierGroup,
    pub options: Vec<ModifierOption>,
}

/// Create (`id = None`) or edit a group.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModifierGroupInput {
    pub id: Option<String>,
    pub name: String,
    pub min_select: i64,
    pub max_select: i64,
    pub sort_order: i64,
}

/// Product picked as a possible option in the admin search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModifierCandidate {
    pub product_id: String,
    pub name: String,
    pub price: i64,
}

// ------------------------------------------------------------------ pure helpers

/// Group rules (Uzbek messages for the admin panel): name 1..60 chars, 0 <= min <= max, 1 <= max <= 20, and the
/// group must offer at least `max(min, 1)` options.
pub fn validate_group(name: &str, min_select: i64, max_select: i64, option_count: usize) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Guruh nomini kiriting".into());
    }
    if name.chars().count() > MAX_GROUP_NAME_CHARS {
        return Err(format!("Guruh nomi juda uzun (ko'pi bilan {MAX_GROUP_NAME_CHARS} belgi)"));
    }
    if min_select < 0 {
        return Err("Minimal tanlov 0 dan kam bo'lmaydi".into());
    }
    if !(1..=MAX_SELECT_LIMIT).contains(&max_select) {
        return Err(format!("Maksimal tanlov 1 dan {MAX_SELECT_LIMIT} gacha bo'lishi kerak"));
    }
    if min_select > max_select {
        return Err("Minimal tanlov maksimaldan katta bo'lmaydi".into());
    }
    if option_count == 0 {
        return Err("Kamida bitta variant qo'shing".into());
    }
    let count = i64::try_from(option_count).unwrap_or(i64::MAX);
    if min_select > count {
        return Err(format!("Majburiy tanlov ({min_select}) variantlar sonidan ({count}) ko'p"));
    }
    Ok(())
}

/// Checks the cashier's choice: `selected[i]` = product ids chosen in `groups[i]`. Every id must be an option of
/// its group and every group's count must be within `min_select..=max_select`.
pub fn validate_selection(groups: &[ModifierGroupWithOptions], selected: &[Vec<String>]) -> Result<(), String> {
    for (i, g) in groups.iter().enumerate() {
        let picked: &[String] = selected.get(i).map(Vec::as_slice).unwrap_or(&[]);
        if let Some(bad) = picked.iter().find(|id| !g.options.iter().any(|o| &o.product_id == *id)) {
            return Err(format!("\"{}\" guruhida noma'lum variant: {bad}", g.group.name));
        }
        let unique: HashSet<&String> = picked.iter().collect();
        if unique.len() != picked.len() {
            return Err(format!("\"{}\": bir variant ikki marta tanlangan", g.group.name));
        }
        let n = i64::try_from(picked.len()).unwrap_or(i64::MAX);
        if n < g.group.min_select {
            return Err(format!("\"{}\": kamida {} ta tanlang", g.group.name, g.group.min_select));
        }
        if n > g.group.max_select {
            return Err(format!("\"{}\": ko'pi bilan {} ta tanlash mumkin", g.group.name, g.group.max_select));
        }
    }
    Ok(())
}

/// Popup tap on option `option_idx` of `group`. `max_select = 1` works as a radio button (a required radio group
/// keeps its choice when the selected option is tapped again), otherwise as a checkbox limited to `max_select`.
/// Sold-out options can only be unselected. Unknown indexes are ignored.
pub fn toggle_option(
    group: &ModifierGroupWithOptions,
    selected: &mut Vec<String>,
    option_idx: usize,
    sell_without_stock: bool,
) -> Result<(), String> {
    let Some(opt) = group.options.get(option_idx) else { return Ok(()) };
    if let Some(pos) = selected.iter().position(|id| id == &opt.product_id) {
        if !(group.group.max_select <= 1 && group.group.min_select >= 1) {
            selected.remove(pos);
        }
        return Ok(());
    }
    if !opt.available(sell_without_stock) {
        return Err(format!("Tugagan: {}", opt.name));
    }
    if group.group.max_select <= 1 {
        selected.clear();
        selected.push(opt.product_id.clone());
        return Ok(());
    }
    let n = i64::try_from(selected.len()).unwrap_or(i64::MAX);
    if n >= group.group.max_select {
        return Err(format!("\"{}\": ko'pi bilan {} ta tanlash mumkin", group.group.name, group.group.max_select));
    }
    selected.push(opt.product_id.clone());
    Ok(())
}

/// Pre-selection when the popup opens: a required single choice ("Hajmi") starts on its first available option.
pub fn default_selection(group: &ModifierGroupWithOptions, sell_without_stock: bool) -> Vec<String> {
    if group.group.min_select >= 1 && group.group.max_select == 1 {
        group
            .options
            .iter()
            .find(|o| o.available(sell_without_stock))
            .map(|o| vec![o.product_id.clone()])
            .unwrap_or_default()
    } else {
        Vec::new()
    }
}

/// Chosen option products in popup order (group by group, each group in its option order).
pub fn selected_in_order(groups: &[ModifierGroupWithOptions], selected: &[Vec<String>]) -> Vec<ModifierOption> {
    let mut out = Vec::new();
    for (i, g) in groups.iter().enumerate() {
        let Some(picked) = selected.get(i) else { continue };
        out.extend(g.options.iter().filter(|o| picked.contains(&o.product_id)).cloned());
    }
    out
}

/// Sum of the chosen options' prices (one piece each).
pub fn selection_total(groups: &[ModifierGroupWithOptions], selected: &[Vec<String>]) -> i64 {
    selected_in_order(groups, selected).iter().fold(0i64, |acc, o| acc.saturating_add(o.price.max(0)))
}

/// Popup hint under a group name: "Majburiy · 1 ta tanlang", "Ixtiyoriy · 3 tagacha".
pub fn selection_hint(min_select: i64, max_select: i64) -> String {
    if min_select <= 0 {
        if max_select <= 1 {
            "Ixtiyoriy · 1 ta".to_string()
        } else {
            format!("Ixtiyoriy · {max_select} tagacha")
        }
    } else if min_select == max_select {
        format!("Majburiy · {min_select} ta tanlang")
    } else {
        format!("Majburiy · {min_select}–{max_select} ta")
    }
}

/// Price shown on an option button: `+3 000` (free option -> `0`).
pub fn price_delta_text(price: i64) -> String {
    if price > 0 {
        format!("+{}", format_uzs(price))
    } else {
        "0".to_string()
    }
}

/// Cart row name of a modifier line: `+ Pishloq`.
pub fn cart_label(name: &str) -> String {
    format!("+ {}", name.trim())
}

/// Kitchen ticket line of a modifier: `  + Pishloq x1` (own line under the dish; linking to the dish is phase 3).
pub fn kitchen_line(name: &str, qty: i64) -> String {
    format!("  + {} x{}", name.trim(), qty)
}

// ------------------------------------------------------------------ database

const GROUP_COLS: &str = "g.id, g.name, g.min_select, g.max_select, g.sort_order, g.is_active,
    (SELECT COUNT(*) FROM cafe_modifier_options o WHERE o.group_id = g.id)";

fn group_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ModifierGroup> {
    Ok(ModifierGroup {
        id: r.get(0)?,
        name: r.get(1)?,
        min_select: r.get(2)?,
        max_select: r.get(3)?,
        sort_order: r.get(4)?,
        is_active: r.get::<_, i64>(5)? != 0,
        option_count: r.get(6)?,
    })
}

/// Options of a group in their order. `sellable_only` drops inactive, weighed and marked products (the popup adds
/// one piece through the normal cart path, which cannot ask for a weight or a DataMatrix code here).
fn options_of(conn: &Connection, group_id: &str, sellable_only: bool) -> rusqlite::Result<Vec<ModifierOption>> {
    let filter = if sellable_only { "AND p.is_active = 1 AND p.is_weighed = 0 AND p.is_marked = 0" } else { "" };
    let mut stmt = conn.prepare(&format!(
        "SELECT p.id, p.name, p.sale_price, o.sort_order, p.track_stock, p.stock_qty
         FROM cafe_modifier_options o
         JOIN products p ON p.id = o.product_id
         WHERE o.group_id = ?1 {filter}
         ORDER BY o.sort_order, p.name COLLATE NOCASE"
    ))?;
    let rows = stmt
        .query_map(params![group_id], |r| {
            Ok(ModifierOption {
                product_id: r.get(0)?,
                name: r.get(1)?,
                price: r.get(2)?,
                sort_order: r.get(3)?,
                track_stock: r.get::<_, i64>(4)? != 0,
                stock_qty: r.get(5)?,
                stopped: false,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn sort_value(i: usize) -> i64 {
    i64::try_from(i).unwrap_or(i64::MAX / 10).saturating_mul(10)
}

impl Database {
    /// All groups (admin list), by `sort_order`, then name.
    pub fn cafe_modifier_groups(&self) -> DbResult<Vec<ModifierGroup>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {GROUP_COLS} FROM cafe_modifier_groups g ORDER BY g.sort_order, g.name COLLATE NOCASE"
            ))?;
            let rows = stmt.query_map([], group_from_row)?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn cafe_modifier_group(&self, group_id: &str) -> DbResult<Option<ModifierGroup>> {
        self.with_conn(|conn| {
            let g = conn
                .query_row(
                    &format!("SELECT {GROUP_COLS} FROM cafe_modifier_groups g WHERE g.id = ?1"),
                    params![group_id],
                    group_from_row,
                )
                .optional()?;
            Ok(g)
        })
    }

    /// Every option of a group (admin editor), including products that are no longer sellable.
    pub fn cafe_modifier_options(&self, group_id: &str) -> DbResult<Vec<ModifierOption>> {
        self.with_conn(|conn| Ok(options_of(conn, group_id, false)?))
    }

    /// Creates or updates a group AND replaces its options with `option_ids` (in that order), in one transaction.
    /// Option products are hidden from the menu (`cafe_menu_items.is_visible = 0`, other menu columns kept).
    /// Returns the group id.
    pub fn cafe_modifier_group_save(&self, input: &ModifierGroupInput, option_ids: &[String]) -> DbResult<String> {
        let mut ids: Vec<String> = Vec::with_capacity(option_ids.len());
        for id in option_ids {
            let id = id.trim();
            if !id.is_empty() && !ids.iter().any(|x| x == id) {
                ids.push(id.to_string());
            }
        }
        validate_group(&input.name, input.min_select, input.max_select, ids.len()).map_err(DbError::Validation)?;
        let name = input.name.trim().to_string();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let id = match input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(id) => {
                    let n = tx.execute(
                        "UPDATE cafe_modifier_groups SET name = ?1, min_select = ?2, max_select = ?3, sort_order = ?4
                         WHERE id = ?5",
                        params![name, input.min_select, input.max_select, input.sort_order, id],
                    )?;
                    if n == 0 {
                        return Err(DbError::NotFound(format!("Modifikator guruhi topilmadi: {id}")));
                    }
                    id.to_string()
                }
                None => {
                    let id = new_id();
                    tx.execute(
                        "INSERT INTO cafe_modifier_groups (id, name, min_select, max_select, sort_order, is_active)
                         VALUES (?1, ?2, ?3, ?4, ?5, 1)",
                        params![id, name, input.min_select, input.max_select, input.sort_order],
                    )?;
                    id
                }
            };
            tx.execute("DELETE FROM cafe_modifier_options WHERE group_id = ?1", params![id])?;
            for (i, pid) in ids.iter().enumerate() {
                let exists: bool =
                    tx.query_row("SELECT EXISTS(SELECT 1 FROM products WHERE id = ?1)", params![pid], |r| r.get(0))?;
                if !exists {
                    return Err(DbError::NotFound(format!("Tovar topilmadi: {pid}")));
                }
                tx.execute(
                    "INSERT INTO cafe_modifier_options (group_id, product_id, sort_order) VALUES (?1, ?2, ?3)",
                    params![id, pid, sort_value(i)],
                )?;
                tx.execute(
                    "INSERT INTO cafe_menu_items (product_id, is_visible) VALUES (?1, 0)
                     ON CONFLICT(product_id) DO UPDATE SET is_visible = 0",
                    params![pid],
                )?;
            }
            super::config_sync::enqueue_current_tx(&tx, super::config_sync::KIND_MODIFIER_GROUP, &id)?;
            for pid in &ids {
                super::config_sync::enqueue_current_tx(&tx, super::config_sync::KIND_MENU_ITEM, pid)?;
            }
            tx.commit()?;
            Ok(id)
        })
    }

    /// Deletes a group with its options and dish links. The option products themselves stay (still hidden).
    pub fn cafe_modifier_group_delete(&self, group_id: &str) -> DbResult<()> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let dishes: Vec<String> = {
                let mut stmt = tx.prepare("SELECT product_id FROM cafe_product_modifier_groups WHERE group_id = ?1")?;
                let rows = stmt.query_map(params![group_id], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
                rows
            };
            tx.execute("DELETE FROM cafe_product_modifier_groups WHERE group_id = ?1", params![group_id])?;
            tx.execute("DELETE FROM cafe_modifier_options WHERE group_id = ?1", params![group_id])?;
            let n = tx.execute("DELETE FROM cafe_modifier_groups WHERE id = ?1", params![group_id])?;
            if n == 0 {
                return Err(DbError::NotFound(format!("Modifikator guruhi topilmadi: {group_id}")));
            }
            super::config_sync::enqueue_tx(&tx, super::config_sync::KIND_MODIFIER_GROUP, group_id, None)?;
            for dish in &dishes {
                super::config_sync::enqueue_current_tx(&tx, super::config_sync::KIND_DISH_MODIFIERS, dish)?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// Ids of the groups attached to a dish, in their order.
    pub fn cafe_product_modifier_group_ids(&self, product_id: &str) -> DbResult<Vec<String>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT group_id FROM cafe_product_modifier_groups WHERE product_id = ?1 ORDER BY sort_order, rowid",
            )?;
            let rows = stmt.query_map(params![product_id], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Replaces the groups attached to a dish (order = popup order). Unknown group ids are an error; a dish can not
    /// be its own option.
    pub fn cafe_set_product_modifier_groups(&self, product_id: &str, group_ids: &[String]) -> DbResult<()> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let exists: bool =
                tx.query_row("SELECT EXISTS(SELECT 1 FROM products WHERE id = ?1)", params![product_id], |r| r.get(0))?;
            if !exists {
                return Err(DbError::NotFound(format!("Tovar topilmadi: {product_id}")));
            }
            tx.execute("DELETE FROM cafe_product_modifier_groups WHERE product_id = ?1", params![product_id])?;
            let mut seen: Vec<&str> = Vec::new();
            for gid in group_ids {
                let gid = gid.trim();
                if gid.is_empty() || seen.contains(&gid) {
                    continue;
                }
                let self_option: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM cafe_modifier_options WHERE group_id = ?1 AND product_id = ?2)",
                    params![gid, product_id],
                    |r| r.get(0),
                )?;
                if self_option {
                    return Err(DbError::Validation("Taom o'z modifikator guruhining varianti bo'la olmaydi".into()));
                }
                let n = tx.execute(
                    "INSERT INTO cafe_product_modifier_groups (product_id, group_id, sort_order)
                     SELECT ?1, id, ?3 FROM cafe_modifier_groups WHERE id = ?2",
                    params![product_id, gid, sort_value(seen.len())],
                )?;
                if n == 0 {
                    return Err(DbError::NotFound(format!("Modifikator guruhi topilmadi: {gid}")));
                }
                seen.push(gid);
            }
            super::config_sync::enqueue_current_tx(&tx, super::config_sync::KIND_DISH_MODIFIERS, product_id)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Kassa popup of a dish: its ACTIVE groups (in the dish's order) with their sellable options. Groups left
    /// without a sellable option are dropped. Empty = add the dish directly (no popup).
    pub fn modifier_groups_for(&self, product_id: &str) -> DbResult<Vec<ModifierGroupWithOptions>> {
        self.with_conn(|conn| {
            let groups: Vec<ModifierGroup> = {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {GROUP_COLS} FROM cafe_product_modifier_groups l
                     JOIN cafe_modifier_groups g ON g.id = l.group_id
                     WHERE l.product_id = ?1 AND g.is_active = 1
                     ORDER BY l.sort_order, l.rowid"
                ))?;
                let rows = stmt.query_map(params![product_id], group_from_row)?.collect::<Result<Vec<_>, _>>()?;
                rows
            };
            let mut out = Vec::with_capacity(groups.len());
            for group in groups {
                let options: Vec<ModifierOption> =
                    options_of(conn, &group.id, true)?.into_iter().filter(|o| o.product_id != product_id).collect();
                if !options.is_empty() {
                    out.push(ModifierGroupWithOptions { group, options });
                }
            }
            Ok(out)
        })
    }

    /// Ids of every product that is an option of some group (cart `+ ` rows, kitchen `  + ` lines). Empty for shops.
    pub fn cafe_modifier_product_ids(&self) -> DbResult<HashSet<String>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT DISTINCT product_id FROM cafe_modifier_options")?;
            let ids = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<HashSet<_>, _>>()?;
            Ok(ids)
        })
    }

    /// Admin search for option candidates: active piece products (not weighed, not marked) whose name contains
    /// `query` (case-insensitive for ASCII); empty query = first products by name.
    pub fn cafe_modifier_candidates(&self, query: &str, limit: i64) -> DbResult<Vec<ModifierCandidate>> {
        let q = query.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let pattern = format!("%{q}%");
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, sale_price FROM products
                 WHERE is_active = 1 AND is_weighed = 0 AND is_marked = 0 AND name LIKE ?1 ESCAPE '\\'
                 ORDER BY name COLLATE NOCASE LIMIT ?2",
            )?;
            let rows = stmt
                .query_map(params![pattern, limit.clamp(1, 200)], |r| {
                    Ok(ModifierCandidate { product_id: r.get(0)?, name: r.get(1)?, price: r.get(2)? })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::kitchen::build_kitchen_ticket_escpos_with_modifiers;
    use crate::cafe::orders::{CafeOrderLine, CafeOrderRecord};
    use crate::db::products::UpsertProductInput;
    use crate::hardware::receipt_config::ReceiptConfig;

    fn product(db: &Database, name: &str, barcode: &str, price: i64) -> String {
        db.upsert_product(UpsertProductInput {
            id: None,
            name: name.into(),
            barcode: barcode.into(),
            pack_barcode: None,
            category: "Taomlar".into(),
            pack_qty: 1,
            stock_qty: 10,
            min_stock_qty: 0,
            cost_price: 0,
            sale_price: price,
            pack_sale_price: None,
            is_marked: false,
        })
        .expect("product")
        .id
    }

    fn group_input(name: &str, min: i64, max: i64) -> ModifierGroupInput {
        ModifierGroupInput { id: None, name: name.into(), min_select: min, max_select: max, sort_order: 0 }
    }

    fn with_options(name: &str, min: i64, max: i64, ids: &[&str]) -> ModifierGroupWithOptions {
        ModifierGroupWithOptions {
            group: ModifierGroup {
                id: format!("g-{name}"),
                name: name.into(),
                min_select: min,
                max_select: max,
                sort_order: 0,
                is_active: true,
                option_count: ids.len() as i64,
            },
            options: ids
                .iter()
                .map(|id| ModifierOption {
                    product_id: (*id).into(),
                    name: (*id).into(),
                    price: 3_000,
                    sort_order: 0,
                    track_stock: false,
                    stock_qty: 0,
                    stopped: false,
                })
                .collect(),
        }
    }

    #[test]
    fn schema_is_idempotent() {
        let db = Database::open_in_memory().expect("db");
        db.with_conn(|conn| {
            // open_in_memory already ran it once; twice more must not fail or duplicate anything.
            migrate_modifiers(conn)?;
            migrate_modifiers(conn)?;
            crate::cafe::schema::migrate(conn)?;
            let n: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN
                 ('cafe_modifier_groups', 'cafe_modifier_options', 'cafe_product_modifier_groups')",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(n, 3);
            Ok(())
        })
        .expect("migrate");
        assert!(db.cafe_modifier_groups().expect("groups").is_empty(), "shops: no groups");
        assert!(db.cafe_modifier_product_ids().expect("ids").is_empty());
    }

    #[test]
    fn group_crud_options_and_dish_links() {
        let db = Database::open_in_memory().expect("db");
        let lavash = product(&db, "Lavash", "4780000001001", 28_000);
        let cheese = product(&db, "Pishloq", "4780000001002", 3_000);
        let sauce = product(&db, "Sous", "4780000001003", 2_000);

        // validation errors reach the caller
        assert!(db.cafe_modifier_group_save(&group_input("  ", 0, 1), &[cheese.clone()]).is_err());
        assert!(db.cafe_modifier_group_save(&group_input("Qo'shimcha", 0, 2), &[]).is_err());

        let gid = db
            .cafe_modifier_group_save(&group_input("Qo'shimcha", 0, 2), &[cheese.clone(), sauce.clone(), cheese.clone()])
            .expect("create");
        let groups = db.cafe_modifier_groups().expect("groups");
        assert_eq!(groups.len(), 1);
        assert_eq!((groups[0].name.as_str(), groups[0].option_count), ("Qo'shimcha", 2), "duplicates dropped");
        let opts = db.cafe_modifier_options(&gid).expect("options");
        assert_eq!(opts.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Pishloq", "Sous"]);
        // options are hidden from the menu
        assert!(db.cafe_menu().expect("menu").iter().all(|t| t.product_id != cheese && t.product_id != sauce));
        assert!(db.cafe_menu().expect("menu").iter().any(|t| t.product_id == lavash));
        assert_eq!(db.cafe_modifier_product_ids().expect("ids"), HashSet::from([cheese.clone(), sauce.clone()]));

        // edit: rename, keep one option
        let edit = ModifierGroupInput { id: Some(gid.clone()), ..group_input("Sous va pishloq", 1, 1) };
        assert_eq!(db.cafe_modifier_group_save(&edit, &[sauce.clone()]).expect("edit"), gid);
        let g = db.cafe_modifier_group(&gid).expect("read").expect("exists");
        assert_eq!((g.name.as_str(), g.min_select, g.max_select, g.option_count), ("Sous va pishloq", 1, 1, 1));
        let missing = ModifierGroupInput { id: Some("nope".into()), ..group_input("X", 0, 1) };
        assert!(matches!(db.cafe_modifier_group_save(&missing, &[sauce.clone()]), Err(DbError::NotFound(_))));

        // dish links and the kassa view
        assert!(db.modifier_groups_for(&lavash).expect("for").is_empty(), "no groups -> no popup");
        db.cafe_set_product_modifier_groups(&lavash, &[gid.clone(), gid.clone()]).expect("link");
        assert_eq!(db.cafe_product_modifier_group_ids(&lavash).expect("ids"), vec![gid.clone()]);
        let view = db.modifier_groups_for(&lavash).expect("for");
        assert_eq!(view.len(), 1);
        assert_eq!(view[0].options.len(), 1);
        assert_eq!(view[0].options[0].price, 2_000);
        assert!(db.cafe_set_product_modifier_groups(&lavash, &["nope".to_string()]).is_err());
        assert_eq!(db.cafe_product_modifier_group_ids(&lavash).expect("ids"), vec![gid.clone()], "rolled back");
        assert!(db.cafe_set_product_modifier_groups(&sauce, &[gid.clone()]).is_err(), "own option");

        // candidates search
        let found = db.cafe_modifier_candidates("pish", 10).expect("search");
        assert_eq!(found.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Pishloq"]);

        // delete removes links and options
        db.cafe_modifier_group_delete(&gid).expect("delete");
        assert!(db.cafe_modifier_groups().expect("groups").is_empty());
        assert!(db.cafe_product_modifier_group_ids(&lavash).expect("ids").is_empty());
        assert!(db.cafe_modifier_product_ids().expect("ids").is_empty());
        assert!(matches!(db.cafe_modifier_group_delete(&gid), Err(DbError::NotFound(_))));
    }

    #[test]
    fn group_and_selection_validation() {
        assert!(validate_group("Hajmi", 1, 1, 2).is_ok());
        assert!(validate_group("", 0, 1, 1).is_err());
        assert!(validate_group("Hajmi", -1, 1, 1).is_err());
        assert!(validate_group("Hajmi", 0, 0, 1).is_err());
        assert!(validate_group("Hajmi", 2, 1, 3).is_err());
        assert!(validate_group("Hajmi", 3, 3, 2).is_err(), "cannot require more than offered");
        assert!(validate_group("Hajmi", 0, MAX_SELECT_LIMIT + 1, 1).is_err());

        let groups = vec![with_options("Hajmi", 1, 1, &["katta", "kichik"]), with_options("Qo'shimcha", 0, 2, &["a", "b", "c"])];
        fn s(v: &[&[&str]]) -> Vec<Vec<String>> {
            v.iter().map(|g| g.iter().map(|x| x.to_string()).collect()).collect()
        }
        assert!(validate_selection(&groups, &s(&[&["katta"], &[]])).is_ok());
        assert!(validate_selection(&groups, &s(&[&["katta"], &["a", "c"]])).is_ok());
        let err = validate_selection(&groups, &s(&[&[], &[]])).expect_err("min");
        assert!(err.contains("Hajmi") && err.contains("kamida 1"), "{err}");
        assert!(validate_selection(&groups, &s(&[&["katta", "kichik"], &[]])).is_err(), "max 1");
        assert!(validate_selection(&groups, &s(&[&["katta"], &["a", "b", "c"]])).is_err(), "max 2");
        assert!(validate_selection(&groups, &s(&[&["katta"], &["zzz"]])).is_err(), "unknown option");
        assert!(validate_selection(&groups, &s(&[&["katta"], &["a", "a"]])).is_err(), "duplicate");
        assert!(validate_selection(&groups, &[]).is_err(), "missing required group");

        assert_eq!(selection_hint(1, 1), "Majburiy · 1 ta tanlang");
        assert_eq!(selection_hint(0, 3), "Ixtiyoriy · 3 tagacha");
        assert_eq!(selection_hint(0, 1), "Ixtiyoriy · 1 ta");
        assert_eq!(price_delta_text(3_000), "+3 000");
        assert_eq!(price_delta_text(0), "0");
        assert_eq!(cart_label(" Pishloq "), "+ Pishloq");
    }

    #[test]
    fn stopped_options_are_not_pickable_nor_preselected() {
        let mut groups = vec![with_options("Hajmi", 1, 1, &["katta", "kichik"]), with_options("Sous", 0, 2, &["ketchup", "mayonez"])];
        apply_stop_list(&mut groups, |id| id == "katta" || id == "mayonez");
        assert_eq!(default_selection(&groups[0], true), vec!["kichik".to_string()], "first NOT stopped option");
        let mut sel = Vec::new();
        assert!(toggle_option(&groups[1], &mut sel, 1, true).is_err(), "stopped option refused");
        toggle_option(&groups[1], &mut sel, 0, true).expect("other option fine");
        assert_eq!(sel, vec!["ketchup".to_string()]);
        assert!(!groups[1].options[1].available(true));
        // the flag never leaks into JSON when not stopped, and old JSON loads
        apply_stop_list(&mut groups, |_| false);
        assert!(groups.iter().all(|g| g.options.iter().all(|o| o.available(true))));
        let v = serde_json::to_value(&groups[0].options[0]).unwrap();
        assert!(v.get("stopped").is_none());
        let back: ModifierOption = serde_json::from_value(v).unwrap();
        assert!(!back.stopped);
    }

    #[test]
    fn popup_toggle_radio_checkbox_and_defaults() {
        let size = with_options("Hajmi", 1, 1, &["katta", "kichik"]);
        let mut sel = default_selection(&size, true);
        assert_eq!(sel, vec!["katta".to_string()], "required single choice starts on the first option");
        toggle_option(&size, &mut sel, 1, true).expect("radio");
        assert_eq!(sel, vec!["kichik".to_string()]);
        toggle_option(&size, &mut sel, 1, true).expect("keep");
        assert_eq!(sel, vec!["kichik".to_string()], "a required radio keeps its choice");

        let extra = with_options("Qo'shimcha", 0, 2, &["a", "b", "c"]);
        let mut sel = default_selection(&extra, true);
        assert!(sel.is_empty());
        toggle_option(&extra, &mut sel, 0, true).expect("a");
        toggle_option(&extra, &mut sel, 2, true).expect("c");
        assert!(toggle_option(&extra, &mut sel, 1, true).is_err(), "max 2");
        toggle_option(&extra, &mut sel, 0, true).expect("unselect a");
        assert_eq!(sel, vec!["c".to_string()]);
        toggle_option(&extra, &mut sel, 9, true).expect("unknown index ignored");

        // sold out: stockless options need the "Qoldiqsiz taomlar" module
        let mut sold_out = with_options("Sous", 0, 1, &["ketchup"]);
        let mut sel = Vec::new();
        assert!(toggle_option(&sold_out, &mut sel, 0, false).is_err());
        sold_out.options[0].stock_qty = 3;
        sold_out.options[0].track_stock = true;
        toggle_option(&sold_out, &mut sel, 0, false).expect("in stock");

        let groups = vec![size, extra];
        let chosen = vec![vec!["kichik".to_string()], vec!["c".to_string(), "a".to_string()]];
        let names: Vec<String> = selected_in_order(&groups, &chosen).into_iter().map(|o| o.product_id).collect();
        assert_eq!(names, ["kichik", "a", "c"], "option order, not tap order");
        assert_eq!(selection_total(&groups, &chosen), 9_000);
    }

    #[test]
    fn kitchen_ticket_prints_modifier_lines_indented() {
        assert_eq!(kitchen_line("Pishloq", 1), "  + Pishloq x1");
        let line = |pid: &str, name: &str, qty: i64| CafeOrderLine {
            product_id: pid.into(),
            name: name.into(),
            qty,
            note: String::new(),
            to_kitchen: true,
            kitchen_sent_qty: 0,
            components: Vec::new(),
        };
        let order = CafeOrderRecord {
            id: "o1".into(),
            sale_id: "s1".into(),
            order_no: 5,
            order_day: "2026-12-26".into(),
            order_type: "takeaway".into(),
            table_label: String::new(),
            note: String::new(),
            service_charge_uzs: 0,
            kitchen_status: "pending".into(),
            created_at: "2026-12-26T09:05:00Z".into(),
            lines: vec![line("lavash", "Lavash", 2), line("cheese", "Pishloq", 2)],
            loyalty: None,
            delivery: None,
        };
        let mods = HashSet::from(["cheese".to_string()]);
        let text = String::from_utf8_lossy(&build_kitchen_ticket_escpos_with_modifiers(
            "Kafe",
            &order,
            "Ali",
            &ReceiptConfig::default(),
            &mods,
        ))
        .to_string();
        assert!(text.contains(" 2 x  Lavash"), "{text}");
        assert!(text.contains("  + Pishloq x2"), "{text}");
        assert!(!text.contains("x  Pishloq"), "modifier is not printed as a dish: {text}");

        // without the modifier set the old format is kept (phase-1 behaviour)
        let plain = String::from_utf8_lossy(&crate::cafe::kitchen::build_kitchen_ticket_escpos(
            "Kafe",
            &order,
            "Ali",
            &ReceiptConfig::default(),
        ))
        .to_string();
        assert!(plain.contains(" 2 x  Pishloq"), "{plain}");
    }
}
