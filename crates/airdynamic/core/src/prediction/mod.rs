//! The one writer (design §11.1, L2). This half is pure: [`plan_record`] turns a producer's rows
//! into a [`RecordPlan`] (ids, horizon, as-of, leakage, support and first-seen) with no I/O.
//!
//! **State at issue** (§11.1). For row `i` and feature `f`, the value at issue is the row's own
//! `features[f][i]` when the row carries that column; it is stored as a state value at the issue
//! step, available at its `feature_available_at` (else `issued_at`). Otherwise it is the latest
//! committed state **available** at or before `issued_at`: among the `ctx.state` rows of the row's
//! series and `f` that are available by then, the one with the greatest `t` at or before the issue
//! step (ties: the earliest `available_at`). Availability is `available_at`, or, when the producer
//! declares an `available_lag` for `f`, `min(available_at, step_start(t + 1) + lag)`. A value not
//! yet available is invisible, not a leak. A binned feature with nothing visible is out of support
//! (its index + 1) plus `StateMissing` (fail closed). A leak is a row's own feature input whose
//! `feature_available_at` is after `issued_at`: the row is refused.
//!
//! **Duplicate ids** within one call: bit-identical rows collapse to the first (a re-send is
//! idempotent); rows that share an id but differ are all rejected as `DuplicateId`.

use crate::batch::{PredictionBatch, SeriesKey, StateBatch};
use crate::error::RowIssue;
use crate::ports::PortError;
use crate::ports::control::{CompiledWorld, ModelIdentity};
use crate::ports::store::SupportBins;
use crate::rows::{FindingBatch, ProducerRows};
use crate::run_error::RunError;
use oxy_airdynamic_wire::codes::{PredictionSource, WorldKind};
use oxy_airdynamic_wire::world::{ProducerDef, ProducerSource, WorldDef};
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

mod decision_rows;
mod leak;
mod plan;
mod pull;
mod record;
pub mod route;
mod run_id;
mod support_at;

pub use pull::{L2Out, PullCall, pull};
pub(crate) use record::plan_decisions;
pub use record::{RecordCall, record_decisions, record_predictions};
pub use run_id::{IngestKey, decision_payload, ingest_run_id, prediction_payload};

/// The most rows one host-op or HTTP call may record. The warehouse pull is uncapped.
pub const MAX_RECORD_ROWS: usize = 10_000;

/// Every model identity the rows name, sorted and deduped.
pub fn identities(world: &str, rows: &ProducerRows) -> Vec<ModelIdentity> {
    let mut ids: Vec<ModelIdentity> = rows
        .model_version
        .iter()
        .zip(&rows.config_hash)
        .map(|(v, c)| identity(world, &rows.producer, v, c))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

fn identity(
    world: &str,
    producer: &Arc<str>,
    version: &Arc<str>,
    hash: &Arc<str>,
) -> ModelIdentity {
    ModelIdentity {
        world: Arc::from(world),
        producer: producer.clone(),
        model_version: version.clone(),
        config_hash: hash.clone(),
    }
}

fn refused(reason: String) -> RunError {
    RunError::Port(PortError::Refused(reason))
}

fn producer_def<'d>(def: &'d WorldDef, name: &str) -> Result<&'d ProducerDef, RunError> {
    def.producers
        .iter()
        .find(|p| p.name == name)
        .ok_or_else(|| {
            refused(format!(
                "producer `{name}` is not declared in world `{}`",
                def.name
            ))
        })
}

fn produces(p: &ProducerDef, target: &str) -> bool {
    p.targets.iter().flatten().any(|t| t == target) || p.target.as_deref() == Some(target)
}

/// The producer is declared in the world, and every row's target is one of its targets. Pure,
/// so the I/O half runs it before any read or registry write: a refused call leaves no
/// registry row (design §11.1, the writer's order).
pub fn check_declared(def: &WorldDef, rows: &ProducerRows) -> Result<(), RunError> {
    let p = producer_def(def, &rows.producer)?;
    let stray = rows
        .target
        .iter()
        .find(|t| !produces(p, &t.0) || !def.targets.iter().any(|d| d.name.as_str() == &*t.0));
    match stray {
        Some(t) => Err(refused(format!(
            "producer `{}` does not produce target `{}` in world `{}`",
            p.name, t.0, def.name
        ))),
        None => Ok(()),
    }
}

