//! How each `ships` edge is syncing: its org's production relay mark and the
//! holds on its writer, read from the platform database and never from the
//! store, so drawing the page never wakes a suspended compute.
//!
//! The mark is the org's (one relay per org and environment), so every
//! `ships` edge of an org shares its interval, last pass, wait and backoff.
//! The holds are the edge's own: its writer's whole-stream hold, and those on
//! the tables it carries. [`state`] reduces them to one word, and [`merge`]
//! folds two edges' sync into one, as [`super::shape`] folds edges.
//!
//! Only a production promote installs capture, so only an app whose drawn
//! build is production's ships anything. An app never promoted is drawn from
//! its staging build, and its `ships` edges say `notLive` with nothing of the
//! org's mark or holds, which are about other apps' rows.

use std::collections::{BTreeSet, HashSet};

use chrono::{DateTime, Utc};
use serde::Serialize;

use super::assemble::Graph;
use super::{EdgeKind, FlowEdge, NodeKind};
use oxy_custom_apps_data::oltp_changes::relay_marks::stale_bound;
use oxy_custom_apps_data::oltp_changes::status::{HoldStatus, MarkStatus};

/// One word for how an edge is syncing. For a live app, declared from best
/// to worst, so the worse of two is the greater: `off` > `held` > `failing` >
/// `stale` > `waiting` > `idle`. `notLive` is first: it says the edge's app
/// ships nothing yet, not how a stream is doing, so a fold with any live
/// edge shows that edge's state, and only a fold of unpromoted apps alone
/// shows `notLive`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncState {
    /// The app was never promoted: its build is staging's, capture is not
    /// installed, and nothing ships, whatever the flag says.
    #[serde(rename = "notLive")]
    NotLive,
    /// Nothing waiting.
    Idle,
    /// Changes waiting, inside the bound past which they read as stale.
    Waiting,
    /// Changes waiting past [`stale_bound`] of the org's interval.
    Stale,
    /// The last pass failed and the mark is backed off (`retry_after` ahead).
    Failing,
    /// The edge's writer, or one of its tables, is held.
    Held,
    /// `oltp_changes` is off for the org: nothing ships.
    Off,
}

/// A hold on what an edge carries.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct SyncHold {
    /// `None` for a hold on the writer's whole stream.
    pub table: Option<String>,
    pub reason: String,
    pub since: DateTime<Utc>,
}

/// How a `ships` edge is syncing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShipsSync {
    pub state: SyncState,
    /// The org's `min_interval_secs`; `None` for the relay's own cadence.
    pub interval_secs: Option<i32>,
    /// When the newest pass that left nothing waiting began.
    pub last_pass_at: Option<DateTime<Utc>>,
    /// Since when changes have waited; `None` when nothing waits.
    pub pending_since: Option<DateTime<Utc>>,
    /// Failed passes in a row.
    pub failures: i32,
    pub retry_after: Option<DateTime<Utc>>,
    /// The holds on this edge's writer and tables, in order.
    pub holds: Vec<SyncHold>,
}

/// What one read of the org gives every `ships` edge.
#[derive(Debug, Clone, Default)]
pub(crate) struct OrgSync {
    /// `oltp_changes` is on for the org.
    pub enabled: bool,
    /// The org's production mark, if it has one.
    pub mark: Option<MarkStatus>,
    /// Every production hold of the org, with its writer.
    pub holds: Vec<(String, HoldStatus)>,
}

/// The state of an edge: `off` without the flag, then `held` when any of
/// `holds` applies, then the mark's own: `failing` while backed off,
/// `stale` past the bound, `waiting` with anything pending, else `idle`.
pub(crate) fn state(
    enabled: bool,
    held: bool,
    mark: Option<&MarkStatus>,
    now: DateTime<Utc>,
) -> SyncState {
    if !enabled {
        return SyncState::Off;
    }
    if held {
        return SyncState::Held;
    }
    let Some(mark) = mark else {
        return SyncState::Idle;
    };
    if mark.failures > 0 && mark.retry_after.is_some_and(|at| at > now) {
        return SyncState::Failing;
    }
    let Some(since) = mark.pending_since else {
        return SyncState::Idle;
    };
    let interval = mark
        .min_interval_secs
        .and_then(|s| u64::try_from(s).ok())
        .map(std::time::Duration::from_secs);
    let waited = (now - since).to_std().unwrap_or_default();
    if waited > stale_bound(interval) {
        SyncState::Stale
    } else {
        SyncState::Waiting
    }
}

