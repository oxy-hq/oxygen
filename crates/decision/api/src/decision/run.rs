//! One attempt at a claimed run, from its definition to the terminal write it asks for.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use oxy_decision::{Candidate, DecisionError, DecisionSpec};
use oxy_surface_core::decision_seam::{DecisionCallError, DecisionModuleSession};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::airdynamic_record;
use super::backtest::{self, Plan};
use super::caps::{self, Caps, ServerCaps, Work};
use super::codec::{CurrentParameters, current_parameters_from_json, encode_candidates};
use super::definition::{self, Definition};
use super::engine::{self, EngineArgs, WALL_TIME_NOTHING, WALL_TIME_STOPPED};
use super::entities;
use super::executor::{Deps, deadline};
use super::hooks::{Arming, DbHooks, LOADER_ALLOWANCE, spawn_watchdog};
use super::inputs::{Built, budget, build, edges};
use super::locate::locate;
use super::measures::MeasureRows;
use super::payload::{DecisionRunPayload, Mode};
use super::pin::{self, Loaded, PinStep};
use super::store;
use errors::internal;
use oxy_decision::spec::MetricSpec;

pub(super) mod bound;
mod close;
pub(crate) mod errors;

/// The terminal write a run asks for.
#[derive(Debug)]
pub enum Closing {
    Done(store::Outcome),
    Partial(String, store::Outcome),
    Cancelled,
    Failed(String),
    /// The test-only fault hook fired: write nothing.
    Crashed,
    /// A fenced write was refused: a later claim holds the run, or it closed (DE-07). The
    /// attempt writes nothing more, as on a lost claim (DE-01).
    Superseded,
}

/// Everything before the module opens: `Err` is the closing it ends with.
struct Prepared {
    def: Definition,
    caps: Caps,
    entities: Vec<String>,
    candidates: Vec<Candidate>,
    row: entity::decision_runs::Model,
    /// The platform inputs' sources, notes and as-of times (a backtest's: its actuals).
    inputs: Built,
    /// A backtest's window, actuals and entities.
    backtest: Option<Plan>,
    /// The `measure:` metrics, compiled against the simulated rows.
    measures: Option<MeasureRows>,
    /// The `fitted` / `measured` edges' coefficients; their notes ride `inputs`' notes.
    coefficients: std::collections::BTreeMap<String, oxy_decision::causal::CoefficientRange>,
}

/// What the run's deadline needs, read from Postgres: its row, its definition and its caps.
struct Planned {
    row: entity::decision_runs::Model,
    started_at: chrono::DateTime<chrono::Utc>,
    def: Definition,
    caps: Caps,
    measures: Option<MeasureRows>,
}

async fn plan(deps: &Deps, p: &DecisionRunPayload) -> Result<Planned, Closing> {
    let failed = |e: String| Closing::Failed(e);
    let row = store::get_run(&deps.db, p.run_id)
        .await
        .map_err(|e| internal(p.run_id, "reading the run", e))?
        .ok_or_else(|| failed("the run row is gone".into()))?;
    let started_at = row.started_at.map_or_else(chrono::Utc::now, |t| t.to_utc());
    let mut def = definition::load(p.revision_id, &p.decision_name)
        .await
        .map_err(failed)?;
    let measures = measure_rows(deps, p, &def.spec).await.map_err(failed)?;
    // The request's held levers join the control schema's (`search:` leaving one out).
    def.spec.held.extend(p.hold.iter().cloned());
    let (caps, measures) = sized(deps, p, &def, measures);
    Ok(Planned {
        row,
        started_at,
        def,
        caps,
        measures,
    })
}

/// Everything before the module opens, under the run's stop (DE-06): the cancel throughout,
/// and once the caps say when the deadline is, the cut-off too ([`bound::prepare_cut`]).
/// The listing and the reads are where a warehouse can hang. Answers the deadline.
async fn prepare_or_stop(
    deps: &Deps,
    p: &DecisionRunPayload,
    cancel: &CancellationToken,
) -> Result<(Prepared, Instant), Closing> {
    let claimed = Instant::now();
    let planned = bound::until_stop(plan(deps, p), cancel, None)
        .await
        .map_err(|s| s.closing(0))??;
    let deadline = deadline(planned.started_at, planned.caps.wall_secs);
    let prior = planned.row.batches_done;
    let cut = bound::prepare_cut(deadline, claimed, prior);
    let prep = bound::until_stop(prepare(deps, p, planned), cancel, Some(cut))
        .await
        .map_err(|s| s.closing(prior))??;
    Ok((prep, deadline))
}

