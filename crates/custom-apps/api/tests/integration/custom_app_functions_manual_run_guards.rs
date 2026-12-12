//! Guards for the production wiring the `custom_app_functions_*` tests copy
//! instead of running. Source scans only, no database.
//!
//! Those tests drive the real handlers, driver entry point and executor, but
//! three pieces they cannot reach are private, `pub(crate)` or assembled inside
//! `create_web_application`, so they restate them:
//!
//! - **The executor registry.** Production registers `AppFunctionTaskExecutor`
//!   under `APP_FUNCTION_KIND` in `crates/server/src/drivers/driver_tasks.rs`
//!   (over the driver ports since depth agentic-4 B4b; a `SurfaceSeams::tasks`
//!   seam in `custom_apps_seams.rs` before), `build_custom_task_registry` calls
//!   that registration and registers every seam it is given, and `drive_pending`
//!   hands that registry to `recover_pending_global_runs`. The manual-run test registers its own. Delete
//!   the production registration and every Run now, scheduled function and
//!   webhook job stays queued forever, while the end-to-end test stays green.
//! - **The admin layers and routes.** `admin::router()` is `pub(crate)`, so the
//!   manual-run test mounts the two handlers behind a hand-built copy of its
//!   guards.
//! - **The serve mount.** `custom_app_functions_fixture::serve_router` restates
//!   the `/customer-apps/{*path}` route that `crates/server/src/custom_apps_seams.rs`
//!   builds (`outer`, over the driver ports) and `serve.rs` calls and merges, with only the query-executor extension. Drop that extension in production and every
//!   function 500s while every end-to-end test stays green; add a layer a
//!   function needs and they never see it.
//!
//! Each assertion states one shape on both sides — production and the copy — so
//! a change to either fails here. They see only what they name: a layer added
//! somewhere else, such as the protected tree's outer middleware in
//! `router/protected.rs` or a new sibling nest, is invisible to them.
//!
//! Matching is on source with whole-line comments dropped, all whitespace
//! removed and trailing commas before `)` folded away: reformatting passes, and a
//! comment naming a symbol cannot satisfy an assertion (the failure
//! `crates/tooling/guards/tests/integration/app_scope_boundary.rs` documents).

use crate::common::read_repo_file;
use crate::custom_app_functions_manual_run::{
    CALLS_ROUTE, ERRORS_ROUTE, FUNCTION_INVOCATIONS_ROUTE, FUNCTIONS_ROUTE, HELD_ROUTE,
    INVOCATIONS_ROUTE, LOGS_ROUTE, RUN_DETAIL_ROUTE, RUNS_ROUTE, SLUG_INVOCATIONS_ROUTE,
};

/// `rel` (from the repo root) with whole-line comments dropped, every whitespace
/// character removed, and `,)` folded to `)`.
fn code(rel: &str) -> String {
    let squashed: String = read_repo_file(rel)
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(str::chars)
        .filter(|c| !c.is_whitespace())
        .collect();
    squashed.replace(",)", ")")
}

/// The body of the first `fn <name>(` in squashed source, by brace matching.
fn fn_body<'a>(src: &'a str, name: &str) -> &'a str {
    let sig = format!("fn{name}(");
    let at = src
        .find(&sig)
        .unwrap_or_else(|| panic!("`fn {name}` not found"));
    let open = at + src[at..].find('{').expect("a function body");
    let mut depth = 0;
    for (i, c) in src[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' if depth == 1 => return &src[open..=open + i],
            '}' => depth -= 1,
            _ => {}
        }
    }
    panic!("unbalanced braces in `fn {name}`")
}

/// `src` from `start` up to (not including) the first `end` after it.
fn between<'a>(src: &'a str, start: &str, end: &str) -> &'a str {
    let from = src
        .find(start)
        .unwrap_or_else(|| panic!("`{start}` not found"));
    let len = src[from..]
        .find(end)
        .unwrap_or_else(|| panic!("no `{end}` after `{start}`"));
    &src[from..from + len]
}

