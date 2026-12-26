use crate::db::{tashkent_day_utc_bounds, tashkent_offset, Database, DbResult};
use chrono::{Datelike, Duration, NaiveDate, TimeZone, Utc};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WarehouseKpis {
    pub total_products: i64,
    pub total_cost_value: i64,
    pub total_sale_value: i64,
    pub projected_profit: i64,
    pub low_stock_count: i64,
    pub out_of_stock_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyRevenuePoint {
    pub day_label: String,
    pub revenue_uzs: i64,
    pub profit_uzs: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopProductStat {
    pub product_name: String,
    /// Base units sold: dona, or GRAMS when `is_weighed`.
    pub total_qty_dona: i64,
    pub total_revenue: i64,
    pub total_profit: i64,
    #[serde(default)]
    pub is_weighed: bool,
    /// `dona`, `kg`, `litr` or `metr` (empty in old payloads).
    #[serde(default)]
    pub unit: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeadStockItem {
    pub product_name: String,
    pub stock_qty: i64,
    pub pack_qty: i64,
    pub frozen_capital_uzs: i64,
    #[serde(default)]
    pub is_weighed: bool,
    /// `dona`, `kg`, `litr` or `metr` (empty in old payloads).
    #[serde(default)]
    pub unit: String,
    /// When it last sold (refunds ignored); `None` = never sold.
    #[serde(default)]
    pub last_sold_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonthlyStat {
    pub year: i32,
    pub month: u32,
    pub month_label: String,
    pub sales_count: i64,
    pub revenue_uzs: i64,
    pub profit_uzs: i64,
    pub cash_uzs: i64,
    pub card_uzs: i64,
    pub debt_uzs: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeriodAnalyticsReport {
    /// Sold lines in the period whose purchase price (`unit_cost`) was 0 (profit is overstated for them).
    #[serde(default)]
    pub zero_cost_lines: i64,
    /// 0 = Bugun, 1 = Haftalik (7 kun), 2 = Oylik (Joriy oy), 3 = Barchasi (Shu paytgacha)
    pub period_mode: i32,
    pub chart_title: String,
    pub revenue_uzs: i64,
    pub profit_uzs: i64,
    pub sales_count: i64,
    pub cash_uzs: i64,
    pub card_uzs: i64,
    pub debt_uzs: i64,
    pub all_time_revenue: i64,
    pub all_time_profit: i64,
    pub all_time_sales_count: i64,
    pub total_supplier_debt: i64,
    pub bars: Vec<DailyRevenuePoint>,
    pub top_products: Vec<TopProductStat>,
    pub dead_stock: Vec<DeadStockItem>,
    pub monthly_history: Vec<MonthlyStat>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyticsSummary {
    pub today_revenue: i64,
    pub today_profit: i64,
    pub today_sales_count: i64,
    pub week_revenue: i64,
    pub week_profit: i64,
    pub total_supplier_debt: i64,
    pub daily_series: Vec<DailyRevenuePoint>,
    pub top_products: Vec<TopProductStat>,
    pub dead_stock: Vec<DeadStockItem>,
}

pub fn uz_month_name(month: u32) -> &'static str {
    match month {
        1 => "Yanvar",
        2 => "Fevral",
        3 => "Mart",
        4 => "Aprel",
        5 => "May",
        6 => "Iyun",
        7 => "Iyul",
        8 => "Avgust",
        9 => "Sentabr",
        10 => "Oktabr",
        11 => "Noyabr",
        12 => "Dekabr",
        _ => "Oy",
    }
}

pub fn uz_month_short(month: u32) -> &'static str {
    match month {
        1 => "Yan",
        2 => "Fev",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Iyn",
        7 => "Iyl",
        8 => "Avg",
        9 => "Sen",
        10 => "Okt",
        11 => "Noy",
        12 => "Dek",
        _ => "Oy",
    }
}

fn tashkent_date_to_utc_iso(d: NaiveDate) -> String {
    let tz = tashkent_offset();
    d.and_hms_opt(0, 0, 0)
        .and_then(|naive| tz.from_local_datetime(&naive).single())
        .map(|dt| dt.with_timezone(&Utc).to_rfc3339())
        .unwrap_or_else(|| Utc::now().to_rfc3339())
}

fn first_day_of_month(year: i32, month: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, 1).unwrap_or(NaiveDate::MIN)
}

fn next_month_first_day(year: i32, month: u32) -> NaiveDate {
    if month >= 12 {
        first_day_of_month(year + 1, 1)
    } else {
        first_day_of_month(year, month + 1)
    }
}

impl Database {
    pub fn get_warehouse_kpis(&self) -> DbResult<WarehouseKpis> {
        self.with_conn(|conn| {
            let (total_products, total_cost_value, total_sale_value, low_stock_count, out_of_stock_count): (
                i64,
                i64,
                i64,
                i64,
                i64,
            ) = conn.query_row(
                "SELECT
                    COUNT(*),
                    COALESCE(SUM(CASE WHEN is_weighed = 1 THEN (MAX(0, stock_qty) * cost_price + 500) / 1000
                                      ELSE MAX(0, stock_qty) * cost_price END), 0),
                    COALESCE(SUM(CASE WHEN is_weighed = 1 THEN (MAX(0, stock_qty) * sale_price + 500) / 1000
                                      ELSE MAX(0, stock_qty) * sale_price END), 0),
                    COALESCE(SUM(CASE WHEN track_stock = 1 AND stock_qty > 0 AND stock_qty <= min_stock_qty THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN track_stock = 1 AND stock_qty <= 0 THEN 1 ELSE 0 END), 0)
                 FROM products WHERE is_active = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?;

            Ok(WarehouseKpis {
                total_products,
                total_cost_value,
                total_sale_value,
                projected_profit: total_sale_value - total_cost_value,
                low_stock_count,
                out_of_stock_count,
            })
        })
    }

    pub fn get_analytics_summary(&self) -> DbResult<AnalyticsSummary> {
        let (today_start, today_end, _) = tashkent_day_utc_bounds(0);
        let (week_start, _, _) = tashkent_day_utc_bounds(6);
        let (month_start, _, _) = tashkent_day_utc_bounds(30);

        self.with_conn(|conn| {
            let (today_revenue, today_profit, today_sales_count): (i64, i64, i64) = conn.query_row(
                "SELECT COALESCE(SUM(total_uzs), 0), COALESCE(SUM(net_profit_uzs), 0),
                        COALESCE(SUM(CASE WHEN is_refund = 0 THEN 1 ELSE 0 END), 0)
                 FROM sales WHERE created_at >= ?1 AND created_at < ?2",
                params![today_start, today_end],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;

            let (week_revenue, week_profit): (i64, i64) = conn.query_row(
                "SELECT COALESCE(SUM(total_uzs), 0), COALESCE(SUM(net_profit_uzs), 0)
                 FROM sales WHERE created_at >= ?1",
                params![week_start],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;

            let total_supplier_debt: i64 = conn.query_row(
                "SELECT COALESCE(SUM(CASE WHEN debt_uzs > 0 THEN debt_uzs ELSE 0 END), 0) FROM suppliers",
                [],
                |r| r.get(0),
            )?;

            let mut daily_series = Vec::with_capacity(7);
            for offset in (0..7).rev() {
                let (day_start, day_end, label) = tashkent_day_utc_bounds(offset);
                let (rev, prof): (i64, i64) = conn.query_row(
                    "SELECT COALESCE(SUM(total_uzs), 0), COALESCE(SUM(net_profit_uzs), 0)
                     FROM sales WHERE created_at >= ?1 AND created_at < ?2",
                    params![day_start, day_end],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                daily_series.push(DailyRevenuePoint {
                    day_label: label,
                    revenue_uzs: rev,
                    profit_uzs: prof,
                });
            }

            let top_products = Self::query_top_products(conn, Some(&month_start))?;
            let dead_stock = Self::query_dead_stock(conn, &month_start)?;

            Ok(AnalyticsSummary {
                today_revenue,
                today_profit,
                today_sales_count,
                week_revenue,
                week_profit,
                total_supplier_debt,
                daily_series,
                top_products,
                dead_stock,
            })
        })
    }

    /// 100% Offline SQLite period analytics:
    /// - `0` = Bugun (today)
    /// - `1` = Haftalik (last 7 days)
    /// - `2` = Oylik (current Tashkent calendar month + weekly bar breakdown)
    /// - `3` = Barchasi / Shu paytgacha (all-time totals + last 6 months chart + full monthly archive)
    pub fn get_period_analytics(&self, period_mode: i32) -> DbResult<PeriodAnalyticsReport> {
        let tz = tashkent_offset();
        let today_local = Utc::now().with_timezone(&tz).date_naive();
        let (today_start, today_end, _) = tashkent_day_utc_bounds(0);
        let (week_start, _, _) = tashkent_day_utc_bounds(6);
        let month_first = first_day_of_month(today_local.year(), today_local.month());
        let month_next = next_month_first_day(today_local.year(), today_local.month());
        let cur_month_start = tashkent_date_to_utc_iso(month_first);
        let cur_month_end = tashkent_date_to_utc_iso(month_next);
        let (dead_stock_cutoff, _, _) = tashkent_day_utc_bounds(30);

        self.with_conn(|conn| {
            // 1. All-time totals from local SQLite (always 100% offline!)
            let (all_time_revenue, all_time_profit, all_time_sales_count): (i64, i64, i64) =
                conn.query_row(
                    "SELECT COALESCE(SUM(total_uzs), 0),
                            COALESCE(SUM(net_profit_uzs), 0),
                            COALESCE(SUM(CASE WHEN is_refund = 0 THEN 1 ELSE 0 END), 0)
                     FROM sales",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?;

            let total_supplier_debt: i64 = conn.query_row(
                "SELECT COALESCE(SUM(CASE WHEN debt_uzs > 0 THEN debt_uzs ELSE 0 END), 0) FROM suppliers",
                [],
                |r| r.get(0),
            )?;

            // 2. Period totals & payment breakdown (Naqd / Karta / Nasiya)
            let (revenue_uzs, profit_uzs, sales_count, cash_uzs, card_uzs, debt_uzs) = match period_mode {
                0 => Self::query_range_totals(conn, Some(&today_start), Some(&today_end))?,
                1 => Self::query_range_totals(conn, Some(&week_start), None)?,
                2 => Self::query_range_totals(conn, Some(&cur_month_start), Some(&cur_month_end))?,
                _ => Self::query_range_totals(conn, None, None)?,
            };

            // 3. Full offline month-by-month archive across ALL sales in SQLite (Tashkent timezone)
            let monthly_history = Self::query_monthly_history(conn)?;

            // 4. Period-specific bar chart
            let (chart_title, bars) = match period_mode {
                0 | 1 => {
                    let mut series = Vec::with_capacity(7);
                    for offset in (0..7).rev() {
                        let (ds, de, label) = tashkent_day_utc_bounds(offset);
                        let (rev, prof): (i64, i64) = conn.query_row(
                            "SELECT COALESCE(SUM(total_uzs), 0), COALESCE(SUM(net_profit_uzs), 0)
                             FROM sales WHERE created_at >= ?1 AND created_at < ?2",
                            params![ds, de],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )?;
                        series.push(DailyRevenuePoint {
                            day_label: label,
                            revenue_uzs: rev,
                            profit_uzs: prof,
                        });
                    }
                    let title = if period_mode == 0 {
                        format!(
                            "Bugun ({:02}.{:02}.{}) — oxirgi 7 kun bilan solishtirish",
                            today_local.day(),
                            today_local.month(),
                            today_local.year()
                        )
                    } else {
                        "Oxirgi 7 kunlik savdo dinamikasi (Haftalik)".to_string()
                    };
                    (title, series)
                }
                2 => {
                    // Weekly breakdown inside the current calendar month (1-7, 8-14, 15-21, 22-31)
                    let mut series = Vec::with_capacity(4);
                    let ranges = [
                        (0i64, 7i64, "1-hafta"),
                        (7, 14, "2-hafta"),
                        (14, 21, "3-hafta"),
                        (21, 32, "4-hafta"),
                    ];
                    for (start_off, end_off, lbl) in ranges {
                        let d_start = month_first + Duration::days(start_off);
                        let d_end = (month_first + Duration::days(end_off)).min(month_next);
                        let s_iso = tashkent_date_to_utc_iso(d_start);
                        let e_iso = tashkent_date_to_utc_iso(d_end);
                        let (rev, prof): (i64, i64) = conn.query_row(
                            "SELECT COALESCE(SUM(total_uzs), 0), COALESCE(SUM(net_profit_uzs), 0)
                             FROM sales WHERE created_at >= ?1 AND created_at < ?2",
                            params![s_iso, e_iso],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )?;
                        series.push(DailyRevenuePoint {
                            day_label: lbl.to_string(),
                            revenue_uzs: rev,
                            profit_uzs: prof,
                        });
                    }
                    let title = format!(
                        "Oylik savdo — {} {} (Haftalar bo'yicha)",
                        uz_month_name(today_local.month()),
                        today_local.year()
                    );
                    (title, series)
                }
                _ => {
                    // Last 6 months bar chart (or all months up to 6 recent months)
                    let mut series = Vec::with_capacity(6);
                    let mut y = today_local.year();
                    let mut m = today_local.month() as i32;
                    let mut months_list = Vec::with_capacity(6);
                    for _ in 0..6 {
                        months_list.push((y, m as u32));
                        m -= 1;
                        if m <= 0 {
                            m = 12;
                            y -= 1;
                        }
                    }
                    months_list.reverse();
                    for (yy, mm) in months_list {
                        let found = monthly_history
                            .iter()
                            .find(|row| row.year == yy && row.month == mm);
                        series.push(DailyRevenuePoint {
                            day_label: format!("{} {}", uz_month_short(mm), yy % 100),
                            revenue_uzs: found.map(|f| f.revenue_uzs).unwrap_or(0),
                            profit_uzs: found.map(|f| f.profit_uzs).unwrap_or(0),
                        });
                    }
                    (
                        "Barcha davr (Shu paytgacha) — Oylar bo'yicha savdo".to_string(),
                        series,
                    )
                }
            };

            // 5. TOP-5 products filtered by selected period!
            let top_since = match period_mode {
                0 => Some(today_start.as_str()),
                1 => Some(week_start.as_str()),
                2 => Some(cur_month_start.as_str()),
                _ => None,
            };
            let top_products = Self::query_top_products(conn, top_since)?;
            let dead_stock = Self::query_dead_stock(conn, &dead_stock_cutoff)?;

            // Lines sold with no purchase price on record: their profit equals their whole revenue ("Yalpi foyda" is too high).
            let zero_cost_lines = match period_mode {
                0 => Self::count_zero_cost_lines(conn, Some(&today_start), Some(&today_end))?,
                1 => Self::count_zero_cost_lines(conn, Some(&week_start), None)?,
                2 => Self::count_zero_cost_lines(conn, Some(&cur_month_start), Some(&cur_month_end))?,
                _ => Self::count_zero_cost_lines(conn, None, None)?,
            };

            Ok(PeriodAnalyticsReport {
                zero_cost_lines,
                period_mode,
                chart_title,
                revenue_uzs,
                profit_uzs,
                sales_count,
                cash_uzs,
                card_uzs,
                debt_uzs,
                all_time_revenue,
                all_time_profit,
                all_time_sales_count,
                total_supplier_debt,
                bars,
                top_products,
                dead_stock,
                monthly_history,
            })
        })
    }

    /// Number of sold lines (not refunds) whose snapshotted `unit_cost` is 0 in the range: "Tannarxi kiritilmagan".
    fn count_zero_cost_lines(
        conn: &rusqlite::Connection,
        start_iso: Option<&str>,
        end_iso: Option<&str>,
    ) -> rusqlite::Result<i64> {
        let base = "SELECT COUNT(*) FROM sale_items si JOIN sales s ON s.id = si.sale_id
                    WHERE si.unit_cost = 0 AND s.is_refund = 0";
        match (start_iso, end_iso) {
            (Some(s), Some(e)) => conn.query_row(
                &format!("{base} AND s.created_at >= ?1 AND s.created_at < ?2"),
                params![s, e],
                |r| r.get(0),
            ),
            (Some(s), None) => {
                conn.query_row(&format!("{base} AND s.created_at >= ?1"), params![s], |r| r.get(0))
            }
            _ => conn.query_row(base, [], |r| r.get(0)),
        }
    }

    fn query_range_totals(
        conn: &rusqlite::Connection,
        start_iso: Option<&str>,
        end_iso: Option<&str>,
    ) -> rusqlite::Result<(i64, i64, i64, i64, i64, i64)> {
        let mapper = |r: &rusqlite::Row<'_>| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
            ))
        };
        let select_cols = "SELECT
            COALESCE(SUM(total_uzs), 0),
            COALESCE(SUM(net_profit_uzs), 0),
            COALESCE(SUM(CASE WHEN is_refund = 0 THEN 1 ELSE 0 END), 0),
            COALESCE(SUM(cash_uzs), 0),
            COALESCE(SUM(card_uzs), 0),
            COALESCE(SUM(debt_uzs), 0)
         FROM sales";
        match (start_iso, end_iso) {
            (Some(s), Some(e)) => conn.query_row(
                &format!("{select_cols} WHERE created_at >= ?1 AND created_at < ?2"),
                params![s, e],
                mapper,
            ),
            (Some(s), None) => conn.query_row(
                &format!("{select_cols} WHERE created_at >= ?1"),
                params![s],
                mapper,
            ),
            _ => conn.query_row(select_cols, [], mapper),
        }
    }

    fn query_monthly_history(conn: &rusqlite::Connection) -> rusqlite::Result<Vec<MonthlyStat>> {
        let tz = tashkent_offset();
        let mut stmt = conn.prepare(
            "SELECT created_at, total_uzs, net_profit_uzs, cash_uzs, card_uzs, debt_uzs, is_refund
             FROM sales
             ORDER BY created_at DESC",
        )?;
        let mut grouped: BTreeMap<(i32, u32), MonthlyStat> = BTreeMap::new();
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)? != 0,
            ))
        })?;

        for row_res in rows {
            let (created_at, total_uzs, profit_uzs, cash, card, debt, is_refund) = row_res?;
            let (year, month) = if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&created_at) {
                let local = dt.with_timezone(&tz);
                (local.year(), local.month())
            } else {
                let now_l = Utc::now().with_timezone(&tz);
                (now_l.year(), now_l.month())
            };

            let entry = grouped.entry((year, month)).or_insert_with(|| MonthlyStat {
                year,
                month,
                month_label: format!("{} {}", uz_month_name(month), year),
                sales_count: 0,
                revenue_uzs: 0,
                profit_uzs: 0,
                cash_uzs: 0,
                card_uzs: 0,
                debt_uzs: 0,
            });
            if !is_refund {
                entry.sales_count += 1;
            }
            entry.revenue_uzs = entry.revenue_uzs.saturating_add(total_uzs);
            entry.profit_uzs = entry.profit_uzs.saturating_add(profit_uzs);
            entry.cash_uzs = entry.cash_uzs.saturating_add(cash);
            entry.card_uzs = entry.card_uzs.saturating_add(card);
            entry.debt_uzs = entry.debt_uzs.saturating_add(debt);
        }

        let mut list: Vec<MonthlyStat> = grouped.into_values().collect();
        list.sort_by(|a, b| b.year.cmp(&a.year).then(b.month.cmp(&a.month)));
        Ok(list)
    }

    fn query_top_products(
        conn: &rusqlite::Connection,
        since_iso: Option<&str>,
    ) -> rusqlite::Result<Vec<TopProductStat>> {
        if let Some(since) = since_iso {
            let mut stmt = conn.prepare(
                "SELECT si.product_name,
                        COALESCE(SUM(CASE WHEN s.is_refund = 0 THEN si.base_qty ELSE -si.base_qty END), 0) AS qty,
                        COALESCE(SUM(si.line_total), 0) AS rev,
                        COALESCE(SUM(si.line_profit), 0) AS prof,
                        MAX(si.is_weighed) AS weighed,
                        COALESCE((SELECT p.unit FROM products p WHERE p.id = si.product_id), 'dona')
                 FROM sale_items si
                 JOIN sales s ON s.id = si.sale_id
                 WHERE s.created_at >= ?1
                 GROUP BY si.product_id, si.product_name
                 HAVING qty > 0 AND rev > 0
                 ORDER BY rev DESC
                 LIMIT 5",
            )?;
            let rows = stmt
                .query_map(params![since], |r| {
                    Ok(TopProductStat {
                        product_name: r.get(0)?,
                        total_qty_dona: r.get(1)?,
                        total_revenue: r.get(2)?,
                        total_profit: r.get(3)?,
                        is_weighed: r.get::<_, i64>(4)? != 0,
                        unit: r.get(5)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        } else {
            let mut stmt = conn.prepare(
                "SELECT si.product_name,
                        COALESCE(SUM(CASE WHEN s.is_refund = 0 THEN si.base_qty ELSE -si.base_qty END), 0) AS qty,
                        COALESCE(SUM(si.line_total), 0) AS rev,
                        COALESCE(SUM(si.line_profit), 0) AS prof,
                        MAX(si.is_weighed) AS weighed,
                        COALESCE((SELECT p.unit FROM products p WHERE p.id = si.product_id), 'dona')
                 FROM sale_items si
                 JOIN sales s ON s.id = si.sale_id
                 GROUP BY si.product_id, si.product_name
                 HAVING qty > 0 AND rev > 0
                 ORDER BY rev DESC
                 LIMIT 5",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(TopProductStat {
                        product_name: r.get(0)?,
                        total_qty_dona: r.get(1)?,
                        total_revenue: r.get(2)?,
                        total_profit: r.get(3)?,
                        is_weighed: r.get::<_, i64>(4)? != 0,
                        unit: r.get(5)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        }
    }

    fn query_dead_stock(
        conn: &rusqlite::Connection,
        since_iso: &str,
    ) -> rusqlite::Result<Vec<DeadStockItem>> {
        let mut dead_stmt = conn.prepare(
            "SELECT p.name, p.stock_qty, p.pack_qty,
                    CASE WHEN p.is_weighed = 1 THEN (p.stock_qty * p.cost_price + 500) / 1000
                         ELSE p.stock_qty * p.cost_price END AS frozen,
                    p.is_weighed,
                    (SELECT MAX(s2.created_at) FROM sale_items si2 JOIN sales s2 ON s2.id = si2.sale_id
                      WHERE si2.product_id = p.id AND s2.is_refund = 0),
                    p.unit
             FROM products p
             WHERE p.is_active = 1
               AND p.stock_qty > 0
               AND NOT EXISTS (
                   SELECT 1 FROM sale_items si
                   JOIN sales s ON s.id = si.sale_id
                   WHERE si.product_id = p.id
                     AND s.is_refund = 0
                     AND s.created_at >= ?1
               )
             ORDER BY frozen DESC
             LIMIT 5",
        )?;
        let rows = dead_stmt
            .query_map(params![since_iso], |r| {
                Ok(DeadStockItem {
                    product_name: r.get(0)?,
                    stock_qty: r.get(1)?,
                    pack_qty: r.get(2)?,
                    frozen_capital_uzs: r.get(3)?,
                    is_weighed: r.get::<_, i64>(4)? != 0,
                    last_sold_at: r.get::<_, Option<String>>(5)?,
                    unit: r.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

/// The three history-sized maps the Ombor list needs for its badges. They are expensive on a shop with years of
/// sales, so [`Database::product_insights`] serves them from a per-database cache.
#[derive(Debug, Default)]
pub struct ProductInsights {
    /// product id -> days until its nearest best-before date.
    pub expiring: std::collections::HashMap<String, i64>,
    /// product id -> units sold in the last 30 days.
    pub sold_30d: std::collections::HashMap<String, i64>,
    /// product id -> whole days since it was last sold (never sold = absent).
    pub last_sale_days: std::collections::HashMap<String, i64>,
}

pub(crate) struct InsightsEntry {
    key: (i64, i64, i64),
    at: std::time::Instant,
    data: std::sync::Arc<ProductInsights>,
}

pub(crate) type InsightsSlot = std::sync::Arc<std::sync::Mutex<Option<InsightsEntry>>>;

/// How long cached insights are served at most (they also refresh at once when a sale, intake or write-off happens).
const INSIGHTS_TTL_SECS: u64 = 60;

impl Database {
    /// Cheap fingerprint (three `MAX(rowid)` lookups) of everything that feeds [`ProductInsights`].
    pub fn history_signature(&self) -> DbResult<(i64, i64, i64)> {
        self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT (SELECT COALESCE(MAX(rowid), 0) FROM sales),
                        (SELECT COALESCE(MAX(rowid), 0) FROM stock_intakes),
                        (SELECT COALESCE(MAX(rowid), 0) FROM stock_writeoffs)",
                [],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)),
            )?)
        })
    }

    /// Expiry, 30-day sales and days-since-last-sale for every product, cached for up to a minute and recomputed
    /// as soon as the history signature changes. Keeps the per-keystroke Ombor refresh off the full sales history.
    pub fn product_insights(&self) -> std::sync::Arc<ProductInsights> {
        let key = self.history_signature().unwrap_or((-1, -1, -1));
        let ttl = std::time::Duration::from_secs(INSIGHTS_TTL_SECS);
        {
            let slot = self.insights.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(entry) = slot.as_ref() {
                if entry.key == key && key.0 >= 0 && entry.at.elapsed() < ttl {
                    return std::sync::Arc::clone(&entry.data);
                }
            }
        }
        let expiring = self.expiring_products(crate::db::intake::EXPIRY_SOON_DAYS);
        let sold = self.sold_units_last_30_days();
        let last = self.days_since_last_sale();
        let all_ok = expiring.is_ok() && sold.is_ok() && last.is_ok();
        let data = std::sync::Arc::new(ProductInsights {
            expiring: expiring.unwrap_or_default().into_iter().map(|e| (e.product_id, e.days_left)).collect(),
            sold_30d: sold.unwrap_or_default(),
            last_sale_days: last.unwrap_or_default(),
        });
        if all_ok && key.0 >= 0 {
            let mut slot = self.insights.lock().unwrap_or_else(|p| p.into_inner());
            *slot = Some(InsightsEntry { key, at: std::time::Instant::now(), data: std::sync::Arc::clone(&data) });
        }
        data
    }

    /// Units sold per product over the last 30 days (refunds excluded); feeds the assistant's context.
    pub fn sold_units_last_30_days(&self) -> DbResult<std::collections::HashMap<String, i64>> {
        let (since, _, _) = tashkent_day_utc_bounds(30);
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT i.product_id, SUM(i.base_qty) FROM sale_items i JOIN sales s ON s.id = i.sale_id
                 WHERE s.is_refund = 0 AND s.created_at >= ?1 GROUP BY i.product_id",
            )?;
            let rows = stmt
                .query_map([since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
                .collect::<Result<std::collections::HashMap<_, _>, _>>()?;
            Ok(rows)
        })
    }

    /// Whole days since each product was last sold (refunds excluded). A product never sold is absent.
    pub fn days_since_last_sale(&self) -> DbResult<std::collections::HashMap<String, i64>> {
        self.days_since_last_sale_on(chrono::Utc::now())
    }

    /// [`Self::days_since_last_sale`] relative to a given `now` (testable).
    pub fn days_since_last_sale_on(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> DbResult<std::collections::HashMap<String, i64>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT i.product_id, MAX(s.created_at) FROM sale_items i JOIN sales s ON s.id = i.sale_id
                 WHERE s.is_refund = 0 GROUP BY i.product_id",
            )?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows
                .into_iter()
                .filter_map(|(id, at)| {
                    let t = chrono::DateTime::parse_from_rfc3339(&at).ok()?;
                    Some((id, (now - t.with_timezone(&chrono::Utc)).num_days().max(0)))
                })
                .collect())
        })
    }
}

