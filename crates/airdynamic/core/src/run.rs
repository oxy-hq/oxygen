//! A score run (design §11.2), steps 1–6 and 10–11; L4 and L5 (steps 7–9) are stubbed until
//! phase 1b. [`run_world`] is a straight line of calls into the layer modules:
//!
//! 1. `ledger.claim` (`Busy` is retryable); `definitions.load` at the claim's revision (`None`
//!    is `NotCompiled`). A module world needs the claim's build (none is `NoBuild`, not
//!    retryable; one compiled against another `schema_hash` is `BuildMismatch`); an
//!    `observe: exact` world runs the [`BuiltinModule`] and never needs one (§9.3);
//! 2. [`window`] (pure; a mixed-grain world is refused here), then
//!    [`score_written_at`]: the run's one write time, recorded before any row is written. A
//!    `LeaseLost` stamp stops the run before it reads or appends anything;
//! 3. `store.committed`, once (the only Airhouse read);
//! 4. L1 [`observe`]; 5. L2 [`pull`]; 6. L3 [`score`];
//! 7. to 9. an empty `DetectionBatch` (its watermark the window's `to`) and an empty
//!    `ActionBatch`;
//! 10. `store.append` of one `RunRows` (state merged to one row per key: L1's value, then a
//!     committed key, then the pull's first row), then `effects.execute` (still called, with no effects);
//! 11. `store.commit`, `ledger.record_checks` of the L1 ⊕ L2 ⊕ L3 findings' summary, then
//!     `ledger.advance` to `max(window.to, claim.watermark)`. The summary is written once the
//!     marker exists and before the advance, so a run that loses its lease there still leaves
//!     its counts beside its committed rows; it answers `LeaseLost`.
//!
//! `run_world` reads the clock once for `now`: the window's `now`, L1's and the pull's `now_us`
//! and the warehouse issue range's end. The stamp reads it again under the claim; every row's
//! write time is the stamp (`RunRef`).
//!
//! A run that fails before the advance keeps its lease until it expires (no release call), so
//! its retries are `Busy` until then. A `record_checks` error after the commit fails the run
//! with its rows committed and no summary; the retry re-runs the window, and a re-run appends
//! nothing new, so its summary counts only what it finds then.
//!
//! L1 fetches the world's events but does not write them: events persist with L5 (action and events,
//! phase 1b), and this run's `RunRows` carries none.

use crate::KERNEL_VERSION;
use crate::batch::{
    ActionBatch, DetectionBatch, FeatureId, RunStamp, SeriesKey, StateBatch, TargetId,
};
use crate::error::{KResult, KernelError};
use crate::grain::{Grain, grain_of, step_start_utc_us, steps_ceil, to_step};
use crate::observation::{BuiltinModule, L1Call, L1Out, observe};
use crate::ports::Ports;
use crate::ports::control::{
    AdvanceOutcome, Claim, ClaimOutcome, CompiledWorld, ModuleBuild, ScoreJob, StampOutcome,
    score_written_at,
};
use crate::ports::module::world_params;
use crate::ports::store::{CommitInfo, Prior, ReadScope, RunKind, RunRef, Window};
use crate::prediction::{L2Out, PullCall, pull};
use crate::rows::{FindingBatch, RunRows, summarize};
use crate::run_error::RunError;
use crate::scoring::{L3Call, L3Out, score};
use oxy_airdynamic_wire::codes::PredictionSource;
use oxy_airdynamic_wire::world::WorldDef;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

/// The world's one grain: every stage must share its step and timezone until the twin phase
/// (design §15, Call 57), so a mixed-grain world, or one with no stage, is `Param`.
pub fn world_grain(def: &WorldDef) -> KResult<Grain> {
    let mut grains = def.stages.iter().map(|s| grain_of(&s.grain));
    let first = grains
        .next()
        .ok_or(KernelError::Param("a world needs at least one stage"))??;
    for g in grains {
        if g? != first {
            return Err(KernelError::Param(
                "every stage of a world must share one step and timezone",
            ));
        }
    }
    Ok(first)
}

fn micros(d: Duration) -> i64 {
    i64::try_from(d.as_micros()).unwrap_or(i64::MAX)
}

/// The run's window (design §11.2 step 2), in the world's grain steps: `to = to_step(now − observation_lag)`,
/// `settled_through = to_step(now − settle_after)`. The lookback is `restatement_lookback`, or
/// `settle_after` when it is unset, in whole steps rounded up; `from` is `force_from`, else
/// `watermark − lookback`, else (the first run) `to − lookback`. A window may come out inverted
/// (`to < from`), which every layer reads as empty.
///
/// The lags are UTC durations subtracted from `now` before `to_step` in the world's zone (the
/// spec's literal rule): across a DST change `to` is not always the local calendar's
/// "yesterday".
pub fn window(
    def: &WorldDef,
    watermark: Option<i64>,
    force_from: Option<i64>,
    now_us: i64,
) -> KResult<Window> {
    let g = world_grain(def)?;
    Ok(window_in(&g, def, watermark, force_from, now_us))
}

