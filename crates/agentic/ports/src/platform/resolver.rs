//! [`RunPlatformResolver`]: which platform drives a root run.
//!
//! A preview run is an ordinary queued automation whose platform answers every
//! compile-boundary read from a branch's staging revision and holds every
//! write. The global-run driver does not know which runs those are; the host
//! does. So the recovery entry points take a **required** resolver and ask it,
//! per root run (`agentic_pipeline::platform::preview`).
//!
//! Out of `agentic_pipeline::platform::preview` (depth agentic-4, A1),
//! re-exported there at its old path.

use std::sync::Arc;

use async_trait::async_trait;

use super::PlatformContext;

/// Picks the platform a root run is driven with.
#[async_trait]
pub trait RunPlatformResolver: Send + Sync {
    /// `Ok(base)` for an ordinary run, a preview platform for a preview-owned
    /// one. `Err` means "could not tell": the root is **not driven this tick**,
    /// so a transient lookup failure can never drive a preview run as
    /// production.
    async fn platform_for(
        &self,
        root: &agentic_runtime::entity::run::Model,
        base: Arc<dyn PlatformContext>,
    ) -> Result<Arc<dyn PlatformContext>, String>;
}

/// Every root runs on the base platform. For tests, the CLI, and any host with
/// no previews.
pub struct IdentityResolver;

#[async_trait]
impl RunPlatformResolver for IdentityResolver {
    async fn platform_for(
        &self,
        _root: &agentic_runtime::entity::run::Model,
        base: Arc<dyn PlatformContext>,
    ) -> Result<Arc<dyn PlatformContext>, String> {
        Ok(base)
    }
}
