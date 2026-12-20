//! The writer's I/O half (design §11.1): one host-op or HTTP call records predictions or
//! decisions as one ingest run. The order is fixed:
//!
//! 1. the pure gates: the row cap (not for the warehouse source), the call's world,
//!    `check_declared` and `checked_identities`, so a refused call writes nothing (no
//!    registry row, no append, no commit);
//! 2. the reads: support bins, state at issue, the rows' committed history;
//! 3. `registry.upsert` of exactly the checked identities;
//! 4. `plan_record`, then `append`, `commit` and the ledger's check summary.
//!
//! The clock is read once per call: that one instant is `recorded_at`, the run's write time,
//! its commit time and an input of its run id, with the call's whole input (`run_id`).

use super::decision_rows::{decision_key, decisions_declared, live_decisions};
use super::run_id::{IngestKey, decision_payload, ingest_run_id, prediction_payload};
use super::{
    MAX_RECORD_ROWS, RecordContext, RecordInput, check_declared, check_source, checked_identities,
    plan_record, row_keys,
};
use crate::batch::{
    ActionBatch, DecisionBatch, DetectionBatch, FeatureId, ObservationBatch, PredictionBatch,
    RunStamp, ScoreBatch, SeriesKey, StateBatch,
};
use crate::checks::decision_mutations;
use crate::observation::world_state_features;
use crate::ports::control::{CompiledWorld, ModelIdentity, ModelRegistry};
use crate::ports::store::{CommitInfo, DecisionKey, RunKind, RunRef, StateQuery, SupportBins};
use crate::ports::{PortError, RecordOutcome, RecordPorts, RecordTarget};
use crate::rows::{
    DecisionRows, Finding, FindingBatch, ProducerRows, RunRows, ScoreLevels, summarize,
};
use crate::run_error::RunError;
use oxy_airdynamic_wire::codes::{CheckCode, PredictionSource, WorldKind};
use oxy_airdynamic_wire::world::WorldDef;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use uuid::Uuid;

/// One record call: where it writes, the compiled world and its kind, and the source written
/// to `predictions.source`.
#[derive(Debug, Clone, Copy)]
pub struct RecordCall<'a> {
    pub at: &'a RecordTarget,
    pub world: &'a CompiledWorld,
    pub world_kind: WorldKind,
    pub source: PredictionSource,
}

/// The pure gates every record call passes before any I/O: the row cap (the warehouse pull is
/// uncapped) and a world that matches the call's target.
fn gate(c: &RecordCall<'_>, n: usize) -> Result<(), RunError> {
    if c.source != PredictionSource::Warehouse && n > MAX_RECORD_ROWS {
        return Err(PortError::TooMany {
            got: n,
            max: MAX_RECORD_ROWS,
        }
        .into());
    }
    if c.at.world != c.world.def.name {
        return Err(PortError::Refused(format!(
            "the call is for world `{}`, but the compiled world is `{}`",
            c.at.world, c.world.def.name
        ))
        .into());
    }
    Ok(())
}

/// The ingest run: its id from the call's whole input, stamped with the world's revision, no
/// module build, this kernel.
fn ingest_ref(c: &RecordCall<'_>, now_us: i64, payload: &[u8]) -> RunRef {
    let run_id = ingest_run_id(&IngestKey {
        workspace_id: c.at.workspace_id,
        world: &c.world.def.name,
        world_kind: c.world_kind,
        source: c.source,
        now_us,
        payload,
    });
    RunRef {
        run_id,
        kind: RunKind::Ingest,
        workspace_id: c.at.workspace_id,
        world: Arc::from(c.world.def.name.as_str()),
        stamp: RunStamp {
            revision: c.world.revision.to_string(),
            module_build: String::new(),
            kernel: Arc::from(crate::KERNEL_VERSION),
            world_kind: c.world_kind,
        },
        source: c.source,
        written_at_us: now_us,
        grain: crate::run::world_grain(&c.world.def).ok(),
    }
}

