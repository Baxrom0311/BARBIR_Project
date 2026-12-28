//! Kombo to'plamlar (fast-food "Kombo 1: Burger + Kartoshka fri + Cola = 45 000"). Module switch `combos`.
//!
//! Design (docs/superpowers/specs/2026-12-26-cafe-phase4-combos.md):
//! - A combo IS an ordinary sellable product (own name, price, category, menu tile, MXIK) that has slots in
//!   `cafe_combo_slots`. Each slot has a quantity, a default component and optional swaps
//!   (`cafe_combo_swaps`, each with a surcharge per combo, e.g. "Katta Cola +3 000"). The combo product itself is
//!   stockless (`track_stock = 0`): its stock lives in its components.
//! - On the receipt a combo is ONE priced sale line (combo price + surcharges, the combo's own MXIK, so the fiscal
//!   receipt has one item); its components are printed under it, indented and unpriced. The components travel with
//!   the cafe order line (`CafeOrderLine.components`, also used by the kitchen ticket), never as extra sale items.
//! - Checkout ([`ComboBook`]): the combo line's `unit_price` = sale price + surcharges of the picked swaps (the
//!   add-time snapshot carried by the pick when it still resolves to that swap, else the stored definition's), `unit_cost` = sum of the components' costs (a stockless recipe dish
//!   at its portion cost), so profit stays right. Stock: a stock-tracked component is checked like any cart line and
//!   deducted exactly, recorded in `cafe_combo_usage` and queued as a `stock_adjust` (reason [`REASON_COMBO`]); a
//!   stockless component with a texnik karta deducts its ingredients through the recipe path (`retsept` events,
//!   `cafe_recipe_usage`). A refund gives back exactly what both tables recorded.
//! - A combo line without picks (scanner, table cart, waiter phone) is sold with its default components.
//! - Active only for fast-food / cafe with `combos` AND "Qoldiqsiz taomlar" (`sell_without_stock`) on, the same rule
//!   the server uses for stockless products. Otherwise a combo product sells as a plain product. Inert for shops.
//! - Definitions sync between kassas as `cafe_config` kind `combo` (key = combo product id, LWW).
use crate::db::sales::SaleItemRecord;
use crate::db::{enqueue_outbox_as, format_uzs, new_id, Database, DbError, DbResult};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// `reason` of the `stock_adjust` events of combo component deductions and their refunds (sign = direction).
pub const REASON_COMBO: &str = "kombo";
pub const MAX_SLOTS: usize = 8;
pub const MAX_SWAPS: usize = 12;
pub const MAX_SLOT_QTY: i64 = 20;
pub const MAX_SURCHARGE: i64 = 10_000_000;
pub const MAX_SLOT_NAME_CHARS: usize = 40;

/// Idempotent: called from `cafe::schema::migrate` on every start (after `cafe_order_lines` exists).
pub fn migrate_combos(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS cafe_combo_slots (
            combo_id TEXT NOT NULL REFERENCES products(id),
            slot_no INTEGER NOT NULL,
            name TEXT NOT NULL DEFAULT '',
            qty INTEGER NOT NULL DEFAULT 1,
            default_product_id TEXT NOT NULL REFERENCES products(id),
            PRIMARY KEY (combo_id, slot_no)
        );
        CREATE TABLE IF NOT EXISTS cafe_combo_swaps (
            combo_id TEXT NOT NULL,
            slot_no INTEGER NOT NULL,
            product_id TEXT NOT NULL REFERENCES products(id),
            surcharge INTEGER NOT NULL DEFAULT 0,
            sort_order INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (combo_id, slot_no, product_id)
        );
        -- What a sale really deducted per stock-tracked component: a refund gives back exactly this.
        CREATE TABLE IF NOT EXISTS cafe_combo_usage (
            sale_id TEXT NOT NULL,
            product_id TEXT NOT NULL,
            qty_base INTEGER NOT NULL,
            PRIMARY KEY (sale_id, product_id)
        );",
    )?;
    let has_components: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('cafe_order_lines') WHERE name = 'components')",
        [],
        |r| r.get(0),
    )?;
    if !has_components {
        // JSON list of the combo's components ('' = not a combo line).
        conn.execute("ALTER TABLE cafe_order_lines ADD COLUMN components TEXT NOT NULL DEFAULT ''", [])?;
    }
    Ok(())
}

// ------------------------------------------------------------------ types

/// One possible component of a slot (index 0 of [`ComboSlot::choices`] = the default, surcharge 0).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComboChoice {
    pub product_id: String,
    pub name: String,
    /// Added to the combo price when this swap is picked (per combo).
    pub surcharge: i64,
    pub barcode: String,
    pub cost_price: i64,
    pub track_stock: bool,
    pub stock_qty: i64,
    pub is_active: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComboSlot {
    pub slot_no: i64,
    /// "Ichimlik"; '' = shown as the default component's name.
    pub name: String,
    /// Pieces of the component per combo.
    pub qty: i64,
    /// `[default, swaps...]`, never empty for a stored slot.
    pub choices: Vec<ComboChoice>,
}

impl ComboSlot {
    pub fn label(&self) -> String {
        let n = self.name.trim();
        if !n.is_empty() {
            n.to_string()
        } else {
            self.choices.first().map(|c| c.name.clone()).unwrap_or_default()
        }
    }

