//! `ctx.math` over a seam fake that records what the host asked to start and
//! read, so the identity a run is started under is pinned without a database.

use std::sync::{Arc, Mutex};

use oxy_surface_core::custom_app_environment::AppEnvironment;
use oxy_surface_core::function_seam::{
    DecisionDetailQuery, DecisionLatestRun, DecisionLiveTarget, DecisionRunBudgets,
    DecisionRunEnvironment, DecisionRunError, DecisionRunMode, DecisionRunStart,
    FunctionProjectContext,
};
use serde_json::{Value, json};
use uuid::Uuid;

use super::*;

const RUN: Uuid = Uuid::from_u128(0xdec1);
const WORKSPACE: Uuid = Uuid::from_u128(1);
const ORG: Uuid = Uuid::from_u128(2);

/// What the host asked of the seam, and what the seam answers.
#[derive(Default)]
struct Recorder {
    starts: Mutex<Vec<DecisionRunStart>>,
    reads: Mutex<Vec<(Uuid, String, Uuid)>>,
    /// The seam's answer to a start; `None` queues [`RUN`].
    refuse: Option<DecisionRunError>,
    /// Whether a read finds the run.
    found: bool,
    /// Live-parameter reads and writes: the target, and a write's body.
    live: Mutex<Vec<(DecisionLiveTarget, Option<Value>)>>,
    /// `latestRun` queries.
    latest: Mutex<Vec<DecisionLatestRun>>,
    /// `detail` queries.
    details: Mutex<Vec<DecisionDetailQuery>>,
}

#[async_trait::async_trait]
impl FunctionProjectContext for Recorder {
    fn workspace(&self) -> &dyn oxy_config::workspace_source::WorkspaceSource {
        unreachable!("ctx.math reads no workspace config")
    }

    fn preagg_context(
        &self,
        _cache: Option<
            std::sync::Arc<
                std::sync::RwLock<oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache>,
            >,
        >,
        _renewal_threshold_secs: Option<u64>,
        _freshness: oxy_airlayer_compat::query::rollup_freshness::RollupFreshness,
    ) -> Option<oxy_airlayer_compat::query::compile::PreaggContext> {
        unreachable!("ctx.math compiles no semantic query")
    }

    async fn build_connector_for(
        &self,
        _db_name: &str,
    ) -> Result<Arc<dyn agentic_connector::DatabaseConnector>, oxy_shared::errors::OxyError> {
        unreachable!("ctx.math opens no connector")
    }

    async fn build_app_airhouse_connector(
        &self,
        _app_slug: &str,
        _schema: &str,
    ) -> Result<Arc<dyn agentic_connector::DatabaseConnector>, oxy_shared::errors::OxyError> {
        unreachable!("ctx.math opens no connector")
    }

    async fn start_airway_seed(
        &self,
        _db: &sea_orm::DatabaseConnection,
        _request: agentic_pipeline::airway_run::StartAirwayRequest,
    ) -> Result<String, String> {
        unreachable!("ctx.math starts no Airway run")
    }

    async fn start_decision_run(
        &self,
        _db: &sea_orm::DatabaseConnection,
        start: DecisionRunStart,
    ) -> Result<Uuid, DecisionRunError> {
        self.starts.lock().unwrap().push(start);
        match &self.refuse {
            Some(e) => Err(e.clone()),
            None => Ok(RUN),
        }
    }

    async fn read_decision_run(
        &self,
        _db: &sea_orm::DatabaseConnection,
        workspace_id: Uuid,
        app_slug: &str,
        run_id: Uuid,
    ) -> Result<Option<Value>, DecisionRunError> {
        (self.reads.lock().unwrap()).push((workspace_id, app_slug.to_string(), run_id));
        Ok(self
            .found
            .then(|| json!({ "run": { "run_id": run_id, "status": "queued" } })))
    }

    async fn latest_decision_run(
        &self,
        _db: &sea_orm::DatabaseConnection,
        query: DecisionLatestRun,
    ) -> Result<Option<Value>, DecisionRunError> {
        self.latest.lock().unwrap().push(query);
        Ok(self
            .found
            .then(|| json!({ "run": { "run_id": RUN, "status": "done" } })))
    }