#[test]
fn the_production_registry_registers_the_app_function_executor_and_the_driver_uses_it() {
    // Registered by `driver_tasks` since depth agentic-4 B4b: the executor's
    // `ctx.airway` seeds through the driver ports, which a seam cannot carry.
    let driver_tasks = code("crates/server/src/drivers/driver_tasks.rs");
    let registration = fn_body(&driver_tasks, "register");
    assert!(
        registration.contains("reg.register(APP_FUNCTION_KIND,Arc::new(AppFunctionTaskExecutor{"),
        "`driver_tasks::register` no longer registers `AppFunctionTaskExecutor` under \
         `APP_FUNCTION_KIND`. Every queued `app_function` task (Run now, scheduled functions, \
         webhook jobs) would stay queued, and `custom_app_functions_manual_run` would not \
         notice: it registers its own executor."
    );
    assert!(
        registration.contains("hosts:crate::custom_apps_seams::custom_apps_function_hosts(crate::custom_apps_seams::query_executor(drivers),deps.preagg.clone())"),
        "`driver_tasks::register` no longer builds the function job's host factory over \
         `custom_apps_seams::query_executor`, the driver ports and the node's preagg cache"
    );
    let server = code("crates/server/src/custom_apps_seams.rs");
    assert!(
        !fn_body(&server, "tasks").contains("APP_FUNCTION_KIND"),
        "`custom_apps_seams::tasks` hands in `APP_FUNCTION_KIND` again, beside `driver_tasks`: \
         the registry refuses a kind registered twice"
    );
    let main = code("crates/server/src/lib.rs");
    assert!(
        fn_body(&main, "surface_seams").contains("tasks:custom_apps_seams::tasks()"),
        "`surface_seams` no longer fills `SurfaceSeams::tasks` from `custom_apps_seams::tasks()`"
    );

    let src = code("crates/server/src/drivers/recovery.rs");
    let registry = fn_body(&src, "build_custom_task_registry");
    assert!(
        // `tasks` is `CustomTasks { seams, drivers }` since depth agentic-4 B1; the decision
        // kind alone is held back on a node with no decision host to run it.
        registry.contains("letseams=tasks.seams.iter().filter(|seam|{seam.kind!=oxy_surface_core::seams::DECISION_RUN_TASK_KIND||deps.decision_host.is_some()});")
            && registry.contains("forseaminseams{reg.register(seam.kind,(seam.build)(&deps));}"),
        "`build_custom_task_registry` no longer registers every executor `SurfaceSeams::tasks` \
         hands in, under its kind"
    );
    assert!(
        registry.contains("super::driver_tasks::register(&mutreg,&deps,&tasks.drivers);"),
        "`build_custom_task_registry` no longer registers the executors that need the driver \
         ports (`driver_tasks::register`), the function job's among them"
    );
    let driver = fn_body(&src, "drive_pending");
    assert!(
        // Anything after `custom_tasks` is the registry's own business (there is
        // nothing today; the driver's unread schema cache went on 2026-11-27).
        driver.contains("letcustom_executors=build_custom_task_registry(db,preagg,custom_tasks"),
        "`drive_pending` no longer builds its executors with `build_custom_task_registry`, \
         handing it the seam tasks"
    );
    assert!(
        between(driver, "recover_pending_global_runs(", ".await").contains(",custom_executors,"),
        "`drive_pending` no longer passes its registry to `recover_pending_global_runs`"
    );
}

