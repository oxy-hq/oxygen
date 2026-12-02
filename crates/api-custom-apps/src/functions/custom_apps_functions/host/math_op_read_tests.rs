//! `ctx.math`'s reads and the live-parameter write: as the app, in its environment.

use super::*;

fn live_target() -> DecisionLiveTarget {
    DecisionLiveTarget {
        workspace_id: WORKSPACE,
        org_id: ORG,
        app_slug: "restock".into(),
        decision_name: "restock".into(),
    }
}

/// `liveParameters` reads the decision's stored rows as the function's own app.
#[tokio::test]
async fn math_live_parameters_reads_as_the_app() {
    let seam = Recorder::default();
    for env in [AppEnvironment::Production, AppEnvironment::Staging] {
        let reply = call(&seam, &env, "liveParameters", json!({ "name": "restock" }))
            .await
            .expect("read");
        assert_eq!(reply, json!({ "values": [], "overrides": [] }));
    }
    let live = seam.live.lock().unwrap().clone();
    assert_eq!(live, [(live_target(), None), (live_target(), None)]);
    let err = call(
        &seam,
        &AppEnvironment::Production,
        "liveParameters",
        json!({ "name": "x", "app": "other" }),
    )
    .await
    .unwrap_err();
    assert!(err.as_str().contains("DecisionBadRequest"), "{err}");
}

/// `setLiveParameters` hands the seam the body without the name, as the app, from
/// production only: a staging or sandbox function's write would change what production's
/// runs read.
#[tokio::test]
async fn math_set_live_parameters_writes_from_production_only() {
    let seam = Recorder::default();
    let body = json!({
        "values": [{ "entity": "a", "parameter": "cover", "value": 4 }],
        "remove": { "overrides": [{ "entity": "a", "parameter": "cover" }] }
    });
    let mut payload = body.clone();
    payload["name"] = json!("restock");
    let reply = call(
        &seam,
        &AppEnvironment::Production,
        "setLiveParameters",
        payload.clone(),
    )
    .await
    .expect("written");
    assert_eq!(reply, json!({ "written": 1, "removed": 0 }));
    assert_eq!(
        seam.live.lock().unwrap().clone(),
        [(live_target(), Some(body))]
    );

    let err = call(
        &seam,
        &AppEnvironment::Staging,
        "setLiveParameters",
        payload,
    )
    .await
    .unwrap_err()
    .as_str()
    .to_string();
    assert!(err.contains("DecisionBadRequest"), "{err}");
    assert!(err.contains("production"), "{err}");
    assert_eq!(
        seam.live.lock().unwrap().len(),
        1,
        "a refused write never reaches the seam"
    );

    let seam = Recorder {
        refuse: Some(DecisionRunError::BadRequest(
            "`cover` is owned by app `x`".into(),
        )),
        ..Recorder::default()
    };
    let err = call(
        &seam,
        &AppEnvironment::Production,
        "setLiveParameters",
        json!({ "name": "restock" }),
    )
    .await
    .unwrap_err()
    .as_str()
    .to_string();
    assert!(
        err.contains("DecisionBadRequest: `cover` is owned by app `x`"),
        "{err}"
    );
}

