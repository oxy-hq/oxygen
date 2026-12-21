//! The staff Airhouse limits routes are classified like their neighbours.

use super::*;

/// A read and a write of a tenant's limits are Postgres (the workspace's
/// tenant row) plus an HTTP call to Airhouse's Admin API: no node-local state,
/// so either must stay servable by any replica. Pinning them to the ide would
/// make the console's limits panel die with the singleton.
#[test]
fn airhouse_tenant_limits_are_fleet_ok() {
    install_route_declarations_for_tests();
    let ws = "3c6e0b8a-9c15-224a-8236-000000000001";
    for method in ["GET", "PUT"] {
        let path = format!("/api/admin/workspaces/{ws}/airhouse/limits");
        assert_eq!(
            classify(method, &path),
            RouteRole::FleetOk,
            "{method} {path}"
        );
    }
}