async fn prepare(
    deps: &Deps,
    p: &DecisionRunPayload,
    planned: Planned,
) -> Result<Prepared, Closing> {
    let failed = |e: String| Closing::Failed(e);
    let Planned {
        row,
        started_at,
        mut def,
        caps,
        measures,
    } = planned;
    let pinned = store::pinned_entities(&row).map_err(failed)?;
    let entities = entities_of(deps, p, &def.spec, pinned.as_ref())
        .await
        .map_err(failed)?;
    let candidates = encode_candidates(&def.spec, &p.candidates).map_err(failed)?;
    refuse_early(p, &def.spec, entities.len(), candidates.len(), &caps).map_err(failed)?;
    let read = read_all(deps, p, &mut def, entities, started_at)
        .await
        .map_err(failed)?;
    let Read {
        inputs,
        backtest,
        entities,
        coefficients,
    } = read;
    pin_once(deps, p.run_id, pinned.is_some(), &entities).await?;
    Ok(Prepared {
        def,
        caps,
        entities,
        candidates,
        row,
        inputs,
        backtest,
        measures,
        coefficients,
    })
}

/// Pin the run's entities on its first start, so a re-claim simulates the same entities and
/// the reach check asks about the ones the run covered, not the ones the topic holds today
/// (review F1).
async fn pin_once(
    deps: &Deps,
    run_id: uuid::Uuid,
    pinned: bool,
    entities: &[String],
) -> Result<(), Closing> {
    if pinned {
        return Ok(());
    }
    match store::pin_entities(&deps.db, deps.claimant(run_id), entities).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(Closing::Superseded),
        Err(e) => Err(internal(run_id, "pinning the run's entities", e)),
    }
}

/// What a run reads before the engine runs: its inputs, a backtest's plan, the entities it
/// simulates and the fitted or measured edges' coefficients.
struct Read {
    inputs: Built,
    backtest: Option<Plan>,
    entities: Vec<String>,
    coefficients: std::collections::BTreeMap<String, oxy_decision::causal::CoefficientRange>,
}

/// The inputs, then the edges' coefficients over the entities the run simulates: a backtest
/// replays only the entities its window can (ruling B14).
async fn read_all(
    deps: &Deps,
    p: &DecisionRunPayload,
    def: &mut Definition,
    entities: Vec<String>,
    started_at: chrono::DateTime<chrono::Utc>,
) -> Result<Read, String> {
    let (mut inputs, backtest) = read_inputs(deps, p, def, &entities, started_at).await?;
    let entities = backtest.as_ref().map_or(entities, |b| b.entities.clone());
    let edges = resolve_edges(deps, p, def, &entities, (started_at, backtest.as_ref())).await?;
    inputs.1.edges = edges.notes;
    Ok(Read {
        inputs,
        backtest,
        entities,
        coefficients: edges.ranges,
    })
}

/// The run's caps, and in a run's own process sized to its memory budget: batches as large
/// as the budget holds, and the measure sink's DuckDB held to half of it, spilling the rest
/// to disk.
fn sized(
    deps: &Deps,
    p: &DecisionRunPayload,
    def: &definition::Definition,
    measures: Option<MeasureRows>,
) -> (Caps, Option<MeasureRows>) {
    let caps = caps::effective(ServerCaps::from_env(), def.file.limits.clone(), p.budgets);
    let steps = usize::try_from(def.spec.horizon.length).unwrap_or(usize::MAX);
    let columns = measures
        .as_ref()
        .map_or(0, MeasureRows::columns_per_row_step);
    let caps = caps::sized_to_memory(caps, deps.memory_budget, steps, columns);
    let measures = measures.map(|m| m.with_memory_limit(deps.memory_budget.map(|b| b / 2)));
    (caps, measures)
}

/// The run's entities: the ones it pinned on its first start, else listed now. None is a
/// refusal.
async fn entities_of(
    deps: &Deps,
    p: &DecisionRunPayload,
    spec: &oxy_decision::DecisionSpec,
    pinned: Option<&Vec<String>>,
) -> Result<Vec<String>, String> {
    let entities = match pinned {
        Some(keys) => keys.clone(),
        None => (deps.entities)
            .list(p.workspace_id, p.revision_id, &spec.entities)
            .await
            .map_err(|e| {
                tracing::warn!(run_id = %p.run_id, error = %e, "decision run: listing entities failed");
                "listing the entities failed in the warehouse; the server log has its error"
                    .to_string()
            })?,
    };
    if entities.is_empty() {
        return Err(DecisionError::NoEntities.to_string());
    }
    Ok(entities)
}