    pub fn has_swaps(&self) -> bool {
        self.choices.len() > 1
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComboDef {
    pub combo_id: String,
    pub slots: Vec<ComboSlot>,
}

impl ComboDef {
    pub fn has_swaps(&self) -> bool {
        self.slots.iter().any(ComboSlot::has_swaps)
    }
}

/// The cashier's choice for one slot (what travels in held carts, table / phone lines and the checkout input).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComboSlotPick {
    pub slot_no: i64,
    pub product_id: String,
    /// The swap's surcharge (per combo) when the line was ADDED ([`resolve_pick`] fills it). The line keeps that price
    /// even if the owner edits the surcharge later; checkout charges it while the pick still resolves to this
    /// product. `None` = older stored lines / raw input: the live surcharge applies. Absent from the JSON when `None`,
    /// so the stored `combo_picks` text of old lines is unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surcharge: Option<i64>,
}

/// A resolved component of a combo in the cart.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComboPickItem {
    pub slot_no: i64,
    pub product_id: String,
    pub name: String,
    pub qty: i64,
    pub surcharge: i64,
    /// The pick to store for this slot (with its surcharge snapshot); `None` = the slot default (a default is never
    /// stored, so a combo with only defaults keys as `""`, exactly like a line without picks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picked: Option<ComboSlotPick>,
}

/// What a combo cart line contains (`CartLine::combo`). Surcharges are the add-time snapshots; checkout re-resolves
/// the picks against the live definition and charges the same snapshots ([`slot_surcharge`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComboPick {
    pub items: Vec<ComboPickItem>,
}

impl ComboPick {
    /// Sum of the swaps' surcharges (per combo).
    pub fn surcharge(&self) -> i64 {
        self.items.iter().fold(0i64, |a, i| a.saturating_add(i.surcharge.max(0)))
    }

    /// The picks to store / send to checkout: only non-default slots, each with its surcharge snapshot.
    pub fn slot_picks(&self) -> Vec<ComboSlotPick> {
        self.items.iter().filter_map(|i| i.picked.clone()).collect()
    }

    /// Cart row text: "Burger, Kartoshka fri, Fanta (+3 000)".
    pub fn summary(&self) -> String {
        let parts: Vec<String> = self
            .items
            .iter()
            .map(|i| {
                let mut s = if i.qty > 1 { format!("{} x{}", i.name, i.qty) } else { i.name.clone() };
                if i.surcharge > 0 {
                    s.push_str(&format!(" (+{})", format_uzs(i.surcharge)));
                }
                s
            })
            .collect();
        parts.join(", ")
    }

    pub fn components(&self) -> Vec<ComboComponentLine> {
        self.items
            .iter()
            .map(|i| ComboComponentLine { product_id: i.product_id.clone(), name: i.name.clone(), qty: i.qty })
            .collect()
    }
}

/// A component as printed on the receipt / kitchen ticket (`CafeOrderLine.components`, sync payload too).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComboComponentLine {
    pub product_id: String,
    pub name: String,
    /// Pieces per ONE combo.
    pub qty: i64,
}

/// Checkout input of one combo line (`CafeOrderMeta.combos`): `item_index` = index in `CheckoutInput.items`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComboLineInput {
    pub item_index: usize,
    pub product_id: String,
    pub picks: Vec<ComboSlotPick>,
}

/// Editor / sync input of one slot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComboSlotInput {
    pub name: String,
    pub qty: i64,
    pub default_product_id: String,
    pub swaps: Vec<ComboSwapInput>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComboSwapInput {
    pub product_id: String,
    pub surcharge: i64,
}

/// Admin search result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComboCandidate {
    pub product_id: String,
    pub name: String,
    pub price: i64,
}

// ------------------------------------------------------------------ pure helpers

/// Per slot: the picked choice when it is the default or an ACTIVE swap of that slot, otherwise the default.
/// Slots without choices (corrupt data) are skipped.
pub fn resolve_choices<'a>(def: &'a ComboDef, picks: &[ComboSlotPick]) -> Vec<(&'a ComboSlot, &'a ComboChoice)> {
    let mut out = Vec::with_capacity(def.slots.len());
    for slot in &def.slots {
        let Some(default) = slot.choices.first() else { continue };
        let picked = picks
            .iter()
            .find(|p| p.slot_no == slot.slot_no)
            .and_then(|p| slot.choices.iter().find(|c| c.product_id == p.product_id && (c.is_active || std::ptr::eq(*c, default))));
        out.push((slot, picked.unwrap_or(default)));
    }
    out
}

/// The first component of `def` + `picks` that can not be sold because its product was deactivated: a picked swap
/// that is inactive now, or the slot default the pick resolves to. `None` = every component is sellable. Checkout
/// refuses such a combo (it would otherwise sell / deduct a deactivated product, or silently swap the pick).
pub fn inactive_component<'a>(def: &'a ComboDef, picks: &[ComboSlotPick]) -> Option<&'a ComboChoice> {
    for slot in &def.slots {
        let explicit = picks
            .iter()
            .find(|p| p.slot_no == slot.slot_no)
            .and_then(|p| slot.choices.iter().find(|c| c.product_id == p.product_id));
        if let Some(c) = explicit.filter(|c| !c.is_active) {
            return Some(c);
        }
    }
    resolve_choices(def, picks).into_iter().map(|(_, c)| c).find(|c| !c.is_active)
}

/// Editor warning: names of deactivated components of a stored definition (defaults and swaps); empty = none.
pub fn inactive_names(def: &ComboDef) -> Vec<String> {
    def.slots.iter().flat_map(|s| s.choices.iter()).filter(|c| !c.is_active).map(|c| c.name.clone()).collect()
}

/// The first pick of `slot_no` (the rule of [`resolve_choices`] and [`picks_key`]).
fn pick_of(picks: &[ComboSlotPick], slot_no: i64) -> Option<&ComboSlotPick> {
    picks.iter().find(|p| p.slot_no == slot_no)
}

/// Surcharge of the resolved `choice` of a slot: the pick's add-time snapshot when the pick IS this choice, else the
/// live surcharge of the definition. Shared by the cart ([`resolve_pick`]) and checkout ([`ComboBook::resolve`]), so
/// the screen price always equals the charged price.
pub fn slot_surcharge(pick: Option<&ComboSlotPick>, choice: &ComboChoice) -> i64 {
    match pick.filter(|p| p.product_id.trim() == choice.product_id).and_then(|p| p.surcharge) {
        Some(s) => s.clamp(0, MAX_SURCHARGE),
        None => choice.surcharge.max(0),
    }
}

