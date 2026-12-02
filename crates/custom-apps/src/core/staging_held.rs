//! What a custom app's **staging** environment held, as a row to record: the
//! [`HeldRow`] a held `/fn` invocation, agent ask or automation run states,
//! and the [`HeldLog`] port it is recorded through.
//!
//! The writer is `oxy_api_custom_apps::staging_held` (`record_held`), the one
//! place an `app.staging.held` audit row is built: it names app-core's
//! `AuditEntry`, so it cannot sit here (this crate does not depend on
//! app-core, depth D5). The agent ask and the automation run moved to the
//! sibling `oxy-api-custom-apps-agent` (domain CA3, 2026-12-02), which may not
//! depend on `oxy-api-custom-apps`, so they reach that writer through this
//! port, wired by `oxy-server`. The row's shape is here, below both, so the
//! two sides cannot drift.

use std::future::Future;
use std::pin::Pin;

use sea_orm::DatabaseConnection;
use uuid::Uuid;

use crate::write_record::WriteRecord;

/// Who caused a held row.
#[derive(Debug, Clone)]
pub enum HeldActor {
    /// The verified user (`audit_events.actor_user_id`).
    User { id: Uuid, email: Option<String> },
    /// The platform acting for the app (`system:app:<slug>`). Only a
    /// function run (behind `custom-app-functions`) has no human caller.
    System,
}

/// One `app.staging.held` row: every call one staging invocation, ask or run
/// held or refused.
#[derive(Debug, Clone)]
pub struct HeldRow {
    pub app_id: Uuid,
    pub app_slug: String,
    pub org_id: Uuid,
    pub project_id: Uuid,
    /// `staging`, or a `dev-<handle>` slot.
    pub environment: String,
    pub actor: HeldActor,
    /// The function's name, or the surface (`agent`, `automation`).
    pub function_or_surface: String,
    /// `route` / `schedule` / `airway` / `manual`, or the surface's own.
    pub mode: String,
    pub request_id: Option<Uuid>,
    pub writes: Vec<WriteRecord>,
    pub invocation_id: Option<Uuid>,
    pub trace_id: Option<String>,
    /// The sandbox agent token behind the run, written as `metadata.token_id`
    /// when there is one. Every other row's metadata is as it was.
    pub token_id: Option<Uuid>,
}

/// The future [`HeldLog::record_held`] returns.
pub type HeldFuture<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

/// Records a [`HeldRow`] as its `app.staging.held` audit row, best effort: a
/// row with nothing held writes nothing, and a failed write is logged, never
/// returned, as the writer always did. A caller takes it as a required
/// argument, never an optional or process-wide one.
pub trait HeldLog: Send + Sync {
    fn record_held<'a>(&'a self, db: &'a DatabaseConnection, row: HeldRow) -> HeldFuture<'a>;
}
