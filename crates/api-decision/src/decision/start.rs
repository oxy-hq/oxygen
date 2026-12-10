//! Starting a decision run: what `POST /api/projects/{id}/decisions/{name}/runs` calls, and
//! what `ctx.math` calls from an app's function.
//!
//! A run is queued, never driven here: one `decision_runs` row, its `agentic_runs` twin and
//! one `decision_run` task, in one transaction, under a per-workspace lock that holds the
//! in-flight cap (the pattern of simulation's `queue_one`). The run is queued at the
//! workspace's PROMOTED revision, the one the executor's entity lister reads, with its hashes
//! empty: the executor pins them on the run's first start.

use agentic_core::task_queue::TaskQueue;
use entity::apps;
use oxy_access::Caller;
use sea_orm::{
    ColumnTrait, DatabaseConnection, DatabaseTransaction, DbErr, EntityTrait, QueryFilter,
};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::caps::ServerCaps;
use super::codec::encode_candidates;
use super::definition;
use super::payload::{DecisionRunPayload, Mode, RequestBudgets, RunEnvironment};
use super::store::NewRun;
use oxy_decision_wire::listing::Listing;
use oxy_surface_core::decision_ports::DecisionApps;

mod queue;

pub(crate) use queue::count_in_flight;
use queue::queue;
pub use queue::{advisory_lock_key, retry_policy};

/// A run queued or running this long ago stops counting against the in-flight cap. A
/// terminal write is best-effort, and a run queued where no node runs decisions never gets
/// one: without an age bound such rows would lock the workspace out of starting runs.
/// Well past the default wall time (an hour) plus the task's retries.
pub const IN_FLIGHT_MAX_AGE_HOURS: i64 = 6;

/// The most candidates one run may be queued with: the list is stored on the run row and in
/// its task payload before the cells cap is checked at execution, so it is bounded here, for
/// the public route and `ctx.math` alike.
pub const MAX_CANDIDATES: usize = 1000;

/// Who is starting the run.
#[derive(Clone)]
pub enum Starter {
    /// Someone through the public route: one who may publish decisions in the org
    /// ([`may_publish`]), or one who can open an app listing the decision, in the environment
    /// the run asks for.
    Caller(Caller),
    /// An app's own function (`ctx.math`): only the decisions its build lists.
    App(String),
}

/// Everything a start asks for.
#[derive(Clone)]
pub struct StartRequest {
    pub workspace_id: Uuid,
    pub org_id: Uuid,
    pub decision_name: String,
    pub mode: Mode,
    /// `evaluate`'s candidates, each `{ <param>: value }`.
    pub candidates: Vec<Map<String, Value>>,
    pub budgets: RequestBudgets,
    pub environment: RunEnvironment,
    pub keep_detail: bool,
    /// `backtest`'s past window and then-live parameters; `parameters` is also an
    /// `optimize`'s baseline live values.
    pub window: Option<oxy_decision_wire::window::DecisionWindow>,
    pub parameters: Option<Map<String, Value>>,
    /// `optimize`'s parameters held at their live values.
    pub hold: Vec<String>,
    /// Set when the run is one side of a comparison.
    pub comparison: Option<super::payload::ComparisonTag>,
    /// Set when the run is one window of a backtest series.
    pub series: Option<super::payload::SeriesTag>,
    pub starter: Starter,
}

/// Why a run was not started.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StartError {
    #[error("{0}")]
    BadRequest(String),
    /// No such decision, or one the starter may not run: the same answer.
    #[error("{0}")]
    NotFound(String),
    /// The workspace is at its in-flight cap.
    #[error("{0}")]
    TooMany(String),
    /// The workspace has no promoted revision yet: retryable.
    #[error("{0}")]
    NotCompiled(String),
    #[error("{0}")]
    Internal(String),
}

fn internal(what: &'static str) -> impl Fn(DbErr) -> StartError {
    move |e| StartError::Internal(format!("{what}: {e}"))
}

/// Queue a run. Returns its id, which is also its task's.
pub async fn start_run(
    ports: &oxy_surface_core::decision_ports::DecisionPorts,
    db: &DatabaseConnection,
    req: StartRequest,
) -> Result<Uuid, StartError> {
    let run = prepare_run(ports.apps.as_ref(), db, req).await?;
    queue_prepared(ports.queue.as_ref(), db, run).await
}

