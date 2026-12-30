//! `ctx.sleep(ms)`: a wait inside the run, with no JS engine in it.
//!
//! The isolate has no `setTimeout` (bare `deno_core`, no `deno_web`), so a
//! function that must wait — out a `Retry-After`, say — had no way to. This is
//! that way, under three rules:
//!
//! - **It never takes the run past its deadline.** A wait that would end
//!   later than [`SLEEP_MARGIN`] before the run's wall-clock deadline is
//!   **refused** (the op throws) rather than shortened. A shortened wait
//!   returns early without saying so, and the caller's next request then goes
//!   out before the server said it may — the very thing the wait was for. A
//!   refusal says so, and the caller decides (the SDK's sources check
//!   `timeLeft` first and throw a retryable error instead).
//! - **One call waits at most the function's timeout**, and the argument must
//!   be a JSON number, 0 or more: NaN and ±Infinity cross as `null`, so they
//!   are refused here as well as by the bootstrap wrapper. The wrapper is not
//!   the only caller: the artifact shares a global with it and can reach
//!   `Deno.core.ops` directly.
//! - **A cancelled or stopped run ends a pending sleep promptly.**
//!   `terminate_execution` cannot interrupt an awaited op — there is no
//!   running JavaScript to throw into — so the wait itself watches the run's
//!   `cancelled` flag, in slices of [`CANCEL_POLL`]. That flag is the one the
//!   broker sets when it stops a run in this process, and the one a sandbox
//!   child sets on a `Terminate` frame, so one mechanism covers both.
//!
//! **Cost.** The wait runs on the isolate thread's own runtime, not as a host
//! call, so it is not in the call trace or recent ops, and needs no manifest
//! capability (it reaches nothing outside the isolate). A sleeping thread is
//! parked, so the time does not count toward the CPU-time limit
//! (`cpu_time`); it does count toward the wall-clock timeout, and the run
//! keeps its thread, its heap and its org's admission permit meanwhile.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::time::Instant;

use super::ops::OpError;

/// Kept back from the deadline: a sleep must end at least this long before
/// it. This isolate's clock starts when the invocation is bound; the
/// broker's starts about then in this process, and a little earlier for a
/// sandbox child (once the frames are queued), so the isolate's deadline can
/// be late by that gap. The margin covers it and leaves the function time to
/// answer.
pub(super) const SLEEP_MARGIN: Duration = Duration::from_millis(250);

/// How often a pending sleep checks whether the run was stopped.
pub(super) const CANCEL_POLL: Duration = Duration::from_millis(20);

/// The run's wall-clock limit as the isolate knows it: the function's
/// timeout, and the moment it runs out.
#[derive(Clone, Copy, Debug)]
pub(super) struct RunDeadline {
    pub timeout: Duration,
    pub at: Instant,
}

impl RunDeadline {
    /// A deadline `timeout` from now.
    pub(super) fn starting_now(timeout: Duration) -> Self {
        Self {
            timeout,
            at: Instant::now() + timeout,
        }
    }
}

/// How long `ms_json` asks to wait, or why it may not, with `now` the moment
/// of the call. Pure, so every rule is tested without an isolate.
pub(super) fn sleep_plan(
    ms_json: &str,
    deadline: &RunDeadline,
    now: Instant,
) -> Result<Duration, OpError> {
    let ms = serde_json::from_str::<serde_json::Value>(ms_json)
        .ok()
        .and_then(|v| v.as_f64())
        .filter(|ms| ms.is_finite() && *ms >= 0.0)
        .ok_or_else(|| {
            OpError(format!(
                "ctx.sleep: ms must be a finite number of milliseconds, 0 or more (got {ms_json})"
            ))
        })?;
    let timeout_ms = deadline.timeout.as_millis();
    // Compared as numbers before any `Duration` is made: a huge `ms` would
    // overflow `Duration::from_secs_f64`.
    if ms > timeout_ms as f64 {
        return Err(OpError(format!(
            "ctx.sleep: {ms} ms is longer than the function's timeout of {timeout_ms} ms"
        )));
    }
    let wait = Duration::from_secs_f64(ms / 1000.0);
    let left = deadline.at.saturating_duration_since(now);
    if wait + SLEEP_MARGIN > left {
        return Err(OpError(format!(
            "ctx.sleep: {ms} ms would end past the run's deadline ({} ms left, {} ms kept back)",
            left.as_millis(),
            SLEEP_MARGIN.as_millis()
        )));
    }
    Ok(wait)
}

/// Wait `wait`, or until `cancelled` is set, whichever is first. Checks the
/// flag before the first slice, so a sleep on a stopped run never starts.
pub(super) async fn sleep(wait: Duration, cancelled: &AtomicBool) -> Result<(), OpError> {
    let until = Instant::now() + wait;
    loop {
        if cancelled.load(Ordering::Relaxed) {
            return Err(OpError("function was cancelled".to_string()));
        }
        let now = Instant::now();
        if now >= until {
            return Ok(());
        }
        tokio::time::sleep_until(until.min(now + CANCEL_POLL)).await;
    }
}

#[cfg(test)]
#[path = "sleep_tests.rs"]
mod tests;
