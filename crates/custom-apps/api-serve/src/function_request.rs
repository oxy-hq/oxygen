//! `POST /customer-apps/<org>/<app>/fn/<name>`, as the serve route takes it
//! (custom-apps split B5): the checks that read headers only, authentication,
//! and which pod runs the call ([`invocation_placement`]). What runs it there
//! (admission, the gates, the isolate, the invocation row, the answer) is the
//! function host's, reached through one driven port this surface owns,
//! [`FunctionInvoker`], as the relay to the Factory is ([`FunctionRelay`]).
//!
//! `oxy-server` implements the port over the host
//! (`function_invoker::HostFunctionInvoker`, calling
//! `custom_apps_functions::invoke_admitted`) and hands it in on
//! [`ServeState`], so this module names no part of the host, and the host
//! names nothing here.

use std::sync::Arc;

use async_trait::async_trait;
use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use futures::future::BoxFuture;
use oxy_custom_apps::authenticate::AuthOutcome;
use oxy_host_dispatch::custom_app_env_request::{
    check_origin, env_request_error_response, origin_refused_response, request_environment,
};
use oxy_platform::db::establish_connection;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use oxy_surface_core::function_seam::{FunctionRequest, FunctionResponse, FunctionRuntime};
use sea_orm::DatabaseConnection;
use tracing::error;

use super::function_relay::FunctionRelay;
use super::invocation_placement;
use super::{ServeParts, ServeState};
use crate::custom_apps_gate_auth::authenticate_and_authorize;
use oxy_custom_apps::usage_probe::{UsageCounter, UsageProbe};

/// The route template a sandbox agent token's `/fn` call is counted under.
const FN_ROUTE: &str = "/customer-apps/{org_slug}/{app_slug}/fn/{name}";

/// A route call this pod has authenticated and will run itself: what the
/// function host needs to admit, run and answer it.
pub struct FunctionCall<'a> {
    /// The platform database, connected once placement said the call is this
    /// pod's to run.
    pub db: DatabaseConnection,
    /// Who called, and the app and build the gate resolved.
    pub outcome: AuthOutcome,
    /// The environment the call addresses (host label, or the header on a
    /// bearer request).
    pub environment: AppEnvironment,
    pub method: &'a Method,
    /// The URI the outer stack routed on, kept whole: `?refresh` is read from it.
    pub uri: &'a Uri,
    pub headers: &'a HeaderMap,
    pub body: &'a Bytes,
    pub function_name: &'a str,
}

/// Runs a route call the serve route has authenticated and placed on this pod.
/// One production implementation, `oxy-server`'s `HostFunctionInvoker`.
#[async_trait]
pub trait FunctionInvoker: Send + Sync {
    /// Admit, run and answer `call`. `Err` is a refusal, a response like any
    /// other; both are returned to the caller as they are.
    async fn invoke(&self, call: FunctionCall<'_>) -> Result<Response, Response>;
}

/// Entry point called from [`super::serve_dispatch`] when `rest` begins with
/// `fn/`, and from [`Runtime`].
///
/// Boxed, by a plain `fn`, for the reason `invocation_placement::elsewhere`
/// is. A function call is the largest future the custom-app route awaits.
/// Awaited inline, it was reserved twice in `serve_dispatch`'s poll frame and
/// set the size of `serve_dispatch`'s own future, which every frame above it
/// reserves in turn, on every request to the route, bundle bytes included.
/// Behind a box the dispatcher holds a pointer.
pub fn handle_function_request(
    request: FunctionRequest<'_>,
    state: ServeState,
) -> BoxFuture<'_, Response> {
    // A new-format API token's call is counted as its `/api` requests are
    // (`custom_apps_agent`); read from the presented prefix, so a session, an
    // anonymous call and a legacy key run the handler untouched.
    //
    // The invocation is boxed BEFORE it is handed on, for the reason above:
    // the wrapper then holds a pointer, not the future. Held by value it was
    // moved through two more frames, and every test that called a function
    // overflowed its stack.
    let probe = UsageProbe::of(&request.headers, state.usage_counter.clone());
    // A refusal is a response like any other; `Err` only lets the stages
    // above answer early with `?`.
    let invocation: BoxFuture<'_, Response> = Box::pin(async move {
        invoke_function(request, state)
            .await
            .unwrap_or_else(|refused| refused)
    });
    Box::pin(probe.counted(FN_ROUTE, invocation))
}