/// The rows' producer is declared with the source kind of the door they came through: a push
/// door (`host_op`, `http`) takes only `source: push` producers, the warehouse pull only
/// `source: warehouse` ones. No producer is declared for any other source. Pure, run beside
/// [`check_declared`] before any read or registry write.
pub fn check_source(
    def: &WorldDef,
    rows: &ProducerRows,
    source: PredictionSource,
) -> Result<(), RunError> {
    let p = producer_def(def, &rows.producer)?;
    let want = match source {
        PredictionSource::HostOp | PredictionSource::Http | PredictionSource::Oxygen => {
            Some(ProducerSource::Push)
        }
        PredictionSource::Warehouse => Some(ProducerSource::Warehouse),
        PredictionSource::Twin => None,
    };
    if want == Some(p.source) {
        return Ok(());
    }
    let declared = match p.source {
        ProducerSource::Push => "push",
        ProducerSource::Warehouse => "warehouse",
    };
    Err(refused(format!(
        "producer `{}` is declared `source: {declared}` in world `{}`; a `{}` call cannot record it",
        p.name,
        def.name,
        source.as_str()
    )))
}

/// One record call: the compiled world, its kind, and the rows as the producer handed them in.
#[derive(Debug, Clone, Copy)]
pub struct RecordInput<'a> {
    pub def: &'a CompiledWorld,
    pub world_kind: WorldKind,
    pub rows: &'a ProducerRows,
    pub ctx: &'a RecordContext<'a>,
}

/// What the I/O half read for the call.
#[derive(Debug, Clone, Copy)]
pub struct RecordContext<'a> {
    /// State at issue for the rows' series (see the module doc).
    pub state: &'a StateBatch,
    /// Support bins per (producer, model version).
    pub support: &'a [SupportBins],
    /// The newest committed version of each prediction the rows name.
    pub existing: &'a [PredictionBatch],
    /// The registry's id per identity. Every accepted row's identity needs one (a missing one
    /// is `KernelError::InvalidRow`, never a nil id); [`checked_identities`] lists exactly the
    /// identities that can be accepted.
    pub model_ids: &'a BTreeMap<ModelIdentity, Uuid>,
    /// The call's `recorded_at`, from the clock.
    pub now_us: i64,
}

/// What one record call appends. `rejected` indexes the incoming rows.
#[derive(Debug, Clone, Default)]
pub struct RecordPlan {
    /// One batch per level grid, rows sorted by `prediction_id`.
    pub accepted: Vec<PredictionBatch>,
    /// The accepted rows' own features, as state values at the issue step.
    pub state: StateBatch,
    pub rejected: Vec<RowIssue>,
    /// Re-sent rows equal to their committed version: dropped, never re-appended.
    pub unchanged: u32,
    pub findings: FindingBatch,
}

/// Plans one record call (design §11.1). A producer or target the world does not declare
/// refuses the whole call; every other problem is a row issue.
pub fn plan_record(i: &RecordInput) -> Result<RecordPlan, RunError> {
    plan::plan(i)
}

/// The identities of the rows that pass [`check_declared`] and the row-local checks
/// (duplicate ids, quantiles, scalars, horizon, leak), sorted and deduped: what the I/O half
/// upserts before [`plan_record`], so no refused row leaves a registry row. Pure; reads no state, bins or history.
pub fn checked_identities(
    def: &CompiledWorld,
    world_kind: WorldKind,
    rows: &ProducerRows,
) -> Result<Vec<ModelIdentity>, RunError> {
    with_no_context(def, world_kind, rows, plan::checked)
}

/// Per row, its series and prediction id. Pure, like [`checked_identities`].
fn row_keys(
    def: &CompiledWorld,
    world_kind: WorldKind,
    rows: &ProducerRows,
) -> Result<Vec<(SeriesKey, [u8; 16])>, RunError> {
    with_no_context(def, world_kind, rows, plan::keys)
}

/// Runs `f` over the rows with an empty context: no state, bins, history or ids.
fn with_no_context<T>(
    def: &CompiledWorld,
    world_kind: WorldKind,
    rows: &ProducerRows,
    f: impl FnOnce(&RecordInput) -> Result<T, RunError>,
) -> Result<T, RunError> {
    let (state, model_ids) = (StateBatch::default(), BTreeMap::new());
    let ctx = RecordContext {
        state: &state,
        support: &[],
        existing: &[],
        model_ids: &model_ids,
        now_us: 0,
    };
    f(&RecordInput {
        def,
        world_kind,
        rows,
        ctx: &ctx,
    })
}
