//! Production writes are refused a second time (sandbox agent credential
//! design, decision 6; §3.3).
//!
//! Nothing in the authorization model sees the operations that change
//! production, so each has a refusal of its own that shares no code with the
//! route allow-list. Here the allow-list is **gone**: the token is
//! authenticated and handed straight to the handler, or to the op behind it,
//! with neither `app_grant_scope_middleware` nor `serve_tree_refuses` in
//! front. Every one is still refused, and production does not move.
//!
//! Here: a channel publish, a production call and a production run, each
//! refused where the operation decides its environment. Every other write to
//! state a sandbox is not is in `second_refusal_writes`.

use std::sync::Arc;

use crate::publishing::{publish, publish_to};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use axum::routing::post;
use axum::{Router, middleware};
use oxy_api_custom_apps::admin::apps::handlers::run_function_job;
use oxy_authn::middleware::{AuthState, auth_middleware};
use oxy_authn::token::SandboxAgent;
use oxy_server::custom_apps_functions_door::custom_apps_functions::seam::FunctionQueryExecutor;
use oxy_server::custom_apps_publish_door::custom_apps_publish::{
    PublishError, PublishTarget, publish_handler,
};
use oxy_server::custom_apps_serve_door::serve::function_request::handle_function_request;
use oxy_surface_core::function_seam::FunctionRequest;
use serde_json::Value;
use tower::ServiceExt;

use super::fixture::{APP, Agent, BOUNDARY, agent, credential, multipart, tarball};
use crate::custom_app_functions_fixture::invocations;
use crate::sandbox_publish::{input, queued, sandbox};

/// A handler behind authentication alone: no route allow-list.
///
/// Over the surface's state as the seam builds it: the publisher the publish
/// handler takes (domain CA3), and the console port the console's moves reach
/// the saga through (custom-apps split C10a).
pub(super) fn unfenced(
    path: &str,
    handler: axum::routing::MethodRouter<oxy_api_custom_apps::CustomAppsState>,
) -> Router {
    authenticated(
        Router::new()
            .route(path, handler)
            .with_state(crate::custom_apps_state()),
    )
}

/// `router` with authentication alone in front, as [`unfenced`] mounts one
/// handler.
pub(super) fn authenticated(router: Router) -> Router {
    router.layer(middleware::from_fn_with_state(
        AuthState::built_in(
            SandboxAgent::Admit,
            oxy_authn::ports::AuthPlatform::new(oxy_platform::ProcessPlatformDb),
        ),
        auth_middleware,
    ))
}

pub(super) async fn sent(router: Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = router.oneshot(request).await.expect("oneshot");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("read the body");
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// The publish route with no allow-list in front, as the token.
async fn publish_unfenced(agent: &Agent, fields: &[(&str, &str)]) -> (StatusCode, Value) {
    let (workspace, org) = (agent.app.project_id.to_string(), agent.t.org_id.to_string());
    let mut all = vec![
        ("app", APP),
        ("project", workspace.as_str()),
        ("org_id", org.as_str()),
    ];
    all.extend_from_slice(fields);
    let request = Request::post("/customer-apps/publish")
        .header("authorization", agent.bearer())
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from(multipart(&all, &tarball(APP, "x"))))
        .expect("request");
    sent(
        unfenced("/customer-apps/publish", post(publish_handler)),
        request,
    )
    .await
}

