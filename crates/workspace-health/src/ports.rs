//! Driven ports: what this crate calls and a crate above it implements
//! (`internal-docs/backend-architecture.md`, "Crate tiers and depth").
//!
//! The one here is the compiled-config read. It used to be a direct call to
//! `oxy_app_core::compiled_reader`, which kept this crate on `oxy-app-core`;
//! once app-core re-tiers to T2 (depth plan D5) that is a sideways line. The
//! adapter, `oxy_api_workspace_health::compiled_config::AppCoreCompiledConfig`,
//! is handed in with the live runners (`eval_pass::EvalRunners::config`), a
//! required field, so an eval pass cannot be built without it.

use async_trait::async_trait;
use sea_orm::DbErr;
use serde_json::Value;
use uuid::Uuid;

/// Reads a workspace's compiled `config.yml`.
#[async_trait]
pub trait CompiledConfigReader: Send + Sync {
    /// The merged compiled `config.yml` of the workspace's promoted revision,
    /// as one JSON object. `Ok(None)` when the workspace has no compiled
    /// revision to read (local mode, a draft branch): the caller then reads the
    /// working copy.
    async fn workspace_config(&self, workspace_id: Uuid) -> Result<Option<Value>, DbErr>;
}
