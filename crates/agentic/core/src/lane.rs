//! Lanes: named groups of run kinds, and how many runs of each may be in
//! flight at once.
//!
//! A lane groups kinds that need the same thing: the same memory shape, the
//! same capability (a sandbox, a working copy) or the same latency target.
//! Every kind is in exactly one lane, keyed on the run's
//! `agentic_runs.source_type`; a kind nobody placed, and a run with no kind,
//! is in [`DEFAULT_LANE`]. The design is
//! `internal-docs/airconductor-workloads.md` §1; this module is its
//! vocabulary and its one pure rule.
//!
//! **What is here.** [`LaneMap`], which the host builds once (a value, so the
//! kernel holds no table of every domain's kinds), and [`LaneRoom`]: given
//! what is in flight and an operator's limits, which pending runs a process
//! may take now ([`LaneRoom::admit`]).
//!
//! **A limit is fleet-wide.** "At most N runs of this lane in flight" counts
//! every node's runs, because what it protects is one shared thing: a sandbox
//! pool of twelve, a warehouse, a provider's rate limit. A per-process
//! capacity (`OXY_WORKER_LANES`, §1.1 of the design) is a different number
//! and is not built.
//!
//! **Selection is a filter, the lease is the limit.** [`LaneRoom::admit`]
//! works from a snapshot, so two processes ticking together can both admit the
//! run that takes the last place. That is deliberate: its job is to keep a
//! process from doing per-run work, every tick, for a backlog that cannot
//! start. The limit itself is held where the driver lease is taken, in one
//! transaction under the lane's lock (`agentic_pipeline`'s `lane_lease`).

use std::collections::{BTreeMap, HashMap};

use uuid::Uuid;

use crate::airconductor::StuckRun;
use crate::concurrency_group::GroupRoom;

/// The lane of every kind nobody placed, and of a run with no kind.
pub const DEFAULT_LANE: &str = "default";

/// Is `name` safe as a lane or kind name: lower-case snake case, at most 64
/// bytes? The names are written into SQL as literals
/// (`oxy_airconductor::crud::lanes::lane_sql`), so nothing else is accepted.
pub fn is_lane_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= 64
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Which lane each run kind is in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaneMap {
    /// kind → lane. A kind that is absent is in [`DEFAULT_LANE`].
    kinds: BTreeMap<String, String>,
}

impl LaneMap {
    /// A map from `(lane, kinds)` rows.
    ///
    /// # Panics
    ///
    /// When a name is not [`is_lane_name`], when a kind is listed twice, or
    /// when a row places kinds in [`DEFAULT_LANE`] (every unlisted kind is
    /// there already, so the row could only disagree with a later one). Each
    /// is a composition bug in a table written once, at boot.
    pub fn new(rows: &[(&str, &[&str])]) -> Self {
        let mut kinds = BTreeMap::new();
        for (lane, lane_kinds) in rows {
            assert!(is_lane_name(lane), "`{lane}` is not a lane name");
            assert!(
                *lane != DEFAULT_LANE,
                "kinds are in `{DEFAULT_LANE}` by not being listed"
            );
            for kind in *lane_kinds {
                assert!(is_lane_name(kind), "`{kind}` is not a kind name");
                let earlier = kinds.insert((*kind).to_string(), (*lane).to_string());
                assert!(earlier.is_none(), "kind `{kind}` is in two lanes");
            }
        }
        Self { kinds }
    }

    /// The lane of a run with this `source_type`.
    pub fn lane_of(&self, source_type: Option<&str>) -> &str {
        source_type
            .and_then(|kind| self.kinds.get(kind))
            .map_or(DEFAULT_LANE, String::as_str)
    }

    /// Every lane, [`DEFAULT_LANE`] included, in name order.
    pub fn lanes(&self) -> Vec<&str> {
        let mut lanes: Vec<&str> = self.kinds.values().map(String::as_str).collect();
        lanes.push(DEFAULT_LANE);
        lanes.sort_unstable();
        lanes.dedup();
        lanes
    }