/// A channel publish and a promote, at the route and at the op under it.
#[tokio::test]
async fn a_channel_publish_is_refused_with_no_allow_list_in_front() {
    let agent = agent().await;
    let before_pointers = crate::app_environments::serving(&agent.t.db, agent.app.id).await;

    let draft: &[(&str, &str)] = &[("build_id", "unfenced-draft")];
    let promote: &[(&str, &str)] = &[("build_id", "unfenced-live"), ("promote", "true")];
    for fields in [draft, promote] {
        let (status, body) = publish_unfenced(&agent, fields).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{fields:?}: {body}");
        assert_eq!(body["code"], "sandbox_token_refused", "{body}");
    }

    // The op itself refuses, whoever calls it: the route's own check is not
    // what holds this.
    let token = credential(&agent.t, agent.token_id, &agent.app);
    let caller = oxy_access::Caller::from_user(&oxy_authz::AuthenticatedUser {
        id: agent.t.guest_id,
        email: Some(oxy_authn::user::LOCAL_GUEST_EMAIL.to_string()),
        name: "Guest".into(),
        picture: None,
        status: oxy_authz::UserStatus::Active,
        credential: Some(token),
    });
    let by_token = |build: &str, promote: bool| {
        let mut input = input(&agent.t, APP, build, tarball(APP, "x"));
        input.publisher = Some(caller.clone());
        input.promote = promote;
        input
    };
    for refused in [
        publish(by_token("op-draft", false)).await,
        publish(by_token("op-live", true)).await,
        publish_to(by_token("op-channels", false), PublishTarget::Channels).await,
        publish_to(
            by_token("op-both", true),
            PublishTarget::Sandbox(sandbox("own")),
        )
        .await,
    ] {
        let refused = refused.map(|published| published.build_id);
        assert!(
            matches!(refused, Err(PublishError::SandboxTokenRefused)),
            "{refused:?}"
        );
    }

    assert_eq!(
        crate::app_environments::serving(&agent.t.db, agent.app.id).await,
        before_pointers,
        "neither pointer moved"
    );
}

/// `/fn` as `serve_dispatch` hands it on, with the serve tree's fence skipped.
async fn call_unfenced(agent: &Agent, environment: Option<&str>) -> StatusCode {
    let mut headers = HeaderMap::new();
    headers.insert("authorization", agent.bearer().parse().expect("a header"));
    if let Some(environment) = environment {
        headers.insert("x-oxy-app-env", environment.parse().expect("a header"));
    }
    let uri = format!("/customer-apps/{}/{APP}/fn/whoami", agent.t.org_slug);
    let state = crate::serve_state();
    let request = FunctionRequest {
        org_slug: &agent.t.org_slug,
        app_slug: APP,
        function_name: "whoami",
        method: Method::POST,
        uri: uri.parse().expect("a uri"),
        headers,
        body: axum::body::Bytes::from_static(b"{}"),
        // The serve state's own: no preagg cache in a test process.
        preagg: oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx::default(),
    };
    handle_function_request(request, state).await.status()
}

/// A production call, and a staging one: the function gate refuses the
/// token's entrance wherever the environment is not a sandbox it created.
/// No function ran, so no invocation was recorded.
#[tokio::test]
async fn a_production_call_is_refused_with_no_allow_list_in_front() {
    let agent = agent().await;
    for environment in [None, Some("production"), Some("staging")] {
        assert_eq!(
            call_unfenced(&agent, environment).await,
            StatusCode::NOT_FOUND,
            "{environment:?}"
        );
    }
    assert_eq!(
        invocations(&agent.t.db, agent.app.id, "whoami").await.len(),
        0,
        "nothing ran in production or staging"
    );
}

/// Run now with no `?environment=` queues a run in production. With no
/// allow-list in front, the handler refuses the token and queues nothing.
#[tokio::test]
async fn a_production_run_is_refused_with_no_allow_list_in_front() {
    let agent = agent().await;
    let path = "/customer-apps/{id}/functions/{name}/runs";
    for query in ["", "?environment=production", "?environment=staging"] {
        let uri = format!(
            "/customer-apps/{}/functions/smoke/runs{query}",
            agent.app.id
        );
        let request = Request::post(&uri)
            .header("authorization", agent.bearer())
            .body(Body::empty())
            .expect("request");
        // Run now queues through the function-runs port the mount wires, and
        // stamps a publish token's row through its console port.
        let router = Router::new()
            .route(path, post(run_function_job))
            .with_state(crate::custom_apps_state());
        let (status, body) = sent(authenticated(router), request).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{query:?}: {body}");
    }
    assert_eq!(
        queued(&agent.t.db, agent.app.id, "app_function").await,
        0,
        "no run was queued"
    );
}
