//! SeaORM entities for Airdynamic's control-plane tables.
//!
//! Postgres holds identity, pointers, the run ledger and counts only. No entity
//! key and no measured value is ever stored here: those live in the workspace's
//! Airhouse. `airdynamic_definitions` is the one table the central migrator
//! creates, and its entity lives with the other compiled definitions in `entity`.

pub mod builds;
pub mod check_summaries;
pub mod effect_keys;
pub mod environments;
pub mod models;
pub mod schedules;
pub mod watermarks;
