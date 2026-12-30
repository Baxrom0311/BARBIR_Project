//! Live refresh of the kassa after pulled changes. The sync worker applies other devices' events (web panel, phone,
//! other kassas) on its own thread; without a signal the receipt settings, the quick product panel, the `Modules`
//! global and the cafe state would only show them after a restart. The worker collects what a pull changed
//! ([`RemoteChanges`]) and calls [`signal`] AFTER the database transaction committed; the UI thread then refreshes
//! just the affected views, once per burst ([`Coalescer`]: any number of signals before the UI runs = one refresh).
//!
//! Product lists and KPIs keep their own path (`SyncState::catalog_revision`, polled by the 250 ms status timer with
//! a minimum gap and the open-cart drift check); the worker bumps it whenever [`RemoteChanges::PRODUCTS`] is set.
#![allow(unused_imports)]
use crate::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// What a pull changed, as a small bit set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RemoteChanges(u32);

impl RemoteChanges {
    pub const NONE: Self = Self(0);
    /// Products, stock, variants or prices (product lists, the quick panel's names / prices).
    pub const PRODUCTS: Self = Self(1);
    /// Shop-wide `shop_settings` (store name, receipt address / tagline / footer).
    pub const SETTINGS: Self = Self(1 << 1);
    /// The quick product layout (`quick_products`).
    pub const QUICK: Self = Self(1 << 2);
    /// Business type / modules (`business_modules`): the `Modules` global.
    pub const MODULES: Self = Self(1 << 3);
    /// Cafe features or the cafe configuration (menu, stations): `CafeState`, menu and cart totals.
    pub const CAFE: Self = Self(1 << 4);
    /// Everything (a restore snapshot import).
    pub const ALL: Self = Self(0b1_1111);

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub fn add(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl std::ops::BitOr for RemoteChanges {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

/// What an APPLIED pulled event changed (`catalog_changed` as reported by the apply step).
pub fn changes_for(event_type: &str, catalog_changed: bool) -> RemoteChanges {
    let by_type = match event_type {
        "shop_settings" => RemoteChanges::SETTINGS,
        "quick_products" => RemoteChanges::QUICK,
        "business_modules" => RemoteChanges::MODULES,
        // the effective modules depend on the cafe profile too
        "cafe_features" => RemoteChanges::CAFE | RemoteChanges::MODULES,
        "cafe_config" => RemoteChanges::CAFE,
        "product_upsert" | "product_variant_upsert" | "price_list_upsert" | "product_price_upsert"
        | "customer_price_list" => RemoteChanges::PRODUCTS,
        _ => RemoteChanges::NONE,
    };
    if catalog_changed {
        by_type | RemoteChanges::PRODUCTS
    } else {
        by_type
    }
}

/// Pending changes plus "a UI drain is already queued". Lock-free; safe from any thread.
pub struct Coalescer {
    pending: AtomicU32,
    scheduled: AtomicBool,
}

impl Coalescer {
    pub const fn new() -> Self {
        Self { pending: AtomicU32::new(0), scheduled: AtomicBool::new(false) }
    }

    /// Adds `c`; `true` when the caller must queue a drain (none is queued yet). Empty changes never schedule.
    pub fn add(&self, c: RemoteChanges) -> bool {
        if c.is_empty() {
            return false;
        }
        self.pending.fetch_or(c.0, Ordering::AcqRel);
        !self.scheduled.swap(true, Ordering::AcqRel)
    }

    /// The drain takes everything pending; a later [`Self::add`] queues a new drain.
    pub fn take(&self) -> RemoteChanges {
        self.scheduled.store(false, Ordering::Release);
        RemoteChanges(self.pending.swap(0, Ordering::AcqRel))
    }

    /// Queuing the drain failed (no event loop yet): the next add or [`Self::kick`] tries again.
    pub fn unschedule(&self) {
        self.scheduled.store(false, Ordering::Release);
    }

    /// Puts changes back without queuing a drain (the UI is not ready to take them yet).
    pub fn park(&self, c: RemoteChanges) {
        self.pending.fetch_or(c.0, Ordering::AcqRel);
    }

    /// `true` when parked changes need a drain and none is queued (the caller queues it).
    pub fn kick(&self) -> bool {
        self.pending.load(Ordering::Acquire) != 0 && !self.scheduled.swap(true, Ordering::AcqRel)
    }
}

impl Default for Coalescer {
    fn default() -> Self {
        Self::new()
    }
}

static PENDING: Coalescer = Coalescer::new();

thread_local! {
    /// Set on the UI thread by [`install`]; the drain runs on that thread (slint event loop).
    static UI: RefCell<Option<(slint::Weak<MainWindow>, Rc<RefCell<AppState>>)>> = const { RefCell::new(None) };
}

/// Tells the UI that pulled data changed. Call only after the transaction committed. Never blocks, never panics.
pub fn signal(changes: RemoteChanges) {
    if PENDING.add(changes) {
        schedule();
    }
}

fn schedule() {
    if slint::invoke_from_event_loop(drain_on_ui).is_err() {
        PENDING.unschedule();
    }
}

/// Registers the window and state on the UI thread (before `ui.run()`); changes signalled earlier are drained.
pub(crate) fn install(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    UI.with(|h| *h.borrow_mut() = Some((ui.as_weak(), Rc::clone(state))));
    if PENDING.kick() {
        schedule();
    }
}

fn drain_on_ui() {
    let changes = PENDING.take();
    if changes.is_empty() {
        return;
    }
    enum Drain {
        Done,
        NotInstalled,
        Busy,
    }
    let result = UI.with(|h| {
        let h = h.borrow();
        let Some((weak, state)) = h.as_ref() else { return Drain::NotInstalled };
        let Some(ui) = weak.upgrade() else { return Drain::Done }; // window gone: nothing to refresh
        let Ok(mut st) = state.try_borrow_mut() else { return Drain::Busy };
        apply_to_ui(&ui, &mut st, changes);
        Drain::Done
    });
    match result {
        Drain::Done => {}
        // install() drains the parked changes
        Drain::NotInstalled => PENDING.park(changes),
        // a callback holds the state right now: try again on the next event loop turn
        Drain::Busy => signal(changes),
    }
}

/// Refreshes the views `changes` touch. Runs on the UI thread.
pub(crate) fn apply_to_ui(ui: &MainWindow, st: &mut AppState, changes: RemoteChanges) {
    if changes.contains(RemoteChanges::SETTINGS) {
        apply_synced_settings(ui, &st.db);
    }
    if changes.intersects(RemoteChanges::QUICK | RemoteChanges::PRODUCTS) {
        crate::callbacks::tags::refresh_quick_ui(ui, st);
    }
    if changes.contains(RemoteChanges::CAFE) {
        crate::callbacks::cafe::reapply_features(ui, st);
    }
    if changes.intersects(RemoteChanges::MODULES | RemoteChanges::CAFE) {
        crate::callbacks::biz_modules::apply_to_ui(ui, &st.db);
    }
}

/// The synced shop settings into the Sozlamalar fields (the receipt itself reads them from the database each time).
fn apply_synced_settings(ui: &MainWindow, db: &Database) {
    let cfg = crate::hardware::receipt_config::ReceiptConfig::load(db);
    let g = ui.global::<ReceiptCfg>();
    g.set_footer(cfg.footer.into());
    g.set_address(cfg.address.into());
    g.set_tagline(cfg.tagline.into());
    ui.set_set_store_name(db.get_setting("store_name").ok().flatten().unwrap_or_else(|| "Bari Biz!".into()).into());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_pulled_kind_names_the_views_it_touches() {
        assert_eq!(changes_for("shop_settings", false), RemoteChanges::SETTINGS);
        assert_eq!(changes_for("quick_products", false), RemoteChanges::QUICK);
        assert_eq!(changes_for("business_modules", false), RemoteChanges::MODULES);
        let cafe = changes_for("cafe_features", false);
        assert!(cafe.contains(RemoteChanges::CAFE) && cafe.contains(RemoteChanges::MODULES));
        assert_eq!(changes_for("cafe_config", false), RemoteChanges::CAFE);
        assert_eq!(changes_for("product_upsert", false), RemoteChanges::PRODUCTS);
        assert_eq!(changes_for("product_variant_upsert", false), RemoteChanges::PRODUCTS);
        assert_eq!(changes_for("product_price_upsert", false), RemoteChanges::PRODUCTS);
        // stock moves only count when the apply step says the catalog changed
        assert_eq!(changes_for("sale", false), RemoteChanges::NONE);
        assert_eq!(changes_for("sale", true), RemoteChanges::PRODUCTS);
        assert_eq!(changes_for("stock_intake", true), RemoteChanges::PRODUCTS);
        assert_eq!(changes_for("shift_close", false), RemoteChanges::NONE);
        assert_eq!(changes_for("customer_debt_tx", false), RemoteChanges::NONE);
    }

    #[test]
    fn bit_set_operations() {
        let mut c = RemoteChanges::NONE;
        assert!(c.is_empty());
        c.add(RemoteChanges::SETTINGS);
        c.add(RemoteChanges::QUICK);
        assert!(c.contains(RemoteChanges::SETTINGS) && c.contains(RemoteChanges::QUICK));
        assert!(!c.contains(RemoteChanges::SETTINGS | RemoteChanges::CAFE));
        assert!(c.intersects(RemoteChanges::SETTINGS | RemoteChanges::CAFE));
        assert!(!c.intersects(RemoteChanges::PRODUCTS));
        for one in [RemoteChanges::PRODUCTS, RemoteChanges::SETTINGS, RemoteChanges::QUICK, RemoteChanges::MODULES, RemoteChanges::CAFE] {
            assert!(RemoteChanges::ALL.contains(one));
        }
    }

    #[test]
    fn a_burst_of_signals_queues_one_drain_with_everything() {
        let q = Coalescer::new();
        assert!(!q.add(RemoteChanges::NONE), "nothing changed: no drain");
        assert!(q.add(RemoteChanges::SETTINGS), "first change queues a drain");
        assert!(!q.add(RemoteChanges::QUICK), "already queued");
        assert!(!q.add(RemoteChanges::SETTINGS));
        assert!(!q.add(RemoteChanges::CAFE));
        assert_eq!(q.take(), RemoteChanges::SETTINGS | RemoteChanges::QUICK | RemoteChanges::CAFE);
        assert_eq!(q.take(), RemoteChanges::NONE, "drained once");
        assert!(q.add(RemoteChanges::PRODUCTS), "after the drain the next change queues again");
        assert_eq!(q.take(), RemoteChanges::PRODUCTS);
    }

    #[test]
    fn a_change_during_the_drain_is_never_lost() {
        let q = Coalescer::new();
        assert!(q.add(RemoteChanges::SETTINGS));
        let first = q.take();
        assert_eq!(first, RemoteChanges::SETTINGS);
        // arrives while the UI is refreshing: a new drain is queued for it
        assert!(q.add(RemoteChanges::MODULES));
        assert_eq!(q.take(), RemoteChanges::MODULES);
    }

    #[test]
    fn failed_scheduling_and_parked_changes_are_retried() {
        let q = Coalescer::new();
        assert!(q.add(RemoteChanges::QUICK));
        q.unschedule(); // no event loop yet
        assert!(q.add(RemoteChanges::SETTINGS), "the next change tries to queue again");
        let c = q.take();
        q.park(c); // the UI was not installed yet
        assert!(q.kick(), "install() queues a drain for the parked changes");
        assert!(!q.kick(), "only once");
        assert_eq!(q.take(), RemoteChanges::QUICK | RemoteChanges::SETTINGS);
        assert!(!q.kick(), "nothing parked");
    }
}
