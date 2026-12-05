//! `ctx.math` — start a decision run as this app, and read one back (ruling
//! R-a6: a start resolves to `{ runId }` at once; the run outlives the
//! function on the worker fleet).
//!
//! The capability gate (`decisions.enabled`) is the broker's. What is here:
//! the options, read strictly (a key off the list is refused, so a misspelt
//! budget never runs uncapped); the identity, which is the host's — the
//! function's own app, workspace and org, never the payload's; and the
//! environment, whose build the run's module comes from (ruling R-a1). The
//! start and the read themselves are the public route's, behind the app-core
//! seam (`FunctionProjectContext::{start_decision_run, read_decision_run}`).
//!
//! Each refusal carries a label the classifier places (`host_call_attrs`):
//! the app's own (`DecisionBadRequest`, `DecisionNotFound`,
//! `DecisionTooManyRuns`) or the platform's (`DecisionRetryable`,
//! `DecisionUnavailable`, whose cause is logged, never handed over).

use oxy_decision_wire::window::DecisionWindow;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use oxy_surface_core::function_seam::{
    DecisionDetailQuery, DecisionLatestRun, DecisionLiveTarget, DecisionRunBudgets,
    DecisionRunEnvironment, DecisionRunError, DecisionRunMode, DecisionRunStart,
    FunctionProjectContext,
};
use sea_orm::DatabaseConnection;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::HostError;

/// The refusal for a function whose manifest lacks the capability.
pub const DECISIONS_CAPABILITY_MISSING: &str = "DecisionsCapabilityMissing: this function has not declared the `decisions` \
     capability (add \"decisions\": { \"enabled\": true } to its oxy-app.json entry)";

/// Who is asking, read off the host: what a run is started and read as.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct MathScope {
    pub workspace_id: Uuid,
    pub org_id: Uuid,
    pub app_slug: String,
    pub environment: DecisionRunEnvironment,
}

/// The build a run started from `environment` uses. A sandbox has no build
/// pointer a run can follow, so it runs on staging's, as its other
/// non-production homes ride staging's (its OLTP schema is on staging's
/// branch). Either way the results are run bookkeeping: the run rows, and with
/// `detail` the platform-owned `oxy_decision.run_detail` in the workspace's
/// Airhouse.
pub(super) fn run_environment(environment: &AppEnvironment) -> DecisionRunEnvironment {
    match environment {
        AppEnvironment::Production => DecisionRunEnvironment::Production,
        AppEnvironment::Staging | AppEnvironment::Dev { .. } => DecisionRunEnvironment::Staging,
    }
}

/// `ctx.math.simulate(name, { mode: "evaluate", candidates, budgets?, detail? })` or
/// `ctx.math.simulate(name, { mode: "backtest", window, parameters?, candidates?, budgets? })`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SimulateArgs {
    name: String,
    mode: Option<String>,
    #[serde(default)]
    candidates: Vec<Map<String, Value>>,
    #[serde(default)]
    budgets: DecisionRunBudgets,
    window: Option<DecisionWindow>,
    parameters: Option<Map<String, Value>>,
    /// `evaluate` only: keep the per-entity detail, for `ctx.math.detail` to read back.
    #[serde(default)]
    detail: bool,
}

const SIMULATE_MODES: &str = "`simulate` takes `mode: \"evaluate\"` or `mode: \"backtest\"`";

/// `ctx.math.optimize(name, { budgets?, detail?, hold?, parameters? })`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OptimizeArgs {
    name: String,
    #[serde(default)]
    budgets: DecisionRunBudgets,
    #[serde(default)]
    detail: bool,
    /// The baseline's live values, over what `currentParameters` answers: the settings
    /// the app runs with, which a loader cannot read.
    parameters: Option<Map<String, Value>>,
    /// Parameters the search holds at their live values.
    #[serde(default)]
    hold: Vec<String>,
}

/// `ctx.math.run(runId)`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RunArgs {
    run_id: String,
}

/// `ctx.math.detail(runId, { candidate?, entity?, field?, limit? })`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct DetailArgs {
    run_id: String,
    candidate: Option<u32>,
    entity: Option<String>,
    field: Option<String>,
    limit: Option<u32>,
}

/// `ctx.math.latestRun(name, { mode })`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LatestArgs {
    name: String,
    mode: Option<String>,
}

const LATEST_MODES: &str =
    "`latestRun` takes `mode: \"optimize\"`, `\"backtest\"` or `\"evaluate\"`";

/// `ctx.math.liveParameters(name)`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LiveReadArgs {
    name: String,
}

fn bad_request(why: impl std::fmt::Display) -> HostError {
    HostError::backend(format!("DecisionBadRequest: {why}"))
}

fn args<T: serde::de::DeserializeOwned>(op: &str, payload: Value) -> Result<T, HostError> {
    serde_json::from_value(payload).map_err(|e| bad_request(format!("ctx.math.{op}: {e}")))
}

