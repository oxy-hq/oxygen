//! Typed recording entry points.
//!
//! Call sites pass plain values — strings, a status, a duration — and never
//! build an attribute vector. That is the point: the label set for a given
//! metric is decided here and nowhere else, so the cardinality discipline in
//! [`super::instruments`] cannot be bypassed by a new call site that happens to
//! add one more attribute.
//!
//! It also keeps `opentelemetry` out of the dependency graph of every crate
//! that wants to record something. `oxy-app` records custom-app timings and has
//! no OTel dependency; it calls these functions instead.

use std::time::Duration;

use opentelemetry::KeyValue;

use super::Instruments;
use super::instruments::{APP_LABEL_OTHER, app_label, function_label};
use super::with_instruments;

/// Attribute keys, spelled once. A typo in a label key produces a second
/// series rather than an error, which is the kind of bug that is only found
/// when a dashboard is quietly missing half its data.
const ORG: &str = "oxy.org_id";
const APP: &str = "oxy.app";
const KIND: &str = "oxy.kind";
const FUNCTION: &str = "oxy.function";
const OUTCOME: &str = "oxy.outcome";
const STATUS: &str = "http.response.status_code";
const REASON: &str = "oxy.reason";
const RESULT: &str = "oxy.result";
const SOURCE: &str = "oxy.source";
const ROUTE: &str = "http.route";

/// Where a compile read its tree from — the `source` label of
/// [`compile_duration`]. Two values, spelled here so the recorder and any
/// query agree: the working copy on the node that holds one, or a commit
/// fetched for the purpose.
pub const COMPILE_SOURCE_WORKING_COPY: &str = "working_copy";
pub const COMPILE_SOURCE_GIT: &str = "git";

/// How a compile ended — the `outcome` label of [`compile_duration`].
/// `ready` and `failed` are the revision's own status (a `failed` revision
/// compiled and recorded per-file failures); `error` is a compile that
/// returned no revision at all.
pub const COMPILE_OUTCOME_READY: &str = "ready";
pub const COMPILE_OUTCOME_FAILED: &str = "failed";
pub const COMPILE_OUTCOME_ERROR: &str = "error";

/// The `reason` values a failed pool probe carries, and the full list
/// [`seed_zero_series`] seeds at zero. Defined once in the kernel
/// (`oxy_shared::db_pool_metrics`), where the probe (`oxy-platform`) also
/// reads them; re-exported here at their old paths.
use oxy_shared::db_pool_metrics;
pub use oxy_shared::db_pool_metrics::{
    DB_POOL_PROBE_FAILURE_ERROR, DB_POOL_PROBE_FAILURE_REASONS,
    DB_POOL_PROBE_FAILURE_SERVER_UNAVAILABLE, DB_POOL_PROBE_FAILURE_TIMEOUT,
};

/// Every reason a trusted-access exchange is refused with — the wire `code`
/// of the refusal, plus `malformed_request` for a body that named no token.
/// `service_account_required` is a run that named no account to act as.
/// `unknown_issuer`, `token_lifetime_too_long`, `jti_required` and
/// `ambiguous_policy` are a registered OIDC issuer's token's.
/// The one label of `oxy_oidc_exchange_rejected_total`, and a closed set: the
/// server's refusal enum maps onto exactly these, and a test there pins it.
pub const OIDC_EXCHANGE_REJECT_REASONS: [&str; 14] = [
    "malformed_request",
    "invalid_token",
    "wrong_audience",
    "expired",
    "replayed",
    "pull_request_target",
    "self_hosted_runner",
    "missing_environment",
    "no_matching_policy",
    "service_account_required",
    "unknown_issuer",
    "token_lifetime_too_long",
    "jti_required",
    "ambiguous_policy",
];

