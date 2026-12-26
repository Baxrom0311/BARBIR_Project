//! UI callbacks of boards O3 (Yangi mahsulot / tahrirlash) and O4 (Kirim: partiya).
//!
//! A partiya is a draft list kept in `AppState::kirim_batch`; only "KIRIMNI SAQLASH" writes it, in ONE database
//! transaction (`Database::record_intake_batch`). Nothing here unwraps: a bad input is a message, never a crash.
#![allow(unused_imports)]
use crate::db::intake::{intake_line_costs, normalize_expiry_date, IntakeInput, EXPIRY_SOON_DAYS};
use crate::db::products::Product;
use crate::*;

/// One line of the partiya being typed (not yet in the database).
pub(crate) struct BatchLine {
    pub input: IntakeInput,
    pub expiry: Option<String>,
    pub name: String,
    pub detail: String,
    pub total_cost: i64,
}

// ---------------------------------------------------------------------------------------------------------
// Pure helpers (unit-tested below)
// ---------------------------------------------------------------------------------------------------------

/// `"9000"` -> `"9 000"`; anything but digits is dropped, empty stays empty, at most 12 digits.
pub(crate) fn group_digits(raw: &str) -> String {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).take(12).collect();
    let trimmed = digits.trim_start_matches('0');
    if digits.is_empty() {
        return String::new();
    }
    if trimmed.is_empty() {
        return "0".to_string();
    }
    match trimmed.parse::<i64>() {
        Ok(v) => crate::db::format_uzs(v),
        Err(_) => String::new(),
    }
}

/// `"25012027"` -> `"25.01.2027"` while typing (digits only, at most 8).
pub(crate) fn format_date_digits(raw: &str) -> String {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).take(8).collect();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i == 2 || i == 4 {
            out.push('.');
        }
        out.push(c);
    }
    out
}

/// `"2027-01-25"` -> `"25.01.2027"`.
pub(crate) fn date_for_display(iso: &str) -> String {
    match chrono::NaiveDate::parse_from_str(iso, "%Y-%m-%d") {
        Ok(d) => d.format("%d.%m.%Y").to_string(),
        Err(_) => iso.to_string(),
    }
}

/// Estimated width of a chip (13px bold text + 16px side padding); Slint cannot wrap, so Rust places the chips.
pub(crate) fn chip_width(label: &str) -> f32 {
    (label.chars().count() as f32 * 5.8 + 32.0).max(56.0)
}

pub(crate) const CHIP_H: f32 = 40.0;
pub(crate) const CHIP_GAP: f32 = 8.0;

/// Flows chips left to right and wraps into rows of `max_w`. Returns `(x, y, w)` per chip and the row count.
pub(crate) fn flow_chips(labels: &[String], max_w: f32) -> (Vec<(f32, f32, f32)>, usize) {
    let (mut x, mut row) = (0.0f32, 0usize);
    let mut out = Vec::with_capacity(labels.len());
    for l in labels {
        let w = chip_width(l).min(max_w);
        if x > 0.0 && x + w > max_w {
            x = 0.0;
            row += 1;
        }
        out.push((x, row as f32 * (CHIP_H + CHIP_GAP), w));
        x += w + CHIP_GAP;
    }
    (out, if labels.is_empty() { 0 } else { row + 1 })
}

pub(crate) fn rows_height(rows: usize) -> f32 {
    if rows == 0 {
        CHIP_H
    } else {
        rows as f32 * CHIP_H + (rows as f32 - 1.0) * CHIP_GAP
    }
}

/// What the quantity/price fields of one Kirim line add up to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct EntryCalc {
    pub total_base: i64,
    pub unit_cost: i64,
    pub pack_cost: i64,
    pub line_total: i64,
}

pub(crate) fn entry_calc(
    weighed: bool,
    pack_qty: i64,
    packs: i64,
    units: i64,
    by_pack: bool,
    price: i64,
) -> Option<EntryCalc> {
    let pq = if weighed { 1 } else { pack_qty.max(1) };
    let (total_base, unit_cost, pack_cost, line_total) =
        intake_line_costs(weighed, pq, packs, units, by_pack && !weighed && pq > 1, price).ok()?;
    Some(EntryCalc { total_base, unit_cost, pack_cost, line_total })
}

/// Second line of a partiya row: `8 blok · 54 000 /blok`, `2 blok + 4 dona · 60 000 /blok`, `24 dona · 6 000 /dona`.
pub(crate) fn line_detail(weighed: bool, packs: i64, units: i64, total_base: i64, by_pack: bool, price: i64) -> String {
    line_detail_unit(if weighed { "kg" } else { "dona" }, packs, units, total_base, by_pack, price)
}

/// [`line_detail`] for a product with an explicit unit (`dona` / `kg` / `litr` / `metr`).
pub(crate) fn line_detail_unit(unit: &str, packs: i64, units: i64, total_base: i64, by_pack: bool, price: i64) -> String {
    if crate::weight::is_measured_unit(unit) {
        let unit = crate::weight::normalize_unit(unit);
        return format!("{} · {} /{unit}", crate::weight::format_qty_stock(total_base, unit), crate::db::format_uzs(price));
    }
    if by_pack {
        let qty = match (packs > 0, units > 0) {
            (true, true) => format!("{packs} blok + {units} dona"),
            (true, false) => format!("{packs} blok"),
            _ => format!("{units} dona"),
        };
        format!("{qty} · {} /blok", crate::db::format_uzs(price))
    } else {
        format!("{total_base} dona · {} /dona", crate::db::format_uzs(price))
    }
}

/// Result card of the product form. All values are per dona (per kg for weighed goods).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ProductCalc {
    pub pack_cost: i64,
    pub pack_sale: i64,
    pub profit: i64,
    /// Markup in tenths of a percent (`333` = 33,3%); `None` when the cost is unknown.
    pub markup_tenths: Option<i64>,
}

pub(crate) fn product_calc(cost: i64, sale: i64, pack_sale_typed: i64, pack_qty: i64) -> ProductCalc {
    let pq = pack_qty.max(1);
    let pack_sale = if pack_sale_typed > 0 { pack_sale_typed } else { sale.saturating_mul(pq) };
    let profit = sale.saturating_sub(cost);
    let markup_tenths = if cost > 0 { Some(profit.saturating_mul(1000) / cost) } else { None };
    ProductCalc { pack_cost: cost.saturating_mul(pq), pack_sale, profit, markup_tenths }
}

pub(crate) fn format_markup(tenths: i64) -> String {
    let neg = tenths < 0;
    let a = tenths.abs();
    format!("{}{},{}%", if neg { "-" } else { "" }, a / 10, a % 10)
}

