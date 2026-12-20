//! The staff Airhouse cancel route is classified like its neighbours.

use super::*;

/// A cancel is an HTTP call to a pod plus an audit row: no node-local state,
/// so it must stay servable by any replica. Pinning it to the ide would make
/// the Activity page's Cancel die with the singleton.
#[test]
fn airhouse_statement_cancel_is_fleet_ok() {
    install_route_declarations_for_tests();
    for path in [
        "/api/admin/airhouse/activity/q-1/cancel",
        "/api/admin/airhouse/activity/9f3c-0001/cancel",
    ] {
        assert_eq!(classify("POST", path), RouteRole::FleetOk, "POST {path}");
    }
}
