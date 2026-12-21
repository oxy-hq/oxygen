//! The staff Airhouse diagnosis routes are classified like their neighbours.

use super::*;

/// Reading, switching on and switching off a tenant's diagnosis logs are Postgres
/// (the workspace's tenant row) plus HTTP calls to the data-plane pods: no node-local
/// state, so each must stay servable by any replica. Pinning them to the ide would
/// make the console's switch die with the singleton.
#[test]
fn airhouse_tenant_diagnostics_are_fleet_ok() {
    install_route_declarations_for_tests();
    let ws = "3c6e0b8a-9c15-224a-8236-000000000001";
    for method in ["GET", "POST", "DELETE"] {
        let path = format!("/api/admin/workspaces/{ws}/airhouse/diagnostics");
        assert_eq!(
            classify(method, &path),
            RouteRole::FleetOk,
            "{method} {path}"
        );
    }
}