/// The `measure:` metrics compiled against the simulated rows; the semantic model is
/// loaded only when the spec has one.
async fn measure_rows(
    deps: &Deps,
    p: &DecisionRunPayload,
    spec: &DecisionSpec,
) -> Result<Option<MeasureRows>, String> {
    let any = (spec.metrics.values()).any(|m| matches!(m, MetricSpec::Measure(_)));
    if !any {
        return Ok(None);
    }
    let layer = entities::load_layer(&deps.db, p.workspace_id, &deps.ports).await?;
    MeasureRows::build(spec, &layer).map_err(|e| e.to_string())
}

/// The `fitted` / `measured` edges' coefficients, as of the run's first claim (a resume
/// fits the same window) or, for a backtest, its window's start. Reads nothing when every
/// edge is `assumed`.
async fn resolve_edges(
    deps: &Deps,
    p: &DecisionRunPayload,
    def: &Definition,
    entities: &[String],
    (started_at, backtest): (chrono::DateTime<chrono::Utc>, Option<&Plan>),
) -> Result<edges::EdgeCoefficients, String> {
    use oxy_decision::spec::EdgeSource;
    if (def.spec.causal.iter()).all(|(_, e)| e.source == EdgeSource::Assumed) {
        return Ok(Default::default());
    }
    let as_of = backtest.map_or(started_at.naive_utc(), |b| b.grid.start);
    let series = (deps.series)(p.workspace_id);
    let resolved = edges::resolve(&def.spec, entities, series.as_ref(), as_of)
        .await
        .map_err(|e| errors::stored(&e))?;
    for (edge, note) in &resolved.notes {
        tracing::info!(run_id = %p.run_id, edge, %note, "decision run: causal edge resolved");
    }
    Ok(resolved)
}

/// What the caps refuse, refused before a series is read or fitted (review I6): the engine's
/// cells without the live values (a lower bound on [`caps::check`]'s count once they are
/// known, so nothing that check accepts is refused here), then the platform inputs' own work
/// ([`budget::check`]). A backtest counts its replay (one scenario over the window) and its
/// view (the file's scenarios over the window).
fn refuse_early(
    p: &DecisionRunPayload,
    spec: &DecisionSpec,
    entities: usize,
    candidates: usize,
    caps: &Caps,
) -> Result<(), String> {
    let window = match (p.mode, &p.window) {
        (Mode::Backtest, Some(w)) => Some(backtest::request::window_buckets(spec, w)?.len),
        _ => None,
    };
    let replay = window.map(|steps| backtest::replay_spec(spec, steps));
    let work = Work {
        entities,
        mode: p.mode,
        candidates,
        keep_detail: airdynamic_record::keep_detail(p, spec, window.is_some()),
        current: None,
    };
    caps::check(replay.as_ref().unwrap_or(spec), &work, caps).map_err(|r| r.0)?;
    budget::check(spec, entities, window, caps.max_cells).map_err(|r| r.0)
}

/// The platform inputs as of the run's first claim; a backtest's actuals over its window
/// instead, with `def` turned into the replay's (`backtest::prepare`).
async fn read_inputs(
    deps: &Deps,
    p: &DecisionRunPayload,
    def: &mut Definition,
    entities: &[String],
    started_at: chrono::DateTime<chrono::Utc>,
) -> Result<(Built, Option<Plan>), String> {
    let series = (deps.series)(p.workspace_id);
    let reader = series.as_ref();
    match (p.mode, &p.window) {
        (Mode::Backtest, Some(window)) => {
            backtest::prepare(reader, &mut def.spec, entities, window)
                .await
                .map(|(built, plan)| (built, Some(plan)))
                .map_err(|e| errors::stored(&e))
        }
        (Mode::Backtest, None) => Err("a backtest run carries no `window`".into()),
        _ => build::for_run(reader, &def.spec, entities, started_at)
            .await
            .map(|built| (built, None))
            .map_err(|e| errors::stored(&e)),
    }
}

/// A loader or open failure, read after the stop: a module the run stopped is not failed.
pub(super) fn stopped_or(
    cancel: &CancellationToken,
    deadline: Instant,
    prior_batches: i32,
    e: String,
) -> Closing {
    if cancel.is_cancelled() {
        return Closing::Cancelled;
    }
    if Instant::now() < deadline {
        return Closing::Failed(e);
    }
    wall_time(prior_batches)
}

