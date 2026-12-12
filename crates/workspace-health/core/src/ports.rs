//! Driven ports: what this crate calls and a crate above it implements
//! (`internal-docs/backend-architecture.md`, "Crate tiers and depth").
//!
//! - [`CompiledConfigReader`], the compiled-config read. It used to be a direct
//!   call to `oxy_surface_core::compiled_reader` (now `oxy_compile_runtime::compiled_reader`), which kept this crate on
//!   `oxy-surface-core`; once app-core re-tiers to T2 (depth plan D5) that is a
//!   sideways line. The adapter,
//!   `oxy_api_workspace_health::compiled_config::AppCoreCompiledConfig`, is
//!   handed in with the live runners (`eval_pass::EvalRunners::config`).
//! - [`AlertPoster`], the ops alert's delivery. It used to be a direct call to
//!   `oxy-slack-client`, an infra crate beside this domain (domain phase, wave
//!   D). The adapter, `oxy_api_workspace_health::slack_alerts::SlackAlertPoster`,
//!   is built by `oxy-server` and reaches the pass through the task executor
//!   (`eval_pass::EvalRunners::alerts`).
//! - [`AppAvailabilityReader`], the custom apps' request outcomes the
//!   availability dimension is judged on. It used to be a direct read of
//!   `oxy_observability::global::get_global()`, an infra crate beside this
//!   domain (domain phase, wave D). The adapter,
//!   `oxy_api_workspace_health::app_availability::ObservabilityAvailability`,
//!   is handed in with the live runners (`eval_pass::EvalRunners::availability`).
//!
//! All are required fields, so an eval pass cannot be built without them.

use async_trait::async_trait;
use oxy_shared::burn_rate::AppAvailabilityWindow;
use oxy_shared::errors::OxyError;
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

/// Delivers a workspace-health alert to the ops channel.
///
/// The token and the channel are the pass's (`OXY_OPS_SLACK_*`, read by
/// `eval_pass`); the poster only sends. A send that did not land is `Err`, so
/// the pass does not stamp `last_alerted_at` for a message nobody saw.
#[async_trait]
pub trait AlertPoster: Send + Sync {
    /// Post `text` to `channel` as the bot `bot_token` names.
    async fn post_alert(&self, bot_token: &str, channel: &str, text: &str) -> Result<(), OxyError>;
}

/// Reads a published custom app's request outcomes over the burn-rate windows.
#[async_trait]
pub trait AppAvailabilityReader: Send + Sync {
    /// Whether this process measures custom-app availability at all. `false`
    /// when observability is not configured (a developer's `oxy serve`): the
    /// dimension then reports nothing rather than a verdict per app.
    fn is_measured(&self) -> bool;

    /// The success/failure counts of `app_id` (in `org_id`) over each window in
    /// `windows_minutes`. `Err` when the store could not answer.
    async fn app_windows(
        &self,
        org_id: &str,
        app_id: &str,
        windows_minutes: &[u32],
    ) -> Result<Vec<AppAvailabilityWindow>, OxyError>;
}
