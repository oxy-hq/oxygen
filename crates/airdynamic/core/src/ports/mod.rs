//! The engine's ports: every byte of I/O the lifecycle does goes through a trait here, used as
//! `Arc<dyn Port>` (`#[async_trait]`, no default methods, so no default can fail open).
//!
//! - This module: the driver ports the custom-app host ops call (std, `uuid`, `String` only),
//!   and the two bundles a run and a record call are handed, [`Ports`] and [`RecordPorts`].
//! - [`store`]: the workspace's Airhouse (every org fact). [`semantic`]: semantic-model reads.
//!   [`module`]: the world's TypeScript module. [`control`]: the clock, definitions, the run
//!   ledger, effects and the model registry (Oxy's Postgres, no org facts).
//!
//! `oxy-api-airdynamic` holds one production implementation per port, named after the port; the
//! in-memory fakes under `tests/integration/fakes/` state each contract executably.

pub mod control;
pub mod module;
pub mod semantic;
pub mod store;

use crate::rows::{DecisionRows, ProducerRows};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordTarget {
    pub workspace_id: uuid::Uuid,
    pub world: String,
    pub app_id: uuid::Uuid,
    pub environment: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordOutcome {
    pub accepted: u32,
    pub rejected: Vec<crate::error::RowIssue>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrustLevel {
    Ok,
    Warn,
    Distrust,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustState {
    pub entity: String,
    pub level: TrustLevel,
    pub reasons: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum PortError {
    #[error("refused: {0}")]
    Refused(String),
    #[error("unavailable: {0}")]
    Unavailable(String),
    #[error("too many rows: {got} > {max}")]
    TooMany { got: usize, max: usize },
}

/// The one writer's door (design §11.1). It takes the producer's rows as handed in (design §11.1): the
/// writer computes `prediction_id`, `horizon`, `backfill`, `support_violation` and `model_id`,
/// and stamps `recorded_at` from the clock, so a caller cannot launder a hindsight forecast.
#[async_trait::async_trait]
pub trait PredictionRecorder: Send + Sync {
    async fn record(
        &self,
        at: RecordTarget,
        rows: ProducerRows,
    ) -> Result<RecordOutcome, PortError>;
    async fn record_decisions(
        &self,
        at: RecordTarget,
        rows: DecisionRows,
    ) -> Result<RecordOutcome, PortError>;
}

#[async_trait::async_trait]
pub trait TrustReader: Send + Sync {
    async fn trust(
        &self,
        at: RecordTarget,
        entities: Vec<String>,
        target: String,
        producer: Option<String>,
    ) -> Result<Vec<TrustState>, PortError>;
}

/// Everything a score run reaches: every port, none optional, so a missing wire is a compile
/// error. A twin run (phase 1b) is the same bundle with the twin generator as `semantic` and
/// a no-op `effects`.
#[derive(Clone)]
pub struct Ports {
    pub store: Arc<dyn store::AirhouseStore>,
    pub semantic: Arc<dyn semantic::SemanticReader>,
    pub module: Arc<dyn module::WorldModuleRunner>,
    pub definitions: Arc<dyn control::DefinitionStore>,
    pub ledger: Arc<dyn control::RunLedger>,
    pub effects: Arc<dyn control::EffectSink>,
    pub registry: Arc<dyn control::ModelRegistry>,
    pub clock: Arc<dyn control::Clock>,
}

/// What the one writer (host op, HTTP ingest) reaches: the store, the ledger for its check
/// summary, the registry and the clock.
#[derive(Clone)]
pub struct RecordPorts {
    pub store: Arc<dyn store::AirhouseStore>,
    pub ledger: Arc<dyn control::RunLedger>,
    pub registry: Arc<dyn control::ModelRegistry>,
    pub clock: Arc<dyn control::Clock>,
}
