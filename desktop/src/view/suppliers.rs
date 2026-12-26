//! Extracted from main.rs (pure move, no behaviour change).
#![allow(unused_imports)]
use crate::*;

pub(crate) fn refresh_supplier_selection_and_txs(
    ui: &MainWindow,
    state: &AppState,
    suppliers: &[db::intake::Supplier],
) {
    let mut sel_id = ui.get_selected_supplier_id().to_string();
    if !sel_id.is_empty() && !suppliers.iter().any(|s| s.id == sel_id) {
        sel_id.clear();
    }
    if sel_id.is_empty() {
        if let Some(first) = suppliers.first() {
            sel_id = first.id.clone();
        }
    }

    if let Some(sup) = suppliers.iter().find(|s| s.id == sel_id) {
        let (bal_text, bal_label, bal_status) = format_supplier_balance(sup.debt_uzs);
        let (dl_text, dl_raw, dl_status) = format_supplier_deadline(&sup.deadline_at);
        ui.set_selected_supplier_id(sup.id.clone().into());
        ui.set_selected_supplier_name(sup.name.clone().into());
        ui.set_selected_supplier_phone(sup.phone.clone().into());
        ui.set_selected_supplier_balance(bal_text.into());
        ui.set_selected_supplier_debt_plain(format_uzs(sup.debt_uzs.abs()).into());
        ui.set_selected_supplier_balance_label(bal_label.into());
        ui.set_selected_supplier_balance_status(bal_status);
        ui.set_selected_supplier_deadline(dl_raw.into());
        ui.set_selected_supplier_deadline_label(dl_text.into());
        ui.set_selected_supplier_deadline_status(dl_status);
    } else {
        ui.set_selected_supplier_id("".into());
        ui.set_selected_supplier_name("".into());
        ui.set_selected_supplier_phone("".into());
        ui.set_selected_supplier_balance("0 so'm".into());
        ui.set_selected_supplier_debt_plain("0".into());
        ui.set_selected_supplier_balance_label("Hisob nol".into());
        ui.set_selected_supplier_balance_status(0);
        ui.set_selected_supplier_deadline("".into());
        ui.set_selected_supplier_deadline_label("Belgilanmagan".into());
        ui.set_selected_supplier_deadline_status(0);
    }

    let sel_name = suppliers.iter().find(|s| s.id == sel_id).map(|s| s.name.clone()).unwrap_or_default();
    let txs: Vec<SupplierTxRow> = if sel_id.is_empty() {
        Vec::new()
    } else {
        state.db.list_supplier_ledger(&sel_id, 40).unwrap_or_default().into_iter().map(|l| ledger_row(&sel_name, l)).collect()
    };
    ui.set_supplier_txs(ModelRc::new(VecModel::from(txs)));
}

/// One ledger line of the O5 board: SUMMA is the invoice total, TO'LANDI what was paid for it.
pub(crate) fn ledger_row(supplier_name: &str, l: crate::db::supplier_ledger::LedgerLine) -> SupplierTxRow {
    use crate::db::supplier_ledger::LedgerKind;
    let money = |v: Option<i64>| v.map(format_uzs).unwrap_or_else(|| "—".to_string());
    let note = l.label.trim().to_string();
    let with_note = |base: &str| if note.is_empty() { base.to_string() } else { format!("{base} · {note}") };
    let (label, kind_id, action) = match l.kind {
        LedgerKind::Delivery { products } => (
            "Kirim",
            1,
            if products == 1 && !note.is_empty() { format!("Kirim · {note}") } else { format!("Kirim · {products} tovar") },
        ),
        LedgerKind::Payment => ("To'lov", 0, with_note("To'lov")),
        LedgerKind::Debt => ("Qarz", 1, with_note("Qarz")),
        LedgerKind::Advance => ("Avans / Pul", 2, with_note("Avans / Pul")),
    };
    SupplierTxRow {
        date_text: crate::callbacks::tags::dm_time(&l.created_at, true, " · ").into(),
        action_text: action.into(),
        sum_text: money(l.sum_uzs).into(),
        paid_text: money(l.paid_uzs).into(),
        supplier_name: supplier_name.into(),
        tx_type_label: label.into(),
        tx_kind: kind_id,
        amount_text: format!("{} so'm", money(l.sum_uzs.or(l.paid_uzs))).into(),
        balance_after_text: "".into(),
        note: note.clone().into(),
        created_at: format_tashkent_time(&l.created_at, true).into(),
    }
}

/// Bar heights as a share of the tallest bar (0..=1); a day with no or negative net revenue is a flat bar.
pub(crate) fn bar_fractions(revenues: &[i64]) -> Vec<f32> {
    let max = revenues.iter().copied().max().unwrap_or(0).max(1) as f64;
    revenues.iter().map(|r| ((*r).max(0) as f64 / max) as f32).collect()
}

