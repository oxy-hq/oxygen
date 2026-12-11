//! The audit event a sandbox agent token's sweep writes once its token ended
//! (`token.expired_sandboxes_queued`), as a port: the event's shape is the
//! identity domain's token lifecycle, which this domain may not name, so the
//! sandboxes' sweep (`custom_apps_sandboxes::token_ended`) records it through
//! [`SandboxTokenAudit`] and `oxy-server` wires the one implementation over
//! `oxy_identity::token_lifecycle::sandboxes_queued` (custom-apps split
//! C6-prep).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use entity::api_tokens;
use entity::audit_sink::AuditSink;
use oxy_shared::errors::OxyError;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

/// One sandbox whose teardown the sweep queued.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedTeardown {
    pub org_id: Uuid,
    pub app_id: Uuid,
    pub environment: String,
    pub run_id: String,
}

/// Records the sandboxes a pass queued for a token that ended.
#[async_trait]
pub trait SandboxTokenAudit: Send + Sync {
    /// Write the event for `token`, which ended at `ended_at`: its grants are
    /// read in `txn`, the transaction the teardowns were queued in, and its
    /// rows written through `sink`, which the caller binds to that same
    /// transaction and to the system as the actor. Once per token, in the
    /// transaction of the change.
    async fn record_queued(
        &self,
        txn: &DatabaseTransaction,
        sink: &dyn AuditSink,
        token: &api_tokens::Model,
        ended_at: DateTime<Utc>,
        queued: &[QueuedTeardown],
    ) -> Result<(), OxyError>;
}
