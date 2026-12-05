//! `oxy serve`'s composition: the body (the boot checks, the migrations, the
//! listeners and the graceful shutdown) is `oxy-commands`'
//! (`oxy_commands::serve`) since domain G-root-a part 2 (audit B7). This
//! module keeps what only this binary can name, as [`ServeComposition`], the
//! `oxy_commands::serve::ServeHost` the body calls: the deployment config, the
//! role manifest, the migrator, the notifications seam, and the router
//! assembly (`create_web_application`, `create_internal_application`) over
//! `SurfaceSeams`. `oxy start` runs the same body ([`start_server_and_web_app`]).

use super::args::ServeArgs;
use crate::outer_service::wrap_outer_service;
use crate::static_assets::handle_static_files;
use async_trait::async_trait;
use axum::Router;
use oxy_commands::boot::BootHost;
use oxy_commands::serve::{DevLogin, ListenHost, ServeApps, ServeBuild, ServeHost, ServeOptions};
use oxy_platform::db::establish_connection;
use oxy_shared::errors::OxyError;
use oxy_shared::serve_mode::ServeMode;
use tokio_util::sync::CancellationToken;
use tower::service_fn;
use utoipa_swagger_ui::SwaggerUi;

/// `oxy serve` (and `oxy start`, after its containers): the body is
/// `oxy_commands::serve::start_server_and_web_app`, over [`ServeComposition`].
pub async fn start_server_and_web_app(
    args: ServeArgs,
    seams: crate::router::SurfaceSeams,
) -> Result<(), OxyError> {
    let options = ServeOptions {
        local: args.local,
        enterprise: args.enterprise,
        host: args.host.clone(),
        port: args.port,
        internal_host: args.internal_host.clone(),
        internal_port: args.internal_port,
        http2_only: args.http2_only,
        tls_cert: args.tls_cert.clone(),
        tls_key: args.tls_key.clone(),
    };
    oxy_commands::serve::start_server_and_web_app(
        options,
        Box::new(ServeComposition { args, seams }),
    )
    .await
}

/// The `oxy_commands::serve::ServeHost` this binary hands the serve body: the
/// parsed arguments (for `--no-workers`, resolved against the role once it is
/// declared) and the surface seams the router assembly consumes.
pub struct ServeComposition {
    args: ServeArgs,
    seams: crate::router::SurfaceSeams,
}

#[async_trait(?Send)]
impl BootHost for ServeComposition {
    fn init_config_and_role(&mut self) -> Result<crate::role_manifest::Role, OxyError> {
        // Every deployment variable the app layer reads, parsed once and validated:
        // a value the process cannot use refuses the boot here, naming the variable,
        // instead of being read as absent somewhere down the request path.
        crate::boot_config::init()
            .map_err(|e| OxyError::ConfigurationError(format!("serve: {e}")))?;
        // OXY_ROLE → ide | serve | worker | all (default). Read once so the
        // routing middleware can enforce the FS-routing boundary.
        Ok(crate::role_manifest::init_process_role_from_env())
    }

    fn check_process_env(
        &self,
        role: crate::role_manifest::Role,
        local: bool,
    ) -> Result<(), OxyError> {
        // Any role but `all` shares state with other nodes, and these settings are
        // what make the state shareable. Refuse here, before anything is built,
        // rather than boot onto this node's disk.
        crate::shared_state_check::check_process_env(role).map_err(OxyError::RuntimeError)?;
        // Same reason for sign-in: a fleet process with no provider would serve
        // every request as the guest user.
        crate::auth_provider_check::check(
            role,
            local,
            crate::auth_provider_check::provider_configured(),
        )
        .map_err(OxyError::RuntimeError)
    }

    fn install_notifications(&mut self) -> Result<bool, OxyError> {
        let notifications = self.seams.notifications;
        crate::router::require_notifications(notifications.as_ref())
            .map_err(OxyError::RuntimeError)?;
        Ok(matches!(
            notifications,
            Some(hooks) if !(hooks.install)(crate::runtime_host::run_queue())
        ))
    }

