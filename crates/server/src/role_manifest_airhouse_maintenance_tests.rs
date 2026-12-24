//! The staff Airhouse maintenance routes are classified like their neighbours.

use super::*;

/// Reading, pausing, resuming and moving up a tenant's maintenance are Postgres
/// (the workspace's tenant row) plus an HTTP call to Airhouse's Admin API: no
/// node-local state, so each must stay servable by any replica.
#[test]
fn airhouse_tenant_maintenance_is_fleet_ok() {
    install_route_declarations_for_tests();
    let ws = "3c6e0b8a-9c15-224a-8236-000000000001";
    for (method, tail) in [("GET", ""), ("PUT", ""), ("POST", "/run")] {
        let path = format!("/api/admin/workspaces/{ws}/airhouse/maintenance{tail}");
        assert_eq!(
            classify(method, &path),
            RouteRole::FleetOk,
            "{method} {path}"
        );
    }
}