/// What one ingest run writes; every other batch is empty.
struct Written<'a> {
    predictions: &'a [PredictionBatch],
    state: &'a StateBatch,
    decisions: &'a DecisionBatch,
    findings: &'a FindingBatch,
}

/// `append`, then `commit`, then the run's check summary to the ledger.
async fn write(p: &RecordPorts, run: &RunRef, w: &Written<'_>) -> Result<(), RunError> {
    let (observations, levels) = (ObservationBatch::default(), ScoreLevels::default());
    let scores = ScoreBatch::empty(run.stamp.clone());
    let (detection, actions) = (DetectionBatch::default(), ActionBatch::default());
    let rows = RunRows {
        observations: &observations,
        state: w.state,
        decisions: w.decisions,
        predictions: w.predictions,
        scores: &scores,
        levels: &levels,
        findings: w.findings,
        detection: &detection,
        actions: &actions,
    };
    p.store.append(run, &rows).await?;
    let info = CommitInfo {
        watermark: None,
        committed_at_us: run.written_at_us,
    };
    p.store.commit(run, &info).await?;
    p.ledger.record_checks(run, &summarize(w.findings)).await?;
    Ok(())
}

/// Upserts `ids` (no call for none) and maps each identity to its registry id.
pub(super) async fn model_ids(
    registry: &dyn ModelRegistry,
    workspace_id: Uuid,
    ids: Vec<ModelIdentity>,
) -> Result<BTreeMap<ModelIdentity, Uuid>, RunError> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let got = registry.upsert(workspace_id, &ids).await?;
    if got.len() != ids.len() {
        return Err(PortError::Refused(format!(
            "the registry answered {} ids for {} identities",
            got.len(),
            ids.len()
        ))
        .into());
    }
    Ok(ids.into_iter().zip(got).collect())
}

/// Every feature the bins name, marginal or in a pair, sorted and deduped.
fn bin_features(bins: &[SupportBins]) -> Vec<FeatureId> {
    let mut out = BTreeSet::new();
    for b in bins {
        out.extend(b.features.iter().cloned());
        for (a, c) in &b.pairs {
            out.insert(a.clone());
            out.insert(c.clone());
        }
    }
    out.into_iter().collect()
}

/// What a prediction call reads before it plans.
struct Read {
    support: Vec<SupportBins>,
    state: StateBatch,
    existing: Vec<PredictionBatch>,
}