/// Which ceiling the admission layer refused a request at: the `reason` label
/// of `oxy_http_admission_shed_total`, and the full list [`seed_zero_series`]
/// seeds at zero. The first two are a request refused at the replica's ceiling
/// or at one workspace's share of it; the `stream_` pair are the same two
/// bounds for an event stream, which has a budget of its own.
pub const HTTP_ADMISSION_SHED_GLOBAL: &str = "global";
pub const HTTP_ADMISSION_SHED_WORKSPACE: &str = "workspace";
pub const HTTP_ADMISSION_SHED_STREAM_GLOBAL: &str = "stream_global";
pub const HTTP_ADMISSION_SHED_STREAM_WORKSPACE: &str = "stream_workspace";
pub const HTTP_ADMISSION_SHED_REASONS: [&str; 4] = [
    HTTP_ADMISSION_SHED_GLOBAL,
    HTTP_ADMISSION_SHED_WORKSPACE,
    HTTP_ADMISSION_SHED_STREAM_GLOBAL,
    HTTP_ADMISSION_SHED_STREAM_WORKSPACE,
];

/// Every (outcome, reason) an inbound email can end in; no reason is the empty
/// string. Closed, so each series exists from the first scrape.
pub const MAIL_IN_OUTCOMES: [(&str, &str); 16] = [
    ("delivered", ""),
    ("duplicate", ""),
    ("held", "spam"),
    ("held", "dmarc"),
    ("held", "sender_not_allowed"),
    ("held", "ambiguous_sender"),
    ("held", "not_scanned"),
    ("held", "rate_limited"),
    ("held", "storage_full"),
    ("held", "paused"),
    ("dropped", "virus"),
    ("dropped", "held_full"),
    ("dropped", "rate_limited"),
    ("no_such_address", ""),
    ("unreadable", ""),
    ("paused", ""),
];

/// How the reader's handling of one queue message, or one poll, ended.
pub const MAIL_IN_READER_RESULTS: [&str; 4] = ["handled", "kept", "panicked", "poll_failed"];

/// Give the synchronous counters an alert can be written against a sample at
/// zero, at install time.
///
/// **Why this is needed at all.** An *observable* instrument's callback runs on
/// every collection, so its series exists from the first scrape and
/// `increase(x[1h]) > 0` sees `0 -> 1` on the first event. A *synchronous*
/// counter is different: OTel exports only instruments that hold data, so the
/// series does not exist until the first `add()` — it is **born carrying that
/// first value, with no earlier sample to subtract from**. `increase()` over it
/// therefore returns 0 for a counter that appears at 1 and never moves again,
/// and the first, isolated occurrence is invisible to an alert. That is the
/// "alarm that looks like coverage but can never fire" failure this whole
/// module exists to close, so the counters that *can* be seeded are.
///
/// **Why only these.** A seed must carry the **exact** attribute set the
/// real record will use. Seeding a different one is strictly worse than not
/// seeding: it produces a decoy series pinned at 0 while the real one is born
/// beside it, so a rule reads calm precisely when something is happening. That
/// rules out every counter keyed by org — `custom_app_admission_shed`,
/// `custom_app_heap_termination`, `custom_app_function` — because the org set
/// is not known here and is unbounded anyway. Those stay un-seeded, and a rule
/// on them needs the birth clause `(x > 0) unless (x offset 1h)` instead.
///
/// Seeding is also *not* free of meaning: it asserts these series should exist
/// on every process. They do — the pool probe runs everywhere, and the bundle
/// cache is constructed on any role that can serve a custom app. The admission
/// counter is seeded on a worker too, which serves no API: a series that stays
/// at zero there says the truth, and it carries the attributes a serve
/// replica's does.
pub(super) fn seed_zero_series(i: &Instruments) {
    i.custom_app_bundle_cache_evictions.add(0, &[]);
    for reason in DB_POOL_PROBE_FAILURE_REASONS {
        i.db_pool_probe_failures.add(
            0,
            &[KeyValue::new(
                db_pool_metrics::PROBE_FAILURE_REASON_KEY,
                reason,
            )],
        );
    }
    // No org label, and a closed reason set: every series can exist from the
    // first scrape, so a first refusal of any kind is a visible delta.
    for reason in OIDC_EXCHANGE_REJECT_REASONS {
        i.oidc_exchange_rejected
            .add(0, &[KeyValue::new(REASON, reason)]);
    }
    // Shedding is rare by design, so the first refusal is the one that
    // matters: seeded, it is a visible delta on every replica.
    for reason in HTTP_ADMISSION_SHED_REASONS {
        i.http
            .admission_shed
            .add(0, &[KeyValue::new(REASON, reason)]);
    }
    for (outcome, reason) in MAIL_IN_OUTCOMES {
        i.mail_in.messages.add(0, &mail_in_labels(outcome, reason));
    }
    for result in MAIL_IN_READER_RESULTS {
        i.mail_in.reader.add(0, &[KeyValue::new(RESULT, result)]);
    }
}

