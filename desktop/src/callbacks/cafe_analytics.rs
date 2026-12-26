//! Kafe analitikasi (3-bosqich) — Ombor -> Analitika ichidagi "Kafe" tabi: davr tugmasi bosilganda (yoki tab
//! ochilganda) `cafe::analytics` dan o'qib `CafeAnalyticsState` ni to'ldiradi.
//!
//! Do'kon rejimida inert: tab ko'rinmaydi (CafeState.active = false), chaqirilsa ham bazaga murojaat qilinmaydi.
//! Foyda (`profit-text`, TOP-10 foyda ustuni) faqat Ombor rejimida to'ldiriladi — kassir tannarx/foydani ko'rmaydi.
use crate::callbacks::cafe::features;
use crate::cafe::analytics::{CafeStats, CafeTopDish};
use crate::*;

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    let ui_weak = ui.as_weak();
    let st_rc = Rc::clone(state);
    ui.global::<CafeAnalyticsState>().on_select_period(move |period| {
        // `init` dan ham chaqiriladi (holat boshqa joyda band bo'lishi mumkin): keyingi aylanishda yuklanadi.
        let ui_weak = ui_weak.clone();
        let st_rc = Rc::clone(&st_rc);
        slint::Timer::single_shot(Duration::from_millis(0), move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Ok(mut st) = st_rc.try_borrow_mut() else { return };
            st.touch_activity();
            refresh(&ui, &st.db, period);
        });
    });
}

fn refresh(ui: &MainWindow, db: &Database, period: i32) {
    let g = ui.global::<CafeAnalyticsState>();
    if !features(db).is_cafe() {
        g.set_open(false);
        return;
    }
    let period = period.clamp(0, 2);
    g.set_period(period);
    let show_profit = ui.global::<Theme>().get_is_ombor();
    match db.cafe_stats_period(period) {
        Ok(st) => {
            g.set_status("".into());
            apply(ui, &st, period, show_profit);
        }
        Err(err) => {
            tracing::warn!(error = %err, "kafe analitikasini o'qib bo'lmadi");
            g.set_status(format!("Xato: {err}").into());
        }
    }
}

fn som(amount: i64) -> String {
    format!("{} so'm", format_uzs(amount))
}

/// `YYYY-MM-DD` -> `DD.MM.YYYY` (o'qib bo'lmasa o'zi).
fn dmy(day: &str) -> String {
    match chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d") {
        Ok(d) => d.format("%d.%m.%Y").to_string(),
        Err(_) => day.to_string(),
    }
}

fn range_text(st: &CafeStats, period: i32) -> String {
    if period == 0 || st.from == st.to {
        format!("Bugun, {}", dmy(&st.to))
    } else {
        format!("{} – {}", dmy(&st.from), dmy(&st.to))
    }
}

/// x10 butun son -> "2,3".
fn tenths(x10: i64) -> String {
    format!("{},{}", x10 / 10, (x10 % 10).abs())
}

fn share(part: i64, total: i64) -> f32 {
    if total <= 0 {
        0.0
    } else {
        (part as f32 / total as f32).clamp(0.0, 1.0)
    }
}

fn share_text(part: i64, total: i64) -> String {
    if total <= 0 {
        return "0 ta".to_string();
    }
    let pct = (part.saturating_mul(100) + total / 2) / total;
    format!("{part} ta · {pct}%")
}

fn dish_qty_text(d: &CafeTopDish) -> String {
    if d.is_weighed {
        crate::weight::format_qty_stock(d.qty, crate::weight::unit_of(true, &d.unit))
    } else {
        format!("{} ta", d.qty)
    }
}

fn apply(ui: &MainWindow, st: &CafeStats, period: i32, show_profit: bool) {
    let g = ui.global::<CafeAnalyticsState>();
    g.set_range_text(range_text(st, period).into());
    g.set_orders_text(st.orders.to_string().into());
    g.set_avg_items_text(
        if st.orders > 0 { format!("O'rtacha {} taom", tenths(st.avg_items_x10)) } else { "Buyurtmalar yo'q".to_string() }
            .into(),
    );
    g.set_avg_check_text(som(st.avg_check_uzs).into());
    g.set_revenue_text(som(st.revenue_uzs).into());
    g.set_service_text(som(st.service_charge_uzs).into());
    g.set_profit_text(if show_profit { som(st.profit_uzs) } else { String::new() }.into());
    g.set_kitchen_failed_text(st.kitchen_failed.to_string().into());
    g.set_kitchen_alert(st.kitchen_failed > 0);

    g.set_dine_in_text(share_text(st.dine_in, st.orders).into());
    g.set_takeaway_text(share_text(st.takeaway, st.orders).into());
    g.set_delivery_text(share_text(st.delivery, st.orders).into());
    g.set_dine_in_share(share(st.dine_in, st.orders));
    g.set_takeaway_share(share(st.takeaway, st.orders));
    g.set_delivery_share(share(st.delivery, st.orders));

    let max = st.hourly.iter().copied().max().unwrap_or(0);
    let hours: Vec<CafeHourBar> = (0..24usize)
        .map(|h| {
            let n = st.hourly.get(h).copied().unwrap_or(0);
            CafeHourBar {
                label: if h % 3 == 0 { format!("{h:02}") } else { String::new() }.into(),
                count_text: if n > 0 { n.to_string() } else { String::new() }.into(),
                percent: share(n, max),
            }
        })
        .collect();
    g.set_hours(ModelRc::new(VecModel::from(hours)));

    let dishes: Vec<CafeDishRow> = st
        .top_dishes
        .iter()
        .map(|d| CafeDishRow {
            name: d.name.clone().into(),
            qty_text: dish_qty_text(d).into(),
            revenue_text: format_uzs(d.revenue_uzs).into(),
            profit_text: if show_profit { format_uzs(d.profit_uzs) } else { String::new() }.into(),
        })
        .collect();
    g.set_dishes(ModelRc::new(VecModel::from(dishes)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_helpers() {
        assert_eq!(tenths(23), "2,3");
        assert_eq!(tenths(20), "2,0");
        assert_eq!(share_text(1, 3), "1 ta · 33%");
        assert_eq!(share_text(0, 0), "0 ta");
        assert_eq!(share(2, 0), 0.0);
        assert_eq!(dmy("2026-12-20"), "20.12.2026");
        let st = CafeStats { from: "2026-12-20".into(), to: "2026-12-26".into(), ..CafeStats::default() };
        assert_eq!(range_text(&st, 1), "20.12.2026 – 26.12.2026");
    }
}