/// The reads, in order: the producer's support bins, the state at each row's issue for the
/// features the bins name (none to read, no read), and the newest committed version of each
/// prediction the rows name.
async fn read(
    p: &RecordPorts,
    c: &RecordCall<'_>,
    rows: &ProducerRows,
    keys: &[(SeriesKey, [u8; 16])],
) -> Result<Read, RunError> {
    let (ws, world) = (c.at.workspace_id, c.world.def.name.as_str());
    let support = p
        .store
        .support(ws, world, std::slice::from_ref(&rows.producer))
        .await?;
    let features = bin_features(&support);
    let state = if features.is_empty() || rows.is_empty() {
        StateBatch::default()
    } else {
        let q = StateQuery {
            workspace_id: ws,
            world: Arc::from(world),
            world_kind: c.world_kind,
            series: keys.iter().map(|k| k.0.clone()).collect(),
            features,
            as_of_us: rows.issued_at.clone(),
        };
        p.store.state_at(&q).await?
    };
    let ids: Vec<[u8; 16]> = keys.iter().map(|k| k.1).collect();
    let existing = p.store.predictions_by_id(ws, world, &ids).await?;
    Ok(Read {
        support,
        state,
        existing,
    })
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Records a producer's rows (design §11.1) as one ingest run. More than
/// [`MAX_RECORD_ROWS`] rows is `PortError::TooMany`, unless the source is the warehouse. A
/// producer or target the world does not declare, or a producer declared with another source
/// kind ([`check_source`]), refuses the call before any I/O. `accepted`
/// counts the rows appended plus the unchanged re-sends.
pub async fn record_predictions(
    p: &RecordPorts,
    c: &RecordCall<'_>,
    rows: ProducerRows,
) -> Result<RecordOutcome, RunError> {
    gate(c, rows.len())?;
    let now_us = p.clock.now_us();
    check_declared(&c.world.def, &rows)?;
    check_source(&c.world.def, &rows, c.source)?;
    let checked = checked_identities(c.world, c.world_kind, &rows)?;
    let keys = row_keys(c.world, c.world_kind, &rows)?;
    let read = read(p, c, &rows, &keys).await?;
    let ids = model_ids(&*p.registry, c.at.workspace_id, checked).await?;
    let ctx = RecordContext {
        state: &read.state,
        support: &read.support,
        existing: &read.existing,
        model_ids: &ids,
        now_us,
    };
    let plan = plan_record(&RecordInput {
        def: c.world,
        world_kind: c.world_kind,
        rows: &rows,
        ctx: &ctx,
    })?;
    let run = ingest_ref(c, now_us, &prediction_payload(&rows));
    let state = producer_only(&c.world.def, &plan.state);
    let written = Written {
        predictions: &plan.accepted,
        state: &state,
        decisions: &DecisionBatch::default(),
        findings: &plan.findings,
    };
    write(p, &run, &written).await?;
    let appended: usize = plan.accepted.iter().map(PredictionBatch::len).sum();
    Ok(RecordOutcome {
        accepted: count(appended).saturating_add(plan.unchanged),
        rejected: plan.rejected,
    })
}

/// `state` without the features any stage declares: world state is L1's record, so a push
/// writer never writes it (one owner per key), only the producer's own features.
fn producer_only(def: &WorldDef, state: &StateBatch) -> StateBatch {
    let world = world_state_features(def);
    let mut out = StateBatch::default();
    for i in (0..state.len()).filter(|&i| !world.contains(&*state.feature[i].0)) {
        out.series.push(state.series[i].clone());
        out.t.push(state.t[i]);
        out.feature.push(state.feature[i].clone());
        out.value.push(state.value[i]);
        out.available_at.push(state.available_at[i]);
    }
    out
}

/// Records decisions as one ingest run. A series outside the world or an undeclared action
/// refuses the whole call before any I/O. A row with a non-finite number is rejected
/// (`NanValue`). Every other row is merged with the committed versions of its key (read with
/// `decisions_by_key`), and appended only when its `taken` differs from the key's latest
/// version: a re-send appends nothing. Every version is kept; the first-seen one is never
/// rewritten. An appended row that changes a key's `taken` is flagged `mutated`, with one
/// `MutatedDecision` finding per key. One call appends at most one row per key: bit-identical
/// rows collapse to the first, and rows of one key that differ are all rejected
/// (`DuplicateId`). `accepted` counts every row not rejected.
pub async fn record_decisions(
    p: &RecordPorts,
    c: &RecordCall<'_>,
    rows: DecisionRows,
) -> Result<RecordOutcome, RunError> {
    gate(c, rows.len())?;
    rows.check_shape()?;
    decisions_declared(&c.world.def, &rows)?;
    let now_us = p.clock.now_us();
    let (live, rejected) = live_decisions(&rows)?;
    let keys: Vec<DecisionKey> = live
        .iter()
        .map(|&r| decision_key(&rows, r))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let (ws, world) = (c.at.workspace_id, c.world.def.name.as_str());
    let committed = p
        .store
        .decisions_by_key(ws, world, c.world_kind, &keys)
        .await?;
    let plan = plan_decisions(&committed, &rows, &live, now_us)?;
    let run = ingest_ref(c, now_us, &decision_payload(&rows));
    let written = Written {
        predictions: &[],
        state: &StateBatch::default(),
        decisions: &plan.append,
        findings: &plan.findings,
    };
    write(p, &run, &written).await?;
    Ok(RecordOutcome {
        accepted: count(rows.len() - rejected.len()),
        rejected,
    })
}

/// Where a merged decision version comes from: committed row `j`, or incoming row `r`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Src {
    Committed(usize),
    New(usize),
}

