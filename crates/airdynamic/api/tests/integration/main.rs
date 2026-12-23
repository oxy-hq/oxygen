//! The `oxy-api-airdynamic` integration group: one binary, modules inside (see the repo
//! `CLAUDE.md`). Each database-backed test gets a fresh database of its own, so this binary
//! sits in nextest's `db-per-test` group (`.config/nextest.toml`).

mod control;
mod duckdb_airhouse;
mod module;
mod pilot;
mod probed;
mod record_task;
mod routes;
mod schedule;
mod score_run;
mod semantic;
mod store;
mod store_live;