    /// Is `lane` one of [`Self::lanes`]?
    pub fn has_lane(&self, lane: &str) -> bool {
        lane == DEFAULT_LANE || self.kinds.values().any(|l| l == lane)
    }

    /// The kinds placed in `lane`, in name order. Empty for [`DEFAULT_LANE`],
    /// whose kinds are every kind not listed anywhere.
    pub fn kinds_of(&self, lane: &str) -> Vec<&str> {
        self.kinds
            .iter()
            .filter(|(_, l)| l.as_str() == lane)
            .map(|(kind, _)| kind.as_str())
            .collect()
    }

    /// Every placed `(kind, lane)`, in kind order.
    pub fn placed(&self) -> impl Iterator<Item = (&str, &str)> + '_ {
        self.kinds.iter().map(|(k, l)| (k.as_str(), l.as_str()))
    }
}

/// An operator's limit on one lane. `None` is "no limit of this kind".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LaneLimit {
    /// At most this many runs of the lane in flight, fleet-wide. Zero closes
    /// the lane: nothing new starts, what is running finishes.
    pub max_in_flight: Option<u32>,
    /// At most this many of them from one workspace.
    pub max_in_flight_per_workspace: Option<u32>,
}

impl LaneLimit {
    /// Does this limit hold anything back?
    pub fn is_set(&self) -> bool {
        self.max_in_flight.is_some() || self.max_in_flight_per_workspace.is_some()
    }

    /// May one more run start, with `lane_in_flight` runs of the lane in
    /// flight and `workspace_in_flight` of them from the run's workspace?
    pub fn admits(&self, lane_in_flight: u32, workspace_in_flight: u32) -> bool {
        self.max_in_flight.is_none_or(|max| lane_in_flight < max)
            && self
                .max_in_flight_per_workspace
                .is_none_or(|max| workspace_in_flight < max)
    }
}

/// What is in flight in each limited lane, and what the limits leave.
///
/// A snapshot: built once per selection
/// (`oxy_airconductor::crud::lanes::lane_room`), spent by [`Self::admit`].
#[derive(Debug, Clone, Default)]
pub struct LaneRoom {
    /// Only lanes whose limit [`LaneLimit::is_set`].
    limits: HashMap<String, LaneLimit>,
    /// Runs in flight, by lane and workspace. Limited lanes only.
    in_flight: HashMap<(String, Uuid), u32>,
    /// What the selection's concurrency groups leave
    /// ([`crate::concurrency_group`]), applied before the lanes.
    groups: GroupRoom,
}

impl LaneRoom {
    /// No lane has a limit: every pending run is admitted, in the order given.
    pub fn unlimited() -> Self {
        Self::default()
    }

    /// The room `limits` leave, given `in_flight` rows of
    /// `(lane, workspace, runs)`. Limits that are not set, and counts for
    /// lanes without one, are dropped.
    pub fn new(
        limits: impl IntoIterator<Item = (String, LaneLimit)>,
        in_flight: impl IntoIterator<Item = (String, Uuid, u32)>,
    ) -> Self {
        let limits: HashMap<String, LaneLimit> =
            limits.into_iter().filter(|(_, l)| l.is_set()).collect();
        let in_flight = in_flight
            .into_iter()
            .filter(|(lane, _, _)| limits.contains_key(lane))
            .map(|(lane, workspace, runs)| ((lane, workspace), runs))
            .collect();
        Self {
            limits,
            in_flight,
            groups: GroupRoom::empty(),
        }
    }

    /// This room, with what the selection's concurrency groups leave.
    pub fn with_groups(mut self, groups: GroupRoom) -> Self {
        self.groups = groups;
        self
    }

    /// Does no lane have a limit? Groups do not count: a group holds its own
    /// runs back and orders nothing else.
    pub fn is_unlimited(&self) -> bool {
        self.limits.is_empty()
    }

    /// Runs this workspace has in flight across the limited lanes: what a
    /// loop that visits workspaces one at a time orders them by, fewest first.
    pub fn workspace_load(&self, workspace: Uuid) -> u32 {
        self.in_flight
            .iter()
            .filter(|((_, ws), _)| *ws == workspace)
            .map(|(_, runs)| *runs)
            .sum()
    }

