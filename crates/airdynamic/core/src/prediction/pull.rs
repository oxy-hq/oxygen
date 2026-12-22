//! The warehouse pull, a score run's L2 step (design §11.1, §11.2 step 5). It reads no
//! Airhouse: the run's one committed read (`prior`) and L1's state are its whole history.
//!
//! Per `source: warehouse` producer, in declaration order:
//! 1. `semantic.rows` over `t ∈ [from, to]`: the producer's `rows`, `issued_at` and
//!    `model_version` columns;
//! 2. `module.ingest`, then `check_declared` and `check_source` (rows named for a `source:
//!    push` producer refuse the run);
//! 3. `registry.upsert` of the checked identities, then `plan_record` with
//!    `state = prior.state ⊕ l1_state` and `support` and `existing` from `prior`.
//!
//! The pull draws no feature from state for the leak check: a pulled row leaks only when its
//! own feature carries an `available_at` after `issued_at`. Support state is `plan_record`'s
//! as-of read (the latest value available at or before `issued_at`, else fail closed).
//! No pulled row is dropped. One issued before the run's state range
//! (`step_start(from − max(scoring.horizons))`, which bounds only the state read) goes through
//! `plan_record` like any other: already recorded, it is `Unchanged` by first-seen; new, it is
//! recorded out of support with `StateMissing` when its issue-step state was not read.

use super::record::model_ids;
use super::{
    RecordContext, RecordInput, check_declared, check_source, checked_identities, plan_record,
};
use crate::batch::{PredictionBatch, StateBatch};
use crate::ports::Ports;
use crate::ports::control::{CompiledWorld, ModuleBuild};
use crate::ports::module::{ModuleCall, WorldContext, WorldParams, module_seed};
use crate::ports::semantic::{RowQuery, StageRows};
use crate::ports::store::{Prior, Window};
use crate::rows::{FindingBatch, ProducerRows};
use crate::run_error::RunError;
use oxy_airdynamic_wire::codes::{PredictionSource, WorldKind};
use oxy_airdynamic_wire::world::{ProducerDef, ProducerSource, StageDef};
use std::collections::BTreeSet;
use std::sync::Arc;
use uuid::Uuid;

/// What the pull adds to a score run's write.
#[derive(Debug, Clone, Default)]
pub struct L2Out {
    /// One batch per producer that recorded rows.
    pub predictions: Vec<PredictionBatch>,
    /// The recorded rows' own features, as state at their issue step.
    pub state: StateBatch,
    pub findings: FindingBatch,
}

/// One pull: the score run's world, build and window, L1's state, and the run's clock reading.
/// `workspace_id` and `world_kind` are the run's (the semantic query, the registry and the
/// prediction ids need them).
#[derive(Debug, Clone, Copy)]
pub struct PullCall<'a> {
    pub workspace_id: Uuid,
    pub world: &'a CompiledWorld,
    pub world_kind: WorldKind,
    pub build: &'a ModuleBuild,
    pub window: &'a Window,
    pub l1_state: &'a StateBatch,
    pub now_us: i64,
    /// The world's `params`, `ingest`'s `cx.params`.
    pub params: &'a WorldParams,
}

fn push_state(out: &mut StateBatch, s: &StateBatch) {
    out.series.extend(s.series.iter().cloned());
    out.t.extend(&s.t);
    out.feature.extend(s.feature.iter().cloned());
    out.value.extend(&s.value);
    out.available_at.extend(&s.available_at);
}

/// Pulls every warehouse producer's rows for the window (module doc). An inverted window
/// pulls nothing.
pub async fn pull(p: &Ports, c: &PullCall<'_>, prior: &Prior) -> Result<L2Out, RunError> {
    let mut out = L2Out::default();
    if c.window.to < c.window.from {
        return Ok(out);
    }
    let mut state = prior.state.clone();
    push_state(&mut state, c.l1_state);
    let def = &c.world.def;
    let warehouse = def
        .producers
        .iter()
        .filter(|p| p.source == ProducerSource::Warehouse);
    for producer in warehouse {
        let rows = fetch(p, c, producer).await?;
        rows.check_shape()?;
        check_declared(def, &rows)?;
        check_source(def, &rows, PredictionSource::Warehouse)?;
        let checked = checked_identities(c.world, c.world_kind, &rows)?;
        let ids = model_ids(&*p.registry, c.workspace_id, checked).await?;
        let ctx = RecordContext {
            state: &state,
            support: &prior.support,
            existing: &prior.predictions,
            model_ids: &ids,
            now_us: c.now_us,
        };
        let plan = plan_record(&RecordInput {
            def: c.world,
            world_kind: c.world_kind,
            rows: &rows,
            ctx: &ctx,
        })?;
        out.predictions.extend(plan.accepted);
        push_state(&mut out.state, &plan.state);
        out.findings.extend(plan.findings);
    }
    Ok(out)
}

fn stage_of<'d>(c: &PullCall<'d>, target: &str) -> Result<&'d StageDef, RunError> {
    let def = &c.world.def;
    def.targets
        .iter()
        .find(|t| t.name == target)
        .and_then(|t| def.stages.iter().find(|s| s.name == t.stage))
        .ok_or_else(|| super::refused(format!("target `{target}` has no stage")))
}

/// The producer's `rows`, `issued_at` and `model_version` columns over the window, through
/// `ingest`.
async fn fetch(
    p: &Ports,
    c: &PullCall<'_>,
    producer: &ProducerDef,
) -> Result<ProducerRows, RunError> {
    let target = producer.target.as_deref().ok_or_else(|| {
        super::refused(format!(
            "warehouse producer `{}` has no target",
            producer.name
        ))
    })?;
    let stage = stage_of(c, target)?;
    let mut measures: BTreeSet<String> = producer.rows.iter().flatten().cloned().collect();
    measures.extend(producer.issued_at.iter().cloned());
    measures.extend(producer.model_version.iter().cloned());
    let q = RowQuery {
        workspace_id: c.workspace_id,
        revision: c.world.revision.clone(),
        grain: stage.grain.clone(),
        measures: measures.into_iter().collect(),
        from: c.window.from,
        to: c.window.to,
    };
    let rows: StageRows = p.semantic.rows(&q).await?;
    let call = ModuleCall {
        def: &c.world.def,
        build: c.build,
        cx: WorldContext {
            params: c.params.clone(),
            stage: Arc::from(stage.name.as_str()),
            seed: module_seed(&c.world.def.name, &stage.name, c.window.to),
            settled_through: c.window.settled_through,
        },
    };
    Ok(p.module.ingest(&call, &producer.name, &rows).await?)
}
