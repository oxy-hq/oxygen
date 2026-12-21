//! Concurrency groups: at most N queued runs of one named group leased at
//! once.
//!
//! A custom app's function names a group in its manifest
//! (`"concurrency": { "group": "model", "max": 3 }`), and every queued run of
//! the functions in that group, in one app environment, shares its places
//! (`internal-docs/2026-12-21-app-task-groups-design.md` §3.1). The run row
//! carries the group: `agentic_runs.concurrency_key` names it
//! (`<app_id>/<environment>/<group>`) and `agentic_runs.concurrency_max` is the
//! `max` of the build that queued it, so neither the selection nor the lease
//! reads a manifest. A run whose two columns are not both set is in no group.
//!
//! **Selection is a filter, the lease is the limit**, as for lanes
//! ([`crate::lane`]). [`GroupRoom::admit`] drops, from a snapshot, the runs
//! whose group is full, so a full group's backlog costs a tick no per-run
//! work and takes no lane places. The limit itself is held at the lease, in
//! one transaction under the group's advisory lock (`agentic_pipeline`'s
//! `lane_lease`).
//!
//! **A run waits for its own time.** A run whose queued work is not claimable
//! yet (`available_at` in the future: a delayed task) is not admitted to a
//! group. Leased, it would hold one of the group's places for its whole
//! delay, so a `max: 1` group would stand still behind a task delayed by a
//! day.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::airconductor::StuckRun;

/// The fewest places a group has, and the most a manifest may give it. The
/// upper bound is the live-task cap (`MAX_LIVE_TASKS`) of one app
/// environment: a larger group could never be filled by tasks.
pub const MIN_GROUP_MAX: u32 = 1;
pub const MAX_GROUP_MAX: u32 = 16;

/// The group a run is in, from its row.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConcurrencyGroup {
    /// `agentic_runs.concurrency_key`.
    pub key: String,
    /// `agentic_runs.concurrency_max`: how many of the group's runs may be
    /// leased at once, as the run's own build said.
    pub max: u32,
}

impl ConcurrencyGroup {
    /// The group of a run with these two columns, or `None` when either is
    /// NULL: a NULL column is no group, so a row written by a build that does
    /// not know groups leases as it always did.
    ///
    /// A `max` below [`MIN_GROUP_MAX`] is read as one. Writers refuse it, so
    /// only a hand-edited row has one, and a group that never admits anything
    /// would hold its runs queued forever without saying why.
    pub fn from_columns(key: Option<String>, max: Option<i32>) -> Option<Self> {
        let key = key.filter(|k| !k.is_empty())?;
        let max = u32::try_from(max?).unwrap_or(0).max(MIN_GROUP_MAX);
        Some(Self { key, max })
    }

    /// May one more run of the group be leased, with `in_flight` already
    /// leased?
    pub fn admits(&self, in_flight: u32) -> bool {
        in_flight < self.max
    }
}

/// The longest group name a manifest may give.
pub const MAX_GROUP_NAME_LEN: usize = 64;

/// Is `name` a group name a manifest may give: 1 to [`MAX_GROUP_NAME_LEN`]
/// characters of lower-case letters, digits, `-` and `_`, starting with a
/// letter or a digit. The name ends a key (`<app_id>/<environment>/<group>`),
/// so a `/` in it could make two groups one.
pub fn is_group_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= MAX_GROUP_NAME_LEN
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// A function's manifest `concurrency` block: `{ "group": "model", "max": 3 }`.
/// Stamped on a cron schedule row's `variables` as written, so its fire needs
/// no manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupSpec {
    pub group: String,
    pub max: u32,
}

impl GroupSpec {
    /// The block, if it is one publish accepts: a group name
    /// ([`is_group_name`]) and a `max` from [`MIN_GROUP_MAX`] to
    /// [`MAX_GROUP_MAX`]. Anything else is no group, so a value a build
    /// stored before publish checked it never caps a run on a guess.
    pub fn checked(self) -> Option<Self> {
        (is_group_name(&self.group) && (MIN_GROUP_MAX..=MAX_GROUP_MAX).contains(&self.max))
            .then_some(self)
    }
}

