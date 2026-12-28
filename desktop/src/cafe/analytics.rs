//! Kafe analitikasi (3-bosqich, `docs/superpowers/specs/2026-12-26-cafe-phase3-waiter-analytics.md`): toza SQL
//! so'rovlar + tuzilmalar, UI'siz. Manba: `cafe_orders` + `sales` + `sale_items`.
//!
//! Davr — `cafe_orders.order_day` (Toshkent kuni, `YYYY-MM-DD`) oralig'i, ikki chet ham kiradi.
//! Vozvratlar chiqarilgan: vozvrat cheki (`sales.is_refund = 1`) hech qachon buyurtma emas; to'liq qaytarilgan
//! buyurtma (vozvratlar yig'indisi chek summasini yopadi) umuman sanalmaydi; qisman qaytarilgan bo'lsa, summa,
//! foyda va taomlar qaytarilgan qism ayirib hisoblanadi.
//! Do'kon rejimida `cafe_orders` bo'sh: hammasi nol (bu modulni faqat kafe rejimidagi UI chaqiradi).
use crate::db::{tashkent_offset, Database, DbError, DbResult};
use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

/// TOP ro'yxatidagi taomlar soni.
pub const TOP_DISHES: usize = 10;
/// Eng uzun davr (kun), backend `GET /api/v1/cafe/stats` bilan bir xil.
pub const MAX_RANGE_DAYS: i64 = 92;

/// TOP-10 qatori. `qty` — asosiy birlik (dona; tortiladigan tovarda gramm), refund qismi ayirilgan.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CafeTopDish {
    pub product_id: String,
    pub name: String,
    pub qty: i64,
    pub is_weighed: bool,
    /// `dona`, `kg`, `litr` yoki `metr` (mahsulot o'chirilgan bo'lsa `dona`).
    pub unit: String,
    pub revenue_uzs: i64,
    /// Sotuv paytidagi `unit_cost` bo'yicha (sale_items.line_profit). Faqat Ombor rejimida ko'rsatiladi.
    pub profit_uzs: i64,
}

/// Davr ko'rsatkichlari. Pul — butun so'm.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CafeStats {
    pub from: String,
    pub to: String,
    pub orders: i64,
    /// Buyurtma cheklari jami (xizmat haqi bilan, qaytarilgan qism ayirilgan).
    pub revenue_uzs: i64,
    pub avg_check_uzs: i64,
    pub service_charge_uzs: i64,
    /// Sof foyda (chek jami - tannarx). Faqat Ombor rejimida ko'rsatiladi.
    pub profit_uzs: i64,
    pub dine_in: i64,
    pub takeaway: i64,
    pub delivery: i64,
    /// Buyurtmalardagi taomlar soni (dona; tortiladigan tovar qatori = 1).
    pub items_qty: i64,
    /// O'rtacha buyurtmadagi taomlar soni x10 (butun son: 23 = 2,3).
    pub avg_items_x10: i64,
    /// Oshxona cheki chiqmagan buyurtmalar (`kitchen_status = 'failed'`).
    pub kitchen_failed: i64,
    /// 24 ta qiymat: Toshkent soati bo'yicha buyurtmalar soni.
    pub hourly: Vec<i64>,
    pub top_dishes: Vec<CafeTopDish>,
}

/// Davr tugmasi -> (from, to): 0 = bugun, 1 = oxirgi 7 kun, 2 = oxirgi 30 kun (bugun ham kiradi).
pub fn period_range(period: i32, today: NaiveDate) -> (String, String) {
    let days = match period {
        1 => 7,
        2 => 30,
        _ => 1,
    };
    let from = today - Duration::days(days - 1);
    (from.format("%Y-%m-%d").to_string(), today.format("%Y-%m-%d").to_string())
}

/// Bugungi Toshkent sanasi.
pub fn today_tashkent() -> NaiveDate {
    Utc::now().with_timezone(&tashkent_offset()).date_naive()
}

