//! Kitchen stations ("Oshxona bo'limlari", phase 4, toggle `CafeFeatures::kitchen_stations`): instead of one
//! kitchen ticket, every dish goes to the printer of its category's station (e.g. "Gril", "Bar"); dishes of
//! unmapped categories go to the ordinary kitchen printer (`kitchen_printer_name`). Each station gets a ticket with
//! the same header (order number / table, type, time) and only its own dishes; a modifier option line ("+ Pishloq")
//! and the dish note stay with the dish above it.
//!
//! Configuration is LOCAL to this computer (settings key [`KEY_KITCHEN_STATIONS`], never queued for sync): the
//! station printers are Windows queues of this computer like `kitchen_printer_name`, and a category mapping without
//! its printers means nothing on another kassa (which may have one printer or none). Only the on/off toggle travels
//! with the synced `cafe_features`.
//!
//! With the toggle off nothing here runs: `kitchen.rs` prints the single ticket exactly as before.
//! Never panics: a station whose printer is missing only makes the result `failed`.
use super::features::CafeFeatures;
use super::kitchen::{self, RoundResult};
use super::open_orders::{OpenOrder, SentLine};
use super::orders::CafeOrderRecord;
use crate::db::Database;
use crate::hardware::printer::PrintOutcome;
use crate::hardware::receipt_config::ReceiptConfig;
use crate::hardware::text_enc::{self, EncGuard};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Local (per computer) settings key of [`KitchenStations`].
pub const KEY_KITCHEN_STATIONS: &str = "cafe_kitchen_stations";
/// Most stations one kassa may have.
pub const MAX_STATIONS: usize = 4;
const MAX_NAME_CHARS: usize = 24;
const MAX_PRINTER_CHARS: usize = 128;
/// Label of the ordinary kitchen printer (dishes of unmapped categories) in messages.
pub const DEFAULT_LABEL: &str = "Oshxona";

/// One station: its own Windows printer, printer language, copies and the dish categories it cooks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KitchenStation {
    pub name: String,
    /// Windows printer name of THIS computer.
    pub printer_name: String,
    /// "" = ESC/POS (default), "tspl" = TSPL-only printer.
    pub printer_language: String,
    /// 1..=3
    pub copies: u32,
    /// Product categories (`products.category`, compared without case / surrounding spaces).
    pub categories: Vec<String>,
}

impl Default for KitchenStation {
    fn default() -> Self {
        Self { name: String::new(), printer_name: String::new(), printer_language: String::new(), copies: 1, categories: Vec::new() }
    }
}

