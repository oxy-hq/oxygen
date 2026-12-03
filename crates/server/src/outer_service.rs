//! The outer service stack that wraps the whole routed app, before routing
//! (`commands::serve` mounts it), and the host-dispatch state its two
//! host layers read. Out of `commands/serve.rs` with depth D5, when the host
//! layers took a state.

use axum::Router;
use tower::ServiceBuilder;

/// The state the two host-dispatch layers read
/// (`oxy_host_dispatch::HostDispatch`): this process's hosts (what
/// `boot_config::init` validated and installed) and its platform database
/// (`oxy_platform::ProcessPlatformDb`, the pool every other platform read
/// shares). Built here, at the composition root; each layer takes it with
/// `from_fn_with_state`, so a mount without it does not compile.
fn host_dispatch() -> oxy_host_dispatch::HostDispatch {
    oxy_host_dispatch::HostDispatch::new(
        oxy_host_dispatch::hosts::current(),
        std::sync::Arc::new(oxy_platform::ProcessPlatformDb),
    )
}

/// The outer service stack that wraps the whole routed app, before routing.
///
/// Extracted from `serve` so a test can drive the real thing: assembled inline,
/// deleting either Sentry layer left every test green while custom-app errors
/// went to Sentry in production.
///
/// The order is load-bearing, outermost first:
/// 1. `NewSentryLayer` — a hub per request, so a scope tag set for one request
///    never lands on another's events. `/customer-apps/{*path}` and the static
///    fallback have no hub of their own; `/api` nests one from this
///    (`router::entry::finalize_router`) and so inherits the tag.
/// 2. the app-environment guard (`custom_app_env_request`): which environment
///    the request addresses, a 400 for an `X-Oxy-App-Env` it cannot honour, and
///    the 403s for an `/api` write outside production or a cookie write from
///    another environment's page. Before the rewrite, so it sees the `Host` and
///    path the client sent.
/// 3. the customer-apps host rewrite, then the org-subdomain dispatch.
/// 4. `tag_custom_app_surface` — innermost, *after* both rewrites, so a
///    `<org>--<slug>.customer-apps…` host, `/a/<slug>/` on an org subdomain and a
///    plain `/customer-apps/**` all reach it as `/customer-apps/**` with the
///    caller's host header still intact. Tags the request hub so
///    `sentry_config::filter_event` drops everything captured under it.
///
/// Route classification is unchanged: no route moves, and `role_manifest.rs`
/// still decides IdeOnly/FleetOk.
pub(crate) fn wrap_outer_service(
    main: Router,
) -> impl tower::Service<
    axum::extract::Request,
    Response = axum::response::Response,
    Error = std::convert::Infallible,
    Future: Send + 'static,
> + Clone
+ Send
+ Sync
+ 'static {
    let dispatch = host_dispatch();
    ServiceBuilder::new()
        .layer(sentry::integrations::tower::NewSentryLayer::<
            axum::extract::Request,
        >::new_from_top())
        .layer(axum::middleware::from_fn_with_state(
            std::sync::Arc::new(oxy_custom_apps::workspace_actions::PlanesWorkspaceActions {
                platform: std::sync::Arc::new(oxy_platform::ProcessPlatformDb),
                hosts: dispatch.hosts.clone(),
            })
                as std::sync::Arc<dyn oxy_host_dispatch::custom_app_env_request::WorkspaceActions>,
            oxy_host_dispatch::custom_app_env_request::environment_guard_middleware,
        ))
        .layer(axum::middleware::from_fn_with_state(
            dispatch.clone(),
            oxy_host_dispatch::custom_apps_host_dispatch::subdomain_rewrite_middleware,
        ))
        .layer(axum::middleware::from_fn_with_state(
            dispatch,
            oxy_host_dispatch::org_host_dispatch::org_host_dispatch_middleware,
        ))
        .layer(axum::middleware::from_fn(
            oxy_telemetry::sentry_surface::tag_custom_app_surface,
        ))
        .service(main)
}