/// RFC3339 vaqtning Toshkent soati; o'qib bo'lmasa `None`.
fn local_hour(ts: &str) -> Option<usize> {
    DateTime::parse_from_rfc3339(ts.trim())
        .ok()
        .map(|dt| dt.with_timezone(&tashkent_offset()).hour() as usize)
        .filter(|h| *h < 24)
}

/// Davrdagi (vozvratsiz) buyurtmalar: chek summasi va foydasi qaytarilgan qism ayirilgan holda.
/// `?1` = from, `?2` = to.
const KEPT_ORDERS: &str = "
    WITH refunds AS (
        SELECT refund_of_sale_id AS sid, SUM(total_uzs) AS total, SUM(net_profit_uzs) AS profit
        FROM sales
        WHERE is_refund = 1 AND refund_of_sale_id IS NOT NULL
        GROUP BY refund_of_sale_id
    ),
    kept AS (
        SELECT c.sale_id, c.order_type, c.service_charge_uzs, c.kitchen_status, c.created_at,
               s.total_uzs + COALESCE(r.total, 0) AS net_total,
               s.net_profit_uzs + COALESCE(r.profit, 0) AS net_profit
        FROM cafe_orders c
        JOIN sales s ON s.id = c.sale_id AND s.is_refund = 0
        LEFT JOIN refunds r ON r.sid = s.id
        WHERE c.order_day >= ?1 AND c.order_day <= ?2
          AND NOT (r.sid IS NOT NULL AND s.total_uzs + r.total <= 0)
    )";

