//! The seam to the V8 isolate that runs an Airdynamic world's module.
//!
//! A world module is a build artifact (`world.js`) run on the decision engine's
//! isolate in world mode. The surface that runs worlds may not depend on the
//! crate where V8 lives, so it opens a module through [`WorldModuleHost`] and
//! calls it through the session it answers: the decision seam's
//! [`DecisionModuleSession`](crate::decision_seam::DecisionModuleSession). This seam names
//! no Airdynamic crate; it speaks plain types.

use uuid::Uuid;

use crate::decision_seam::{DecisionHostError, OpenedModule};

/// The one artifact a world build holds: the bundled module.
pub const WORLD_MODULE_PATH: &str = "world.js";

/// Which world module to open, and under what limits.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenWorldModule {
    /// The build-store namespace the world's builds are stored under.
    pub store_key: Uuid,
    /// The build's id: its `airdynamic_builds` row's UUID, which is also its key in the
    /// build store under `store_key` (D7), as text.
    pub build_id: String,
    /// The run's seed; every call's `Math.random` restarts from it.
    pub seed: u64,
    /// The isolate's heap ceiling, in MiB.
    pub heap_mb: u32,
}

/// Opens world modules. Implemented where V8 lives (`oxy-custom-apps-isolate`)
/// and handed to the surfaces by the composition root.
#[async_trait::async_trait]
pub trait WorldModuleHost: Send + Sync {
    /// Load [`WORLD_MODULE_PATH`] from the build, hash it and start its isolate.
    async fn open(&self, req: OpenWorldModule) -> Result<OpenedModule, DecisionHostError>;
}
