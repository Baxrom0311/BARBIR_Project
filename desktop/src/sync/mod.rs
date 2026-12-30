pub mod account;
pub mod devices;
pub mod local_http;
pub mod presence;
pub mod remote_refresh;
pub mod telemetry;
pub mod worker;
pub mod bootstrap;

/// Live end-to-end tests against a running Go server (CI job `e2e`; `cargo test --features e2e`).
#[cfg(all(test, feature = "e2e"))]
mod e2e_tests;
