//! A `ships` edge's sync from a fixture mark and holds: the state's
//! precedence, which holds an edge carries, folding two edges, and which
//! edges get one. No database.

use std::collections::BTreeSet;

use chrono::{DateTime, Duration, Utc};

use super::super::assemble::Graph;
use super::super::{EdgeKind, NodeKind};
use super::*;

fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-11-30T12:00:00Z")
        .expect("an instant")
        .with_timezone(&Utc)
}

fn ago(secs: i64) -> DateTime<Utc> {
    now() - Duration::seconds(secs)
}

/// A mark that last drained 10 min ago, with `pending` seconds of wait, the
/// interval given and no failure.
fn mark(pending: Option<i64>, interval: Option<i32>) -> MarkStatus {
    MarkStatus {
        nudged_at: Some(ago(1)),
        drain_started_at: Some(ago(600)),
        pending_since: pending.map(ago),
        failures: 0,
        retry_after: None,
        min_interval_secs: interval,
    }
}

fn hold(table: Option<&str>, reason: &str) -> HoldStatus {
    HoldStatus {
        table: table.map(str::to_string),
        reason: reason.into(),
        since: ago(3600),
    }
}

fn tables(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|n| n.to_string()).collect()
}

#[test]
fn the_state_follows_its_precedence() {
    let failing = MarkStatus {
        failures: 2,
        retry_after: Some(now() + Duration::seconds(20)),
        ..mark(Some(900), None)
    };
    let backoff_over = MarkStatus {
        retry_after: Some(ago(1)),
        ..failing.clone()
    };
    let cases: [(bool, bool, Option<MarkStatus>, SyncState); 11] = [
        // Off wins over everything, a hold and a failure included.
        (false, true, Some(failing.clone()), SyncState::Off),
        (false, false, None, SyncState::Off),
        // Held wins over the mark's own states.
        (true, true, Some(failing.clone()), SyncState::Held),
        (true, false, Some(failing.clone()), SyncState::Failing),
        // A backoff that has passed is the wait's state again: stale here.
        (true, false, Some(backoff_over), SyncState::Stale),
        // Unpaced: stale past 5 min.
        (true, false, Some(mark(Some(301), None)), SyncState::Stale),
        (true, false, Some(mark(Some(299), None)), SyncState::Waiting),
        // Paced to 240 s: stale only 5 min past the interval.
        (
            true,
            false,
            Some(mark(Some(500), Some(240))),
            SyncState::Waiting,
        ),
        (
            true,
            false,
            Some(mark(Some(541), Some(240))),
            SyncState::Stale,
        ),
        (true, false, Some(mark(None, Some(240))), SyncState::Idle),
        // No mark: never nudged, nothing waits.
        (true, false, None, SyncState::Idle),
    ];
    for (i, (enabled, held, mark, want)) in cases.into_iter().enumerate() {
        assert_eq!(state(enabled, held, mark.as_ref(), now()), want, "case {i}");
    }
}

#[test]
fn the_worse_state_is_the_greater() {
    // `notLive` is least: a fold with a live edge shows the live one.
    let order = [
        SyncState::NotLive,
        SyncState::Idle,
        SyncState::Waiting,
        SyncState::Stale,
        SyncState::Failing,
        SyncState::Held,
        SyncState::Off,
    ];
    assert!(order.windows(2).all(|w| w[0] < w[1]));
}

/// An edge carries its writer's whole-stream hold and its own tables'
/// holds, never another table's or another writer's.
#[test]
fn an_edge_carries_only_its_own_holds() {
    let org = OrgSync {
        enabled: true,
        mark: Some(mark(None, Some(240))),
        holds: vec![
            ("lease_desk".into(), hold(Some("leases"), "renamed column")),
            ("lease_desk".into(), hold(Some("tenants"), "retyped column")),
            ("other_app".into(), hold(None, "no airhouse")),
        ],
    };
    let leases = for_edge(&org, "lease_desk", &tables(&["leases"]), now());
    assert_eq!(leases.state, SyncState::Held);
    assert_eq!(leases.holds.len(), 1);
    assert_eq!(leases.holds[0].table.as_deref(), Some("leases"));
    assert_eq!(leases.holds[0].reason, "renamed column");
    assert_eq!(leases.interval_secs, Some(240));
    assert_eq!(leases.last_pass_at, Some(ago(600)));

    let landlords = for_edge(&org, "lease_desk", &tables(&["landlords"]), now());
    assert_eq!(landlords.state, SyncState::Idle);
    assert!(landlords.holds.is_empty());

    let other = for_edge(&org, "other_app", &tables(&["orders", "items"]), now());
    assert_eq!(
        other.state,
        SyncState::Held,
        "a whole-writer hold covers every table"
    );
    assert_eq!(other.holds[0].table, None);
}

