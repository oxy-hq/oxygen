//! The kernel driven port for writing `audit_events` rows: [`AuditSink`].
//!
//! A domain says *what* happened ([`AuditRow`]: the action, the org, the
//! target, the metadata, the change). *Who* did it and *where from* (the
//! request's user and credential, or the system) is the sink's. The sink is
//! also bound to the caller's connection, so a row commits or rolls back with
//! the change it records.
//!
//! The one production implementation is `oxy_surface_core::audit::TxnAuditSink`.
//! A writer takes `&dyn AuditSink` as an argument, never an optional or
//! process-wide one, so a write with no sink does not compile.

use std::future::Future;
use std::pin::Pin;

use sea_orm::DbErr;
use sea_orm::prelude::Uuid;
use serde_json::Value;

/// The `target_type` every token lifecycle event carries. One definition: the
/// writers set it and `oxy_surface_core::audit::events_for_token` reads by it.
pub const TOKEN_TARGET_TYPE: &str = "api_token";

/// One audit row, as a domain states it. The field names are the
/// `audit_events` columns they fill.
#[derive(Clone, Debug, PartialEq)]
pub struct AuditRow {
    /// Versioned action name, e.g. `token.created`.
    pub action: &'static str,
    /// `None` writes an unchained row with no org.
    pub org_id: Option<Uuid>,
    /// The workspace the action touched, when there is one.
    pub workspace_id: Option<Uuid>,
    /// The custom-app environment the action happened in; `None` (or
    /// `production`) is production.
    pub environment: Option<String>,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub target_label: Option<String>,
    pub metadata: Value,
    pub before: Option<Value>,
    pub after: Option<Value>,
}

/// The future [`AuditSink::record`] returns.
pub type RecordFuture<'a> = Pin<Box<dyn Future<Output = Result<(), DbErr>> + Send + 'a>>;

/// The future [`AuditSink::record_best_effort`] returns.
pub type BestEffortFuture<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

/// Writes audit rows for one actor, on one connection.
pub trait AuditSink: Send + Sync {
    /// Writes `row`. An error means the row was not written, and the caller
    /// must fail what it was recording: nothing is dropped quietly.
    fn record(&self, row: AuditRow) -> RecordFuture<'_>;

    /// Writes `row` for a caller whose change has already happened and must not
    /// fail on its audit row (a custom-app secret write): a failed write is
    /// logged at `error`, naming the action, and returns `()`. `error`, so a
    /// dropped audit row opens a Sentry issue, as `oxy_surface_core::audit::
    /// record_best_effort` (which this replaces for those writes) always did.
    fn record_best_effort(&self, row: AuditRow) -> BestEffortFuture<'_> {
        let action = row.action;
        let write = self.record(row);
        Box::pin(async move {
            if let Err(e) = write.await {
                tracing::error!(action, error = %e, "audit: failed to record event");
            }
        })
    }
}
