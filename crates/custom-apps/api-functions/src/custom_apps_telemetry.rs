//! Emit side of the custom-app wide-event stream, for a function invocation:
//! how one becomes a [`CustomAppEventRecord`] and how its log lines are kept.
//! The served request's and the browser beacon's rows are the serve surface's
//! (`serve::serve_telemetry`, custom-apps split C7-prep); the two share the
//! outcome taxonomy and its slow threshold
//! ([`custom_app_outcome::SLOW_THRESHOLD_MS`]).
//!
//! Everything here is fire-and-forget: [`oxy_observability::record_custom_app_event`]
//! pushes onto an unbounded channel and a background bridge owns retry and
//! backoff. Nothing on a serving path ever waits for ClickHouse, and with
//! `OXY_OBSERVABILITY_BACKEND` unset every call is a no-op — the default state
//! for a developer's `oxy serve`.
//!
//! See `internal-docs/2026-09-04-custom-app-observability-design.md` §3.

use oxy_observability::custom_app_sink;
use oxy_observability::types::custom_app_outcome::SLOW_THRESHOLD_MS;
use oxy_observability::types::{
    CustomAppEventRecord, CustomAppLogRecord, custom_app_kind, custom_app_outcome,
};

use uuid::Uuid;

/// Milliseconds since the epoch, stamped where the event happens.
///
/// Not left to the flush: a batch can sit for up to the flush interval, and an
/// availability window computed from flush time attributes an outage to the
/// wrong minute — which is exactly the minute an operator is looking at.
fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

// The per-invocation meters are `oxy_custom_apps_runtime::call_trace`'s since
// custom-apps functions split F3b: plain atomics the isolate engine port names,
// so they sit in the function ABI, and the host imports them from there. This emit side, over the
// observability sink, is the functions group's, its one caller, since
// custom-apps split C8-prep (it was `usage::telemetry`).

/// One Oxy Function invocation, in any mode.
pub struct FunctionEvent<'a> {
    pub org_id: Uuid,
    pub app_id: Uuid,
    pub build_id: Uuid,
    pub request_id: Option<Uuid>,
    pub user_id: Uuid,
    pub function_name: &'a str,
    pub mode: &'a str,
    /// The invocation row's status: `success` | `error` | `cancelled` | `timeout`.
    pub status_label: &'a str,
    pub http_status: u16,
    pub duration_ms: u32,
    /// Host ops the invocation made — the subrequest count. Distinguishes a
    /// slow dependency from a function looping queries, which `duration_ms`
    /// alone cannot.
    pub host_calls: u32,
    /// Platform setup time (thread spawn, isolate creation, bootstrap, compile).
    /// `None` when tenant code was never reached — a compile failure, or a
    /// timeout during setup — because a `0` would claim setup was instant.
    pub init_ms: Option<u32>,
    pub error: Option<&'a str>,
    /// The app environment the invocation ran in.
    pub environment: &'a str,
}

/// Record one function invocation.
pub fn record_function(event: FunctionEvent<'_>) {
    // Ahead of the sink gate, for the reason spelled out in `record_serve`
    // (`serve::serve_telemetry`).
    record_function_metrics(&event);

    if !custom_app_sink::is_enabled() {
        return;
    }
    let outcome = outcome_of(event.status_label, event.mode, event.duration_ms);
    let (trace_id, span_id) = trace_ids();
    custom_app_sink::record_event(CustomAppEventRecord {
        timestamp_ms: now_ms(),
        org_id: event.org_id.to_string(),
        app_id: event.app_id.to_string(),
        build_id: event.build_id.to_string(),
        request_id: opt_id(event.request_id),
        session_id: String::new(),
        user_id: event.user_id.to_string(),
        kind: custom_app_kind::FUNCTION.to_string(),
        route: event.function_name.to_string(),
        status: event.http_status,
        duration_ms: event.duration_ms,
        host_calls: event.host_calls,
        init_ms: event.init_ms.unwrap_or(0),
        bytes: 0,
        app_role: event.mode.to_string(),
        outcome: outcome.to_string(),
        error_kind: if outcome == custom_app_outcome::ERROR {
            event.status_label.to_string()
        } else {
            String::new()
        },
        error_detail: event.error.unwrap_or_default().to_string(),
        trace_id,
        span_id,
        environment: event.environment.to_string(),
    });
}

/// The mode of an invocation a page or another caller is waiting on over HTTP.
const ROUTE_MODE: &str = "route";