#[test]
fn with_the_flag_off_every_edge_is_off_and_still_shows_its_mark() {
    let org = OrgSync {
        enabled: false,
        mark: Some(mark(None, Some(240))),
        holds: vec![("lease_desk".into(), hold(Some("leases"), "renamed column"))],
    };
    let sync = for_edge(&org, "lease_desk", &tables(&["leases"]), now());
    assert_eq!(sync.state, SyncState::Off);
    assert_eq!(sync.interval_secs, Some(240));
    assert_eq!(sync.holds.len(), 1);

    let unmarked = for_edge(
        &OrgSync::default(),
        "lease_desk",
        &tables(&["leases"]),
        now(),
    );
    assert_eq!(unmarked.state, SyncState::Off);
    assert_eq!((unmarked.interval_secs, unmarked.failures), (None, 0));
}

/// Folding keeps the worse state and every hold once.
#[test]
fn merging_takes_the_worse_state_and_both_holds() {
    let org = OrgSync {
        enabled: true,
        mark: Some(mark(Some(30), None)),
        holds: vec![("lease_desk".into(), hold(Some("leases"), "renamed column"))],
    };
    let held = for_edge(&org, "lease_desk", &tables(&["leases"]), now());
    let waiting = for_edge(&org, "lease_desk", &tables(&["landlords"]), now());
    assert_eq!(waiting.state, SyncState::Waiting);
    let merged = merge(Some(waiting.clone()), Some(held.clone())).expect("merged");
    assert_eq!(merged.state, SyncState::Held);
    assert_eq!(merged.holds, held.holds);
    let twice = merge(Some(merged.clone()), Some(held)).expect("merged");
    assert_eq!(twice.holds.len(), 1, "a hold folded twice shows once");
    assert_eq!(merge(None, Some(waiting.clone())), Some(waiting.clone()));
    assert_eq!(merge(Some(waiting.clone()), None), Some(waiting));
    assert_eq!(merge(None, None), None);
}

/// Every `ships` edge gets a sync, at schema level from the tables it names
/// and at table level from its own node; no other edge does.
#[test]
fn attach_gives_every_ships_edge_its_sync() {
    let mut graph = Graph::default();
    app(&mut graph, "app:ld", "lease-desk", "production");
    let shipped = "schema:ws:oltp_lease_desk";
    graph
        .edge(
            "oltp:app_lease_desk",
            shipped,
            EdgeKind::Ships,
            "oltpChanges",
        )
        .tables
        .extend(tables(&["leases", "landlords"]));
    graph.edge(
        "oltp:app_lease_desk.leases",
        "table:ws:oltp_lease_desk.leases__changes",
        EdgeKind::Ships,
        "oltpChanges",
    );
    graph.edge(
        "oltp:app_lease_desk.landlords",
        "table:ws:oltp_lease_desk.landlords__changes",
        EdgeKind::Ships,
        "oltpChanges",
    );
    graph.edge(
        "app:x",
        "oltp:app_lease_desk",
        EdgeKind::Writes,
        "migrations",
    );
    let org = OrgSync {
        enabled: true,
        mark: Some(mark(None, None)),
        holds: vec![("lease_desk".into(), hold(Some("leases"), "renamed column"))],
    };
    attach(&mut graph, &org, now());
    let state_of = |from: &str, kind: EdgeKind| {
        graph
            .edges
            .values()
            .find(|e| e.from == from && e.kind == kind)
            .expect("the edge")
            .sync
            .as_ref()
            .map(|s| s.state)
    };
    assert_eq!(
        state_of("oltp:app_lease_desk", EdgeKind::Ships),
        Some(SyncState::Held)
    );
    assert_eq!(
        state_of("oltp:app_lease_desk.leases", EdgeKind::Ships),
        Some(SyncState::Held)
    );
    assert_eq!(
        state_of("oltp:app_lease_desk.landlords", EdgeKind::Ships),
        Some(SyncState::Idle)
    );
    assert_eq!(state_of("app:x", EdgeKind::Writes), None);
}