/// Hisob-kitob (ochiq ulanishda). Sanalar tekshirilmaydi — [`Database::cafe_stats`] tekshiradi.
pub fn cafe_stats_conn(conn: &Connection, from: &str, to: &str) -> rusqlite::Result<CafeStats> {
    let mut st = CafeStats { from: from.to_string(), to: to.to_string(), hourly: vec![0; 24], ..CafeStats::default() };

    let totals_sql = format!(
        "{KEPT_ORDERS}
        SELECT COUNT(*),
               COALESCE(SUM(order_type = 'dine_in'), 0),
               COALESCE(SUM(order_type = 'takeaway'), 0),
               COALESCE(SUM(order_type = 'delivery'), 0),
               COALESCE(SUM(service_charge_uzs), 0),
               COALESCE(SUM(net_total), 0),
               COALESCE(SUM(net_profit), 0),
               COALESCE(SUM(kitchen_status = 'failed'), 0)
        FROM kept"
    );
    conn.query_row(&totals_sql, params![from, to], |r| {
        st.orders = r.get(0)?;
        st.dine_in = r.get(1)?;
        st.takeaway = r.get(2)?;
        st.delivery = r.get(3)?;
        st.service_charge_uzs = r.get(4)?;
        st.revenue_uzs = r.get(5)?;
        st.profit_uzs = r.get(6)?;
        st.kitchen_failed = r.get(7)?;
        Ok(())
    })?;
    if st.orders == 0 {
        return Ok(st);
    }

    // Soatlar: vaqt zonasi Rust'da (created_at UTC yoki boshqa offset bilan bo'lishi mumkin).
    {
        let mut stmt = conn.prepare(&format!("{KEPT_ORDERS} SELECT created_at FROM kept"))?;
        let rows = stmt.query_map(params![from, to], |r| r.get::<_, String>(0))?;
        for ts in rows {
            if let Some(h) = local_hour(&ts?) {
                if let Some(slot) = st.hourly.get_mut(h) {
                    *slot += 1;
                }
            }
        }
    }

    // Taomlar: buyurtma qatorlari + ularning vozvrat qatorlari (manfiy). Vozvrat qatori musbat miqdor bilan
    // saqlanadi (line_total manfiy) — ishora is_refund bo'yicha; manfiy saqlangani o'z holicha qoladi.
    let items_sql = format!(
        "{KEPT_ORDERS}
        SELECT si.product_id,
               MAX(si.product_name),
               MAX(si.is_weighed),
               COALESCE(MAX(p.unit), 'dona'),
               COALESCE(SUM(CASE WHEN x.is_refund = 1 AND si.base_qty > 0 THEN -si.base_qty ELSE si.base_qty END), 0),
               COALESCE(SUM(si.line_total), 0),
               COALESCE(SUM(si.line_profit), 0),
               COALESCE(SUM(CASE WHEN si.is_weighed = 1
                                 THEN (CASE WHEN x.is_refund = 1 THEN -1 ELSE 1 END)
                                 ELSE (CASE WHEN x.is_refund = 1 AND si.base_qty > 0 THEN -si.base_qty ELSE si.base_qty END)
                            END), 0)
        FROM sale_items si
        JOIN sales x ON x.id = si.sale_id
        LEFT JOIN products p ON p.id = si.product_id
        WHERE x.id IN (SELECT sale_id FROM kept)
           OR (x.is_refund = 1 AND x.refund_of_sale_id IN (SELECT sale_id FROM kept))
        GROUP BY si.product_id"
    );
    let mut dishes: Vec<(i64, CafeTopDish)> = {
        let mut stmt = conn.prepare(&items_sql)?;
        let rows = stmt
            .query_map(params![from, to], |r| {
                let dish = CafeTopDish {
                    product_id: r.get(0)?,
                    name: r.get(1)?,
                    is_weighed: r.get::<_, i64>(2)? != 0,
                    unit: r.get(3)?,
                    qty: r.get(4)?,
                    revenue_uzs: r.get(5)?,
                    profit_uzs: r.get(6)?,
                };
                Ok((r.get::<_, i64>(7)?, dish))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    dishes.retain(|(count, d)| *count > 0 && d.qty > 0);
    st.items_qty = dishes.iter().map(|(count, _)| *count).sum();
    // Eng ko'p sotilgan (tortiladigan tovar qatorlar soni bo'yicha, grammlar ustun kelmasin), keyin tushum, keyin nom.
    dishes.sort_by(|(ca, a), (cb, b)| {
        cb.cmp(ca).then_with(|| b.revenue_uzs.cmp(&a.revenue_uzs)).then_with(|| a.name.cmp(&b.name))
    });
    st.top_dishes = dishes.into_iter().take(TOP_DISHES).map(|(_, d)| d).collect();
    st.avg_check_uzs = st.revenue_uzs / st.orders;
    st.avg_items_x10 = (st.items_qty.saturating_mul(10) + st.orders / 2) / st.orders;
    Ok(st)
}

fn parse_day(raw: &str) -> DbResult<NaiveDate> {
    NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d")
        .map_err(|_| DbError::Validation(format!("Sana noto'g'ri (YYYY-MM-DD kerak): {raw}")))
}

impl Database {
    /// Kafe ko'rsatkichlari: `from..to` (Toshkent kunlari, ikki chet ham kiradi, ko'pi bilan 92 kun).
    pub fn cafe_stats(&self, from: &str, to: &str) -> DbResult<CafeStats> {
        let f = parse_day(from)?;
        let t = parse_day(to)?;
        if f > t {
            return Err(DbError::Validation("Boshlanish sanasi tugash sanasidan keyin".into()));
        }
        if (t - f).num_days() + 1 > MAX_RANGE_DAYS {
            return Err(DbError::Validation(format!("Davr {MAX_RANGE_DAYS} kundan oshmasligi kerak")));
        }
        let (from, to) = (f.format("%Y-%m-%d").to_string(), t.format("%Y-%m-%d").to_string());
        self.with_conn(|conn| Ok(cafe_stats_conn(conn, &from, &to)?))
    }

    /// Davr tugmasi bo'yicha (0 bugun, 1 = 7 kun, 2 = 30 kun).
    pub fn cafe_stats_period(&self, period: i32) -> DbResult<CafeStats> {
        let (from, to) = period_range(period, today_tashkent());
        self.cafe_stats(&from, &to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::CafeOrderMeta;
    use crate::db::products::UpsertProductInput;
    use crate::db::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod, SaleRecord};
    use std::collections::HashMap;

    fn qty_by_product(st: &CafeStats) -> HashMap<String, i64> {
        st.top_dishes.iter().map(|d| (d.product_id.clone(), d.qty)).collect()
    }

    fn product(db: &Database, name: &str, barcode: &str, price: i64, cost: i64) -> String {
        db.upsert_product(UpsertProductInput {
            id: None,
            name: name.into(),
            barcode: barcode.into(),
            pack_barcode: None,
            category: "Taomlar".into(),
            pack_qty: 1,
            stock_qty: 100,
            min_stock_qty: 0,
            cost_price: cost,
            sale_price: price,
            pack_sale_price: None,
            is_marked: false,
        })
        .expect("product")
        .id
    }

    fn item(pid: &str, qty: i64) -> CheckoutItemInput {
        CheckoutItemInput { product_id: pid.into(), sold_as_pack: false, input_qty: qty, marking_code: None, variant_id: None }
    }

    fn sell(db: &Database, items: Vec<CheckoutItemInput>, cafe: Option<CafeOrderMeta>) -> SaleRecord {
        let shift = db.ensure_open_shift("Ali", 0).expect("shift");
        db.complete_sale(CheckoutInput { price_list_id: String::new(),
            split: None,
            shift_id: shift.id,
            cashier_name: "Ali".into(),
            payment_method: PaymentMethod::Cash,
            customer_name: String::new(),
            customer_phone: String::new(),
            discount_uzs: 0,
            paid_uzs: 0,
            items,
            cafe,
        })
        .expect("sale")
    }

    fn meta(order_type: &str, service: i64) -> Option<CafeOrderMeta> {
        Some(CafeOrderMeta { order_type: order_type.into(), service_charge_uzs: service, ..CafeOrderMeta::default() })
    }

    /// Buyurtmani belgilangan kun / vaqtga ko'chiradi (davr va soat testlari uchun); kunlik raqam o'sha kunda yangi.
    fn move_order(db: &Database, sale: &SaleRecord, day: &str, created_at: &str) {
        let sale_id = sale.id.clone();
        let (day, created_at) = (day.to_string(), created_at.to_string());
        db.with_conn(move |c| {
            c.execute(
                "UPDATE cafe_orders
                 SET order_no = (SELECT COALESCE(MAX(o.order_no), 0) + 1 FROM cafe_orders o WHERE o.order_day = ?1),
                     order_day = ?1, created_at = ?2
                 WHERE sale_id = ?3",
                params![day, created_at, sale_id],
            )?;
            Ok(())
        })
        .expect("move order");
    }

    fn order_id(sale: &SaleRecord) -> String {
        sale.cafe.as_ref().map(|c| c.id.clone()).expect("cafe order")
    }

    #[test]
    fn period_ranges_are_inclusive() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 26).expect("date");
        assert_eq!(period_range(0, today), ("2026-12-26".into(), "2026-12-26".into()));
        assert_eq!(period_range(1, today), ("2026-12-20".into(), "2026-12-26".into()));
        assert_eq!(period_range(2, today), ("2026-11-27".into(), "2026-12-26".into()));
        assert_eq!(period_range(9, today).0, "2026-12-26");
    }

    #[test]
    fn empty_and_invalid_ranges() {
        let db = Database::open_in_memory().expect("db");
        let st = db.cafe_stats("2026-12-01", "2026-12-26").expect("stats");
        assert_eq!(st.orders, 0);
        assert_eq!(st.hourly.len(), 24);
        assert!(st.top_dishes.is_empty());
        assert_eq!((st.avg_check_uzs, st.avg_items_x10), (0, 0));
        assert!(db.cafe_stats("2026-12-26", "2026-12-01").is_err(), "from after to");
        assert!(db.cafe_stats("26.12.2026", "2026-12-26").is_err(), "bad date");
        assert!(db.cafe_stats("2026-09-25", "2026-12-26").is_err(), "93 days");
        assert!(db.cafe_stats("2026-09-26", "2026-12-26").is_ok(), "92 days");
        assert!(db.cafe_stats_period(2).is_ok());
    }

    #[test]
    fn metrics_refunds_and_shop_sales() {
        let db = Database::open_in_memory().expect("db");
        let lavash = product(&db, "Lavash", "4780000009011", 28_000, 12_000);
        let cola = product(&db, "Cola", "4780000009028", 10_000, 7_000);
        let osh = product(&db, "Osh", "4780000009035", 35_000, 15_000);

        // 1) Shu yerda: 2 lavash + 1 cola, xizmat haqi 6 600 -> 72 600; 12:30 Toshkent
        let s1 = sell(&db, vec![item(&lavash, 2), item(&cola, 1)], meta("dine_in", 6_600));
        move_order(&db, &s1, "2026-12-20", "2026-12-20T07:30:00+00:00");
        // 2) Olib ketish: 1 lavash; 12:50, oshxona cheki chiqmagan
        let s2 = sell(&db, vec![item(&lavash, 1)], meta("takeaway", 0));
        move_order(&db, &s2, "2026-12-20", "2026-12-20T07:50:00+00:00");
        db.cafe_set_kitchen_status(&order_id(&s2), "failed").expect("status");
        // 3) Yetkazish, boshqa kun: 2 cola; 19:05
        let s3 = sell(&db, vec![item(&cola, 2)], meta("delivery", 0));
        move_order(&db, &s3, "2026-12-14", "2026-12-14T14:05:00+00:00");
        // 4) Qaytarilgan buyurtma: umuman sanalmaydi
        let s4 = sell(&db, vec![item(&osh, 3)], meta("dine_in", 0));
        move_order(&db, &s4, "2026-12-20", "2026-12-20T08:00:00+00:00");
        db.refund_sale(&s4.id, "Ali").expect("refund");
        // 5) Oddiy (kafe metasiz) sotuv: hisobga kirmaydi
        let _shop = sell(&db, vec![item(&cola, 5)], None);

        let day = db.cafe_stats("2026-12-20", "2026-12-20").expect("day");
        assert_eq!(day.orders, 2);
        assert_eq!(day.revenue_uzs, 72_600 + 28_000);
        assert_eq!(day.avg_check_uzs, (72_600 + 28_000) / 2);
        assert_eq!(day.service_charge_uzs, 6_600);
        // foyda = chek jami - tannarx: (72 600 - 31 000) + (28 000 - 12 000)
        assert_eq!(day.profit_uzs, 41_600 + 16_000);
        assert_eq!((day.dine_in, day.takeaway, day.delivery), (1, 1, 0));
        assert_eq!(day.kitchen_failed, 1);
        assert_eq!(day.items_qty, 4);
        assert_eq!(day.avg_items_x10, 20);
        assert_eq!(day.hourly.len(), 24);
        assert_eq!(day.hourly[12], 2);
        assert_eq!(day.hourly.iter().sum::<i64>(), 2);
        assert_eq!(day.top_dishes.len(), 2);
        let top = &day.top_dishes[0];
        assert_eq!((top.product_id.as_str(), top.name.as_str(), top.qty), (lavash.as_str(), "Lavash", 3));
        assert_eq!((top.revenue_uzs, top.profit_uzs), (84_000, 48_000));
        assert_eq!(day.top_dishes[1].product_id, cola);
        assert!(!qty_by_product(&day).contains_key(&osh), "refunded dish is not in the TOP");

        let week = db.cafe_stats("2026-12-14", "2026-12-20").expect("week");
        assert_eq!(week.orders, 3);
        assert_eq!(week.delivery, 1);
        assert_eq!(week.hourly[19], 1);
        assert_eq!(week.items_qty, 6);
        assert_eq!(week.avg_items_x10, 20);
        let q = qty_by_product(&week);
        assert_eq!((q.get(&lavash).copied(), q.get(&cola).copied()), (Some(3), Some(3)));
        // teng miqdorda tushum katta bo'lgani birinchi
        assert_eq!(week.top_dishes[0].product_id, lavash);

        // shop sales on today's date never show up
        let today = db.cafe_stats_period(0).expect("today");
        assert_eq!(today.orders, 0);
    }
}