pub(crate) fn signed_uzs(v: i64) -> String {
    if v >= 0 {
        format!("+{}", crate::db::format_uzs(v))
    } else {
        crate::db::format_uzs(v)
    }
}

/// Where a partiya's total stands against what was paid.
/// 0 = nothing to show, 1 = the rest is debt, 2 = fully paid, 3 = paid more than the total.
pub(crate) fn debt_state(total: i64, paid: i64) -> (i32, String) {
    if total <= 0 {
        return (0, String::new());
    }
    if paid > total {
        (3, "To'langan summa partiya jamidan katta!".to_string())
    } else if paid == total {
        (2, "To'liq to'landi".to_string())
    } else {
        (1, format!("Qarz: {} so'm ta'minotchi hisobiga yoziladi", crate::db::format_uzs(total - paid)))
    }
}

/// Who is doing the warehouse work right now: the person who unlocked Ombor (so the journal says WHO did it, even
/// when a cashier's session is still the signed-in one), otherwise the signed-in user.
pub(crate) fn actor_name(ui: &MainWindow, state: &AppState) -> String {
    state
        .ombor_actor
        .as_ref()
        .map(|a| a.full_name.clone())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| ui.get_active_user().to_string())
}

/// A debt must belong to somebody: when part of the partiya stays unpaid the supplier has to be named.
pub(crate) fn debt_needs_supplier(total: i64, paid: i64, supplier: &str) -> Option<&'static str> {
    if supplier.trim().is_empty() && total > paid.max(0) {
        Some("Qarz yozish uchun ta'minotchini tanlang yoki to'langan summaga hammasini kiriting")
    } else {
        None
    }
}

/// What the number keypad does to the text of a field. `fresh` = the first key after focusing the field replaces the
/// old value; `decimal` allows one comma (weighed goods). Anything else leaves the text as it is.
pub(crate) fn keypad_apply(current: &str, key: &str, fresh: bool, decimal: bool) -> String {
    let base = if fresh { "" } else { current };
    if key == "back" {
        let mut s = base.to_string();
        s.pop();
        return s;
    }
    if key == "," || key == "." {
        if !decimal || base.contains(',') || base.contains('.') {
            return current.to_string();
        }
        return if base.is_empty() { "0,".to_string() } else { format!("{base},") };
    }
    if key.len() == 1 && key.chars().all(|c| c.is_ascii_digit()) {
        return format!("{base}{key}");
    }
    current.to_string()
}

/// Which Kirim field gets the cursor after a product was picked: Blok when the product has a pack, otherwise Dona/kg.
/// (0 = scan box, 1 = blok, 2 = dona/kg, 3 = narx)
pub(crate) fn kirim_focus_after_pick(weighed: bool, pack_qty: i64) -> i32 {
    if !weighed && pack_qty > 1 {
        1
    } else {
        2
    }
}

/// Asks the Kirim screen to move the cursor (see `KirimScreen::focus-target`).
pub(crate) fn kirim_focus(ui: &MainWindow, target: i32) {
    ui.set_kirim_focus_target(target);
    ui.set_kirim_focus_tick(ui.get_kirim_focus_tick().wrapping_add(1));
}

/// The partiya being typed survives a restart: it is kept as JSON in the `settings` table.
const KIRIM_DRAFT_KEY: &str = "kirim_draft";

