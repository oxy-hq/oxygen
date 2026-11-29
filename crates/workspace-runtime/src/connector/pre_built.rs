//! The agentic pipeline's pre-built Airhouse connector. Out of `connector.rs`
//! in depth E10, when the connection ceiling joined its arguments and that
//! file reached its recorded size.

use std::sync::Arc;

use agentic_connector::DatabaseConnector;
use entity::workspace_members::WorkspaceRole;
use oxy::adapters::workspace::manager::WorkspaceManager;
use oxy::config::WorkingCopy;
use oxy::config::model::DatabaseType;

use super::{CredentialUse, build_airhouse_connector};
use crate::airhouse_pool::ceiling::PoolCeiling;

/// Pre-build an `airhouse::AirhouseConnector` for `airhouse` /
/// `airhouse_managed` databases. Errors are swallowed into a warn log and
/// returned as `None` because this is the agentic-pipeline path: a single
/// failing database shouldn't kill batch resolution. Non-agentic callers
/// (the SQL IDE, the builder bridge) use `OxyProjectContext::build_connector_for`
/// instead, which propagates the same errors so the user sees what's wrong.
///
/// Internal: bypasses the preview write hold; only `OxyProjectContext` may call.
/// Crate-private again since W4 moved the context down beside it, and pinned
/// to `project_ctx` inside the crate by `unheld_callers_guard`.
pub(crate) async fn resolve_pre_built_airhouse(
    db_name: &str,
    workspace_manager: &WorkspaceManager<WorkingCopy>,
    subject: Option<uuid::Uuid>,
    role: Option<WorkspaceRole>,
    ceiling: PoolCeiling,
) -> Option<Arc<dyn DatabaseConnector>> {
    let db = workspace_manager
        .config_manager
        .resolve_database(db_name)
        .ok()?;
    if !matches!(
        db.database_type,
        DatabaseType::Airhouse(_) | DatabaseType::AirhouseManaged(_)
    ) {
        return None;
    }
    match build_airhouse_connector(
        &db,
        workspace_manager,
        (subject, role),
        CredentialUse::SharedPool,
        ceiling,
    )
    .await
    {
        Ok(conn) => Some(conn),
        Err(e) => {
            tracing::warn!(db = %db.name, "airhouse connector build failed: {e}");
            None
        }
    }
}
