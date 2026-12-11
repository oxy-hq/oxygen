//! The function isolates' concurrency ceilings, as the environment sets them:
//! the process and per-org ceilings on root invocations and the queue budget.
//! Read by the isolate's admission (`limits`) and, as the defaults of their
//! own ceilings, by a call's nested pools (`call_limits`), so they live in the
//! function ABI (custom-apps functions split F2). Each is resolved once per
//! process.

use std::sync::OnceLock;
use std::time::Duration;

/// Global concurrent-invocation ceiling. `0` disables the cap entirely.
pub const MAX_CONCURRENCY_ENV: &str = "OXY_FUNCTION_MAX_CONCURRENCY";
/// Per-org ceiling, applied under the global one.
pub const MAX_ORG_CONCURRENCY_ENV: &str = "OXY_FUNCTION_MAX_ORG_CONCURRENCY";
/// How long an invocation may queue for a permit before it is shed.
pub const QUEUE_BUDGET_SECS_ENV: &str = "OXY_FUNCTION_QUEUE_BUDGET_SECS";
/// Default global ceiling.
///
/// Sized against the observed fleet, not a round number: the serve process
/// peaked at **888 MiB** against a 2 GiB cgroup limit in the 14 days to
/// 2026-09-11, leaving roughly 1.1 GiB of headroom. At the 128 MiB default heap
/// ceiling that is ~8 isolates simultaneously at their *worst case*. Typical
/// usage is far below the ceiling — mean init is 6 ms and p95 duration 637 ms,
/// so invocations are short and rarely resident together — so 64 is deliberately
/// generous: it bounds the catastrophic case without binding on traffic that
/// works today.
///
/// **This is a starting point, not a measurement.** Tune it from
/// `oxy_custom_app_isolates_live_peak` once that has run in production; that
/// gauge exists precisely because a scrape-interval average cannot tell you
/// what concurrency actually reaches.
///
/// # Loose first, then tighten — and why that order is not negotiable
///
/// These three numbers are **arithmetic against a dev cluster that has served
/// zero custom-app invocations**. Shipping a guess *tight* is how you
/// manufacture the incident the cap exists to prevent: a refused invocation and
/// a failed one are the same event to the person holding the tablet, so a cap
/// set below real traffic converts a slow app into a broken one — and does it
/// on the first busy shift, not gradually.
///
/// The asymmetry that settles it: these ceilings are **not** what protects the
/// box's memory. `64 × 128 MiB` is already 8 GiB against a 2 GiB cgroup, so the
/// global cap was never the binding memory protection — the per-isolate heap
/// ceiling is, backed by invocations being short (mean init 6 ms, p95 637 ms).
/// Loosening a *rejecting* ceiling therefore costs approximately nothing in
/// memory risk, while tightening one costs refused work immediately.
///
/// So: generous until `oxy_custom_app_admission_shed_total` and
/// `oxy_custom_app_isolates_live_peak` have a week of production traffic
/// underneath them, then close down to what was actually observed. The heap
/// ceiling is deliberately **not** loosened with them — see
/// `DEFAULT_HEAP_LIMIT_BYTES`.
pub const DEFAULT_MAX_CONCURRENCY: usize = 64;

/// Default per-org ceiling.
///
/// Three quarters of the global one, not a quarter. It still binds before the
/// global cap — so "one tenant is eating the box" stays a distinguishable
/// `ShedReason::Org` rather than a generic `Global` — but it no longer refuses
/// a single customer's burst on a box that is otherwise idle.
///
/// The old value (8, a quarter) was the sharpest edge in the whole cap: at p95
/// 637 ms it refuses one org at roughly 12 invocations/sec/replica, which a
/// shift-change burst from one tablet fleet can reach while the fleet as a
/// whole is doing nothing. Per-org fairness only means anything under
/// contention, and with six orgs there is none to arbitrate — so until there
/// is, the limit could only take work away.
pub const DEFAULT_MAX_ORG_CONCURRENCY: usize = 48;

/// Default queue budget.
///
/// Waiting is strictly better than refusing for a request whose caller is
/// already waiting on it, and `admit()` is cancel-aware: if the caller goes
/// away the wait ends as `ShedReason::Cancelled`, which is explicitly not
/// counted as a shed. So a longer budget cannot inflate the shed rate — it can
/// only convert a refusal into a served request or into a disconnect that was
/// going to happen anyway.
///
/// 15 s sits far above p95 invocation duration (637 ms), so a permit freed by
/// normal completion is one a queued caller still catches even several
/// invocations deep, and far below any client timeout worth respecting.
pub const DEFAULT_QUEUE_BUDGET: Duration = Duration::from_secs(15);

/// The value of `key` as a count, else `default`.
pub fn parse_env(key: &str, default: usize) -> usize {
    std::env::var(key)
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(default)
}

/// The global ceiling in force. `0` disables admission control.
pub fn max_concurrency() -> usize {
    static VALUE: OnceLock<usize> = OnceLock::new();
    *VALUE.get_or_init(|| parse_env(MAX_CONCURRENCY_ENV, DEFAULT_MAX_CONCURRENCY))
}

/// The per-org ceiling, clamped to the global one so an env misconfiguration
/// cannot make the inner limit looser than the outer — which would read as
/// "per-org limiting is on" while doing nothing.
pub fn max_org_concurrency() -> usize {
    static VALUE: OnceLock<usize> = OnceLock::new();
    *VALUE.get_or_init(|| {
        let global = max_concurrency();
        let org = parse_env(MAX_ORG_CONCURRENCY_ENV, DEFAULT_MAX_ORG_CONCURRENCY);
        if global == 0 { org } else { org.min(global) }
    })
}

/// How long a caller may queue before being shed.
pub fn queue_budget() -> Duration {
    static VALUE: OnceLock<Duration> = OnceLock::new();
    *VALUE.get_or_init(|| {
        std::env::var(QUEUE_BUDGET_SECS_ENV)
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(Duration::from_secs)
            .unwrap_or(DEFAULT_QUEUE_BUDGET)
    })
}
