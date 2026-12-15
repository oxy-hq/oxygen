//! Driver ports the custom-app host ops call (std, `uuid`, `String` only).

use crate::batch::{DecisionBatch, PredictionBatch};
use crate::error::RowIssue;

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
    pub rejected: Vec<RowIssue>,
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

#[async_trait::async_trait]
pub trait PredictionRecorder: Send + Sync {
    async fn record(
        &self,
        at: RecordTarget,
        batch: PredictionBatch,
    ) -> Result<RecordOutcome, PortError>;
    async fn record_decisions(
        &self,
        at: RecordTarget,
        batch: DecisionBatch,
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
