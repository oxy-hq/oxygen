//! Every route this crate serves answers from any replica.
//!
//! Moved to `oxy-api-custom-apps` from `oxy-app`'s
//! `tests/routing/global_route_roles.rs` with the routes, then up here with the
//! other surfaces' route-role tests (decompose TR, 2026-11-23). `oxy-app` cannot
//! depend on that crate, so the declaration set its
//! harness installs no longer contains them, and `classify` there would answer
//! with the FleetOk default — a pass that says nothing about the product. Here
//! the declarations are the ones `oxy-server` hands in, asked through the same
//! `classify` the request path uses.
//!
//! `/customer-apps/{*path}` is the case that motivated the original assertion.
//! `serve_dispatch` answers everything under it: bundle bytes from S3, and
//! `POST …/fn/<name>`, which executes an Oxy Function. The function half was
//! IdeOnly while it read the working copy; it reads the promoted revision now,
//! so a custom app's backend runs on whichever replica the request lands on.
//! Both halves are asserted, because a declaration that covered only one would
//! look right.

use oxy_server::custom_apps_serve_door::serve::serve_dispatch_roles;
use oxy_server::role_manifest::install_route_declarations_for_tests_with;
use oxy_surface_core::pods::role_manifest::{RouteRole, classify};

const ORG: &str = "acme";
const APP: &str = "dash";

/// The public seam merges the custom-app public tree (`oxy-server`'s assembly
/// door) at the `/api` root with no prefix, so its declared paths are absolute
/// and the installer only adds `/api`.
fn install() {
    let extra = oxy_server::custom_apps_public_route_roles()
        .map(|d| (d.method, d.path.to_string(), d.role))
        .collect();
    install_route_declarations_for_tests_with(extra);
}

#[test]
fn health_logs_and_errors_stay_on_the_fleet() {
    install();
    for (method, path) in [
        ("GET", format!("/api/customer-apps/{ORG}/{APP}/health")),
        ("GET", "/api/customer-apps/health".to_string()),
        ("GET", format!("/api/customer-apps/{ORG}/{APP}/logs")),
        ("GET", format!("/api/customer-apps/{ORG}/{APP}/errors")),
    ] {
        assert_eq!(
            classify(method, &path),
            RouteRole::FleetOk,
            "{method} {path}: an availability read pinned to the singleton would go dark \
             exactly when the singleton is the thing in trouble",
        );
    }
}

#[test]
fn the_serve_route_and_its_function_entry_both_run_on_any_replica() {
    let roles = serve_dispatch_roles();
    let role_of = |path: &str| {
        roles
            .iter()
            .find(|d| d.path == path)
            .unwrap_or_else(|| panic!("`serve_dispatch_roles` declares no `{path}`"))
            .role
    };
    assert_eq!(
        role_of("/customer-apps/{org}/{app}/fn/{name}"),
        RouteRole::FleetOk,
        "an Oxy Function reads its workspace through the compile boundary",
    );
    assert_eq!(
        role_of("/customer-apps/{*path}"),
        RouteRole::FleetOk,
        "bundle bytes come from S3",
    );
    assert!(
        roles.iter().all(|d| d.method == "*"),
        "the serve route takes every method: POST form submits, Server Actions, the beacon"
    );
}

/// The metric tree's nine customer-app twins, moved here from `oxy-app` on
/// 2026-11-14 with `the_customer_app_data_plane_is_fleet_ok`. Asked of the
/// declarations directly, not through `classify`: an undeclared route
/// classifies FleetOk by default, so a dropped declaration would still pass
/// there. A custom app must not go down with the ide. Declared by the agent
/// piece (`oxy-api-custom-apps-agent`) since domain CA3.
#[test]
fn the_metric_tree_twins_are_declared_fleet_ok() {
    let sem = "/projects/{project_id}/semantic/metric-tree";
    let paths = [
        sem.to_string(),
        format!("{sem}/{{measure_id}}/sensitivity"),
        format!("{sem}/predict"),
        format!("{sem}/explain"),
        format!("{sem}/opportunity"),
        format!("{sem}/time-dimensions"),
        format!("{sem}/baseline"),
        format!("{sem}/distribution"),
        format!("{sem}/projection"),
    ];
    let roles = oxy_api_custom_apps_agent::route_roles();
    for path in &paths {
        let decl = roles
            .iter()
            .find(|d| d.path == path)
            .unwrap_or_else(|| panic!("the agent piece's `route_roles` declares no `{path}`"));
        assert_eq!(decl.role, RouteRole::FleetOk, "{path}");
    }
}
