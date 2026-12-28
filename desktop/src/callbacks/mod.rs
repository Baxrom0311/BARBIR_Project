//! All UI callback registrations, grouped by feature.
pub(crate) mod assistant;
mod auth;
pub(crate) mod biz_modules;
mod cart;
pub(crate) mod cafe;
mod cafe_analytics;
pub(crate) mod cafe_menu_admin;
pub(crate) mod cafe_combos;
pub(crate) mod cafe_delivery;
pub(crate) mod cafe_loyalty;
pub(crate) mod cafe_modifiers;
pub(crate) mod cafe_stop;
pub(crate) mod cafe_qr_call;
mod cafe_qr_menu;
pub(crate) mod cafe_screens;
mod cafe_recipes;
mod cafe_stations;
pub(crate) mod cafe_tables;
mod checkout;
pub(crate) mod clothing;
mod customer_display;
mod devices;
mod keyboard;
mod license;
mod nasiya;
mod onboarding;
pub(crate) mod shift;
pub(crate) mod shift_screens;
pub(crate) mod staffmgmt;
#[cfg(test)]
mod flow_tests;
mod cashop;
pub(crate) mod tags;
#[cfg(test)]
mod tags_tests;
pub(crate) mod receipt_cfg;
pub(crate) mod ombor;
pub(crate) mod kirim;
mod suppliers;
mod system;
mod updates;
pub(crate) mod writeoff;
pub(crate) mod wholesale;

use crate::*;

/// Wires every Slint callback to its handler.
pub(crate) fn register_all(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    auth::register(ui, state);
    cart::register(ui, state);
    cafe::register(ui, state);
    biz_modules::register(ui, state);
    cafe_analytics::register(ui, state);
    cafe_menu_admin::register(ui, state);
    cafe_modifiers::register(ui, state);
    cafe_stop::register(ui, state);
    cafe_combos::register(ui, state);
    cafe_loyalty::register(ui, state);
    cafe_delivery::register(ui, state);
    wholesale::register(ui, state);
    cafe_qr_call::register(ui, state);
    cafe_qr_menu::register(ui, state);
    cafe_recipes::register(ui, state);
    cafe_stations::register(ui, state);
    cafe_screens::register(ui, state);
    cafe_tables::register(ui, state);
    checkout::register(ui, state);
    clothing::register(ui, state);
    customer_display::register(ui, state);
    devices::register(ui, state);
    keyboard::register(ui, state);
    license::register(ui, state);
    nasiya::register(ui, state);
    onboarding::register(ui, state);
    shift::register(ui, state);
    shift_screens::register(ui, state);
    staffmgmt::register(ui, state);
    cashop::register(ui, state);
    tags::register(ui, state);
    tags::register_journal(ui, state);
    tags::register_quick(ui, state);
    assistant::register(ui, state);
    receipt_cfg::register(ui, state);
    ombor::register(ui, state);
    kirim::register(ui, state);
    suppliers::register(ui, state);
    system::register(ui, state);
    updates::register(ui, state);
    writeoff::register(ui, state);
}

pub(crate) use license::refresh_ui as license_refresh_ui;