/// The manual-run and publish-token tests call `admin::apps::guarded` themselves
/// and register the handlers at the paths below, so what they must still see in
/// production is: the stack's layers, in order, the mount wearing it, and the
/// handlers registered at those paths.
#[test]
fn the_admin_app_mount_wears_the_one_stack_the_manual_run_tests_call() {
    let apps = code("crates/custom-apps/api/src/admin/apps/mod.rs");
    assert!(
        fn_body(&apps, "guarded<S>").contains(
            "routes.layer(middleware::from_fn_with_state(platform.clone(),oxy_access::staff::admin_scope::fence_path_ids)).layer(middleware::from_fn_with_state(platform.clone(),block_admin_while_acting)).layer(middleware::from_fn_with_state(platform.clone(),app_scope_guard::enforce_app_scope)).layer(middleware::from_fn_with_state(platform.clone(),platform_cap_guard::require(Action::PlatformApps))).layer(middleware::from_fn_with_state(platform.clone(),oxy_owner_or_app_admin_guard_middleware))"
        ),
        "`admin::apps::guarded` no longer layers the path-id fence (`fence_path_ids`), \
         `block_admin_while_acting`, `enforce_app_scope`, `PlatformApps` and the \
         owner-or-app-admin guard, in that order"
    );
    // The read-backs and Run now are `oxy-api-custom-apps-operate`'s since
    // custom-apps split C11b, handed into the console's guard stack below.
    let operate = code("crates/custom-apps/api-operate/src/lib.rs");
    for route in [
        format!(".route(\"{RUNS_ROUTE}\",post(run::run_function_job))"),
        format!(".route(\"{RUN_DETAIL_ROUTE}\",get(functions::get_function_run))"),
        format!(".route(\"{FUNCTIONS_ROUTE}\",get(functions::list_functions))"),
        format!(".route(\"{FUNCTION_INVOCATIONS_ROUTE}\",get(functions::list_invocations))"),
        format!(".route(\"{INVOCATIONS_ROUTE}\",get(invocations::list_app_invocations))"),
        format!(".route(\"{HELD_ROUTE}\",get(held_writes::get_held_writes))"),
        format!(".route(\"{CALLS_ROUTE}\",get(invocation_calls::get_invocation_calls))"),
    ] {
        assert!(
            fn_body(&operate, "console_routes").contains(&route),
            "`oxy_api_custom_apps_operate::console_routes()` no longer registers `{route}`; the \
             manual-run tests exercise a path production does not serve"
        );
    }

    // The `/customer-apps` nest is `oxy-api-custom-apps`'s `routes()`, which
    // `oxy-server` merges at the protected tree's root; `oxy-app`'s own global
    // router mounts neither it nor `/admin/apps`.
    let lib = code("crates/custom-apps/api/src/lib.rs");
    assert!(
        fn_body(&lib, "routes")
            .contains(".nest(\"/customer-apps\",admin::apps::guarded(admin::apps::router()"),
        "the `/customer-apps` nest of `oxy_api_custom_apps::routes()` is no longer \
         `admin::apps::guarded(admin::apps::router()…)`"
    );
    // Built over the surface's state (domain S1) with the promote checks'
    // routes it mounts (domain CA3) and the publish saga's, over the state's
    // own publisher (custom-apps split C10b), and the seams the composition
    // root layers onto it (the semantic pin port), by a builder the api state
    // seam lists.
    let seams = code("crates/server/src/custom_apps_seams.rs");
    let api_routes = fn_body(&seams, "custom_apps_api_routes");
    let builds_routes = api_routes.contains("letenvironments=custom_apps_environment_routes(state);")
        && api_routes
            .contains("letconsole=crate::custom_apps_console_ports::custom_apps_console_routes(state);")
        && api_routes.contains("letstate=custom_apps_state(state);")
        && api_routes.contains(
            "letpublish=crate::custom_apps_console_ports::custom_apps_publish_routes(state.publisher.clone());",
        )
        && api_routes.contains(
            "oxy_api_custom_apps::routes(state,custom_apps_build_check_routes(),environments,publish,console)",
        );
    // The console router handed in is the siblings' hand-in one, and only it:
    // the serve surface's live tail and outbox, the notifications surface's
    // "Test notifications" (notifications contracts PR4) and the operate
    // surface's read-backs and Run now (custom-apps split C11b).
    let ports = code("crates/server/src/custom_apps_console_ports.rs");
    let console = between(
        &ports,
        "pubfncustom_apps_console_routes<S>(state:&crate::app_state::AppState)",
        "}",
    );
    assert!(
        console.ends_with(
            "{oxy_api_custom_apps_serve::console_routes().merge(oxy_api_notifications::console_test::console_routes(crate::custom_apps_contract_ports::live_builds(),crate::runtime_host::run_queue())).merge(oxy_api_custom_apps_operate::console_routes(crate::custom_apps_operate_state(state)).with_state(()))"
        ),
        "`custom_apps_console_ports::custom_apps_console_routes` no longer hands the console \
         exactly the serve surface's console routes merged with the notifications surface's \
         (`oxy_api_notifications::console_test::console_routes`) and the operate surface's \
         (`oxy_api_custom_apps_operate::console_routes`)"
    );
    let state_seams = code("crates/server/src/state_seams.rs");
    let mounted = between(&state_seams, "api:&[", "]")
        .contains("crate::custom_apps_seams::custom_apps_api_routes");
    assert!(
        builds_routes && mounted,
        "`custom_apps_seams::custom_apps_api_routes` no longer builds \
         `oxy_api_custom_apps::routes()`, or the api state seam no longer lists it: \
         it is the only mount of the admin app handlers"
    );
    let global = code("crates/server/src/router/global.rs");
    assert!(
        !global.contains("\"/admin/apps\"") && !global.contains("\"/customer-apps\""),
        "`router/global.rs` mounts `/admin/apps` or `/customer-apps` again: \
         `oxy_api_custom_apps::routes()` is the only mount of the admin app handlers"
    );
    let admin = code("crates/server/src/admin/mod.rs");
    assert!(
        !fn_body(&admin, "router").contains("apps::router("),
        "`admin::router()` registers the app handlers again; they are mounted once, in this crate's `routes()`"
    );
}