/// Out of wall time before the engine ran: `partial`, with the batches earlier attempts
/// finished.
pub(super) fn wall_time(prior_batches: i32) -> Closing {
    // An earlier attempt's batches stand: say so rather than "no batch finished".
    let reason = match prior_batches {
        0 => WALL_TIME_NOTHING,
        _ => WALL_TIME_STOPPED,
    };
    let outcome = store::Outcome {
        batches_done: prior_batches,
        ..Default::default()
    };
    Closing::Partial(reason.into(), outcome)
}

type Session = Box<dyn DecisionModuleSession>;

/// What every step of one attempt shares.
struct Attempt<'a> {
    deps: &'a Deps,
    p: &'a DecisionRunPayload,
    cancel: &'a CancellationToken,
    deadline: Instant,
    /// Batches earlier attempts finished (the row's `batches_done` at claim).
    prior_batches: i32,
    /// Told at the engine's stop checks; arms the watchdog's deadline arm.
    engine_started: Arc<Notify>,
    /// Set by the hooks when a fenced write was refused (DE-07): the engine is cancelled,
    /// and the attempt ends [`Closing::Superseded`] however the engine ended.
    superseded: Arc<AtomicBool>,
}

impl Attempt<'_> {
    fn stopped_or(&self, e: String) -> Closing {
        stopped_or(self.cancel, self.deadline, self.prior_batches, e)
    }

    /// The engine's hooks for this attempt: its cancel token, its deadline, its run's rows.
    fn hooks(&self, batches_planned: Option<i32>) -> DbHooks {
        DbHooks {
            db: self.deps.db.clone(),
            who: self.deps.claimant(self.p.run_id),
            superseded: self.superseded.clone(),
            handle: tokio::runtime::Handle::current(),
            cancel: self.cancel.clone(),
            deadline: self.deadline,
            batches_done: 0,
            batches_planned,
            loaded: 0,
            saves: 0,
            level_bytes: None,
            fault: self.deps.fault.clone(),
            engine_started: self.engine_started.clone(),
        }
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Closing> {
    let span = tracing::Span::current();
    tokio::task::spawn_blocking(move || span.in_scope(f))
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "decision run: its thread panicked");
            Closing::Failed("the decision run's thread panicked; the server log has why".into())
        })
}

pub(super) async fn run(
    deps: &Deps,
    p: &DecisionRunPayload,
    cancel: &CancellationToken,
) -> Closing {
    match attempt(deps, p, cancel).await {
        Ok(c) | Err(c) => c,
    }
}

async fn attempt(
    deps: &Deps,
    p: &DecisionRunPayload,
    cancel: &CancellationToken,
) -> Result<Closing, Closing> {
    let (prep, deadline) = prepare_or_stop(deps, p, cancel).await?;
    if cancel.is_cancelled() {
        return Ok(Closing::Cancelled);
    }
    let mut req = locate(&deps.db, p).await.map_err(Closing::Failed)?;
    req.seed = prep.def.spec.seed;
    req.heap_mb = prep.caps.heap_mb;
    let opened = deps
        .host
        .open(req)
        .await
        .map_err(|e| stopped_or(cancel, deadline, prep.row.batches_done, e.to_string()))?;
    let engine_started = Arc::new(Notify::new());
    let arming = Arming {
        deadline,
        before_engine: Instant::now() + LOADER_ALLOWANCE,
        engine_started: engine_started.clone(),
    };
    let watchdog = spawn_watchdog(arming, cancel.clone(), opened.session.terminator());
    let a = Attempt {
        deps,
        p,
        cancel,
        deadline,
        prior_batches: prep.row.batches_done,
        engine_started,
        superseded: Arc::default(),
    };
    let closing = with_session(&a, prep, opened.session, &opened.module_hash).await;
    watchdog.abort();
    closing
}