impl KitchenStation {
    pub fn tspl(&self) -> bool {
        self.printer_language.trim().eq_ignore_ascii_case("tspl")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KitchenStations {
    pub stations: Vec<KitchenStation>,
}

fn same_text(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

impl KitchenStations {
    /// Missing or broken document = no stations (everything to the ordinary kitchen printer).
    pub fn load(db: &Database) -> Self {
        db.get_setting(KEY_KITCHEN_STATIONS)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
            .map(Self::sanitized)
            .unwrap_or_default()
    }

    /// Validates (messages in Uzbek for the setup screen) and stores locally. Not synced (see the module docs).
    pub fn save(&self, db: &Database) -> Result<(), String> {
        self.validate()?;
        let clean = self.clone().sanitized();
        let raw = serde_json::to_string(&clean).map_err(|e| e.to_string())?;
        db.set_setting(KEY_KITCHEN_STATIONS, &raw).map_err(|e| e.to_string())
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.stations.len() > MAX_STATIONS {
            return Err(format!("Ko'pi bilan {MAX_STATIONS} ta bo'lim bo'lishi mumkin"));
        }
        let mut names: Vec<&str> = Vec::new();
        let mut cats: Vec<(&str, &str)> = Vec::new();
        for (i, s) in self.stations.iter().enumerate() {
            let name = s.name.trim();
            if name.is_empty() {
                return Err(format!("{}-bo'lim nomini kiriting", i + 1));
            }
            if name.chars().count() > MAX_NAME_CHARS {
                return Err(format!("Bo'lim nomi juda uzun (ko'pi bilan {MAX_NAME_CHARS} belgi): {name}"));
            }
            if same_text(name, DEFAULT_LABEL) || names.iter().any(|n| same_text(n, name)) {
                return Err(format!("Bo'lim nomi takrorlanmasin: {name}"));
            }
            if s.printer_name.trim().is_empty() {
                return Err(format!("\"{name}\" bo'limi uchun printerni tanlang"));
            }
            if s.printer_name.trim().chars().count() > MAX_PRINTER_CHARS {
                return Err(format!("\"{name}\" bo'limi printerining nomi juda uzun"));
            }
            if !(1..=3).contains(&s.copies) {
                return Err(format!("\"{name}\" bo'limi: nusxa 1 dan 3 gacha bo'lishi kerak"));
            }
            if !matches!(s.printer_language.trim().to_ascii_lowercase().as_str(), "" | "escpos" | "tspl") {
                return Err(format!("\"{name}\" bo'limi: printer tili noma'lum (ESC/POS yoki TSPL)"));
            }
            for c in s.categories.iter().map(|c| c.trim()).filter(|c| !c.is_empty()) {
                if let Some((_, other)) = cats.iter().find(|(cc, _)| same_text(cc, c)) {
                    return Err(format!("\"{c}\" kategoriyasi ikki bo'limda: {other} va {name}"));
                }
                cats.push((c, name));
            }
            names.push(name);
        }
        Ok(())
    }

    /// Trims, clamps and drops duplicates (a category stays with the first station that lists it).
    fn sanitized(mut self) -> Self {
        self.stations.truncate(MAX_STATIONS);
        let mut seen: Vec<String> = Vec::new();
        for s in &mut self.stations {
            s.name = s.name.trim().to_string();
            s.printer_name = s.printer_name.trim().to_string();
            s.printer_language = if s.tspl() { "tspl".into() } else { String::new() };
            s.copies = s.copies.clamp(1, 3);
            let mut cats = Vec::new();
            for c in std::mem::take(&mut s.categories) {
                let c = c.trim().to_string();
                if c.is_empty() || seen.iter().any(|x| same_text(x, &c)) {
                    continue;
                }
                seen.push(c.clone());
                cats.push(c);
            }
            s.categories = cats;
        }
        self
    }

    /// Station of a category (`None` = the ordinary kitchen printer).
    pub fn station_for(&self, category: &str) -> Option<usize> {
        if category.trim().is_empty() {
            return None;
        }
        self.stations.iter().position(|s| s.categories.iter().any(|c| same_text(c, category)))
    }

    /// Station name, or [`DEFAULT_LABEL`] for the ordinary kitchen printer.
    pub fn label(&self, target: Option<usize>) -> String {
        target.and_then(|i| self.stations.get(i)).map(|s| s.name.clone()).unwrap_or_else(|| DEFAULT_LABEL.to_string())
    }
}

// ------------------------------------------------------------------ splitting (pure)

/// Station of every line of `order` (same index; `None` = ordinary kitchen printer). A modifier option line (product
/// in `modifiers`) follows the dish above it, whatever its own category; an option with no dish above it uses its own.
pub fn route_lines(
    order: &CafeOrderRecord,
    modifiers: &HashSet<String>,
    categories: &HashMap<String, String>,
    stations: &KitchenStations,
) -> Vec<Option<usize>> {
    let mut dish: Option<Option<usize>> = None;
    order
        .lines
        .iter()
        .map(|l| {
            let own = stations.station_for(categories.get(&l.product_id).map(String::as_str).unwrap_or(""));
            if modifiers.contains(&l.product_id) {
                dish.unwrap_or(own)
            } else {
                dish = Some(own);
                own
            }
        })
        .collect()
}

/// One station's share of an order.
#[derive(Debug, Clone, PartialEq)]
pub struct TicketPart {
    /// `None` = ordinary kitchen printer.
    pub target: Option<usize>,
    /// The order with only this station's lines (same header fields, original line order).
    pub order: CafeOrderRecord,
}

/// Splits `order` by `targets` (from [`route_lines`]). Stations come in configuration order, the ordinary kitchen
/// printer last; a station with nothing to cook (no line with `kitchen_qty() > 0`) is skipped, so a table round
/// reaches only the stations that have new dishes.
pub fn split_order(order: &CafeOrderRecord, targets: &[Option<usize>], station_count: usize) -> Vec<TicketPart> {
    let norm = |t: Option<usize>| t.filter(|i| *i < station_count);
    let mut keys: Vec<Option<usize>> = (0..station_count).map(Some).collect();
    keys.push(None);
    keys.into_iter()
        .filter_map(|key| {
            let mut part = order.clone();
            part.lines = order
                .lines
                .iter()
                .enumerate()
                .filter(|(i, _)| norm(targets.get(*i).copied().flatten()) == key)
                .map(|(_, l)| l.clone())
                .collect();
            kitchen::has_kitchen_lines(&part).then_some(TicketPart { target: key, order: part })
        })
        .collect()
}

/// One result per station ticket: `printed` only when EVERY station printed. The message names the stations that
/// failed (with the printer's message) or, on success, the stations printed.
pub fn aggregate(results: &[(String, PrintOutcome)]) -> PrintOutcome {
    if results.is_empty() {
        return PrintOutcome { status: crate::hardware::printer::PrinterStatus::Unknown, sent_to_hardware: false, fallback_used: false, message: "Oshxonaga yuboriladigan taom yo'q".into() };
    }
    let sent = results.iter().all(|(_, o)| o.sent_to_hardware);
    let fallback_used = results.iter().any(|(_, o)| o.fallback_used);
    let message = if sent {
        let names: Vec<&str> = results.iter().map(|(l, _)| l.as_str()).collect();
        format!("Chop etildi: {}", names.join(", "))
    } else {
        results
            .iter()
            .filter(|(_, o)| !o.sent_to_hardware)
            .map(|(l, o)| format!("{l}: {}", o.message))
            .collect::<Vec<_>>()
            .join("; ")
    };
    PrintOutcome { status: crate::hardware::printer::PrinterStatus::Unknown, sent_to_hardware: sent, fallback_used, message }
}

/// What an unpaid table round may record as sent when only some stations printed: lines of the stations in `ok`,
/// plus the lines with nothing to cook (drinks), each by its OPEN LINE id (a "+ Pishloq" under a dish of a failed
/// station must stay unsent even when another "+ Pishloq" printed). `round` must be
/// `cafe_open_order_kitchen_round(open)` (one line per open line, same order); a mismatching line is not recorded.
pub fn sent_snapshot(open: &OpenOrder, round: &CafeOrderRecord, targets: &[Option<usize>], ok: &[Option<usize>]) -> Vec<SentLine> {
    open.lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            let q = l.unsent_qty();
            let rl = round.lines.get(i)?;
            if q <= 0 || rl.product_id != l.product_id {
                return None;
            }
            let printed = rl.kitchen_qty() == 0 || targets.get(i).is_some_and(|t| ok.contains(t));
            printed.then(|| SentLine::of(l, q))
        })
        .collect()
}

/// `round` limited to the lines routed to the stations in `ok` (what actually reached a printer). Same header.
pub fn printed_part(round: &CafeOrderRecord, targets: &[Option<usize>], ok: &[Option<usize>]) -> CafeOrderRecord {
    let mut part = round.clone();
    part.lines = round
        .lines
        .iter()
        .enumerate()
        .filter(|(i, _)| targets.get(*i).is_some_and(|t| ok.contains(t)))
        .map(|(_, l)| l.clone())
        .collect();
    part
}

/// "+ QO'SHIMCHA" for a station's share of a table round: only when THIS share already had dishes cooked before
/// (a station that failed on the first try and is retried gets a first-round ticket, not an extra one).
pub fn round_extra(part: &CafeOrderRecord) -> bool {
    part.lines.iter().any(|l| l.to_kitchen && l.kitchen_sent_qty > 0)
}

/// The first `OSHXONA` title line of a ticket replaced by the station name (upper case), so the cook at the grill
/// sees `GRIL`. The ordinary kitchen printer keeps `OSHXONA`.
fn with_station_title(escpos: Vec<u8>, title: &str, cfg: &ReceiptConfig) -> Vec<u8> {
    let title = title.trim();
    if title.is_empty() {
        return escpos;
    }
    let needle = b"OSHXONA\n";
    let Some(pos) = escpos.windows(needle.len()).position(|w| w == needle) else { return escpos };
    let _enc = EncGuard::set(cfg.encoding);
    let mut out = Vec::with_capacity(escpos.len() + title.len());
    out.extend_from_slice(&escpos[..pos]);
    out.extend_from_slice(&text_enc::encode(&title.to_uppercase()));
    out.push(b'\n');
    out.extend_from_slice(&escpos[pos + needle.len()..]);
    out
}

// ------------------------------------------------------------------ printing

struct Job {
    target: Option<usize>,
    label: String,
    printer: String,
    bytes: Vec<u8>,
}

/// Categories of the order's products (`products.category`). A read error only logs: everything then goes to the
/// ordinary kitchen printer, the ticket still prints.
pub fn product_categories(db: &Database, order: &CafeOrderRecord) -> HashMap<String, String> {
    let ids: HashSet<&str> = order.lines.iter().map(|l| l.product_id.as_str()).collect();
    db.with_conn(|conn| {
        let mut stmt = conn.prepare("SELECT category FROM products WHERE id = ?1")?;
        let mut map = HashMap::new();
        for id in ids {
            let cat: Option<Option<String>> = stmt.query_row(params![id], |r| r.get::<_, Option<String>>(0)).optional()?;
            if let Some(c) = cat.flatten() {
                map.insert(id.to_string(), c);
            }
        }
        Ok(map)
    })
    .unwrap_or_else(|err| {
        tracing::warn!(error = %err, "Taom kategoriyalarini o'qib bo'lmadi: hammasi oshxona printeriga");
        HashMap::new()
    })
}

/// Ready-to-send tickets of `parts`, each in its printer's language and copies (station settings, or the ordinary
/// kitchen printer's for `target = None`).
fn jobs(
    features: &CafeFeatures,
    stations: &KitchenStations,
    parts: &[TicketPart],
    cfg: &ReceiptConfig,
    build: &dyn Fn(&CafeOrderRecord) -> Vec<u8>,
) -> Vec<Job> {
    parts
        .iter()
        .map(|p| match p.target.and_then(|i| stations.stations.get(i)) {
            Some(s) => Job {
                target: p.target,
                label: s.name.clone(),
                printer: s.printer_name.trim().to_string(),
                bytes: kitchen::in_kitchen_language(with_station_title(build(&p.order), &s.name, cfg), s.copies, s.tspl()),
            },
            None => Job {
                target: None,
                label: DEFAULT_LABEL.to_string(),
                // No ordinary kitchen printer (stations only): this share fails as "printer sozlanmagan", the
                // stations still print.
                printer: if kitchen::main_printer_on(features) {
                    features.kitchen_printer_name.trim().to_string()
                } else {
                    String::new()
                },
                bytes: kitchen::in_kitchen_language(build(&p.order), features.kitchen_copies, features.kitchen_tspl()),
            },
        })
        .collect()
}

/// Printer sender (the real one is `send_raw_to_named_printer`; tests pass a fake).
pub type SendFn<'a> = &'a mut dyn FnMut(&str, &[u8]) -> PrintOutcome;

fn send_jobs(jobs: Vec<Job>, send: SendFn<'_>) -> Vec<(Option<usize>, String, PrintOutcome)> {
    jobs.into_iter()
        .map(|j| {
            let outcome = if j.printer.is_empty() {
                PrintOutcome { status: crate::hardware::printer::PrinterStatus::Unknown, sent_to_hardware: false, fallback_used: false, message: "printer sozlanmagan".into() }
            } else {
                send(&j.printer, &j.bytes)
            };
            if !outcome.sent_to_hardware {
                tracing::warn!(station = %j.label, message = %outcome.message, "Oshxona bo'limi cheki chiqmadi");
            }
            (j.target, j.label, outcome)
        })
        .collect()
}

fn labelled(results: &[(Option<usize>, String, PrintOutcome)]) -> Vec<(String, PrintOutcome)> {
    results.iter().map(|(_, l, o)| (l.clone(), o.clone())).collect()
}

fn real_send(printer: &str, bytes: &[u8]) -> PrintOutcome {
    crate::hardware::printer::send_raw_to_named_printer(printer, bytes)
}

fn parts_for(db: &Database, stations: &KitchenStations, order: &CafeOrderRecord, modifiers: &HashSet<String>) -> (Vec<Option<usize>>, Vec<TicketPart>) {
    let cats = product_categories(db, order);
    let targets = route_lines(order, modifiers, &cats, stations);
    let parts = split_order(order, &targets, stations.stations.len());
    (targets, parts)
}

/// Paid order (fast-food sale or a paid table): one ticket per station, `kitchen_status` = `printed` only when
/// every station printed, otherwise `failed`. Called by `kitchen::print_kitchen_ticket` after its checks. Blocking.
pub fn print_paid(db: &Database, features: &CafeFeatures, order: &CafeOrderRecord, cashier: &str) -> PrintOutcome {
    print_paid_with(db, features, &KitchenStations::load(db), order, cashier, &mut real_send)
}

pub fn print_paid_with(
    db: &Database,
    features: &CafeFeatures,
    stations: &KitchenStations,
    order: &CafeOrderRecord,
    cashier: &str,
    send: SendFn<'_>,
) -> PrintOutcome {
    let cfg = ReceiptConfig::load(db);
    let modifiers = db.cafe_modifier_product_ids().unwrap_or_default();
    // Same header on every station: "QO'SHIMCHA" when earlier table rounds of the ORDER were cooked.
    let extra = order.lines.iter().any(|l| l.to_kitchen && l.kitchen_sent_qty > 0);
    let (_, parts) = parts_for(db, stations, order, &modifiers);
    let status_of = |s: &str| {
        if let Err(err) = db.cafe_set_kitchen_status(&order.id, s) {
            tracing::warn!(error = %err, order = %order.id, "Oshxona cheki holatini yozib bo'lmadi");
        }
    };
    if parts.is_empty() {
        status_of("skipped");
        return aggregate(&[]);
    }
    let build = |p: &CafeOrderRecord| kitchen::build_kitchen_ticket_escpos_extra(p, extra, cashier, &cfg, &modifiers);
    let results = send_jobs(jobs(features, stations, &parts, &cfg, &build), send);
    let outcome = aggregate(&labelled(&results));
    status_of(if outcome.sent_to_hardware { "printed" } else { "failed" });
    outcome
}

/// "Qayta chop": the whole order again, every station (each with only its dishes), marked `*** QAYTA CHOP ***`.
/// Status rule of `kitchen::reprint_status` with "sent" = every station printed. Blocking.
pub fn reprint(db: &Database, features: &CafeFeatures, order: &CafeOrderRecord, cashier: &str) -> PrintOutcome {
    reprint_with(db, features, &KitchenStations::load(db), order, cashier, &mut real_send)
}

pub fn reprint_with(
    db: &Database,
    features: &CafeFeatures,
    stations: &KitchenStations,
    order: &CafeOrderRecord,
    cashier: &str,
    send: SendFn<'_>,
) -> PrintOutcome {
    let cfg = ReceiptConfig::load(db);
    let modifiers = db.cafe_modifier_product_ids().unwrap_or_default();
    let mut full = order.clone();
    for line in &mut full.lines {
        line.kitchen_sent_qty = 0;
    }
    let (_, parts) = parts_for(db, stations, &full, &modifiers);
    let build = |p: &CafeOrderRecord| kitchen::build_kitchen_reprint_escpos(p, cashier, &cfg, &modifiers);
    let results = send_jobs(jobs(features, stations, &parts, &cfg, &build), send);
    let outcome = aggregate(&labelled(&results));
    if let Some(status) = kitchen::reprint_status(&order.kitchen_status, outcome.sent_to_hardware) {
        if let Err(err) = db.cafe_set_kitchen_status(&order.id, status) {
            tracing::warn!(error = %err, order = %order.id, "Oshxona cheki holatini yozib bo'lmadi");
        }
    }
    outcome
}

/// Result of [`send_round_with`].
#[derive(Debug, Clone, PartialEq)]
pub struct StationRound {
    pub result: RoundResult,
    /// What reached a printer AND was recorded as sent: `round` limited to the stations that printed (it goes to the
    /// kitchen screen). `None` = nothing printed, or it could not be recorded.
    pub printed: Option<CafeOrderRecord>,
}

/// Unpaid table round by station. Called by `kitchen::send_open_order_round` while it holds the kitchen lock, with
/// the fresh open order and its round (`round` has something for the kitchen). Every station gets only its new
/// dishes. When SOME stations fail, the printed stations' lines (and drinks) are still recorded as sent, so the
/// retry prints only what did not come out (a cook never gets the same dish twice); the result is then `Failed`.
pub fn send_round_with(
    db: &Database,
    features: &CafeFeatures,
    stations: &KitchenStations,
    open: &OpenOrder,
    round: &CafeOrderRecord,
    cashier: &str,
    send: SendFn<'_>,
) -> StationRound {
    let cfg = ReceiptConfig::load(db);
    let modifiers = db.cafe_modifier_product_ids().unwrap_or_default();
    let (targets, parts) = parts_for(db, stations, round, &modifiers);
    let build =
        |p: &CafeOrderRecord| kitchen::build_kitchen_round_escpos_with_modifiers(p, round_extra(p), cashier, &cfg, &modifiers);
    let results = send_jobs(jobs(features, stations, &parts, &cfg, &build), send);
    let outcome = aggregate(&labelled(&results));
    let ok: Vec<Option<usize>> = results.iter().filter(|(_, _, o)| o.sent_to_hardware).map(|(t, _, _)| *t).collect();
    if ok.is_empty() {
        return StationRound { result: RoundResult::Failed(outcome.message), printed: None };
    }
    let snapshot = sent_snapshot(open, round, &targets, &ok);
    let (record_err, printed) = match db.cafe_open_order_add_sent_lines(&open.id, &snapshot) {
        Ok(()) => (None, Some(printed_part(round, &targets, &ok))),
        Err(err) => {
            tracing::warn!(error = %err, order = %open.id, "Oshxona cheki chiqdi, lekin yuborilgan deb belgilanmadi");
            (Some(err.to_string()), None)
        }
    };
    let result = if outcome.sent_to_hardware {
        RoundResult::Printed { record_err }
    } else {
        let mut msg = format!("{}. Qolgan bo'limlarga chiqdi", outcome.message);
        if let Some(e) = record_err {
            msg.push_str(&format!(" (belgilanmadi: {e})"));
        }
        RoundResult::Failed(msg)
    };
    StationRound { result, printed }
}

/// Test ticket of one station ("Test" button): the sample order in that station's language, 1 copy, titled with
/// the station name.
pub fn station_test_bytes(db: &Database, sample: &CafeOrderRecord, station: &KitchenStation) -> Vec<u8> {
    let cfg = ReceiptConfig::load(db);
    let one = kitchen::build_kitchen_ticket_escpos_extra(sample, false, "Test", &cfg, &HashSet::new());
    kitchen::in_kitchen_language(with_station_title(one, &station.name, &cfg), 1, station.tspl())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::orders::CafeOrderLine;

    fn line(pid: &str, qty: i64, sent: i64, note: &str) -> CafeOrderLine {
        CafeOrderLine { product_id: pid.into(), name: pid.to_uppercase(), qty, note: note.into(), to_kitchen: true, kitchen_sent_qty: sent, components: Vec::new() }
    }

    fn drink(pid: &str, qty: i64) -> CafeOrderLine {
        CafeOrderLine { to_kitchen: false, ..line(pid, qty, 0, "") }
    }

    fn order(lines: Vec<CafeOrderLine>) -> CafeOrderRecord {
        CafeOrderRecord {
            id: "o1".into(),
            sale_id: "s1".into(),
            order_no: 27,
            order_day: "2026-12-26".into(),
            order_type: "takeaway".into(),
            table_label: "5".into(),
            note: "tezroq".into(),
            service_charge_uzs: 0,
            kitchen_status: "pending".into(),
            created_at: "2026-12-26T09:05:00Z".into(),
            lines,
            loyalty: None,
            delivery: None,
        }
    }

    fn station(name: &str, printer: &str, cats: &[&str]) -> KitchenStation {
        KitchenStation {
            name: name.into(),
            printer_name: printer.into(),
            categories: cats.iter().map(|c| c.to_string()).collect(),
            ..Default::default()
        }
    }

    fn two_stations() -> KitchenStations {
        KitchenStations { stations: vec![station("Gril", "XP-Gril", &["Shashlik"]), station("Bar", "XP-Bar", &["Ichimliklar", "Kofe"])] }
    }

    fn cats(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(p, c)| (p.to_string(), c.to_string())).collect()
    }

