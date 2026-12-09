//! Reading a decision run back, cancelling it, and reading its detail: what the poll,
//! cancel and detail routes call. Every read is scoped to the workspace the request names:
//! a run of another workspace is not found.

use std::collections::BTreeMap;

use entity::decision_runs;
use oxy_decision::DetailRow;
use sea_orm::{ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::detail::{DetailFilter, DetailSink, DetailStatus, NO_SINK};
use super::detail_airhouse::{MAX_READ_ROWS, NO_AIRHOUSE};
use super::payload::RunEnvironment;
use super::reach::{Coverage, EntityScope};
use super::span::RunSpan;
use super::start::{may_open_any, may_publish};
use super::{reconcile, store};

/// The run row, when it belongs to `workspace_id`. A claimable run whose task has ended is
/// closed `failed` first ([`reconcile`]), so no reader sees a lost run as live.
pub async fn load_run(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    run_id: Uuid,
) -> Result<Option<decision_runs::Model>, DbErr> {
    let find = || {
        decision_runs::Entity::find_by_id(run_id)
            .filter(decision_runs::Column::WorkspaceId.eq(workspace_id))
            .one(db)
    };
    let Some(run) = find().await? else {
        return Ok(None);
    };
    if !store::CLAIMABLE.contains(&run.status.as_str())
        || reconcile::close_lost(db, workspace_id, Some(run_id)).await? == 0
    {
        return Ok(Some(run));
    }
    find().await
}

/// The apps a run is open to: the app that started it, then the apps that listed the
/// decision when it started (`apps`; `shares` on a run an earlier build queued), each once.
pub fn run_apps(run: &decision_runs::Model) -> Vec<String> {
    let listed = ["apps", "shares"]
        .iter()
        .filter_map(|k| run.request.get(*k)?.as_array())
        .flatten()
        .filter_map(|s| s.get("app")?.as_str().map(String::from));
    let mut out: Vec<String> = Vec::new();
    for app in run.app_slug.clone().into_iter().chain(listed) {
        if !out.contains(&app) {
            out.push(app);
        }
    }
    out
}

/// May `caller` see `run`: may they publish decisions in `org_id`, or open one of the
/// run's apps ([`run_apps`]) in the environment it ran in.
pub async fn may_see(
    apps: &dyn oxy_surface_core::decision_ports::DecisionApps,
    db: &DatabaseConnection,
    caller: &oxy_access::Caller,
    org_id: Uuid,
    run: &decision_runs::Model,
) -> Result<bool, DbErr> {
    if may_publish(apps, db, caller, org_id).await {
        return Ok(true);
    }
    let listed = run_apps(run);
    let env = match run.environment.as_deref() {
        Some("staging") => RunEnvironment::Staging,
        _ => RunEnvironment::Production,
    };
    may_open_any(apps, db, caller, &listed, (run.workspace_id, env)).await
}

#[derive(Debug, Serialize)]
pub struct Progress {
    pub batches_done: i32,
    pub batches_planned: Option<i32>,
}

/// What the run was computed from; `null` until the executor pins it on first start.
#[derive(Debug, Serialize)]
pub struct Hashes {
    pub spec: Option<String>,
    pub control_schema_revision: Option<String>,
    pub module: Option<String>,
    pub initial_state: Option<String>,
    pub current_parameters: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct RunSummary {
    pub run_id: Uuid,
    pub decision: String,
    pub app: Option<String>,
    /// The apps that listed the decision when the run started, and the levers each owns
    /// (`[{ app, levers }]`); `null` on a run no app listed.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub apps: Value,
    pub environment: Option<String>,
    pub mode: String,
    pub status: String,
    pub progress: Progress,
    pub hashes: Hashes,
    /// The `u64` seed as a decimal string (JSON numbers lose precision past 2^53); `null`
    /// until pinned.
    pub seed: Option<String>,
    pub partial_reason: Option<String>,
    pub detail_status: Option<String>,
    pub error: Option<String>,
    pub budgets: Value,
    pub inputs_as_of: Value,
    /// Per platform input: sampled independently, fitted without censoring, a declared
    /// spread, observable history steps, negative draws. `null` until the run closes.
    pub input_notes: Option<Value>,
    /// What the candidates' metric totals sum over: the entities simulated and the horizon.
    /// `null` before the run starts, for a backtest, or when the spec no longer loads.
    pub span: Option<RunSpan>,
    pub queued_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CandidateView {
    /// `null` when the ranking is withheld from a narrowed caller (ruling B15), except the
    /// baseline's 0.
    pub ordinal: Option<i32>,
    /// `null` when the ranking is withheld (ruling B15), except the baseline's `baseline`.
    pub role: Option<String>,
    pub parameters: Value,
    /// `null` when the ranking is withheld (ruling B15, review I2), except the baseline's: a
    /// halving search cuts candidates by rank, so fewer scenarios means ranked lower.
    pub scenarios_scored: Option<i32>,
    pub score: Value,
    pub metrics: Value,
    pub vs_baseline: Option<Value>,
}

/// `GET …/decisions/runs/{run_id}`.
#[derive(Debug, Serialize)]
pub struct RunView {
    pub run: RunSummary,
    pub candidates: Vec<CandidateView>,
    pub sensitivity: Option<Value>,
    /// A backtest's report (`super::backtest::compare`); `null` for every other mode.
    pub backtest: Option<Value>,
    /// `null` when nothing was withheld; else why the cross-entity aggregates (candidates'
    /// `score` / `metrics` / `vs_baseline`, sensitivity's entries, a backtest's `total` and
    /// `counterfactual`) were, in words ([`super::reach::NOTE_AGGREGATES_HIDDEN`], or
    /// [`super::reach::NOTE_AGGREGATES_UNCONFIRMED`] when the run's entities could not be
    /// listed).
    pub reach: Option<String>,
}

fn pinned(hash: &str) -> Option<String> {
    (!hash.is_empty()).then(|| hash.to_string())
}

/// The run's `apps`, or a run an earlier build queued's `shares` as `[{ app, levers }]`.
fn listed_apps(r: &decision_runs::Model) -> Value {
    if let Some(apps) = r.request.get("apps") {
        return apps.clone();
    }
    let Some(shares) = r.request.get("shares").and_then(Value::as_array) else {
        return Value::Null;
    };
    let listing: Vec<oxy_decision_wire::listing::Listing> = (shares.iter())
        .filter_map(|s| serde_json::from_value(s.clone()).ok())
        .collect();
    serde_json::to_value(listing).unwrap_or(Value::Null)
}

fn summary(r: &decision_runs::Model, span: Option<RunSpan>) -> RunSummary {
    RunSummary {
        run_id: r.run_id,
        decision: r.decision_name.clone(),
        app: r.app_slug.clone(),
        apps: listed_apps(r),
        environment: r.environment.clone(),
        mode: r.mode.clone(),
        status: r.status.clone(),
        progress: Progress {
            batches_done: r.batches_done,
            batches_planned: r.batches_planned,
        },
        hashes: Hashes {
            spec: pinned(&r.spec_hash),
            control_schema_revision: r.control_schema_revision.clone(),
            module: pinned(&r.module_hash),
            initial_state: pinned(&r.initial_state_hash),
            current_parameters: pinned(&r.current_parameters_hash),
        },
        seed: pinned(&r.spec_hash).map(|_| (r.seed as u64).to_string()),
        partial_reason: r.partial_reason.clone(),
        detail_status: r.detail_status.clone(),
        error: r.error.clone(),
        budgets: r.budgets.clone(),
        inputs_as_of: r.inputs_as_of.clone(),
        input_notes: r.input_notes.clone(),
        span,
        queued_at: r.queued_at.to_rfc3339(),
        started_at: r.started_at.map(|t| t.to_rfc3339()),
        finished_at: r.finished_at.map(|t| t.to_rfc3339()),
    }
}

/// The view of a loaded run: its row, its candidates and its sensitivity.
pub async fn view(db: &DatabaseConnection, run: &decision_runs::Model) -> Result<RunView, DbErr> {
    let candidates = store::list_candidates(db, run.run_id).await?;
    Ok(RunView {
        run: summary(run, super::span::load(run).await),
        candidates: (candidates.into_iter())
            .map(|c| CandidateView {
                ordinal: Some(c.ordinal),
                role: Some(c.role),
                parameters: c.parameters,
                scenarios_scored: Some(c.scenarios_scored),
                score: c.score,
                metrics: c.metrics,
                vs_baseline: c.vs_baseline,
            })
            .collect(),
        sensitivity: run.sensitivity.clone(),
        backtest: run.backtest.clone(),
        reach: None,
    })
}

/// A run of `workspace_id`, read back; `None` when there is none.
pub async fn read_run(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    run_id: Uuid,
) -> Result<Option<RunView>, DbErr> {
    match load_run(db, workspace_id, run_id).await? {
        Some(run) => view(db, &run).await.map(Some),
        None => Ok(None),
    }
}

/// What a cancel did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cancel {
    Cancelled,
    /// The run had already closed, with this status.
    AlreadyClosed(String),
}

/// Close `run` `cancelled` (guarded: a run that closed first keeps its status) and tell the
/// worker driving it to stop, through its task's durable cancel flag.
pub async fn cancel(db: &DatabaseConnection, run: &decision_runs::Model) -> Result<Cancel, DbErr> {
    if !store::CLAIMABLE.contains(&run.status.as_str()) {
        return Ok(Cancel::AlreadyClosed(run.status.clone()));
    }
    if !store::cancel_run(db, run.run_id).await? {
        let now = store::get_run(db, run.run_id).await?;
        let status = now.map_or_else(|| "gone".to_string(), |r| r.status);
        return Ok(Cancel::AlreadyClosed(status));
    }
    // The row is closed either way; a missed flag only lets the worker finish its current
    // step before its own terminal write finds the row closed.
    if let Err(e) = agentic_runtime::crud::request_cancel(db, &run.run_id.to_string()).await {
        tracing::warn!(run_id = %run.run_id, error = %e, "decision cancel: durable cancel flag failed");
    }
    Ok(Cancel::Cancelled)
}

/// `?candidate=&entity=&field=&limit=` on the detail route.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DetailQuery {
    pub candidate: Option<u32>,
    pub entity: Option<String>,
    pub field: Option<String>,
    pub limit: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct DetailRowView {
    pub candidate: usize,
    pub entity: String,
    pub t: usize,
    pub field: String,
    pub quantiles: BTreeMap<String, Option<f64>>,
}

/// `GET …/runs/{run_id}/detail`.
#[derive(Debug, Serialize)]
pub struct DetailView {
    pub rows: Vec<DetailRowView>,
    /// More rows matched than `limit`.
    pub truncated: bool,
    pub detail_status: Option<String>,
    /// `null` when the caller reaches everywhere; else what the caller's location reach left
    /// out, in words ([`EntityScope::note`]).
    pub reach: Option<String>,
}

/// The rows to return for `limit` (clamped to 1..=[`MAX_READ_ROWS`]): at most `limit`, and
/// whether the sink found more. The sink is asked for `limit + 1`.
pub fn page(mut rows: Vec<DetailRow>, limit: u32) -> (Vec<DetailRow>, bool) {
    let truncated = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    (rows, truncated)
}

pub fn clamp_limit(limit: Option<u32>) -> u32 {
    limit.unwrap_or(MAX_READ_ROWS).clamp(1, MAX_READ_ROWS)
}

/// What a caller may see of the detail: its reach note, the aggregates note when the run
/// covers entities outside it ([`Coverage`]), and the status without its row count then.
struct Shown<'a> {
    scope: &'a EntityScope,
    hidden: Option<&'static str>,
    status: Option<String>,
}

impl Shown<'_> {
    fn view(&self, rows: Vec<DetailRowView>, truncated: bool) -> DetailView {
        let notes: Vec<String> = (self.scope.note().into_iter())
            .chain(self.hidden.map(str::to_string))
            .collect();
        DetailView {
            rows,
            truncated,
            detail_status: self.status.clone(),
            reach: (!notes.is_empty()).then(|| notes.join("; ")),
        }
    }
}

