//! "Mijoz ekrani" (customer-facing display): a cheap tablet / phone / second monitor browser turned to the customer
//! shows the kassa's current receipt live. General kassa feature (shops AND cafes), OFF by default; while off nothing
//! is published and the page is 404.
//!
//! Data flow (no DB writes per keystroke, the UI thread never waits):
//! - `view::refresh::refresh_cart_ui` builds a [`CartView`] from the in-memory active receipt and hands it to
//!   [`HUB`] (a process-wide `Mutex`, held for a few microseconds). Every real change bumps a version counter.
//! - a sale publishes a [`PaidView`] ("Rahmat!" + Qaytim) shown for [`PAID_SHOW`] or until the receipt on the kassa
//!   changes (next scan).
//! - the Wi-Fi server (`sync/local_http/customer_display.rs`) answers `GET /display/data?k=` with
//!   [`DisplayHub::snapshot`], merged with the settings below (shop name, promo text, theme).
//!
//! What the customer sees: names, quantities, sale prices, line totals, discount / bonus / service charge /
//! delivery lines and JAMI. Never cost prices, stock, suppliers or profit (a [`DisplayLine`] has no such field).
//!
//! Settings (local only, this kassa's screen): `customer_display_enabled` ("1"), `customer_display_key` (URL secret),
//! `customer_display_promo` (idle screen text), `customer_display_light` ("1" = white background; default black).
#![allow(dead_code)]

use crate::app_state::CartLine;
use crate::db::{format_uzs, Database, DbError, DbResult};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub(crate) const SETTING_ENABLED: &str = "customer_display_enabled";
pub(crate) const SETTING_KEY: &str = "customer_display_key";
pub(crate) const SETTING_PROMO: &str = "customer_display_promo";
pub(crate) const SETTING_LIGHT: &str = "customer_display_light";

/// How long the "Rahmat!" screen stays after a sale (unless the next customer's scan comes first).
pub(crate) const PAID_SHOW: Duration = Duration::from_secs(10);
/// Longest promo text kept (characters).
pub(crate) const MAX_PROMO_CHARS: usize = 160;
/// Most lines sent to the page (the newest ones; a huge receipt must not make a huge poll answer).
pub(crate) const MAX_LINES: usize = 150;
const KEY_CHARS: usize = 20;

/// One receipt line as the customer sees it (formatted on the kassa; the page only prints text).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct DisplayLine {
    pub name: String,
    /// "2", "1 blok", "0.750 kg"
    pub qty: String,
    /// Unit sale price: "12 000" or "45 000/kg"
    pub price: String,
    pub total: String,
}

/// The active receipt with the money lines the kassa shows (all so'm, i64).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CartView {
    pub lines: Vec<DisplayLine>,
    /// Lines left out because of [`MAX_LINES`] (the oldest ones).
    pub hidden_lines: usize,
    pub subtotal: i64,
    pub discount: i64,
    pub bonus: i64,
    pub service: i64,
    pub delivery: i64,
    pub total: i64,
}

impl CartView {
    pub(crate) const fn empty() -> Self {
        CartView { lines: Vec::new(), hidden_lines: 0, subtotal: 0, discount: 0, bonus: 0, service: 0, delivery: 0, total: 0 }
    }
}

/// Money lines of the receipt exactly as `refresh_cart_ui` computed them (so the screen and the kassa agree).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Extras {
    /// Typed discount (so'm).
    pub discount: i64,
    /// Cafe loyalty bonus spent on this receipt.
    pub bonus: i64,
    /// Cafe service charge.
    pub service: i64,
    /// Cafe delivery fee.
    pub delivery: i64,
    /// JAMI shown on the kassa.
    pub total: i64,
}