    async fn load_master_key(&self) -> Result<(), OxyError> {
        crate::shared_state_check::load_master_key()
            .await
            .map_err(OxyError::RuntimeError)
    }

    fn skip_migrations_requested(&self) -> bool {
        crate::cli::commands::migrate::skip_migrations_requested()
    }

    async fn run_migrations(&self, enterprise: bool) -> Result<(), OxyError> {
        crate::cli::commands::migrate::run_database_migrations(enterprise).await
    }

    async fn check_encryption_key(&self) -> Result<(), OxyError> {
        crate::shared_state_check::check_encryption_key()
            .await
            .map_err(OxyError::RuntimeError)
    }

    async fn after_migrations(&self) {
        if let Some(hooks) = self.seams.notifications {
            (hooks.after_migrations)().await;
        }
    }

    async fn install_airway_deployment_tier(&self) {
        oxy_api_airway::boot::install_deployment_tier_from_env().await;
    }

    async fn finalize_observability(&self) {
        crate::observability_boot::finalize().await;
    }
}

#[async_trait(?Send)]
impl ServeHost for ServeComposition {
    fn require_composition(&self) -> Result<(), OxyError> {
        crate::router::require_custom_apps(&self.seams).map_err(OxyError::RuntimeError)
    }

    async fn init_service_tokens(&self) -> Result<(), OxyError> {
        init_service_tokens().await
    }

    fn auth_provider_configured(&self) -> bool {
        crate::auth_provider_check::provider_configured()
    }

    fn workers_disabled(&self) -> bool {
        self.args.workers_disabled()
    }

    async fn build_apps(
        self: Box<Self>,
        build: ServeBuild,
    ) -> Result<(ServeApps, Box<dyn ListenHost>), OxyError> {
        // The internal API server (auth-disabled :3001) is an internal-auth MIRROR of
        // the main app — internal callers and the agentic browser tests drive it — so it
        // must mount the SAME extracted surface crates. Clone the seams before the main
        // app consumes them below; axum `Router` clones are cheap.
        let internal_seams = self.seams.clone();
        let app = create_web_application(
            build.mode,
            build.enterprise,
            build.observability.clone(),
            build.startup_cwd,
            build.shutdown_token.clone(),
            build.disable_inprocess_workers,
            self.seams,
        )
        .await?;
        let internal_app = if build.internal {
            Some(
                create_internal_application(
                    build.enterprise,
                    build.observability,
                    build.shutdown_token,
                    internal_seams,
                )
                .await?,
            )
        } else {
            None
        };
        Ok((ServeApps { app, internal_app }, Box::new(ServeListen)))
    }
}

/// The `oxy_commands::serve::ListenHost` the serve body's listeners take: the
/// reads that name tier-3 surfaces, and this binary's `/metrics` listener.
pub struct ServeListen;

#[async_trait(?Send)]
impl ListenHost for ServeListen {
    fn resolve_runtime_limits(&self) {
        // A `let` binding, not a field expression: `tracing` evaluates a field
        // only when the callsite is enabled, and this call publishes the gauge.
        let bundle_cache_budget_bytes =
            oxy_api_custom_apps::custom_apps_bundle_cache::resolve_budget();
        tracing::info!(
            target: "oxy.custom_app.bundle_cache",
            budget_bytes = bundle_cache_budget_bytes,
            "custom-app bundle cache budget"
        );
    }

    async fn start_metrics_server(&self, shutdown: CancellationToken) {
        if let Some(port) = crate::metrics_server::resolve_metrics_port(None) {
            match crate::metrics_server::start(port, shutdown).await {
                Ok(_handle) => {}
                Err(e) => tracing::warn!(
                    error = %e,
                    port,
                    "metrics server did not start; /metrics will not be served by this process"
                ),
            }
        }
    }

    fn dev_login(&self) -> Option<DevLogin> {
        oxy_api_identity::sign_in::is_dev_login_enabled().then(|| DevLogin {
            source: oxy_api_identity::sign_in::dev_login_source().unwrap_or("OXY_DEV_LOGIN_EMAILS"),
            loopback_only: oxy_api_identity::sign_in::dev_login_is_loopback_only(),
        })
    }
}

