//! An agent ask from a custom app's staging host runs with every write held
//! (`agent_ask_staging`).
//!
//! A real LLM ask cannot run here, so each case drives the pieces `start_ask`
//! composes, at the boundaries it composes them:
//!
//! - **the decision** — `ask_scope` over the request's real headers, against
//!   a published app, oxy-authz's `may_open_non_production` and the database;
//! - **the platform** — `build_project_context` (the builder `start_ask`
//!   calls) inside the hold, over the seeded demo workspace's row with a
//!   working copy of [`working_copy`]'s, used from a spawned task as the run's
//!   drive uses it;
//! - **the held write** — DDL sent through the connector that platform hands
//!   the pipeline, then read back from `GET …/staging/held`;
//! - **the run** — the stamp `start_analytics` applies, on a real
//!   `agentic_runs` row, then the startup recovery entry point.
//!
//! A sandbox follows its `workspace-actions` plane: held by default, in its
//! own scope (its thread source, run stamp and held rows are the sandbox's,
//! never staging's); refused, when its row says so, as before.
//!
//! The case that drives production's recovery resolver whole (a stamped run
//! is retired) is `oxy-server`'s `custom_app_ask_recovery` since depth E6
//! (5/5): that resolver composes two surfaces, and a surface may not depend on
//! another, not even for tests. The helpers both use are in
//! `staging_agent_ask_fixture`.
//!
//! The environment guard's allowance (only the ask routes, staging only) is
//! unit-tested beside it in `oxy-surface-core`.

use std::sync::Arc;

use agentic_connector::write_hold::HoldScope;
use agentic_pipeline::platform::preview_stamp::{RUN_STAMP, stamp};
use agentic_pipeline::platform::{PlatformContext, ProjectContext};
use axum::extract::{Path, Query};
use axum::http::{HeaderValue, StatusCode};
use oxy_api_custom_apps_agent::agent_ask_staging::{ask_scope, staging_run_matches, thread_source};
use oxy_api_custom_apps_environments::custom_apps_staging_held::{HeldQuery, list_held};
use oxy_authn::extractor::AuthenticatedUserExtractor;
use serde_json::json;
use uuid::Uuid;

use crate::common::demo_workspace_id;
use crate::custom_app_functions_fixture::{Tenant, seeded_tenant};
use crate::staging_agent_ask_fixture::{
    DATABASE, app, gate_guest, guest, on_host, platform, working_copy,
};
use crate::staging_agent_ask_fixture::{
    create_sandbox, held_rows, make_guest_staff, production_host, sandbox_host, staging_host,
};

async fn body(resp: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .expect("body");
    serde_json::from_slice(&bytes).expect("json body")
}

#[tokio::test]
async fn a_staging_ask_holds_every_write_and_the_console_lists_it() {
    let t = seeded_tenant().await;
    let slug = "stg-ask-held";
    let app_id = app(&t, slug).await;
    make_guest_staff();

    let hold = ask_scope(
        oxy_api_custom_apps_functions::staging_held::held_log(),
        &t.db,
        &on_host(&staging_host(&t, slug)),
        &gate_guest(&t),
        demo_workspace_id(),
    )
    .await
    .unwrap_or_else(|r| panic!("staff may ask on staging: {}", r.status()))
    .expect("a staging ask runs held");
    assert_eq!(hold.app_id(), Some(app_id));

    let root = working_copy();
    let ctx = platform(&t, Some(hold), root.path()).await;
    // The run is driven on a spawned task, outside the request's scope.
    let on_drive = {
        let ctx = ctx.clone();
        tokio::spawn(async move {
            (
                ctx.holds_writes(),
                ctx.is_workspace_preview(),
                ctx.staging_app_id(),
            )
        })
        .await
        .unwrap()
    };
    assert_eq!(
        on_drive,
        (true, true, Some(app_id)),
        "no runner, no bridges"
    );

    let conn = ctx
        .resolve_pre_built_connector(DATABASE)
        .await
        .expect("a held platform pre-builds every database, held");
    conn.execute_query("SELECT 1", 1)
        .await
        .expect("a read is sent");
    let err = conn
        .execute_statement("CREATE TABLE ask_scratch AS SELECT 1 AS x")
        .await
        .expect_err("DDL is held")
        .to_string();
    assert!(
        err.contains("cannot be written in this app's staging environment"),
        "{err}"
    );

    let rows = list_held(
        Path(app_id),
        Query(HeldQuery::default()),
        AuthenticatedUserExtractor(guest(&t)),
    )
    .await
    .map(|axum::Json(rows)| rows)
    .expect("the asker may open staging");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].function, "agent");
    let w = &rows[0].writes[0];
    assert_eq!(
        (w.namespace.as_str(), w.table.as_str()),
        (DATABASE, "ask_scratch")
    );
    assert!(w.verb.starts_with("CREATE"), "{w:?}");

    let audit = held_rows(&t).await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].environment, "staging");
    assert_eq!(audit[0].actor_user_id, Some(t.guest_id));
    assert_eq!(audit[0].metadata["app_id"], json!(app_id));
    assert_eq!(audit[0].metadata["mode"], "agent");
}

