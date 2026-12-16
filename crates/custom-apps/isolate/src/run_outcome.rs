//! How one run ended, as every door records it (the ABI's `RunOutcome`), and
//! the settling of the isolate's result into it, out of `run_with_runtime_inner`.

use uuid::Uuid;

use oxy_custom_apps_runtime::function_ctx::FnResponse;
use oxy_custom_apps_runtime::function_ctx::{RunOutcome, RuntimeError};
use oxy_custom_apps_runtime::function_host::FunctionHost;
use oxy_custom_apps_runtime::host_error::HostErrorKind;

/// The outcome of the isolate's `result`, after `host` has seen the end of
/// the invocation. A `readOnly` function's read set is finished here: it
/// notes the clock and random use the isolate reported, and is `non_success`
/// unless the function answered a 2xx. A failed host call, caught or not,
/// already marked it so (the broker's `note_outcome`).
pub(super) fn settle(
    result: Result<FnResponse, RuntimeError>,
    host: &dyn FunctionHost,
    org_id: Uuid,
) -> RunOutcome {
    // The broker notes a failure before it answers the call, so every call
    // the handler awaited has been noted by the time the isolate returned.
    let host_call = host.host_call_failure();
    let read_set = host.read_recorder().map(|recorder| {
        if let Ok(resp) = &result {
            recorder.note_isolate(resp.read_flags);
        }
        let answered = matches!(&result, Ok(resp) if (200..300).contains(&resp.status));
        recorder.finish(answered && host_call.is_none())
    });
    let (status, error, body, http_status, kind) = ended(result, org_id);
    (status, error, body, http_status, host_call, kind, read_set)
}

/// What the run's status, error, body, function status and error kind are.
fn ended(
    result: Result<FnResponse, RuntimeError>,
    org_id: Uuid,
) -> (
    &'static str,
    Option<String>,
    String,
    u16,
    Option<HostErrorKind>,
) {
    match result {
        Ok(resp) => ("success", None, resp.body, resp.status, None),
        // Not a function status: the isolate never returned one. The error
        // framing carries these, so the value is never read.
        Err(RuntimeError::Cancelled) => (
            "cancelled",
            Some("function was cancelled".into()),
            String::new(),
            0,
            None,
        ),
        Err(RuntimeError::Timeout) => (
            "timeout",
            Some("function execution timed out".into()),
            String::new(),
            0,
            None,
        ),
        // A run stopped for its CPU time is a time limit, so it records as
        // `timeout`, with a message that names CPU time so one row tells it
        // apart from a run that waited; the counter is the series that does.
        Err(e @ RuntimeError::CpuLimit { .. }) => {
            oxy_telemetry::metrics::record::custom_app_cpu_termination(&org_id.to_string());
            ("timeout", Some(e.to_string()), String::new(), 0, None)
        }
        // Both of the new platform-side refusals record as `error` on the
        // invocation row rather than as new status strings. `status_label`
        // reaches `app_function_invocations`, the operator logs UI and the
        // outcome mapping in `custom_apps_telemetry`; adding a value there
        // is a wire change for every one of them, to express something two
        // dedicated metrics already carry exactly
        // (`oxy_custom_app_isolates_heap_terminations_total` and
        // `oxy_custom_app_admission_shed_total`). The message is what an
        // engineer reading one row sees, so it has to name the cause.
        // An OOM kill records as `error` — it IS the app failing, and
        // `failure_signal::kind_of_error` gives it its own `error.type`
        // (`exceeded_memory`) so on-call sees a tenant's runaway allocation
        // rather than a platform fault. The dedicated counter is what makes
        // it countable without a new invocation status.
        Err(e @ RuntimeError::OutOfMemory) => {
            oxy_telemetry::metrics::record::custom_app_heap_termination(&org_id.to_string());
            let kind = Some(HostErrorKind::MemoryLimit);
            ("error", Some(e.to_string()), String::new(), 0, kind)
        }
        // A shed is the platform working as designed, so it gets its own
        // status rather than falling through to `error`. Through the
        // generic arm it would have: filled the app's own error slot with a
        // capacity decision, charged the tenant's error rate, marked the
        // invocation span ERROR with `error.type = platform`, and PAGED —
        // reporting load shedding as the app failing, which is the one
        // outcome the cap exists to avoid. Not a function status: no
        // isolate ran. See `RuntimeError::Overloaded` for why this is not
        // a 503.
        Err(e @ RuntimeError::Overloaded) => ("shed", Some(e.to_string()), String::new(), 0, None),
        Err(e) => {
            let kind = error_kind_of(&e);
            ("error", Some(e.to_string()), String::new(), 0, kind)
        }
    }
}

/// The kind of the failure a [`RuntimeError`] is, from the variant itself
/// rather than from the start of its text. Only the variants recorded as an
/// `error` status have one: a cancellation, a timeout and a shed are told by
/// their status. Beside the runtime's error type rather than with the failure
/// classification (`oxy_custom_apps_runtime::failure_signal`, custom-apps
/// split C8-prep), which names no part of the V8 runtime.
fn error_kind_of(error: &RuntimeError) -> Option<HostErrorKind> {
    match error {
        RuntimeError::Js(_) => Some(HostErrorKind::Threw),
        RuntimeError::Internal(_) => Some(HostErrorKind::Internal),
        RuntimeError::OutOfMemory => Some(HostErrorKind::MemoryLimit),
        RuntimeError::SandboxCrashed(_) => Some(HostErrorKind::SandboxCrashed),
        RuntimeError::SandboxProtocol(_) => Some(HostErrorKind::SandboxProtocol),
        RuntimeError::Cancelled
        | RuntimeError::Timeout
        | RuntimeError::CpuLimit { .. }
        | RuntimeError::Overloaded => None,
    }
}

#[cfg(test)]
#[path = "run_outcome_tests.rs"]
mod tests;