/// Install the services `OXY_SERVICE_TOKENS` configures and create the `users`
/// row behind each (`oxy_authn::token::service`). A malformed value has already
/// stopped the boot in `BootConfig::init`: a credential that silently failed to
/// configure would read as "the service is down", not as a typo.
async fn init_service_tokens() -> Result<(), OxyError> {
    let tokens =
        crate::boot_config::service_tokens(&oxy_surface_core::config::BootConfig::current())
            .map_err(|e| OxyError::ConfigurationError(e.to_string()))?;
    let count = tokens.len();
    oxy_authn::token::service::install(tokens).map_err(OxyError::ConfigurationError)?;
    if count == 0 {
        return Ok(());
    }
    let db = establish_connection()
        .await
        .map_err(|e| OxyError::RuntimeError(format!("Failed to connect to database: {e}")))?;
    oxy_authn::token::service::ensure_principals(&db)
        .await
        .map_err(|e| OxyError::RuntimeError(format!("service token principals: {e}")))?;
    tracing::info!(count, "service tokens configured");
    Ok(())
}

async fn create_web_application(
    mode: ServeMode,
    enterprise: bool,
    observability: Option<std::sync::Arc<dyn oxy_observability::ObservabilityStore>>,
    startup_cwd: std::path::PathBuf,
    shutdown_token: CancellationToken,
    disable_inprocess_workers: bool,
    seams: crate::router::SurfaceSeams,
) -> Result<Router, OxyError> {
    // Taken before `api_router` consumes the seams: the document is assembled below.
    let surface_openapi = seams.openapi.clone();
    let (api_router, external_api_router, preagg_ctx, drivers) =
        super::serve_background::api_router_and_boot(crate::router::ApiRouterArgs {
            mode,
            enterprise,
            observability,
            startup_cwd,
            shutdown_token,
            disable_inprocess_workers,
            seams,
        })
        .await?;
    // Assembled by `router::openapi` so `oxyc openapi` serves the exact
    // same document offline — one spec, two consumers.
    let openapi_doc = crate::router::build_openapi_doc(surface_openapi).await;
    println!("create_web_application: openapi_router done, assembling final router");
    let static_service = service_fn(handle_static_files);

    // Everything that must be subject to the host-based subdomain rewrite:
    // the data API, the custom-app serve route, the SwaggerUI tree, and
    // the static admin-SPA fallback. Global CORS + trace are applied here so
    // they wrap this whole surface.
    let main = Router::new()
        .nest("/api", api_router)
        // The outer `/customer-apps/{*path}` route, built by the composition root
        // (`custom_apps_seams::outer`) with the layers its requests need. Mounted
        // at the top level, NOT under /api: the URL is browser-facing and must
        // redirect to /login on auth failure rather than return 401. It is given
        // the Layer-1 preagg cache the API router owns, because this route has no
        // `AppState` to read it from, and the process's driver ports, which a
        // function's `ctx.airway` seeds through (depth agentic-4 B4b; a
        // `SurfaceSeams::outer` function before).
        .merge(crate::custom_apps_seams::outer(preagg_ctx, &drivers))
        .merge(
            SwaggerUi::new("/apidoc")
                .url("/apidoc/openapi.json", openapi_doc)
                .config(
                    utoipa_swagger_ui::Config::new(["/apidoc/openapi.json"])
                        .persist_authorization(true)
                        .deep_linking(true)
                        .display_request_duration(true)
                        .try_it_out_enabled(true),
                ),
        )
        .fallback_service(static_service)
        // CORS is applied to the OUTER router so every response —
        // including 404s from the fallback_service, /customer-apps/
        // serve handler, and the SwaggerUI tree — carries CORS
        // headers. Applying it only to api_router (the previous
        // default inside `finalize_router`) meant a missed /api/
        // prefix from a bundle SDK produced a CORS-less 404 from the
        // static fallback, which the browser surfaces as a misleading
        // "CORS error" instead of the real 404. See
        // `crates/server/src/router/mod.rs::build_cors_layer`.
        // role_middleware lives on the OUTER router so it covers the static
        // `/ide*` SPA fallback in addition to `/api/*`. Compares the request
        // URI segment-by-segment to the role manifest; no-op when OXY_ROLE is
        // unset. Stamps X-Oxy-Served-By on every response.
        .layer(axum::middleware::from_fn(
            crate::role_middleware::enforce_role,
        ))
        // Admission control sits OUTSIDE enforce_role (sheds before routing /
        // proxy work) but INSIDE CORS (so the 503 still carries CORS headers).
        // Above the in-flight ceiling it returns 503 + Retry-After so a spike
        // backs off instead of cascading across the fleet; probes are exempt.
        .layer(axum::middleware::from_fn(
            crate::admission::admission_control,
        ))
        .layer(crate::router::build_cors_layer())
        // Innermost of the trace pair: the request span must be current when
        // it records a failed response's own message as `error.message`.
        .layer(axum::middleware::from_fn(
            oxy_telemetry::http_trace::record_error_body,
        ))
        .layer(create_trace_layer())
        // Outside the trace layer, so a request shed by admission control with
        // a 503 is still counted — a fleet that sheds is exactly when the rate
        // and the status split matter most.
        .layer(axum::middleware::from_fn(
            oxy_telemetry::http_metrics::record,
        ));

    // Subdomain-based dispatch for custom-app bundles. Rewrites a
    // `<org>--<slug>.customer-apps[-env].<zone>` Host to the equivalent
    // `/customer-apps/<org>/<slug>/...` path so the route above takes over
    // (including the reverse-proxy path for remote-hosted sources). `/api/*`
    // requests are passed through unchanged so a bundle SDK's
    // `fetch("/api/...")` lands on the data API, not the upstream.
    //
    // CRITICAL: this wraps the WHOLE `main` router as a single service so it
    // runs BEFORE routing. Attaching it with `Router::layer` instead runs it
    // AFTER routing — axum applies `.layer` per-endpoint (each route AND the
    // fallback individually) and matches the path first, so a fallback-bound
    // request (`/`, `/foo.js`, `/_next/...`) is already routed to the static
    // admin SPA before the rewrite runs; the rewritten path then goes
    // straight to the static file server and the custom app never loads
    // (the staging/prod "blank page" bug). Regression test:
    // `custom_apps_host_dispatch::subdomain_rewrite_must_run_before_routing`.
    // Two host-dispatch layers run before routing. The customer-apps rewrite
    // is first (it owns the structural `<org>--<slug>.customer-apps…` hosts);
    // the org-subdomain dispatch is second (bare `<org>.<zone>` hosts → org
    // scoping, `/a/<slug>/` app rewrite, centralized-auth bounce). On any host
    // neither matches, both fall through untouched.
    let main = wrap_outer_service(main);

    // External API surface — a sibling of `main`, so it is NOT wrapped by the
    // global CORS/trace layers OR the subdomain rewrite. It carries its OWN
    // wide-open CORS (`build_external_cors_layer`) and is API-key-only; its
    // callers use the admin host, never a custom-app subdomain. Every other
    // path falls through to `main`.
    let router = Router::new()
        // `enforce_role` also wraps the external surface. It mounts the SAME
        // handlers as `/api` under a different prefix, and being a sibling of
        // `main` it was outside the role middleware entirely — so every external
        // route was unclassified, hence FleetOk, hence answered by whichever pod
        // the LB picked. `classify` normalises the `/external/api` prefix, so one
        // manifest entry governs both surfaces.
        .nest(
            "/external/api",
            external_api_router
                // `_external`: inside this nest the prefix is already stripped,
                // and both the classification and the forward need it back.
                .layer(axum::middleware::from_fn(
                    crate::role_middleware::enforce_role_external,
                ))
                .layer(axum::middleware::from_fn(
                    oxy_telemetry::http_trace::record_error_body,
                ))
                // Being a sibling of `main`, this surface would otherwise be
                // the one API tree with no request span in HyperDX — and, for
                // the same reason, the one with no metrics.
                .layer(create_trace_layer())
                .layer(axum::middleware::from_fn(
                    oxy_telemetry::http_metrics::record,
                )),
        )
        .fallback_service(main)
        // OUTERMOST of everything, so `x-oxy-request-id` is minted exactly once
        // and covers BOTH surfaces. Mounting it on `main` instead would miss
        // `/external/api`, which is a sibling rather than a child — the same
        // trap that left every external route unclassified for `enforce_role`
        // (see the note above). Being outside CORS/trace/admission also means a
        // preflight, a shed 503 and a static-fallback 404 all carry the header,
        // none of which reach a handler that could stamp it.
        .layer(axum::middleware::from_fn(
            crate::router::middlewares::request_id::request_id_middleware,
        ));
    Ok(router)
}