fn mail_in_labels(outcome: &'static str, reason: &'static str) -> [KeyValue; 2] {
    [
        KeyValue::new(OUTCOME, outcome),
        KeyValue::new(REASON, reason),
    ]
}

/// One inbound email's outcome, one of [`MAIL_IN_OUTCOMES`]. No app or org
/// label: a stranger picks the address, so the audit log says whose it was.
pub fn mail_in_message(outcome: &'static str, reason: &'static str) {
    with_instruments(|i| i.mail_in.messages.add(1, &mail_in_labels(outcome, reason)));
}

/// One queue message or failed poll of the mail reader, by one of
/// [`MAIL_IN_READER_RESULTS`].
pub fn mail_in_reader(result: &'static str) {
    with_instruments(|i| i.mail_in.reader.add(1, &[KeyValue::new(RESULT, result)]));
}

/// One request refused by the admission layer with `503 + Retry-After`.
///
/// `reason` is one of [`HTTP_ADMISSION_SHED_REASONS`], the only label. The
/// workspace is deliberately not one: at this layer it is a path segment no
/// one has authenticated, so a caller could mint a series per request.
pub fn http_admission_shed(reason: &'static str) {
    with_instruments(|i| {
        i.http
            .admission_shed
            .add(1, &[KeyValue::new(REASON, reason)]);
    });
}

/// One event stream opened (`1`) or ended (`-1`). The caller owns the pairing:
/// the admission layer's stream slot adds on creation and subtracts on drop,
/// so a stream abandoned by its client still comes off the count.
pub fn http_open_streams(delta: i64) {
    with_instruments(|i| i.http.open_streams.add(delta, &[]));
}

/// One trusted-access exchange refused.
///
/// `reason` is one of [`OIDC_EXCHANGE_REJECT_REASONS`] — the only label. No
/// repository, org or account: a refused exchange is by definition one whose
/// claims we would not vouch for, and an attacker chooses them.
pub fn oidc_exchange_rejected(reason: &'static str) {
    with_instruments(|i| {
        i.oidc_exchange_rejected
            .add(1, &[KeyValue::new(REASON, reason)]);
    });
}

/// One custom-app serve-plane request — an HTML shell or a bundle asset.
///
/// `kind` is `html` or `asset`: the two have different SLOs (a cancelled image
/// is not an outage, a failed shell is) and folding them would make the shell
/// signal unreadable under asset volume.
pub fn custom_app_request(org_id: &str, app_id: &str, kind: &str, status: u16, seconds: f64) {
    with_instruments(|i| {
        i.custom_app_request_duration.record(
            seconds,
            &[
                KeyValue::new(ORG, org_id.to_owned()),
                KeyValue::new(APP, app_label(app_id).into_owned()),
                KeyValue::new(KIND, kind.to_owned()),
                KeyValue::new(STATUS, i64::from(status)),
            ],
        );
    });
}

/// One Oxy Function invocation.
///
/// `init_seconds` is `None` when tenant code was never reached — a compile
/// failure, or a timeout during setup. Recording a `0` there would claim setup
/// was instantaneous on exactly the invocations where it was not, so the
/// sample is skipped instead.
///
/// Every app and function is labelled by default, inside the per-process
/// budgets in [`super::instruments`]. Function names are author-chosen, so
/// `app × function × outcome` is the one product here that could run away; the
/// budget is what keeps it from doing so, with no list to maintain. An app that
/// itself folded to `__other__` carries no function label at all — a function
/// name under a folded app would describe a mix of unrelated apps.
pub fn custom_app_function(
    org_id: &str,
    app_id: &str,
    function: &str,
    outcome: &str,
    duration_seconds: f64,
    init_seconds: Option<f64>,
    host_calls: u32,
) {
    let app = app_label(app_id);
    let labelled = app != APP_LABEL_OTHER;

    let mut attrs = vec![
        KeyValue::new(ORG, org_id.to_owned()),
        KeyValue::new(APP, app.clone().into_owned()),
        KeyValue::new(OUTCOME, outcome.to_owned()),
    ];
    if labelled {
        attrs.push(KeyValue::new(
            FUNCTION,
            function_label(app_id, function).into_owned(),
        ));
    }

    with_instruments(|i| {
        i.custom_app_function_duration
            .record(duration_seconds, &attrs);
        i.custom_app_function_invocations.add(1, &attrs);
        i.custom_app_function_host_calls
            .record(f64::from(host_calls), &attrs);
        if let Some(init) = init_seconds {
            i.custom_app_function_init_duration.record(init, &attrs);
        }
    });
}