/// Builds what the customer sees from the in-memory receipt. Pure (tests).
pub(crate) fn cart_view(lines: &[CartLine], x: Extras) -> CartView {
    let subtotal = lines.iter().map(CartLine::line_total).fold(0i64, i64::saturating_add);
    let skip = lines.len().saturating_sub(MAX_LINES);
    CartView {
        lines: lines.iter().skip(skip).map(display_line).collect(),
        hidden_lines: skip,
        subtotal,
        discount: x.discount.max(0),
        bonus: x.bonus.max(0),
        service: x.service.max(0),
        delivery: x.delivery.max(0),
        total: x.total.max(0),
    }
}

fn display_line(l: &CartLine) -> DisplayLine {
    let unit_price = l.unit_price();
    let (qty, price) = if l.is_weighed() {
        (
            crate::weight::format_qty_receipt(l.qty, l.unit_code()),
            format!("{}/{}", format_uzs(unit_price), l.unit_code()),
        )
    } else if l.sold_as_pack && l.product.pack_qty > 1 {
        (format!("{} blok", l.qty), format_uzs(unit_price))
    } else {
        (l.qty.to_string(), format_uzs(unit_price))
    };
    DisplayLine { name: l.display_name(), qty, price, total: format_uzs(l.line_total()) }
}

/// A finished sale (the "Rahmat!" screen).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PaidView {
    pub total: i64,
    pub paid: i64,
    pub change: i64,
    /// "Naqd", "Karta", "Aralash", "Nasiya"
    pub method: String,
}

/// Payment label of a sale from its split (same words as the kassa's change card).
pub(crate) fn method_label(cash: i64, card: i64, debt: i64) -> &'static str {
    if debt > 0 && cash + card > 0 {
        "Aralash"
    } else if debt > 0 {
        "Nasiya"
    } else if card > 0 && cash == 0 {
        "Karta"
    } else if card > 0 {
        "Aralash"
    } else {
        "Naqd"
    }
}

/// Settings the page needs (read by the HTTP handler on the blocking pool).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct DisplaySettings {
    pub enabled: bool,
    /// Empty until the settings screen first created it (then every request is 404).
    pub key: String,
    pub promo: String,
    pub light: bool,
    pub store: String,
}

impl DisplaySettings {
    /// Reads the settings without writing anything (no key is generated here).
    pub(crate) fn load(db: &Database) -> DbResult<Self> {
        let get = |k: &str| -> DbResult<String> { Ok(db.get_setting(k)?.map(|s| s.trim().to_string()).unwrap_or_default()) };
        let store = get("store_name")?;
        Ok(DisplaySettings {
            enabled: get(SETTING_ENABLED)? == "1",
            key: get(SETTING_KEY)?,
            promo: get(SETTING_PROMO)?,
            light: get(SETTING_LIGHT)? == "1",
            store: if store.is_empty() { "Bari Biz!".to_string() } else { store },
        })
    }
}

pub(crate) fn is_enabled_in_db(db: &Database) -> bool {
    db.get_setting(SETTING_ENABLED).ok().flatten().is_some_and(|v| v.trim() == "1")
}

pub(crate) fn set_enabled_in_db(db: &Database, on: bool) -> DbResult<()> {
    db.set_setting(SETTING_ENABLED, if on { "1" } else { "0" })
}

pub(crate) fn set_light_in_db(db: &Database, on: bool) -> DbResult<()> {
    db.set_setting(SETTING_LIGHT, if on { "1" } else { "0" })
}

/// The page key, created on first use.
pub(crate) fn display_key(db: &Database) -> DbResult<String> {
    let cur = db.get_setting(SETTING_KEY)?.map(|s| s.trim().to_string()).unwrap_or_default();
    if !cur.is_empty() {
        return Ok(cur);
    }
    regenerate_key(db)
}

/// "Yangi kalit": a fresh key (the old URL stops working).
pub(crate) fn regenerate_key(db: &Database) -> DbResult<String> {
    let key: String = crate::db::generate_secret().chars().take(KEY_CHARS).collect();
    if key.len() < KEY_CHARS {
        return Err(DbError::Validation("Kalit yaratib bo'lmadi".into()));
    }
    db.set_setting(SETTING_KEY, &key)?;
    Ok(key)
}