async fn create_internal_application(
    enterprise: bool,
    observability: Option<std::sync::Arc<dyn oxy_observability::ObservabilityStore>>,
    shutdown_token: CancellationToken,
    seams: crate::router::SurfaceSeams,
) -> Result<Router, OxyError> {
    let internal_router = super::serve_background::internal_api_router_with_hook(
        enterprise,
        observability,
        shutdown_token,
        seams,
    )
    .await
    .map_err(|e| OxyError::RuntimeError(format!("Failed to create internal API router: {}", e)))?;

    let static_service = service_fn(handle_static_files);

    Ok(Router::new()
        .nest("/api", internal_router)
        .fallback_service(static_service)
        .layer(axum::middleware::from_fn(
            oxy_telemetry::http_trace::record_error_body,
        ))
        .layer(create_trace_layer())
        .layer(axum::middleware::from_fn(
            oxy_telemetry::http_metrics::record,
        )))
}

/// One `SERVER` span per request, named by route, with the OTel HTTP semantic
/// conventions and the inbound `traceparent` as parent — see
/// `oxy_telemetry::http_trace`. The request-id header name is passed in so
/// that crate needs no `oxy-shared` edge; the middleware minting it runs
/// OUTSIDE this layer (it is the outermost layer of the top router), so the
/// id is already on the request when the span is made.
fn create_trace_layer() -> oxy_telemetry::http_trace::OxyTraceLayer {
    oxy_telemetry::http_trace::trace_layer(
        crate::router::middlewares::request_id::REQUEST_ID_HEADER,
    )
}