/// One line of the "Diqqat talab qiladi" panel (Analitika).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttentionItem {
    /// 3 = Tugagan, 1 = Tez tugaydi, 2 = Kam qoldi, 0 = Sotilmayapti (panel order is 3, 1, 2, 0).
    pub kind: i32,
    pub badge: String,
    pub name: String,
    pub detail: String,
}

impl Database {
    /// Products that need the owner's eye, from real sales history only: sold out but selling,
    /// running out within 3 days at the 30-day sales pace, below the minimum stock, or not sold for 30 days.
    pub fn get_attention_items(&self) -> DbResult<Vec<AttentionItem>> {
        let (since, _, _) = tashkent_day_utc_bounds(30);
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT p.name, p.stock_qty, p.min_stock_qty, p.pack_qty, p.unit,
                        COALESCE((SELECT SUM(si.base_qty) FROM sale_items si
                                  JOIN sales s ON s.id = si.sale_id
                                  WHERE si.product_id = p.id AND s.is_refund = 0 AND s.created_at >= ?1), 0)
                 FROM products p
                 WHERE p.is_active = 1 AND p.track_stock = 1
                 ORDER BY p.name COLLATE NOCASE",
            )?;
            let rows = stmt
                .query_map(params![since], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, i64>(5)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let qty_text = |unit: &str, q: i64| {
                if crate::weight::is_measured_unit(unit) {
                    crate::weight::format_qty_stock(q, unit)
                } else {
                    format!("{q} dona")
                }
            };
            let mut out: Vec<AttentionItem> = Vec::new();
            let mut soon: Vec<AttentionItem> = Vec::new();
            let mut low: Vec<AttentionItem> = Vec::new();
            for (name, stock, min_stock, pack_qty, unit, sold30) in rows {
                if stock <= 0 {
                    if sold30 > 0 {
                        out.push(AttentionItem {
                            kind: 3,
                            badge: "Tugagan".into(),
                            name,
                            detail: format!("Tugagan · oxirgi 30 kunda {} sotilgan", qty_text(&unit, sold30)),
                        });
                    }
                } else if sold30 > 0 && (stock as i128) * 30 <= (sold30 as i128) * 3 {
                    let tenths = (stock as i128 * 300 + sold30 as i128 / 2) / sold30 as i128;
                    soon.push(AttentionItem {
                        kind: 1,
                        badge: "Tez tugaydi".into(),
                        name,
                        detail: format!("Zaxira {},{} kunga yetadi", tenths / 10, tenths % 10),
                    });
                } else if min_stock > 0 && stock <= min_stock {
                    low.push(AttentionItem {
                        kind: 2,
                        badge: "Kam qoldi".into(),
                        name,
                        detail: format!(
                            "Qoldiq {} · minimum {}",
                            crate::weight::stock_label_unit(&unit, stock, pack_qty),
                            crate::weight::stock_label_unit(&unit, min_stock, pack_qty)
                        ),
                    });
                }
            }
            let mut items = out;
            for e in crate::db::intake::expiring_products_conn(conn, crate::db::intake::EXPIRY_SOON_DAYS, chrono::Local::now().date_naive())? {
                let stock: i64 = conn.query_row("SELECT stock_qty FROM products WHERE id = ?1", params![e.product_id], |r| r.get(0))?;
                let unit: String = conn.query_row("SELECT unit FROM products WHERE id = ?1", params![e.product_id], |r| r.get(0))?;
                items.push(if e.days_left < 0 {
                    AttentionItem {
                        kind: 3,
                        badge: "Muddati o'tgan".into(),
                        name: e.product_name,
                        detail: format!("Muddati {} kun oldin o'tgan · {}", -e.days_left, qty_text(&unit, stock)),
                    }
                } else {
                    AttentionItem {
                        kind: 4,
                        badge: "Muddati yaqin".into(),
                        name: e.product_name,
                        detail: if e.days_left == 0 {
                            format!("Muddati bugun tugaydi · {}", qty_text(&unit, stock))
                        } else {
                            format!("Muddati {} kun qoldi · {}", e.days_left, qty_text(&unit, stock))
                        },
                    }
                });
            }
            items.extend(soon);
            items.extend(low);
            let today = Utc::now().with_timezone(&tashkent_offset()).date_naive();
            for d in Self::query_dead_stock(conn, &since)? {
                let since_text = match d
                    .last_sold_at
                    .as_deref()
                    .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                    .map(|t| t.with_timezone(&tashkent_offset()).date_naive())
                {
                    Some(day) => format!("{} kundan beri sotilmagan", (today - day).num_days()),
                    None => "Hali sotilmagan".to_string(),
                };
                items.push(AttentionItem {
                    kind: 0,
                    badge: "Sotilmayapti".into(),
                    name: d.product_name,
                    detail: format!("{since_text} · {} so'm bog'langan", crate::db::format_uzs(d.frozen_capital_uzs)),
                });
            }
            items.truncate(40);
            Ok(items)
        })
    }
}
