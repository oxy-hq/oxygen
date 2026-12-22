//! The org kill switches at the custom-app doors, driven through the real
//! handlers and the real flag cache, loaded from a `feature_flags` row as an
//! operator's `oxyc flags rules … --set-org <org>=on` writes it:
//!
//! - `pause_app_webhooks`: a signed delivery to a stopped org is a `503` with
//!   `Retry-After` and nothing is queued; off again, the same delivery is
//!   taken;
//! - `pause_app_functions`: a run already queued for a stopped org fails at
//!   admission with the reason and leaves no invocation row; off again, it
//!   runs;
//! - one app's own switch (`apps.functions_paused`): its deliveries are a
//!   `503` and its queued run fails at admission, while another app of the
//!   same org is taken; off again, the run runs.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::Response;
use chrono::Utc;
use oxy_server::custom_apps_functions_door::webhooks::app_function::app_function_webhook;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait};
use serde_json::json;
use uuid::Uuid;

use crate::common::demo_workspace_id;
use crate::custom_app_functions_fixture::{
    BUILD_ID, Tenant, invocations, promote_staging, publish_build, seeded_tenant,
};
use crate::env_schedules::run_spec;
use crate::env_webhooks::{
    BODY, hook, queued_webhooks, set_secret, signed, use_a_fixed_encryption_key,
};
use crate::promote_checks_fixture::flag_db;

/// `switch` serves `variant` to `org`, everyone else off: the row an org
/// override writes. The flag's own switch is in the document.
async fn set_org(t: &Tenant, switch: &'static str, org: Uuid, variant: &str) {
    let row = entity::feature_flag::ActiveModel {
        key: Set(switch.to_string()),
        enabled: Set(false),
        updated_at: Set(Utc::now().fixed_offset()),
        targeting: Set(Some(json!({
            "enabled": true,
            "orgs": { org.to_string(): variant },
            "fallthrough": { "type": "variant", "variant": "off" },
        }))),
    };
    let exists = entity::feature_flag::Entity::find_by_id(switch.to_string())
        .one(&t.db)
        .await
        .expect("read the flag row")
        .is_some();
    if exists {
        row.update(&t.db).await.map(|_| ())
    } else {
        row.insert(&t.db).await.map(|_| ())
    }
    .expect("write the override");
    oxy_feature_flags::cache::load_once(flag_db(&t.db))
        .await
        .expect("load the flag cache");
}

/// A production app whose `hook` function takes signed webhooks.
async fn hooked_app(t: &Tenant, slug: &str) -> Uuid {
    use_a_fixed_encryption_key();
    let app_id = publish_build(t, slug, demo_workspace_id(), BUILD_ID, false, &[hook()])
        .await
        .app_id;
    set_secret(t, app_id, None, "prod-key").await;
    promote_staging(t, app_id).await;
    app_id
}

async fn deliver(t: &Tenant, slug: &str) -> Response {
    let path = Path((t.org_slug.clone(), slug.to_string(), "hook".to_string()));
    let runs = State(oxy_server::custom_apps_function_runs());
    app_function_webhook(runs, path, signed("prod-key"), Bytes::from_static(BODY)).await
}

#[tokio::test]
async fn a_stopped_orgs_webhooks_are_refused_until_the_switch_is_off() {
    let t = seeded_tenant().await;
    let app = hooked_app(&t, "kill-hook").await;

    set_org(&t, oxy_feature_flags::PAUSE_APP_WEBHOOKS, t.org_id, "on").await;
    let refused = deliver(&t, "kill-hook").await;
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        refused.headers().contains_key(header::RETRY_AFTER),
        "the sender is told when to come back"
    );
    assert!(
        queued_webhooks(&t.db, app).await.is_empty(),
        "nothing is queued while the switch is on"
    );

    set_org(&t, oxy_feature_flags::PAUSE_APP_WEBHOOKS, t.org_id, "off").await;
    assert_eq!(
        deliver(&t, "kill-hook").await.status(),
        StatusCode::ACCEPTED
    );
    assert_eq!(queued_webhooks(&t.db, app).await.len(), 1);
}

