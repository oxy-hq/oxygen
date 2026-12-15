//! A function's CPU-time limit: how much processor time one invocation may
//! use, apart from its wall-clock timeout.
//!
//! The wall-clock timeout (up to 300 s) bounds how long a caller waits, and a
//! function awaiting a slow warehouse query or `ctx.fetch` spends that time
//! idle. A function that spins spends it on a core of the `serve` process that
//! also answers every other app and product route. This limit stops the second
//! without touching the first: only time the isolate's thread spends running
//! counts, and a host call's wait does not (the call runs on the caller's
//! runtime, and the isolate thread sleeps until it answers). Cloudflare meters
//! Workers the same way.
//!
//! **How it is measured.** Each invocation runs on its own OS thread
//! (`isolate_thread`), so the thread's CPU clock is the invocation's: the
//! tenant's JavaScript, the ops it calls, and V8's work on that thread. V8's
//! background threads (concurrent GC, compilation) are not counted. The
//! isolate thread reads its clock and the reading at the start of the run, and
//! hands both to the broker, which polls every [`CPU_POLL`] and terminates the
//! isolate the way a timeout does once the limit is passed. A run can
//! therefore overrun by up to one poll.
//!
//! Linux only: the clock of another thread is read with
//! `pthread_getcpuclockid`, which macOS lacks. Elsewhere the limit is not
//! enforced and the wall clock is the only bound.

use std::time::Duration;

/// How often the broker reads a running isolate's CPU clock.
pub(super) const CPU_POLL: Duration = Duration::from_millis(50);

/// The limit in force for this process (`OXY_FUNCTION_CPU_LIMIT_MS`, parsed
/// with the boot config: `oxy_surface_core::config::function_cpu_limit`, which
/// holds the default and why). `None` disables it.
pub(crate) fn cpu_limit() -> Option<Duration> {
    static VALUE: std::sync::OnceLock<Option<Duration>> = std::sync::OnceLock::new();
    *VALUE.get_or_init(|| {
        oxy_surface_core::config::BootConfig::current()
            .function_cpu_limit_ms
            .map(Duration::from_millis)
    })
}

/// The time limits of one run.
#[derive(Debug, Clone, Copy)]
pub(super) struct TimeLimits {
    /// How long the caller waits.
    pub(super) wall: Duration,
    /// How much CPU time the isolate's thread may use; `None` for none.
    pub(super) cpu: Option<Duration>,
}

impl TimeLimits {
    /// A function run's limits: `wall`, and the process's CPU limit.
    pub(super) fn for_function(wall: Duration) -> Self {
        Self {
            wall,
            cpu: cpu_limit(),
        }
    }
}

/// The CPU clock of the thread that made it, and its reading then.
#[derive(Debug, Clone, Copy)]
pub(super) struct ThreadCpu {
    #[cfg(target_os = "linux")]
    clock: libc::clockid_t,
    start: Duration,
}

impl ThreadCpu {
    /// The calling thread's clock. `None` where it cannot be read (not Linux).
    pub(super) fn current() -> Option<Self> {
        imp::current()
    }

    /// CPU time the thread has used since [`ThreadCpu::current`]. `None` once
    /// the clock can no longer be read (the thread has exited).
    pub(super) fn used(&self) -> Option<Duration> {
        imp::read(self).map(|now| now.saturating_sub(self.start))
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::time::Duration;

    use super::ThreadCpu;

    pub(super) fn current() -> Option<ThreadCpu> {
        let mut clock: libc::clockid_t = 0;
        // SAFETY: `pthread_self` is always a valid handle for the calling
        // thread, and `clock` is a valid place to write the id to.
        if unsafe { libc::pthread_getcpuclockid(libc::pthread_self(), &mut clock) } != 0 {
            return None;
        }
        let start = read_clock(clock)?;
        Some(ThreadCpu { clock, start })
    }

    pub(super) fn read(cpu: &ThreadCpu) -> Option<Duration> {
        read_clock(cpu.clock)
    }

    fn read_clock(clock: libc::clockid_t) -> Option<Duration> {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `ts` is a valid place to write a timespec to. A clock id of
        // a thread that has exited is refused with `EINVAL`, not undefined.
        if unsafe { libc::clock_gettime(clock, &mut ts) } != 0 {
            return None;
        }
        Some(Duration::new(
            u64::try_from(ts.tv_sec).ok()?,
            u32::try_from(ts.tv_nsec).ok()?,
        ))
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use std::time::Duration;

    use super::ThreadCpu;

    pub(super) fn current() -> Option<ThreadCpu> {
        None
    }

    pub(super) fn read(_: &ThreadCpu) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
#[path = "cpu_time_tests.rs"]
mod tests;