impl ConcurrencyGroup {
    /// The group `spec` names, for a run in app environment `app_scope`
    /// (`agentic_runs.app_scope`, which `agentic_runtime::app_hold::app_scope`
    /// writes and alone formats): the key is `<app_scope>/<group>`. A group is
    /// per app environment, so a sandbox's runs never take production's
    /// places.
    pub fn in_scope(app_scope: &str, spec: &GroupSpec) -> Self {
        Self {
            key: format!("{app_scope}/{}", spec.group),
            max: spec.max,
        }
    }
}

/// What is in flight in each group a selection's runs are in.
///
/// A snapshot: built once per selection
/// (`oxy_airconductor::crud::groups::group_room`), spent by
/// [`Self::admit`].
#[derive(Debug, Clone)]
pub struct GroupRoom {
    /// Leased runs by group key. `None` when the counts could not be read:
    /// every run in a group is then held for the next tick, since its group is
    /// known and its room is not.
    in_flight: Option<HashMap<String, u32>>,
}

impl Default for GroupRoom {
    /// [`Self::empty`]: a room nobody read holds nothing back.
    fn default() -> Self {
        Self::empty()
    }
}

impl GroupRoom {
    /// No run of the selection is in a group, or every group is empty.
    pub fn empty() -> Self {
        Self {
            in_flight: Some(HashMap::new()),
        }
    }

    /// The counts could not be read: hold every run that is in a group.
    pub fn unreadable() -> Self {
        Self { in_flight: None }
    }

    /// The room left given `(key, leased runs)` rows.
    pub fn new(in_flight: impl IntoIterator<Item = (String, u32)>) -> Self {
        Self {
            in_flight: Some(in_flight.into_iter().collect()),
        }
    }

    /// The distinct group keys of `pending`: what [`Self::new`]'s rows must
    /// cover. Empty when no run is in a group, which is when nothing need be
    /// read.
    pub fn keys_of(pending: &[StuckRun]) -> Vec<String> {
        let keys: HashSet<&str> = pending
            .iter()
            .filter_map(|r| r.concurrency.as_ref().map(|g| g.key.as_str()))
            .collect();
        let mut keys: Vec<String> = keys.into_iter().map(str::to_string).collect();
        keys.sort_unstable();
        keys
    }

    /// Split `pending` into `(take now, leave queued)`.
    ///
    /// A run in no group is taken. A run in a group is taken while the group
    /// has a place, oldest `available_at` first, and only once its queued
    /// work is due. The runs taken keep the order they were given in, and are
    /// counted as in flight afterwards, so a second call on the same room sees
    /// them.
    pub fn admit(&mut self, pending: Vec<StuckRun>) -> (Vec<StuckRun>, Vec<StuckRun>) {
        if pending.iter().all(|r| r.concurrency.is_none()) {
            return (pending, Vec::new());
        }
        let admitted = self.choose(&pending);
        let (taken, left) = pending
            .into_iter()
            .partition(|r| r.concurrency.is_none() || admitted.contains(r.run_id.as_str()));
        (taken, left)
    }

    /// The ids of the grouped runs of `pending` that take a place.
    fn choose(&mut self, pending: &[StuckRun]) -> HashSet<String> {
        let Some(in_flight) = self.in_flight.as_mut() else {
            return HashSet::new();
        };
        let mut due: Vec<(&ConcurrencyGroup, &StuckRun)> = pending
            .iter()
            .filter(|r| r.available_for_secs >= 0)
            .filter_map(|r| r.concurrency.as_ref().map(|g| (g, r)))
            .collect();
        // Oldest `available_at` first; the run id breaks a tie, so two
        // processes reading one snapshot pick the same run.
        due.sort_by(|(_, a), (_, b)| {
            b.available_for_secs
                .cmp(&a.available_for_secs)
                .then_with(|| a.run_id.cmp(&b.run_id))
        });
        let mut admitted = HashSet::new();
        for (group, run) in due {
            let running = in_flight.entry(group.key.clone()).or_default();
            if group.admits(*running) {
                *running += 1;
                admitted.insert(run.run_id.clone());
            }
        }
        admitted
    }
}

#[cfg(test)]
#[path = "concurrency_group_tests.rs"]
mod tests;
