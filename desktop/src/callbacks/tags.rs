//! Ombor -> Teglar (shelf price tags), Bosh sahifa (daily journal) and Tezkor tovarlar (quick sections).
#![allow(unused_imports)]
use crate::*;
use slint::Model;

/// The one wording of the sync pill everywhere: `(state, text)` with state 0 synced, 1 waiting, 2 offline.
/// Offline is a normal state of this program, so it is amber ("Oflayn · N kutmoqda"), never "xato".
pub(crate) fn sync_pill(online: bool, pending: i32) -> (i32, String) {
    if !online {
        let text = if pending > 0 { format!("Oflayn · {pending} kutmoqda") } else { "Oflayn".to_string() };
        (2, text)
    } else if pending > 0 {
        (1, format!("{pending} kutmoqda"))
    } else {
        (0, "Sinxronlangan".to_string())
    }
}

/// Most tags printed for one product at a time.
const MAX_TAG_COPIES: i64 = 99;

/// New number of tags after a tap: a small `delta` (+1 / -1) steps; `1000 + n` (the chips x1 x6 x12 x24) sets `n`.
pub(crate) fn next_copies(current: i64, delta: i32) -> i64 {
    if delta >= 1000 {
        (i64::from(delta) - 1000).clamp(1, MAX_TAG_COPIES)
    } else {
        (current + i64::from(delta)).clamp(1, MAX_TAG_COPIES)
    }
}

/// A typed tag count ("12"): digits only, 1..=99; `None` for an empty or digit-less text.
pub(crate) fn parse_copies(text: &str) -> Option<i64> {
    let digits: String = text.chars().filter(|c| c.is_ascii_digit()).take(4).collect();
    digits.parse::<i64>().ok().map(|n| n.clamp(1, MAX_TAG_COPIES))
}

const UZ_MONTHS: [&str; 12] = ["yanvar", "fevral", "mart", "aprel", "may", "iyun", "iyul", "avgust", "sentyabr", "oktyabr", "noyabr", "dekabr"];

/// "14:40" (same day) or "19.12 14:40" / "19.12 · 14:40" in Tashkent time.
pub(crate) fn dm_time(iso: &str, with_date: bool, sep: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(iso) {
        Ok(dt) => {
            let l = dt.with_timezone(&crate::db::tashkent_offset());
            if with_date {
                format!("{}{sep}{}", l.format("%d.%m"), l.format("%H:%M"))
            } else {
                l.format("%H:%M").to_string()
            }
        }
        Err(_) => iso.chars().take(16).collect(),
    }
}

/// UTC bounds `[since, until)` of `span_days` Tashkent days starting `days_ago` days back, and the first day.
pub(crate) fn day_bounds_utc(days_ago: i64, span_days: i64) -> (String, String, chrono::NaiveDate) {
    use chrono::{Duration, TimeZone, Utc};
    let tz = crate::db::tashkent_offset();
    let today = Utc::now().with_timezone(&tz).date_naive();
    let from_day = today - Duration::days(days_ago);
    let to_day = from_day + Duration::days(span_days);
    let utc = |d: chrono::NaiveDate| -> String {
        tz.from_local_datetime(&d.and_hms_opt(0, 0, 0).unwrap_or_default())
            .single()
            .map(|t| t.with_timezone(&Utc).to_rfc3339())
            .unwrap_or_default()
    };
    (utc(from_day), utc(to_day), from_day)
}

fn price_label(p: &crate::db::products::Product) -> String {
    format!("{}{}", format_uzs(p.sale_price), crate::weight::price_suffix(p.unit_code()))
}

/// `(pieces per block, price of one block)` when the product is sold in blocks.
pub(crate) fn block_price(p: &crate::db::products::Product) -> Option<(i64, i64)> {
    (p.pack_qty > 1).then(|| (p.pack_qty, p.pack_sale_price.unwrap_or_else(|| p.sale_price.saturating_mul(p.pack_qty))))
}