/// The cart pick of `def` for `picks` (unknown / not allowed picks fall back to the slot default). Every slot whose
/// resolved choice is a swap carries the pick with its surcharge snapshot (filled from the live definition now when
/// the pick has none: this is "add time"). A pick of the default is dropped (canonical: defaults are never stored).
pub fn resolve_pick(def: &ComboDef, picks: &[ComboSlotPick]) -> ComboPick {
    let items = resolve_choices(def, picks)
        .into_iter()
        .map(|(s, c)| {
            let pick = pick_of(picks, s.slot_no);
            let is_default = s.choices.first().is_some_and(|d| std::ptr::eq(d, c));
            let surcharge = slot_surcharge(pick, c);
            // Only a swap is stored; an unknown / deactivated pick fell back to the default above (visibly: the
            // cart drift check refreshes such a line before payment).
            let picked = pick
                .filter(|p| !is_default && p.product_id.trim() == c.product_id)
                .map(|_| ComboSlotPick { slot_no: s.slot_no, product_id: c.product_id.clone(), surcharge: Some(surcharge) });
            ComboPickItem {
                slot_no: s.slot_no,
                product_id: c.product_id.clone(),
                name: c.name.clone(),
                qty: s.qty.max(1),
                surcharge,
                picked,
            }
        })
        .collect();
    ComboPick { items }
}

/// Stored picks of a line whose combo can not be resolved at all (combos turned off, definition deleted, product
/// now stock-tracked...): a display pick that keeps the picks verbatim (so saving the table writes them back
/// unchanged) and charges no surcharge (checkout then sells the product plainly). `None` without picks.
pub fn unresolved_pick(picks: &[ComboSlotPick], name_of: impl Fn(&str) -> Option<String>) -> Option<ComboPick> {
    let items: Vec<ComboPickItem> = picks_from_key(&picks_key(picks))
        .into_iter()
        .map(|p| ComboPickItem {
            slot_no: p.slot_no,
            name: name_of(&p.product_id).unwrap_or_else(|| p.product_id.clone()),
            product_id: p.product_id.clone(),
            qty: 1,
            surcharge: 0,
            picked: Some(p),
        })
        .collect();
    (!items.is_empty()).then_some(ComboPick { items })
}

/// Combo line unit price: the combo product's sale price + the picked swaps' surcharges.
pub fn combo_unit_price(base_price: i64, pick: &ComboPick) -> i64 {
    base_price.max(0).saturating_add(pick.surcharge())
}

/// Combo unit cost from `(component unit cost, pieces per combo)`.
pub fn combo_unit_cost<I: IntoIterator<Item = (i64, i64)>>(parts: I) -> i64 {
    parts.into_iter().fold(0i64, |a, (cost, qty)| a.saturating_add(cost.max(0).saturating_mul(qty.max(0))))
}

/// Receipt line of a component under the combo (indented, unpriced): `     - Burger` / `     - Cola x2`.
pub fn receipt_component_line(c: &ComboComponentLine) -> String {
    if c.qty > 1 {
        format!("     - {} x{}", c.name.trim(), c.qty)
    } else {
        format!("     - {}", c.name.trim())
    }
}

/// Kitchen ticket line of a component: pieces for the whole line (`combo_qty` combos).
pub fn kitchen_component_line(c: &ComboComponentLine, combo_qty: i64) -> String {
    format!("      - {} x{}", c.name.trim(), c.qty.max(1).saturating_mul(combo_qty.max(0)))
}

/// The combo components of sale item `index` (product `product_id`): the cafe order line at the same position when it
/// is the same product (the printed receipt's rule), else nothing. Empty for shops and non-combo lines.
pub fn sale_item_components<'a>(
    order: Option<&'a super::orders::CafeOrderRecord>,
    index: usize,
    product_id: &str,
) -> &'a [ComboComponentLine] {
    order
        .and_then(|o| o.lines.get(index))
        .filter(|l| l.product_id == product_id)
        .map(|l| l.components.as_slice())
        .unwrap_or(&[])
}

/// On-screen receipt texts of the components (receipt preview, "Cheklar" panel): the printed line, less indented.
pub fn screen_component_lines(components: &[ComboComponentLine]) -> Vec<String> {
    components.iter().map(|c| format!("   {}", receipt_component_line(c).trim_start())).collect()
}

/// Picker radio rule: tapping choice `choice_idx` of slot `slot` sets the pick of that slot. Sold-out swaps can not
/// be picked (the default always can: the till still sells it, checkout decides on stock).
pub fn pick_choice(def: &ComboDef, picks: &mut Vec<ComboSlotPick>, slot_idx: usize, choice_idx: usize, available: impl Fn(&ComboChoice) -> bool) -> Result<(), String> {
    let Some(slot) = def.slots.get(slot_idx) else { return Ok(()) };
    let Some(choice) = slot.choices.get(choice_idx) else { return Ok(()) };
    if choice_idx > 0 && (!choice.is_active || !available(choice)) {
        return Err(format!("Tugagan: {}", choice.name));
    }
    picks.retain(|p| p.slot_no != slot.slot_no);
    picks.push(ComboSlotPick { slot_no: slot.slot_no, product_id: choice.product_id.clone(), surcharge: None });
    Ok(())
}

/// Canonical text of slot picks (stored on a table / phone line, `cafe_open_order_lines.combo_picks`, and part of
/// the table cart merge key): one pick per slot (the first wins), sorted by slot, JSON. No picks = `""`.
pub fn picks_key(picks: &[ComboSlotPick]) -> String {
    let mut out: Vec<ComboSlotPick> = Vec::with_capacity(picks.len());
    for p in picks {
        let pid = p.product_id.trim();
        if pid.is_empty() || out.iter().any(|o| o.slot_no == p.slot_no) {
            continue;
        }
        out.push(ComboSlotPick { slot_no: p.slot_no, product_id: pid.to_string(), surcharge: p.surcharge });
    }
    if out.is_empty() {
        return String::new();
    }
    out.sort_by_key(|p| p.slot_no);
    serde_json::to_string(&out).unwrap_or_default()
}