#[tokio::test]
async fn a_stopped_orgs_queued_run_fails_at_admission_and_runs_nothing() {
    let t = seeded_tenant().await;
    let app = hooked_app(&t, "kill-fn").await;
    // Taken before the switch, as a delivery in flight during an incident is.
    assert_eq!(deliver(&t, "kill-fn").await.status(), StatusCode::ACCEPTED);
    let (_, spec) = queued_webhooks(&t.db, app).await.remove(0);
    let spec: agentic_core::delegation::TaskSpec =
        serde_json::from_value(spec).expect("a TaskSpec");

    set_org(&t, oxy_feature_flags::PAUSE_APP_FUNCTIONS, t.org_id, "on").await;
    let outcome = run_spec(&t.db, spec.clone()).await;
    let agentic_core::delegation::TaskOutcome::Failed(why) = outcome else {
        panic!("a stopped org's run fails: {outcome:?}");
    };
    assert!(why.contains("paused"), "{why}");
    assert!(
        invocations(&t.db, app, "hook").await.is_empty(),
        "refused before the invocation row"
    );

    set_org(&t, oxy_feature_flags::PAUSE_APP_FUNCTIONS, t.org_id, "off").await;
    let outcome = run_spec(&t.db, spec).await;
    assert!(
        matches!(outcome, agentic_core::delegation::TaskOutcome::Done { .. }),
        "off again, the run runs: {outcome:?}"
    );
    let modes: Vec<String> = invocations(&t.db, app, "hook")
        .await
        .into_iter()
        .map(|row| row.mode)
        .collect();
    assert_eq!(modes, vec!["webhook".to_string()]);
}

/// Set `apps.functions_paused`, as the console's switch does, and drop this
/// replica's cached resolution of the app, as it does.
async fn pause_app(t: &Tenant, app: Uuid, paused: bool) {
    let mut row: entity::apps::ActiveModel = entity::apps::Entity::find_by_id(app)
        .one(&t.db)
        .await
        .expect("read the app")
        .expect("the app")
        .into();
    row.functions_paused = Set(paused);
    row.update(&t.db).await.expect("set the switch");
    oxy_custom_apps::cache::invalidate_app_resolution_cache_for_app(app);
}

#[tokio::test]
async fn a_paused_app_is_refused_at_both_doors_and_its_sibling_is_not() {
    let t = seeded_tenant().await;
    let app = hooked_app(&t, "paused-app").await;
    let sibling = hooked_app(&t, "sibling-app").await;
    // Taken before the switch, as a delivery in flight during an incident is.
    assert_eq!(
        deliver(&t, "paused-app").await.status(),
        StatusCode::ACCEPTED
    );
    let (_, spec) = queued_webhooks(&t.db, app).await.remove(0);
    let spec: agentic_core::delegation::TaskSpec =
        serde_json::from_value(spec).expect("a TaskSpec");

    pause_app(&t, app, true).await;
    let refused = deliver(&t, "paused-app").await;
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(refused.headers().contains_key(header::RETRY_AFTER));
    assert_eq!(
        queued_webhooks(&t.db, app).await.len(),
        1,
        "nothing more is queued while the switch is on"
    );
    let outcome = run_spec(&t.db, spec.clone()).await;
    let agentic_core::delegation::TaskOutcome::Failed(why) = outcome else {
        panic!("a paused app's run fails: {outcome:?}");
    };
    assert!(why.contains("this app's functions"), "{why}");
    assert!(invocations(&t.db, app, "hook").await.is_empty());
    assert_eq!(
        deliver(&t, "sibling-app").await.status(),
        StatusCode::ACCEPTED,
        "another app of the org is taken"
    );
    assert_eq!(queued_webhooks(&t.db, sibling).await.len(), 1);

    pause_app(&t, app, false).await;
    let outcome = run_spec(&t.db, spec).await;
    assert!(
        matches!(outcome, agentic_core::delegation::TaskOutcome::Done { .. }),
        "off again, the run runs: {outcome:?}"
    );
}

/// Write `apps.function_pauses`, as the console's per-function route does, and
/// drop this replica's cached resolution of the app, as it does.
async fn set_pauses(t: &Tenant, app: Uuid, pauses: serde_json::Value) {
    let mut row: entity::apps::ActiveModel = entity::apps::Entity::find_by_id(app)
        .one(&t.db)
        .await
        .expect("read the app")
        .expect("the app")
        .into();
    row.function_pauses = Set(pauses);
    row.update(&t.db).await.expect("set the pauses");
    oxy_custom_apps::cache::invalidate_app_resolution_cache_for_app(app);
}

fn pause_entry(scope: &str, until: Option<String>) -> serde_json::Value {
    json!({ "scope": scope, "reason": "incident", "by": "ana@oxy.tech",
            "at": "2026-12-20T03:00:00Z", "until": until })
}