/// [`window`] in the world's already resolved grain.
fn window_in(
    g: &Grain,
    def: &WorldDef,
    watermark: Option<i64>,
    force_from: Option<i64>,
    now_us: i64,
) -> Window {
    let s = &def.scoring;
    let to = to_step(g, now_us.saturating_sub(micros(s.observation_lag)));
    let settled_through = to_step(g, now_us.saturating_sub(micros(s.settle_after)));
    let lookback = steps_ceil(g, s.restatement_lookback.unwrap_or(s.settle_after));
    let from = force_from.unwrap_or_else(|| watermark.unwrap_or(to).saturating_sub(lookback));
    Window {
        from,
        to,
        settled_through,
    }
}

/// The step-3 read's scope: observations and scores from `from − season` (the longest season
/// of any stage, else `from`), the warehouse issue range
/// `[step_start(from − max(scoring.horizons)), now]`, and the `first_seen` targets.
fn read_scope(r: &Run<'_>) -> ReadScope {
    let (job, def, window) = (r.job, &r.world.def, r.window);
    let season = def.stages.iter().filter_map(|s| s.season).max();
    let horizon = def.scoring.horizons.iter().copied().max().unwrap_or(0);
    let mut first_seen: Vec<TargetId> = def
        .targets
        .iter()
        .filter(|t| t.first_seen)
        .map(|t| TargetId::from(t.name.as_str()))
        .collect();
    first_seen.sort();
    ReadScope {
        workspace_id: job.workspace_id,
        world: job.world.clone(),
        world_kind: job.world_kind,
        window,
        obs_from: window.from.saturating_sub(season.map_or(0, i64::from)),
        warehouse_issued_from_us: step_start_utc_us(
            &r.grain,
            window.from.saturating_sub(i64::from(horizon)),
        ),
        warehouse_issued_to_us: r.now_us,
        first_seen,
    }
}

/// Step 1: the claim and the compiled world it names.
async fn resolve(
    p: &Ports,
    job: &ScoreJob,
) -> Result<(Claim, CompiledWorld, ModuleBuild), RunError> {
    let claim = match p.ledger.claim(job).await? {
        ClaimOutcome::Claimed(c) => c,
        ClaimOutcome::Busy { retry_after_us } => return Err(RunError::Busy { retry_after_us }),
    };
    let world = p
        .definitions
        .load(job.workspace_id, &claim.revision, &job.world)
        .await?
        .ok_or_else(|| RunError::NotCompiled {
            revision: claim.revision.clone(),
        })?;
    let build = build_of(job, &claim, &world)?;
    Ok((claim, world, build))
}

/// The build the run scores with: the built-in one for an `observe: exact` world, else the
/// claim's, which must match the compiled schema.
fn build_of(job: &ScoreJob, claim: &Claim, world: &CompiledWorld) -> Result<ModuleBuild, RunError> {
    if world.def.observe.is_some() {
        return Ok(ModuleBuild::builtin(world.schema_hash));
    }
    let build = claim.build.clone().ok_or_else(|| RunError::NoBuild {
        world: job.world.clone(),
    })?;
    if world.schema_hash != build.schema_hash {
        return Err(RunError::BuildMismatch {
            build: build.id,
            expected: world.schema_hash,
            got: build.schema_hash,
        });
    }
    Ok(build)
}

/// The run's write time, under the claim; `LeaseLost` stops the run before any write.
async fn written_at(p: &Ports, job: &ScoreJob, claim: &Claim) -> Result<i64, RunError> {
    match score_written_at(&*p.ledger, &*p.clock, job, claim).await? {
        StampOutcome::Stamped(at) => Ok(at),
        StampOutcome::LeaseLost => Err(RunError::LeaseLost),
    }
}

/// One run's resolved inputs.
struct Run<'a> {
    job: &'a ScoreJob,
    claim: &'a Claim,
    world: &'a CompiledWorld,
    build: &'a ModuleBuild,
    grain: Grain,
    window: Window,
    now_us: i64,
    run: RunRef,
}

/// What steps 4–6 produce.
struct Layers {
    prior: Prior,
    l1: L1Out,
    l2: L2Out,
    l3: L3Out,
}

/// Steps 3–6: the one committed read, then L1, the pull and L3.
async fn layers(p: &Ports, r: &Run<'_>) -> Result<Layers, RunError> {
    let scope = read_scope(r);
    let prior = p.store.committed(&scope).await?;
    let params = world_params(&r.world.def);
    let l1 = observe(
        p,
        &L1Call {
            workspace_id: r.job.workspace_id,
            world: r.world,
            build: r.build,
            window: &r.window,
            prior: &prior,
            now_us: r.now_us,
            params: &params,
        },
    )
    .await?;
    let pull_call = PullCall {
        workspace_id: r.job.workspace_id,
        world: r.world,
        world_kind: r.job.world_kind,
        build: r.build,
        window: &r.window,
        l1_state: &l1.state,
        now_us: r.now_us,
        params: &params,
    };
    let l2 = pull(p, &pull_call, &prior).await?;
    let l3 = score(&L3Call {
        world: r.world,
        prior: &prior,
        l1: &l1,
        l2: &l2,
        stamp: &r.run.stamp,
        window: &r.window,
    })?;
    Ok(Layers { prior, l1, l2, l3 })
}