/// "ustama 23,7%": net profit as a share of revenue (empty when there is no revenue).
fn margin_text(revenue: i64, profit: i64) -> String {
    if revenue <= 0 {
        return String::new();
    }
    let tenths = (profit as i128 * 1000 + revenue as i128 / 2) / revenue as i128;
    format!("ustama {},{}%", tenths / 10, (tenths % 10).abs())
}

/// Under "YALPI FOYDA": the margin, or (instead of a misleading margin) how many sold lines had no purchase price.
fn margin_or_missing_cost(margin: String, zero_cost_lines: i64) -> String {
    if zero_cost_lines > 0 {
        format!("Tannarxi kiritilmagan: {zero_cost_lines} ta qator")
    } else {
        margin
    }
}

/// Caption suffix of the KPI cards: "TUSHUM (DEKABR)", "TUSHUM (BUGUN)" ...
fn period_label(mode: i32) -> String {
    use chrono::Datelike;
    match mode {
        0 => "BUGUN".to_string(),
        1 => "7 KUN".to_string(),
        2 => {
            let month = chrono::Utc::now().with_timezone(&crate::db::tashkent_offset()).month();
            crate::db::analytics::uz_month_name(month).to_uppercase()
        }
        _ => "HAMMASI".to_string(),
    }
}