#[tokio::test]
async fn a_paused_function_is_refused_at_both_doors_until_its_pause_ends() {
    let t = seeded_tenant().await;
    let app = hooked_app(&t, "paused-fn").await;
    assert_eq!(
        deliver(&t, "paused-fn").await.status(),
        StatusCode::ACCEPTED
    );
    let (_, spec) = queued_webhooks(&t.db, app).await.remove(0);
    let spec: agentic_core::delegation::TaskSpec =
        serde_json::from_value(spec).expect("a TaskSpec");

    set_pauses(&t, app, json!({ "hook": pause_entry("all", None) })).await;
    let refused = deliver(&t, "paused-fn").await;
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(refused.headers().contains_key(header::RETRY_AFTER));
    assert_eq!(
        queued_webhooks(&t.db, app).await.len(),
        1,
        "nothing more is queued"
    );
    let outcome = run_spec(&t.db, spec.clone()).await;
    let agentic_core::delegation::TaskOutcome::Failed(why) = outcome else {
        panic!("a paused function's run fails: {outcome:?}");
    };
    assert!(why.contains("this function"), "{why}");
    assert!(invocations(&t.db, app, "hook").await.is_empty());

    // A pause with an `until` already behind it holds nothing.
    let lapsed = (Utc::now() - chrono::Duration::minutes(1)).to_rfc3339();
    set_pauses(&t, app, json!({ "hook": pause_entry("all", Some(lapsed)) })).await;
    assert_eq!(
        deliver(&t, "paused-fn").await.status(),
        StatusCode::ACCEPTED
    );
    let outcome = run_spec(&t.db, spec).await;
    assert!(
        matches!(outcome, agentic_core::delegation::TaskOutcome::Done { .. }),
        "an expired pause lets the run run: {outcome:?}"
    );
}

#[tokio::test]
async fn a_schedule_only_pause_holds_a_cron_fire_and_not_a_webhook() {
    let t = seeded_tenant().await;
    let app = hooked_app(&t, "paused-cron").await;
    set_pauses(&t, app, json!({ "hook": pause_entry("schedule", None) })).await;
    assert_eq!(
        deliver(&t, "paused-cron").await.status(),
        StatusCode::ACCEPTED,
        "a person's or a provider's call still goes through"
    );
    let (_, spec) = queued_webhooks(&t.db, app).await.remove(0);
    let spec: agentic_core::delegation::TaskSpec =
        serde_json::from_value(spec).expect("a TaskSpec");
    let outcome = run_spec(&t.db, spec).await;
    assert!(
        matches!(outcome, agentic_core::delegation::TaskOutcome::Done { .. }),
        "a webhook run is not a scheduled fire: {outcome:?}"
    );
}

#[tokio::test]
async fn an_app_switch_whose_note_has_expired_lets_deliveries_through() {
    let t = seeded_tenant().await;
    let app = hooked_app(&t, "lapsed-note").await;
    pause_app(&t, app, true).await;
    assert_eq!(
        deliver(&t, "lapsed-note").await.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "a switch with no note holds"
    );
    let lapsed = (Utc::now() - chrono::Duration::minutes(1)).to_rfc3339();
    set_pauses(&t, app, json!({ "*": pause_entry("all", Some(lapsed)) })).await;
    assert_eq!(
        deliver(&t, "lapsed-note").await.status(),
        StatusCode::ACCEPTED
    );
}

/// A route call to a paused function is refused at once (`FunctionsPaused`, a
/// `503` with `Retry-After`) and queues nothing: a call is not queued work, so
/// the queue's hold of the function's queued runs (`function_hold`) is not in
/// its path, and nobody waits on a held run.
#[tokio::test]
async fn a_route_call_to_a_paused_function_is_refused_at_once_and_queues_nothing() {
    use crate::custom_app_functions_fixture::{FunctionSpec, call_function_in, publish_app};
    let t = seeded_tenant().await;
    let slug = "paused-route";
    let app = publish_app(
        &t,
        slug,
        demo_workspace_id(),
        &[FunctionSpec {
            name: "ping",
            manifest: json!({ "route": true }),
            js: "export default async () => Response.json({ ok: true });",
        }],
    )
    .await
    .app_id;
    let served = call_function_in(&t.org_slug, slug, "ping", json!({})).await;
    assert_eq!(served.status, StatusCode::OK, "{}", served.raw);

    set_pauses(&t, app, json!({ "ping": pause_entry("all", None) })).await;
    let refused = call_function_in(&t.org_slug, slug, "ping", json!({})).await;
    assert_eq!(
        refused.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        refused.raw
    );
    assert!(refused.raw.contains("FunctionsPaused"), "{}", refused.raw);
    assert!(refused.headers.contains_key(header::RETRY_AFTER));
    let queued = <sea_orm::DatabaseConnection as sea_orm::ConnectionTrait>::query_all_raw(
        &t.db,
        sea_orm::Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT id FROM agentic_runs WHERE split_part(app_scope, '/', 1) = $1",
            [app.to_string().into()],
        ),
    )
    .await
    .expect("read runs");
    assert!(queued.is_empty(), "a refused call queues no run");
}