type StateKey<'s> = (&'s SeriesKey, i64, &'s FeatureId);

fn state_key(s: &StateBatch, i: usize) -> StateKey<'_> {
    (&s.series[i], s.t[i], &s.feature[i])
}

/// The state a run appends: one row per (series, t, feature), by one precedence: L1's rows
/// this run (the world's record), then a key already committed (`prior`: kept, never
/// re-written), then L2's rows, the first in L2's order for a new key.
/// L2 never writes a key the world already has, and its later rows for a key it already wrote
/// this run are dropped (their leak checks already ran on their own stamps). Two rows of one
/// key in one run would tie the store's dedupe (same `written_at`, same `run_id`).
///
/// L2's order is the pull's: producers in declaration order, each producer's state as
/// `plan_record` gives it, one row per key, the earliest available (several horizons issued
/// together share one issue-step key). So for a key new to the world this keeps the first
/// producer's earliest-available value, the rule `plan_record` applies within a producer.
/// Unlike a push writer, the pull may still write a world-state feature's key that L1 did
/// not (an issue step outside the window); a push writer never writes one.
fn merge_state(l1: &StateBatch, prior: &StateBatch, l2: &StateBatch) -> StateBatch {
    let mut seen: BTreeSet<StateKey<'_>> = (0..l1.len()).map(|i| state_key(l1, i)).collect();
    seen.extend((0..prior.len()).map(|i| state_key(prior, i)));
    let mut out = l1.clone();
    for i in 0..l2.len() {
        if !seen.insert(state_key(l2, i)) {
            continue;
        }
        out.series.push(l2.series[i].clone());
        out.t.push(l2.t[i]);
        out.feature.push(l2.feature[i].clone());
        out.value.push(l2.value[i]);
        out.available_at.push(l2.available_at[i]);
    }
    out
}

/// Steps 10–11: append, execute, commit, record the summary, advance.
async fn write(p: &Ports, r: &Run<'_>, l: Layers) -> Result<(), RunError> {
    let state = merge_state(&l.l1.state, &l.prior.state, &l.l2.state);
    let mut findings = FindingBatch::default();
    findings.extend(l.l1.findings);
    findings.extend(l.l2.findings);
    findings.extend(l.l3.findings);
    let detection = DetectionBatch {
        watermark: r.window.to,
        ..DetectionBatch::default()
    };
    let actions = ActionBatch::default();
    let rows = RunRows {
        observations: &l.l1.observations,
        state: &state,
        decisions: &l.l1.decisions,
        predictions: &l.l2.predictions,
        scores: &l.l3.scores,
        levels: &l.l3.levels,
        findings: &findings,
        detection: &detection,
        actions: &actions,
    };
    p.store.append(&r.run, &rows).await?;
    p.effects.execute(&r.run, &actions.effects).await?;
    let watermark = r
        .claim
        .watermark
        .map_or(r.window.to, |w| w.max(r.window.to));
    let info = CommitInfo {
        watermark: Some(watermark),
        committed_at_us: r.run.written_at_us,
    };
    p.store.commit(&r.run, &info).await?;
    p.ledger
        .record_checks(&r.run, &summarize(&findings))
        .await?;
    match p.ledger.advance(r.job, r.claim, watermark).await? {
        AdvanceOutcome::Advanced => Ok(()),
        AdvanceOutcome::LeaseLost => Err(RunError::LeaseLost),
    }
}

/// One score run of `job`'s world (module doc). Returns the run's stamp: (revision, build id,
/// [`KERNEL_VERSION`], `world_kind`).
pub async fn run_world(p: &Ports, job: &ScoreJob) -> Result<RunStamp, RunError> {
    let (claim, world, build) = resolve(p, job).await?;
    let exact_ports;
    let p = if world.def.observe.is_some() {
        exact_ports = Ports {
            module: Arc::new(BuiltinModule),
            ..p.clone()
        };
        &exact_ports
    } else {
        p
    };
    let now_us = p.clock.now_us();
    let grain = world_grain(&world.def)?;
    let window = window_in(&grain, &world.def, claim.watermark, job.force_from, now_us);
    let written_at_us = written_at(p, job, &claim).await?;
    let stamp = RunStamp {
        revision: claim.revision.to_string(),
        module_build: build.id.to_string(),
        kernel: Arc::from(KERNEL_VERSION),
        world_kind: job.world_kind,
    };
    let r = Run {
        job,
        claim: &claim,
        world: &world,
        build: &build,
        grain,
        window,
        now_us,
        run: RunRef {
            run_id: claim.run_id.clone(),
            kind: RunKind::Score,
            workspace_id: job.workspace_id,
            world: job.world.clone(),
            stamp: stamp.clone(),
            source: PredictionSource::Warehouse,
            written_at_us,
            grain: Some(grain),
        },
    };
    let l = layers(p, &r).await?;
    write(p, &r, l).await?;
    Ok(stamp)
}