/// Inverse of [`picks_key`]; `""` or broken text = no picks (default components).
pub fn picks_from_key(raw: &str) -> Vec<ComboSlotPick> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Vec::new();
    }
    serde_json::from_str(raw).unwrap_or_default()
}

/// Waiter phone choices of one combo, checked against the stored definition (the same rules as the till's picker):
/// every slot known and picked at most once, the product one of that slot's choices, active, and a swap (not the
/// default) not sold out (`available`). Returns the canonical picks ([`picks_key`] order). Uzbek message on error.
pub fn validate_picks(
    dish: &str,
    def: &ComboDef,
    picks: &[ComboSlotPick],
    available: impl Fn(&ComboChoice) -> bool,
) -> Result<Vec<ComboSlotPick>, String> {
    let mut out: Vec<ComboSlotPick> = Vec::with_capacity(picks.len());
    for p in picks {
        let pid = p.product_id.trim();
        let Some(slot) = def.slots.iter().find(|s| s.slot_no == p.slot_no) else {
            return Err(format!("\"{dish}\": kombo bo'limi topilmadi (menyuni yangilang)"));
        };
        if out.iter().any(|o| o.slot_no == p.slot_no) {
            return Err(format!("\"{dish}\": \"{}\" bo'limi ikki marta tanlangan", slot.label()));
        }
        let Some((idx, choice)) = slot.choices.iter().enumerate().find(|(_, c)| c.product_id == pid) else {
            return Err(format!("\"{dish}\": \"{}\" bo'limiga bu taom tegishli emas (menyuni yangilang)", slot.label()));
        };
        if !choice.is_active {
            return Err(format!("\"{dish}\": «{}» sotuvda yo'q (menyuni yangilang)", choice.name));
        }
        if idx > 0 && !available(choice) {
            return Err(format!("\"{dish}\": tugagan: {}. Boshqasini tanlang", choice.name));
        }
        out.push(ComboSlotPick { slot_no: p.slot_no, product_id: pid.to_string(), surcharge: None });
    }
    out.sort_by_key(|p| p.slot_no);
    Ok(out)
}

