//! Workspace-preview runs: which platform drives a root run, and what a preview
//! platform tells the executor about itself.
//!
//! A preview run is an ordinary queued automation whose platform answers every
//! compile-boundary read from a branch's staging revision and holds every write.
//! The global-run driver does not know which runs those are; the host does
//! (`workspace_preview_runs` in Oxy). So the three recovery entry points take a
//! **required** [`RunPlatformResolver`] and ask it, per root run, which platform
//! to drive that root with. Children in the tree are claimed by the root's
//! scoped worker and share its platform.
//!
//! Required rather than a builder step for the reason `AirwayWorker::new` takes
//! its admission as an argument: a call site that forgot to wire it would drive
//! preview runs with the production platform, and nothing would fail.

use std::sync::Arc;

use super::PlatformContext;

/// What an automation's `airway` step does inside a preview run, and the
/// preview a platform is driving: `agentic-runtime`'s since depth E6,
/// re-exported here at their old path.
pub use agentic_runtime::platform::{AirwayStepMode, PreviewScope};

/// Picks the platform a root run is driven with, and the resolver for hosts
/// with no previews: `agentic-runtime`'s (by way of `agentic-ports`, depth agentic-4) (A1), re-exported
/// here at their old path.
pub use agentic_runtime::platform::{IdentityResolver, RunPlatformResolver};

/// The platform `root` is driven with, or `None` when the resolver could not
/// say — logged here so each recovery loop skips the root the same way.
pub(crate) async fn platform_for_root(
    resolver: &dyn RunPlatformResolver,
    root: &agentic_runtime::entity::run::Model,
    base: &Arc<dyn PlatformContext>,
) -> Option<Arc<dyn PlatformContext>> {
    match resolver.platform_for(root, base.clone()).await {
        Ok(platform) => Some(platform),
        Err(e) => {
            tracing::warn!(
                target: "recovery",
                run_id = %root.id,
                error = %e,
                "could not resolve the platform for this run; not driving it this tick"
            );
            None
        }
    }
}

/// Whether `platform` serves a workspace preview — a dry run's scope, or a
/// request pinned to a preview. Either signal is enough: this answers "may
/// anything here write?", so it fails closed.
pub fn is_preview(platform: &dyn PlatformContext) -> bool {
    platform.preview_scope().is_some() || platform.is_workspace_preview()
}