#[derive(serde::Serialize, serde::Deserialize)]
struct DraftLine {
    input: IntakeInput,
    expiry: Option<String>,
    name: String,
    detail: String,
    total_cost: i64,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct DraftBatch {
    supplier: String,
    paid: String,
    lines: Vec<DraftLine>,
}

pub(crate) fn draft_to_json(lines: &[BatchLine], supplier: &str, paid: &str) -> String {
    let batch = DraftBatch {
        supplier: supplier.to_string(),
        paid: paid.to_string(),
        lines: lines
            .iter()
            .map(|l| DraftLine {
                input: l.input.clone(),
                expiry: l.expiry.clone(),
                name: l.name.clone(),
                detail: l.detail.clone(),
                total_cost: l.total_cost,
            })
            .collect(),
    };
    serde_json::to_string(&batch).unwrap_or_default()
}

/// `None` when the text is not a draft; an unreadable draft is simply not restored.
pub(crate) fn draft_from_json(raw: &str) -> Option<(Vec<BatchLine>, String, String)> {
    let batch: DraftBatch = serde_json::from_str(raw).ok()?;
    let lines = batch
        .lines
        .into_iter()
        .map(|l| BatchLine { input: l.input, expiry: l.expiry, name: l.name, detail: l.detail, total_cost: l.total_cost })
        .collect();
    Some((lines, batch.supplier, batch.paid))
}

/// Saves (or, for an empty partiya, removes) the draft. A failed write never interrupts the work.
pub(crate) fn persist_draft(ui: &MainWindow, state: &AppState) {
    let value = if state.kirim_batch.is_empty() {
        String::new()
    } else {
        draft_to_json(&state.kirim_batch, ui.get_kirim_supplier().as_str(), ui.get_kirim_paid().as_str())
    };
    if let Err(e) = state.db.set_setting(KIRIM_DRAFT_KEY, &value) {
        tracing::warn!(error = %e, "kirim qoralamasini saqlab bo'lmadi");
    }
}

/// Puts a saved draft back (called once at start).
pub(crate) fn restore_draft(ui: &MainWindow, state: &mut AppState) {
    let raw = state.db.get_setting(KIRIM_DRAFT_KEY).ok().flatten().unwrap_or_default();
    if raw.trim().is_empty() {
        return;
    }
    if let Some((lines, supplier, paid)) = draft_from_json(&raw) {
        if !lines.is_empty() && state.kirim_batch.is_empty() {
            state.kirim_batch = lines;
            ui.set_kirim_supplier(supplier.into());
            ui.set_kirim_paid(paid.into());
            refresh_kirim(ui, state);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Kirim (O4)
// ---------------------------------------------------------------------------------------------------------

const PRESET_CATEGORIES: [&str; 5] = ["Ichimliklar", "Sut", "Non", "Shirinlik", "Maishiy"];

fn tashkent_clock() -> String {
    let now = chrono::Utc::now().with_timezone(&crate::db::tashkent_offset());
    format!("bugun, {}", now.format("%H:%M"))
}

/// Recomputes every derived text of the Kirim screen (entry totals, the partiya list, the debt line).
pub(crate) fn refresh_kirim(ui: &MainWindow, state: &AppState) {
    let weighed = ui.get_kirim_sel_weighed();
    let pq = (ui.get_kirim_pack_qty() as i64).max(1);
    let has_pack = !weighed && pq > 1;
    let by_pack = ui.get_kirim_by_pack() && has_pack;
    let price = parse_i64_digits(&ui.get_kirim_cost());
    let (packs, units) = if weighed {
        (0, crate::weight::parse_kg(ui.get_kirim_units().as_str()).unwrap_or(0))
    } else {
        (parse_i64_digits(&ui.get_kirim_packs()), parse_i64_digits(&ui.get_kirim_units()))
    };
    let calc = entry_calc(weighed, pq, packs, units, by_pack, price);
    let (total_text, conv_label, conv_text) = match &calc {
        Some(c) if weighed => (
            crate::weight::format_qty_stock(c.total_base, crate::weight::unit_of(true, ui.get_kirim_sel_unit().as_str())),
            "JAMI SUMMA".to_string(),
            crate::db::format_uzs(c.line_total),
        ),
        Some(c) => {
            let (label, v) = if by_pack { ("1 DONA", c.unit_cost) } else { ("1 BLOK", c.pack_cost) };
            (format!("{} dona", c.total_base), if has_pack { label } else { "JAMI SUMMA" }.to_string(), {
                if has_pack { crate::db::format_uzs(v) } else { crate::db::format_uzs(c.line_total) }
            })
        }
        None => ("0 dona".to_string(), "1 DONA".to_string(), "0".to_string()),
    };
    ui.set_kirim_total_text(total_text.into());
    ui.set_kirim_conv_label(conv_label.into());
    ui.set_kirim_conv_text(conv_text.into());
    ui.set_kirim_has_pack(has_pack);

    let rows: Vec<KirimLineRow> = state
        .kirim_batch
        .iter()
        .map(|l| KirimLineRow {
            name: l.name.clone().into(),
            detail: l.detail.clone().into(),
            total_text: crate::db::format_uzs(l.total_cost).into(),
            expiry_text: l.expiry.as_deref().map(|d| format!("muddati {}", date_for_display(d))).unwrap_or_default().into(),
        })
        .collect();
    let total: i64 = state.kirim_batch.iter().fold(0i64, |a, l| a.saturating_add(l.total_cost));
    ui.set_kirim_batch_head(
        if rows.is_empty() { "PARTIYA · BO'SH".to_string() } else { format!("PARTIYA · {} TOVAR", rows.len()) }.into(),
    );
    ui.set_kirim_lines(ModelRc::new(VecModel::from(rows)));
    ui.set_kirim_batch_time(tashkent_clock().into());
    ui.set_kirim_batch_total(crate::db::format_uzs(total).into());
    let paid = parse_i64_digits(&ui.get_kirim_paid());
    let (kind, text) = debt_state(total, paid);
    ui.set_kirim_debt_kind(kind);
    ui.set_kirim_debt_text(text.into());
}

fn clear_entry(ui: &MainWindow) {
    ui.set_kirim_sel_id("".into());
    ui.set_kirim_sel_name("".into());
    ui.set_kirim_sel_info("".into());
    ui.set_kirim_sel_expiring(false);
    ui.set_kirim_sel_weighed(false);
    ui.set_kirim_pack_qty(1);
    ui.set_kirim_packs("".into());
    ui.set_kirim_units("".into());
    ui.set_kirim_cost("".into());
    ui.set_kirim_expiry("".into());
    ui.set_kirim_by_pack(true);
    ui.set_kirim_search("".into());
    ui.set_kirim_results(ModelRc::new(VecModel::from(Vec::<KirimPickRow>::new())));
}

/// Picks a product for the entry area of the Kirim screen (pre-filling its last known cost).
pub(crate) fn select_for_kirim(ui: &MainWindow, state: &mut AppState, product_id: &str) {
    let Ok(p) = state.db.get_product_by_id(product_id) else {
        ui.set_kirim_error("Tovar topilmadi".into());
        return;
    };
    let pq = if p.is_weighed { 1 } else { p.pack_qty.max(1) };
    let expiring = state
        .db
        .expiring_products(EXPIRY_SOON_DAYS)
        .map(|v| v.iter().any(|e| e.product_id == p.id))
        .unwrap_or(false);
    let last_expiry = state.db.latest_expiry_of(&p.id).ok().flatten();
    let stock = crate::weight::stock_label_unit(p.unit_code(), p.stock_qty, 1);
    let mut info = if p.is_weighed {
        format!("{} · o'lchanadigan ({}) · hozir {}", p.barcode, p.unit_code(), stock)
    } else if pq > 1 {
        format!("{} · 1 blok = {} dona · hozir {} dona", p.barcode, pq, p.stock_qty)
    } else {
        format!("{} · hozir {} dona", p.barcode, p.stock_qty)
    };
    if let Some(d) = last_expiry {
        info.push_str(&format!(" · muddat {}", date_for_display(&d)));
    }
    // The stored purchase price is pre-filled for the owner only: the warehouse clerk types the invoice price himself.
    let cost = if !ui.get_is_owner_session() {
        0
    } else if p.is_weighed || pq == 1 {
        p.cost_price
    } else {
        p.effective_pack_cost_price()
    };
    ui.set_kirim_sel_id(p.id.clone().into());
    ui.set_kirim_sel_name(p.name.clone().into());
    ui.set_kirim_sel_info(info.into());
    ui.set_kirim_sel_expiring(expiring);
    ui.set_kirim_sel_weighed(p.is_weighed);
    ui.set_kirim_sel_unit(p.unit_code().into());
    ui.set_kirim_pack_qty(pq as i32);
    ui.set_kirim_packs(if p.is_weighed || pq == 1 { "" } else { "1" }.into());
    ui.set_kirim_units("".into());
    ui.set_kirim_by_pack(!p.is_weighed && pq > 1);
    ui.set_kirim_cost(if cost > 0 { group_digits(&cost.to_string()) } else { String::new() }.into());
    ui.set_kirim_expiry("".into());
    ui.set_kirim_search("".into());
    ui.set_kirim_results(ModelRc::new(VecModel::from(Vec::<KirimPickRow>::new())));
    ui.set_kirim_error("".into());
    ui.set_kirim_unknown_code("".into());
    if ui.get_kirim_supplier().trim().is_empty() && state.kirim_batch.is_empty() {
        if let Ok((_, sup)) = state.db.product_form_meta(&p.id) {
            if !sup.is_empty() {
                ui.set_kirim_supplier(sup.into());
            }
        }
    }
    refresh_kirim(ui, state);
    // the cursor goes to the quantity (scan -> blok -> narx -> "qo'shish" -> scan box again)
    kirim_focus(ui, kirim_focus_after_pick(p.is_weighed, pq));
}

fn pick_rows(db: &Database, query: &str) -> Vec<KirimPickRow> {
    db.search_products(query, crate::db::products::ProductFilter::All, None, 6)
        .unwrap_or_default()
        .into_iter()
        .map(|p| KirimPickRow {
            id: p.id.clone().into(),
            name: p.name.clone().into(),
            sub: format!("{}{}", p.barcode, if p.is_weighed { format!(" · {}", p.unit_code()) } else if p.pack_qty > 1 { format!(" · 1 blok = {} dona", p.pack_qty) } else { String::new() }).into(),
            stock: crate::weight::stock_label_unit(p.unit_code(), p.stock_qty, 1).into(),
        })
        .collect()
}

fn add_line(ui: &MainWindow, state: &mut AppState) {
    let pid = ui.get_kirim_sel_id().to_string();
    if pid.is_empty() {
        ui.set_kirim_error("Avval tovarni skanerlang yoki nomini yozib tanlang".into());
        return;
    }
    let Ok(p) = state.db.get_product_by_id(&pid) else {
        ui.set_kirim_error("Tovar topilmadi".into());
        return;
    };
    let weighed = p.is_weighed;
    let pq = if weighed { 1 } else { p.pack_qty.max(1) };
    let (packs, units) = if weighed {
        match crate::weight::parse_kg_positive(ui.get_kirim_units().as_str()) {
            Ok(g) => (0, g),
            Err(m) => {
                ui.set_kirim_error(format!("Miqdor ({}): {m}", p.unit_code()).into());
                return;
            }
        }
    } else {
        let packs = match validation::parse_strict_qty(&ui.get_kirim_packs(), "Blok soni", true) {
            Ok(v) => v,
            Err(e) => {
                ui.set_kirim_error(e.to_string().into());
                return;
            }
        };
        let units = match validation::parse_strict_qty(&ui.get_kirim_units(), "Dona soni", true) {
            Ok(v) => v,
            Err(e) => {
                ui.set_kirim_error(e.to_string().into());
                return;
            }
        };
        (packs, units)
    };
    if packs == 0 && units == 0 {
        ui.set_kirim_error("Miqdorni kiriting (blok yoki dona)".into());
        return;
    }
    let price = match validation::parse_strict_uzs(&ui.get_kirim_cost(), "Narx", true) {
        Ok(v) => v,
        Err(e) => {
            ui.set_kirim_error(e.to_string().into());
            return;
        }
    };
    let expiry = match normalize_expiry_date(&ui.get_kirim_expiry()) {
        Ok(v) => v,
        Err(e) => {
            ui.set_kirim_error(e.to_string().into());
            return;
        }
    };
    if let Some(d) = &expiry {
        let today = chrono::Utc::now().with_timezone(&crate::db::tashkent_offset()).date_naive();
        if chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").map(|x| x < today).unwrap_or(false) {
            ui.set_kirim_error("Yaroqlilik muddati o'tib ketgan — sanani tekshiring".into());
            return;
        }
    }
    let by_pack = ui.get_kirim_by_pack() && !weighed && pq > 1;
    let Some(calc) = entry_calc(weighed, pq, packs, units, by_pack, price) else {
        ui.set_kirim_error("Miqdor yoki narx juda katta — raqamni tekshiring".into());
        return;
    };
    state.kirim_batch.push(BatchLine {
        input: IntakeInput {
            supplier_id: None,
            supplier_name: String::new(),
            product_id: pid,
            packs_qty: packs,
            units_qty: units,
            entered_as_pack_cost: by_pack,
            entered_price: price,
            paid_uzs: 0,
            notes: "Partiya".to_string(),
            created_by: actor_name(ui, state),
        },
        expiry,
        name: p.name.clone(),
        detail: line_detail_unit(p.unit_code(), packs, units, calc.total_base, by_pack, price),
        total_cost: calc.line_total,
    });
    clear_entry(ui);
    ui.set_kirim_error("".into());
    ui.set_kirim_unknown_code("".into());
    refresh_kirim(ui, state);
    persist_draft(ui, state);
    kirim_focus(ui, 0);
}

fn save_batch(ui: &MainWindow, state: &mut AppState) {
    if state.kirim_batch.is_empty() {
        ui.set_kirim_error("Partiya bo'sh: avval tovar qo'shing".into());
        return;
    }
    let paid = match validation::parse_strict_uzs(&ui.get_kirim_paid(), "To'langan summa", true) {
        Ok(v) => v,
        Err(e) => {
            ui.set_kirim_error(e.to_string().into());
            return;
        }
    };
    let supplier = ui.get_kirim_supplier().trim().to_string();
    let actor = actor_name(ui, state);
    let total: i64 = state.kirim_batch.iter().fold(0i64, |a, l| a.saturating_add(l.total_cost));
    if let Some(msg) = debt_needs_supplier(total, paid, &supplier) {
        ui.set_kirim_error(msg.into());
        return;
    }
    let lines: Vec<(IntakeInput, Option<String>)> = state
        .kirim_batch
        .iter()
        .map(|l| {
            let mut input = l.input.clone();
            input.supplier_name = supplier.clone();
            input.created_by = actor.clone();
            (input, l.expiry.clone())
        })
        .collect();
    match state.db.record_intake_batch(lines, paid) {
        Ok(recs) => {
            let total: i64 = recs.iter().fold(0i64, |a, r| a.saturating_add(r.total_cost));
            let debt: i64 = recs.iter().fold(0i64, |a, r| a.saturating_add(r.debt_uzs));
            state.kirim_batch.clear();
            clear_entry(ui);
            ui.set_kirim_paid("".into());
            ui.set_kirim_supplier("".into());
            ui.set_kirim_error("".into());
            persist_draft(ui, state);
            kirim_focus(ui, 0);
            refresh_products_and_kpis(ui, state, &ui.get_search_text());
            refresh_analytics_and_suppliers(ui, state);
            refresh_recent_intakes(ui, state);
            refresh_kirim(ui, state);
            state.sync_state.trigger_now();
            let msg = if debt > 0 {
                format!("Kirim saqlandi: {} tovar, {} so'm (qarz {} so'm)", recs.len(), crate::db::format_uzs(total), crate::db::format_uzs(debt))
            } else {
                format!("Kirim saqlandi: {} tovar, {} so'm", recs.len(), crate::db::format_uzs(total))
            };
            set_toast(ui, state, &msg, false);
        }
        Err(e) => ui.set_kirim_error(e.to_string().into()),
    }
}

// ---------------------------------------------------------------------------------------------------------
// Product form (O3)
// ---------------------------------------------------------------------------------------------------------

fn chip_models(labels: Vec<(String, i32)>) -> (ModelRc<ChipPos>, f32) {
    let texts: Vec<String> = labels.iter().map(|(l, _)| l.clone()).collect();
    let (pos, rows) = flow_chips(&texts, 488.0);
    let items: Vec<ChipPos> = labels
        .into_iter()
        .zip(pos)
        .map(|((label, kind), (x, y, w))| ChipPos { label: label.into(), kind, x, y, w })
        .collect();
    (ModelRc::new(VecModel::from(items)), rows_height(rows))
}

/// Category and supplier chips of the product form.
pub(crate) fn refresh_form_chips(ui: &MainWindow, state: &AppState) {
    let mut cats: Vec<String> = PRESET_CATEGORIES.iter().map(|s| s.to_string()).collect();
    for c in state.db.list_categories().unwrap_or_default() {
        if !cats.iter().any(|x| x.eq_ignore_ascii_case(&c)) && cats.len() < 8 {
            cats.push(c);
        }
    }
    let mut labels: Vec<(String, i32)> = cats.into_iter().map(|c| (c, 0)).collect();
    labels.push(("+ Yangi".to_string(), 2));
    let (m, h) = chip_models(labels);
    ui.set_pf_cat_chips(m);
    ui.set_pf_cat_h(h);

    let sups: Vec<String> = state.db.list_suppliers().unwrap_or_default().into_iter().map(|s| s.name).collect();
    let mut labels: Vec<(String, i32)> = sups.iter().take(3).map(|s| (s.clone(), 0)).collect();
    if sups.len() > 3 {
        labels.push(("Boshqasi".to_string(), 1));
    }
    labels.push(("+ Yangi".to_string(), 2));
    let (m, h) = chip_models(labels);
    ui.set_pf_sup_chips(m);
    ui.set_pf_sup_h(h);
    let more: Vec<(String, i32)> = sups.iter().skip(3).map(|s| (s.clone(), 0)).collect();
    let (m, h) = chip_models(more);
    ui.set_pf_sup_more(m);
    ui.set_pf_sup_more_h(h);
}

/// Opens the product form. `product` = None for a new product (everything cleared by the caller), Some for edit.
pub(crate) fn prepare_form(ui: &MainWindow, state: &AppState, product: Option<&Product>) {
    ui.set_pf_new(product.is_none());
    ui.set_pf_title(if product.is_some() { "Mahsulotni tahrirlash" } else { "Yangi mahsulot" }.into());
    ui.set_pf_active(0);
    let (kind, supplier) = match product {
        Some(p) => state.db.product_form_meta(&p.id).unwrap_or_else(|_| ("Blok".into(), String::new())),
        None => ("Blok".to_string(), String::new()),
    };
    let pq = ui.get_intake_pack_qty() as i64;
    let weighed = ui.get_intake_is_weighed();
    ui.set_intake_pack_kind(if weighed || pq <= 1 { "Qadoqsiz".to_string() } else { kind }.into());
    ui.set_intake_supplier_name(supplier.into());
    let preset = [6, 12, 20, 24].contains(&pq);
    ui.set_pf_pack_custom(if pq > 1 && !preset { pq.to_string() } else { String::new() }.into());
    // Money fields are shown grouped ("9 000").
    ui.set_intake_cost_price(group_digits(ui.get_intake_cost_price().as_str()).into());
    ui.set_intake_sale_price(group_digits(ui.get_intake_sale_price().as_str()).into());
    ui.set_intake_pack_sale_price(group_digits(ui.get_intake_pack_sale_price().as_str()).into());
    refresh_form_chips(ui, state);
    recalc_form(ui, state);
    ui.set_product_form_open(true);
    ui.set_ombor_tab(0);
}

/// Result card + automatic SKU of the product form.
pub(crate) fn recalc_form(ui: &MainWindow, state: &AppState) {
    let weighed = ui.get_intake_is_weighed();
    let pq = if weighed || ui.get_intake_pack_kind().as_str() == "Qadoqsiz" { 1 } else { (ui.get_intake_pack_qty() as i64).max(1) };
    let cost = parse_i64_digits(&ui.get_intake_cost_price());
    let sale = parse_i64_digits(&ui.get_intake_sale_price());
    let pack_sale_typed = parse_i64_digits(&ui.get_intake_pack_sale_price());
    let c = product_calc(cost, sale, pack_sale_typed, pq);
    ui.set_pf_pack_cost_label(format!("Qadoq kelish ({pq} dona)").into());
    ui.set_pf_pack_sale_label(format!("Qadoq sotuv ({pq} dona)").into());
    ui.set_pf_pack_cost(if cost > 0 { crate::db::format_uzs(c.pack_cost) } else { "—".to_string() }.into());
    ui.set_pf_pack_sale(if sale > 0 || pack_sale_typed > 0 { crate::db::format_uzs(c.pack_sale) } else { "—".to_string() }.into());
    ui.set_pf_pack_sale_auto(if sale > 0 { crate::db::format_uzs(sale.saturating_mul(pq)) } else { String::new() }.into());
    match (sale > 0, c.markup_tenths) {
        (true, Some(t)) => {
            ui.set_pf_profit(signed_uzs(c.profit).into());
            ui.set_pf_profit_ok(c.profit >= 0);
            ui.set_pf_markup(format!("Ustama {}", format_markup(t)).into());
        }
        _ => {
            ui.set_pf_profit("—".into());
            ui.set_pf_profit_ok(true);
            ui.set_pf_markup("".into());
        }
    }
    // Automatic SKU (never optional): the form shows the number the product will get (the next free one, kept while
    // the form stays open); an old product that never had a code gets one when it is edited.
    if ui.get_intake_sku().is_empty() {
        ui.set_intake_sku(state.db.next_free_sku().unwrap_or_default().into());
    }
}

pub(crate) fn set_form_money(ui: &MainWindow, field: i32, grouped: String) {
    match field {
        1 => ui.set_intake_cost_price(grouped.into()),
        2 => ui.set_intake_sale_price(grouped.into()),
        3 => ui.set_intake_pack_sale_price(grouped.into()),
        _ => {}
    }
}

fn get_form_money(ui: &MainWindow, field: i32) -> String {
    match field {
        1 => ui.get_intake_cost_price().to_string(),
        2 => ui.get_intake_sale_price().to_string(),
        3 => ui.get_intake_pack_sale_price().to_string(),
        _ => String::new(),
    }
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.on_kirim_search_changed(move |text| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                let rows = if text.trim().is_empty() { Vec::new() } else { pick_rows(&st.db, text.trim()) };
                ui.set_kirim_results(ModelRc::new(VecModel::from(rows)));
                ui.set_kirim_unknown_code("".into());
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.on_kirim_search_submitted(move |text| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                let code = text.trim().to_string();
                if code.is_empty() {
                    return;
                }
                // A scanner types the code and presses Enter: an exact barcode/SKU wins over a name search.
                let exact = st.db.resolve_scanned_code(&code).ok().flatten().map(|m| m.product.id);
                let id = exact.or_else(|| st.db.search_products(&code, crate::db::products::ProductFilter::All, None, 1).ok().and_then(|v| v.into_iter().next()).map(|p| p.id));
                match id {
                    Some(id) => select_for_kirim(&ui, &mut st, &id),
                    None => {
                        ui.set_kirim_error(format!("«{code}» topilmadi. Pastdagi «+ Yangi mahsulot» tugmasi bilan qo'shing.").into());
                        ui.set_kirim_unknown_code(code.chars().take(24).collect::<String>().into());
                    }
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.on_kirim_pick(move |id| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                select_for_kirim(&ui, &mut st, id.as_str());
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.on_kirim_recalc(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                refresh_kirim(&ui, &st);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        // 0 = cost, 1 = paid (grouped digits), 2 = expiry (dotted date), 3 = blok, 4 = dona / kg
        ui.on_kirim_field_edited(move |which, text| {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                apply_field_edit(&ui, &st, which, &text);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        // The number keypad under the entry card: `fresh` = the first key replaces the old value of the field.
        ui.on_kirim_key(move |which, key, fresh| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                if !(0..=4).contains(&which) {
                    return;
                }
                let current = match which {
                    0 => ui.get_kirim_cost(),
                    1 => ui.get_kirim_paid(),
                    2 => ui.get_kirim_expiry(),
                    3 => ui.get_kirim_packs(),
                    _ => ui.get_kirim_units(),
                }
                .to_string();
                let decimal = which == 4 && ui.get_kirim_sel_weighed();
                let next = keypad_apply(&current, key.as_str(), fresh, decimal);
                apply_field_edit(&ui, &st, which, &next);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        // Unknown barcode in Kirim: open the new-product form with that code and come back to Kirim after saving.
        ui.on_kirim_new_product(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                let code = ui.get_kirim_unknown_code().to_string();
                crate::callbacks::ombor::begin_new_product(&ui, &st, &code);
                ui.set_kirim_return(true);
                ui.set_kirim_unknown_code("".into());
                ui.set_kirim_error("".into());
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.on_kirim_add_line(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                add_line(&ui, &mut st);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.on_kirim_remove_line(move |idx| {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                if idx >= 0 && (idx as usize) < st.kirim_batch.len() {
                    st.kirim_batch.remove(idx as usize);
                }
                refresh_kirim(&ui, &st);
                persist_draft(&ui, &st);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.on_kirim_pay_all(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                let total: i64 = st.kirim_batch.iter().fold(0i64, |a, l| a.saturating_add(l.total_cost));
                ui.set_kirim_paid(if total > 0 { crate::db::format_uzs(total) } else { String::new() }.into());
                refresh_kirim(&ui, &st);
                persist_draft(&ui, &st);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.on_kirim_save_batch(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.touch_activity();
                save_batch(&ui, &mut st);
            }
        });
    }

    // ---- product form ----
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.on_pf_recalc(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                recalc_form(&ui, &st);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.on_pf_edited(move |field, text| {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                set_form_money(&ui, field, group_digits(&text));
                ui.set_pf_active(field);
                ui.set_intake_error("".into());
                recalc_form(&ui, &st);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        // The on-screen keypad of the form types into the active money field (or the custom pack size).
        ui.on_pf_key(move |key| {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                let field = ui.get_pf_active();
                let key = key.to_string();
                if field == 4 {
                    let mut cur = ui.get_pf_pack_custom().to_string();
                    if key == "back" {
                        cur.pop();
                    } else if key.len() == 1 && cur.len() < 4 {
                        cur.push_str(&key);
                    }
                    apply_custom_pack(&ui, &cur);
                } else if (1..=3).contains(&field) {
                    let mut digits: String = get_form_money(&ui, field).chars().filter(|c| c.is_ascii_digit()).collect();
                    if key == "back" {
                        digits.pop();
                    } else if key.len() == 1 && key.chars().all(|c| c.is_ascii_digit()) {
                        digits.push_str(&key);
                    }
                    set_form_money(&ui, field, group_digits(&digits));
                    ui.set_intake_error("".into());
                }
                recalc_form(&ui, &st);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st_rc = Rc::clone(state);
        ui.on_pf_pack_custom_edited(move |text| {
            if let Some(ui) = ui_weak.upgrade() {
                let st = st_rc.borrow();
                let cleaned: String = text.chars().filter(|c| c.is_ascii_digit()).take(4).collect();
                apply_custom_pack(&ui, &cleaned);
                recalc_form(&ui, &st);
            }
        });
    }

    // a partiya typed before the last restart comes back
    if let Ok(mut st) = state.try_borrow_mut() {
        restore_draft(ui, &mut st);
    }
}

/// Stores the edited text of one Kirim field (0 narx, 1 to'landi, 2 muddat, 3 blok, 4 dona/kg) in its clean form.
fn apply_field_edit(ui: &MainWindow, st: &AppState, which: i32, text: &str) {
    match which {
        0 => ui.set_kirim_cost(group_digits(text).into()),
        1 => ui.set_kirim_paid(group_digits(text).into()),
        2 => ui.set_kirim_expiry(format_date_digits(text).into()),
        3 => ui.set_kirim_packs(text.chars().filter(|c| c.is_ascii_digit()).take(9).collect::<String>().into()),
        _ => {
            let cleaned: String = if ui.get_kirim_sel_weighed() {
                text.chars().filter(|c| c.is_ascii_digit() || *c == ',' || *c == '.').take(9).collect()
            } else {
                text.chars().filter(|c| c.is_ascii_digit()).take(9).collect()
            };
            ui.set_kirim_units(cleaned.into());
        }
    }
    ui.set_kirim_error("".into());
    refresh_kirim(ui, st);
    if which == 1 {
        persist_draft(ui, st);
    }
}

fn apply_custom_pack(ui: &MainWindow, digits: &str) {
    ui.set_pf_pack_custom(digits.into());
    if let Ok(n) = digits.parse::<i32>() {
        if n >= 2 {
            ui.set_intake_pack_qty(n);
        }
    }
}

/// Debug-only: `BARIBIZ_DEV_KIRIM=1` fills a sample partiya, `BARIBIZ_DEV_PRODUCT=1|2` opens the product form
/// (1 = new, 2 = edit of the first product).
pub(crate) fn dev_apply(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    let mut st = state.borrow_mut();
    if std::env::var("BARIBIZ_DEV_KIRIM").is_ok() {
        let _ = st.db.create_supplier_with_deadline("Coca-Cola Bottlers", "", "", 0, "");
        let mk = |st: &mut AppState, name: &str, barcode: &str, pq: i64, stock: i64, cost: i64, sale: i64| {
            st.db
                .upsert_product(crate::db::products::UpsertProductInput {
                    id: None,
                    name: name.into(),
                    barcode: barcode.into(),
                    pack_barcode: None,
                    category: "Sut".into(),
                    pack_qty: pq,
                    stock_qty: stock,
                    min_stock_qty: 6,
                    cost_price: cost,
                    sale_price: sale,
                    pack_sale_price: None,
                    is_marked: false,
                })
                .ok()
        };
        let qatiq = mk(&mut st, "Qatiq 0.5L", "4780000000022", 10, 18, 6_000, 8_000);
        let list = st.db.search_products("", crate::db::products::ProductFilter::All, None, 10).unwrap_or_default();
        let find = |n: &str| list.iter().find(|p| p.name.starts_with(n)).map(|p| p.id.clone());
        let today = chrono::Utc::now().with_timezone(&crate::db::tashkent_offset()).date_naive();
        let mut add = |st: &mut AppState, id: Option<String>, packs: i64, units: i64, price: i64, by_pack: bool, exp: Option<String>, weighed: bool| {
            let Some(id) = id else { return };
            let Ok(p) = st.db.get_product_by_id(&id) else { return };
            let pq = p.pack_qty.max(1);
            let Some(c) = entry_calc(weighed, pq, packs, units, by_pack, price) else { return };
            st.kirim_batch.push(BatchLine {
                input: IntakeInput {
                    supplier_id: None,
                    supplier_name: String::new(),
                    product_id: id,
                    packs_qty: packs,
                    units_qty: units,
                    entered_as_pack_cost: by_pack,
                    entered_price: price,
                    paid_uzs: 0,
                    notes: "Partiya".into(),
                    created_by: "dev".into(),
                },
                expiry: exp,
                name: p.name,
                detail: line_detail(weighed, packs, units, c.total_base, by_pack, price),
                total_cost: c.line_total,
            });
        };
        add(&mut st, find("Coca-Cola"), 8, 0, 54_000, true, None, false);
        add(&mut st, find("Fanta"), 4, 0, 84_000, true, None, false);
        add(&mut st, qatiq.as_ref().map(|p| p.id.clone()), 2, 4, 60_000, true, Some((today + chrono::Duration::days(30)).format("%Y-%m-%d").to_string()), false);
        if let Some(q) = qatiq {
            let _ = st.db.record_intake_batch(
                vec![(
                    IntakeInput {
                        supplier_id: None,
                        supplier_name: String::new(),
                        product_id: q.id.clone(),
                        packs_qty: 0,
                        units_qty: 1,
                        entered_as_pack_cost: false,
                        entered_price: 6_000,
                        paid_uzs: 0,
                        notes: String::new(),
                        created_by: "dev".into(),
                    },
                    Some((today + chrono::Duration::days(12)).format("%Y-%m-%d").to_string()),
                )],
                6_000,
            );
            select_for_kirim(ui, &mut st, &q.id);
            ui.set_kirim_packs("2".into());
            ui.set_kirim_units("4".into());
            ui.set_kirim_expiry("25.01.2027".into());
        }
        ui.set_kirim_supplier("Coca-Cola Bottlers".into());
        ui.set_kirim_paid("500 000".into());
        ui.set_ombor_tab(1);
        refresh_kirim(ui, &st);
    }
    if std::env::var("BARIBIZ_DEV_KIRIM").is_ok() || std::env::var("BARIBIZ_DEV_PRODUCT").is_ok() {
        ui.set_is_owner_session(true);
    }
    if let Ok(v) = std::env::var("BARIBIZ_DEV_PRODUCT") {
        let _ = st.db.create_supplier_with_deadline("Coca-Cola Bottlers", "", "", 0, "");
        let _ = st.db.create_supplier_with_deadline("Nestle", "", "", 0, "");
        let _ = st.db.create_supplier_with_deadline("Sut-Mahsulot", "", "", 0, "");
        if v == "2" {
            if let Some(p) = st.db.search_products("Coca", crate::db::products::ProductFilter::All, None, 1).ok().and_then(|l| l.into_iter().next()) {
                ui.set_intake_product_id(p.id.clone().into());
                ui.set_intake_product_name(p.name.clone().into());
                ui.set_intake_barcode(p.barcode.clone().into());
                ui.set_intake_category(p.category.clone().into());
                ui.set_intake_pack_qty(p.pack_qty as i32);
                ui.set_intake_cost_price(p.cost_price.to_string().into());
                ui.set_intake_sale_price(p.sale_price.to_string().into());
                ui.set_intake_sku(p.sku.clone().into());
                ui.set_intake_is_weighed(p.is_weighed);
                ui.set_intake_unit(p.unit_code().into());
                prepare_form(ui, &st, Some(&p));
            }
        } else {
            ui.set_intake_product_name("Coca-Cola 1.5L".into());
            ui.set_intake_barcode("4780000000011".into());
            ui.set_intake_category("Ichimliklar".into());
            ui.set_intake_pack_qty(6);
            ui.set_intake_cost_price("9000".into());
            ui.set_intake_sale_price("12000".into());
            ui.set_intake_supplier_name("Coca-Cola Bottlers".into());
            ui.set_pf_active(2);
            prepare_form(ui, &st, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_digits_like_the_boards() {
        assert_eq!(group_digits("9000"), "9 000");
        assert_eq!(group_digits("1 234 567"), "1 234 567");
        assert_eq!(group_digits("abc"), "");
        assert_eq!(group_digits("000"), "0");
        assert_eq!(group_digits("0012"), "12");
    }

    #[test]
    fn dates_are_dotted_while_typing() {
        assert_eq!(format_date_digits("2501"), "25.01");
        assert_eq!(format_date_digits("25012027"), "25.01.2027");
        assert_eq!(format_date_digits("25.01.20277"), "25.01.2027");
        assert_eq!(date_for_display("2027-01-25"), "25.01.2027");
    }

    #[test]
    fn chips_wrap_into_rows() {
        let labels: Vec<String> = ["Ichimliklar", "Sut", "Non", "Shirinlik", "Maishiy", "+ Yangi"].iter().map(|s| s.to_string()).collect();
        let (pos, rows) = flow_chips(&labels, 300.0);
        assert!(rows >= 2, "six chips do not fit one 300px row");
        assert_eq!(pos[0].0, 0.0);
        assert!(pos.iter().all(|(x, _, w)| x + w <= 300.0 + 0.01));
        let (_, one) = flow_chips(&labels[..2], 488.0);
        assert_eq!(one, 1);
    }

    #[test]
    fn board_example_qatiq_two_blok_four_dona() {
        // 2 blok + 4 dona of a 10-pack, 60 000 per blok: 24 dona, 6 000 per dona, 132 400 so'm.
        let c = entry_calc(false, 10, 2, 4, true, 60_000).expect("calc");
        assert_eq!(c, EntryCalc { total_base: 24, unit_cost: 6_000, pack_cost: 60_000, line_total: 144_000 });
        assert_eq!(line_detail(false, 2, 4, 24, true, 60_000), "2 blok + 4 dona · 60 000 /blok");
        assert_eq!(line_detail(false, 8, 0, 48, true, 54_000), "8 blok · 54 000 /blok");
        assert_eq!(line_detail(false, 0, 24, 24, false, 6_000), "24 dona · 6 000 /dona");
        assert_eq!(line_detail(true, 0, 0, 12_500, false, 15_000), "12,5 kg · 15 000 /kg");
        assert_eq!(line_detail_unit("litr", 0, 0, 3_200, false, 8_000), "3,2 litr · 8 000 /litr");
        assert_eq!(line_detail_unit("metr", 0, 0, 7_500, false, 2_000), "7,5 metr · 2 000 /metr");
    }

    #[test]
    fn two_way_price_entry_gives_the_same_money() {
        let by_blok = entry_calc(false, 6, 3, 2, true, 54_000).expect("a");
        let by_dona = entry_calc(false, 6, 3, 2, false, 9_000).expect("b");
        assert_eq!(by_blok.total_base, 20);
        assert_eq!(by_blok.unit_cost, 9_000);
        assert_eq!(by_blok.line_total, by_dona.line_total);
        assert_eq!(by_dona.pack_cost, 54_000);
    }

    #[test]
    fn board_example_product_result_card() {
        // Coca-Cola 1.5L: 6 per blok, cost 9 000, sale 12 000.
        let c = product_calc(9_000, 12_000, 0, 6);
        assert_eq!(c, ProductCalc { pack_cost: 54_000, pack_sale: 72_000, profit: 3_000, markup_tenths: Some(333) });
        assert_eq!(format_markup(333), "33,3%");
        assert_eq!(signed_uzs(3_000), "+3 000");
        assert_eq!(signed_uzs(-500), "-500");
        // a typed blok price wins over the automatic one; unknown cost has no markup
        assert_eq!(product_calc(0, 12_000, 70_000, 6).pack_sale, 70_000);
        assert_eq!(product_calc(0, 12_000, 0, 6).markup_tenths, None);
    }

    #[test]
    fn an_unpaid_rest_needs_a_named_supplier() {
        assert!(debt_needs_supplier(900_400, 500_000, "").is_some());
        assert!(debt_needs_supplier(900_400, 500_000, "   ").is_some());
        assert!(debt_needs_supplier(900_400, 0, "").is_some());
        assert!(debt_needs_supplier(900_400, 500_000, "Coca-Cola Bottlers").is_none());
        // fully paid needs no supplier
        assert!(debt_needs_supplier(900_400, 900_400, "").is_none());
    }

    #[test]
    fn keypad_first_key_replaces_then_appends() {
        // fresh field: the digit replaces the old value, the next ones append
        assert_eq!(keypad_apply("12 000", "5", true, false), "5");
        assert_eq!(keypad_apply("5", "0", false, false), "50");
        // back on a fresh field clears it; later it removes one character
        assert_eq!(keypad_apply("12 000", "back", true, false), "");
        assert_eq!(keypad_apply("50", "back", false, false), "5");
        assert_eq!(keypad_apply("", "back", false, false), "");
        // the comma only works for measured goods and only once
        assert_eq!(keypad_apply("12", ",", false, false), "12");
        assert_eq!(keypad_apply("12", ",", false, true), "12,");
        assert_eq!(keypad_apply("12,5", ",", false, true), "12,5");
        assert_eq!(keypad_apply("99", ",", true, true), "0,");
        // anything else is ignored
        assert_eq!(keypad_apply("7", "x", false, true), "7");
        assert_eq!(keypad_apply("7", "12", false, true), "7");
    }

    #[test]
    fn cursor_goes_to_blok_for_packed_goods_else_dona() {
        assert_eq!(kirim_focus_after_pick(false, 6), 1);
        assert_eq!(kirim_focus_after_pick(false, 1), 2);
        assert_eq!(kirim_focus_after_pick(true, 1), 2);
        assert_eq!(kirim_focus_after_pick(true, 12), 2);
    }

    #[test]
    fn the_partiya_draft_survives_a_round_trip() {
        let line = BatchLine {
            input: IntakeInput {
                supplier_id: None,
                supplier_name: String::new(),
                product_id: "p1".into(),
                packs_qty: 2,
                units_qty: 4,
                entered_as_pack_cost: true,
                entered_price: 60_000,
                paid_uzs: 0,
                notes: "Partiya".into(),
                created_by: "Dilnoza".into(),
            },
            expiry: Some("2027-01-25".into()),
            name: "Qatiq".into(),
            detail: "2 blok + 4 dona".into(),
            total_cost: 144_000,
        };
        let json = draft_to_json(&[line], "Sut-Mahsulot", "100 000");
        let (lines, supplier, paid) = draft_from_json(&json).expect("draft");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].input.product_id, "p1");
        assert_eq!(lines[0].input.packs_qty, 2);
        assert_eq!(lines[0].input.units_qty, 4);
        assert!(lines[0].input.entered_as_pack_cost);
        assert_eq!(lines[0].expiry.as_deref(), Some("2027-01-25"));
        assert_eq!(lines[0].total_cost, 144_000);
        assert_eq!((supplier.as_str(), paid.as_str()), ("Sut-Mahsulot", "100 000"));
        // garbage or an empty value is never restored
        assert!(draft_from_json("").is_none());
        assert!(draft_from_json("{not json").is_none());
    }

    #[test]
    fn debt_line_follows_the_payment() {
        assert_eq!(debt_state(0, 0).0, 0);
        assert_eq!(debt_state(900_400, 500_000), (1, "Qarz: 400 400 so'm ta'minotchi hisobiga yoziladi".to_string()));
        assert_eq!(debt_state(900_400, 900_400).0, 2);
        assert_eq!(debt_state(900_400, 1_000_000).0, 3);
        assert_eq!(debt_state(900_400, 0).0, 1);
    }
}