    fn names(part: &TicketPart) -> Vec<String> {
        part.order.lines.iter().map(|l| l.product_id.clone()).collect()
    }

    fn ok(msg: &str) -> PrintOutcome {
        PrintOutcome { status: crate::hardware::printer::PrinterStatus::Unknown, sent_to_hardware: true, fallback_used: false, message: msg.into() }
    }

    fn bad(msg: &str) -> PrintOutcome {
        PrintOutcome { status: crate::hardware::printer::PrinterStatus::Unknown, sent_to_hardware: false, fallback_used: false, message: msg.into() }
    }

    #[test]
    fn lines_split_by_category_and_unmapped_go_to_the_kitchen_printer() {
        let st = two_stations();
        let o = order(vec![line("kabob", 2, 0, ""), line("lavash", 1, 0, ""), line("latte", 1, 0, ""), line("somsa", 3, 0, "")]);
        let c = cats(&[("kabob", "shashlik "), ("lavash", "Taomlar"), ("latte", "KOFE"), ("somsa", "")]);
        let targets = route_lines(&o, &HashSet::new(), &c, &st);
        assert_eq!(targets, vec![Some(0), None, Some(1), None], "category match ignores case and spaces");
        let parts = split_order(&o, &targets, st.stations.len());
        assert_eq!(parts.len(), 3);
        assert_eq!((parts[0].target, names(&parts[0])), (Some(0), vec!["kabob".to_string()]));
        assert_eq!((parts[1].target, names(&parts[1])), (Some(1), vec!["latte".to_string()]));
        assert_eq!((parts[2].target, names(&parts[2])), (None, vec!["lavash".to_string(), "somsa".to_string()]));
        for p in &parts {
            assert_eq!((p.order.order_no, p.order.table_label.as_str(), p.order.note.as_str()), (27, "5", "tezroq"), "same header");
        }
    }