async fn invoke_function(
    request: FunctionRequest<'_>,
    state: ServeState,
) -> Result<Response, Response> {
    let FunctionRequest {
        org_slug,
        app_slug,
        function_name,
        method,
        uri,
        headers,
        body,
    } = request;
    let environment = route_preflight(&method, &headers)?;
    let outcome = if let Some(presented) = oxy_authn::frontline_device_token::presented(&headers) {
        // A frontline device's own token (`device_gate`): decided here and
        // nowhere else, before the ordinary authentication, which would read
        // it as an unknown bearer.
        crate::device_gate::admit(presented, &environment, org_slug, app_slug).await?
    } else {
        match authenticate_and_authorize(
            &headers,
            org_slug,
            app_slug,
            oxy_authn::token::SandboxAgent::Admit,
        )
        .await
        {
            Ok(o) => o,
            // The bare status, for everyone but a sandbox agent token: it is told
            // an app that is not its own in the body the gate below tells it a
            // sandbox that is not its own, so the two read the same.
            Err(status) => {
                return Err(oxy_surface_core::agent_body::status_response(
                    &headers, status,
                ));
            }
        }
    };
    let arrived = invocation_placement::Arrived {
        method: &method,
        uri: &uri,
        headers: &headers,
        body: &body,
    };
    let db = connect_and_place(outcome.app.project_id, arrived, &state).await?;
    let call = FunctionCall {
        db,
        outcome,
        environment,
        method: &method,
        uri: &uri,
        headers: &headers,
        body: &body,
        function_name,
    };
    state.invoker.invoke(call).await
}

/// The checks a route call passes before it is authenticated: they read
/// headers only.
fn route_preflight(method: &Method, headers: &HeaderMap) -> Result<AppEnvironment, Response> {
    // §11.10 — POST-only, before any gate/runtime work.
    if *method != Method::POST {
        return Err(json_error(
            StatusCode::METHOD_NOT_ALLOWED,
            "MethodNotAllowed",
            "functions are invoked with POST",
        ));
    }
    // §3.2: the environment this call addresses (host label, or the header on a
    // bearer request — 400 if it cannot be honoured), and, for a call riding the
    // session cookie, that the page sending it lives in that same environment.
    // Without the second, a staging page could post here with a production
    // viewer's cookie. Both before authentication: they read headers only.
    let environment = request_environment(headers).map_err(|e| env_request_error_response(&e))?;
    check_origin(headers, &environment).map_err(|refused| origin_refused_response(&refused))?;
    Ok(environment)
}

/// The database, once this replica knows the call is its own to run: any
/// replica runs it — unless the workspace needs a working copy this pod does
/// not hold, in which case the Factory does and the answer is its reply.
async fn connect_and_place(
    project_id: uuid::Uuid,
    arrived: invocation_placement::Arrived<'_>,
    state: &ServeState,
) -> Result<DatabaseConnection, Response> {
    let db = establish_connection().await.map_err(|e| {
        error!("db connection failed: {e}");
        json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "DatabaseUnavailable",
            "could not reach the database; retry shortly",
        )
    })?;
    match invocation_placement::elsewhere(
        &db,
        project_id,
        arrived,
        (&state.compile, state.revisions.as_ref()),
        state.relay.as_ref(),
    )
    .await
    {
        Some(response) => Err(response),
        None => Ok(db),
    }
}

/// The JSON error body a pre-stream refusal of a function call carries, the
/// same shape as the host's (`custom_apps_functions`' own `json_error`).
fn json_error(status: StatusCode, error: &str, message: &str) -> Response {
    (
        status,
        axum::Json(serde_json::json!({ "error": error, "message": message })),
    )
        .into_response()
}

/// Runs a `/fn/<name>` request exactly as the serve route does.
///
/// Built by `oxy-server`'s router assembly over its driver ports, for the
/// handlers there that run a function on a person's behalf (a notification's
/// function action); the serve route itself calls [`handle_function_request`]
/// with its own state.
pub struct Runtime {
    /// The compile host an invocation on a workspace with nothing promoted
    /// asks for its lazy compile through (domain wave S6).
    compile: oxy_compile::CompileHost,
    /// The compiled-revision resolver the invocation's placement reads
    /// (domain S2-f).
    revisions: Arc<dyn oxy_compile::CompiledRevisions>,
    /// Where an invocation this pod cannot run is replayed (domain S2-j).
    relay: Arc<dyn FunctionRelay>,
    /// What runs a call placed here (custom-apps split B5).
    invoker: Arc<dyn FunctionInvoker>,
    /// What counts a call against the API token it used (custom-apps split
    /// C7-prep).
    usage_counter: Arc<dyn UsageCounter>,
}

impl Runtime {
    pub fn new(
        compile: oxy_compile::CompileHost,
        revisions: Arc<dyn oxy_compile::CompiledRevisions>,
        relay: Arc<dyn FunctionRelay>,
        invoker: Arc<dyn FunctionInvoker>,
        usage_counter: Arc<dyn UsageCounter>,
    ) -> Self {
        Self {
            compile,
            revisions,
            relay,
            invoker,
            usage_counter,
        }
    }
}

impl FunctionRuntime for Runtime {
    fn handle<'a>(&'a self, request: FunctionRequest<'a>) -> FunctionResponse<'a> {
        let state = ServeState::new(ServeParts {
            compile: self.compile.clone(),
            revisions: self.revisions.clone(),
            relay: self.relay.clone(),
            invoker: self.invoker.clone(),
            usage_counter: self.usage_counter.clone(),
        });
        handle_function_request(request, state)
    }
}
