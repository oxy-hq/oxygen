//! Keyed effects. The at-least-once protocol (design §11.2 step 10) has no caller yet: the
//! layer that emits effects is stubbed, so a run's effects are always empty. The sink fails
//! closed until then rather than recording an effect it cannot deliver.

use oxy_airdynamic::batch::KeyedEffect;
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::control::EffectSink;
use oxy_airdynamic::ports::store::RunRef;
use sea_orm::DatabaseConnection;

/// The effect sink over `airdynamic_effect_keys`. It accepts an empty slice and refuses any
/// effect.
#[derive(Debug, Clone)]
pub struct PostgresEffectSink {
    // The effect-key protocol (design §11.2 step 10) writes `airdynamic_effect_keys` through it.
    #[allow(dead_code)]
    db: DatabaseConnection,
}

impl PostgresEffectSink {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }
}

#[async_trait::async_trait]
impl EffectSink for PostgresEffectSink {
    async fn execute(&self, _run: &RunRef, effects: &[KeyedEffect]) -> Result<(), PortError> {
        if effects.is_empty() {
            return Ok(());
        }
        Err(PortError::Refused("effects arrive with phase 1b".into()))
    }
}