/// The run's detail, limited to the entities `scope` allows ([`EntityScope`], review I6), and
/// to the baseline's rows when `coverage` withholds the ranking (review I1: the candidate
/// numbers are the stored ordinals, best first, and only the top k have detail). No Airhouse
/// (or no sink) is an answer, `unavailable` with why and no rows; any other read failure is
/// an `Err`.
pub async fn read_detail(
    sink: &dyn DetailSink,
    run: &decision_runs::Model,
    q: DetailQuery,
    scope: &EntityScope,
    coverage: Coverage,
) -> Result<DetailView, String> {
    let limit = clamp_limit(q.limit);
    let within = scope.within();
    let hidden = coverage.note();
    let shown = Shown {
        scope,
        hidden,
        status: match hidden {
            Some(_) => DetailStatus::uncounted(run.detail_status.clone()),
            None => run.detail_status.clone(),
        },
    };
    if run.detail_pruned_at.is_some() {
        // Retention removed it (DE-12): `detail_status` says so, and there is nothing to ask.
        return Ok(shown.view(vec![], false));
    }
    if within.as_ref().is_some_and(Vec::is_empty) {
        // Nothing to show at all: the reach note alone says why.
        return Ok(DetailView {
            reach: scope.note(),
            ..shown.view(vec![], false)
        });
    }
    let candidate = match (hidden, q.candidate) {
        (None, asked) => asked,
        (Some(_), None | Some(0)) => Some(0),
        (Some(_), Some(_)) => return Ok(shown.view(vec![], false)),
    };
    let filter = DetailFilter {
        candidate,
        entity: q.entity,
        field: q.field,
        within,
        limit: limit + 1,
    };
    match sink.read(run.workspace_id, run.run_id, filter).await {
        Ok(mut rows) => {
            // The sink filters; this holds the scope and the baseline whatever a sink does.
            rows.retain(|r| scope.allows(&r.entity) && (hidden.is_none() || r.candidate == 0));
            let (rows, truncated) = page(rows, limit);
            Ok(shown.view(rows.into_iter().map(row_view).collect(), truncated))
        }
        Err(why) if why == NO_AIRHOUSE || why == NO_SINK => Ok(DetailView {
            detail_status: Some(DetailStatus::Unavailable(why).as_column()),
            ..shown.view(vec![], false)
        }),
        Err(why) => Err(why),
    }
}

