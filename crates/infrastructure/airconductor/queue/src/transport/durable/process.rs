//! This process's identity on the queue and its shutdown gate: the
//! `worker_id` every claim it makes carries, and the one-way switch that stops
//! its workers claiming before graceful release.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, OnceLock};

use tokio_util::sync::CancellationToken;

/// The process-wide worker identity, generated once on first use.
///
/// Every `DurableTransport` in this process shares it, so
/// `WHERE worker_id = process_worker_id()` selects exactly the claims this
/// process holds — the predicate graceful release is built on.
static PROCESS_WORKER_ID: OnceLock<String> = OnceLock::new();

/// The process-wide worker identity. See [`build_worker_id`] for the format.
pub fn process_worker_id() -> &'static str {
    PROCESS_WORKER_ID.get_or_init(compute_worker_identity)
}

/// The process worker identity, but **only if it has already been minted**.
///
/// [`process_worker_id`] is lazily initialized, so calling it from a shutdown
/// path is not free of consequence: a process that never constructed a
/// `DurableTransport` has never written a `worker_id` into
/// `agentic_task_queue`, and asking for the id at shutdown would mint a brand
/// new one that matches zero rows by construction — a pointless UPDATE against
/// a database that may be exactly the thing making shutdown slow.
///
/// Shutdown paths use this instead. `None` is a *fact* ("this process holds no
/// claims, because it never claimed anything"), not a guess, so skipping the
/// release on `None` cannot lose a claim.
pub fn process_worker_id_if_initialized() -> Option<&'static str> {
    PROCESS_WORKER_ID.get().map(String::as_str)
}

/// Set once this process starts shutting down; never cleared.
static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);

/// Edge-triggered companion to [`SHUTTING_DOWN`], cancelled by
/// [`begin_shutdown`] and never reset.
///
/// The bool is the *level-triggered gate* a loop checks at its top; this token
/// is the *edge-triggered wake* that lets an operation already in flight
/// abandon promptly. During a co-located-DB shutdown (Ctrl-C in local/dev),
/// the database dies at the same instant as the app, so a DB poll already
/// awaiting would otherwise block the full pool `ACQUIRE_TIMEOUT` (~30s) before
/// failing. Racing it against `shutdown_signal().cancelled()` collapses that
/// wait to nothing — the loop parks on its bool gate instead.
static SHUTDOWN_SIGNAL: LazyLock<CancellationToken> = LazyLock::new(CancellationToken::new);

/// The process-wide shutdown signal, cancelled exactly when [`begin_shutdown`]
/// is called.
///
/// `select!` an in-flight DB round-trip against `shutdown_signal().cancelled()`
/// so a shutdown that races the poll abandons it instead of waiting out the
/// pool acquire timeout. It is *only* for background polls (claim / heartbeat /
/// latency); the graceful *release* itself must still run to completion, so it
/// is bounded by its own hook timeout, not by this signal.
pub fn shutdown_signal() -> &'static CancellationToken {
    &SHUTDOWN_SIGNAL
}

/// Declare that this process is shutting down: no worker in it will claim
/// another task from the durable queue.
///
/// **Must be called before [`crate::crud::release_claims_for_worker`].** The
/// release's `claimed -> queued` transition fires the `agentic_task_queue`
/// NOTIFY trigger, which actively *wakes* every in-process worker through the
/// shared `PostgresTaskRouter`. Without this gate they immediately re-claim
/// the rows just released (recharging `claim_count`), and then the process
/// exits leaving those rows `claimed` by a dead worker with the budget spent —
/// precisely the failure graceful release exists to prevent, relocated into a
/// smaller window.
///
/// Sets the level-triggered [`SHUTTING_DOWN`] gate *and* cancels the
/// edge-triggered [`shutdown_signal`] so an in-flight DB poll can abandon at
/// once. The store happens before the cancel, so any task woken by the signal
/// observes the flag already `true`.
///
/// Monotonic and idempotent: shutdown is a one-way door, and both `oxy serve`
/// and `oxy worker` may reach it more than once.
pub fn begin_shutdown() {
    SHUTTING_DOWN.store(true, Ordering::SeqCst);
    SHUTDOWN_SIGNAL.cancel();
}

/// Whether [`begin_shutdown`] has been called in this process.
pub fn is_shutting_down() -> bool {
    SHUTTING_DOWN.load(Ordering::SeqCst)
}

/// Build a human-readable worker identity, used as the `worker_id` column of
/// `agentic_task_queue` and surfaced in the admin "Internal jobs" console.
///
/// Format: `{env}·{host}·{short}` — e.g. `prod·ip-10-2-3-4·5f3a9c1b`.
///
/// - `env`   — deployment environment from `OXY_ENV` / `ENVIRONMENT`, else
///   `local`. Lets an operator tell a prod worker from a staging one at a
///   glance.
/// - `host`  — pod / container host from `POD_NAME` / `HOSTNAME`. In
///   Kubernetes `HOSTNAME` defaults to the pod name, so this correlates a
///   worker straight to real infrastructure (the whole point of the rename
///   away from the opaque `worker-<uuid>`). Falls back to `unknown`.
/// - `short` — first 8 hex chars of a fresh UUID, so multiple worker
///   processes on one host stay distinct.
///
/// Process-stable: every transport in this process returns the same id.
///
/// Legacy `worker-<uuid>` ids already in the DB are unaffected: `worker_id` is
/// an opaque display string everywhere it is read.
pub(super) fn build_worker_id() -> String {
    process_worker_id().to_string()
}

