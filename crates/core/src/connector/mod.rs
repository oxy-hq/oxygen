//! What is left of `oxy`'s warehouse connector: the process's DuckDB pool
//! (`duckdb_pool`) and the checkouts over it, which the local DuckDB port
//! (`oxy-server`'s `OxyLocalDuckDb`) and simulation runs (`oxy-api-experiment`)
//! reach.
//!
//! The legacy `Connector` (DuckDB, ConnectorX/BigQuery, ClickHouse,
//! Snowflake, MotherDuck and DOMO engines), the airhouse_managed refusal and
//! the `ManagedConnectionResolver` hook were deleted in domain S7 (F8): their
//! last callers, the schema inspector and the sync loader, connect through the
//! workspace SQL port now. The pool moves to `agentic-connector` next.

mod constants;
mod duckdb;
pub use duckdb::{checkout_local_connection, release_local_connection};
mod duckdb_pool;
mod utils;
