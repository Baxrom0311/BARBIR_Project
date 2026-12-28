//! "Biznes turi va modullar" (docs/design/business-types.md): the `Modules` Slint global (effective modules, the
//! screens and buttons read it) and the general-module draft of the settings window (`cafe_setup.slint`, opened
//! from Ombor > Sozlamalar). The cafe switches of the same window stay in `callbacks/cafe.rs`; SAQLASH saves both.
use crate::cafe::CafeFeatures;
use crate::modules::{self, BusinessModules, ModuleKind, MODULES};
use crate::*;

thread_local! {
    static DRAFT: RefCell<Option<BusinessModules>> = RefCell::new(None);
    /// (profile version, cafe features version) last applied to the UI.
    static APPLIED: std::cell::Cell<(u64, u64)> = std::cell::Cell::new((0, 0));
}

/// Uzbek title of a business type ("Oziq-ovqat", "Kafe" ...).
pub(crate) fn type_title(code: &str) -> &'static str {
    modules::BUSINESS_TYPES.iter().find(|(c, _, _)| *c == code).map(|(_, t, _)| *t).unwrap_or("Oziq-ovqat")
}

/// Writes the effective modules into the `Modules` global.
pub(crate) fn apply_to_ui(ui: &MainWindow, db: &Database) {
    let cafe = crate::callbacks::cafe::features(db);
    let profile = BusinessModules::load(db);
    let on = modules::effective(profile.as_ref(), &cafe);
    let g = ui.global::<Modules>();
    g.set_pack_units(on.contains("pack_units"));
    g.set_weighed(on.contains("weighed"));
    g.set_marking(on.contains("marking"));
    g.set_nasiya(on.contains("nasiya"));
    g.set_suppliers_debt(on.contains("suppliers_debt"));
    g.set_reorder(on.contains("reorder"));
    g.set_price_tags(on.contains("price_tags"));
    g.set_expiry(on.contains("expiry"));
    g.set_variants(on.contains("variants"));
    g.set_exchange(on.contains("exchange"));
    g.set_seasonal_discounts(on.contains("seasonal_discounts"));
    g.set_tables(on.contains("tables"));
    g.set_kitchen(on.contains("kitchen"));
    g.set_modifiers(on.contains("modifiers"));
    g.set_recipes(on.contains("recipes"));
    g.set_waiter(on.contains("waiter"));
    g.set_delivery(on.contains("delivery"));
    g.set_wholesale(on.contains("wholesale"));
    g.set_business_type(modules::resolve_type(profile.as_ref(), &cafe).into());
    crate::db::discounts::reload_cache(db);
    // Delivery outside cafe mode (building materials) and the wholesale price lists follow the module switches.
    crate::callbacks::cafe_delivery::apply_state(ui, db);
    crate::callbacks::wholesale::apply_state(ui, db);
    APPLIED.with(|a| a.set((BusinessModules::version(), CafeFeatures::version())));
}

/// 250 ms status timer: re-applies the global when the profile (pulled or saved) or the cafe features changed.
pub(crate) fn on_timer_tick(ui: &MainWindow, st: &AppState) {
    // Mavsumiy chegirma: a rule saved here or pulled from another kassa reaches the cart totals.
    if crate::db::discounts::refresh_cache_if_stale(&st.db) {
        refresh_cart_ui(ui, st);
    }
    // Almashtirish bar: the difference follows the cart.
    crate::callbacks::clothing::refresh_exchange_bar(ui, st);
    let now = (BusinessModules::version(), CafeFeatures::version());
    if APPLIED.with(|a| a.get()) == now {
        return;
    }
    apply_to_ui(ui, &st.db);
}

