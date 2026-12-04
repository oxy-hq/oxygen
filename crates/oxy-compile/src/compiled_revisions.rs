//! The compiled-revision resolver port: which compiled revision a request or a
//! background context reads, and that revision's compiled `config.yml`,
//! without depending on the crate that resolves them.
//!
//! The resolution (the nil local workspace, the branch gate, the promoted
//! revision, the last-known-good walk, the request pin) is
//! `oxy_compile_runtime::compiled_reader`'s. `oxy-workspace-runtime`, its sibling,
//! asks through this port: `oxy-compile-runtime`'s `AppCoreRevisions` implements it,
//! `AppState` carries it, and every `RuntimeHost` takes it as a required value
//! (depth E10). There is no default and no no-op implementation, so a missing
//! wire is a compile error.

use async_trait::async_trait;
use uuid::Uuid;

/// Resolve the compiled revision a reader uses.
///
/// Each method answers exactly what its `oxy_compile_runtime::compiled_reader`
/// namesake answers; see there for the resolution order.
#[async_trait]
pub trait CompiledRevisions: Send + Sync {
    /// The one revision a request (or a background context) should read, or
    /// `None` when it reads the working copy (non-default branch, unpromoted,
    /// local mode, a database hiccup).
    async fn resolve_request_revision(
        &self,
        workspace_id: Uuid,
        branch_hint: Option<&str>,
    ) -> Option<Uuid>;

    /// [`Self::resolve_request_revision`] for a caller that has already read
    /// the workspace row during this request.
    async fn resolve_request_revision_for_workspace(
        &self,
        workspace: &entity::workspaces::Model,
        branch_hint: Option<&str>,
    ) -> Option<Uuid>;

    /// The compiled `config.yml` of `revision_id`, as the JSON the runtime
    /// `Config` deserialises from, or `None` when nothing was compiled for it.
    async fn resolve_workspace_config_at(
        &self,
        revision_id: Uuid,
    ) -> Result<Option<serde_json::Value>, sea_orm::DbErr>;

    /// The compiled `config.yml` of the revision a read of `workspace_id`
    /// would be pinned to (the branch gate, the promoted revision), or `None`
    /// when there is none: the read a surface makes for a workspace's
    /// databases without holding a revision (domain S2-f).
    async fn resolve_workspace_config(
        &self,
        workspace_id: Uuid,
        branch_hint: Option<&str>,
    ) -> Result<Option<serde_json::Value>, sea_orm::DbErr>;
}
