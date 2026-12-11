//! A function isolate's heap ceiling: the one process-wide value the V8
//! runtime starts every function isolate with, and that a failure page names
//! when a run hit it. Part of the function ABI (custom-apps functions split F1):
//! the runtime and the surface both read it.

/// Per-isolate heap ceiling, in bytes. Override with
/// [`HEAP_LIMIT_MB_ENV`]; `0` disables the ceiling.
///
/// 128 MiB is Cloudflare Workers' per-isolate limit. Matching a published
/// number is itself the argument: an app author who hits it can look up what it
/// means and what to do, which is not true of a number we invented.
///
/// **Why any ceiling is strictly safer than none.** `create_params` was unset,
/// so V8 used its own default — far above the pod's 2 GiB cgroup limit. The
/// kernel OOM killer therefore always won the race, and it kills the *process*,
/// which is serving 44 apps, every org subdomain and every `FleetOk` product
/// route. With a ceiling, the same runaway allocation terminates one isolate
/// and returns an error to one app. The only traffic this newly breaks is a
/// function that legitimately holds >128 MiB of live JS objects — and that
/// function was already one spike away from taking the fleet down.
/// Per-isolate heap ceiling.
///
/// **Deliberately not loosened alongside the admission ceilings.** Those are
/// *rejecting* limits whose failure mode when set too tight is refused work;
/// this one is the *containment* limit, and it is what actually keeps one
/// tenant's runaway allocation from taking the pod — and with it every other
/// tenant on that replica — down. the admission ceiling (`limits::DEFAULT_MAX_CONCURRENCY`) times this is
/// already well past the cgroup limit, which is the proof that the concurrency
/// cap is not the memory protection: this is.
///
/// Its own too-tight failure mode is real but bounded and visible: one
/// invocation is terminated, `oxy_custom_app_isolates_heap_terminations_total`
/// records it against the org, and nothing else on the replica is affected.
/// That is a strictly better trade than a pod OOM, so this number moves only on
/// evidence of legitimate functions hitting it — not as part of the
/// loosen-then-tighten pass on the admission ceilings.
const DEFAULT_HEAP_LIMIT_BYTES: usize = 128 * 1024 * 1024;

/// Override for [`DEFAULT_HEAP_LIMIT_BYTES`], in megabytes. `0` disables.
pub const HEAP_LIMIT_MB_ENV: &str = "OXY_FUNCTION_HEAP_LIMIT_MB";

/// The ceiling in force for this process. `None` disables it.
pub fn heap_limit_bytes() -> Option<usize> {
    static VALUE: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    *VALUE.get_or_init(|| {
        match std::env::var(HEAP_LIMIT_MB_ENV)
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
        {
            Some(0) => None,
            Some(mb) => Some(mb * 1024 * 1024),
            None => Some(DEFAULT_HEAP_LIMIT_BYTES),
        }
    })
}
