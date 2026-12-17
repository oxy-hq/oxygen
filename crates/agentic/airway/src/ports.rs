//! The driven ports this domain owns: what it asks of the outside world in its
//! own terms, implemented by the composition root
//! (`internal-docs/backend-architecture.md`, "Ports").
//!
//! The isolation port itself is not here: it is kernel vocabulary several
//! domains share with one shape (`oxy_isolation::Isolation`), so this crate
//! names it directly, never a backend (`oxy-isolation-kube` is T1
//! infrastructure beside this crate, which the tiers refuse it).

use async_trait::async_trait;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// Whether a workspace's Airway runs execute in an isolated environment: the
/// per-org `airway_sandbox` Rollout flag
/// (`internal-docs/2026-12-16-agent-sandbox-workloads-design.md`, "Feature
/// flag"). `oxy-server` implements it over the feature-flags port; this crate
/// may not name `oxy-shared`'s flag vocabulary.
#[async_trait]
pub trait IsolatedRunGate: Send + Sync {
    /// The org that owns the environment, when `airway_sandbox` serves `on`
    /// for `workspace_id`'s org; `Ok(None)` runs the run in this process, as
    /// before (the flag off, or a workspace with no org). `Err` when it
    /// cannot tell (the workspace row could not be read): the run then fails,
    /// retryable, rather than run in process for an org that may have the
    /// flag on.
    async fn isolated_for(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<Option<Uuid>, String>;
}