/// Cleans the promo text: one line, no control characters, at most [`MAX_PROMO_CHARS`].
pub(crate) fn clean_promo(raw: &str) -> String {
    let one_line: String = raw.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let squeezed = one_line.split_whitespace().collect::<Vec<_>>().join(" ");
    squeezed.chars().take(MAX_PROMO_CHARS).collect()
}

/// Saves the promo text; returns what was stored.
pub(crate) fn save_promo(db: &Database, raw: &str) -> DbResult<String> {
    let text = clean_promo(raw);
    db.set_setting(SETTING_PROMO, &text)?;
    Ok(text)
}

/// Full page address with its key (what the QR holds): `http://192.168.1.10:8080/display?k=KEY`.
pub(crate) fn page_url(base: &str, key: &str) -> String {
    format!("{}/display?k={}", base.trim_end_matches('/'), key.trim())
}

// ------------------------------------------------------------------------------------------------- live state

#[derive(Debug, Clone, PartialEq, Eq)]
struct PaidState {
    view: PaidView,
    at: Instant,
    /// Signature of the receipt on the kassa right after the sale; any other receipt ends the "Rahmat!" screen.
    sig: u64,
}

#[derive(Debug)]
struct HubInner {
    version: u64,
    cart: CartView,
    paid: Option<PaidState>,
}

/// The live receipt the page polls. One per process ([`HUB`]); tests make their own.
#[derive(Debug)]
pub(crate) struct DisplayHub {
    enabled: AtomicBool,
    inner: Mutex<HubInner>,
}

pub(crate) static HUB: DisplayHub = DisplayHub::new();

/// JSON answer of `/display/data`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Snapshot {
    /// Changes whenever the receipt or the paid state changes.
    pub v: u64,
    /// "idle" (empty receipt), "cart" or "paid"
    pub mode: &'static str,
    pub store: String,
    pub promo: String,
    pub dark: bool,
    pub lines: Vec<DisplayLine>,
    pub hidden: usize,
    /// Number of lines on the receipt.
    pub count: usize,
    /// Formatted amounts; "" = not on this receipt (the page hides the row).
    pub subtotal: String,
    pub discount: String,
    pub bonus: String,
    pub service: String,
    pub delivery: String,
    pub total: String,
    pub paid: Option<PaidJson>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PaidJson {
    pub total: String,
    pub paid: String,
    /// "" when there is no change to give.
    pub change: String,
    pub method: String,
}

fn amount_or_blank(v: i64) -> String {
    if v > 0 {
        format_uzs(v)
    } else {
        String::new()
    }
}

