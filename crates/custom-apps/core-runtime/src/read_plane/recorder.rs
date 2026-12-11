//! The read set one run builds ([`ReadRecorder`]): what a `readOnly`
//! function's run read, noted by the broker for each op's class and the
//! isolate's own clock and random use, and by the host for each read's
//! relations (`host/read_record` in the function host, which vets a read).

use std::sync::{Mutex, PoisonError};

use oxy_shared::read_plane::{ReadSet, Uncacheable};

use super::class::ReadClass;
use crate::function_ctx::ReadFlags;

/// The longest a result that read the clock is kept (decision E2).
pub const CLOCK_TTL_SECS: u32 = 60;

/// The most relations one result may depend on.
pub const MAX_RELATIONS: usize = 128;

/// How a refusal by the read-only gate starts (`runtime::read_only`).
pub const READ_ONLY_FUNCTION: &str = "ReadOnlyFunction";

/// The read set one run builds. Shared by every host call of the run, which
/// arrive concurrently; each holds the lock for one assignment and never
/// across an await. When several reasons apply, the first in
/// [`Uncacheable`]'s order is kept, so the reason does not depend on which
/// call finished first.
#[derive(Debug, Default)]
pub struct ReadRecorder {
    set: Mutex<ReadSet>,
}

impl ReadRecorder {
    fn with<R>(&self, f: impl FnOnce(&mut ReadSet) -> R) -> R {
        let mut set = self.set.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut *set)
    }

    /// The result may not be cached, for `reason`.
    pub fn mark(&self, reason: Uncacheable) {
        self.with(|set| mark(set, reason));
    }

    /// The result may be kept for at most `secs`.
    pub fn cap(&self, secs: u32) {
        self.with(|set| cap(set, secs));
    }

    /// An op of class `class` ran: a bounded read caps the age, an
    /// uncacheable one marks the result. A tracked read is recorded by its
    /// hook; a side effect never reaches here (the broker refused it).
    pub fn note_class(&self, class: ReadClass) {
        match class {
            ReadClass::Bounded(secs) => self.cap(secs),
            ReadClass::Uncacheable(reason) => self.mark(reason),
            ReadClass::Read | ReadClass::SideEffect => {}
        }
    }

    /// What the isolate's own code read (rule 7): the clock caps the age at
    /// [`CLOCK_TTL_SECS`], a random number makes the result uncacheable.
    pub fn note_isolate(&self, flags: ReadFlags) {
        if flags.clock {
            self.cap(CLOCK_TTL_SECS);
        }
        if flags.random {
            self.mark(Uncacheable::Random);
        }
    }

    /// Add one statement's read set. Past [`MAX_RELATIONS`] relations the
    /// result is `too_many_deps` and no more are kept.
    pub fn merge(&self, read: ReadSet) {
        self.with(|set| {
            if let Some(secs) = read.ttl_cap_secs {
                cap(set, secs);
            }
            if let Some(reason) = read.uncacheable {
                mark(set, reason);
            }
            for key in read.relations {
                if set.relations.len() >= MAX_RELATIONS && !set.relations.contains(&key) {
                    mark(set, Uncacheable::TooManyDeps);
                    break;
                }
                set.relations.insert(key);
            }
        });
    }

    /// The finished read set. A run that did not end in a 2xx success is
    /// `non_success`.
    pub fn finish(&self, succeeded: bool) -> ReadSet {
        let mut set = self.with(|set| set.clone());
        if !succeeded {
            mark(&mut set, Uncacheable::NonSuccess);
        }
        set
    }
}

/// Mark `set` uncacheable for `reason`, keeping the first reason in
/// [`Uncacheable`]'s order.
pub fn mark(set: &mut ReadSet, reason: Uncacheable) {
    set.uncacheable = Some(set.uncacheable.map_or(reason, |r| r.min(reason)));
}

/// Cap `set`'s age at `secs`, keeping the lowest cap.
pub fn cap(set: &mut ReadSet, secs: u32) {
    set.ttl_cap_secs = Some(set.ttl_cap_secs.map_or(secs, |c| c.min(secs)));
}