/// Definition rules (Uzbek messages for the editor) that need no database.
pub fn validate_slots(combo_id: &str, slots: &[ComboSlotInput]) -> Result<(), String> {
    if slots.len() > MAX_SLOTS {
        return Err(format!("Komboda ko'pi bilan {MAX_SLOTS} ta bo'lim bo'ladi"));
    }
    for (i, s) in slots.iter().enumerate() {
        let n = i + 1;
        if s.default_product_id.trim().is_empty() {
            return Err(format!("{n}-bo'lim: asosiy taomni tanlang"));
        }
        if s.name.trim().chars().count() > MAX_SLOT_NAME_CHARS {
            return Err(format!("{n}-bo'lim nomi juda uzun (ko'pi bilan {MAX_SLOT_NAME_CHARS} belgi)"));
        }
        if !(1..=MAX_SLOT_QTY).contains(&s.qty) {
            return Err(format!("{n}-bo'lim: soni 1 dan {MAX_SLOT_QTY} gacha"));
        }
        if s.swaps.len() > MAX_SWAPS {
            return Err(format!("{n}-bo'lim: ko'pi bilan {MAX_SWAPS} ta almashtirish"));
        }
        let mut seen: HashSet<&str> = HashSet::new();
        seen.insert(s.default_product_id.trim());
        for w in &s.swaps {
            if !seen.insert(w.product_id.trim()) || w.product_id.trim().is_empty() {
                return Err(format!("{n}-bo'lim: bir taom ikki marta kiritilgan"));
            }
            if !(0..=MAX_SURCHARGE).contains(&w.surcharge) {
                return Err(format!("{n}-bo'lim: qo'shimcha narx 0 dan {} gacha", format_uzs(MAX_SURCHARGE)));
            }
        }
        if seen.contains(combo_id.trim()) {
            return Err("Kombo o'zining tarkibi bo'la olmaydi".into());
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ database: read

/// Stored features say cafe / fast-food with the `combos` module on (read inside a transaction).
fn combos_enabled(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        params![super::features::KEY_CAFE_FEATURES],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|raw| serde_json::from_str::<super::CafeFeatures>(&raw).ok())
    .map_or(false, |f| f.is_cafe() && f.combos)
}

/// The combo rule of sales: `combos` on AND the stockless rule on (the combo product itself is stockless).
pub(crate) fn combos_active(conn: &Connection) -> bool {
    super::menu::cafe_stockless_enabled(conn) && combos_enabled(conn)
}

fn choice_of(conn: &Connection, product_id: &str, surcharge: i64) -> rusqlite::Result<Option<ComboChoice>> {
    conn.query_row(
        "SELECT id, name, barcode, cost_price, track_stock, stock_qty, is_active FROM products WHERE id = ?1",
        params![product_id],
        |r| {
            Ok(ComboChoice {
                product_id: r.get(0)?,
                name: r.get(1)?,
                surcharge,
                barcode: r.get(2)?,
                cost_price: r.get(3)?,
                track_stock: r.get::<_, i64>(4)? != 0,
                stock_qty: r.get(5)?,
                is_active: r.get::<_, i64>(6)? != 0,
            })
        },
    )
    .optional()
}

/// Definitions (all, or the one of `only`). Components whose product row is gone are skipped.
fn load_defs(conn: &Connection, only: Option<&str>) -> rusqlite::Result<HashMap<String, ComboDef>> {
    let slots: Vec<(String, i64, String, i64, String)> = {
        let mut stmt = conn.prepare(
            "SELECT combo_id, slot_no, name, qty, default_product_id FROM cafe_combo_slots
             WHERE (?1 IS NULL OR combo_id = ?1) ORDER BY combo_id, slot_no",
        )?;
        let rows = stmt
            .query_map(params![only], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    let mut defs: HashMap<String, ComboDef> = HashMap::new();
    for (combo_id, slot_no, name, qty, default_id) in slots {
        let mut choices = Vec::new();
        if let Some(c) = choice_of(conn, &default_id, 0)? {
            choices.push(c);
        } else {
            continue;
        }
        let swaps: Vec<(String, i64)> = {
            let mut stmt = conn.prepare(
                "SELECT product_id, surcharge FROM cafe_combo_swaps WHERE combo_id = ?1 AND slot_no = ?2
                 ORDER BY sort_order, product_id",
            )?;
            let rows = stmt
                .query_map(params![combo_id, slot_no], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        for (pid, surcharge) in swaps {
            if let Some(c) = choice_of(conn, &pid, surcharge)? {
                choices.push(c);
            }
        }
        defs.entry(combo_id.clone())
            .or_insert_with(|| ComboDef { combo_id: combo_id.clone(), slots: Vec::new() })
            .slots
            .push(ComboSlot { slot_no, name, qty: qty.clamp(1, MAX_SLOT_QTY), choices });
    }
    Ok(defs)
}

/// Default components of a combo for the waiter menu. Empty when the module is off or the product is no combo.
pub(crate) fn default_components_conn(conn: &Connection, product_id: &str) -> Vec<ComboComponentLine> {
    components_for_conn(conn, product_id, &[])
}

/// Components of a combo line of a table / phone order with its slot picks (unknown / not allowed picks fall back
/// to the slot default, [`resolve_pick`]). Empty when the module is off or the product is no combo.
pub(crate) fn components_for_conn(conn: &Connection, product_id: &str, picks: &[ComboSlotPick]) -> Vec<ComboComponentLine> {
    if !combos_active(conn) {
        return Vec::new();
    }
    match load_defs(conn, Some(product_id)) {
        Ok(defs) => defs.get(product_id).map(|d| resolve_pick(d, picks).components()).unwrap_or_default(),
        Err(err) => {
            tracing::warn!(error = %err, "kombo tarkibini o'qib bo'lmadi");
            Vec::new()
        }
    }
}

// ------------------------------------------------------------------ database: write

/// Replaces the stored slots of a combo (no checks, no events). Empty = the product is no combo any more.
fn write_slots(conn: &Connection, combo_id: &str, slots: &[ComboSlotInput]) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM cafe_combo_swaps WHERE combo_id = ?1", params![combo_id])?;
    conn.execute("DELETE FROM cafe_combo_slots WHERE combo_id = ?1", params![combo_id])?;
    for (i, s) in slots.iter().enumerate() {
        let slot_no = i64::try_from(i).unwrap_or(0);
        conn.execute(
            "INSERT INTO cafe_combo_slots (combo_id, slot_no, name, qty, default_product_id) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![combo_id, slot_no, s.name.trim(), s.qty, s.default_product_id.trim()],
        )?;
        for (j, w) in s.swaps.iter().enumerate() {
            conn.execute(
                "INSERT INTO cafe_combo_swaps (combo_id, slot_no, product_id, surcharge, sort_order) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![combo_id, slot_no, w.product_id.trim(), w.surcharge, i64::try_from(j).unwrap_or(0) * 10],
            )?;
        }
    }
    Ok(())
}

/// `cafe_config` data of a combo; `None` = not a combo (deleted).
pub(crate) fn combo_data(conn: &Connection, combo_id: &str) -> DbResult<Option<Value>> {
    let mut stmt = conn.prepare(
        "SELECT slot_no, name, qty, default_product_id FROM cafe_combo_slots WHERE combo_id = ?1 ORDER BY slot_no",
    )?;
    let slots: Vec<(i64, String, i64, String)> = stmt
        .query_map(params![combo_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    if slots.is_empty() {
        return Ok(None);
    }
    let mut out = Vec::with_capacity(slots.len());
    for (slot_no, name, qty, default_id) in slots {
        let mut sw = conn.prepare(
            "SELECT product_id, surcharge FROM cafe_combo_swaps WHERE combo_id = ?1 AND slot_no = ?2 ORDER BY sort_order, product_id",
        )?;
        let swaps: Vec<Value> = sw
            .query_map(params![combo_id, slot_no], |r| {
                Ok(json!({"product_id": r.get::<_, String>(0)?, "surcharge": r.get::<_, i64>(1)?}))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        out.push(json!({"name": name, "qty": qty, "default_product_id": default_id, "swaps": swaps}));
    }
    Ok(Some(json!({"product_id": combo_id, "slots": out})))
}

/// Parses `cafe_config` combo data into slot inputs (`None` data = no slots).
pub(crate) fn slots_from_data(data: Option<&Map<String, Value>>) -> Vec<ComboSlotInput> {
    let Some(d) = data else { return Vec::new() };
    let arr = d.get("slots").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    arr.iter()
        .map(|s| ComboSlotInput {
            name: s.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
            qty: s.get("qty").and_then(Value::as_i64).unwrap_or(1),
            default_product_id: s.get("default_product_id").and_then(Value::as_str).unwrap_or("").trim().to_string(),
            swaps: s
                .get("swaps")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[])
                .iter()
                .map(|w| ComboSwapInput {
                    product_id: w.get("product_id").and_then(Value::as_str).unwrap_or("").trim().to_string(),
                    surcharge: w.get("surcharge").and_then(Value::as_i64).unwrap_or(0),
                })
                .collect(),
        })
        .collect()
}

/// Pulled `cafe_config` (`combo`): `Ok(false)` = deferred (the combo or a component product is unknown here).
pub(crate) fn apply_remote_combo(conn: &Connection, combo_id: &str, data: Option<&Map<String, Value>>) -> DbResult<bool> {
    let slots = slots_from_data(data);
    validate_slots(combo_id, &slots).map_err(|e| DbError::Validation(format!("cafe_config: kombo: {e}")))?;
    if !slots.is_empty() {
        let exists = |id: &str| -> DbResult<bool> {
            Ok(conn.query_row("SELECT EXISTS(SELECT 1 FROM products WHERE id = ?1)", params![id], |r| r.get(0))?)
        };
        if !exists(combo_id)? {
            return Ok(false);
        }
        for s in &slots {
            if !exists(&s.default_product_id)? {
                return Ok(false);
            }
            for w in &s.swaps {
                if !exists(&w.product_id)? {
                    return Ok(false);
                }
            }
        }
        // The editor's component rules (`check_component`), except "deactivated": that is checked at sale time.
        for pid in slots.iter().flat_map(|s| std::iter::once(&s.default_product_id).chain(s.swaps.iter().map(|w| &w.product_id))) {
            match remote_component_check(conn, combo_id, pid)? {
                RemoteComponent::Fine => {}
                RemoteComponent::Defer => {
                    // Probably an ordering effect (that product's own "no longer a combo" event is still on its way):
                    // retried later, nothing written.
                    tracing::warn!(combo = %combo_id, component = %pid, "cafe_config kombo: tarkibda boshqa kombo — keyinroq qayta uriniladi");
                    return Ok(false);
                }
                RemoteComponent::Refused(msg) => {
                    tracing::warn!(combo = %combo_id, component = %pid, %msg, "cafe_config kombo rad etildi");
                    return Err(DbError::Validation(format!("cafe_config: kombo: {msg}")));
                }
            }
        }
    }
    write_slots(conn, combo_id, &slots)?;
    Ok(true)
}

enum RemoteComponent {
    Fine,
    /// Retry later (a combo here / not known yet): nothing written.
    Defer,
    Refused(String),
}

/// Pulled definition: a weighed / marked component is refused (the editor never allows it), a component that is a
/// combo itself here is deferred. Deactivated components are accepted (checkout refuses to sell them).
fn remote_component_check(conn: &Connection, combo_id: &str, product_id: &str) -> DbResult<RemoteComponent> {
    let row: Option<(String, bool, bool)> = conn
        .query_row(
            "SELECT name, is_weighed, is_marked FROM products WHERE id = ?1",
            params![product_id],
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, r.get::<_, i64>(2)? != 0)),
        )
        .optional()?;
    let Some((name, weighed, marked)) = row else { return Ok(RemoteComponent::Defer) };
    if weighed || marked {
        return Ok(RemoteComponent::Refused(format!("«{name}» tarozi yoki markirovkali tovar: komboga qo'shib bo'lmaydi")));
    }
    let is_combo: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM cafe_combo_slots WHERE combo_id = ?1) AND ?1 <> ?2",
        params![product_id, combo_id],
        |r| r.get(0),
    )?;
    Ok(if is_combo { RemoteComponent::Defer } else { RemoteComponent::Fine })
}

/// Product that may be a component: active, piece product (not weighed, not marked), not a combo.
fn check_component(conn: &Connection, combo_id: &str, product_id: &str) -> DbResult<()> {
    let row: Option<(String, bool, bool, bool)> = conn
        .query_row(
            "SELECT name, is_active, is_weighed, is_marked FROM products WHERE id = ?1",
            params![product_id],
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, r.get::<_, i64>(2)? != 0, r.get::<_, i64>(3)? != 0)),
        )
        .optional()?;
    let Some((name, active, weighed, marked)) = row else {
        return Err(DbError::NotFound(format!("Tovar topilmadi: {product_id}")));
    };
    if !active {
        return Err(DbError::Validation(format!("«{name}» o'chirilgan")));
    }
    if weighed || marked {
        return Err(DbError::Validation(format!("«{name}» tarozi yoki markirovkali tovar: komboga qo'shib bo'lmaydi")));
    }
    let is_combo: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM cafe_combo_slots WHERE combo_id = ?1) AND ?1 <> ?2",
        params![product_id, combo_id],
        |r| r.get(0),
    )?;
    if is_combo {
        return Err(DbError::Validation(format!("«{name}» o'zi kombo: kombo ichida kombo bo'lmaydi")));
    }
    Ok(())
}

