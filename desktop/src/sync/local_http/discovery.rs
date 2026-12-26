//! UDP discovery reply (never contains the sync token).
#![allow(unused_imports)]
use super::*;

/// UDP discovery answer: port + store name only. SECURITY: never contains the sync token.
pub(crate) fn discovery_reply(store: &str, port: u16) -> String {
    serde_json::json!({
        "service": "baribiz-pos",
        "port": port,
        "store": store,
        "version": env!("CARGO_PKG_VERSION"),
    })
    .to_string()
}