/// One isolate terminated for breaching its heap ceiling.
///
/// Labelled by org only. The app is deliberately not carried even though apps
/// are labelled elsewhere: this is a **host-health** fact — which tenant is taking
/// memory from the box everyone shares — and the org is the unit an operator
/// acts on. The invocation row and its logs are where you then find the app.
pub fn custom_app_heap_termination(org_id: &str) {
    with_instruments(|i| {
        i.custom_app_heap_terminations
            .add(1, &[KeyValue::new(ORG, org_id.to_owned())]);
    });
}

/// One isolate terminated for using more than its CPU time limit. Labelled by
/// org only, for the reason [`custom_app_heap_termination`] is.
pub fn custom_app_cpu_termination(org_id: &str) {
    with_instruments(|i| {
        i.custom_app_cpu_terminations
            .add(1, &[KeyValue::new(ORG, org_id.to_owned())]);
    });
}

/// How long one invocation waited for a concurrency permit.
///
/// Recorded on **every** admitted invocation, including the uncontended ones
/// that waited microseconds. Recording only the slow waits would make the
/// histogram describe a population that does not exist, and `_count` would stop
/// matching the invocation count.
pub fn custom_app_admission_wait(org_id: &str, seconds: f64) {
    with_instruments(|i| {
        i.custom_app_admission_wait
            .record(seconds, &[KeyValue::new(ORG, org_id.to_owned())]);
    });
}

/// One invocation shed because no permit came free within the queue budget.
///
/// `reason` is `global` or `org` — which limit bound. The distinction is the
/// whole point of having two: `global` means the box is full and the fleet
/// needs more replicas, `org` means one tenant is monopolising it and everyone
/// else is fine.
pub fn custom_app_admission_shed(org_id: &str, reason: &'static str) {
    with_instruments(|i| {
        i.custom_app_admission_shed.add(
            1,
            &[
                KeyValue::new(ORG, org_id.to_owned()),
                KeyValue::new("oxy.reason", reason),
            ],
        );
    });
}

/// Objects dropped from the bundle cache — to stay inside its byte budget, or
/// because the entry cap bound.
///
/// Takes a count rather than being called per victim: one insert can evict
/// thousands (a large object must free its own size against small chunks), and
/// the caller holds a process-global lock on the custom-app asset path while it
/// does. Both eviction causes are counted, so "zero evictions" cannot read as
/// "the budget is generous" on a cache evicting steadily on entries.
///
/// Unlabelled: the cache is process-global and shared across every app, so
/// there is no org to attribute an eviction to — the victim and the cause are
/// usually different tenants, which is the whole reason the budget exists.
pub fn bundle_cache_evictions(count: u64) {
    with_instruments(|i| i.custom_app_bundle_cache_evictions.add(count, &[]));
}

/// One compile of a workspace finished, however it ended.
///
/// `source` and `outcome` take the constants above. Deliberately not labelled
/// by workspace or org: the question this answers is "how long does a compile
/// take here", and a per-tenant label would spend the series budget on a
/// number that is half a second for all of them.
pub fn compile_duration(source: &'static str, outcome: &'static str, seconds: f64) {
    with_instruments(|i| {
        i.compile_duration.record(
            seconds,
            &[
                KeyValue::new(SOURCE, source),
                KeyValue::new(OUTCOME, outcome),
            ],
        );
    });
}

/// One fetch of a commit for a compile finished. `ok` is whether a tree came
/// back; a failed fetch is recorded too, because a fetch that fails slowly
/// (a timeout) and one that fails at once (a 404) are different problems.
pub fn compile_fetch_duration(ok: bool, seconds: f64) {
    let outcome = if ok { "ok" } else { "error" };
    with_instruments(|i| {
        i.compile_fetch_duration
            .record(seconds, &[KeyValue::new(OUTCOME, outcome)]);
    });
}