#[test]
fn the_serve_mount_the_functions_fixture_copies_still_matches_production() {
    let server = code("crates/server/src/custom_apps_seams.rs");
    let production = ".route(\"/customer-apps/{*path}\",any(custom_apps_serve::serve_dispatch).layer(ServiceBuilder::new().layer(axum::extract::DefaultBodyLimit::max(32*1024*1024)).layer(custom_app_compression()).layer(axum::middleware::from_fn(oxy_telemetry::http_trace::record_error_body))))";
    assert!(
        fn_body(&server, "outer").contains(production),
        "the `/customer-apps/{{*path}}` mount in `custom_apps_seams::outer` no longer stacks \
         exactly the 32 MiB body limit, compression and `record_error_body` onto \
         `serve_dispatch`. The functions fixture's `serve_router` leaves those layers off by \
         name; re-check that each omission still holds for what the end-to-end tests send, \
         then update both sides."
    );
    assert!(
        fn_body(&server, "outer").contains(
            ".with_state(custom_apps_serve::ServeState::new(custom_apps_serve::ServeParts{compile:crate::runtime_host::compile_host(),revisions:oxy_compile_runtime::compiled_revisions(),relay:custom_apps_function_relay(),invoker:custom_apps_function_invoker(custom_apps_function_hosts(query_executor(drivers),preagg_ctx)),usage_counter:custom_apps_usage_counter(),}))"
        ),
        "`custom_apps_seams::outer` no longer hands `serve_dispatch` its required state: the \
         API router's Layer-1 preagg cache (`preagg_ctx`), the binary's compile host \
         (`compile_host()`), the compiled-revision resolver (`compiled_revisions()`), the \
         relay to the Factory (`custom_apps_function_relay()`), the function host built through \
         the host factory over the `DataPlaneQueryExecutor` and the same preagg cache \
         (`custom_apps_function_invoker(custom_apps_function_hosts(query_executor(drivers), preagg_ctx))`) and \
         the API-token usage counter (`custom_apps_usage_counter()`)"
    );
    assert!(
        fn_body(&server, "custom_apps_function_invoker")
            .contains("HostFunctionInvoker::new(hosts)")
            && fn_body(&server, "custom_apps_function_hosts").contains(
                "ProjectFunctionHostFactory::port(query_exec,custom_apps_host_ports(),preagg)"
            ),
        "`custom_apps_seams::custom_apps_function_invoker` no longer builds the function host \
         through the host factory over the executor it is handed and the binary's host ports \
         (`custom_apps_host_ports()`)"
    );
    assert!(
        fn_body(&server, "custom_apps_host_ports").contains("usage_sink:custom_apps_usage_sink(),"),
        "`custom_apps_seams::custom_apps_host_ports` no longer hands the function host the \
         binary's usage sink (`custom_apps_usage_sink()`)"
    );
    assert!(
        fn_body(&server, "query_executor").contains(
            "DataPlaneQueryExecutor::new(crate::runtime_host::runtime_host(),drivers.airway.clone())"
        ),
        "`custom_apps_seams::query_executor` no longer builds the `DataPlaneQueryExecutor` over \
         the binary's own `RuntimeHost` (depth E3) and the airway driver port (depth agentic-4 B4b)"
    );
    // `serve` mounts the outer route `custom_apps_seams::outer` builds, over the
    // driver ports of its own router (`SurfaceSeams::outer` before depth
    // agentic-4 B4b), and nothing of its own beside it.
    let serve = code("crates/server/src/commands/serve.rs");
    assert!(
        serve.contains(".merge(crate::custom_apps_seams::outer(preagg_ctx,&drivers))"),
        "`serve.rs` no longer merges the outer mount `custom_apps_seams::outer` builds"
    );
    assert!(
        fn_body(&serve, "create_web_application")
            .contains("let(api_router,external_api_router,preagg_ctx,drivers)=super::serve_background::api_router_and_boot("),
        "`serve.rs` no longer takes the outer mount's driver ports from `api_router_and_boot`, \
         the ones its API router was built with"
    );
    // The function runtime a notification's function action runs on: built over
    // the router's own driver ports (`SurfaceSeams::function_runtime` before
    // depth agentic-4 B4b), and layered onto the API tree.
    let entry = code("crates/server/src/router/entry.rs");
    assert!(
        fn_body(&entry, "api_router_with_state")
            .contains("crate::custom_apps_seams::function_runtime(&agentic.drivers,PreaggCacheCtx{cache:app_state.preagg_cache.clone(),renewal_threshold_secs:app_state.preagg_renewal_threshold_secs,})"),
        "`api_router_with_state` no longer builds the function runtime over its driver ports"
    );
    assert!(
        !serve.contains("\"/customer-apps/{*path}\""),
        "`serve.rs` mounts `/customer-apps/{{*path}}` itself again; the route and its layers \
         belong to `custom_apps_seams::outer`, which the assertion above pins"
    );

    let copy =
        code("crates/tooling/test-utils/harness/custom_apps/custom_app_functions_fixture.rs");
    assert!(
        fn_body(&copy, "serve_router").contains(
            ".route(\"/customer-apps/{*path}\",any(custom_apps_serve::serve_dispatch)).with_state(crate::serve_state())"
        ),
        "the functions fixture's `serve_router` no longer mounts `serve_dispatch` on \
         `/customer-apps/{{*path}}` with the shared `serve_state()`"
    );
    // `serve_state()` itself is in the functions fixture since depth E6 (5/5),
    // which `main.rs` re-exports at `crate::serve_state` (so does `oxy-server`'s
    // group, which includes the fixture too).
    let tests =
        code("crates/tooling/test-utils/harness/custom_apps/custom_app_functions_fixture.rs");
    assert!(
        fn_body(&tests, "serve_state").contains("invoker:function_invoker(query_executor()),"),
        "the tests' `serve_state()` no longer carries the `DataPlaneQueryExecutor` production \
         mounts; the functions tests would run `ctx.query` through something production does not"
    );
    assert!(
        fn_body(&tests, "function_invoker")
            .contains("HostFunctionInvoker::new(function_hosts(query_exec))")
            && fn_body(&tests, "function_hosts")
                .contains("oxy_server::custom_apps_function_hosts(query_exec,"),
        "the tests' `function_invoker()` no longer builds production's function host \
         (`oxy_server::function_invoker::HostFunctionInvoker`)"
    );
    assert!(
        fn_body(&tests, "host_ports").contains("oxy_server::custom_apps_host_ports()"),
        "the tests' `host_ports()` no longer hands the host production's ports \
         (`oxy_server::custom_apps_host_ports()`)"
    );
}

