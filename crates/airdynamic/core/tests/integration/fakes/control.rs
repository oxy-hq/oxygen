//! The small control-plane fakes: definitions, effects and the model registry.

use oxy_airdynamic::batch::KeyedEffect;
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::control::{
    CompiledWorld, DefinitionStore, EffectSink, ModelIdentity, ModelRegistry, PromotedWorlds,
};
use oxy_airdynamic::ports::store::RunRef;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// Compiled worlds keyed by (workspace, revision, world name).
#[derive(Default)]
pub(crate) struct FakeDefinitions(Mutex<BTreeMap<(Uuid, String, String), CompiledWorld>>);

impl FakeDefinitions {
    /// Stores `w` under its own revision and `def.name`.
    pub(crate) fn insert(&self, workspace_id: Uuid, w: CompiledWorld) {
        let key = (workspace_id, w.revision.to_string(), w.def.name.clone());
        self.0.lock().unwrap().insert(key, w);
    }
}

#[async_trait::async_trait]
impl DefinitionStore for FakeDefinitions {
    async fn load(
        &self,
        workspace_id: Uuid,
        revision: &str,
        world: &str,
    ) -> Result<Option<CompiledWorld>, PortError> {
        let key = (workspace_id, revision.to_string(), world.to_string());
        Ok(self.0.lock().unwrap().get(&key).cloned())
    }

    /// The fake has no promoted revision: every world stored for the workspace, by name.
    async fn promoted_worlds(&self, workspace_id: Uuid) -> Result<PromotedWorlds, PortError> {
        let mut worlds: Vec<CompiledWorld> = (self.0.lock().unwrap().iter())
            .filter(|((ws, _, _), _)| *ws == workspace_id)
            .map(|(_, w)| w.clone())
            .collect();
        worlds.sort_by(|a, b| a.def.name.cmp(&b.def.name));
        Ok(PromotedWorlds {
            worlds,
            not_compiled: Vec::new(),
        })
    }
}

/// Records every `execute` call: the run id and the effects, in call order.
#[derive(Default)]
pub(crate) struct FakeEffects(Mutex<Vec<(Arc<str>, Vec<KeyedEffect>)>>);

impl FakeEffects {
    pub(crate) fn calls(&self) -> Vec<(Arc<str>, Vec<KeyedEffect>)> {
        self.0.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl EffectSink for FakeEffects {
    async fn execute(&self, run: &RunRef, effects: &[KeyedEffect]) -> Result<(), PortError> {
        let call = (run.run_id.clone(), effects.to_vec());
        self.0.lock().unwrap().push(call);
        Ok(())
    }
}

/// Ids are `Uuid::from_u128(n)`, `n` counting from 1 in first-sight order (0 is the nil id
/// references carry, P9).
#[derive(Default)]
pub(crate) struct FakeRegistry(Mutex<BTreeMap<(Uuid, ModelIdentity), Uuid>>);

impl FakeRegistry {
    /// How many identities are registered, across workspaces.
    pub(crate) fn len(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

#[async_trait::async_trait]
impl ModelRegistry for FakeRegistry {
    async fn upsert(
        &self,
        workspace_id: Uuid,
        ids: &[ModelIdentity],
    ) -> Result<Vec<Uuid>, PortError> {
        let mut seen = self.0.lock().unwrap();
        let mut out = Vec::with_capacity(ids.len());
        for identity in ids {
            let next = Uuid::from_u128(seen.len() as u128 + 1);
            let id = *seen.entry((workspace_id, identity.clone())).or_insert(next);
            out.push(id);
        }
        Ok(out)
    }
}