/// Generate a fresh identity. Called exactly once per process, via
/// [`PROCESS_WORKER_ID`].
fn compute_worker_identity() -> String {
    let env =
        first_nonempty_env(&["OXY_ENV", "ENVIRONMENT"]).unwrap_or_else(|| "local".to_string());
    let host =
        first_nonempty_env(&["POD_NAME", "HOSTNAME"]).unwrap_or_else(|| "unknown".to_string());
    let uuid = uuid::Uuid::new_v4().simple().to_string();
    let short = &uuid[..8];
    format!(
        "{}·{}·{}",
        sanitize_segment(&env),
        sanitize_segment(&host),
        short
    )
}

/// Return the first env var in `keys` that is set and non-empty (trimmed).
fn first_nonempty_env(keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| {
        std::env::var(k)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    })
}

/// Lowercase and keep only `[a-z0-9._-]`, mapping anything else to `-`,
/// trimming stray dashes, and capping length so a pathological hostname can't
/// bloat the id. Empty input collapses to `unknown` so a segment is never
/// blank.
fn sanitize_segment(s: &str) -> String {
    let cleaned: String = s
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let capped: String = cleaned.trim_matches('-').chars().take(40).collect();
    if capped.is_empty() {
        "unknown".to_string()
    } else {
        capped
    }
}

#[cfg(test)]
mod worker_id_tests {
    use super::{build_worker_id, sanitize_segment};

    #[test]
    fn sanitize_keeps_safe_chars_and_lowercases() {
        assert_eq!(sanitize_segment("Prod"), "prod");
        assert_eq!(sanitize_segment("ip-10-2-3-4"), "ip-10-2-3-4");
        assert_eq!(sanitize_segment("oxy_worker.1"), "oxy_worker.1");
    }

    #[test]
    fn sanitize_maps_unsafe_chars_and_trims_dashes() {
        assert_eq!(sanitize_segment("a/b:c d"), "a-b-c-d");
        assert_eq!(sanitize_segment("--edge--"), "edge");
        assert_eq!(sanitize_segment("staging!!"), "staging");
    }

    #[test]
    fn sanitize_empty_becomes_unknown() {
        assert_eq!(sanitize_segment(""), "unknown");
        assert_eq!(sanitize_segment("   "), "unknown");
        assert_eq!(sanitize_segment("///"), "unknown");
    }

    #[test]
    fn sanitize_caps_length() {
        let long = "h".repeat(100);
        assert_eq!(sanitize_segment(&long).len(), 40);
    }

    #[test]
    fn worker_id_has_three_dot_separated_segments() {
        let id = build_worker_id();
        let parts: Vec<&str> = id.split('·').collect();
        assert_eq!(parts.len(), 3, "worker id should be env·host·short: {id}");
        // short suffix is 8 hex chars
        assert_eq!(parts[2].len(), 8);
        assert!(parts[2].chars().all(|c| c.is_ascii_hexdigit()));
        // env + host segments are never blank
        assert!(!parts[0].is_empty());
        assert!(!parts[1].is_empty());
    }

    #[test]
    fn worker_id_is_stable_within_a_process() {
        let a = build_worker_id();
        let b = build_worker_id();
        assert_eq!(a, b, "worker_id must be process-stable, not per-transport");
    }

    #[test]
    fn process_worker_id_matches_build_worker_id() {
        assert_eq!(super::process_worker_id(), build_worker_id());
    }
}

#[cfg(test)]
mod shutdown_tests {
    use super::{begin_shutdown, is_shutting_down, shutdown_signal};

    /// `begin_shutdown` must set BOTH the level-triggered gate and cancel the
    /// edge-triggered signal — the signal is what lets an in-flight DB poll
    /// abandon promptly instead of blocking the pool acquire timeout.
    ///
    /// Relies on nextest's process-per-test isolation: the two globals are
    /// process-wide and monotonic (never reset), so this test owns a fresh
    /// process where both start clear. Under a shared-process runner it would
    /// still pass on a first run but is not re-entrant by design — shutdown is
    /// a one-way door.
    #[test]
    fn begin_shutdown_sets_flag_and_cancels_signal() {
        assert!(
            !is_shutting_down(),
            "flag must start clear in a fresh process"
        );
        assert!(
            !shutdown_signal().is_cancelled(),
            "signal must start un-cancelled in a fresh process"
        );

        begin_shutdown();

        assert!(
            is_shutting_down(),
            "begin_shutdown must set the shutting-down flag"
        );
        assert!(
            shutdown_signal().is_cancelled(),
            "begin_shutdown must cancel the shutdown signal so in-flight polls can race it"
        );

        // Idempotent: shutdown is monotonic, so a second call is a no-op, not a
        // panic or a reset.
        begin_shutdown();
        assert!(is_shutting_down());
        assert!(shutdown_signal().is_cancelled());
    }
}