#[cfg(test)]
#[path = "serve_shutdown_tests.rs"]
mod shutdown_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;
    use axum::{Router, body::Body, routing::get};
    use tower::ServiceExt;
    use tower_http::compression::CompressionLayer;

    /// Drive one request through the **shipped** outer stack
    /// ([`wrap_outer_service`], the same function `serve` calls) into a handler
    /// that captures one error, and return that event's tags.
    ///
    /// Both host-dispatch layers are inert here: each needs an env-configured
    /// zone, so with none set they fall through and nothing touches a database.
    fn tags_captured_through_the_shipped_stack(
        host: &str,
        path: &str,
    ) -> std::collections::BTreeMap<String, String> {
        let events = sentry::test::with_captured_events(|| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("runtime");
            runtime.block_on(async {
                let app = Router::new().route(
                    "/{*path}",
                    axum::routing::any(|| async {
                        sentry::capture_message("boom", sentry::Level::Error);
                        axum::http::StatusCode::OK
                    }),
                );
                let request = Request::builder()
                    .uri(path)
                    .header(axum::http::header::HOST, host)
                    .body(Body::empty())
                    .expect("request");
                wrap_outer_service(app)
                    .oneshot(request)
                    .await
                    .expect("response");
            });
        });
        assert_eq!(events.len(), 1, "exactly one captured event");
        events[0].tags.clone()
    }

    /// The status the shipped stack answers `method path` with, and whether the
    /// request reached the router behind it.
    async fn through_the_shipped_stack(
        method: &str,
        host: &str,
        path: &str,
        extra: &[(&str, &str)],
    ) -> (axum::http::StatusCode, bool) {
        let reached = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = reached.clone();
        let app = Router::new().route(
            "/{*path}",
            axum::routing::any(move || {
                let seen = seen.clone();
                async move {
                    seen.store(true, std::sync::atomic::Ordering::SeqCst);
                    axum::http::StatusCode::OK
                }
            }),
        );
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(axum::http::header::HOST, host);
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        let response = wrap_outer_service(app)
            .oneshot(request.body(Body::empty()).expect("request"))
            .await
            .expect("response");
        (
            response.status(),
            reached.load(std::sync::atomic::Ordering::SeqCst),
        )
    }

    /// Design §3.2, through the real stack: a staging bundle's direct `/api`
    /// writes never reach a handler, its reads do, and production's writes are
    /// untouched. Fails if the guard layer is dropped from [`wrap_outer_service`].
    #[tokio::test]
    async fn api_writes_from_a_staging_host_are_refused_before_any_handler() {
        let staging = "staging--acme--store.customer-apps.oxygen-hq.com";
        let production = "acme--store.customer-apps.oxygen-hq.com";
        let cookie = [("cookie", "oxy_session=jwt")];

        assert_eq!(
            through_the_shipped_stack("POST", staging, "/api/customer-apps/a1/events", &cookie)
                .await,
            (axum::http::StatusCode::FORBIDDEN, false)
        );
        assert_eq!(
            through_the_shipped_stack("GET", staging, "/api/projects/p1/threads", &cookie).await,
            (axum::http::StatusCode::OK, true),
            "reads are allowed"
        );
        assert_eq!(
            through_the_shipped_stack("POST", staging, "/api/projects/p1/query", &cookie).await,
            (axum::http::StatusCode::OK, true),
            "the data plane's read-only POSTs are reads"
        );
        assert_eq!(
            through_the_shipped_stack("POST", production, "/api/customer-apps/a1/events", &cookie)
                .await,
            (axum::http::StatusCode::OK, true),
            "production writes are unchanged"
        );
        assert_eq!(
            through_the_shipped_stack(
                "GET",
                "app.oxygen-hq.com",
                "/api/projects/p1/threads",
                &[("cookie", "oxy_session=jwt"), ("x-oxy-app-env", "staging")],
            )
            .await,
            (axum::http::StatusCode::BAD_REQUEST, false),
            "a header on a cookie request is refused, never downgraded"
        );
    }

    /// The end-to-end guarantee, through the real stack: an error raised while
    /// serving a custom app is one `before_send` drops. Fails if either
    /// `.layer(..)` is removed from [`wrap_outer_service`].
    #[test]
    fn an_error_during_a_custom_app_request_is_dropped_by_before_send() {
        let tags = tags_captured_through_the_shipped_stack(
            "localhost",
            "/customer-apps/acme/store/fn/orders",
        );
        assert!(
            oxy_telemetry::sentry_filter::drop_event(&tags, None),
            "the shipped stack must tag this so before_send drops it; tags: {tags:?}"
        );
    }

    /// The converse, so the pin cannot be satisfied by tagging everything:
    /// Oxy's own errors still reach Sentry.
    #[test]
    fn an_error_during_a_platform_request_is_kept() {
        let tags = tags_captured_through_the_shipped_stack("localhost", "/api/threads");
        assert!(
            !oxy_telemetry::sentry_filter::drop_event(&tags, None),
            "a platform request must not be tagged; tags: {tags:?}"
        );
    }

    /// What the `NewSentryLayer` in [`wrap_outer_service`] is *for*: a scope tag
    /// lives on a hub, so without a fresh hub per request the tag set while
    /// serving a custom app stays on the shared hub and silently swallows the
    /// next request's errors — Oxy's own. Two sequential requests through one
    /// service; drop that layer and the platform request inherits the tag.
    #[test]
    fn a_custom_app_tag_does_not_leak_onto_the_next_request() {
        let events = sentry::test::with_captured_events(|| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("runtime");
            runtime.block_on(async {
                let app = Router::new().route(
                    "/{*path}",
                    axum::routing::any(|| async {
                        sentry::capture_message("boom", sentry::Level::Error);
                        axum::http::StatusCode::OK
                    }),
                );
                let service = wrap_outer_service(app);
                for path in ["/customer-apps/acme/store/fn/orders", "/api/threads"] {
                    let request = Request::builder()
                        .uri(path)
                        .header(axum::http::header::HOST, "localhost")
                        .body(Body::empty())
                        .expect("request");
                    service.clone().oneshot(request).await.expect("response");
                }
            });
        });

        assert_eq!(events.len(), 2, "one event per request");
        assert!(
            oxy_telemetry::sentry_filter::drop_event(&events[0].tags, None),
            "the custom-app request's error must be dropped"
        );
        assert!(
            !oxy_telemetry::sentry_filter::drop_event(&events[1].tags, None),
            "the following platform request must not inherit the tag; \
             tags: {:?}",
            events[1].tags
        );
    }

    /// A function invocation is ONE route to the role manifest, however the
    /// caller addressed it. The host rewrites sit in [`wrap_outer_service`],
    /// outside the router `enforce_role` is layered on, so `classify` only ever
    /// sees the canonical `/customer-apps/<org>/<app>/fn/<name>` — and that is
    /// `FleetOk`. Were the rewrite to move inside, an app-subdomain call would
    /// be classified as `/fn/orders`: today the default happens to agree, but
    /// the declaration that says so would no longer be the one deciding.
    ///
    /// The org-subdomain shape (`/a/<slug>/fn/<name>`) needs a database to
    /// resolve its org; `org_host_dispatch::rewrite_app_path` is unit-tested to
    /// produce this same canonical path.
    #[tokio::test]
    async fn a_function_call_on_an_app_subdomain_is_classified_by_its_canonical_path() {
        use crate::role_manifest::{RouteRole, classify};
        crate::role_manifest::install_route_declarations_for_tests();

        let routed = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
        let seen = routed.clone();
        let app = Router::new().route(
            "/{*path}",
            axum::routing::any(move |uri: axum::http::Uri| {
                let seen = seen.clone();
                async move {
                    *seen.lock().expect("lock") = Some(uri.path().to_string());
                    axum::http::StatusCode::OK
                }
            }),
        );
        let request = Request::builder()
            .method("POST")
            .uri("/fn/orders")
            .header(
                axum::http::header::HOST,
                "acme--store.customer-apps.oxygen-hq.com",
            )
            .body(Body::empty())
            .expect("request");
        wrap_outer_service(app)
            .oneshot(request)
            .await
            .expect("response");

        let path = routed.lock().expect("lock").clone().expect("routed");
        assert_eq!(path, "/customer-apps/acme/store/fn/orders");
        assert_eq!(classify("POST", &path), RouteRole::FleetOk);
        assert_eq!(
            classify("POST", "/customer-apps/acme/store/fn/orders"),
            RouteRole::FleetOk,
            "the main-site shape is the same route"
        );
    }

    #[tokio::test]
    async fn custom_app_route_compresses_assets() {
        // A handler standing in for a JS asset response (>32 bytes so the
        // size predicate allows compression).
        async fn asset() -> ([(axum::http::HeaderName, &'static str); 1], String) {
            (
                [(axum::http::header::CONTENT_TYPE, "application/javascript")],
                "console.log('hello world from a custom app bundle');".repeat(4),
            )
        }
        let app = Router::new()
            .route("/x.js", get(asset))
            .layer(CompressionLayer::new());
        let res = app
            .oneshot(
                Request::get("/x.js")
                    .header("accept-encoding", "br")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            res.headers()
                .get(axum::http::header::CONTENT_ENCODING)
                .map(|v| v.to_str().unwrap()),
            Some("br"),
            "custom-app assets must be brotli-compressed"
        );
    }
}
