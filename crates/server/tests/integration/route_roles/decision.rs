//! The decision-run routes are DECLARED FleetOk, not FleetOk by default: start queues a
//! task and every other one reads or closes Postgres rows (the detail read goes to the
//! workspace's Airhouse), so any replica serves them and a run outlives the ide.
//!
//! Here rather than in `oxy-api-decision`'s own tests: only `oxy-server` holds both the
//! router's declarations and this crate's (decompose TR, as for the other surfaces). The diskless half — that no
//! handler here reaches for the working copy — is the source scan in
//! `crates/app/tests/routing/undeclared_mounts_stay_diskless.rs`, which covers this crate.

use oxy_api_decision::{public_route_roles, route_roles};
use oxy_server::role_manifest::install_route_declarations_for_tests_with;
use oxy_surface_core::pods::role_manifest::{RouteRole, classify};

/// Install this crate's declarations the way `oxy-server` does — the public seam beside
/// the public tree and the builds on the authenticated tree, both under `/api` — then ask
/// the `classify` the request path asks.
fn install() {
    let extra = public_route_roles()
        .iter()
        .chain(route_roles())
        .map(|d| (d.method, d.path.to_string(), d.role))
        .collect();
    install_route_declarations_for_tests_with(extra);
}

/// Each route is DECLARED, and declared FleetOk. Asserted against the declarations
/// themselves, not only through `classify`, which answers FleetOk for an undeclared path
/// too and so could not tell a dropped declaration from a kept one.
#[test]
fn decision_run_routes_are_declared_fleet_ok() {
    let declared = |method: &str, path: &str| {
        public_route_roles()
            .iter()
            .chain(route_roles())
            .find(|d| d.method == method && d.path == path)
            .map(|d| d.role)
    };
    for (method, path) in [
        ("POST", "/projects/{project_id}/decisions/{name}/runs"),
        ("GET", "/projects/{project_id}/decisions/runs"),
        ("GET", "/projects/{project_id}/decisions/runs/{run_id}"),
        (
            "POST",
            "/projects/{project_id}/decisions/runs/{run_id}/cancel",
        ),
        (
            "GET",
            "/projects/{project_id}/decisions/runs/{run_id}/detail",
        ),
        (
            "GET",
            "/projects/{project_id}/decisions/runs/{run_id}/search",
        ),
        (
            "POST",
            "/projects/{project_id}/decisions/{name}/comparisons",
        ),
        (
            "GET",
            "/projects/{project_id}/decisions/comparisons/{comparison_id}",
        ),
        ("POST", "/projects/{project_id}/decisions/{name}/backtests"),
        (
            "GET",
            "/projects/{project_id}/decisions/backtests/{series_id}",
        ),
        (
            "PUT",
            "/projects/{project_id}/decisions/{name}/live-parameters",
        ),
        ("POST", "/projects/{project_id}/decisions/{name}/builds"),
        ("GET", "/projects/{project_id}/decisions/{name}/builds"),
        ("POST", "/projects/{project_id}/decisions/{name}/promote"),
    ] {
        assert_eq!(
            declared(method, path),
            Some(RouteRole::FleetOk),
            "{method} {path} must be declared FleetOk"
        );
    }
    assert_eq!(
        public_route_roles().len() + route_roles().len(),
        14,
        "a route without a test case"
    );
    // The builds change the code production runs: the authenticated tree's, never the
    // custom-app data plane's (review F11).
    for d in route_roles() {
        assert!(
            d.path.ends_with("/builds") || d.path.ends_with("/promote"),
            "{}",
            d.path
        );
    }
    assert!(
        (public_route_roles().iter())
            .all(|d| !d.path.ends_with("/builds") && !d.path.ends_with("/promote")),
        "a build route is on the public seam"
    );

    // And the request path reads them back where `oxy-server` mounts them.
    install();
    let pid = "d9830be4-c6a4";
    let runs = format!("/api/projects/{pid}/decisions/runs/run-1");
    for (method, path) in [
        (
            "POST",
            format!("/api/projects/{pid}/decisions/restock/runs"),
        ),
        ("GET", runs.clone()),
        ("GET", format!("/api/projects/{pid}/decisions/runs")),
        ("POST", format!("{runs}/cancel")),
        ("GET", format!("{runs}/detail")),
        ("GET", format!("{runs}/search")),
        (
            "POST",
            format!("/api/projects/{pid}/decisions/restock/comparisons"),
        ),
        (
            "GET",
            format!("/api/projects/{pid}/decisions/comparisons/c-1"),
        ),
        (
            "POST",
            format!("/api/projects/{pid}/decisions/restock/backtests"),
        ),
        (
            "GET",
            format!("/api/projects/{pid}/decisions/backtests/s-1"),
        ),
        (
            "PUT",
            format!("/api/projects/{pid}/decisions/restock/live-parameters"),
        ),
        (
            "POST",
            format!("/api/projects/{pid}/decisions/restock/builds"),
        ),
        (
            "GET",
            format!("/api/projects/{pid}/decisions/restock/builds"),
        ),
        (
            "POST",
            format!("/api/projects/{pid}/decisions/restock/promote"),
        ),
    ] {
        assert_eq!(
            classify(method, &path),
            RouteRole::FleetOk,
            "{method} {path} must be served by any replica"
        );
    }
}