#[tokio::test]
async fn a_production_ask_is_unchanged_no_hold_no_stamp() {
    let t = seeded_tenant().await;
    let slug = "stg-ask-prod";
    app(&t, slug).await;
    make_guest_staff();

    let hold = ask_scope(
        oxy_api_custom_apps_functions::staging_held::held_log(),
        &t.db,
        &on_host(&production_host(&t, slug)),
        &gate_guest(&t),
        demo_workspace_id(),
    )
    .await
    .ok()
    .expect("production asks pass");
    assert!(hold.is_none(), "production holds nothing");
    let none_from_admin_host = ask_scope(
        oxy_api_custom_apps_functions::staging_held::held_log(),
        &t.db,
        &on_host("app.oxygen-hq.com"),
        &gate_guest(&t),
        demo_workspace_id(),
    )
    .await
    .ok()
    .expect("the admin host is production");
    assert!(none_from_admin_host.is_none());

    let root = working_copy();
    let ctx: Arc<dyn PlatformContext> = platform(&t, hold, root.path()).await;
    assert!(!ctx.is_workspace_preview());
    assert_eq!(ctx.staging_app_id(), None);
    assert!(
        ctx.resolve_pre_built_connector(DATABASE).await.is_none(),
        "production pre-builds Airhouse only; nothing is wrapped"
    );
    let mut metadata = json!({ "agent_id": "analytics" });
    stamp(ctx.as_ref(), &mut metadata);
    assert!(metadata.get(RUN_STAMP).is_none(), "{metadata}");
    assert!(held_rows(&t).await.is_empty());
}

#[tokio::test]
async fn a_staging_ask_from_someone_who_may_not_open_staging_is_404() {
    let t = seeded_tenant().await;
    let slug = "stg-ask-404";
    app(&t, slug).await;
    // The guest owns the org but is not Oxy staff: no `AppNonProduction`.

    let refused = ask_scope(
        oxy_api_custom_apps_functions::staging_held::held_log(),
        &t.db,
        &on_host(&staging_host(&t, slug)),
        &gate_guest(&t),
        demo_workspace_id(),
    )
    .await
    .expect_err("not staff");
    assert_eq!(refused.status(), StatusCode::NOT_FOUND);
    let refused = body(refused).await;
    assert_eq!(refused["error"], "EnvironmentRefused", "{refused}");
    assert_eq!(refused["environment"], "staging");

    // Staff, but the app was not published from this workspace.
    make_guest_staff();
    let other_workspace = ask_scope(
        oxy_api_custom_apps_functions::staging_held::held_log(),
        &t.db,
        &on_host(&staging_host(&t, slug)),
        &gate_guest(&t),
        Uuid::new_v4(),
    )
    .await
    .expect_err("another workspace's app");
    assert_eq!(other_workspace.status(), StatusCode::NOT_FOUND);
    assert!(held_rows(&t).await.is_empty());
}

/// On the staging host the host names the app: an `x-oxy-app` header naming
/// another app of the same workspace does not relabel the ask.
#[tokio::test]
async fn the_staging_host_names_the_ask_app_over_the_header() {
    let t = seeded_tenant().await;
    let slug = "stg-ask-host";
    let host_app = app(&t, slug).await;
    let other_app = app(&t, "stg-ask-other").await;
    make_guest_staff();

    let mut headers = on_host(&staging_host(&t, slug));
    headers.insert(
        "x-oxy-app",
        HeaderValue::from_str(&other_app.to_string()).unwrap(),
    );
    let hold = ask_scope(
        oxy_api_custom_apps_functions::staging_held::held_log(),
        &t.db,
        &headers,
        &gate_guest(&t),
        demo_workspace_id(),
    )
    .await
    .ok()
    .flatten()
    .expect("a staging hold");
    assert_eq!(hold.app_id(), Some(host_app));
}

/// The ask hold of sandbox `dev-a1` on `slug`.
async fn sandbox_hold(t: &Tenant, slug: &str) -> HoldScope {
    ask_scope(
        oxy_api_custom_apps_functions::staging_held::held_log(),
        &t.db,
        &on_host(&sandbox_host(t, slug, "a1")),
        &gate_guest(t),
        demo_workspace_id(),
    )
    .await
    .unwrap_or_else(|r| panic!("staff may ask in their sandbox: {}", r.status()))
    .expect("a sandbox ask runs held")
}