impl Database {
    /// Definition of a combo (every choice, also inactive ones); `None` = not a combo.
    pub fn cafe_combo(&self, combo_id: &str) -> DbResult<Option<ComboDef>> {
        self.with_conn(|conn| Ok(load_defs(conn, Some(combo_id))?.remove(combo_id)))
    }

    /// Ids of all combo products.
    pub fn cafe_combo_ids(&self) -> DbResult<HashSet<String>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT DISTINCT combo_id FROM cafe_combo_slots")?;
            let ids = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<HashSet<_>, _>>()?;
            Ok(ids)
        })
    }

    /// Replaces the slots of a combo (empty = no longer a combo) and queues a `cafe_config` (`combo`) event. The
    /// combo product becomes stockless (its stock is in its components).
    pub fn cafe_combo_save(&self, combo_id: &str, slots: &[ComboSlotInput]) -> DbResult<()> {
        validate_slots(combo_id, slots).map_err(DbError::Validation)?;
        let combo: Option<(bool, bool, bool)> = self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT is_weighed, is_marked, track_stock FROM products WHERE id = ?1 AND is_active = 1",
                    params![combo_id],
                    |r| Ok((r.get::<_, i64>(0)? != 0, r.get::<_, i64>(1)? != 0, r.get::<_, i64>(2)? != 0)),
                )
                .optional()?)
        })?;
        let Some((weighed, marked, tracked)) = combo else {
            return Err(DbError::NotFound(format!("Kombo mahsuloti topilmadi: {combo_id}")));
        };
        if !slots.is_empty() && (weighed || marked) {
            return Err(DbError::Validation("Tarozi yoki markirovkali mahsulot kombo bo'la olmaydi".into()));
        }
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            for s in slots {
                check_component(&tx, combo_id, &s.default_product_id)?;
                for w in &s.swaps {
                    check_component(&tx, combo_id, &w.product_id)?;
                }
            }
            // Only after every component passed, and in the same transaction: a refused definition leaves the
            // product's `track_stock` (and its queued `product_upsert`) untouched.
            if !slots.is_empty() && tracked {
                super::menu::set_track_stock_tx(&tx, combo_id, false, &crate::db::now_iso())?;
            }
            write_slots(&tx, combo_id, slots)?;
            super::config_sync::enqueue_current_tx(&tx, super::config_sync::KIND_COMBO, combo_id)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// The combo rule of sales (`combos_active`): cafe / fast-food + "Kombo" + "Qoldiqsiz taomlar". `false` on error.
    pub fn cafe_combos_active(&self) -> bool {
        self.with_conn(|conn| Ok(combos_active(conn))).unwrap_or(false)
    }

    /// What a cart line of `product_id` is sold as RIGHT NOW, resolved exactly like checkout does (`ComboBook`): the
    /// live definition, live surcharges, unknown / deactivated swaps falling back to the slot default. `None` =
    /// checkout sells it as a plain product (combos off, not a combo, the product tracks its own stock, is weighed or
    /// sold as a pack). Cart screens use it so their total is always what checkout will charge.
    pub fn cafe_combo_live_pick(&self, product_id: &str, picks: &[ComboSlotPick], sold_as_pack: bool) -> DbResult<Option<ComboPick>> {
        self.with_conn(|conn| {
            if sold_as_pack || !combos_active(conn) {
                return Ok(None);
            }
            let row: Option<(bool, bool)> = conn
                .query_row(
                    "SELECT track_stock, is_weighed FROM products WHERE id = ?1 AND is_active = 1",
                    params![product_id],
                    |r| Ok((r.get::<_, i64>(0)? != 0, r.get::<_, i64>(1)? != 0)),
                )
                .optional()?;
            match row {
                Some((false, false)) => {}
                _ => return Ok(None),
            }
            let defs = load_defs(conn, Some(product_id))?;
            Ok(defs.get(product_id).map(|d| resolve_pick(d, picks)).filter(|p| !p.items.is_empty()))
        })
    }

    /// Editor search: products that can be a component of `combo_id`.
    pub fn cafe_combo_candidates(&self, query: &str, combo_id: &str, limit: i64) -> DbResult<Vec<ComboCandidate>> {
        let q = query.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let pattern = format!("%{q}%");
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, sale_price FROM products
                 WHERE is_active = 1 AND is_weighed = 0 AND is_marked = 0 AND id <> ?2
                   AND id NOT IN (SELECT combo_id FROM cafe_combo_slots)
                   AND (name LIKE ?1 ESCAPE '\\' OR barcode LIKE ?1 ESCAPE '\\')
                 ORDER BY name COLLATE NOCASE LIMIT ?3",
            )?;
            let rows = stmt
                .query_map(params![pattern, combo_id, limit.clamp(1, 200)], |r| {
                    Ok(ComboCandidate { product_id: r.get(0)?, name: r.get(1)?, price: r.get(2)? })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }
}

