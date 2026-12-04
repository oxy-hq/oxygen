//! A copy of `oxy_config::duckdb_s3::escape_string`, the single-quote escape
//! the rollup `FROM` clause is written with.
//!
//! **Change the original, then copy it here.** It is pure and one line, and
//! this crate takes no workspace crate but `oxy-airlayer-compat` (domain R6
//! part 2): a kernel home would mean a new edge for one line, and the airlayer
//! shim is not a place for a SQL helper that names nothing of airlayer. When
//! V3 folds this crate into compat, the copy goes with it.
//! `oxy_workspace_runtime::preagg_context`'s `escape_copy_tests`, which sees
//! both crates, fails unless the function below is the original's, byte for
//! byte, and the two answer alike.

pub fn escape_string(s: &str) -> String {
    s.replace('\'', "''")
}