fn render_draft(ui: &MainWindow, d: &BusinessModules) {
    let defaults = modules::default_modules(&d.business_type);
    // In cafe / fast-food the delivery switch lives in the cafe list (CafeFeatures), so its general row is hidden.
    let cafe_type = matches!(d.business_type.as_str(), "cafe" | "fastfood");
    let rows: Vec<BizModuleRow> = MODULES
        .iter()
        .filter(|m| m.kind != ModuleKind::Cafe && !(cafe_type && modules::cafe_aliased(m.code)))
        .map(|m| BizModuleRow {
            key: m.code.into(),
            title: m.title.into(),
            detail: m.detail.into(),
            on: d.general_on(m.code),
            soon: m.kind == ModuleKind::Soon,
            recommended: defaults.contains(&m.code),
        })
        .collect();
    let g = ui.global::<Modules>();
    g.set_draft_type(d.business_type.clone().into());
    g.set_rows(ModelRc::new(VecModel::from(rows)));
}

/// Loads the draft when the settings window opens. Nothing stored yet: the current state (every built module on)
/// so SAQLASH changes nothing the owner did not touch. The type follows what the kassa runs (cafe profile).
pub(crate) fn load_draft(ui: &MainWindow, db: &Database) {
    let cafe = CafeFeatures::load(db);
    let stored = BusinessModules::load(db);
    let mut d = stored.clone().unwrap_or_else(|| BusinessModules::legacy_draft(&cafe));
    d.business_type = modules::resolve_type(stored.as_ref(), &cafe);
    render_draft(ui, &d);
    DRAFT.with(|cell| *cell.borrow_mut() = Some(d));
}

/// Checks the draft before anything is saved (Uzbek message).
pub(crate) fn validate_draft() -> Result<(), String> {
    match DRAFT.with(|cell| cell.borrow().clone()) {
        Some(d) => d.validated().map(|_| ()),
        None => Ok(()),
    }
}

/// Saves the draft (SAQLASH of the settings window) and refreshes the global. No draft loaded = nothing to save.
/// The type is aligned with the cafe profile just saved: cafe / fast-food there wins, and a non-cafe profile never
/// keeps a cafe type.
pub(crate) fn save_draft(ui: &MainWindow, db: &Database) -> Result<(), String> {
    let Some(mut d) = DRAFT.with(|cell| cell.borrow().clone()) else { return Ok(()) };
    let cafe = CafeFeatures::load(db);
    d.business_type = modules::resolve_type(Some(&d), &cafe);
    d.save(db)?;
    apply_to_ui(ui, db);
    Ok(())
}

fn set_status(ui: &MainWindow, msg: &str, is_error: bool) {
    let g = ui.global::<CafeState>();
    g.set_setup_status_error(is_error);
    g.set_setup_status(msg.into());
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    if let Ok(st) = state.try_borrow() {
        apply_to_ui(ui, &st.db);
    }

    {
        let ui_weak = ui.as_weak();
        ui.global::<Modules>().on_choose_type(move |kind| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let kind = modules::normalize_type(kind.as_str());
            if !modules::known_type(&kind) {
                return;
            }
            let current = DRAFT.with(|cell| cell.borrow().clone());
            // Same type again: the owner's switches stay. A new type starts from its recommended set.
            let d = match current {
                Some(d) if d.business_type == kind => d,
                _ => BusinessModules { business_type: kind, ..BusinessModules::default() },
            };
            render_draft(&ui, &d);
            DRAFT.with(|cell| *cell.borrow_mut() = Some(d));
            set_status(&ui, "", false);
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.global::<Modules>().on_toggle(move |key| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Some(def) = modules::module_def(key.as_str()) else { return };
            if def.kind == ModuleKind::Soon {
                set_status(&ui, &format!("\"{}\" moduli tez orada qo'shiladi", def.title), true);
                return;
            }
            if def.kind != ModuleKind::General {
                return; // cafe modules are switched in the cafe list (CafeState.toggle-module)
            }
            let Some(mut d) = DRAFT.with(|cell| cell.borrow().clone()) else { return };
            let next = !d.general_on(def.code);
            d.modules.insert(def.code.to_string(), next);
            render_draft(&ui, &d);
            DRAFT.with(|cell| *cell.borrow_mut() = Some(d));
            set_status(&ui, "", false);
        });
    }
}
