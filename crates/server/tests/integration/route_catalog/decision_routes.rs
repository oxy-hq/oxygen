//! The public decision-run routes are in the catalog `oxyc routes` serves, as `fleet-ok`.
//! Here rather than in `oxy-route-catalog`: it installs the real router's role
//! declarations, which only `oxy-server` holds.

use oxy_route_catalog::catalog;

#[test]
fn decision_run_routes_are_listed_fleet_ok() {
    // `describe` classifies against the installed declarations; none installed is FleetOk
    // for everything, which would make the role assertion vacuous.
    oxy_server::role_manifest::install_route_declarations_for_tests();
    let base = "/api/projects/{project_id}/decisions";
    let wanted = [
        ("POST", format!("{base}/{{name}}/runs")),
        ("GET", format!("{base}/runs/{{run_id}}")),
        ("POST", format!("{base}/runs/{{run_id}}/cancel")),
        ("GET", format!("{base}/runs/{{run_id}}/detail")),
        ("POST", format!("{base}/{{name}}/comparisons")),
        ("GET", format!("{base}/comparisons/{{comparison_id}}")),
        ("PUT", format!("{base}/{{name}}/live-parameters")),
    ];
    for (method, path) in &wanted {
        let route = catalog()
            .routes
            .iter()
            .find(|r| r.method == *method && r.path == path)
            .unwrap_or_else(|| panic!("{method} {path} is not in the route catalog"));
        assert_eq!(route.surface, "public", "{method} {path}");
        assert_eq!(
            oxy_server::role_manifest::describe_route(&catalog(), route).role,
            "fleet-ok",
            "{method} {path}"
        );
    }
}

/// Review F19: the builds routes (`oxy_api_decision::routes`, on the authenticated tree) are
/// in the catalog too, as `org` routes, so `oxyc routes decisions` still lists them.
#[test]
fn decision_build_routes_are_listed_on_the_authenticated_tree() {
    oxy_server::role_manifest::install_route_declarations_for_tests();
    let base = "/api/projects/{project_id}/decisions/{name}";
    for (method, path) in [
        ("POST", format!("{base}/builds")),
        ("GET", format!("{base}/builds")),
        ("POST", format!("{base}/promote")),
    ] {
        let route = catalog()
            .routes
            .iter()
            .find(|r| r.method == method && r.path == path)
            .unwrap_or_else(|| panic!("{method} {path} is not in the route catalog"));
        assert_eq!(route.surface, "org", "{method} {path}");
        assert_eq!(
            oxy_server::role_manifest::describe_route(&catalog(), route).role,
            "fleet-ok",
            "{method} {path}"
        );
    }
}