fn named(name: String) -> Result<String, HostError> {
    match name.trim() {
        "" => Err(bad_request("`name` must name a decision")),
        _ => Ok(name),
    }
}

/// `math.<op>` with its payload, as `scope`.
pub(super) async fn serve(
    ctx: &dyn FunctionProjectContext,
    db: &DatabaseConnection,
    scope: &MathScope,
    op: &str,
    payload: Value,
) -> Result<Value, HostError> {
    match op {
        "simulate" => start(ctx, db, simulate(scope, args(op, payload)?)?).await,
        "optimize" => start(ctx, db, optimize(scope, args(op, payload)?)?).await,
        "run" => read(ctx, db, scope, args(op, payload)?).await,
        "latestRun" => latest(ctx, db, scope, args(op, payload)?).await,
        "detail" => detail(ctx, db, scope, args(op, payload)?).await,
        "liveParameters" => {
            let a: LiveReadArgs = args(op, payload)?;
            let target = live_target(scope, a.name)?;
            (ctx.read_decision_live(db, target).await)
                .map_err(|e| refusal(e, "live parameters", "could not read live parameters"))
        }
        "setLiveParameters" => write_live(ctx, db, scope, payload).await,
        // The broker answers a sub-op off the registry before any host runs.
        other => Err(HostError::internal(&format!(
            "ctx.math.{other} reached the host without a registry row"
        ))),
    }
}

fn simulate(scope: &MathScope, a: SimulateArgs) -> Result<DecisionRunStart, HostError> {
    let mode = match a.mode.as_deref() {
        Some("evaluate") => DecisionRunMode::Evaluate,
        Some("backtest") => DecisionRunMode::Backtest,
        Some(other) => {
            return Err(bad_request(format!(
                "`mode: \"{other}\"` is not a simulation mode; {SIMULATE_MODES}"
            )));
        }
        None => return Err(bad_request(format!("`mode` is required: {SIMULATE_MODES}"))),
    };
    backtest_options(mode, a.window.as_ref(), a.parameters.is_some())?;
    if a.detail && mode != DecisionRunMode::Evaluate {
        return Err(bad_request(
            "`detail` is for `mode: \"evaluate\"`; a backtest keeps its own detail",
        ));
    }
    Ok(DecisionRunStart {
        workspace_id: scope.workspace_id,
        org_id: scope.org_id,
        app_slug: scope.app_slug.clone(),
        decision_name: named(a.name)?,
        mode,
        candidates: a.candidates,
        budgets: a.budgets,
        environment: scope.environment,
        keep_detail: a.detail,
        window: a.window,
        parameters: a.parameters,
        hold: Vec::new(),
    })
}

/// `window` (required, `start` before `end`, both ISO) and `parameters` belong to
/// `backtest` only.
fn backtest_options(
    mode: DecisionRunMode,
    window: Option<&DecisionWindow>,
    parameters: bool,
) -> Result<(), HostError> {
    match (mode, window) {
        (DecisionRunMode::Backtest, None) => Err(bad_request(
            "`backtest` needs `window: { start, end }`, the past window to replay",
        )),
        (DecisionRunMode::Backtest, Some(w)) => w.parse().map(|_| ()).map_err(bad_request),
        (_, Some(_)) => Err(bad_request("`window` is for `mode: \"backtest\"` only")),
        (_, None) if parameters => Err(bad_request(
            "`parameters` is for `mode: \"backtest\"` or `optimize`; `evaluate` takes `candidates`",
        )),
        _ => Ok(()),
    }
}

fn optimize(scope: &MathScope, a: OptimizeArgs) -> Result<DecisionRunStart, HostError> {
    Ok(DecisionRunStart {
        workspace_id: scope.workspace_id,
        org_id: scope.org_id,
        app_slug: scope.app_slug.clone(),
        decision_name: named(a.name)?,
        mode: DecisionRunMode::Optimize,
        candidates: Vec::new(),
        budgets: a.budgets,
        environment: scope.environment,
        keep_detail: a.detail,
        window: None,
        parameters: a.parameters,
        hold: a.hold,
    })
}

async fn start(
    ctx: &dyn FunctionProjectContext,
    db: &DatabaseConnection,
    start: DecisionRunStart,
) -> Result<Value, HostError> {
    let decision = start.decision_name.clone();
    match ctx.start_decision_run(db, start).await {
        Ok(run_id) => Ok(json!({ "runId": run_id.to_string() })),
        Err(e) => Err(refusal(e, &decision, "could not start the decision run")),
    }
}