/// Price of one block as printed on a tag (0 when the product has no block line).
pub(crate) fn pack_price_of(p: &crate::db::products::Product) -> i64 {
    block_price(p).map(|(_, price)| price).unwrap_or(0)
}

/// Does the shelf tag need reprinting? `printed` is `(piece price, block price)` of the last printed tag
/// (block price -1 = unknown, then only the piece price is compared); `None` = never printed.
pub(crate) fn tag_is_stale(printed: Option<(i64, i64)>, sale_price: i64, pack_price: i64) -> bool {
    match printed {
        None => true,
        Some((old_sale, old_pack)) => old_sale != sale_price || (old_pack >= 0 && old_pack != pack_price),
    }
}

/// Printer for shelf tags: the optional `label_printer_name` setting, else the receipt printer, else the default.
pub(crate) fn pick_label_printer(label: Option<String>, receipt: Option<String>) -> String {
    [label, receipt]
        .into_iter()
        .flatten()
        .map(|s| s.trim().to_string())
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| "XP-80C".to_string())
}

/// `(printer name, true when it is a separate label printer)`. A separate one is written through its own Windows
/// queue only, never through the USB-direct path that belongs to the receipt printer.
pub(crate) fn label_printer(db: &Database) -> (String, bool) {
    let clean = |v: Option<String>| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let label = clean(db.get_setting("label_printer_name").ok().flatten());
    let receipt = clean(db.get_setting("printer_name").ok().flatten());
    let separate = label.as_ref().is_some_and(|l| receipt.as_ref() != Some(l));
    (pick_label_printer(label, receipt), separate)
}

/// Sends labels to the right transport (see [`label_printer`]).
pub(crate) fn send_label_bytes(printer: &str, data: &[u8], separate: bool) -> crate::hardware::printer::PrintOutcome {
    if separate {
        crate::hardware::printer::send_raw_to_queue_only(printer, data)
    } else {
        send_raw_to_printer(printer, data)
    }
}

/// Shows the result of a label job from a worker thread as a toast (an error toast unless it really printed).
fn toast_from_thread(ui_weak: slint::Weak<MainWindow>, ok: bool, msg: String) {
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_toast_is_error(!ok);
            ui.set_toast_message(msg.into());
        }
    });
}

fn tag_options(ui: &MainWindow) -> crate::hardware::printer::TagOptions {
    crate::hardware::printer::TagOptions::from_index(ui.get_tags_size(), ui.get_tags_show_barcode(), ui.get_tags_show_block())
}