/// `log_reads` mounts the log and client-error handlers on a router of its
/// own, because the production mounts are inside `public::router`. The routes
/// do their own authentication, so the copy needs no layer — only the same
/// handlers on the same paths.
#[test]
fn the_log_route_the_readback_test_copies_still_matches_production() {
    let public = code("crates/custom-apps/api-operate/src/lib.rs");
    assert!(
        public.contains(&format!(".route(\"{LOGS_ROUTE}\",get(logs::get_logs))")),
        "`oxy-api-custom-apps-operate` no longer mounts `logs::get_logs` on `{LOGS_ROUTE}`; \
         the read-back test exercises a path production does not serve"
    );
    assert!(
        public.contains(&format!(".route(\"{ERRORS_ROUTE}\",get(logs::get_errors))")),
        "`oxy-api-custom-apps-operate` no longer mounts `logs::get_errors` on `{ERRORS_ROUTE}`; \
         the read-back test exercises a path production does not serve"
    );
    let copy = code(
        "crates/custom-apps/api/tests/integration/custom_app_functions_manual_run/log_reads.rs",
    );
    assert!(
        copy.contains(".route(LOGS_ROUTE,get(custom_apps_logs::get_logs))")
            && copy.contains(".route(ERRORS_ROUTE,get(custom_apps_logs::get_errors))"),
        "the read-back test no longer mounts the production log and client-error handlers"
    );
}

/// `slug_invocation_reads` mounts the slug invocation read on a router of its
/// own, for the reason the log read does: production mounts it inside
/// `public_routes`, and it authenticates in its handler.
#[test]
fn the_slug_invocation_route_the_test_copies_still_matches_production() {
    let public = code("crates/custom-apps/api-operate/src/lib.rs");
    assert!(
        public.contains(&format!(
            ".route(\"{SLUG_INVOCATIONS_ROUTE}\",get(logs::invocations::get_invocations))"
        )),
        "`oxy-api-custom-apps-operate` no longer mounts `logs::invocations::get_invocations` on \
         `{SLUG_INVOCATIONS_ROUTE}`; the read test exercises a path production does not serve"
    );
    let copy = code(
        "crates/custom-apps/api/tests/integration/custom_app_functions_manual_run/slug_invocation_reads.rs",
    );
    assert!(
        copy.contains(".route(SLUG_INVOCATIONS_ROUTE,get(slug_invocations::get_invocations))"),
        "the read test no longer mounts the production slug invocation handler"
    );
}