    #[test]
    fn modifier_lines_and_notes_stay_with_their_dish() {
        let st = two_stations();
        // "Pishloq" is an option product in the "Taomlar" category, but it belongs to the kabob above it.
        let o = order(vec![line("kabob", 1, 0, "achchiq"), line("pishloq", 1, 0, ""), line("lavash", 1, 0, ""), line("pishloq", 2, 0, "")]);
        let c = cats(&[("kabob", "Shashlik"), ("lavash", "Taomlar"), ("pishloq", "Kofe")]);
        let mods: HashSet<String> = ["pishloq".to_string()].into_iter().collect();
        let targets = route_lines(&o, &mods, &c, &st);
        assert_eq!(targets, vec![Some(0), Some(0), None, None]);
        let parts = split_order(&o, &targets, 2);
        assert_eq!(names(&parts[0]), vec!["kabob", "pishloq"]);
        assert_eq!(parts[0].order.lines[0].note, "achchiq");
        assert_eq!(names(&parts[1]), vec!["lavash", "pishloq"]);
        // an option with no dish above it uses its own category
        let lone = order(vec![line("pishloq", 1, 0, "")]);
        assert_eq!(route_lines(&lone, &mods, &c, &st), vec![Some(1)]);
    }

    #[test]
    fn stations_with_nothing_to_cook_are_skipped() {
        let st = two_stations();
        let o = order(vec![drink("cola", 2), line("kabob", 1, 0, "")]);
        let c = cats(&[("cola", "Ichimliklar"), ("kabob", "Shashlik")]);
        let parts = split_order(&o, &route_lines(&o, &HashSet::new(), &c, &st), 2);
        assert_eq!(parts.len(), 1, "a drink not sent to the kitchen gives the bar no ticket, the kitchen printer none either");
        assert_eq!(parts[0].target, Some(0));
        assert!(split_order(&order(vec![drink("cola", 1)]), &[Some(1)], 2).is_empty());
    }