/// An app node as the assembler draws it: its slug, and whose build it drew.
fn app(graph: &mut Graph, id: &str, slug: &str, environment: &str) {
    let meta = &mut graph.node(id, NodeKind::App, slug).meta;
    meta.insert("slug".into(), serde_json::json!(slug));
    meta.insert("environment".into(), serde_json::json!(environment));
}

/// An app never promoted is drawn from its staging build, but capture is
/// installed only by a production promote: its `ships` edge is `notLive`,
/// with none of the org's mark or holds, even with the flag off, a hold on
/// its writer, or another app's wait gone stale. A live app beside it reads
/// the org's mark as before.
#[test]
fn a_staging_only_app_ships_nothing_yet() {
    let mut graph = Graph::default();
    app(&mut graph, "app:draft", "draft-desk", "staging");
    app(&mut graph, "app:live", "live-desk", "production");
    let draft = ("oltp:app_draft_desk", "schema:ws:oltp_draft_desk");
    let live = ("oltp:app_live_desk", "schema:ws:oltp_live_desk");
    for (from, to) in [draft, live] {
        graph
            .edge(from, to, EdgeKind::Ships, "oltpChanges")
            .tables
            .extend(tables(&["leases"]));
    }
    for enabled in [true, false] {
        let org = OrgSync {
            enabled,
            mark: Some(mark(Some(900), Some(240))),
            holds: vec![("draft_desk".into(), hold(None, "no airhouse"))],
        };
        attach(&mut graph, &org, now());
        let sync_of = |(from, to): (&str, &str)| {
            graph.edges[&(from.to_string(), to.to_string(), EdgeKind::Ships)]
                .sync
                .clone()
                .expect("a ships edge has its sync")
        };
        assert_eq!(sync_of(draft), not_live(), "enabled: {enabled}");
        let want = if enabled {
            SyncState::Stale
        } else {
            SyncState::Off
        };
        assert_eq!(sync_of(live).state, want);
        assert_eq!(sync_of(live).interval_secs, Some(240));
    }
}

/// A fold of an unpromoted app's edge with a live one reads as the live
/// stream, mark fields and holds included; a fold of unpromoted apps alone
/// stays `notLive`.
#[test]
fn merging_lets_a_live_edge_speak_for_a_fold() {
    let org = OrgSync {
        enabled: true,
        mark: Some(mark(Some(30), Some(240))),
        holds: vec![("w".into(), hold(Some("t"), "renamed column"))],
    };
    let live = for_edge(&org, "w", &tables(&["t"]), now());
    assert_eq!(
        merge(Some(not_live()), Some(live.clone())),
        Some(live.clone())
    );
    assert_eq!(merge(Some(live.clone()), Some(not_live())), Some(live));
    assert_eq!(merge(Some(not_live()), Some(not_live())), Some(not_live()));
}

/// On the wire: camelCase fields and lowercase states.
#[test]
fn the_sync_serializes_as_the_page_reads_it() {
    let org = OrgSync {
        enabled: true,
        mark: Some(mark(Some(30), Some(240))),
        holds: vec![],
    };
    let json = serde_json::to_value(for_edge(&org, "w", &tables(&["t"]), now())).expect("json");
    assert_eq!(json["state"], "waiting");
    assert_eq!(json["intervalSecs"], 240);
    assert_eq!(json["failures"], 0);
    assert!(json["lastPassAt"].is_string() && json["pendingSince"].is_string());
    assert!(json["retryAfter"].is_null());
    assert_eq!(json["holds"], serde_json::json!([]));
    let draft = serde_json::to_value(not_live()).expect("json");
    assert_eq!(draft["state"], "notLive");
    assert!(draft["intervalSecs"].is_null() && draft["lastPassAt"].is_null());
}