/// `latestRun` asks for the newest done run of a mode, as the app, in the function's own
/// environment; none is `null`, not an error, so a first night reads as "nothing yet".
#[tokio::test]
async fn math_latest_run_reads_as_the_app_in_its_environment() {
    let seam = Recorder {
        found: true,
        ..Default::default()
    };
    let run = call(
        &seam,
        &AppEnvironment::Production,
        "latestRun",
        json!({ "name": "restock", "mode": "optimize" }),
    )
    .await
    .expect("found");
    assert_eq!(run["run"]["status"], "done");
    call(
        &seam,
        &AppEnvironment::Staging,
        "latestRun",
        json!({ "name": "restock", "mode": "backtest" }),
    )
    .await
    .expect("found");
    let asked = seam.latest.lock().unwrap().clone();
    let want = |mode, environment| DecisionLatestRun {
        workspace_id: WORKSPACE,
        app_slug: "restock".into(),
        decision_name: "restock".into(),
        mode,
        environment,
    };
    assert_eq!(
        asked,
        [
            want(
                DecisionRunMode::Optimize,
                DecisionRunEnvironment::Production
            ),
            want(DecisionRunMode::Backtest, DecisionRunEnvironment::Staging),
        ]
    );

    let none = call(
        &Recorder::default(),
        &AppEnvironment::Production,
        "latestRun",
        json!({ "name": "restock", "mode": "evaluate" }),
    )
    .await
    .expect("none is an answer");
    assert_eq!(none, Value::Null);

    for bad in [
        json!({ "name": "restock" }),
        json!({ "name": "restock", "mode": "search" }),
    ] {
        let err = call(&seam, &AppEnvironment::Production, "latestRun", bad)
            .await
            .unwrap_err();
        assert!(
            err.as_str().contains("DecisionBadRequest"),
            "{}",
            err.as_str()
        );
        assert!(err.as_str().contains("`mode"), "{}", err.as_str());
    }
}

/// `simulate({ mode: "evaluate", detail: true })` keeps the run's per-entity detail, so a
/// function can read each entity's actions back; a backtest keeps its own, and refuses it.
#[tokio::test]
async fn math_simulate_evaluate_keeps_detail_when_asked() {
    let seam = Recorder::default();
    let opts = json!({ "name": "restock", "mode": "evaluate", "candidates": [{ "cover": 7 }], "detail": true });
    call(&seam, &AppEnvironment::Production, "simulate", opts)
        .await
        .expect("queued");
    assert!(seam.starts.lock().unwrap()[0].keep_detail);

    let backtest = json!({ "name": "restock", "mode": "backtest", "detail": true,
                           "window": { "start": "2026-09-01", "end": "2026-10-01" } });
    let e = call(&seam, &AppEnvironment::Production, "simulate", backtest)
        .await
        .expect_err("refused");
    assert!(e.starts_with("DecisionBadRequest: "), "{e}");
    assert!(e.contains("`detail`"), "{e}");
    assert_eq!(seam.starts.lock().unwrap().len(), 1, "nothing more queued");
}

/// `detail(runId, filters)` reads a run's detail as the app, the filters passed through;
/// a run that is not the app's is `DecisionNotFound`, a bad id or filter a bad request.
#[tokio::test]
async fn math_detail_reads_as_the_app_with_its_filters() {
    let seam = Recorder {
        found: true,
        ..Default::default()
    };
    let view = call(
        &seam,
        &AppEnvironment::Production,
        "detail",
        json!({ "runId": RUN.to_string(), "candidate": 1, "field": "actions.list_qty", "limit": 500 }),
    )
    .await
    .expect("found");
    assert_eq!(view["rows"][0]["entity"], "A-1");
    assert_eq!(
        seam.details.lock().unwrap().clone(),
        [DecisionDetailQuery {
            workspace_id: WORKSPACE,
            app_slug: "restock".into(),
            run_id: RUN,
            candidate: Some(1),
            entity: None,
            field: Some("actions.list_qty".into()),
            limit: Some(500),
        }]
    );

    let missing = call(
        &Recorder::default(),
        &AppEnvironment::Production,
        "detail",
        json!({ "runId": RUN.to_string() }),
    )
    .await
    .expect_err("not this app's");
    assert!(missing.starts_with("DecisionNotFound: "), "{missing}");

    for bad in [
        json!({ "runId": "nope" }),
        json!({ "runId": RUN.to_string(), "app": "other" }),
        json!({ "runId": RUN.to_string(), "limit": -1 }),
    ] {
        let e = call(&seam, &AppEnvironment::Production, "detail", bad.clone())
            .await
            .expect_err("refused");
        assert!(e.starts_with("DecisionBadRequest: "), "{bad}: {e}");
    }
}
