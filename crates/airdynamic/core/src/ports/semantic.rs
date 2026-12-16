//! Reads from the semantic model: a stage's measures at its grain.

use super::PortError;
use crate::error::{KResult, KernelError, check_len};
use oxy_airdynamic_wire::world::GrainDef;
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

/// The measures of one stage over `t ∈ [from, to]`, both in grain steps
/// ([`crate::grain::to_step`]), inclusive.
#[derive(Debug, Clone, PartialEq)]
pub struct RowQuery {
    pub workspace_id: Uuid,
    pub revision: Arc<str>,
    pub grain: GrainDef,
    pub measures: Vec<String>,
    pub from: i64,
    pub to: i64,
}

/// One measure's values, one per row. `None` is a null.
#[derive(Debug, Clone, PartialEq)]
pub enum Column {
    F64(Vec<Option<f64>>),
    /// Integers; a timestamp measure arrives here as UTC micros.
    I64(Vec<Option<i64>>),
    Str(Vec<Option<Arc<str>>>),
}

/// Rows at a stage's grain, strictly sorted by (entity, t): one row per key. `t` is grain
/// steps, computed with [`crate::grain::to_step`] in the stage's timezone. Each column, keyed
/// by measure name, has one value per row. A module's `derive` output and an adapter's read
/// are untrusted: L1 calls [`StageRows::check_shape`] on both before it indexes them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StageRows {
    pub entity: Vec<Arc<str>>,
    pub t: Vec<i64>,
    pub columns: BTreeMap<String, Column>,
}

impl Column {
    pub fn len(&self) -> usize {
        match self {
            Column::F64(v) => v.len(),
            Column::I64(v) => v.len(),
            Column::Str(v) => v.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl StageRows {
    /// `entity` and every column as long as `t`, rows strictly sorted by (entity, t): a
    /// repeated key is refused, so no stage writes two rows for one (series, t, feature).
    pub fn check_shape(&self) -> KResult<()> {
        let n = self.t.len();
        check_len("stage entity", n, self.entity.len())?;
        for c in self.columns.values() {
            check_len("stage column", n, c.len())?;
        }
        let unsorted =
            (1..n).find(|&i| (&self.entity[i - 1], self.t[i - 1]) >= (&self.entity[i], self.t[i]));
        match unsorted {
            Some(row) => Err(KernelError::InvalidRow {
                row,
                reason: "rows not strictly sorted by (entity, t)",
            }),
            None => Ok(()),
        }
    }
}

/// Semantic-model reads, read-only. The adapter pages the query itself (one call returns
/// every row) and returns them strictly sorted by (entity, t), one row per key: L1 refuses
/// a result that is not ([`StageRows::check_shape`]). In phase 1b the twin generator implements it, so a
/// twin run is a score run over simulated rows.
#[async_trait::async_trait]
pub trait SemanticReader: Send + Sync {
    async fn rows(&self, q: &RowQuery) -> Result<StageRows, PortError>;
}
