//! What bounds one isolate: its heap ceiling, how long a terminated one is
//! waited for, and the count of the ones that were not.

/// Threads abandoned so far on this process. Healthy is zero.
///
/// The detach is deliberate (see the grace arm in [`run`]) and it is also an
/// unbounded resource leak. A rising value is the earliest available signal
/// that a tenant's function is wedged in a host call that will not return, and
/// it is a fact about **our process** rather than about the app — so it belongs
/// in platform telemetry, never in the tenant-facing store.
///
/// The count itself lives in `oxy_telemetry::metrics::sources`, not here.
/// It used to be a private static in this module that only `worker_metrics`
/// read, and `worker_metrics` is mounted only on `oxy worker`'s health port.
/// The worker does claim `app_function` tasks (scheduled and job-mode runs), so
/// it creates isolates and the counter was not inert there — but **route-mode**
/// invocations, which are the bulk, run on `oxy serve`, which published
/// nothing. Moving the storage into the telemetry crate is what lets serve
/// export it too.
///
/// Scraped as `oxy_abandoned_isolates_total` (hand-rolled, `worker_metrics`)
/// and as `oxy_custom_app_isolates_abandoned_total` (OTel, every role).
/// Deliberately not on the fleet-health API: that endpoint is `FleetOk`, so a
/// load-balanced read would report whichever replica answered.
pub fn abandoned_isolates() -> u64 {
    oxy_telemetry::metrics::sources::abandoned_isolates()
}

/// The smallest heap a decision session may ask for. Below this an isolate
/// cannot finish its own start-up, so the limit would read as the module's
/// fault when it is not.
pub(crate) const MIN_SESSION_HEAP_MB: u32 = 16;

/// A decision session's heap ceiling, in bytes, from its own budget in MiB
/// (the run's effective `OXY_DECISION_HEAP_MB`).
///
/// Separate from `isolate_heap::heap_limit_bytes` on purpose. A function isolate lives for
/// one request, so one process-wide ceiling fits every one of them; a decision
/// isolate lives for a whole run, holds the run's working set, and its budget
/// is set per run (server cap, narrowed by the spec and the request). It is
/// still a *containment* ceiling: hitting it terminates that one isolate.
///
/// `None` when `heap_mb` is below [`MIN_SESSION_HEAP_MB`]; there is no
/// "disabled" value, because an unbounded isolate that lives an hour is the
/// pod-OOM the function ceiling exists to prevent.
pub(crate) fn session_heap_limit_bytes(heap_mb: u32) -> Option<usize> {
    (heap_mb >= MIN_SESSION_HEAP_MB).then(|| heap_mb as usize * 1024 * 1024)
}

/// How long to wait for the isolate thread to actually exit after a wall-clock
/// timeout (or cancel) has terminated execution, before giving up and returning
/// `Timeout` regardless. Bounds the worst case where the isolate is parked in a
/// not-yet-returned host call that `terminate_execution` can't interrupt.
pub(crate) const TIMEOUT_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

#[cfg(test)]
mod tests {
    /// app-core duplicates the minimum for `OXY_AIRDYNAMIC_MODULE_HEAP_MB` (it may not name
    /// this crate); the two must agree.
    #[test]
    fn the_airdynamic_module_minimum_heap_is_the_session_minimum() {
        assert_eq!(
            oxy_surface_core::config::airdynamic_module::MIN_HEAP_MB,
            super::MIN_SESSION_HEAP_MB
        );
    }
}