    async fn read_decision_detail(
        &self,
        _db: &sea_orm::DatabaseConnection,
        query: DecisionDetailQuery,
    ) -> Result<Option<Value>, DecisionRunError> {
        self.details.lock().unwrap().push(query);
        Ok(self.found.then(|| {
            json!({ "rows": [{ "candidate": 0, "entity": "A-1", "t": 0, "field": "actions.list_qty",
                               "quantiles": { "p50": 12.0 } }],
                    "truncated": false, "detail_status": "written: 1 rows", "reach": null })
        }))
    }

    async fn read_decision_live(
        &self,
        _db: &sea_orm::DatabaseConnection,
        target: DecisionLiveTarget,
    ) -> Result<Value, DecisionRunError> {
        self.live.lock().unwrap().push((target, None));
        Ok(json!({ "values": [], "overrides": [] }))
    }

    async fn write_decision_live(
        &self,
        _db: &sea_orm::DatabaseConnection,
        target: DecisionLiveTarget,
        body: Value,
    ) -> Result<Value, DecisionRunError> {
        self.live.lock().unwrap().push((target, Some(body)));
        match &self.refuse {
            Some(e) => Err(e.clone()),
            None => Ok(json!({ "written": 1, "removed": 0 })),
        }
    }
}

fn scope(environment: &AppEnvironment) -> MathScope {
    MathScope {
        workspace_id: WORKSPACE,
        org_id: ORG,
        app_slug: "restock".into(),
        environment: run_environment(environment),
    }
}

async fn call(
    seam: &Recorder,
    env: &AppEnvironment,
    op: &str,
    payload: Value,
) -> Result<Value, HostError> {
    serve(
        seam,
        &sea_orm::DatabaseConnection::default(),
        &scope(env),
        op,
        payload,
    )
    .await
}

/// A function's `optimize` is started as its own app: the app's slug, the
/// workspace and org of the host, and production's build in production.
#[tokio::test]
async fn math_optimize_enqueues_with_app_identity() {
    let seam = Recorder::default();
    let reply = call(
        &seam,
        &AppEnvironment::Production,
        "optimize",
        json!({ "name": "restock", "budgets": { "max_cells": 1000 }, "detail": true }),
    )
    .await
    .expect("queued");
    assert_eq!(reply, json!({ "runId": RUN.to_string() }));
    let starts = seam.starts.lock().unwrap().clone();
    assert_eq!(
        starts,
        [DecisionRunStart {
            workspace_id: WORKSPACE,
            org_id: ORG,
            app_slug: "restock".into(),
            decision_name: "restock".into(),
            mode: DecisionRunMode::Optimize,
            candidates: Vec::new(),
            budgets: DecisionRunBudgets {
                max_cells: Some(1000),
                wall_seconds: None,
            },
            environment: DecisionRunEnvironment::Production,
            keep_detail: true,
            window: None,
            parameters: None,
            hold: Vec::new(),
        }]
    );
}

/// `optimize`'s `hold` reaches the start as given; the decision's start checks the names.
#[tokio::test]
async fn math_optimize_carries_hold() {
    let seam = Recorder::default();
    call(
        &seam,
        &AppEnvironment::Production,
        "optimize",
        json!({ "name": "restock", "hold": ["ad_spend"] }),
    )
    .await
    .expect("queued");
    let start = seam.starts.lock().unwrap()[0].clone();
    assert_eq!(start.hold, ["ad_spend"]);
}

/// A staging function's run uses the staging build (R-a1); a sandbox has no
/// build pointer a run can follow, so it runs on staging's, as its other
/// non-production homes ride staging's (the OLTP branch).
#[tokio::test]
async fn math_runs_from_staging_and_sandboxes_use_the_staging_build() {
    for env in [
        AppEnvironment::Staging,
        AppEnvironment::parse("dev-a1").unwrap(),
    ] {
        let seam = Recorder::default();
        call(&seam, &env, "optimize", json!({ "name": "restock" }))
            .await
            .expect("queued");
        let start = seam.starts.lock().unwrap()[0].clone();
        assert_eq!(
            start.environment,
            DecisionRunEnvironment::Staging,
            "{env:?}"
        );
        assert!(!start.keep_detail, "detail is off unless asked");
    }
}

