//! What an [`OxyProjectContext`] built for a held request — a workspace
//! preview, or a custom app's staging ask — does instead of writing
//! (`oxy_app_core::write_hold`).
//!
//! The context is the platform every request-path run executes on — a chat
//! run and the children it drives, a data app's tasks, the metric-tree tools —
//! so its answers are where a preview's writes stop:
//!
//! * every connector it hands out is held (reads sent, writes refused), and it
//!   resolves no bare `ConnectorConfig`, which the pipeline would build
//!   unwrapped;
//! * it reports `is_workspace_preview`, so agentic-pipeline builds no
//!   automation runner and hands out no builder bridges, and an Airway step is
//!   refused;
//! * an `http_request` step sends only `GET`/`HEAD`; no secret is persisted and
//!   no pipeline destination resolved;
//! * the anomaly, monitor-scan and compile ports are off — each writes.
//!
//! The trait impls consult [`OxyProjectContext::holds_writes`]; the decisions
//! that are more than a line live here.

use std::sync::Arc;

use agentic_connector::DatabaseConnector;

use super::OxyProjectContext;
use oxy_app_core::write_hold::{self, HoldScope};

impl OxyProjectContext {
    /// Whether this context holds every write: it was built for a held
    /// request, or is being used inside one.
    pub fn holds_writes(&self) -> bool {
        self.hold.is_some() || write_hold::active()
    }

    /// The hold this context writes under — the one it was built in, else the
    /// current task's — or `None` when it holds nothing.
    pub fn hold_scope(&self) -> Option<HoldScope> {
        self.hold.clone().or_else(write_hold::current)
    }

    /// The hold's wording for a refusal, defaulting to a workspace preview's.
    pub(super) fn hold_wording(&self) -> HoldScope {
        self.hold_scope().unwrap_or_default()
    }

    /// `conn` for `database`, held when this context holds writes.
    pub(super) fn held(
        &self,
        conn: Arc<dyn DatabaseConnector>,
        database: &str,
    ) -> Arc<dyn DatabaseConnector> {
        let session = oxy_app_core::write_hold::connector::Session::of(
            &self.workspace_manager.config_manager,
            database,
        );
        write_hold::hold_in(self.hold_scope().as_ref(), conn, database, session)
    }

    /// The read-only connector react gets for `database`, from `mint` (the
    /// read-only Airhouse, `None` for any other kind): held while this
    /// context holds writes, as minted otherwise. Held, it passes two fences:
    /// the hold's classifier sends only reads, and the credential Airhouse
    /// confirmed read-only refuses any write that gets past it. It reads the
    /// production tables the FSM's held connector reads: these hosts have no
    /// preview copy of a table, and a staff dry run, which has one, runs on
    /// `PreviewPlatformContext`, not here.
    pub(super) async fn read_only_from<F, Fut>(
        &self,
        database: &str,
        mint: F,
    ) -> Option<Arc<dyn DatabaseConnector>>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Option<Arc<dyn DatabaseConnector>>>,
    {
        let conn = mint().await?;
        Some(self.held(conn, database))
    }

    /// The connector a held context hands the pipeline for `db_name` — every
    /// database, held — or `None` (logged) when it cannot be built.
    pub(super) async fn held_pre_built(&self, db_name: &str) -> Option<Arc<dyn DatabaseConnector>> {
        match self.build_connector_for(db_name).await {
            Ok(conn) => Some(conn),
            Err(e) => {
                tracing::warn!(db = %db_name, error = %e, "preview: connector build failed");
                None
            }
        }
    }
}

#[cfg(test)]
#[path = "preview_hold_tests.rs"]
mod tests;