/// What one invocation counts as in the app's availability.
///
/// Only a [`ROUTE_MODE`] run can be [`SLOW`](custom_app_outcome::SLOW): the
/// threshold is how long someone waits for an answer. A scheduled job, an event
/// handler or a pipeline page has nobody waiting, and one that takes 25 s and
/// succeeds did its work — counting it as a failure marked an app whose every
/// run succeeded as failing, and paged about it.
fn outcome_of(status_label: &str, mode: &str, duration_ms: u32) -> &'static str {
    match status_label {
        "success" if mode == ROUTE_MODE && duration_ms > SLOW_THRESHOLD_MS => {
            custom_app_outcome::SLOW
        }
        // A cancellation is not a failure of the app — someone asked for it to
        // stop. A timeout is. Keeping these apart matters because "user
        // navigated away mid-invoke" is the single most common non-event on
        // this path, and counting it would make every chatty app look
        // unreliable.
        //
        // A shed is the platform declining to start the work for want of a
        // concurrency permit. Charging it to the app's error rate would dent an
        // availability verdict with a capacity decision the app had no part in
        // — the same reasoning that keeps `cancelled` out of it. The platform
        // counts sheds in `oxy_custom_app_admission_shed_total`, labelled by
        // which limit bound.
        "success" | "cancelled" | "shed" => custom_app_outcome::OK,
        _ => custom_app_outcome::ERROR,
    }
}

/// Mirror one function invocation into the metrics plane.
///
/// The outcome here is the invocation's own `status_label` rather than the
/// derived `outcome` the ClickHouse row carries, because the two answer
/// different questions and conflating them loses the distinction that matters
/// most on this path: `cancelled` folds into `ok` for SLO purposes (someone
/// navigated away — counting it would make every chatty app look unreliable),
/// but for "what is this function doing" a cancellation is not a success.
fn record_function_metrics(event: &FunctionEvent<'_>) {
    // Same guard as `record_serve_metrics` (`serve::serve_telemetry`), for
    // consistency rather than cost —
    // an invocation is orders of magnitude more expensive than two UUID
    // renderings. Keeping both the same shape means neither drifts into being
    // the one that allocates unconditionally.
    if !oxy_telemetry::metrics::is_installed() {
        return;
    }
    oxy_telemetry::metrics::record::custom_app_function(
        &event.org_id.to_string(),
        &event.app_id.to_string(),
        event.function_name,
        event.status_label,
        f64::from(event.duration_ms) / 1000.0,
        event.init_ms.map(|ms| f64::from(ms) / 1000.0),
        event.host_calls,
    );
}

/// Persist a run's `ctx.log()` / `console.*` output.
///
/// Route-mode logs otherwise exist only inside the HTTP response that carries
/// them — gone the moment the caller navigates away. `seq` preserves write
/// order within a millisecond.
#[allow(clippy::too_many_arguments)]
pub fn record_function_logs(
    org_id: Uuid,
    app_id: Uuid,
    build_id: Uuid,
    invocation_id: Uuid,
    request_id: Option<Uuid>,
    function_name: &str,
    mode: &str,
    lines: &[(String, String)],
    environment: &str,
) {
    if !custom_app_sink::is_enabled() || lines.is_empty() {
        return;
    }
    let (trace_id, span_id) = trace_ids();
    let timestamp_ms = now_ms();
    let records = lines
        .iter()
        .enumerate()
        .map(|(seq, (level, message))| CustomAppLogRecord {
            timestamp_ms,
            org_id: org_id.to_string(),
            app_id: app_id.to_string(),
            build_id: build_id.to_string(),
            invocation_id: invocation_id.to_string(),
            request_id: opt_id(request_id),
            function_name: function_name.to_string(),
            mode: mode.to_string(),
            log_level: level.clone(),
            seq: seq as u32,
            message: message.clone(),
            trace_id: trace_id.clone(),
            span_id: span_id.clone(),
            environment: environment.to_string(),
        })
        .collect();
    custom_app_sink::record_logs(records);
}

/// The current platform-trace ids, or two empty strings outside a traced
/// span (a one-shot CLI process, or `OTEL_SDK_DISABLED`). Every row this module
/// writes carries them, so the product tables join the operator's trace.
fn trace_ids() -> (String, String) {
    oxy_telemetry::propagation::current_ids().unwrap_or_default()
}

/// An absent id stays absent. A nil UUID would look like a value and join rows
/// that have nothing to do with each other.
fn opt_id(id: Option<Uuid>) -> String {
    id.map(|v| v.to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: u32 = SLOW_THRESHOLD_MS + 1;

    #[test]
    fn only_a_run_someone_waits_on_is_slow() {
        assert_eq!(outcome_of("success", "route", LONG), "slow");
        assert_eq!(outcome_of("success", "route", SLOW_THRESHOLD_MS), "ok");
        for mode in ["schedule", "manual", "event", "pipeline", "airway", "call"] {
            assert_eq!(outcome_of("success", mode, LONG), "ok", "{mode}");
        }
    }

    #[test]
    fn a_failed_run_counts_in_every_mode() {
        for mode in ["route", "schedule", "event", "pipeline"] {
            for status in ["error", "timeout"] {
                assert_eq!(outcome_of(status, mode, 1), "error", "{status} {mode}");
            }
            for status in ["cancelled", "shed"] {
                assert_eq!(outcome_of(status, mode, LONG), "ok", "{status} {mode}");
            }
        }
    }
}
