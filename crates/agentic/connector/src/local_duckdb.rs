//! The process's local-directory DuckDB pool, as a port (depth G5b, wave G).
//!
//! A `config.yml` DuckDB database in `Local` mode (a directory of CSV/Parquet
//! files) is served from one process-wide pool, so the files are loaded once
//! and every later checkout is a cheap clone of the same database. The pool is
//! this crate's (`local_duckdb_pool::checkout_local_connection`, out of
//! `oxy::connector` in domain S7-4b), and it must stay the
//! one pool in the process: two independent DuckDB handles over the same files
//! are how the concurrent-init crashes happened. `oxy-workspace-runtime`, which
//! translates those databases, no longer depends on `oxy`, so it reaches the
//! pool through this port.
//!
//! The port lives here, not in the workspace runtime, because `AppState`
//! (`oxy-surface-core`) holds it for the surfaces that build a connector without a
//! `RuntimeHost`, and `oxy-surface-core` cannot name the workspace runtime; both
//! already depend on this crate. It names only [`DatabaseConnector`], so it
//! needs no backend feature. The one production implementation is
//! `oxy-server`'s (`crates/server/src/workspace_ports.rs`); it is a required
//! value of every holder, never an `Option` or a default.

use std::sync::Arc;

use oxy_shared::errors::OxyError;

use crate::DatabaseConnector;

/// Checks out a connector over a local DuckDB directory from the process's
/// pool. Holders take it as `&'static dyn LocalDuckDb`: the pool is the
/// process's, and a `'static` reference keeps the connect policies that carry
/// it `Copy`.
pub trait LocalDuckDb: Send + Sync {
    /// A connector over `file_search_path`'s files, from the pool. **Blocking**
    /// (the first checkout for a directory loads its files): call it from
    /// `spawn_blocking`.
    fn checkout_local_connection(
        &self,
        file_search_path: &str,
    ) -> Result<Arc<dyn DatabaseConnector>, OxyError>;
}
