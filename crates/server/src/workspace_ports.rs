//! The two workspace ports the composition root wires (depth G5b, wave G):
//! what opens a workspace, and the process's local-directory DuckDB pool.
//! `AppState`, `TaskDeps` and every `RuntimeHost` carry both as required
//! values; this module is their one production implementation.
//!
//! Test crates `#[path]`-include this file (as they include
//! `test-utils/harness/no_compiles.rs`), so the hosts and states a test builds
//! carry the same real ports production does: the opener builds the same
//! `WorkspaceManager` the middleware always built, and the pool is `oxy`'s one
//! process-wide pool, never a second one.

use std::sync::Arc;

/// `oxy`'s opener: builds the workspace manager the workspace middleware, the
/// background drivers, the custom-app gates and the workspace preview build.
pub fn workspace_opener() -> Arc<oxy::adapters::workspace::OxyWorkspaceOpener> {
    Arc::new(oxy::adapters::workspace::OxyWorkspaceOpener)
}

/// The local-directory DuckDB pool, over `oxy`'s process-wide one.
pub fn local_duckdb() -> &'static OxyLocalDuckDb {
    &OxyLocalDuckDb
}

/// [`agentic_connector::LocalDuckDb`] over
/// `oxy::connector::checkout_local_connection`: the files of a directory are
/// loaded once per process, and every checkout after the first is a clone of
/// that database.
pub struct OxyLocalDuckDb;

impl agentic_connector::LocalDuckDb for OxyLocalDuckDb {
    fn checkout_local_connection(
        &self,
        file_search_path: &str,
    ) -> Result<Arc<dyn agentic_connector::DatabaseConnector>, oxy_shared::errors::OxyError> {
        let conn = oxy::connector::checkout_local_connection(file_search_path)?;
        Ok(Arc::new(agentic_connector::DuckDbConnector::new(conn)))
    }
}