pub(crate) fn refresh_analytics_and_suppliers(ui: &MainWindow, state: &AppState) {
    let period_mode = ui.get_analytics_period();
    if let Ok(rep) = state.db.get_period_analytics(period_mode) {
        ui.set_period_chart_title(rep.chart_title.into());
        ui.set_period_revenue(format_uzs(rep.revenue_uzs).into());
        ui.set_period_profit(format_uzs(rep.profit_uzs).into());
        ui.set_period_margin_text(
            margin_or_missing_cost(margin_text(rep.revenue_uzs, rep.profit_uzs), rep.zero_cost_lines).into(),
        );
        ui.set_period_label(period_label(period_mode).into());
        ui.set_period_sales_count(format!("{} chek", rep.sales_count).into());
        ui.set_period_cash_text(format_uzs(rep.cash_uzs).into());
        ui.set_period_card_text(format_uzs(rep.card_uzs).into());
        ui.set_period_debt_text(format_uzs(rep.debt_uzs).into());
        ui.set_all_time_revenue(format!("{} so'm", format_uzs(rep.all_time_revenue)).into());
        ui.set_all_time_profit(format!("{} so'm", format_uzs(rep.all_time_profit)).into());
        ui.set_all_time_sales_count(format!("{} chek", rep.all_time_sales_count).into());
        ui.set_supplier_debt(format!("{} so'm", format_uzs(rep.total_supplier_debt)).into());

        let fractions = bar_fractions(&rep.bars.iter().map(|d| d.revenue_uzs).collect::<Vec<_>>());
        let bars: Vec<DailyBarRow> = rep
            .bars
            .into_iter()
            .zip(fractions)
            .map(|(d, bar_percent)| DailyBarRow {
                day_label: d.day_label.into(),
                revenue_text: format_uzs(d.revenue_uzs).into(),
                profit_text: format_uzs(d.profit_uzs).into(),
                bar_percent,
            })
            .collect();
        ui.set_daily_bars(ModelRc::new(VecModel::from(bars)));

        let tops: Vec<TopProductRow> = rep
            .top_products
            .into_iter()
            .map(|t| TopProductRow {
                name: t.product_name.into(),
                qty_text: if t.is_weighed {
                    crate::weight::format_qty_stock(t.total_qty_dona, crate::weight::unit_of(true, &t.unit))
                } else {
                    format!("{} dona", t.total_qty_dona)
                }
                .into(),
                revenue_text: format_uzs(t.total_revenue).into(),
                profit_text: format!("{} so'm", format_uzs(t.total_profit)).into(),
            })
            .collect();
        ui.set_top_products(ModelRc::new(VecModel::from(tops)));

        let dead: Vec<DeadStockRow> = rep
            .dead_stock
            .into_iter()
            .map(|d| DeadStockRow {
                name: d.product_name.into(),
                stock_text: crate::weight::stock_label_unit(crate::weight::unit_of(d.is_weighed, &d.unit), d.stock_qty, d.pack_qty).into(),
                frozen_text: format!("{} so'm", format_uzs(d.frozen_capital_uzs)).into(),
            })
            .collect();
        ui.set_dead_stock(ModelRc::new(VecModel::from(dead)));

        let attention: Vec<AttentionRow> = state
            .db
            .get_attention_items()
            .unwrap_or_default()
            .into_iter()
            .map(|a| AttentionRow {
                kind: a.kind,
                badge: a.badge.into(),
                name: a.name.into(),
                detail: a.detail.into(),
            })
            .collect();
        ui.set_attention_items(ModelRc::new(VecModel::from(attention)));

        let months: Vec<MonthlyReportRow> = rep
            .monthly_history
            .into_iter()
            .map(|m| MonthlyReportRow {
                month_label: m.month_label.into(),
                sales_count_text: format!("{} chek", m.sales_count).into(),
                revenue_text: format!("{} so'm", format_uzs(m.revenue_uzs)).into(),
                profit_text: format!("{} so'm", format_uzs(m.profit_uzs)).into(),
                breakdown_text: format!(
                    "Naqd: {} • Karta: {} • Nasiya: {}",
                    format_compact_uzs(m.cash_uzs).replace(" so'm", ""),
                    format_compact_uzs(m.card_uzs).replace(" so'm", ""),
                    format_compact_uzs(m.debt_uzs).replace(" so'm", ""),
                )
                .into(),
            })
            .collect();
        ui.set_monthly_reports(ModelRc::new(VecModel::from(months)));
    }

    let raw_sups = state.db.list_suppliers().unwrap_or_default();
    let mut total_debt: i64 = 0;
    let mut total_advance: i64 = 0;
    let mut deadline_alerts: i64 = 0;

    let needle = ui.get_supplier_search().trim().to_lowercase();
    let sups: Vec<SupplierRow> = raw_sups
        .iter()
        .inspect(|s| {
            if s.debt_uzs > 0 {
                total_debt = total_debt.saturating_add(s.debt_uzs);
            } else if s.debt_uzs < 0 {
                total_advance = total_advance.saturating_add(-s.debt_uzs);
            }
        })
        .filter(|s| needle.is_empty() || s.name.to_lowercase().contains(&needle) || s.phone.contains(&needle))
        .map(|s| {
            let (bal_text, bal_label, bal_status) = format_supplier_balance(s.debt_uzs);
            let (dl_text, dl_raw, dl_status) = format_supplier_deadline(&s.deadline_at);
            if dl_status >= 2 {
                deadline_alerts += 1;
            }
            let last_tx_date = s
                .last_tx_date
                .as_deref()
                .map(|d| format_tashkent_time(d, true))
                .unwrap_or_else(|| "O'tkazma yo'q".to_string());
            let last_tx_amount = match (s.last_tx_type.as_deref(), s.last_tx_amount) {
                (Some(tp), Some(amt)) => {
                    let (lbl, _) = supplier_tx_type_meta(tp);
                    format!("{lbl}: {} so'm", format_uzs(amt))
                }
                _ => "-".to_string(),
            };
            let last_tx_after = s
                .last_tx_balance_after
                .map(format_balance_after_short)
                .unwrap_or_else(|| "-".to_string());

            SupplierRow {
                id: s.id.clone().into(),
                name: s.name.clone().into(),
                phone: s.phone.clone().into(),
                debt_text: bal_text.into(),
                balance_label: bal_label.into(),
                balance_status: bal_status,
                last_tx_date: last_tx_date.into(),
                last_tx_amount: last_tx_amount.into(),
                last_tx_after: last_tx_after.into(),
                deadline_text: dl_text.into(),
                deadline_raw: dl_raw.into(),
                deadline_status: dl_status,
                badge_text: match s.debt_uzs {
                    d if d > 0 => format!("Qarz {}", format_uzs(d)),
                    d if d < 0 => format!("Avans {}", format_uzs(-d)),
                    _ => "Qarz yo'q".to_string(),
                }
                .into(),
            }
        })
        .collect();

    ui.set_suppliers_header(format!("TA'MINOTCHILAR · {} · JAMI QARZ {}", raw_sups.len(), format_uzs(total_debt)).into());
    ui.set_supplier_debt(format!("{} so'm", format_uzs(total_debt)).into());
    ui.set_supplier_advance_total(format!("+{} so'm", format_uzs(total_advance)).into());
    ui.set_supplier_deadline_alert(format!("{deadline_alerts} ta").into());
    ui.set_suppliers(ModelRc::new(VecModel::from(sups)));
    refresh_supplier_selection_and_txs(ui, state, &raw_sups);
}

#[cfg(test)]
mod missing_cost_tests {
    use super::margin_or_missing_cost;

    #[test]
    fn lines_without_a_purchase_price_replace_the_margin_with_a_warning() {
        assert_eq!(margin_or_missing_cost("ustama 20,0%".into(), 0), "ustama 20,0%");
        assert_eq!(margin_or_missing_cost("ustama 20,0%".into(), 3), "Tannarxi kiritilmagan: 3 ta qator");
    }
}
