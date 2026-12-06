//! What keeps a result that raced a write out of the cache (rule 12), and
//! what lets one caller run while the others of its key wait.
//!
//! **Generations.** Every invalidation this process applies gets the next
//! generation, and the relations it moved are logged under it, by project.
//! A run starts with a [`Snapshot`] of the generation it began under; its
//! result is stored only if no generation since moved a relation its read set
//! overlaps. That closes the window a plain "drop on invalidate" leaves open:
//! a write that lands while the run is still reading invalidates nothing yet
//! stored, and the run's result, read before the write, would otherwise be
//! stored after it and served until the next write.
//!
//! The log is bounded ([`MAX_LOGGED`]). A snapshot older than the oldest
//! generation still logged is refused outright: a store that cannot prove it
//! did not race is not made. [`Generations::reset`] starts a new epoch, which
//! refuses every snapshot taken before it.
//!
//! **In flight.** The leader of a key holds a [`Leading`] marker; a follower
//! takes a [`Follow`] receiver and wakes when the leader's guard is dropped,
//! whether it stored a result or not.
//!
//! Plain data, no globals: [`super::local`] holds the process's.

use std::collections::{HashMap, VecDeque};

use oxy_shared::read_plane::{
    INVALIDATION_VERSION, Invalidation, Plane, ReadSet, RelationKey, Scope,
};
use tokio::sync::watch;
use uuid::Uuid;

use super::key::FnCacheKey;

/// Generations logged before the oldest is forgotten. A run whose snapshot
/// is older than every logged generation cannot store.
pub(super) const MAX_LOGGED: usize = 4096;

/// Where a run started: the epoch and the newest generation then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    epoch: u64,
    generation: u64,
}

/// What one generation moved.
#[derive(Clone, Debug)]
enum Moved {
    /// Every relation of the project.
    All,
    /// Every lake relation of the project.
    Lake,
    /// These relations, wildcards included.
    Relations(Vec<RelationKey>),
}

impl Moved {
    fn of(i: &Invalidation) -> Self {
        if i.v != INVALIDATION_VERSION {
            return Self::All;
        }
        match &i.scope {
            Scope::Project => Self::All,
            Scope::Relations(written) => Self::Relations(written.clone()),
            Scope::Lake {
                changed: Some(written),
                ..
            } => Self::Relations(written.clone()),
            Scope::Lake { changed: None, .. } => Self::Lake,
        }
    }

    fn touches(&self, read_set: &ReadSet) -> bool {
        match self {
            Moved::All => true,
            Moved::Lake => read_set.relations.iter().any(|r| r.plane == Plane::Lake),
            Moved::Relations(written) => written
                .iter()
                .any(|w| read_set.relations.iter().any(|r| r.overlaps(w))),
        }
    }
}

/// The generation counter and what each recent generation moved.
#[derive(Debug, Default)]
pub(super) struct Generations {
    epoch: u64,
    generation: u64,
    /// The newest generation no longer logged: a snapshot at or before it
    /// cannot be checked.
    floor: u64,
    log: VecDeque<(u64, Uuid, Moved)>,
}

impl Generations {
    pub(super) fn snapshot(&self) -> Snapshot {
        Snapshot {
            epoch: self.epoch,
            generation: self.generation,
        }
    }

    /// Log `i` under the next generation.
    pub(super) fn record(&mut self, i: &Invalidation) {
        self.generation += 1;
        self.log
            .push_back((self.generation, i.project_id, Moved::of(i)));
        while self.log.len() > MAX_LOGGED {
            if let Some((forgotten, _, _)) = self.log.pop_front() {
                self.floor = forgotten;
            }
        }
    }

    /// Every snapshot taken before this is refused.
    pub(super) fn reset(&mut self) {
        self.epoch += 1;
        self.floor = self.generation;
        self.log.clear();
    }

    /// Whether a result of `project` that read `read_set`, begun at `since`,
    /// may have raced a write: a relation it read moved after `since`, or
    /// that cannot be ruled out.
    pub(super) fn moved_since(&self, project: Uuid, since: Snapshot, read_set: &ReadSet) -> bool {
        if since.epoch != self.epoch || since.generation < self.floor {
            return true;
        }
        self.log
            .iter()
            .rev()
            .take_while(|(generation, _, _)| *generation > since.generation)
            .any(|(_, moved_project, moved)| *moved_project == project && moved.touches(read_set))
    }
}

/// The marker a leader holds: dropping the sender wakes every follower.
#[derive(Debug)]
pub(super) struct Leading {
    pub(super) id: u64,
    /// Never sent on: held only to be dropped.
    _done: watch::Sender<()>,
}

/// What a follower waits on.
pub(super) type Follow = watch::Receiver<()>;

/// The leaders in flight, by key.
#[derive(Debug, Default)]
pub(super) struct InFlight {
    next_id: u64,
    leaders: HashMap<FnCacheKey, (u64, Follow)>,
}

impl InFlight {
    /// The receiver to wait on when `key` has a leader; otherwise this caller
    /// becomes it.
    pub(super) fn follow_or_lead(&mut self, key: &FnCacheKey) -> Result<Follow, Leading> {
        if let Some((_, follow)) = self.leaders.get(key) {
            return Ok(follow.clone());
        }
        self.next_id += 1;
        let (done, follow) = watch::channel(());
        self.leaders.insert(key.clone(), (self.next_id, follow));
        Err(Leading {
            id: self.next_id,
            _done: done,
        })
    }

    /// The leader `id` of `key` is done; a newer leader is left alone.
    pub(super) fn finish(&mut self, key: &FnCacheKey, id: u64) {
        if self
            .leaders
            .get(key)
            .is_some_and(|(leader, _)| *leader == id)
        {
            self.leaders.remove(key);
        }
    }

    pub(super) fn clear(&mut self) {
        self.leaders.clear();
    }
}

/// Wait until the leader `follow` names drops its guard.
pub(super) async fn leader_done(mut follow: Follow) {
    // The leader never sends: `changed` returns only when its sender drops.
    while follow.changed().await.is_ok() {}
}

#[cfg(test)]
#[path = "flight_tests.rs"]
mod tests;