/// `simulate` carries its candidates, and an unknown option is refused rather
/// than ignored.
#[tokio::test]
async fn math_simulate_evaluates_the_given_candidates_and_refuses_the_rest() {
    let seam = Recorder::default();
    let opts = json!({ "name": "restock", "mode": "evaluate", "candidates": [{ "cover": 7 }] });
    call(&seam, &AppEnvironment::Production, "simulate", opts)
        .await
        .expect("queued");
    let start = seam.starts.lock().unwrap()[0].clone();
    assert_eq!(start.mode, DecisionRunMode::Evaluate);
    assert_eq!(start.candidates.len(), 1);
    assert_eq!(start.candidates[0]["cover"], json!(7));

    for bad in [
        json!({ "name": "restock", "mode": "replay", "candidates": [] }),
        json!({ "name": "restock", "candidates": [{ "cover": 7 }] }),
        json!({ "name": "restock", "mode": "evaluate", "candidates": [{ "cover": 7 }],
                "window": { "start": "2026-09-01", "end": "2026-10-01" } }),
        json!({ "name": "restock", "mode": "evaluate", "candidates": [{ "cover": 7 }],
                "parameters": { "cover": 7 } }),
        json!({ "name": "restock", "mode": "evaluate", "candidates": [1] }),
        json!({ "name": "", "mode": "evaluate", "candidates": [{ "cover": 7 }] }),
        json!({ "name": "restock", "mode": "evaluate", "candidates": [], "budget": {} }),
        json!({ "name": "restock", "mode": "evaluate", "candidates": [], "budgets": { "maxCells": 1 } }),
    ] {
        let e = call(&seam, &AppEnvironment::Production, "simulate", bad.clone())
            .await
            .expect_err("refused");
        assert!(e.starts_with("DecisionBadRequest: "), "{bad}: {e}");
    }
    assert_eq!(seam.starts.lock().unwrap().len(), 1, "nothing more queued");
}

/// `simulate({ mode: "backtest" })` carries its window, the then-live
/// parameters and the counterfactual candidates; a window missing, unreadable
/// or backwards is a typed bad request, and nothing is queued for it.
#[tokio::test]
async fn math_simulate_backtest_carries_its_window() {
    let seam = Recorder::default();
    let window = json!({ "start": "2026-09-01", "end": "2026-10-01" });
    let opts = json!({
        "name": "restock", "mode": "backtest", "window": window,
        "parameters": { "cover": 14 }, "candidates": [{ "cover": 18 }],
    });
    call(&seam, &AppEnvironment::Production, "simulate", opts)
        .await
        .expect("queued");
    let start = seam.starts.lock().unwrap()[0].clone();
    assert_eq!(start.mode, DecisionRunMode::Backtest);
    let w = start.window.expect("the window is carried");
    assert_eq!(
        (w.start.as_str(), w.end.as_str()),
        ("2026-09-01", "2026-10-01")
    );
    assert_eq!(start.parameters.expect("then-live")["cover"], json!(14));
    assert_eq!(start.candidates[0]["cover"], json!(18));

    let plain = json!({ "name": "restock", "mode": "backtest", "window": window });
    call(&seam, &AppEnvironment::Production, "simulate", plain)
        .await
        .expect("candidates and parameters are optional");

    for (bad, says) in [
        (json!({ "name": "restock", "mode": "backtest" }), "window"),
        (
            json!({ "name": "restock", "mode": "backtest",
                    "window": { "start": "2026-10-01", "end": "2026-09-01" } }),
            "before",
        ),
        (
            json!({ "name": "restock", "mode": "backtest",
                    "window": { "start": "last month", "end": "2026-09-01" } }),
            "window.start",
        ),
        (
            json!({ "name": "restock", "mode": "backtest",
                    "window": { "start": "2026-09-01", "end": "2026-10-01", "step": "day" } }),
            "step",
        ),
    ] {
        let e = call(&seam, &AppEnvironment::Production, "simulate", bad.clone())
            .await
            .expect_err("refused");
        assert!(
            e.starts_with("DecisionBadRequest: ") && e.contains(says),
            "{bad}: {e}"
        );
    }
    assert_eq!(seam.starts.lock().unwrap().len(), 2, "nothing more queued");
}