/// A run every check has passed, ready to queue ([`queue_prepared`]).
pub struct PreparedRun {
    payload: DecisionRunPayload,
    app_slug: Option<String>,
}

/// Every check [`start_run`] makes, with nothing written: a caller that queues several runs
/// as one request (a backtest series) prepares them all first, so a refusal queues none.
pub async fn prepare_run(
    apps: &dyn oxy_surface_core::decision_ports::DecisionApps,
    db: &DatabaseConnection,
    req: StartRequest,
) -> Result<PreparedRun, StartError> {
    if req.mode == Mode::Evaluate && req.candidates.is_empty() {
        return Err(StartError::BadRequest(
            "`evaluate` needs at least one candidate (`candidates: [{ <param>: value }]`)".into(),
        ));
    }
    check_candidate_count(req.candidates.len())?;
    let revision_id = promoted_revision(db, req.workspace_id)
        .await
        .map_err(internal("reading the promoted revision"))?
        .ok_or_else(|| {
            StartError::NotCompiled(
                "the workspace has no compiled revision yet; retry once its compile lands".into(),
            )
        })?;
    let (row, control) = compiled(revision_id, &req.decision_name).await?;
    let listing = listing(
        apps,
        db,
        req.workspace_id,
        req.environment,
        &req.decision_name,
    )
    .await
    .map_err(internal("reading the apps that list the decision"))?;
    if !reachable(apps, db, &req, &listing).await? {
        return Err(not_found(&req.decision_name));
    }
    // After the reach check, so a caller who may not run it learns nothing of it.
    let def = definition::from_rows(
        revision_id,
        &req.decision_name,
        &row.definition,
        control.map(|c| c.definition),
    )
    .map_err(StartError::BadRequest)?;
    check_request(&req, &def.spec).map_err(StartError::BadRequest)?;
    let payload = payload_of(&req, revision_id, listing);
    let app_slug = match &req.starter {
        Starter::App(slug) => Some(slug.clone()),
        Starter::Caller(_) => None,
    };
    Ok(PreparedRun { payload, app_slug })
}

/// What a start's body must agree with in the definition: its candidates, a backtest's
/// window and parameters, and the held levers.
fn check_request(req: &StartRequest, spec: &oxy_decision::DecisionSpec) -> Result<(), String> {
    encode_candidates(spec, &req.candidates)?;
    let (window, parameters) = (req.window.as_ref(), req.parameters.as_ref());
    super::backtest::request::check(req.mode, window, parameters, spec)?;
    check_hold(req.mode, &req.hold, spec)
}

/// The task's payload for a checked `req` at `revision_id`, listed by `listing`.
fn payload_of(req: &StartRequest, revision_id: Uuid, listing: Vec<Listing>) -> DecisionRunPayload {
    DecisionRunPayload {
        run_id: Uuid::new_v4(),
        workspace_id: req.workspace_id,
        org_id: req.org_id,
        revision_id,
        decision_name: req.decision_name.clone(),
        mode: req.mode,
        candidates: req.candidates.clone(),
        budgets: req.budgets,
        environment: req.environment,
        keep_detail: req.keep_detail,
        window: req.window.clone(),
        parameters: req.parameters.clone(),
        hold: req.hold.clone(),
        comparison: req.comparison.clone(),
        series: req.series.clone(),
        apps: listing,
    }
}

/// Queue a run [`prepare_run`] checked, under the workspace's in-flight cap.
pub async fn queue_prepared(
    task_queue: &dyn TaskQueue<DatabaseTransaction>,
    db: &DatabaseConnection,
    run: PreparedRun,
) -> Result<Uuid, StartError> {
    let ids = queue_all(task_queue, db, vec![run]).await?;
    Ok(ids[0])
}

/// Queue the runs of one request ([`prepare_run`] checked each), in one transaction: all of
/// them or, refused, none. Their ids, in order.
pub async fn queue_all(
    task_queue: &dyn TaskQueue<DatabaseTransaction>,
    db: &DatabaseConnection,
    runs: Vec<PreparedRun>,
) -> Result<Vec<Uuid>, StartError> {
    let max = ServerCaps::from_env().max_in_flight_per_workspace;
    let rows = (runs.iter())
        .map(|r| (&r.payload, new_run(&r.payload, r.app_slug.clone())))
        .collect();
    queue(task_queue, db, rows, max).await?;
    for PreparedRun { payload: p, .. } in &runs {
        tracing::info!(run_id = %p.run_id, workspace_id = %p.workspace_id, decision = %p.decision_name, "decision run queued");
    }
    Ok(runs.iter().map(|r| r.payload.run_id).collect())
}

