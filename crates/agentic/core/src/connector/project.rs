//! [`ProjectConnectors`], one of the four pieces of `agentic_pipeline::platform::ProjectContext`.
//!
//! `ProjectContext` names types from four crates, so no single crate below the
//! facade can hold it. Since depth E6 it is made of four pieces, each in the
//! crate that owns its types: `ProjectConnectors` in `agentic-connector`,
//! `ModelResolver` in `agentic-llm`, `MetricWorkspace` in `agentic-semantic`
//! and `ProjectHost` in `agentic-runtime`. A host implements the four pieces
//! (and `WorkspaceContext`'s three) and gets `ProjectContext` from the
//! facade's forwarding blanket impl, so it never depends on the facade. A test
//! fake implements `ProjectContext` directly instead, and then must not
//! implement the pieces. The defaults are `ProjectContext`'s, unchanged.

use std::sync::Arc;

use async_trait::async_trait;

use super::{DatabaseConnector, config::ConnectorConfig};

/// The databases a project's runs reach: a config for the connectors this
/// crate builds, or a connector the host built itself.
#[async_trait]
pub trait ProjectConnectors: Send + Sync {
    async fn resolve_connector(&self, db_name: &str) -> Option<ConnectorConfig>;

    /// Return a connector instance the host built itself, when the database
    /// type isn't representable as a [`ConnectorConfig`] variant in
    /// `agentic-connector`. Hosts use this for backends whose driver lives in
    /// a separate crate (e.g. `airhouse`). Default impl returns `None` so
    /// existing adapters compile unchanged; resolution falls through to
    /// [`Self::resolve_connector`].
    async fn resolve_pre_built_connector(
        &self,
        _db_name: &str,
    ) -> Option<Arc<dyn DatabaseConnector>> {
        None
    }

    /// A connector for `db_name` whose database refuses every write, for a
    /// react run, when the platform can build one where
    /// [`Self::resolve_pre_built_connector`] gives a connector with no
    /// read-only path: an `airhouse_managed` database, over a credential
    /// Airhouse confirmed read-only. A host holding writes (a preview-pinned
    /// request, a staging ask) hands it out held. `None`, the default and the
    /// answer of any host that cannot (a staff dry run), leaves the database
    /// as it is: react queries it through the host's own connector when that
    /// has a read-only path (a held Postgres or ClickHouse does), and keeps
    /// the agent on the FSM when it has none.
    async fn read_only_connector(&self, _db_name: &str) -> Option<Arc<dyn DatabaseConnector>> {
        None
    }
}