pub(crate) fn refresh_tags_ui(ui: &MainWindow, st: &AppState) {
    let query = ui.get_tags_search().to_string();
    let filter = ui.get_tags_filter();
    let printed = st.db.tag_print_prices().unwrap_or_default();
    let all = st.db.search_products(&query, crate::db::products::ProductFilter::All, None, 400).unwrap_or_default();
    let changed = |p: &crate::db::products::Product| tag_is_stale(printed.get(&p.id).copied(), p.sale_price, pack_price_of(p));
    let counts = vec![
        all.len() as i32,
        all.iter().filter(|p| changed(p)).count() as i32,
        all.iter().filter(|p| st.tag_selection.contains_key(&p.id)).count() as i32,
    ];
    let shown: Vec<&crate::db::products::Product> = all
        .iter()
        .filter(|p| match filter {
            1 => changed(p),
            2 => st.tag_selection.contains_key(&p.id),
            _ => true,
        })
        .collect();
    let rows: Vec<TagRow> = shown
        .iter()
        .map(|p| TagRow {
            id: p.id.clone().into(),
            name: p.name.clone().into(),
            price_text: price_label(p).into(),
            note: match printed.get(&p.id) {
                Some((old, _)) if *old != p.sale_price => format!("Narxi o'zgargan · {} → {}", format_uzs(*old), format_uzs(p.sale_price)),
                Some(_) if changed(p) => "Blok narxi o'zgargan".to_string(),
                None => "Teg hali chop etilmagan".to_string(),
                _ => String::new(),
            }
            .into(),
            copies: st.tag_selection.get(&p.id).copied().unwrap_or(1) as i32,
            selected: st.tag_selection.contains_key(&p.id),
        })
        .collect();
    let preview = shown.iter().find(|p| st.tag_selection.contains_key(&p.id)).or_else(|| shown.first());
    ui.set_tags_pv_name(preview.map(|p| p.name.clone()).unwrap_or_default().into());
    ui.set_tags_pv_price(preview.map(|p| price_label(p)).unwrap_or_default().into());
    ui.set_tags_pv_block(
        preview
            .and_then(|p| block_price(p))
            .map(|(q, price)| format!("Blok ({q} dona): {} so'm", format_uzs(price)))
            .unwrap_or_default()
            .into(),
    );
    ui.set_tags_pv_barcode(preview.map(|p| p.barcode.clone()).unwrap_or_default().into());
    let printer = label_printer(&st.db).0;
    ui.set_tags_printer_text(format!("Teg printeri: {printer}").into());
    ui.set_tags_counts(slint::ModelRc::new(slint::VecModel::from(counts)));
    ui.set_tag_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
    ui.set_tags_selected_count(st.tag_selection.len() as i32);
    ui.set_tags_total_copies(st.tag_selection.values().sum::<i64>() as i32);
}