/// `hold` names parameters of the decision, each once, and only on `optimize`: the other
/// modes search nothing, so a hold there would be silently meaningless.
pub fn check_hold(
    mode: Mode,
    hold: &[String],
    spec: &oxy_decision::DecisionSpec,
) -> Result<(), String> {
    if hold.is_empty() {
        return Ok(());
    }
    if mode != Mode::Optimize {
        return Err(
            "`hold` is for `mode: \"optimize\"` only: the other modes search nothing".into(),
        );
    }
    let mut seen = std::collections::BTreeSet::new();
    for name in hold {
        if !spec.parameters.contains_key(name) {
            return Err(format!(
                "`hold`: `{name}` is not a parameter of the decision"
            ));
        }
        if !seen.insert(name) {
            return Err(format!("`hold` names `{name}` twice"));
        }
    }
    Ok(())
}

/// Refuse a run with more than [`MAX_CANDIDATES`] candidates, naming the count and the cap.
pub fn check_candidate_count(count: usize) -> Result<(), StartError> {
    if count > MAX_CANDIDATES {
        return Err(StartError::BadRequest(format!(
            "{count} candidates is more than a run takes; the limit is {MAX_CANDIDATES}. \
             Split them across runs."
        )));
    }
    Ok(())
}

fn not_found(name: &str) -> StartError {
    StartError::NotFound(format!("decision `{name}` not found"))
}

type CompiledRows = (
    entity::decision_definitions::Model,
    Option<entity::decision_control_schemas::Model>,
);

/// The compiled decision and its control schema, read from the compile boundary.
async fn compiled(revision_id: Uuid, name: &str) -> Result<CompiledRows, StartError> {
    match crate::decision::compiled::resolve_decision_at(revision_id, name).await {
        Ok(Some(rows)) => Ok(rows),
        Ok(None) => Err(not_found(name)),
        Err(e) => Err(StartError::Internal(format!(
            "reading decision `{name}`: {e}"
        ))),
    }
}

/// The apps of the workspace whose build in `environment` lists `decision`.
pub async fn listing(
    apps: &dyn DecisionApps,
    db: &DatabaseConnection,
    workspace_id: Uuid,
    environment: RunEnvironment,
    decision: &str,
) -> Result<Vec<Listing>, DbErr> {
    let mut all = apps
        .listings(db, workspace_id, environment.as_str())
        .await?;
    Ok(all.remove(decision).unwrap_or_default())
}

/// May the starter run the decision: is it an app of `listing`, or may the caller publish
/// decisions in the org or open one of those apps?
async fn reachable(
    ports: &dyn DecisionApps,
    db: &DatabaseConnection,
    req: &StartRequest,
    listing: &[Listing],
) -> Result<bool, StartError> {
    let apps: Vec<String> = listing.iter().map(|l| l.app.clone()).collect();
    match &req.starter {
        Starter::App(slug) => Ok(apps.contains(slug)),
        Starter::Caller(caller) => {
            if may_publish(ports, db, caller, req.org_id).await {
                return Ok(true);
            }
            may_open_any(
                ports,
                db,
                caller,
                &apps,
                (req.workspace_id, req.environment),
            )
            .await
            .map_err(internal("checking access to the decision's apps"))
        }
    }
}

/// May `caller` publish decision builds in `org_id`, and so run and read every decision of
/// its workspaces: the people who may publish its apps (staff, an org Admin+, a partner
/// with `manage_apps` the org consented to), the custom-app domain's publish check.
pub async fn may_publish(
    apps: &dyn DecisionApps,
    db: &DatabaseConnection,
    caller: &Caller,
    org_id: Uuid,
) -> bool {
    apps.may_publish(db, caller, org_id).await
}