/// Each way a start is refused keeps its class, under a label the
/// classifier places; an internal failure says nothing of its cause.
#[tokio::test]
async fn math_start_refusals_keep_their_class() {
    let cases = [
        (
            DecisionRunError::BadRequest("no parameter named `x`".into()),
            "DecisionBadRequest: no parameter named `x`",
        ),
        (
            DecisionRunError::NotFound("decision `restock` not found".into()),
            "DecisionNotFound: decision `restock` not found",
        ),
        (
            DecisionRunError::TooMany("4 decision runs are already queued".into()),
            "DecisionTooManyRuns: 4 decision runs are already queued",
        ),
        (
            DecisionRunError::Retryable("no compiled revision yet".into()),
            "DecisionRetryable: no compiled revision yet",
        ),
        (
            DecisionRunError::Internal("db: connection reset at 10.0.0.7".into()),
            "DecisionUnavailable: could not start the decision run",
        ),
    ];
    for (refuse, want) in cases {
        let seam = Recorder {
            refuse: Some(refuse),
            ..Default::default()
        };
        let e = call(
            &seam,
            &AppEnvironment::Production,
            "optimize",
            json!({ "name": "restock" }),
        )
        .await
        .expect_err("refused");
        assert_eq!(e.as_str(), want);
    }
}

/// `run` reads only this app's runs, in this workspace; a run the seam does
/// not find for it — another app's included — is not found.
#[tokio::test]
async fn math_run_reads_only_this_apps_runs() {
    let seam = Recorder {
        found: true,
        ..Default::default()
    };
    let run = call(
        &seam,
        &AppEnvironment::Production,
        "run",
        json!({ "runId": RUN.to_string() }),
    )
    .await
    .expect("found");
    assert_eq!(run["run"]["status"], "queued");
    assert_eq!(
        seam.reads.lock().unwrap().clone(),
        [(WORKSPACE, "restock".to_string(), RUN)]
    );

    let missing = Recorder::default();
    let e = call(
        &missing,
        &AppEnvironment::Production,
        "run",
        json!({ "runId": RUN.to_string() }),
    )
    .await
    .expect_err("not found");
    assert_eq!(
        e.as_str(),
        format!("DecisionNotFound: decision run `{RUN}` not found")
    );
    let e = call(
        &missing,
        &AppEnvironment::Production,
        "run",
        json!({ "runId": "nope" }),
    )
    .await
    .expect_err("not a run id");
    assert!(e.starts_with("DecisionBadRequest: "), "{e}");
}

/// The identity is the host's: a payload naming an app, a workspace or an org
/// is refused, never read.
#[tokio::test]
async fn math_payload_cannot_name_an_app() {
    let seam = Recorder::default();
    for extra in ["app", "appSlug", "app_slug", "workspace", "org"] {
        let mut opts = json!({ "name": "restock" });
        opts[extra] = json!("someone-else");
        let e = call(&seam, &AppEnvironment::Production, "optimize", opts)
            .await
            .expect_err("refused");
        assert!(e.starts_with("DecisionBadRequest: "), "{extra}: {e}");
        assert!(e.contains(extra), "{extra}: names the key: {e}");
    }
    assert!(seam.starts.lock().unwrap().is_empty(), "nothing queued");
}

/// `optimize({ parameters })` passes the live values the app runs with as the run's
/// baseline (a hourly job's saved settings, which a loader cannot read).
#[tokio::test]
async fn math_optimize_carries_its_baseline_parameters() {
    let seam = Recorder::default();
    let opts = json!({ "name": "restock", "parameters": { "cover": 5 }, "hold": ["cover"] });
    call(&seam, &AppEnvironment::Production, "optimize", opts)
        .await
        .expect("queued");
    let start = seam.starts.lock().unwrap()[0].clone();
    assert_eq!(start.parameters.expect("carried")["cover"], json!(5));
    assert_eq!(start.hold, ["cover"]);
}

#[path = "math_op_read_tests.rs"]
mod reads;