    #[test]
    fn a_table_round_reaches_only_stations_with_new_items() {
        let st = two_stations();
        // kabob fully sent in round 1, latte half sent, lavash new
        let o = order(vec![line("kabob", 2, 2, ""), line("latte", 2, 1, ""), line("lavash", 1, 0, "")]);
        let c = cats(&[("kabob", "Shashlik"), ("latte", "Kofe"), ("lavash", "Taomlar")]);
        let parts = split_order(&o, &route_lines(&o, &HashSet::new(), &c, &st), 2);
        let targets: Vec<Option<usize>> = parts.iter().map(|p| p.target).collect();
        assert_eq!(targets, vec![Some(1), None], "the grill has nothing new");
        assert_eq!(parts[0].order.lines[0].kitchen_qty(), 1, "only the unsent remainder");
    }

    #[test]
    fn failure_of_any_station_fails_the_whole_ticket() {
        let all_ok = aggregate(&[("Gril".into(), ok("a")), ("Oshxona".into(), ok("b"))]);
        assert!(all_ok.sent_to_hardware);
        assert_eq!(all_ok.message, "Chop etildi: Gril, Oshxona");
        let one_bad = aggregate(&[("Gril".into(), ok("a")), ("Bar".into(), bad("Printer ulanmagan"))]);
        assert!(!one_bad.sent_to_hardware);
        assert_eq!(one_bad.message, "Bar: Printer ulanmagan");
        assert!(!aggregate(&[]).sent_to_hardware);
    }