/// The sync of an edge whose app is not live: `notLive`, with no mark fields
/// and no holds, since the org's mark and holds are about live apps.
pub(crate) fn not_live() -> ShipsSync {
    ShipsSync {
        state: SyncState::NotLive,
        interval_secs: None,
        last_pass_at: None,
        pending_since: None,
        failures: 0,
        retry_after: None,
        holds: Vec::new(),
    }
}

/// The sync of an edge carrying `tables` of `writer`, a live app's.
pub(crate) fn for_edge(
    org: &OrgSync,
    writer: &str,
    tables: &BTreeSet<String>,
    now: DateTime<Utc>,
) -> ShipsSync {
    let holds: Vec<SyncHold> = org
        .holds
        .iter()
        .filter(|(w, hold)| w == writer && hold.table.as_ref().is_none_or(|t| tables.contains(t)))
        .map(|(_, hold)| SyncHold {
            table: hold.table.clone(),
            reason: hold.reason.clone(),
            since: hold.since,
        })
        .collect();
    let mark = org.mark.as_ref();
    ShipsSync {
        state: state(org.enabled, !holds.is_empty(), mark, now),
        interval_secs: mark.and_then(|m| m.min_interval_secs),
        last_pass_at: mark.and_then(|m| m.drain_started_at),
        pending_since: mark.and_then(|m| m.pending_since),
        failures: mark.map_or(0, |m| m.failures),
        retry_after: mark.and_then(|m| m.retry_after),
        holds,
    }
}

/// Two edges' sync folded into one: the worse state, the holds of both. The
/// mark's fields are the org's, so either live side's serve. A `notLive` side
/// gives way to a live one whole, mark fields included, so a fold of live
/// and unpromoted apps reads as the live stream.
pub(crate) fn merge(seen: Option<ShipsSync>, other: Option<ShipsSync>) -> Option<ShipsSync> {
    match (seen, other) {
        (Some(seen), Some(other)) if seen.state == SyncState::NotLive => Some(other),
        (Some(seen), Some(other)) if other.state == SyncState::NotLive => Some(seen),
        (Some(mut seen), Some(other)) => {
            seen.state = seen.state.max(other.state);
            let holds: BTreeSet<SyncHold> = seen.holds.drain(..).chain(other.holds).collect();
            seen.holds = holds.into_iter().collect();
            Some(seen)
        }
        (seen, other) => seen.or(other),
    }
}

/// The writer and tables a `ships` edge carries, from its `from` node:
/// `oltp:app_<writer>` with the tables in `tables`, or at table level
/// `oltp:app_<writer>.<table>`.
fn carried(edge: &FlowEdge) -> Option<(&str, BTreeSet<String>)> {
    let place = edge.from.strip_prefix("oltp:")?;
    let (schema, table) = match place.split_once('.') {
        Some((schema, table)) => (schema, BTreeSet::from([table.to_string()])),
        None => (place, edge.tables.clone()),
    };
    Some((schema.strip_prefix("app_")?, table))
}

/// The writers of the apps whose drawn build is production's, from the app
/// nodes the assembler made (`meta.slug`, and `meta.environment` from the
/// build it drew): only their capture is installed.
fn live_writers(graph: &Graph) -> HashSet<String> {
    graph
        .nodes
        .values()
        .filter(|n| n.kind == NodeKind::App)
        .filter(|n| n.meta.get("environment").and_then(|e| e.as_str()) == Some("production"))
        .filter_map(|n| n.meta.get("slug")?.as_str())
        .filter_map(oxy_oltp::schema::app_writer_name)
        .collect()
}

/// Give every `ships` edge of `graph` its sync, as of `now`: a live app's
/// from the org's mark and holds, an unpromoted app's `notLive`.
pub(crate) fn attach(graph: &mut Graph, org: &OrgSync, now: DateTime<Utc>) {
    let live = live_writers(graph);
    for edge in graph.edges.values_mut() {
        if edge.kind != EdgeKind::Ships {
            continue;
        }
        let sync = carried(edge).map(|(writer, tables)| {
            if live.contains(writer) {
                for_edge(org, writer, &tables, now)
            } else {
                not_live()
            }
        });
        if sync.is_some() {
            edge.sync = sync;
        }
    }
}

#[cfg(test)]
#[path = "sync_tests.rs"]
mod tests;