#[tokio::test]
async fn a_sandbox_ask_is_held_in_its_own_scope() {
    let t = seeded_tenant().await;
    let slug = "sbx-ask-held";
    let app_id = app(&t, slug).await;
    create_sandbox(&t, app_id, "a1", None).await;
    make_guest_staff();

    let hold = sandbox_hold(&t, slug).await;
    assert_eq!(hold.app_id(), Some(app_id));
    let staging = ask_scope(
        oxy_api_custom_apps_functions::staging_held::held_log(),
        &t.db,
        &on_host(&staging_host(&t, slug)),
        &gate_guest(&t),
        demo_workspace_id(),
    )
    .await
    .ok()
    .flatten()
    .expect("a staging hold");
    assert_ne!(
        thread_source(Some(&hold)),
        thread_source(Some(&staging)),
        "its history is its own"
    );
    assert!(thread_source(Some(&hold)).contains("dev-a1"));

    // The platform: held, a preview (no runner, no bridges, Airway refused),
    // and the stamp names the sandbox.
    let root = working_copy();
    let ctx = platform(&t, Some(hold.clone()), root.path()).await;
    assert!(ctx.holds_writes() && ctx.is_workspace_preview());
    assert_eq!(ctx.staging_app_id(), Some(app_id));
    assert_eq!(ctx.sandbox_environment().as_deref(), Some("dev-a1"));
    let mut metadata = json!({ "agent_id": "analytics" });
    stamp(ctx.as_ref(), &mut metadata);
    assert_eq!(metadata[RUN_STAMP]["app_id"], json!(app_id), "{metadata}");
    assert_eq!(metadata[RUN_STAMP]["environment"], "dev-a1", "{metadata}");
    assert!(staging_run_matches(&hold, Some(&metadata)));
    assert!(
        !staging_run_matches(&staging, Some(&metadata)),
        "staging cannot cancel a sandbox's run"
    );
    let mut staging_metadata = json!({ "agent_id": "analytics" });
    stamp(
        platform(&t, Some(staging.clone()), root.path())
            .await
            .as_ref(),
        &mut staging_metadata,
    );
    assert!(staging_run_matches(&staging, Some(&staging_metadata)));
    assert!(
        !staging_run_matches(&hold, Some(&staging_metadata)),
        "a sandbox cannot cancel staging's run"
    );

    // A write is held and listed under the sandbox, not staging.
    let conn = ctx
        .resolve_pre_built_connector(DATABASE)
        .await
        .expect("a held platform pre-builds every database, held");
    let err = conn
        .execute_statement("CREATE TABLE sbx_ask_scratch AS SELECT 1 AS x")
        .await
        .expect_err("DDL is held")
        .to_string();
    assert!(err.contains("this app's sandbox"), "{err}");
    let audit = held_rows(&t).await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].environment, "dev-a1");
    assert_eq!(audit[0].metadata["mode"], "agent");
}

#[tokio::test]
async fn a_sandbox_set_to_refused_keeps_the_refusal() {
    let t = seeded_tenant().await;
    let slug = "sbx-ask-refused";
    let app_id = app(&t, slug).await;
    create_sandbox(
        &t,
        app_id,
        "a1",
        Some(json!({"workspace-actions": "refused"})),
    )
    .await;
    make_guest_staff();

    let refused = ask_scope(
        oxy_api_custom_apps_functions::staging_held::held_log(),
        &t.db,
        &on_host(&sandbox_host(&t, slug, "a1")),
        &gate_guest(&t),
        demo_workspace_id(),
    )
    .await
    .expect_err("refused");
    assert_eq!(refused.status(), StatusCode::NOT_FOUND);
    let refused = body(refused).await;
    assert_eq!(refused["error"], "EnvironmentRefused", "{refused}");
    assert_eq!(refused["environment"], "dev-a1");
    assert!(held_rows(&t).await.is_empty());
}

#[tokio::test]
async fn a_sandbox_with_unreadable_planes_refuses_the_ask() {
    let t = seeded_tenant().await;
    let slug = "sbx-ask-unreadable";
    let app_id = app(&t, slug).await;
    create_sandbox(
        &t,
        app_id,
        "a1",
        Some(json!({"workspace-actions": "teleport"})),
    )
    .await;
    make_guest_staff();

    let refused = ask_scope(
        oxy_api_custom_apps_functions::staging_held::held_log(),
        &t.db,
        &on_host(&sandbox_host(&t, slug, "a1")),
        &gate_guest(&t),
        demo_workspace_id(),
    )
    .await
    .expect_err("unreadable");
    assert_eq!(refused.status(), StatusCode::CONFLICT);
}