/// Prints the selected tags on a worker thread and remembers the printed prices after a successful send.
fn print_selected(ui: &MainWindow, st: &mut AppState) {
    if st.tag_selection.is_empty() {
        return;
    }
    let (printer, separate) = label_printer(&st.db);
    let opts = tag_options(ui);
    let mut picked: Vec<(crate::db::products::Product, i64)> = st
        .tag_selection
        .iter()
        .filter_map(|(id, copies)| st.db.get_product_by_id(id).ok().map(|p| (p, *copies)))
        .collect();
    // tags come out in the order of the list on screen (by name), not in hash order
    picked.sort_by(|a, b| a.0.name.to_lowercase().cmp(&b.0.name.to_lowercase()));
    let mut bytes: Vec<u8> = Vec::new();
    let mut done: Vec<(String, i64, i64)> = Vec::new();
    for (p, copies) in &picked {
        {
            bytes.extend(crate::hardware::printer::build_price_tag_tspl_sized(&p.name, &p.barcode, p.sale_price, p.unit_code(), block_price(&p), *copies as u32, opts));
            done.push((p.id.clone(), p.sale_price, pack_price_of(p)));
        }
    }
    // The label printer can be slow or jammed: print on a worker thread, never on the UI thread.
    let db = st.db.clone();
    let printed_flag = Arc::clone(&st.tags_printed);
    let ui_bg = ui.as_weak();
    set_toast(ui, st, "Teglar chop etilmoqda...", false);
    std::thread::spawn(move || {
        let res = send_label_bytes(&printer, &bytes, separate);
        let ok = res.sent_to_hardware && !res.fallback_used;
        if res.sent_to_hardware {
            for (id, price, pack) in done {
                let _ = db.record_tag_print(&id, price, pack);
            }
            // the timer clears the selection on the UI thread
            printed_flag.store(true, Ordering::Relaxed);
        }
        toast_from_thread(ui_bg, ok, format!("Teglar: {}", res.message));
    });
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    macro_rules! on {
        ($setter:ident, |$ui:ident, $st:ident $(, $arg:ident)*| $body:block) => {{
            let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
            ui.$setter(move |$($arg),*| {
                let Some($ui) = ui_weak.upgrade() else { return };
                let mut $st = st_rc.borrow_mut();
                $st.touch_activity();
                $body
            });
        }};
    }
    {
        // the owner's last tag settings
        let st = state.borrow();
        if let Ok(Some(v)) = st.db.get_setting("tag_size") {
            ui.set_tags_size(v.parse().unwrap_or(1));
        }
        if let Ok(Some(v)) = st.db.get_setting("tag_barcode") {
            ui.set_tags_show_barcode(v != "0");
        }
        if let Ok(Some(v)) = st.db.get_setting("tag_block") {
            ui.set_tags_show_block(v != "0");
        }
    }
    on!(on_tags_toggle, |ui, st, id| {
        let id = id.to_string();
        if st.tag_selection.remove(&id).is_none() {
            st.tag_selection.insert(id, 1);
        }
        refresh_tags_ui(&ui, &st);
    });
    on!(on_tags_copies, |ui, st, id, delta| {
        let c = st.tag_selection.entry(id.to_string()).or_insert(1);
        *c = next_copies(*c, delta);
        refresh_tags_ui(&ui, &st);
    });
    on!(on_tags_copies_text, |ui, st, id, text| {
        // a typed count: digits only; an empty box leaves the number as it is until something is typed
        if let Some(n) = parse_copies(text.as_str()) {
            st.tag_selection.insert(id.to_string(), n);
            refresh_tags_ui(&ui, &st);
        }
    });
    on!(on_tags_set_filter, |ui, st, f| {
        ui.set_tags_filter(f);
        refresh_tags_ui(&ui, &st);
    });
    on!(on_tags_search_edited, |ui, st| {
        refresh_tags_ui(&ui, &st);
    });
    on!(on_tags_clear, |ui, st| {
        st.tag_selection.clear();
        refresh_tags_ui(&ui, &st);
    });
    on!(on_tags_select_changed, |ui, st| {
        let printed = st.db.tag_print_prices().unwrap_or_default();
        let all = st.db.search_products("", crate::db::products::ProductFilter::All, None, 400).unwrap_or_default();
        for p in all {
            if tag_is_stale(printed.get(&p.id).copied(), p.sale_price, pack_price_of(&p)) {
                st.tag_selection.entry(p.id).or_insert(1);
            }
        }
        refresh_tags_ui(&ui, &st);
    });
    on!(on_tags_select_all, |ui, st| {
        let query = ui.get_tags_search().to_string();
        let all = st.db.search_products(&query, crate::db::products::ProductFilter::All, None, 400).unwrap_or_default();
        for p in all {
            st.tag_selection.entry(p.id).or_insert(1);
        }
        refresh_tags_ui(&ui, &st);
    });
    on!(on_tags_options_changed, |ui, st| {
        let _ = st.db.set_setting("tag_size", &ui.get_tags_size().to_string());
        let _ = st.db.set_setting("tag_barcode", if ui.get_tags_show_barcode() { "1" } else { "0" });
        let _ = st.db.set_setting("tag_block", if ui.get_tags_show_block() { "1" } else { "0" });
        refresh_tags_ui(&ui, &st);
    });
    on!(on_tags_print, |ui, st| {
        print_selected(&ui, &mut st);
    });
    // "Hammasini chop etish" on the changed-price list: pick every stale tag (1 copy each), then print.
    on!(on_tags_print_changed, |ui, st| {
        let printed = st.db.tag_print_prices().unwrap_or_default();
        let all = st.db.search_products("", crate::db::products::ProductFilter::All, None, 400).unwrap_or_default();
        st.tag_selection.clear();
        for p in all {
            if tag_is_stale(printed.get(&p.id).copied(), p.sale_price, pack_price_of(&p)) {
                st.tag_selection.insert(p.id, 1);
            }
        }
        if st.tag_selection.is_empty() {
            set_toast(&ui, &mut st, "Yangilanishi kerak bo'lgan teg yo'q", false);
        } else {
            print_selected(&ui, &mut st);
        }
        refresh_tags_ui(&ui, &st);
    });
    on!(on_tags_print_test, |ui, st| {
        // one tag of the product shown in the preview; it is not remembered as "printed"
        let name = ui.get_tags_pv_name().to_string();
        let rows = ui.get_tag_rows();
        let id = (0..rows.row_count()).filter_map(|i| rows.row_data(i)).find(|r| r.name == name.as_str()).map(|r| r.id.to_string());
        let Some(p) = id.and_then(|id| st.db.get_product_by_id(&id).ok()) else {
            set_toast(&ui, &mut st, "Test uchun tovar topilmadi", true);
            return;
        };
        let (printer, separate) = label_printer(&st.db);
        let bytes = crate::hardware::printer::build_price_tag_tspl_sized(&p.name, &p.barcode, p.sale_price, p.unit_code(), block_price(&p), 1, tag_options(&ui));
        let ui_bg = ui.as_weak();
        std::thread::spawn(move || {
            let res = send_label_bytes(&printer, &bytes, separate);
            toast_from_thread(ui_bg, res.sent_to_hardware && !res.fallback_used, format!("Test teg: {}", res.message));
        });
    });
}

