//! The console's functions switch through the real routers in a staff
//! person's session: `PUT …/functions-access` flips `apps.functions_paused`,
//! audits once, writes nothing when the value is unchanged, and `GET` reads it
//! back; a publish token cannot flip it. (The sandbox agent token is sent to
//! the route by `second_refusal_writes`; what the switch stops is in
//! `kill_switches`.)

use axum::Extension;
use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use oxy_api_custom_apps::admin::apps::functions_access::{
    FUNCTION_ACCESS_CHANGED, FUNCTIONS_ACCESS_CHANGED, FunctionsAccessRequest, set_functions_access,
};
use oxy_authn::types::AppPublishTokenAuth;
use oxy_surface_core::agent_refusal::RefuseSandboxAgent;
use serde_json::json;
use uuid::Uuid;

use crate::promote_rollback::{audit_rows, person};
use crate::sandbox_agent_token::fixture::{agent, app_model};

#[tokio::test]
async fn the_functions_switch_flips_audits_once_and_reads_back() {
    let agent = agent().await;
    let uri = format!("/customer-apps/{}/functions-access", agent.app.id);
    let (status, body) = person(&agent, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({ "paused": false, "pause": null, "functions": {} })
    );

    let (status, body) = person(&agent, "PUT", &uri, Some(json!({ "paused": false }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        audit_rows(&agent, FUNCTIONS_ACCESS_CHANGED)
            .await
            .is_empty(),
        "no change, no row"
    );

    let (status, body) = person(&agent, "PUT", &uri, Some(json!({ "paused": true }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["paused"], true);
    assert_eq!(body["pause"]["scope"], "all");
    assert!(app_model(&agent.t.db, agent.app.id).await.functions_paused);
    let audited = audit_rows(&agent, FUNCTIONS_ACCESS_CHANGED).await;
    assert_eq!(audited.len(), 1, "{audited:?}");
    assert_eq!(
        audited[0].before,
        Some(json!({ "paused": false, "reason": null, "until": null }))
    );
    assert_eq!(
        audited[0].after,
        Some(json!({ "paused": true, "reason": "", "until": null }))
    );
    assert_eq!(audited[0].target_id, Some(agent.app.id.to_string()));

    let (status, _) = person(&agent, "PUT", &uri, Some(json!({ "paused": true }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        audit_rows(&agent, FUNCTIONS_ACCESS_CHANGED).await.len(),
        1,
        "unchanged: no second row"
    );
    let (_, read) = person(&agent, "GET", &uri, None).await;
    assert_eq!(read["paused"], true);

    let missing = format!("/customer-apps/{}/functions-access", Uuid::new_v4());
    let (status, _) = person(&agent, "GET", &missing, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_publish_token_cannot_flip_the_functions_switch() {
    let agent = agent().await;
    let marker = Extension(AppPublishTokenAuth {
        token_id: Uuid::new_v4(),
        app_id: Some(agent.app.id),
        machine_identity: None,
    });
    let refused = set_functions_access(
        RefuseSandboxAgent,
        agent.t.guest(),
        Some(marker),
        Path(agent.app.id),
        Json(FunctionsAccessRequest {
            paused: true,
            ..Default::default()
        }),
    )
    .await
    .expect_err("a publish token's switch")
    .into_response();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert!(!app_model(&agent.t.db, agent.app.id).await.functions_paused);
    assert!(
        audit_rows(&agent, FUNCTIONS_ACCESS_CHANGED)
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn a_function_pause_needs_a_reason_keeps_its_scope_audits_once_and_clears() {
    let agent = agent().await;
    let app = agent.app.id;
    let uri = format!("/customer-apps/{app}/functions-access/sync-menu");
    let app_uri = format!("/customer-apps/{app}/functions-access");

    let (status, body) = person(&agent, "PUT", &uri, Some(json!({ "paused": true }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "reason_required");
    let long = "x".repeat(501);
    let (status, body) = person(
        &agent,
        "PUT",
        &uri,
        Some(json!({ "paused": true, "reason": long })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "reason_too_long");
    let past = (chrono::Utc::now() - chrono::Duration::minutes(1)).to_rfc3339();
    let (status, body) = person(
        &agent,
        "PUT",
        &uri,
        Some(json!({ "paused": true, "reason": "r", "until": past })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "until_in_past");
    let bad = format!("/customer-apps/{app}/functions-access/Not_A_Name");
    let (status, body) = person(
        &agent,
        "PUT",
        &bad,
        Some(json!({ "paused": true, "reason": "r" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "invalid_function_name");
    assert!(
        audit_rows(&agent, FUNCTION_ACCESS_CHANGED).await.is_empty(),
        "a refusal writes nothing"
    );

    let pause = json!({ "paused": true, "scope": "schedule", "reason": "bad feed" });
    let (status, body) = person(&agent, "PUT", &uri, Some(pause.clone())).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["paused"], false, "the app itself is not paused");
    assert_eq!(body["functions"]["sync-menu"]["scope"], "schedule");
    assert_eq!(body["functions"]["sync-menu"]["reason"], "bad feed");
    let row = app_model(&agent.t.db, app).await;
    assert!(!row.functions_paused);
    assert!(row.function_pauses.get("sync-menu").is_some());
    let audited = audit_rows(&agent, FUNCTION_ACCESS_CHANGED).await;
    assert_eq!(audited.len(), 1, "{audited:?}");
    assert_eq!(audited[0].target_id, Some(app.to_string()));
    assert_eq!(audited[0].before.as_ref().unwrap()["function"], "sync-menu");
    assert_eq!(
        audited[0].after.as_ref().unwrap()["pause"]["reason"],
        "bad feed"
    );

    // The same request again changes nothing.
    let (status, _) = person(&agent, "PUT", &uri, Some(pause)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(audit_rows(&agent, FUNCTION_ACCESS_CHANGED).await.len(), 1);

    // The list and the single-app body count it.
    let (_, detail) = person(&agent, "GET", &format!("/customer-apps/{app}"), None).await;
    assert_eq!(detail["paused_functions"], 1, "{detail}");
    assert_eq!(detail["functions_paused"], false);
    let (_, read) = person(&agent, "GET", &app_uri, None).await;
    assert_eq!(
        read["functions"]["sync-menu"]["by"],
        body["functions"]["sync-menu"]["by"]
    );

    let (status, body) = person(&agent, "PUT", &uri, Some(json!({ "paused": false }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["functions"], json!({}));
    assert_eq!(audit_rows(&agent, FUNCTION_ACCESS_CHANGED).await.len(), 2);
    let (_, detail) = person(&agent, "GET", &format!("/customer-apps/{app}"), None).await;
    assert_eq!(detail["paused_functions"], 0);
}

#[tokio::test]
async fn the_app_switch_keeps_a_reason_and_an_until_and_resuming_drops_the_note() {
    let agent = agent().await;
    let uri = format!("/customer-apps/{}/functions-access", agent.app.id);
    let until = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    let (status, body) = person(
        &agent,
        "PUT",
        &uri,
        Some(json!({ "paused": true, "reason": "incident 42", "until": until })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["pause"]["reason"], "incident 42");
    assert!(body["pause"]["until"].is_string());
    let (_, detail) = person(
        &agent,
        "GET",
        &format!("/customer-apps/{}", agent.app.id),
        None,
    )
    .await;
    assert_eq!(detail["functions_paused"], true, "{detail}");

    let (_, body) = person(&agent, "PUT", &uri, Some(json!({ "paused": false }))).await;
    assert_eq!(
        body,
        json!({ "paused": false, "pause": null, "functions": {} })
    );
    assert_eq!(audit_rows(&agent, FUNCTIONS_ACCESS_CHANGED).await.len(), 2);
}

/// Two operators pausing two different functions of one app at the same
/// moment both land: the read and the write share one locked transaction.
/// (Without the row lock each reads the map, adds its own entry and writes
/// the whole map back, so one entry can be lost; the interleaving is a race,
/// so this is a guard that fails often, not always, on the unlocked code.)
#[tokio::test]
async fn two_operators_pausing_two_functions_at_once_both_land() {
    let agent = agent().await;
    let app = agent.app.id;
    let one = format!("/customer-apps/{app}/functions-access/alpha");
    let two = format!("/customer-apps/{app}/functions-access/beta");
    let body = json!({ "paused": true, "reason": "both" });
    for round in 0..8 {
        let (a, b) = tokio::join!(
            person(&agent, "PUT", &one, Some(body.clone())),
            person(&agent, "PUT", &two, Some(body.clone())),
        );
        assert_eq!(a.0, StatusCode::OK, "{round}: {}", a.1);
        assert_eq!(b.0, StatusCode::OK, "{round}: {}", b.1);
        let row = app_model(&agent.t.db, app).await;
        assert!(
            row.function_pauses.get("alpha").is_some(),
            "{round}: lost alpha"
        );
        assert!(
            row.function_pauses.get("beta").is_some(),
            "{round}: lost beta"
        );
        assert_eq!(
            queue_holds(&agent.t.db, app).await.len(),
            2,
            "{round}: the queue holds both, as the map does"
        );
        for uri in [&one, &two] {
            let (status, _) = person(&agent, "PUT", uri, Some(json!({ "paused": false }))).await;
            assert_eq!(status, StatusCode::OK);
        }
    }
}

/// Store `app` as an app-level pause leaves it once its hour has passed: the
/// switch still on, beside a note whose `until` is behind us.
async fn store_an_app_pause_that_ran_out(db: &sea_orm::DatabaseConnection, app: Uuid) {
    use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait};
    let at = chrono::Utc::now() - chrono::Duration::hours(2);
    let mut row: entity::apps::ActiveModel = entity::apps::Entity::find_by_id(app)
        .one(db)
        .await
        .unwrap()
        .unwrap()
        .into();
    row.functions_paused = Set(true);
    row.function_pauses = Set(json!({ "*": {
        "scope": "all", "reason": "incident 42", "by": "ana@oxy.tech",
        "at": at.to_rfc3339(), "until": (at + chrono::Duration::hours(1)).to_rfc3339(),
    }}));
    row.update(db).await.unwrap();
}

/// An app pause whose time ran out stays over after a later write. Pausing or
/// resuming one function drops the expired note from the map; the switch the
/// note kept open is stored off in the same write, or the whole app would
/// answer 503 again with no note and no end.
#[tokio::test]
async fn an_app_pause_that_ran_out_stays_over_after_a_function_is_paused() {
    let agent = agent().await;
    let app = agent.app.id;
    let app_uri = format!("/customer-apps/{app}/functions-access");
    store_an_app_pause_that_ran_out(&agent.t.db, app).await;
    let (_, read) = person(&agent, "GET", &app_uri, None).await;
    assert_eq!(read["paused"], false, "ran out an hour ago: {read}");

    let uri = format!("/customer-apps/{app}/functions-access/sync-menu");
    let pause = json!({ "paused": true, "reason": "bad feed" });
    let (status, body) = person(&agent, "PUT", &uri, Some(pause)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["paused"], false, "{body}");
    assert_eq!(body["pause"], json!(null));
    let row = app_model(&agent.t.db, app).await;
    assert!(!row.functions_paused, "the switch is stored off");
    assert!(row.function_pauses.get("*").is_none());
    assert!(row.function_pauses.get("sync-menu").is_some());
    let (_, detail) = person(&agent, "GET", &format!("/customer-apps/{app}"), None).await;
    assert_eq!(detail["functions_paused"], false, "{detail}");
}

/// Resuming an app whose pause already ran out stores the switch off, so a
/// reader of the switch alone (an older build) agrees the app runs.
#[tokio::test]
async fn resuming_an_app_whose_pause_ran_out_stores_the_switch_off() {
    let agent = agent().await;
    let app = agent.app.id;
    store_an_app_pause_that_ran_out(&agent.t.db, app).await;
    let uri = format!("/customer-apps/{app}/functions-access");
    let (status, body) = person(&agent, "PUT", &uri, Some(json!({ "paused": false }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!({ "paused": false, "pause": null, "functions": {} })
    );
    let row = app_model(&agent.t.db, app).await;
    assert!(!row.functions_paused);
    assert_eq!(row.function_pauses, json!({}));
}

/// The queue's copy of `app`'s function pauses (`agentic_runtime::function_hold`):
/// `(scope, target, reason, expires_at)`, by target.
async fn queue_holds(
    db: &sea_orm::DatabaseConnection,
    app: Uuid,
) -> Vec<(
    String,
    String,
    String,
    Option<chrono::DateTime<chrono::FixedOffset>>,
)> {
    use sea_orm::ConnectionTrait;
    db.query_all_raw(sea_orm::Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT scope, target, reason, expires_at FROM agentic_queue_pauses \
         WHERE scope IN ('app_function', 'app_function_schedule') \
           AND split_part(target, '/', 1) = $1 \
         ORDER BY target",
        [app.to_string().into()],
    ))
    .await
    .expect("read the queue's pauses")
    .into_iter()
    .map(|row| {
        (
            row.try_get("", "scope").unwrap(),
            row.try_get("", "target").unwrap(),
            row.try_get("", "reason").unwrap(),
            row.try_get("", "expires_at").unwrap(),
        )
    })
    .collect()
}

/// Every write of the map mirrors the pauses in force into the queue, in its
/// transaction, so the queue holds the function's queued runs: scope `all`
/// as `app_function`, `schedule` as `app_function_schedule`, the `until` as
/// `expires_at`. Resuming one function removes its row only; the app-level
/// switch leaves them; resuming the last leaves none.
#[tokio::test]
async fn a_function_pause_is_mirrored_where_the_queue_holds_its_runs() {
    let agent = agent().await;
    let app = agent.app.id;
    let sync_menu = format!("/customer-apps/{app}/functions-access/sync-menu");
    let beta = format!("/customer-apps/{app}/functions-access/beta");
    let until = (chrono::Utc::now() + chrono::Duration::hours(2))
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();

    let (status, body) = person(
        &agent,
        "PUT",
        &sync_menu,
        Some(json!({ "paused": true, "reason": "bad feed", "until": until })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let held = queue_holds(&agent.t.db, app).await;
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].0, "app_function");
    assert_eq!(held[0].1, format!("{app}/sync-menu"));
    assert_eq!(held[0].2, "bad feed");
    assert_eq!(
        held[0].3.map(|at| at.to_utc().to_rfc3339()),
        Some(
            chrono::DateTime::parse_from_rfc3339(&until)
                .unwrap()
                .to_utc()
                .to_rfc3339()
        ),
        "it lifts in the queue when it lifts at admission"
    );

    let (status, body) = person(
        &agent,
        "PUT",
        &sync_menu,
        Some(json!({ "paused": true, "scope": "schedule", "reason": "bad feed" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = person(
        &agent,
        "PUT",
        &beta,
        Some(json!({ "paused": true, "reason": "noisy" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let held: Vec<(String, String)> = queue_holds(&agent.t.db, app)
        .await
        .into_iter()
        .map(|(scope, target, _, until)| {
            assert_eq!(until, None, "{target}");
            (scope, target)
        })
        .collect();
    assert_eq!(
        held,
        vec![
            ("app_function".to_string(), format!("{app}/beta")),
            (
                "app_function_schedule".to_string(),
                format!("{app}/sync-menu")
            ),
        ]
    );

    // A copy gone missing (a pause stored before the copy existed) comes back
    // when the same pause is asked for again, though nothing is stored.
    {
        use sea_orm::ConnectionTrait;
        agent
            .t
            .db
            .execute_raw(sea_orm::Statement::from_sql_and_values(
                sea_orm::DatabaseBackend::Postgres,
                "DELETE FROM agentic_queue_pauses WHERE target = $1",
                [format!("{app}/beta").into()],
            ))
            .await
            .unwrap();
    }
    let audited = audit_rows(&agent, FUNCTION_ACCESS_CHANGED).await.len();
    let (status, _) = person(
        &agent,
        "PUT",
        &beta,
        Some(json!({ "paused": true, "reason": "noisy" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        audit_rows(&agent, FUNCTION_ACCESS_CHANGED).await.len(),
        audited,
        "nothing changed, so nothing is audited"
    );
    assert_eq!(queue_holds(&agent.t.db, app).await.len(), 2);

    let (status, _) = person(&agent, "PUT", &sync_menu, Some(json!({ "paused": false }))).await;
    assert_eq!(status, StatusCode::OK);
    let app_uri = format!("/customer-apps/{app}/functions-access");
    let (status, body) = person(
        &agent,
        "PUT",
        &app_uri,
        Some(json!({ "paused": true, "reason": "incident" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let held = queue_holds(&agent.t.db, app).await;
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].1, format!("{app}/beta"));

    let (status, _) = person(&agent, "PUT", &app_uri, Some(json!({ "paused": false }))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = person(&agent, "PUT", &beta, Some(json!({ "paused": false }))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(queue_holds(&agent.t.db, app).await.is_empty());
}

/// The ids of app `app`'s mirrored rows, by target.
async fn queue_hold_ids(db: &sea_orm::DatabaseConnection, app: &str) -> Vec<(String, Uuid)> {
    use sea_orm::ConnectionTrait;
    db.query_all_raw(sea_orm::Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT target, id FROM agentic_queue_pauses \
         WHERE scope IN ('app_function', 'app_function_schedule') \
           AND split_part(target, '/', 1) = $1 \
         ORDER BY target",
        [app.into()],
    ))
    .await
    .expect("read the queue's pauses")
    .into_iter()
    .map(|row| {
        (
            row.try_get("", "target").unwrap(),
            row.try_get("", "id").unwrap(),
        )
    })
    .collect()
}

/// A write that skipped the mirror (a build from before it, serving during a
/// rolling deploy or after a revert) is healed with nobody writing again: a
/// resume that left the queue's row is cleared, a pause that wrote none gets
/// one, an app that is gone loses its rows, and an app in agreement is left
/// as it is, its rows keeping their ids.
#[tokio::test]
async fn a_mirror_a_write_skipped_is_reconciled_without_a_write() {
    use oxy_api_custom_apps::admin::apps::function_hold_reconcile::{
        apps_to_reconcile, reconcile_app,
    };
    use sea_orm::ConnectionTrait;
    let agent = agent().await;
    let db = &agent.t.db;
    let app = agent.app.id;
    let app_id = app.to_string();
    let exec = |sql: &'static str, values: Vec<sea_orm::Value>| async move {
        db.execute_raw(sea_orm::Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            sql,
            values,
        ))
        .await
        .unwrap();
    };

    let beta = format!("/customer-apps/{app}/functions-access/beta");
    let (status, body) = person(
        &agent,
        "PUT",
        &beta,
        Some(json!({ "paused": true, "reason": "noisy" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let until = (chrono::Utc::now() + chrono::Duration::hours(2))
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    let gamma = format!("/customer-apps/{app}/functions-access/gamma");
    let (status, body) = person(
        &agent,
        "PUT",
        &gamma,
        Some(json!({ "paused": true, "reason": "timed", "until": until })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let before = queue_hold_ids(db, &app_id).await;
    assert_eq!(before.len(), 2, "{before:?}");
    assert!(!reconcile_app(db, &app_id).await.unwrap(), "in agreement");
    assert_eq!(
        queue_hold_ids(db, &app_id).await,
        before,
        "an app in agreement, a timed pause among them, is not rewritten"
    );

    // `gamma` runs out: the map still names it (nothing wrote since) and its
    // row is still there (the purge has not run). Neither holds, so a pause
    // running out is no difference to rewrite.
    exec(
        "UPDATE apps SET function_pauses = jsonb_set(function_pauses, '{gamma,until}', \
             to_jsonb($2::text)) WHERE id = $1",
        vec![
            app.into(),
            (chrono::Utc::now() - chrono::Duration::minutes(1))
                .to_rfc3339()
                .into(),
        ],
    )
    .await;
    exec(
        "UPDATE agentic_queue_pauses SET expires_at = now() - interval '1 minute' \
         WHERE target = $1",
        vec![format!("{app}/gamma").into()],
    )
    .await;
    assert!(
        !reconcile_app(db, &app_id).await.unwrap(),
        "a pause that ran out is not a difference"
    );
    assert_eq!(queue_hold_ids(db, &app_id).await, before);

    // An old build resumes `beta`: the map is cleared, the queue's row stays.
    exec(
        "UPDATE apps SET function_pauses = '{}'::jsonb WHERE id = $1",
        vec![app.into()],
    )
    .await;
    assert_eq!(
        queue_holds(db, app).await.len(),
        2,
        "beta's stale row, and gamma's run out and not yet purged"
    );
    assert!(apps_to_reconcile(db).await.unwrap().contains(&app_id));
    assert!(reconcile_app(db, &app_id).await.unwrap());
    assert!(
        queue_holds(db, app).await.is_empty(),
        "a resumed function is held no longer"
    );

    // An old build pauses `sync-menu`, cron only: the map has it, the queue
    // has nothing.
    exec(
        "UPDATE apps SET function_pauses = $2 WHERE id = $1",
        vec![
            app.into(),
            json!({ "sync-menu": {
                "scope": "schedule",
                "reason": "bad feed",
                "by": "ana@example.com",
                "at": chrono::Utc::now().to_rfc3339(),
            }})
            .into(),
        ],
    )
    .await;
    assert!(apps_to_reconcile(db).await.unwrap().contains(&app_id));
    assert!(reconcile_app(db, &app_id).await.unwrap());
    let held = queue_holds(db, app).await;
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(
        (held[0].0.as_str(), held[0].1.clone(), held[0].2.as_str()),
        (
            "app_function_schedule",
            format!("{app}/sync-menu"),
            "bad feed"
        )
    );
    assert!(
        !reconcile_app(db, &app_id).await.unwrap(),
        "now in agreement"
    );

    // Rows for apps that are gone, by a well-formed id and by a malformed one.
    let gone = Uuid::new_v4().to_string();
    for target in [format!("{gone}/f"), "not-an-app/f".to_string()] {
        exec(
            "INSERT INTO agentic_queue_pauses (id, scope, target, reason, paused_by, paused_at) \
             VALUES ($1, 'app_function', $2, 'r', 'ana', now())",
            vec![Uuid::new_v4().into(), target.into()],
        )
        .await;
    }
    let listed = apps_to_reconcile(db).await.unwrap();
    for app_id in [gone.as_str(), "not-an-app"] {
        assert!(listed.iter().any(|a| a == app_id), "{app_id} in {listed:?}");
        assert!(reconcile_app(db, app_id).await.unwrap());
        assert!(queue_hold_ids(db, app_id).await.is_empty(), "{app_id}");
    }
}

/// Queue a Run now of `app`'s `function`, as the console's Run now does.
async fn queue_run(db: &sea_orm::DatabaseConnection, app: Uuid, function: &str) -> String {
    use agentic_runtime::app_function_queue::{AppFunctionJob, enqueue_app_function_job_in};
    let app = app.to_string();
    enqueue_app_function_job_in(
        db,
        &oxy_airconductor::task_queue::DurableTaskQueue,
        AppFunctionJob {
            app_id: &app,
            function_name: function,
            workspace_id: Uuid::new_v4(),
            policy: None,
            trigger: "manual",
            input: None,
            traceparent: None,
            concurrency: None,
        },
        None,
    )
    .await
    .expect("queue the run")
}

/// `run`'s status and error, and its root queue row's status.
async fn run_state(
    db: &sea_orm::DatabaseConnection,
    run: &str,
) -> (String, Option<String>, String) {
    use sea_orm::ConnectionTrait;
    let row = db
        .query_one_raw(sea_orm::Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT r.task_status, r.error_message, q.queue_status \
             FROM agentic_runs r JOIN agentic_task_queue q ON q.task_id = r.id \
             WHERE r.id = $1",
            [run.into()],
        ))
        .await
        .expect("read the run")
        .expect("the run");
    (
        row.try_get("", "task_status").unwrap(),
        row.try_get("", "error_message").unwrap(),
        row.try_get("", "queue_status").unwrap(),
    )
}

/// The queue's copy of `app`'s own switch: `(reason, paused_by)`.
async fn app_hold(db: &sea_orm::DatabaseConnection, app: Uuid) -> Option<(String, String)> {
    use sea_orm::ConnectionTrait;
    db.query_one_raw(sea_orm::Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT reason, paused_by FROM agentic_queue_pauses \
         WHERE scope = 'app_functions_paused' AND target = $1",
        [app.to_string().into()],
    ))
    .await
    .expect("read the queue's pauses")
    .map(|row| {
        (
            row.try_get("", "reason").unwrap(),
            row.try_get("", "paused_by").unwrap(),
        )
    })
}

/// The app-level switch is mirrored where the queue holds the app's runs,
/// beside the function pauses, and goes with a resume. A resume with
/// `discardQueued` drops the runs the switch held, ends each `cancelled` with
/// the reason, says how many and audits it; without it they stay queued to
/// start. `discardQueued` with a pause is refused, and with nothing to lift
/// drops nothing.
#[tokio::test]
async fn an_app_pause_holds_in_the_queue_and_a_resume_can_drop_what_it_held() {
    let agent = agent().await;
    let app = agent.app.id;
    let db = &agent.t.db;
    let uri = format!("/customer-apps/{app}/functions-access");

    let (status, body) = person(
        &agent,
        "PUT",
        &uri,
        Some(json!({ "paused": true, "discardQueued": true })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "discard_needs_resume");

    let (status, body) = person(
        &agent,
        "PUT",
        &uri,
        Some(json!({ "paused": true, "reason": "posting duplicates" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (reason, by) = app_hold(db, app).await.expect("the switch is mirrored");
    assert_eq!(reason, "posting duplicates");
    assert!(!by.is_empty());
    let kept = queue_run(db, app, "refresh").await;

    // A plain resume leaves the backlog to start.
    let (status, body) = person(&agent, "PUT", &uri, Some(json!({ "paused": false }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.get("discarded").is_none(), "{body}");
    assert_eq!(app_hold(db, app).await, None);
    assert_eq!(run_state(db, &kept).await.2, "queued");

    // Paused again with the backlog still waiting, then resumed with a discard.
    let (status, _) = person(
        &agent,
        "PUT",
        &uri,
        Some(json!({ "paused": true, "reason": "again" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let also = queue_run(db, app, "sync").await;
    let (status, body) = person(
        &agent,
        "PUT",
        &uri,
        Some(json!({ "paused": false, "discardQueued": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["paused"], false);
    assert_eq!(body["discarded"], 2, "{body}");
    assert_eq!(app_hold(db, app).await, None);
    for run in [&kept, &also] {
        let (status, error, queue) = run_state(db, run).await;
        assert_eq!(status, "cancelled", "{run}");
        assert_eq!(queue, "cancelled", "{run}");
        let error = error.unwrap_or_default();
        assert!(error.starts_with("discarded:"), "{error}");
    }
    let audited = audit_rows(&agent, FUNCTIONS_ACCESS_CHANGED).await;
    assert_eq!(
        audited.last().and_then(|row| row.after.clone()),
        Some(json!({ "paused": false, "reason": null, "until": null, "discarded": 2 }))
    );

    // Nothing to lift: nothing dropped, and a run queued now stays.
    let later = queue_run(db, app, "refresh").await;
    let (status, body) = person(
        &agent,
        "PUT",
        &uri,
        Some(json!({ "paused": false, "discardQueued": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["discarded"], 0, "{body}");
    assert_eq!(run_state(db, &later).await.2, "queued");
}

/// A switch an old build stored (on, with no note, and no queue row) is
/// mirrored by the reconcile, and dropped by it once stored off.
#[tokio::test]
async fn an_app_switch_a_write_left_unmirrored_is_reconciled() {
    use oxy_api_custom_apps::admin::apps::function_hold_reconcile::{
        apps_to_reconcile, reconcile_app,
    };
    use sea_orm::ConnectionTrait;
    let agent = agent().await;
    let db = &agent.t.db;
    let app = agent.app.id;
    let set = |on: bool| async move {
        db.execute_raw(sea_orm::Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "UPDATE apps SET functions_paused = $2 WHERE id = $1",
            [app.into(), on.into()],
        ))
        .await
        .unwrap();
    };
    set(true).await;
    assert!(
        apps_to_reconcile(db)
            .await
            .unwrap()
            .contains(&app.to_string())
    );
    assert!(reconcile_app(db, &app.to_string()).await.unwrap());
    assert_eq!(
        app_hold(db, app).await,
        Some((String::new(), String::new()))
    );
    assert!(
        !reconcile_app(db, &app.to_string()).await.unwrap(),
        "now in agreement"
    );
    set(false).await;
    assert!(reconcile_app(db, &app.to_string()).await.unwrap());
    assert_eq!(app_hold(db, app).await, None);
}

/// The `pause_app_functions` row with `orgs` overridden to on, as of `written`.
fn org_flag_row(
    orgs: serde_json::Value,
    written: chrono::DateTime<chrono::Utc>,
) -> entity::feature_flag::Model {
    entity::feature_flag::Model {
        key: oxy_feature_flags::PAUSE_APP_FUNCTIONS.to_string(),
        enabled: false,
        updated_at: written.fixed_offset(),
        targeting: Some(json!({
            "enabled": true,
            "orgs": orgs,
            "fallthrough": { "type": "variant", "variant": "off" },
        })),
    }
}

/// Whether the queue holds app `app`'s runs.
async fn app_held(db: &sea_orm::DatabaseConnection, app: &str) -> bool {
    agentic_runtime::function_hold::holds(db, app, "any", None)
        .await
        .unwrap()
}

fn ids(of: &[&String]) -> std::collections::BTreeSet<String> {
    of.iter().map(|s| (*s).clone()).collect()
}

/// The org switch's rows follow the flag as admission reads it: an org the
/// rules stop has a row for each of its apps; another org's apps have none.
/// Once the flag stops it no more, the row waits until every pod has had time
/// to see the change, then goes. A gone app's row goes at once.
#[tokio::test]
async fn the_org_switch_is_mirrored_for_each_app_and_lifted_once_every_pod_sees_it() {
    use oxy_api_custom_apps::admin::apps::org_function_hold::{OrgPass, OrgSwitch, reconcile_with};
    let agent = agent().await;
    let db = &agent.t.db;
    let (stopped, other) = (Uuid::new_v4(), Uuid::new_v4());
    let [a1, a2, b1, gone] = std::array::from_fn(|_| Uuid::new_v4().to_string());
    let apps = [
        (a1.clone(), stopped),
        (a2.clone(), stopped),
        (b1.clone(), other),
    ]
    .into_iter()
    .collect();
    let now = chrono::Utc::now();
    let on = org_flag_row(json!({ stopped.to_string(): "on" }), now);
    let switch = OrgSwitch::of_row(Some(&on)).unwrap();
    assert!(switch.stops(stopped));
    assert!(!switch.stops(other));

    agentic_runtime::function_hold::org_hold(db, &gone, "r", "flag:pause_app_functions")
        .await
        .unwrap();
    let pass = reconcile_with(db, &switch, &apps, &ids(&[&gone]), now)
        .await
        .unwrap();
    let want = OrgPass {
        held: 2,
        released: 1,
        waiting: 0,
    };
    assert_eq!(pass, want);
    assert!(app_held(db, &a1).await && app_held(db, &a2).await);
    assert!(!app_held(db, &b1).await);
    let again = reconcile_with(db, &switch, &apps, &ids(&[&a1, &a2]), now)
        .await
        .unwrap();
    assert_eq!(again, OrgPass::default(), "in agreement: nothing written");

    // The override removed: kept while pods may still serve "stopped"…
    let switch = OrgSwitch::of_row(Some(&org_flag_row(json!({}), now))).unwrap();
    let pass = reconcile_with(db, &switch, &apps, &ids(&[&a1, &a2]), now)
        .await
        .unwrap();
    assert_eq!(pass.waiting, 2, "{pass:?}");
    assert!(app_held(db, &a1).await);
    // …then lifted once every pod has had its refreshes.
    let later = now + chrono::Duration::minutes(5);
    let pass = reconcile_with(db, &switch, &apps, &ids(&[&a1, &a2]), later)
        .await
        .unwrap();
    assert_eq!(pass.released, 2, "{pass:?}");
    assert!(!app_held(db, &a1).await);

    // No row at all is the registry default: nobody stopped.
    assert!(!OrgSwitch::of_row(None).unwrap().stops(stopped));
}
