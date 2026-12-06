//! The Airhouse plane's checks: where its overlay modes may run, and how old
//! a `snapshot` pin may be
//! (`internal-docs/2026-11-02-custom-app-branches-design.md` §5.4).
//!
//! `branch` and `snapshot` copy production rows into the environment's
//! sibling, so they fall under the 30-day commitment on copies (§4): only a
//! sandbox, which the maintenance loop tears down 30 days past its fork point,
//! may run them. Staging is never torn down, so it keeps `write-only`.
//!
//! How long a pin stays readable is the caller's to say: the window is read
//! from the environment by `oxy_custom_apps::planes::airhouse::snapshot_window`,
//! and handed to [`pin_refusal`] and to `PlaneSpec::validate`, so this module
//! reads nothing.

use crate::custom_app_environment::AppEnvironment;
use chrono::{DateTime, Duration, Utc};

use super::AirhouseMode;

/// Why a `snapshot` read pinned at `pin` cannot run at `now`, or `None` when
/// it can. A pin in the future is refused too: DuckLake refuses to read one.
pub fn pin_refusal(pin: DateTime<Utc>, now: DateTime<Utc>, window: Duration) -> Option<String> {
    if pin > now {
        return Some(format!("the Airhouse snapshot pin {pin} is in the future"));
    }
    (now - pin > window).then(|| {
        format!(
            "the Airhouse snapshot pin {pin} is older than {} hours, and Airhouse may already \
             have expired that snapshot",
            window.num_hours()
        )
    })
}

/// The airhouse arm of `PlaneSpec::validate`: the overlay modes on a sandbox
/// only, and a `snapshot` sandbox's fork point within `window`, since its
/// first read pins there.
pub(super) fn check(
    mode: AirhouseMode,
    environment: &AppEnvironment,
    fork_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
    window: Duration,
) -> Result<(), String> {
    if mode == AirhouseMode::WriteOnly {
        return Ok(());
    }
    if !matches!(environment, AppEnvironment::Dev { .. }) {
        return Err(format!(
            "airhouse={} is for sandboxes only: it copies production rows, which may be kept \
             at most 30 days, and {environment} is never torn down. Keep airhouse=write-only \
             here, or run the overlay in a dev-<handle> sandbox",
            mode.as_str()
        ));
    }
    match (mode, fork_at) {
        (AirhouseMode::Snapshot, Some(at)) => match pin_refusal(at, now, window) {
            Some(why) => Err(format!(
                "airhouse=snapshot reads production at the fork point {at}: {why}. Cut the \
                 sandbox with --at within the last {} hours, or without --at to pin now",
                window.num_hours()
            )),
            None => Ok(()),
        },
        _ => Ok(()),
    }
}

#[cfg(test)]
#[path = "airhouse_tests.rs"]
mod tests;