pub(crate) struct DecisionPlan {
    pub(crate) append: DecisionBatch,
    pub(crate) findings: FindingBatch,
}

/// The committed versions and the incoming rows (stamped `now_us`) of each key, sorted by
/// (key, `recorded_at`), committed first on a tie, incoming in row order.
fn merged(
    committed: &DecisionBatch,
    rows: &DecisionRows,
    live: &[usize],
    now_us: i64,
) -> Vec<(DecisionKey, i64, Src)> {
    let old = (0..committed.len()).map(|j| {
        let key = DecisionKey {
            series: committed.series[j].clone(),
            t: committed.t[j],
            action: committed.action[j].clone(),
        };
        (key, committed.recorded_at[j], Src::Committed(j))
    });
    let new = live
        .iter()
        .map(|&r| (decision_key(rows, r), now_us, Src::New(r)));
    let mut all: Vec<_> = old.chain(new).collect();
    all.sort();
    all
}

/// Runs `decision_mutations` over committed ⊕ new and keeps the incoming versions whose
/// `taken` differs from their key's latest version. Every `taken` in `live` must be finite.
/// Shared with L1's warehouse decisions (`crate::observation`).
pub(crate) fn plan_decisions(
    committed: &DecisionBatch,
    rows: &DecisionRows,
    live: &[usize],
    now_us: i64,
) -> Result<DecisionPlan, RunError> {
    let all = merged(committed, rows, live, now_us);
    let taken_of = |s: Src| match s {
        Src::Committed(j) => committed.taken[j],
        Src::New(r) => rows.taken[r],
    };
    let mut key_idx = Vec::with_capacity(all.len());
    for (i, item) in all.iter().enumerate() {
        let next = match key_idx.last() {
            Some(&k) if all[i - 1].0 == item.0 => k,
            Some(&k) => k + 1,
            None => 0u32,
        };
        key_idx.push(next);
    }
    let recorded: Vec<i64> = all.iter().map(|a| a.1).collect();
    let taken: Vec<f64> = all.iter().map(|a| taken_of(a.2)).collect();
    let m = decision_mutations(&key_idx, &recorded, &taken)?;
    let mut plan = DecisionPlan {
        append: DecisionBatch::default(),
        findings: FindingBatch::default(),
    };
    let mut flagged = BTreeSet::new();
    for (i, (key, _, src)) in all.iter().enumerate() {
        let unchanged = i > 0 && key_idx[i - 1] == key_idx[i] && taken[i - 1] == taken[i];
        let Src::New(r) = *src else { continue };
        if unchanged {
            continue;
        }
        push_decision(
            &mut plan.append,
            rows,
            r,
            (now_us, m.first_seen[i], m.mutated[i]),
        );
        if m.mutated[i] && flagged.insert(key_idx[i]) {
            plan.findings.push(Finding {
                check: CheckCode::MutatedDecision,
                target: None,
                producer: None,
                series: Some(key.series.clone()),
                t: Some(key.t),
                count: 1,
                value: Some(rows.taken[r]),
            });
        }
    }
    Ok(plan)
}

/// Appends incoming row `r` with its (`recorded_at`, `first_seen`, `mutated`).
fn push_decision(out: &mut DecisionBatch, rows: &DecisionRows, r: usize, f: (i64, bool, bool)) {
    out.series.push(rows.series[r].clone());
    out.t.push(rows.t[r]);
    out.action.push(rows.action[r].clone());
    out.recommended.push(rows.recommended[r]);
    out.taken.push(rows.taken[r]);
    out.propensity.push(rows.propensity[r]);
    out.arm.push(rows.arm[r].clone());
    out.policy_version.push(rows.policy_version[r].clone());
    out.recorded_at.push(f.0);
    out.first_seen.push(f.1);
    out.mutated.push(f.2);
}
