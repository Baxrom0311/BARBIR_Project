//! Cafe / fast-food mode (v2). Everything here is inert for shops (`business_type == "shop"`, the default):
//! the tables exist but stay empty, `products.track_stock` defaults to 1 and sales without `cafe` meta are
//! unchanged byte for byte. Contract: `docs/superpowers/specs/2026-12-26-cafe-fastfood-v2-design.md`.
// The UI wiring lands in a separate branch; until then some of the API has no caller.
#![allow(dead_code)]

pub mod analytics;
pub mod combos;
pub mod config_sync;
pub mod delivery;
pub mod features;
pub mod kitchen;
pub mod loyalty;
pub mod menu;
pub mod modifiers;
pub mod mxik;
pub mod open_orders;
pub mod orders;
pub mod prep;
pub mod qr_call;
pub mod qr_menu;
pub mod recipes;
pub mod schema;
pub mod stations;
pub mod stop_list;
pub mod table_split;
pub mod waiter;

#[allow(unused_imports)]
pub use features::CafeFeatures;
#[allow(unused_imports)]
pub use menu::{CafeMenuItemInput, CafeMenuTile};
#[allow(unused_imports)]
pub use orders::{insert_order_tx, order_type_label, service_charge_label, CafeLineMeta, CafeOrderLine, CafeOrderMeta, CafeOrderRecord};

#[cfg(test)]
mod tests;