/// [`may_open`] on any of `apps`, in order, stopping at the first open one.
pub async fn may_open_any(
    ports: &dyn DecisionApps,
    db: &DatabaseConnection,
    caller: &Caller,
    apps: &[String],
    at: (Uuid, RunEnvironment),
) -> Result<bool, DbErr> {
    for app in apps {
        if may_open(ports, db, caller, app, at).await? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// May `caller` open `app_slug` of this workspace, in `environment`? The custom-app access
/// check (`user_can_access_app`), and for staging also the non-production one. An app that
/// does not exist is not open to anyone.
pub async fn may_open(
    ports: &dyn DecisionApps,
    db: &DatabaseConnection,
    caller: &Caller,
    app_slug: &str,
    (workspace_id, environment): (Uuid, RunEnvironment),
) -> Result<bool, DbErr> {
    let Some(app) = apps::Entity::find()
        .filter(apps::Column::ProjectId.eq(workspace_id))
        .filter(apps::Column::Slug.eq(app_slug))
        .one(db)
        .await?
    else {
        return Ok(false);
    };
    if !ports.may_open(db, caller, &app).await? {
        return Ok(false);
    }
    Ok(match environment {
        RunEnvironment::Production => true,
        RunEnvironment::Staging => ports.may_open_non_production(caller, &app).await,
    })
}

/// The run row. `app_slug` is the app that started it, `None` for a person.
pub(super) fn new_run(p: &DecisionRunPayload, app_slug: Option<String>) -> NewRun {
    NewRun {
        run_id: p.run_id,
        workspace_id: p.workspace_id,
        revision_id: p.revision_id,
        decision_name: p.decision_name.clone(),
        app_slug,
        environment: Some(p.environment.as_str().to_string()),
        mode: p.mode.as_str().to_string(),
        seed: 0,
        spec_hash: String::new(),
        control_schema_revision: None,
        module_hash: String::new(),
        initial_state_hash: String::new(),
        current_parameters_hash: String::new(),
        inputs_as_of: json!({}),
        parameter_space: json!({}),
        budgets: serde_json::to_value(p.budgets).unwrap_or_default(),
        request: json!({
            "mode": p.mode.as_str(),
            "candidates": p.candidates,
            "budgets": p.budgets,
            "environment": p.environment.as_str(),
            "detail": p.keep_detail,
            "window": p.window,
            "parameters": p.parameters,
            "hold": p.hold,
            "comparison": p.comparison,
            "series": p.series,
            "apps": p.apps,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::super::payload::DECISION_RUN_KIND;
    use super::*;

    /// The cap the route and `ctx.math` share: at most [`MAX_CANDIDATES`], refused with the
    /// count and the cap.
    #[test]
    fn decision_start_caps_the_candidates() {
        assert_eq!(check_candidate_count(MAX_CANDIDATES), Ok(()));
        let Err(StartError::BadRequest(message)) = check_candidate_count(MAX_CANDIDATES + 1) else {
            panic!("one over the cap is a bad request");
        };
        assert!(
            message.contains(&(MAX_CANDIDATES + 1).to_string())
                && message.contains(&MAX_CANDIDATES.to_string()),
            "{message}"
        );
    }

    /// Review M4: two binaries of a mixed-version rollout must lock the same key for one
    /// workspace, so the key is a fixed function of its UUID, pinned here.
    #[test]
    fn decision_advisory_lock_key_is_fixed_for_a_workspace() {
        let workspace = Uuid::parse_str("0f8fad5b-d9cb-469f-a165-70867728950e").unwrap();
        assert_eq!(advisory_lock_key(workspace), -4_498_351_762_347_876_097);
        assert_ne!(advisory_lock_key(workspace), advisory_lock_key(Uuid::nil()));
    }

    /// Only the unknown-kind failure of a node without the decision host is retried; a run
    /// that failed for real is closed `failed` and must not be claimed again.
    #[test]
    fn decision_retry_policy_retries_only_a_missing_executor() {
        let retry = retry_policy().retry.expect("a retry policy");
        assert!(retry.max_retries > 0);
        assert_eq!(
            retry.retry_on,
            [agentic_core::task_executor::no_custom_executor(
                DECISION_RUN_KIND
            )]
        );
    }
}

/// The revision a workspace serves: what a run is queued at.
pub(crate) async fn promoted_revision(
    db: &DatabaseConnection,
    workspace_id: Uuid,
) -> Result<Option<Uuid>, sea_orm::DbErr> {
    use sea_orm::EntityTrait;
    Ok(entity::workspaces::Entity::find_by_id(workspace_id)
        .one(db)
        .await?
        .and_then(|w| w.current_revision_id))
}