    /// Split `pending` into `(take now, leave queued)`.
    ///
    /// A run in a lane with no limit is taken, in the order given. In a
    /// limited lane the next run taken is the oldest run of the workspace
    /// with the fewest runs in flight there, counting the ones just taken,
    /// until the lane or every waiting workspace is at its limit
    /// (`airconductor-workloads.md` §4.2, decision D4). So a workspace with
    /// work and nothing running goes first, one with a backlog cannot fill the
    /// lane while another waits, and within one workspace the order is first
    /// in, first out.
    ///
    /// Concurrency groups go first ([`GroupRoom::admit`]), so a run its
    /// group holds back never takes a lane's place from another run.
    ///
    /// The runs taken are counted as in flight afterwards, so a second call
    /// on the same room sees them.
    pub fn admit(
        &mut self,
        pending: Vec<StuckRun>,
        lanes: &LaneMap,
    ) -> (Vec<StuckRun>, Vec<StuckRun>) {
        let (pending, mut left) = self.groups.admit(pending);
        if self.is_unlimited() {
            return (pending, left);
        }
        let (taken, lane_left) = self.admit_lanes(pending, lanes);
        left.extend(lane_left);
        (taken, left)
    }

    fn admit_lanes(
        &mut self,
        pending: Vec<StuckRun>,
        lanes: &LaneMap,
    ) -> (Vec<StuckRun>, Vec<StuckRun>) {
        let mut taken = Vec::new();
        let mut waiting: BTreeMap<String, Vec<StuckRun>> = BTreeMap::new();
        for run in pending {
            let lane = lanes.lane_of(run.source_type.as_deref());
            if self.limits.contains_key(lane) {
                waiting.entry(lane.to_string()).or_default().push(run);
            } else {
                taken.push(run);
            }
        }
        let mut left = Vec::new();
        for (lane, runs) in waiting {
            let (lane_taken, lane_left) = self.admit_lane(&lane, runs);
            taken.extend(lane_taken);
            left.extend(lane_left);
        }
        (taken, left)
    }

    fn admit_lane(&mut self, lane: &str, runs: Vec<StuckRun>) -> (Vec<StuckRun>, Vec<StuckRun>) {
        let limit = self.limits.get(lane).copied().unwrap_or_default();
        let mut lane_total: u32 = self
            .in_flight
            .iter()
            .filter(|((l, _), _)| l == lane)
            .map(|(_, runs)| *runs)
            .sum();
        // Each workspace's runs, oldest last so `pop` takes the oldest.
        let mut by_workspace: BTreeMap<Uuid, Vec<StuckRun>> = BTreeMap::new();
        for run in runs {
            by_workspace.entry(run.workspace_id).or_default().push(run);
        }
        for queue in by_workspace.values_mut() {
            queue.sort_by_key(|r| r.unclaimed_secs);
        }
        let mut taken = Vec::new();
        loop {
            let next = by_workspace
                .iter()
                .filter_map(|(workspace, queue)| {
                    let oldest = queue.last()?;
                    let running = self.running(lane, *workspace);
                    limit.admits(lane_total, running).then_some((
                        running,
                        std::cmp::Reverse(oldest.unclaimed_secs),
                        *workspace,
                    ))
                })
                .min();
            let Some((_, _, workspace)) = next else { break };
            let Some(run) = by_workspace.get_mut(&workspace).and_then(Vec::pop) else {
                break;
            };
            *self
                .in_flight
                .entry((lane.to_string(), workspace))
                .or_default() += 1;
            lane_total += 1;
            taken.push(run);
        }
        let mut left: Vec<StuckRun> = by_workspace.into_values().flatten().collect();
        left.sort_by_key(|r| std::cmp::Reverse(r.unclaimed_secs));
        (taken, left)
    }

    fn running(&self, lane: &str, workspace: Uuid) -> u32 {
        self.in_flight
            .get(&(lane.to_string(), workspace))
            .copied()
            .unwrap_or(0)
    }
}

#[cfg(test)]
#[path = "lane_tests.rs"]
mod tests;
