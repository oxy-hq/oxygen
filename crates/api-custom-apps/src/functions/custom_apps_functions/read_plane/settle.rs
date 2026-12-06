//! When a build's results may first be kept. The fan-out announces a write
//! only for a project whose production or staging build declares a
//! `readOnly` function, and each process reads that gate at most once a
//! second (`oxy_custom_apps::planes::read_plane_notify`). So for up to its
//! [`GATE_SETTLE`] after a project's first `readOnly` function goes live, a
//! write to what it read may go unannounced, and a result kept from a run in
//! that window could outlive the data it shows.
//!
//! This process cannot see when a build went live, only when it first looked
//! a call to it up, which is never earlier. So a run may store only once its
//! build has been known here for [`GATE_SETTLE`]: every write after such a
//! run began is announced. Every new build waits, not only a project's first
//! with a `readOnly` function: the cost is one window of misses per build
//! per process.
//!
//! The gate also announces only for an org whose `fn_read_plane` is on, and
//! each process takes a change of the flag within a flag refresh. So a run
//! may store only once the flag's last change here is a refresh and
//! [`GATE_SETTLE`] old ([`flag_settled`]).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use oxy_custom_apps::planes::read_plane_notify::GATE_SETTLE;
use uuid::Uuid;

/// Builds remembered before the settled ones are forgotten. A forgotten build
/// seen again waits one more window, which is safe.
const MAX_BUILDS: usize = 4096;

/// When each build was first looked up here.
#[derive(Default)]
pub(super) struct Settling {
    first_seen: HashMap<Uuid, Instant>,
}

impl Settling {
    /// Whether a run of `build` that begins at `now` may store its result,
    /// noting the build as seen.
    pub(super) fn settled(&mut self, build: Uuid, now: Instant) -> bool {
        if let Some(seen) = self.first_seen.get(&build) {
            return now.saturating_duration_since(*seen) >= GATE_SETTLE;
        }
        if self.first_seen.len() >= MAX_BUILDS {
            self.first_seen
                .retain(|_, seen| now.saturating_duration_since(*seen) < GATE_SETTLE);
        }
        self.first_seen.insert(build, now);
        false
    }
}

/// Whether the flag's last change in this process, at `changed`, is a flag
/// `refresh` and [`GATE_SETTLE`] behind `now`. `None`: the flags are not
/// loaded yet.
pub(super) fn flag_settled(changed: Option<Instant>, now: Instant, refresh: Duration) -> bool {
    changed.is_some_and(|at| now.saturating_duration_since(at) >= refresh + GATE_SETTLE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flag_change_settles_one_refresh_and_gate_window_later() {
        let refresh = Duration::from_secs(15);
        let t0 = Instant::now();
        assert!(
            !flag_settled(None, t0 + refresh * 10, refresh),
            "not loaded"
        );
        assert!(!flag_settled(Some(t0), t0, refresh));
        let settled = t0 + refresh + GATE_SETTLE;
        assert!(!flag_settled(
            Some(t0),
            settled - Duration::from_millis(1),
            refresh
        ));
        assert!(flag_settled(Some(t0), settled, refresh));
    }

    #[test]
    fn a_build_settles_one_gate_window_after_it_is_first_seen() {
        let mut settling = Settling::default();
        let (build, other) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let t0 = Instant::now();
        assert!(!settling.settled(build, t0), "first sight");
        assert!(!settling.settled(build, t0 + GATE_SETTLE - Duration::from_millis(1)));
        assert!(settling.settled(build, t0 + GATE_SETTLE));
        assert!(
            !settling.settled(other, t0 + GATE_SETTLE),
            "another build waits its own window"
        );
        assert!(settling.settled(build, t0 + GATE_SETTLE * 10));
    }

    #[test]
    fn past_the_limit_settled_builds_are_forgotten_and_wait_again() {
        let mut settling = Settling::default();
        let t0 = Instant::now();
        for i in 0..MAX_BUILDS {
            settling.settled(Uuid::from_u128(i as u128), t0);
        }
        let later = t0 + GATE_SETTLE;
        let newest = Uuid::from_u128(u128::MAX);
        assert!(!settling.settled(newest, later));
        assert_eq!(settling.first_seen.len(), 1, "only the newest is kept");
        assert!(
            !settling.settled(Uuid::from_u128(0), later),
            "a forgotten build is seen anew"
        );
    }
}