fn row_view(r: DetailRow) -> DetailRowView {
    DetailRowView {
        candidate: r.candidate,
        entity: r.entity,
        t: r.t,
        field: r.field,
        quantiles: r.quantiles,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(n: usize) -> Vec<DetailRow> {
        (0..n)
            .map(|t| DetailRow {
                candidate: 0,
                entity: "A".into(),
                t,
                field: "state.stock".into(),
                quantiles: BTreeMap::new(),
            })
            .collect()
    }

    #[test]
    fn decision_detail_limit_is_clamped_to_the_read_cap() {
        assert_eq!(clamp_limit(None), MAX_READ_ROWS);
        assert_eq!(clamp_limit(Some(50_000)), MAX_READ_ROWS);
        assert_eq!(
            clamp_limit(Some(0)),
            1,
            "0 would ask the sink for its whole cap"
        );
        assert_eq!(clamp_limit(Some(25)), 25);
    }

    #[test]
    fn decision_detail_page_flags_the_extra_row_as_truncation() {
        assert_eq!(page(rows(3), 3).0.len(), 3);
        assert!(!page(rows(3), 3).1, "exactly limit rows is not truncated");
        let (kept, truncated) = page(rows(4), 3);
        assert_eq!((kept.len(), truncated), (3, true));
    }
}