/// The loaders, pinned or compared (ruling R-a4), then the engine.
async fn with_session(
    a: &Attempt<'_>,
    prep: Prepared,
    mut session: Session,
    module_hash: &str,
) -> Result<Closing, Closing> {
    let (deps, p) = (a.deps, a.p);
    let entities = prep.entities.clone();
    let opts = prep.backtest.as_ref().map(Plan::loader_opts);
    let (session, loaded) = blocking(move || {
        let loaded = pin::read_loaders(session.as_mut(), &entities, opts);
        (session, loaded)
    })
    .await?;
    let mut loaded: Loaded = loaded.map_err(|e: DecisionCallError| a.stopped_or(e.to_string()))?;
    // The platform's live values (the levers the listing apps own), folded in before the
    // answer is pinned.
    // A backtest's then-live values are its request's or its loader's as of the window.
    if prep.backtest.is_none() {
        let key = super::live::LiveKey {
            org_id: p.org_id,
            workspace_id: p.workspace_id,
            decision: &p.decision_name,
        };
        let spec = &prep.def.spec;
        super::live::fold_stored(
            &deps.db,
            key,
            (&p.apps, spec),
            &prep.entities,
            &mut loaded.current,
        )
        .await
        .map_err(Closing::Failed)?;
    }
    let mut now = pin::pinned(&prep.def, module_hash, &loaded);
    prep.inputs.2.merge_into(&mut now.inputs_as_of);
    if let Some(b) = &prep.backtest {
        b.merge_as_of(&mut now.inputs_as_of);
    }
    match pin::compare(&prep.row, &now) {
        PinStep::Store => match store::pin_inputs(&deps.db, deps.claimant(p.run_id), now).await {
            Ok(true) => {}
            Ok(false) => return Err(Closing::Superseded),
            Err(e) => return Err(internal(p.run_id, "pinning the run's inputs", e)),
        },
        PinStep::Same => {}
        PinStep::Changed(why) => return Err(Closing::Failed(why.to_string())),
    }
    let current = current_parameters_from_json(&prep.def.spec, &loaded.current)
        .map_err(|e| Closing::Failed(format!("`currentParameters` answered {e}")))?;
    // The request's `parameters`: a backtest's then-live values, an optimize's baseline
    // (start refuses them on `evaluate`).
    let current = backtest::then_live(&prep.def.spec, current, p.parameters.as_ref())
        .map_err(Closing::Failed)?;
    run_engine_phase(a, prep, session, loaded.initial, current).await
}

/// Caps, then the engine on a blocking thread, then the ending.
async fn run_engine_phase(
    a: &Attempt<'_>,
    prep: Prepared,
    session: Session,
    initial: serde_json::Value,
    current: CurrentParameters,
) -> Result<Closing, Closing> {
    let (deps, p) = (a.deps, a.p);
    // A backtest holds its detail for the report, and a recording run for Airdynamic.
    let keep_detail = airdynamic_record::keep_detail(p, &prep.def.spec, prep.backtest.is_some());
    let work = Work {
        entities: prep.entities.len(),
        mode: p.mode,
        candidates: prep.candidates.len(),
        keep_detail,
        current: current.values.as_ref(),
    };
    caps::check(&prep.def.spec, &work, &prep.caps).map_err(|r| Closing::Failed(r.0))?;
    let planned = p.mode.evaluates().then(|| {
        engine::evaluate_batches(
            prep.entities.len(),
            prep.def.spec.scenarios,
            prep.candidates.len() + 1,
            prep.caps.max_rows_per_batch,
        )
    });
    let mut hooks = a.hooks(planned);
    // A resume keeps showing what earlier attempts finished (review M7); its engine counts
    // up again as it reloads them.
    let who = deps.claimant(p.run_id);
    match store::record_progress(&deps.db, who, a.prior_batches, planned).await {
        Ok(true) => {}
        Ok(false) => return Err(Closing::Superseded),
        Err(e) => {
            tracing::warn!(run_id = %p.run_id, error = %e, "decision run: progress not recorded")
        }
    }
    let spec = prep.def.spec.clone();
    let (sources, notes, _, forecast) = prep.inputs;
    let args = EngineArgs {
        spec: prep.def.spec.clone(),
        entities: prep.entities,
        initial,
        current,
        mode: p.mode,
        candidates: prep.candidates,
        keep_detail: airdynamic_record::reads_rows(p, &prep.def.spec),
        caps: prep.caps,
        sources,
        forecast,
        measures: prep.measures,
        external_coefficients: prep.coefficients,
        observed: (prep.backtest.as_ref())
            .map(|b| b.actuals.observed.clone())
            .unwrap_or_default(),
    };
    let ran = blocking(move || {
        let r = engine::run_engine(args, session, &mut hooks);
        (r, hooks.batches_done, hooks.loaded)
    })
    .await?;
    close::finish(a, &spec, planned, ran, (notes, prep.backtest)).await
}
