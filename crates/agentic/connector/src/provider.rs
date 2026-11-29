//! [`ConnectorProvider`]: how a run gets a connector for a named database.
//!
//! One of the three pieces `agentic_automation::WorkspaceContext` is made of;
//! see `agentic_runtime::workspace_host` for the other two and why it is split.

use std::sync::Arc;

use crate::{DatabaseConnector, StringLiteral};

/// The workspace's databases, by name.
#[async_trait::async_trait]
pub trait ConnectorProvider: Send + Sync {
    /// The connector for the database named `name`.
    async fn get_connector(&self, name: &str) -> Result<Arc<dyn DatabaseConnector>, String>;

    /// How `database`'s engine reads a `'…'` literal — the rule the `sqlquote`
    /// filter escapes by when it renders that database's SQL.
    ///
    /// The answer [`DatabaseConnector::string_literal`] would give, without
    /// building the connector: a step's SQL is rendered before it is reviewed,
    /// and a held statement must never have had a connection to reach.
    /// `SemanticWorkspace::database_configs` cannot stand in for it — it reports Redshift
    /// as `postgres`, and the two read a backslash differently.
    ///
    /// `None` is "this host cannot say", and is the default: `sqlquote` then
    /// writes only a value every engine reads the same way and refuses one
    /// holding a quote or a backslash
    /// (`oxy_shared::sql_literal::quote_engine_unknown`).
    fn string_literal(&self, _database: &str) -> Option<StringLiteral> {
        None
    }
}