// ------------------------------------------------------------------ checkout / refund

/// A combo line resolved inside the checkout transaction.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedCombo {
    pub components: Vec<ResolvedComponent>,
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedComponent {
    pub product_id: String,
    pub name: String,
    pub barcode: String,
    /// Pieces per combo.
    pub qty: i64,
    pub surcharge: i64,
    pub cost_price: i64,
    pub track_stock: bool,
    pub stock_qty: i64,
}

impl ResolvedCombo {
    pub fn surcharge(&self) -> i64 {
        self.components.iter().fold(0i64, |a, c| a.saturating_add(c.surcharge.max(0)))
    }

    pub fn component_lines(&self) -> Vec<ComboComponentLine> {
        self.components
            .iter()
            .map(|c| ComboComponentLine { product_id: c.product_id.clone(), name: c.name.clone(), qty: c.qty })
            .collect()
    }

    /// Unit cost of one combo: a stockless component (a recipe dish) at its portion cost, others at cost price.
    pub fn unit_cost(&self, recipes: &super::recipes::RecipeBook) -> i64 {
        combo_unit_cost(self.components.iter().map(|c| {
            let cost = if c.track_stock { c.cost_price } else { recipes.unit_cost(&c.product_id, false).unwrap_or(c.cost_price) };
            (cost, c.qty)
        }))
    }
}

/// The combos in force for one checkout (empty for shops / module off / stockless rule off).
#[derive(Debug, Default)]
pub(crate) struct ComboBook {
    defs: HashMap<String, ComboDef>,
}