// ------------------------------------------------------------------ Ombor -> Bosh sahifa (journal)

pub(crate) fn refresh_journal_ui(ui: &MainWindow, st: &AppState) {
    use chrono::Datelike;
    let period = ui.get_journal_period();
    let (days_ago, span, label_prefix) = match period {
        1 => (1, 1, "Kecha"),
        2 => (6, 7, "So'nggi 7 kun"),
        _ => (0, 1, "Bugun"),
    };
    let (since, until, first_day) = day_bounds_utc(days_ago, span);
    let label = if period == 2 {
        label_prefix.to_string()
    } else {
        format!("{label_prefix} · {} {}", first_day.day(), UZ_MONTHS[(first_day.month0() as usize).min(11)])
    };
    let entries = st.db.list_journal(&since, &until, 300).unwrap_or_default();
    let money = |v: i64| format!("{} so'm", format_uzs(v.abs()));
    let (mut kirim, mut chiqim) = (0i64, 0i64);
    let mut counts = vec![entries.len() as i32, 0, 0, 0];
    for e in &entries {
        counts[(e.kind.clamp(0, 2) + 1) as usize] += 1;
        match e.kind {
            0 => kirim += e.amount_uzs,
            1 => chiqim += e.amount_uzs.abs(),
            _ => {}
        }
    }
    let (sales, sale_count, profit): (i64, i64, i64) = st
        .db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT COALESCE(SUM(total_uzs), 0), COALESCE(SUM(CASE WHEN is_refund = 0 THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(net_profit_uzs), 0)
                   FROM sales WHERE created_at >= ?1 AND created_at < ?2",
                rusqlite::params![since, until],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .unwrap_or((0, 0, 0));
    let roles: std::collections::HashMap<String, &'static str> = st
        .db
        .list_staff(true)
        .unwrap_or_default()
        .into_iter()
        .map(|s| {
            let role = match s.role.as_str() {
                crate::db::staff::ROLE_OWNER => "Egasi",
                crate::db::staff::ROLE_CASHIER => "Kassir",
                _ => "Omborchi",
            };
            (s.full_name.to_lowercase(), role)
        })
        .collect();
    let filter = ui.get_journal_filter();
    let rows: Vec<JournalRow> = entries
        .into_iter()
        .filter(|e| filter == 0 || e.kind == filter - 1)
        .map(|e| JournalRow {
            time: dm_time(&e.at, period != 0, " ").into(),
            kind: e.kind,
            detail: e.detail.into(),
            who_role: roles
                .get(&e.who.to_lowercase())
                .copied()
                .unwrap_or(if e.kind == 2 { "Kassir" } else { "Omborchi" })
                .into(),
            who: e.who.into(),
            amount_text: match e.kind {
                1 => format!("\u{2212}{}", money(e.amount_uzs)),
                _ => format!("+ {}", money(e.amount_uzs)),
            }
            .into(),
        })
        .collect();
    ui.set_journal_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
    ui.set_journal_card_subs(slint::ModelRc::new(slint::VecModel::from(vec![
        slint::SharedString::from(format!("{} ta amal", counts[1])),
        slint::SharedString::from(format!("{} ta amal", counts[2])),
        slint::SharedString::from(format!("{sale_count} chek")),
    ])));
    ui.set_journal_counts(slint::ModelRc::new(slint::VecModel::from(counts)));
    ui.set_journal_in_total(money(kirim).into());
    ui.set_journal_out_total(money(chiqim).into());
    ui.set_journal_sales_total(money(sales).into());
    // the owner's number: what the sales of the period earned (kept off the screen for the warehouse clerk)
    ui.set_journal_profit_total(
        if ui.get_is_owner_session() {
            format!("{}{}", if profit < 0 { "\u{2212}" } else { "" }, money(profit))
        } else {
            String::new()
        }
        .into(),
    );
    ui.set_journal_day_label(label.into());
    let (sync_state, sync_text) = sync_pill(ui.get_is_online(), ui.get_pending_sync());
    ui.set_journal_sync_state(sync_state);
    ui.set_journal_sync_text(sync_text.into());
}

pub(crate) fn register_journal(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
    ui.on_journal_set_period(move |p| {
        let Some(ui) = ui_weak.upgrade() else { return };
        let st = st_rc.borrow();
        ui.set_journal_period(p);
        refresh_journal_ui(&ui, &st);
    });
    let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
    ui.on_journal_set_filter(move |f| {
        let Some(ui) = ui_weak.upgrade() else { return };
        let st = st_rc.borrow();
        ui.set_journal_filter(f);
        refresh_journal_ui(&ui, &st);
    });
}

// ------------------------------------------------------------- quick products (sections)

pub(crate) fn refresh_quick_ui(ui: &MainWindow, st: &mut AppState) {
    let groups = st.db.list_quick_groups().unwrap_or_default();
    if !groups.iter().any(|g| g.id == st.quick_selected) {
        st.quick_selected = groups.first().map(|g| g.id.clone()).unwrap_or_default();
    }
    let selected = st.quick_selected.clone();
    let rows: Vec<QuickGroupRow> = groups
        .iter()
        .map(|g| QuickGroupRow {
            id: g.id.clone().into(),
            name: g.name.clone().into(),
            count_text: format!("{} tovar", g.count).into(),
            active: g.id == selected,
        })
        .collect();
    ui.set_quick_active_name(groups.iter().find(|g| g.id == selected).map(|g| g.name.clone()).unwrap_or_default().into());
    ui.set_quick_summary(
        format!(
            "{}{}",
            groups.iter().take(4).map(|g| g.name.split(' ').next().unwrap_or("").to_string()).collect::<Vec<_>>().join(" · "),
            if groups.len() > 4 { "…" } else { "" }
        )
        .into(),
    );
    ui.set_quick_selected_name(groups.iter().find(|g| g.id == selected).map(|g| g.name.clone()).unwrap_or_default().into());
    ui.set_quick_groups(slint::ModelRc::new(slint::VecModel::from(rows)));
    ui.set_quick_selected_count_text(
        groups.iter().find(|g| g.id == selected).map(|g| format!("{} tovar · tugmalar kassirda shu tartibda chiqadi", g.count)).unwrap_or_default().into(),
    );
    let item_row = |i: crate::db::quick::QuickItem| {
        let price_text = format!("{} so'm{}", format_uzs(i.sale_price), crate::weight::price_suffix(i.unit_code()));
        QuickItemRow { id: i.product_id.into(), barcode: i.barcode.into(), name: i.name.into(), price_text: price_text.into() }
    };
    let items: Vec<QuickItemRow> = st.db.list_quick_items(&selected).unwrap_or_default().into_iter().map(item_row).collect();
    ui.set_quick_items(slint::ModelRc::new(slint::VecModel::from(items)));
    let query = ui.get_quick_search().to_string();
    let results: Vec<QuickItemRow> = if query.trim().is_empty() || selected.is_empty() {
        Vec::new()
    } else {
        st.db
            .search_products(&query, crate::db::products::ProductFilter::All, None, 5)
            .unwrap_or_default()
            .into_iter()
            .map(|p| {
                let price_text = format!("{} so'm{}", format_uzs(p.sale_price), crate::weight::price_suffix(p.unit_code()));
                QuickItemRow { id: p.id.into(), barcode: p.barcode.into(), name: p.name.into(), price_text: price_text.into() }
            })
            .collect()
    };
    ui.set_quick_results(slint::ModelRc::new(slint::VecModel::from(results)));
}

pub(crate) fn register_quick(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    macro_rules! on {
        ($setter:ident, |$ui:ident, $st:ident $(, $arg:ident)*| $body:block) => {{
            let (ui_weak, st_rc) = (ui.as_weak(), Rc::clone(state));
            ui.$setter(move |$($arg),*| {
                let Some($ui) = ui_weak.upgrade() else { return };
                let mut $st = st_rc.borrow_mut();
                $st.touch_activity();
                $body
            });
        }};
    }
    on!(on_quick_select_group, |ui, st, id| {
        st.quick_selected = id.to_string();
        ui.set_quick_error("".into());
        refresh_quick_ui(&ui, &mut st);
    });
    on!(on_quick_new_group_clicked, |ui, st| {
        match st.db.create_quick_group(&ui.get_quick_new_group()) {
            Ok(id) => {
                st.quick_selected = id;
                ui.set_quick_new_group("".into());
                ui.set_quick_error("".into());
            }
            Err(e) => ui.set_quick_error(e.to_string().into()),
        }
        refresh_quick_ui(&ui, &mut st);
    });
    on!(on_quick_delete_group, |ui, st| {
        let id = st.quick_selected.clone();
        let _ = st.db.delete_quick_group(&id);
        st.quick_selected.clear();
        refresh_quick_ui(&ui, &mut st);
    });
    on!(on_quick_move_group, |ui, st, delta| {
        let id = st.quick_selected.clone();
        let _ = st.db.move_quick_group(&id, delta);
        refresh_quick_ui(&ui, &mut st);
    });
    on!(on_quick_rename_group, |ui, st, name| {
        let id = st.quick_selected.clone();
        match st.db.rename_quick_group(&id, &name) {
            Ok(()) => ui.set_quick_error("".into()),
            Err(e) => ui.set_quick_error(e.to_string().into()),
        }
        refresh_quick_ui(&ui, &mut st);
    });
    on!(on_quick_save, |ui, st| {
        // every change is stored the moment it is made; this only confirms it to the owner
        set_toast(&ui, &mut st, "Bo'limlar saqlandi", false);
    });
    on!(on_quick_search_edited, |ui, st| {
        refresh_quick_ui(&ui, &mut st);
    });
    on!(on_quick_add_product, |ui, st, pid| {
        let gid = st.quick_selected.clone();
        match st.db.add_quick_item(&gid, &pid) {
            Ok(()) => {
                ui.set_quick_search("".into());
                ui.set_quick_error("".into());
            }
            Err(e) => ui.set_quick_error(e.to_string().into()),
        }
        refresh_quick_ui(&ui, &mut st);
    });
    on!(on_quick_move_item, |ui, st, pid, to| {
        let gid = st.quick_selected.clone();
        if let Err(e) = st.db.move_quick_item_to(&gid, &pid, to.max(0) as usize) {
            ui.set_quick_error(e.to_string().into());
        }
        refresh_quick_ui(&ui, &mut st);
    });
    on!(on_quick_remove_item, |ui, st, pid| {
        let gid = st.quick_selected.clone();
        let _ = st.db.remove_quick_item(&gid, &pid);
        refresh_quick_ui(&ui, &mut st);
    });
}
