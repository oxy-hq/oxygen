//! Airdynamic's adapters, mounted by `oxy-server`. [`control`] implements the engine's
//! control-plane ports over Oxy's Postgres: the run ledger and its lease, the compiled
//! definitions, the model registry, effects and the clock. None of them stores an org fact
//! (no entity key, no measured value); those live in the workspace's Airhouse, where
//! [`store`] implements the engine's `AirhouseStore`, schema `oxy_airdynamic`.

#![recursion_limit = "256"]

pub mod control;
pub mod store;

pub use control::{
    LEASE_SECS, PostgresDefinitionStore, PostgresEffectSink, PostgresModelRegistry,
    PostgresRunLedger, SystemClock,
};
pub use store::{AirhouseSql, LiveAirhouse, LiveAirhouseStore, StoreError};