impl ComboBook {
    /// Never fails: a read error is logged and the sale goes on without combos (combo products sell plain).
    pub(crate) fn load_tx(conn: &Connection, cafe_stockless: bool) -> Self {
        if !cafe_stockless || !combos_enabled(conn) {
            return Self::default();
        }
        match load_defs(conn, None) {
            Ok(defs) => Self { defs },
            Err(err) => {
                tracing::warn!(error = %err, "kombolarni o'qib bo'lmadi: sotuv kombosiz o'tadi");
                Self::default()
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    /// `Ok(None)` = not a combo (or combos are off). `Err` = a component (the picked swap or the default) was
    /// deactivated: the combo must not be sold (Uzbek message for the cashier).
    pub(crate) fn resolve(&self, product_id: &str, picks: &[ComboSlotPick]) -> Result<Option<ResolvedCombo>, String> {
        let Some(def) = self.defs.get(product_id) else { return Ok(None) };
        if let Some(off) = inactive_component(def, picks) {
            return Err(format!(
                "tarkibidagi «{}» o'chirilgan. Kombo tarkibini yangilang yoki qatorni olib tashlang",
                off.name
            ));
        }
        let components: Vec<ResolvedComponent> = resolve_choices(def, picks)
            .into_iter()
            .map(|(s, c)| ResolvedComponent {
                product_id: c.product_id.clone(),
                name: c.name.clone(),
                barcode: c.barcode.clone(),
                qty: s.qty.max(1),
                // The cart's add-time snapshot when the pick is this choice (same rule as the screen).
                surcharge: slot_surcharge(pick_of(picks, s.slot_no), c),
                cost_price: c.cost_price,
                track_stock: c.track_stock,
                stock_qty: c.stock_qty,
            })
            .collect();
        if components.is_empty() {
            return Ok(None);
        }
        Ok(Some(ResolvedCombo { components }))
    }
}

/// Picks of item `index` from the cafe meta (`None` / empty = defaults).
pub(crate) fn picks_for(meta: Option<&super::CafeOrderMeta>, index: usize, product_id: &str) -> Vec<ComboSlotPick> {
    meta.and_then(|m| m.combos.iter().find(|c| c.item_index == index && c.product_id == product_id))
        .map(|c| c.picks.clone())
        .unwrap_or_default()
}

/// Deducts the components of the sold combos (`(combo, portions)`), inside the sale transaction. Stock-tracked
/// components were checked by the checkout and are deducted exactly (`cafe_combo_usage` + `stock_adjust` "kombo");
/// stockless components with a texnik karta go through the recipe path. A database error fails the sale.
pub(crate) fn deduct_tx(
    conn: &Connection,
    sale_id: &str,
    sold: &[(ResolvedCombo, i64)],
    recipes: &super::recipes::RecipeBook,
    actor: &str,
    now: &str,
) -> DbResult<()> {
    let mut direct: BTreeMap<String, (String, i64)> = BTreeMap::new();
    let mut recipe_items: Vec<SaleItemRecord> = Vec::new();
    for (combo, portions) in sold {
        for c in &combo.components {
            let need = c.qty.saturating_mul(*portions);
            if need <= 0 {
                continue;
            }
            if c.track_stock {
                let e = direct.entry(c.product_id.clone()).or_insert_with(|| (c.barcode.clone(), 0));
                e.1 = e.1.saturating_add(need);
            } else {
                recipe_items.push(SaleItemRecord {
                    extra: Default::default(),
                    id: String::new(),
                    sale_id: sale_id.to_string(),
                    product_id: c.product_id.clone(),
                    product_name: c.name.clone(),
                    barcode: c.barcode.clone(),
                    sold_as_pack: false,
                    pack_qty: 1,
                    input_qty: need,
                    base_qty: need,
                    unit_price: 0,
                    unit_cost: 0,
                    line_total: 0,
                    line_profit: 0,
                    marking_code: None,
                    is_weighed: false,
                    unit: String::new(),
                });
            }
        }
    }
    for (product_id, (barcode, need)) in &direct {
        conn.execute("UPDATE products SET stock_qty = stock_qty - ?1 WHERE id = ?2", params![need, product_id])?;
        conn.execute(
            "INSERT INTO cafe_combo_usage (sale_id, product_id, qty_base) VALUES (?1, ?2, ?3)
             ON CONFLICT(sale_id, product_id) DO UPDATE SET qty_base = qty_base + excluded.qty_base",
            params![sale_id, product_id, need],
        )?;
        enqueue_adjust(conn, product_id, barcode, -need, actor, now, sale_id)?;
    }
    if !recipe_items.is_empty() {
        // Not moved by the checkout: the recipe path deducts their ingredients (never blocks, clamps at 0).
        let moved = vec![false; recipe_items.len()];
        recipes.deduct_tx(conn, sale_id, &recipe_items, &moved, actor, now);
    }
    Ok(())
}

/// Refund of a whole receipt: gives back what its sale deducted from combo components (`cafe_combo_usage`) with
/// reverse `stock_adjust` events. Recipe components are given back by `recipes::refund_tx`. No-op for other sales.
pub(crate) fn refund_tx(conn: &Connection, original_sale_id: &str, refund_id: &str, actor: &str, now: &str) -> DbResult<()> {
    let rows: Vec<(String, i64, String)> = {
        let mut stmt = conn.prepare(
            "SELECT u.product_id, u.qty_base, COALESCE(p.barcode, '')
             FROM cafe_combo_usage u LEFT JOIN products p ON p.id = u.product_id
             WHERE u.sale_id = ?1 AND u.qty_base > 0 ORDER BY u.product_id",
        )?;
        let rows = stmt
            .query_map(params![original_sale_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    for (product_id, qty, barcode) in rows {
        conn.execute("UPDATE products SET stock_qty = stock_qty + ?1 WHERE id = ?2", params![qty, product_id])?;
        enqueue_adjust(conn, &product_id, &barcode, qty, actor, now, refund_id)?;
    }
    Ok(())
}

/// Same wire shape as the recipe `stock_adjust` (`sale_id` for traceability / own-event recovery).
fn enqueue_adjust(conn: &Connection, product_id: &str, barcode: &str, delta: i64, actor: &str, now: &str, sale_id: &str) -> DbResult<()> {
    if delta == 0 {
        return Ok(());
    }
    let id = new_id();
    let payload = json!({
        "id": id,
        "product_id": product_id,
        "barcode": barcode,
        "delta_base": delta,
        "reason": REASON_COMBO,
        "created_by": actor,
        "created_at": now,
        "sale_id": sale_id,
    });
    enqueue_outbox_as(conn, &id, "stock_adjust", product_id, &payload)?;
    Ok(())
}

/// JSON stored in `cafe_order_lines.components` ('' = none).
pub(crate) fn components_to_db(c: &[ComboComponentLine]) -> String {
    if c.is_empty() {
        String::new()
    } else {
        serde_json::to_string(c).unwrap_or_default()
    }
}

pub(crate) fn components_from_db(raw: &str) -> Vec<ComboComponentLine> {
    if raw.trim().is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(raw).unwrap_or_default()
    }
}

#[cfg(test)]
#[path = "combos_tests.rs"]
mod tests;