    /// A real paid fast-food order with one "Taomlar" dish (lines come from the sale items).
    fn sold_order(db: &Database) -> CafeOrderRecord {
        use crate::cafe::orders::CafeOrderMeta;
        use crate::db::products::UpsertProductInput;
        use crate::db::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod};
        let pid = db
            .upsert_product(UpsertProductInput {
                id: None,
                name: "Lavash".into(),
                barcode: "4780000002001".into(),
                pack_barcode: None,
                category: "Taomlar".into(),
                pack_qty: 1,
                stock_qty: 10,
                min_stock_qty: 0,
                cost_price: 12_000,
                sale_price: 28_000,
                pack_sale_price: None,
                is_marked: false,
            })
            .expect("product")
            .id;
        let shift = db.ensure_open_shift("Ali", 0).expect("shift");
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
                items: vec![CheckoutItemInput { product_id: pid, sold_as_pack: false, input_qty: 2, marking_code: None, variant_id: None }],
                cafe: Some(CafeOrderMeta { order_type: "takeaway".into(), ..CafeOrderMeta::default() }),
            })
            .expect("sale");
        sale.cafe.expect("cafe order")
    }

    #[test]
    fn paid_order_status_is_failed_when_one_station_fails_and_printed_when_all_print() {
        let db = Database::open_in_memory().unwrap();
        let sold = sold_order(&db);
        let mut features = CafeFeatures::preset("fastfood");
        features.kitchen_printer_name = "XP-Oshxona".into();
        features.kitchen_stations = true;
        // every dish of the sample is in "Taomlar": one station for it, nothing for the kitchen printer
        let st = KitchenStations { stations: vec![station("Gril", "XP-Gril", &["Taomlar"])] };
        let mut printers: Vec<String> = Vec::new();
        let out = print_paid_with(&db, &features, &st, &sold, "Ali", &mut |p: &str, b: &[u8]| {
            printers.push(p.to_string());
            assert!(String::from_utf8_lossy(b).contains("GRIL"), "station title on the ticket");
            ok("ok")
        });
        assert!(out.sent_to_hardware);
        assert_eq!(printers, vec!["XP-Gril"]);
        assert_eq!(db.cafe_order_by_sale(&sold.sale_id).unwrap().unwrap().kitchen_status, "printed");

        let st2 = KitchenStations { stations: vec![station("Gril", "XP-Gril", &["Taomlar"]), station("Bar", "XP-Bar", &[])] };
        let out2 = print_paid_with(&db, &features, &st2, &sold, "Ali", &mut |_p: &str, _b: &[u8]| bad("Printer ulanmagan"));
        assert!(!out2.sent_to_hardware);
        assert_eq!(db.cafe_order_by_sale(&sold.sale_id).unwrap().unwrap().kitchen_status, "failed");
    }

    #[test]
    fn partial_round_records_only_printed_stations_and_drinks() {
        let open = OpenOrder {
            id: "oo".into(),
            lines: vec![
                crate::cafe::open_orders::OpenOrderLine { id: "l1".into(), product_id: "kabob".into(), qty: 2, ..Default::default() },
                crate::cafe::open_orders::OpenOrderLine { id: "l2".into(), product_id: "cola".into(), qty: 1, ..Default::default() },
                crate::cafe::open_orders::OpenOrderLine { id: "l3".into(), product_id: "lavash".into(), qty: 3, kitchen_sent_qty: 1, ..Default::default() },
                crate::cafe::open_orders::OpenOrderLine { id: "l4".into(), product_id: "somsa".into(), qty: 1, kitchen_sent_qty: 1, ..Default::default() },
            ],
            ..Default::default()
        };
        let round = order(vec![line("kabob", 2, 0, ""), drink("cola", 1), line("lavash", 3, 1, ""), line("somsa", 1, 1, "")]);
        let targets = vec![Some(0), Some(1), None, None];
        // the grill failed, the kitchen printer printed
        let snap: Vec<(String, String, i64)> =
            sent_snapshot(&open, &round, &targets, &[None]).into_iter().map(|s| (s.line_id, s.product_id, s.qty)).collect();
        assert_eq!(snap, vec![("l2".to_string(), "cola".to_string(), 1), ("l3".to_string(), "lavash".to_string(), 2)]);
        assert!(sent_snapshot(&open, &round, &targets, &[]).iter().all(|s| s.product_id == "cola"));
    }

    fn menu_product(db: &Database, name: &str, barcode: &str, category: &str) -> String {
        use crate::db::products::UpsertProductInput;
        db.upsert_product(UpsertProductInput {
            id: None,
            name: name.into(),
            barcode: barcode.into(),
            pack_barcode: None,
            category: category.into(),
            pack_qty: 1,
            stock_qty: 50,
            min_stock_qty: 0,
            cost_price: 5_000,
            sale_price: 20_000,
            pack_sale_price: None,
            is_marked: false,
        })
        .expect("product")
        .id
    }

    /// Open table order "5" with `lines` (product ids, qty 1 each).
    fn table_order(db: &Database, lines: &[&str]) -> OpenOrder {
        use crate::cafe::open_orders::{CafeTableInput, OpenOrderLineInput};
        let t = db.cafe_table_upsert(&CafeTableInput { label: "5".into(), seats: 4, ..Default::default() }).expect("table");
        let o = db.cafe_open_order_create(&t.id, "").expect("order");
        let input: Vec<OpenOrderLineInput> =
            lines.iter().map(|p| OpenOrderLineInput { product_id: p.to_string(), qty: 1, ..Default::default() }).collect();
        db.cafe_open_order_save_lines(&o.id, &input).expect("lines");
        db.cafe_open_order(&o.id).expect("read").expect("open")
    }

    fn sent_of(db: &Database, id: &str) -> Vec<i64> {
        db.cafe_open_order(id).expect("read").expect("open").lines.iter().map(|l| l.kitchen_sent_qty).collect()
    }

    #[test]
    fn partial_station_round_reaches_the_screen_and_marks_options_on_the_right_dish() {
        use crate::cafe::kitchen::send_open_order_round_with;
        use crate::cafe::modifiers::ModifierGroupInput;
        use crate::cafe::open_orders::OpenOrderLineInput;
        let db = Database::open_in_memory().unwrap();
        let mut f = CafeFeatures::preset("cafe");
        f.kds = true;
        f.kitchen_stations = true;
        f.kitchen_printer = true;
        f.kitchen_printer_name = "XP-Oshxona".into();
        f.save(&db).unwrap();
        let kabob = menu_product(&db, "Kabob", "4780000703001", "Shashlik");
        let lavash = menu_product(&db, "Lavash", "4780000703002", "Taomlar");
        let cheese = menu_product(&db, "Pishloq", "4780000703003", "Qoshimcha");
        db.cafe_modifier_group_save(
            &ModifierGroupInput { id: None, name: "Qo'shimcha".into(), min_select: 0, max_select: 1, sort_order: 0 },
            &[cheese.clone()],
        )
        .unwrap();
        KitchenStations { stations: vec![station("Gril", "XP-Gril", &["Shashlik"])] }.save(&db).unwrap();
        // kabob + cheese (grill), lavash + cheese (kitchen printer)
        let o = table_order(&db, &[&kabob, &cheese, &lavash, &cheese]);
        let f = CafeFeatures::load(&db);

        // round 1: the grill printer is off, the kitchen printer prints
        let res = send_open_order_round_with(&db, &f, &o.id, "Ali", &mut |p: &str, _b: &[u8]| {
            if p == "XP-Gril" { bad("Printer ulanmagan") } else { ok("ok") }
        });
        assert!(matches!(res, RoundResult::Failed(ref m) if m.contains("Gril")), "{res:?}");
        assert_eq!(sent_of(&db, &o.id), vec![0, 0, 1, 1], "the cheese of the LAVASH is sent, the kabob's is not");
        let view = db.cafe_prep_kds(&crate::db::now_iso()).unwrap();
        assert_eq!(view.tickets.len(), 1, "what printed is on the kitchen screen");
        let names: Vec<(&str, bool)> = view.tickets[0].lines.iter().map(|l| (l.name.as_str(), l.modifier)).collect();
        assert_eq!(names, vec![("Lavash", false), ("Pishloq", true)]);
        assert!(!view.tickets[0].extra);

        // the kassa re-saves the same cart before retrying: every line keeps its own sent amount
        let same: Vec<OpenOrderLineInput> = [&kabob, &cheese, &lavash, &cheese]
            .iter()
            .map(|p| OpenOrderLineInput { product_id: p.to_string(), qty: 1, ..Default::default() })
            .collect();
        db.cafe_open_order_save_lines(&o.id, &same).unwrap();
        assert_eq!(sent_of(&db, &o.id), vec![0, 0, 1, 1]);

        // retry: only the grill prints, as a FIRST round (no "QO'SHIMCHA"), with the kabob's cheese
        let mut tickets: Vec<(String, String)> = Vec::new();
        let res2 = send_open_order_round_with(&db, &f, &o.id, "Ali", &mut |p: &str, b: &[u8]| {
            tickets.push((p.to_string(), String::from_utf8_lossy(b).to_string()));
            ok("ok")
        });
        assert_eq!(res2, RoundResult::Printed { record_err: None });
        assert_eq!(tickets.len(), 1);
        assert_eq!(tickets[0].0, "XP-Gril");
        assert!(tickets[0].1.contains("Kabob") && tickets[0].1.contains("Pishloq"), "{}", tickets[0].1);
        assert!(!tickets[0].1.contains("QO'SHIMCHA"), "the retry is not an extra round: {}", tickets[0].1);
        assert_eq!(sent_of(&db, &o.id), vec![1, 1, 1, 1]);
        let view = db.cafe_prep_kds(&crate::db::now_iso()).unwrap();
        assert_eq!(view.tickets.len(), 2);
        assert_eq!(view.tickets[1].lines[0].name, "Kabob");
        assert!(!view.tickets[1].extra);

        // a real second round (one more lavash) is an extra round for the kitchen printer
        let mut more = same.clone();
        more[2].qty = 2;
        db.cafe_open_order_save_lines(&o.id, &more).unwrap();
        let mut tickets3: Vec<(String, String)> = Vec::new();
        let res3 = send_open_order_round_with(&db, &f, &o.id, "Ali", &mut |p: &str, b: &[u8]| {
            tickets3.push((p.to_string(), String::from_utf8_lossy(b).to_string()));
            ok("ok")
        });
        assert_eq!(res3, RoundResult::Printed { record_err: None });
        assert_eq!(tickets3.len(), 1);
        assert_eq!(tickets3[0].0, "XP-Oshxona");
        assert!(tickets3[0].1.contains("QO'SHIMCHA") && !tickets3[0].1.contains("Pishloq"), "{}", tickets3[0].1);
        let view = db.cafe_prep_kds(&crate::db::now_iso()).unwrap();
        assert_eq!(view.tickets.len(), 3);
        assert!(view.tickets[2].extra);
    }

    #[test]
    fn stations_print_without_the_ordinary_kitchen_printer() {
        use crate::cafe::kitchen::{main_printer_on, printing_configured, send_open_order_round_with};
        use crate::cafe::open_orders::OpenOrderLineInput;
        let db = Database::open_in_memory().unwrap();
        let mut f = CafeFeatures::preset("cafe");
        f.kitchen_printer = false;
        f.kitchen_printer_name = String::new();
        f.kitchen_stations = true;
        f.kds = true; // the kitchen screen must not swallow station printing
        f.save(&db).unwrap();
        let kabob = menu_product(&db, "Kabob", "4780000704001", "Shashlik");
        let lavash = menu_product(&db, "Lavash", "4780000704002", "Taomlar");
        assert!(!printing_configured(&db, &f), "stations on but none configured");
        KitchenStations { stations: vec![station("Gril", "XP-Gril", &["Shashlik"])] }.save(&db).unwrap();
        assert!(printing_configured(&db, &f) && !main_printer_on(&f));

        let o = table_order(&db, &[&kabob]);
        let mut printers: Vec<String> = Vec::new();
        let res = send_open_order_round_with(&db, &f, &o.id, "Ali", &mut |p: &str, _b: &[u8]| {
            printers.push(p.to_string());
            ok("ok")
        });
        assert_eq!(res, RoundResult::Printed { record_err: None }, "printed on the station, not just put on the screen");
        assert_eq!(printers, vec!["XP-Gril"]);

        // an unmapped dish has no printer: only that share fails, nothing is sent to an empty printer name
        let both = [&kabob, &lavash].iter().map(|p| OpenOrderLineInput { product_id: p.to_string(), qty: 1, ..Default::default() }).collect::<Vec<_>>();
        db.cafe_open_order_save_lines(&o.id, &both).unwrap();
        let mut printers2: Vec<String> = Vec::new();
        let res2 = send_open_order_round_with(&db, &f, &o.id, "Ali", &mut |p: &str, _b: &[u8]| {
            printers2.push(p.to_string());
            ok("ok")
        });
        assert!(matches!(res2, RoundResult::Failed(ref m) if m.contains(DEFAULT_LABEL)), "{res2:?}");
        assert!(printers2.is_empty(), "the grill has nothing new; no job for an empty printer name");

        // paid order: the station is tried (status failed / printed), never "skipped"
        let st = KitchenStations { stations: vec![station("Gril", "XP-Gril", &["Taomlar"])] };
        st.save(&db).unwrap();
        let sold = sold_order(&db);
        let _ = crate::cafe::kitchen::print_kitchen_ticket(&db, &f, &sold, "Ali");
        assert_ne!(db.cafe_order_by_sale(&sold.sale_id).unwrap().unwrap().kitchen_status, "skipped");
    }

    #[test]
    fn validation_and_sanitizing() {
        let mut st = two_stations();
        assert!(st.validate().is_ok());
        st.stations[1].categories.push(" shashlik".into());
        assert!(st.validate().unwrap_err().contains("ikki bo'limda"));
        st.stations[1].categories.pop();
        st.stations[1].printer_name = " ".into();
        assert!(st.validate().unwrap_err().contains("printerni tanlang"));
        st.stations[1].printer_name = "XP-Bar".into();
        st.stations[1].name = "gril".into();
        assert!(st.validate().is_err(), "duplicate names");
        st.stations[1].name = "Bar".into();
        st.stations.extend((0..3).map(|i| station(&format!("B{i}"), "XP", &[])));
        assert!(st.validate().is_err(), "at most 4");

        let raw = KitchenStations {
            stations: vec![
                KitchenStation { copies: 9, printer_language: "TSPL".into(), ..station(" Gril ", " XP ", &["A", " a ", ""]) },
                station("Bar", "XP2", &["A", "B"]),
            ],
        }
        .sanitized();
        assert_eq!(raw.stations[0].name, "Gril");
        assert_eq!(raw.stations[0].copies, 3);
        assert_eq!(raw.stations[0].printer_language, "tspl");
        assert_eq!(raw.stations[0].categories, vec!["A"]);
        assert_eq!(raw.stations[1].categories, vec!["B"]);
        assert_eq!(raw.label(Some(1)), "Bar");
        assert_eq!(raw.label(None), DEFAULT_LABEL);
    }

    #[test]
    fn stations_are_stored_locally_and_never_queued_for_sync() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(KitchenStations::load(&db), KitchenStations::default());
        let before = db.fetch_pending_outbox(500).unwrap().len();
        let st = two_stations();
        st.save(&db).unwrap();
        assert_eq!(KitchenStations::load(&db), st);
        assert_eq!(db.fetch_pending_outbox(500).unwrap().len(), before, "printer names are per computer: nothing queued");
        db.set_setting(KEY_KITCHEN_STATIONS, "{broken").unwrap();
        assert_eq!(KitchenStations::load(&db), KitchenStations::default(), "a broken document never stops printing");
    }

    #[test]
    fn station_title_replaces_only_the_oshxona_line() {
        let cfg = ReceiptConfig::default();
        let o = order(vec![line("kabob", 1, 0, "")]);
        let one = kitchen::build_kitchen_ticket_escpos_extra(&o, false, "Ali", &cfg, &HashSet::new());
        let titled = String::from_utf8_lossy(&with_station_title(one.clone(), "Gril", &cfg)).to_string();
        assert!(titled.contains("GRIL\n") && !titled.contains("OSHXONA") && titled.contains("BUYURTMA #27"), "{titled}");
        assert_eq!(with_station_title(one.clone(), "  ", &cfg), one);
    }
}