async fn read(
    ctx: &dyn FunctionProjectContext,
    db: &DatabaseConnection,
    scope: &MathScope,
    a: RunArgs,
) -> Result<Value, HostError> {
    let run_id = Uuid::parse_str(a.run_id.trim())
        .map_err(|_| bad_request(format!("`{}` is not a decision run id", a.run_id)))?;
    let found = ctx
        .read_decision_run(db, scope.workspace_id, &scope.app_slug, run_id)
        .await
        .map_err(|e| refusal(e, &run_id.to_string(), "could not read the decision run"))?;
    found.ok_or_else(|| {
        HostError::backend(format!(
            "DecisionNotFound: decision run `{run_id}` not found"
        ))
    })
}

/// The newest `done` run of a mode, in the function's own environment; none is `null`.
async fn latest(
    ctx: &dyn FunctionProjectContext,
    db: &DatabaseConnection,
    scope: &MathScope,
    a: LatestArgs,
) -> Result<Value, HostError> {
    let mode = match a.mode.as_deref() {
        Some("optimize") => DecisionRunMode::Optimize,
        Some("backtest") => DecisionRunMode::Backtest,
        Some("evaluate") => DecisionRunMode::Evaluate,
        Some(other) => {
            return Err(bad_request(format!(
                "`mode: \"{other}\"` is not a run mode; {LATEST_MODES}"
            )));
        }
        None => return Err(bad_request(format!("`mode` is required: {LATEST_MODES}"))),
    };
    let query = DecisionLatestRun {
        workspace_id: scope.workspace_id,
        app_slug: scope.app_slug.clone(),
        decision_name: named(a.name)?,
        mode,
        environment: scope.environment,
    };
    let subject = query.decision_name.clone();
    let found = (ctx.latest_decision_run(db, query).await)
        .map_err(|e| refusal(e, &subject, "could not read the decision's runs"))?;
    Ok(found.unwrap_or(Value::Null))
}

/// A run's per-entity per-step detail, as the app; a run that is not the app's is not found.
async fn detail(
    ctx: &dyn FunctionProjectContext,
    db: &DatabaseConnection,
    scope: &MathScope,
    a: DetailArgs,
) -> Result<Value, HostError> {
    let run_id = Uuid::parse_str(a.run_id.trim())
        .map_err(|_| bad_request(format!("`{}` is not a decision run id", a.run_id)))?;
    let query = DecisionDetailQuery {
        workspace_id: scope.workspace_id,
        app_slug: scope.app_slug.clone(),
        run_id,
        candidate: a.candidate,
        entity: a.entity,
        field: a.field,
        limit: a.limit,
    };
    let found = (ctx.read_decision_detail(db, query).await).map_err(|e| {
        refusal(
            e,
            &run_id.to_string(),
            "could not read the decision run's detail",
        )
    })?;
    found.ok_or_else(|| {
        HostError::backend(format!(
            "DecisionNotFound: decision run `{run_id}` not found"
        ))
    })
}

fn live_target(scope: &MathScope, name: String) -> Result<DecisionLiveTarget, HostError> {
    Ok(DecisionLiveTarget {
        workspace_id: scope.workspace_id,
        org_id: scope.org_id,
        app_slug: scope.app_slug.clone(),
        decision_name: named(name)?,
    })
}

/// `ctx.math.setLiveParameters(name, { values?, overrides?, remove? })`: production only.
/// A staging or sandbox function's write would change what production's runs read (the
/// registry refuses it first; this is the host's own floor). The body's shape is the
/// decision surface's to check.
async fn write_live(
    ctx: &dyn FunctionProjectContext,
    db: &DatabaseConnection,
    scope: &MathScope,
    payload: Value,
) -> Result<Value, HostError> {
    if scope.environment != DecisionRunEnvironment::Production {
        return Err(bad_request(
            "`setLiveParameters` writes the live values production's runs read, so it runs \
             in production only",
        ));
    }
    let Value::Object(mut body) = payload else {
        return Err(bad_request("ctx.math.setLiveParameters takes an object"));
    };
    let name = match body.remove("name") {
        Some(Value::String(n)) => n,
        _ => return Err(bad_request("`name` must name a decision")),
    };
    let target = live_target(scope, name)?;
    (ctx.write_decision_live(db, target, Value::Object(body))
        .await)
        .map_err(|e| refusal(e, "live parameters", "could not write live parameters"))
}

/// A refused start or read under its label. An internal failure's text is
/// logged, never handed to the app.
fn refusal(e: DecisionRunError, subject: &str, unavailable: &str) -> HostError {
    HostError::backend(match e {
        DecisionRunError::BadRequest(m) => format!("DecisionBadRequest: {m}"),
        DecisionRunError::NotFound(m) => format!("DecisionNotFound: {m}"),
        DecisionRunError::TooMany(m) => format!("DecisionTooManyRuns: {m}"),
        DecisionRunError::Retryable(m) => format!("DecisionRetryable: {m}"),
        DecisionRunError::Internal(m) => {
            tracing::error!(subject, error = %m, "ctx.math failed on the platform side");
            format!("DecisionUnavailable: {unavailable}")
        }
    })
}

#[cfg(test)]
#[path = "math_op_tests.rs"]
mod tests;