/// Why a serve replica relayed a request to the ide pod: the route is
/// classified IdeOnly.
pub const IDE_FORWARD_IDE_ONLY: &str = "ide_only";
/// The workspace had no compiled revision, so the ide served it off disk.
pub const IDE_FORWARD_FAIL_SAFE: &str = "fail_safe";
/// A custom-app function whose workspace needs a working copy.
pub const IDE_FORWARD_FUNCTION: &str = "function";

/// One request relayed to the ide pod.
///
/// `route` must be a route template (`/api/{workspace_id}/databases/test-connection`)
/// or `"other"`, never a concrete path: a path carries workspace and
/// object ids, and one series per id is the cardinality this module exists to
/// prevent. `answered` is false when the ide could not be reached.
pub fn ide_forward(reason: &'static str, route: &str, answered: bool) {
    let outcome = if answered { "answered" } else { "unreachable" };
    with_instruments(|i| {
        i.ide_forwards.add(
            1,
            &[
                KeyValue::new(REASON, reason),
                KeyValue::new(ROUTE, route.to_string()),
                KeyValue::new(OUTCOME, outcome),
            ],
        );
    });
}

/// What wrote, as the `oxy.source` of an applied read-plane invalidation. A
/// source outside the list records as `other`, so a payload cannot widen the
/// label set: add a new writer here.
pub const READ_PLANE_SOURCES: [&str; 6] = [
    "function",
    "migration",
    "promote",
    "rollback",
    "lake_sweep",
    "reset",
];

/// One route call to a `reactive` function: the org's `mode` (`off`,
/// `observe`, `serve`) and what the lookup did (`result`, the
/// `x-oxy-fn-cache` value without its reason). Both are closed sets the
/// caller spells; no org or app, so the plane's hit rate is one series per
/// pair.
pub fn read_plane_lookup(mode: &'static str, result: &'static str) {
    with_instruments(|i| {
        i.read_plane.lookups.add(
            1,
            &[
                KeyValue::new("oxy.mode", mode),
                KeyValue::new("oxy.result", result),
            ],
        );
    });
}

/// One observe-mode comparison: whether the stored result equalled the
/// fresh one.
pub fn read_plane_observe(matched: bool) {
    let verdict = if matched { "match" } else { "mismatch" };
    with_instruments(|i| {
        i.read_plane
            .observe
            .add(1, &[KeyValue::new("oxy.verdict", verdict)]);
    });
}

/// One reactive result not stored, and why (`Uncacheable::code`).
pub fn read_plane_uncacheable(reason: &'static str) {
    with_instruments(|i| {
        i.read_plane
            .uncacheable
            .add(1, &[KeyValue::new(REASON, reason)]);
    });
}

/// One invalidation applied to this process's cache. `source` is folded to
/// [`READ_PLANE_SOURCES`]; `scope` is `relations`, `project` or `lake`.
pub fn read_plane_invalidation(source: &str, scope: &'static str) {
    let source = READ_PLANE_SOURCES
        .into_iter()
        .find(|s| *s == source)
        .unwrap_or("other");
    with_instruments(|i| {
        i.read_plane.invalidations.add(
            1,
            &[
                KeyValue::new(SOURCE, source),
                KeyValue::new("oxy.scope", scope),
            ],
        );
    });
}

/// How long resolving the viewer's facts took before a lookup.
pub fn read_plane_viewer_facts(seconds: f64) {
    with_instruments(|i| i.read_plane.viewer_facts_duration.record(seconds, &[]));
}

/// One sandbox child the parent tried to start: `result` is `ok`, `failed`
/// or `warm` (taken ready from the pool).
pub fn sandbox_spawn(result: &'static str) {
    with_instruments(|i| {
        i.sandbox
            .spawns
            .add(1, &[KeyValue::new("oxy.result", result)]);
    });
}

/// One sandboxed run that ran on an isolate thread instead: `reason` is
/// `capacity` (the host was out of processes or memory) or `error`.
pub fn sandbox_fallback(reason: &'static str) {
    with_instruments(|i| {
        i.sandbox.fallbacks.add(1, &[KeyValue::new(REASON, reason)]);
    });
}

