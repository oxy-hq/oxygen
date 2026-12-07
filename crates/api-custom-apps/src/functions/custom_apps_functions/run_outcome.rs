//! How one run ended, as every door records it (`RunOutcome`), and the
//! settling of the isolate's result into it, out of `run_with_runtime_inner`.

use oxy_shared::read_plane::ReadSet;
use uuid::Uuid;

use super::runtime::{FnResponse, FunctionHost, RuntimeError};
use oxy_custom_apps_runtime::failure_signal;
use oxy_custom_apps_runtime::host_error::HostErrorKind;

/// Outcome of a run:
/// `(status_str, error, body, http_status, host_call, error_kind, read_set)`.
///
/// SEVEN elements; [`backend_error`] builds this tuple too, so widening it
/// means widening there.
///
/// The fourth element is the status the FUNCTION returned, which used to be
/// dropped here — `run_with_runtime` matched on `Ok(resp)` and kept only
/// `resp.body`, and the SSE framing hardcoded 200. So every rejection a
/// function expressed arrived as a success and clients had to infer it from the
/// body's shape.
///
/// The fifth is the first `ctx.*` call that failed in a way that pages. A
/// handler that catches that failure and answers 2xx looks like a success in
/// every other element, so without it such an invocation never paged.
///
/// The sixth is the typed kind of the text in the second, when the failure has
/// one: what stores `error_kind` on the row and what
/// [`failure_signal::Failure::of`] reads before it reads the text. `None` for
/// every status that is not an `error`, whose kind needs no text.
///
/// The seventh is what a `readOnly` function read (`host::read_record`):
/// `Some` exactly when the function declares `readOnly`, `None` for every
/// other run and for one that never reached the isolate. `pipeline::record`
/// keeps it on `Recorded::read_set`.
pub(super) type RunOutcome = (
    &'static str,
    Option<String>,
    String,
    u16,
    Option<failure_signal::HostCallFailure>,
    Option<HostErrorKind>,
    Option<ReadSet>,
);

/// A run that failed on the platform's side before the isolate answered.
pub(super) fn backend_error(message: String) -> RunOutcome {
    (
        "error",
        Some(message),
        String::new(),
        // No response, so no status — matching the error arms below. The
        // error framing carries this outcome, so the value is never read.
        0u16,
        // No isolate, so no host call to have failed.
        None,
        Some(HostErrorKind::Backend),
        None,
    )
}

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
        RuntimeError::Cancelled | RuntimeError::Timeout | RuntimeError::Overloaded => None,
    }
}

#[cfg(test)]
#[path = "run_outcome_tests.rs"]
mod tests;
