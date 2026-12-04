//! The process's local-directory DuckDB pool (`pool`) and the checkouts over
//! it (`checkout`): the one implementation behind the [`crate::LocalDuckDb`]
//! port, which `oxy-server`'s `OxyLocalDuckDb` wraps, and the pool simulation
//! runs (`oxy-api-experiment`) check their datasets out of.
//!
//! Moved here from `oxy::connector` in domain S7-4b (decision 1 of the S7
//! sizing), beside the port, because simulation datasets are a live caller.
//! It must stay the one pool in the process: two independent DuckDB handles
//! over the same files are how the concurrent-init crashes happened. Still the
//! data plane for Sentry (`agentic_connector` is a data-plane prefix, as
//! `oxy::connector` was); `oxy-telemetry`'s S7-4b pins say so.

mod checkout;
mod constants;
pub use checkout::{checkout_local_connection, release_local_connection};
mod pool;
mod utils;