/// One sandbox child that died without reporting: `signal` is the signal's
/// name (`SIGSEGV`), or `exit` when it exited with no result.
pub fn sandbox_crash(signal: &'static str) {
    with_instruments(|i| {
        i.sandbox
            .crashes
            .add(1, &[KeyValue::new("oxy.signal", signal)]);
    });
}

/// One sandbox child ended for breaking the protocol.
pub fn sandbox_protocol_violation() {
    with_instruments(|i| i.sandbox.protocol_violations.add(1, &[]));
}

/// What one sandbox child reported it applied: seccomp on or off, and the
/// Landlock ABI (`off` without one). Both closed sets.
pub fn sandbox_child(seccomp: bool, landlock: &'static str) {
    with_instruments(|i| {
        i.sandbox.children.add(
            1,
            &[
                KeyValue::new("oxy.seccomp", if seccomp { "on" } else { "off" }),
                KeyValue::new("oxy.landlock", landlock),
            ],
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Recording must be safe with no provider installed — most of the test
    /// suite, every CLI subcommand, and any deployment with
    /// `OTEL_SDK_DISABLED` run in exactly that state.
    #[test]
    fn recording_without_a_provider_is_a_no_op_not_a_panic() {
        custom_app_request("org", "app", "html", 200, 0.1);
        custom_app_function("org", "app", "fn", "ok", 0.5, Some(0.006), 3);
        custom_app_function("org", "app", "fn", "error", 0.5, None, 0);
        mail_in_message("held", "spam");
        mail_in_reader("handled");
        custom_app_heap_termination("org");
        custom_app_cpu_termination("org");
        custom_app_admission_wait("org", 0.0);
        custom_app_admission_shed("org", "global");
        oidc_exchange_rejected("replayed");
        http_admission_shed(HTTP_ADMISSION_SHED_STREAM_GLOBAL);
        http_open_streams(1);
        http_open_streams(-1);
        compile_duration(COMPILE_SOURCE_GIT, COMPILE_OUTCOME_READY, 0.5);
        compile_fetch_duration(true, 1.2);
        ide_forward(IDE_FORWARD_IDE_ONLY, "/api/{workspace_id}/x", true);
        read_plane_lookup("serve", "hit");
        read_plane_observe(false);
        read_plane_uncacheable("too_large");
        read_plane_invalidation("someone else", "project");
        read_plane_viewer_facts(0.002);
        sandbox_spawn("ok");
        sandbox_fallback("capacity");
        sandbox_crash("SIGSEGV");
        sandbox_protocol_violation();
        sandbox_child(true, "6");
    }
}

/// One isolated environment acquire for `profile`: granted after `waited`, or
/// refused (`waited` is `None`).
pub fn isolation_acquire(profile: &str, waited: Option<Duration>) {
    with_instruments(|i| {
        let profile = KeyValue::new("oxy.profile", profile.to_string());
        let result = if waited.is_some() {
            "granted"
        } else {
            "refused"
        };
        i.isolation
            .acquires
            .add(1, &[profile.clone(), KeyValue::new("oxy.result", result)]);
        if let Some(waited) = waited {
            i.isolation
                .acquire_duration
                .record(waited.as_secs_f64(), &[profile]);
        }
    });
}

/// One request the isolation proxy turned away: every in-flight slot taken.
pub fn isolation_proxy_busy() {
    with_instruments(|i| i.isolation.proxy_busy.add(1, &[]));
}

/// An isolated environment for `profile` taken (`+1`) or given up (`-1`) by
/// this process.
pub fn isolation_env_held(profile: &str, delta: i64) {
    with_instruments(|i| {
        i.isolation
            .envs_held
            .add(delta, &[KeyValue::new("oxy.profile", profile.to_string())]);
    });
}

/// One model call the isolation proxy forwarded: `ok` when the provider
/// answered 2xx, else refused.
pub fn isolation_proxy_call(ok: bool) {
    with_instruments(|i| {
        let result = if ok { "ok" } else { "refused" };
        i.isolation
            .proxy_calls
            .add(1, &[KeyValue::new("oxy.result", result)]);
    });
}
