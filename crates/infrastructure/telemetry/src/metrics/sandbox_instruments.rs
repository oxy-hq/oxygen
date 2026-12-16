//! The Oxy Function sandbox's instruments
//! (`internal-docs/custom-app-function-sandbox.md` §5 and §6): what became of
//! each child the parent tried to start, the runs that fell back to an
//! isolate thread, the children that crashed or broke the protocol, and what
//! OS sandbox each child reported it applied.
//!
//! Beside [`super::instruments`] rather than in it, like the read plane's, so
//! the sandbox's instruments read as one set. Recorded only through the
//! `sandbox_*` functions in [`super::record`]. No org or app label: these are
//! host-health facts, and the run's own row and log line carry the app. The
//! live children are counted in `oxy.custom_app.isolates.live`, the gauge KEDA
//! scales serve on, as an isolate thread is.

use opentelemetry::metrics::{Counter, Meter};

use super::instruments::counter;

/// The sandbox's synchronous instruments.
pub struct SandboxInstruments {
    /// `oxy.custom_app.sandbox.spawns` — children the parent tried to start,
    /// by `oxy.result` (`ok`, `failed`, `warm` for one taken from the pool).
    pub spawns: Counter<u64>,
    /// `oxy.custom_app.sandbox.fallbacks` — sandboxed runs that ran on an
    /// isolate thread instead, because no child could be started, by
    /// `oxy.reason` (`capacity`, `error`). Zero once fail-closed is on.
    pub fallbacks: Counter<u64>,
    /// `oxy.custom_app.sandbox.crashes` — children that died without
    /// reporting, by `oxy.signal` (the signal's name, or `exit` for an exit
    /// with no result). Any crash may be an escape attempt: alert on it.
    pub crashes: Counter<u64>,
    /// `oxy.custom_app.sandbox.protocol_violations` — children ended for
    /// breaking the protocol. A correct child never does: alert on it.
    pub protocol_violations: Counter<u64>,
    /// `oxy.custom_app.sandbox.children` — what each child reported it
    /// applied to itself in `Hello`, by `oxy.seccomp` (`on`, `off`) and
    /// `oxy.landlock` (the ABI, or `off`).
    pub children: Counter<u64>,
}

impl SandboxInstruments {
    pub(super) fn new(meter: &Meter) -> Self {
        Self {
            spawns: counter(
                meter,
                "oxy.custom_app.sandbox.spawns",
                "Oxy Function sandbox children the parent tried to start, by result (ok, \
                 failed, warm).",
                "{child}",
            ),
            fallbacks: counter(
                meter,
                "oxy.custom_app.sandbox.fallbacks",
                "Sandboxed Oxy Function runs that ran on an isolate thread because no child \
                 could be started, by reason (capacity, error).",
                "{run}",
            ),
            crashes: counter(
                meter,
                "oxy.custom_app.sandbox.crashes",
                "Oxy Function sandbox children that died without reporting a result, by \
                 signal. Any crash may be an escape attempt.",
                "{child}",
            ),
            protocol_violations: counter(
                meter,
                "oxy.custom_app.sandbox.protocol_violations",
                "Oxy Function sandbox children ended for breaking the protocol. A correct \
                 child never does.",
                "{child}",
            ),
            children: counter(
                meter,
                "oxy.custom_app.sandbox.children",
                "Oxy Function sandbox children by the OS sandbox each reported it applied: \
                 seccomp (on, off) and the Landlock ABI (or off).",
                "{child}",
            ),
        }
    }
}
