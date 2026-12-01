//! SQL-literal formatting helpers for the simple-query INSERT path.
//!
//! The functions are the kernel's (`oxy_shared::ducklake_sql`, domain phase
//! wave D), so a domain that writes DuckLake SQL without this crate uses the
//! same ones; they are re-exported here for this crate's callers.

pub use oxy_shared::ducklake_sql::{
    sql_i32, sql_opt_f32, sql_opt_i32, sql_opt_i64, sql_opt_str, sql_opt_ts, sql_str, sql_ts,
};
