//! The read-only Airhouse connector a react run queries through
//! ([`crate::read_only_airhouse`]). Skips the preview write hold, like every
//! builder here, so only `OxyProjectContext` may call it
//! (`unheld_callers_guard`), which wraps it in the hold while holding writes.

use std::sync::Arc;
use std::time::Duration;

use agentic_connector::DatabaseConnector;
use oxy_authz::WorkspaceRole;
use oxy_config::model::DatabaseType;
use oxy_config::workspace_source::WorkspaceSource;

use super::unavailable::Unavailable;
use super::{CredentialUse, build_airhouse_connector};

/// How long a failed open waits before its one retry.
const RETRY_AFTER: Duration = Duration::from_millis(250);

/// A read-only connector for `db_name` when it is `airhouse_managed`; `None`
/// for any other database type. One that could not be opened, tried twice, is
/// an [`Unavailable`] connector whose readiness check fails: `None` would send
/// react to the role connection, and the person would be told their database
/// kind is unsupported when it was only down. `subject` and `role` only place the run:
/// the credential is a Reader for the workspace whoever asks.
pub(crate) async fn resolve_read_only_airhouse(
    db_name: &str,
    workspace_manager: &dyn WorkspaceSource,
    subject: Option<uuid::Uuid>,
    role: Option<WorkspaceRole>,
    ceiling: crate::airhouse_pool::ceiling::PoolCeiling,
) -> Option<Arc<dyn DatabaseConnector>> {
    let db = workspace_manager.resolve_database(db_name).ok()?;
    if !matches!(db.database_type, DatabaseType::AirhouseManaged(_)) {
        return None;
    }
    let who = (subject, role);
    let open = || {
        let (who, read_only) = (who.clone(), CredentialUse::ReadOnly);
        build_airhouse_connector(&db, workspace_manager, who, read_only, ceiling)
    };
    let mut opened = open().await;
    if opened.is_err() {
        tokio::time::sleep(RETRY_AFTER).await;
        opened = open().await;
    }
    Some(opened.unwrap_or_else(|e| {
        tracing::warn!(db = %db.name, "no read-only airhouse connector: {e}");
        Arc::new(Unavailable::new(e.to_string()))
    }))
}
