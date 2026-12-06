//! `customer-apps/examples/lease-desk` on the map: its own manifest, as a
//! promote records it, draws what the example's README says lands where.

use super::super::sync::{OrgSync, SyncState, attach};
use super::*;
use oxy_custom_apps_data::oltp_changes::status::HoldStatus;

/// `customer-apps/examples/lease-desk/oxy-app.json`, the example the relay's
/// end-to-end tests publish.
const LEASE_DESK_EXAMPLE: &str =
    include_str!("../../../../../../../customer-apps/examples/lease-desk/oxy-app.json");

/// The example as a promote records it: its manifest, and one function row
/// per `functions` entry.
fn example_inputs(level: Level) -> Inputs {
    let manifest: Value = serde_json::from_str(LEASE_DESK_EXAMPLE).expect("the example parses");
    let functions = manifest["functions"]
        .as_object()
        .expect("the example declares functions")
        .iter()
        .map(|(name, spec)| function(name, spec.clone()))
        .collect();
    let app = AppIn {
        id: APP,
        slug: manifest["slug"].as_str().expect("a slug").into(),
        name: manifest["name"].as_str().expect("a name").into(),
        workspace_id: WS,
        environment: Some("production"),
        manifest: Some(manifest),
        functions,
        approved_pipelines: BTreeSet::new(),
    };
    Inputs {
        level,
        workspace_filter: None,
        workspaces: vec![ws(WS, "main")],
        pipelines: vec![],
        apps: vec![app],
    }
}

#[test]
fn the_lease_desk_example_draws_its_writes_and_what_ships_to_airhouse() {
    let graph = assemble(&example_inputs(Level::Schema));
    let store = "oltp:app_lease_desk".to_string();
    let shipped = format!("schema:{WS}:oltp_lease_desk");
    assert_eq!(
        graph.nodes.keys().cloned().collect::<BTreeSet<_>>(),
        BTreeSet::from([app_id(), fn_id("leases"), store.clone(), shipped.clone()]),
    );
    assert_eq!(
        edge(&graph, &app_id(), &store, EdgeKind::Writes).via,
        set(&["migrations"])
    );
    assert_eq!(
        edge(&graph, &fn_id("leases"), &store, EdgeKind::Writes).via,
        set(&["oltp"])
    );
    let ships = edge(&graph, &store, &shipped, EdgeKind::Ships);
    assert_eq!(ships.tables, set(&["leases"]));
    assert_eq!(ships.excluded, set(&["leases.tenant_email"]));

    let graph = assemble(&example_inputs(Level::Table));
    let changes = format!("table:{WS}:oltp_lease_desk.leases__changes");
    let view = format!("table:{WS}:oltp_lease_desk.leases");
    let ships = edge(
        &graph,
        "oltp:app_lease_desk.leases",
        &changes,
        EdgeKind::Ships,
    );
    assert_eq!(ships.excluded, set(&["leases.tenant_email"]));
    edge(&graph, &changes, &view, EdgeKind::Reads);
}

/// The example's `ships` edges say how its relay is doing: `off` while the
/// org's flag is, and with it on, `held` with the reason on the edge that
/// carries a held table, at either level.
#[test]
fn the_lease_desk_example_ships_edges_carry_their_sync() {
    let now = chrono::Utc::now();
    let store = "oltp:app_lease_desk".to_string();
    let shipped = format!("schema:{WS}:oltp_lease_desk");
    let mut graph = assemble(&example_inputs(Level::Schema));
    assert_eq!(edge(&graph, &store, &shipped, EdgeKind::Ships).sync, None);
    attach(&mut graph, &OrgSync::default(), now);
    let sync = edge(&graph, &store, &shipped, EdgeKind::Ships)
        .sync
        .clone()
        .expect("a ships edge has its sync");
    assert_eq!(sync.state, SyncState::Off);
    assert_eq!(
        edge(&graph, &app_id(), &store, EdgeKind::Writes).sync,
        None,
        "only ships edges"
    );

    let held = OrgSync {
        enabled: true,
        mark: None,
        holds: vec![(
            "lease_desk".into(),
            HoldStatus {
                table: Some("leases".into()),
                reason: "a renamed column".into(),
                since: now,
            },
        )],
    };
    for (level, from, to) in [
        (Level::Schema, store.clone(), shipped.clone()),
        (
            Level::Table,
            "oltp:app_lease_desk.leases".to_string(),
            format!("table:{WS}:oltp_lease_desk.leases__changes"),
        ),
    ] {
        let mut graph = assemble(&example_inputs(level));
        attach(&mut graph, &held, now);
        let sync = edge(&graph, &from, &to, EdgeKind::Ships)
            .sync
            .clone()
            .expect("a ships edge has its sync");
        assert_eq!(sync.state, SyncState::Held, "{level:?}");
        assert_eq!(sync.holds.len(), 1);
        assert_eq!(sync.holds[0].reason, "a renamed column");
    }
}
