//! [`WorldHost`]: the app-core [`WorldModuleHost`] where V8 lives. It reads a
//! world's `world.js` from its build, hashes it and opens it on a
//! [`DecisionIsolate`](crate::decision::DecisionIsolate) with no read `ctx`: a
//! world module is pure.

use oxy_surface_core::airdynamic_seam::{OpenWorldModule, WORLD_MODULE_PATH, WorldModuleHost};
use oxy_surface_core::decision_seam::{DecisionHostError, OpenedModule};

use crate::decision::{IsolateOpts, IsolateSession, read_module, spawn_isolate};

/// Opens world modules, handed in by the composition root.
#[derive(Debug, Default, Clone, Copy)]
pub struct WorldHost;

impl WorldHost {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait]
impl WorldModuleHost for WorldHost {
    async fn open(&self, req: OpenWorldModule) -> Result<OpenedModule, DecisionHostError> {
        let (js, module_hash) = read_module(req.store_key, &req.build_id, WORLD_MODULE_PATH)
            .await?
            .ok_or_else(|| {
                DecisionHostError::ArtifactMissing(format!(
                    "world build {} holds no {WORLD_MODULE_PATH}",
                    req.build_id
                ))
            })?;
        let opts = IsolateOpts {
            seed: req.seed,
            heap_mb: req.heap_mb,
            read_ctx: None,
        };
        let isolate = spawn_isolate(js, opts).await?;
        Ok(OpenedModule {
            session: Box::new(IsolateSession(isolate)),
            module_hash,
        })
    }
}