impl DisplayHub {
    pub(crate) const fn new() -> Self {
        DisplayHub {
            enabled: AtomicBool::new(false),
            inner: Mutex::new(HubInner { version: 0, cart: CartView::empty(), paid: None }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HubInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// Off: the published receipt is forgotten (nothing stays in memory for the page).
    pub(crate) fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
        if !on {
            let mut g = self.lock();
            g.cart = CartView::empty();
            g.paid = None;
            g.version = g.version.wrapping_add(1);
        }
    }

    /// The receipt on the kassa now (`sig` = `AppState::active_cart_signature`). No-op while off.
    pub(crate) fn publish_cart(&self, cart: CartView, sig: u64) {
        if !self.is_enabled() {
            return;
        }
        let mut g = self.lock();
        let mut changed = false;
        if g.paid.as_ref().is_some_and(|p| p.sig != sig) {
            g.paid = None;
            changed = true;
        }
        if g.cart != cart {
            g.cart = cart;
            changed = true;
        }
        if changed {
            g.version = g.version.wrapping_add(1);
        }
    }

    /// A sale just finished; call AFTER the post-sale `refresh_cart_ui` with the signature of the receipt now on
    /// screen. No-op while off.
    pub(crate) fn publish_paid(&self, paid: PaidView, sig: u64, now: Instant) {
        if !self.is_enabled() {
            return;
        }
        let mut g = self.lock();
        g.paid = Some(PaidState { view: paid, at: now, sig });
        g.version = g.version.wrapping_add(1);
    }

    pub(crate) fn version(&self) -> u64 {
        self.lock().version
    }

    /// What the page shows at `now`.
    pub(crate) fn snapshot(&self, s: &DisplaySettings, now: Instant) -> Snapshot {
        let g = self.lock();
        let paid = g.paid.as_ref().filter(|p| now.saturating_duration_since(p.at) < PAID_SHOW);
        let mut snap = Snapshot {
            v: g.version,
            mode: "idle",
            store: s.store.clone(),
            promo: s.promo.clone(),
            dark: !s.light,
            lines: Vec::new(),
            hidden: 0,
            count: 0,
            subtotal: String::new(),
            discount: String::new(),
            bonus: String::new(),
            service: String::new(),
            delivery: String::new(),
            total: String::new(),
            paid: None,
        };
        if let Some(p) = paid {
            snap.mode = "paid";
            snap.paid = Some(PaidJson {
                total: format_uzs(p.view.total.max(0)),
                paid: amount_or_blank(p.view.paid),
                change: amount_or_blank(p.view.change),
                method: p.view.method.clone(),
            });
            return snap;
        }
        let c = &g.cart;
        if c.lines.is_empty() {
            return snap;
        }
        snap.mode = "cart";
        snap.lines = c.lines.clone();
        snap.hidden = c.hidden_lines;
        snap.count = c.lines.len() + c.hidden_lines;
        snap.subtotal = format_uzs(c.subtotal);
        snap.discount = amount_or_blank(c.discount);
        snap.bonus = amount_or_blank(c.bonus);
        snap.service = amount_or_blank(c.service);
        snap.delivery = amount_or_blank(c.delivery);
        snap.total = format_uzs(c.total);
        snap
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::products::Product;

    fn product(id: &str, price: i64, cost: i64) -> Product {
        Product {
            id: id.into(),
            name: format!("Tovar {id}"),
            barcode: format!("bc-{id}"),
            pack_barcode: None,
            category: "T".into(),
            pack_qty: 12,
            stock_qty: 777,
            min_stock_qty: 0,
            cost_price: cost,
            sale_price: price,
            pack_sale_price: Some(price * 11),
            is_marked: false,
            is_active: true,
            created_at: String::new(),
            updated_at: String::new(),
            sku: "1".into(),
            is_weighed: false,
            unit: "dona".into(),
            min_qty: 0,
            max_qty: 0,
        }
    }

    fn line(p: Product, qty: i64, pack: bool) -> CartLine {
        CartLine { list_price: Default::default(), product: p, sold_as_pack: pack, qty, marking_code: None, note: String::new(), combo: None, variant_id: None }
    }

    fn settings() -> DisplaySettings {
        DisplaySettings { enabled: true, key: "k".into(), promo: "Aksiya!".into(), light: false, store: "Baraka".into() }
    }

    fn on_hub() -> DisplayHub {
        let h = DisplayHub::new();
        h.set_enabled(true);
        h
    }

    #[test]
    fn lines_show_sale_prices_and_never_the_cost() {
        let lines = vec![line(product("a", 12_000, 9_137), 2, false), line(product("b", 5_000, 3_911), 1, true)];
        let v = cart_view(&lines, Extras { total: 79_000, ..Extras::default() });
        assert_eq!(v.subtotal, 24_000 + 55_000);
        assert_eq!(v.lines[0], DisplayLine { name: "Tovar a".into(), qty: "2".into(), price: format_uzs(12_000), total: format_uzs(24_000) });
        assert_eq!(v.lines[1].qty, "1 blok");
        assert_eq!(v.lines[1].price, format_uzs(55_000));
        let hub = on_hub();
        hub.publish_cart(v, 1);
        let snap = hub.snapshot(&settings(), Instant::now());
        let json = serde_json::to_string(&snap).expect("json");
        for leak in ["9137", "9 137", "3911", "3 911", "cost", "777", "stock", "bc-a", "profit"] {
            assert!(!json.contains(leak), "{leak} leaked: {json}");
        }
        assert_eq!(snap.mode, "cart");
        assert_eq!(snap.count, 2);
        assert_eq!(snap.total, format_uzs(79_000));
    }

    #[test]
    fn weighed_lines_show_weight_and_price_per_unit() {
        let mut p = product("w", 40_000, 30_000);
        p.is_weighed = true;
        p.unit = "kg".into();
        p.pack_qty = 1;
        let v = cart_view(&[line(p, 750, false)], Extras { total: 30_000, ..Extras::default() });
        assert_eq!(v.lines[0].total, format_uzs(30_000));
        assert!(v.lines[0].qty.contains("kg"), "{}", v.lines[0].qty);
        assert_eq!(v.lines[0].price, format!("{}/kg", format_uzs(40_000)));
    }

    #[test]
    fn discount_bonus_service_and_delivery_lines() {
        let lines = vec![line(product("a", 100_000, 1), 1, false)];
        let x = Extras { discount: 5_000, bonus: 2_000, service: 9_300, delivery: 15_000, total: 117_300 };
        let hub = on_hub();
        hub.publish_cart(cart_view(&lines, x), 1);
        let s = hub.snapshot(&settings(), Instant::now());
        assert_eq!(
            (s.subtotal.as_str(), s.discount.as_str(), s.bonus.as_str(), s.service.as_str(), s.delivery.as_str(), s.total.as_str()),
            (
                format_uzs(100_000).as_str(),
                format_uzs(5_000).as_str(),
                format_uzs(2_000).as_str(),
                format_uzs(9_300).as_str(),
                format_uzs(15_000).as_str(),
                format_uzs(117_300).as_str()
            )
        );
        // a plain shop receipt: the extra rows are blank (hidden on the page)
        hub.publish_cart(cart_view(&lines, Extras { total: 100_000, ..Extras::default() }), 1);
        let s = hub.snapshot(&settings(), Instant::now());
        assert_eq!((s.discount.as_str(), s.bonus.as_str(), s.service.as_str(), s.delivery.as_str()), ("", "", "", ""));
    }

    #[test]
    fn idle_screen_carries_shop_name_promo_and_theme() {
        let hub = on_hub();
        let mut st = settings();
        let s = hub.snapshot(&st, Instant::now());
        assert_eq!((s.mode, s.store.as_str(), s.promo.as_str(), s.dark), ("idle", "Baraka", "Aksiya!", true));
        assert!(s.lines.is_empty() && s.total.is_empty() && s.paid.is_none());
        st.light = true;
        assert!(!hub.snapshot(&st, Instant::now()).dark);
        // an emptied receipt goes back to idle
        hub.publish_cart(cart_view(&[line(product("a", 1_000, 1), 1, false)], Extras { total: 1_000, ..Extras::default() }), 1);
        assert_eq!(hub.snapshot(&st, Instant::now()).mode, "cart");
        hub.publish_cart(cart_view(&[], Extras::default()), 2);
        assert_eq!(hub.snapshot(&st, Instant::now()).mode, "idle");
    }

    #[test]
    fn paid_screen_shows_change_for_ten_seconds_or_until_the_next_scan() {
        let hub = on_hub();
        let t0 = Instant::now();
        hub.publish_cart(CartView::empty(), 7);
        hub.publish_paid(PaidView { total: 47_000, paid: 50_000, change: 3_000, method: "Naqd".into() }, 7, t0);
        let s = hub.snapshot(&settings(), t0 + Duration::from_secs(3));
        assert_eq!(s.mode, "paid");
        assert_eq!(
            s.paid,
            Some(PaidJson { total: format_uzs(47_000), paid: format_uzs(50_000), change: format_uzs(3_000), method: "Naqd".into() })
        );
        assert!(s.lines.is_empty());
        // same receipt re-rendered (e.g. the discount field cleared): still "Rahmat!"
        hub.publish_cart(CartView::empty(), 7);
        assert_eq!(hub.snapshot(&settings(), t0 + Duration::from_secs(5)).mode, "paid");
        // after 10 s: idle
        assert_eq!(hub.snapshot(&settings(), t0 + PAID_SHOW).mode, "idle");
        // the next customer's scan ends it at once
        hub.publish_paid(PaidView { total: 10_000, paid: 0, change: 0, method: "Karta".into() }, 7, t0);
        let s = hub.snapshot(&settings(), t0);
        assert_eq!(s.paid.as_ref().map(|p| p.change.as_str()), Some(""), "no change: blank");
        let v = hub.version();
        hub.publish_cart(cart_view(&[line(product("a", 1_000, 1), 1, false)], Extras { total: 1_000, ..Extras::default() }), 8);
        assert!(hub.version() > v);
        assert_eq!(hub.snapshot(&settings(), t0 + Duration::from_secs(1)).mode, "cart");
    }

    #[test]
    fn version_moves_only_on_real_changes_and_off_publishes_nothing() {
        let hub = DisplayHub::new();
        let view = cart_view(&[line(product("a", 1_000, 1), 1, false)], Extras { total: 1_000, ..Extras::default() });
        hub.publish_cart(view.clone(), 1);
        hub.publish_paid(PaidView::default(), 1, Instant::now());
        assert_eq!(hub.snapshot(&settings(), Instant::now()).mode, "idle", "off: nothing published");
        hub.set_enabled(true);
        hub.publish_cart(view.clone(), 1);
        let v = hub.version();
        hub.publish_cart(view.clone(), 1);
        assert_eq!(hub.version(), v, "same receipt: same version");
        hub.set_enabled(false);
        hub.set_enabled(true);
        assert_eq!(hub.snapshot(&settings(), Instant::now()).mode, "idle", "turning off forgets the receipt");
    }

    #[test]
    fn huge_receipts_send_only_the_newest_lines() {
        let lines: Vec<CartLine> = (0..MAX_LINES + 5).map(|i| line(product(&format!("p{i}"), 1_000, 1), 1, false)).collect();
        let v = cart_view(&lines, Extras::default());
        assert_eq!((v.lines.len(), v.hidden_lines), (MAX_LINES, 5));
        assert_eq!(v.lines[0].name, "Tovar p5");
        assert_eq!(v.subtotal, 1_000 * (MAX_LINES as i64 + 5), "the total still counts every line");
    }

    #[test]
    fn settings_key_promo_and_labels() {
        let db = Database::open_in_memory().expect("db");
        let s = DisplaySettings::load(&db).expect("load");
        assert_eq!((s.enabled, s.key.as_str(), s.light, s.store.as_str()), (false, "", false, "Bari Biz!"), "off by default");
        assert!(!is_enabled_in_db(&db));
        let k1 = display_key(&db).expect("key");
        assert_eq!(k1.len(), KEY_CHARS);
        assert_eq!(display_key(&db).expect("key"), k1, "stable");
        let k2 = regenerate_key(&db).expect("regen");
        assert_ne!(k1, k2);
        set_enabled_in_db(&db, true).expect("on");
        set_light_in_db(&db, true).expect("light");
        assert_eq!(save_promo(&db, "  Yangi\n  aksiya:\t -10%  ").expect("promo"), "Yangi aksiya: -10%");
        let s = DisplaySettings::load(&db).expect("load");
        assert_eq!((s.enabled, s.key, s.light, s.promo.as_str()), (true, k2, true, "Yangi aksiya: -10%"));
        assert_eq!(clean_promo(&"x".repeat(500)).chars().count(), MAX_PROMO_CHARS);
        assert_eq!(page_url("http://10.0.0.2:8080/", " abc "), "http://10.0.0.2:8080/display?k=abc");
        assert_eq!(method_label(50_000, 0, 0), "Naqd");
        assert_eq!(method_label(0, 50_000, 0), "Karta");
        assert_eq!(method_label(10, 50_000, 0), "Aralash");
        assert_eq!(method_label(0, 0, 5), "Nasiya");
        assert_eq!(method_label(1, 0, 5), "Aralash");
    }
}
