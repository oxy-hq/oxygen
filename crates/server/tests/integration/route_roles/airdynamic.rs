//! Airdynamic's routes read Postgres and Airhouse, write Airhouse, or enqueue: every one is
//! FleetOk (plan S15), a world build's publish and promote too (they write Postgres and the
//! build store). The declarations are installed the way `oxy-server` installs the
//! workspace seam's, under the `/{workspace_id}` nest, then `classify` is asked as the
//! request path asks it. Only one test installs: the registry is a once-cell per process.

use oxy_api_airdynamic::workspace_route_roles;
use oxy_server::role_manifest::install_route_declarations_for_tests_with;
use oxy_surface_core::pods::role_manifest::{RouteRole, classify};

const WS: &str = "11111111-1111-1111-1111-111111111111";

#[test]
fn airdynamic_routes_are_declared_fleet_ok() {
    let extra = workspace_route_roles()
        .iter()
        .map(|d| (d.method, format!("/{{workspace_id}}{}", d.path), d.role))
        .collect();
    install_route_declarations_for_tests_with(extra);

    for leaf in ["predictions", "decisions", "rescore", "builds", "promote"] {
        let path = format!("/api/{WS}/airdynamic/worlds/toy/{leaf}");
        assert_eq!(
            classify("POST", &path),
            RouteRole::FleetOk,
            "POST {path} must serve from every replica",
        );
    }
    for leaf in [
        "",
        "/toy",
        "/toy/scores",
        "/toy/coverage",
        "/toy/checks",
        "/toy/builds",
    ] {
        let path = format!("/api/{WS}/airdynamic/worlds{leaf}");
        assert_eq!(
            classify("GET", &path),
            RouteRole::FleetOk,
            "GET {path} must serve from every replica",
        );
    }
}
