//! The broker's read-only gate (hook H1 of the function read plane): a
//! function whose manifest entry declares `"readOnly": true` may only read.
//!
//! Every op it calls is classed by `read_plane::read_class`, a `fetch` by its
//! method (`fetch_read_class`). A side effect is refused before the host sees
//! it, with a `ReadOnlyFunction` error. Anything else goes on, its class noted
//! on the run's recorder: a bounded read caps the result's age, an
//! uncacheable one marks the result. The refusal fails closed: a `fetch`
//! whose method is not a string is not a `GET`.
//!
//! A function that does not declare `readOnly` passes untouched. The OLTP
//! guard (a single read, on a read-only session, in a `READ ONLY`
//! transaction) stays on underneath for one that does (`host/oltp_guard`).

use super::host_call::HostCall;
use oxy_custom_apps_runtime::env_policy::HostOp;
use oxy_custom_apps_runtime::function_host::FunctionHost;
use oxy_custom_apps_runtime::host_error::HostError;
use oxy_custom_apps_runtime::read_plane::class::ReadClass;
use oxy_custom_apps_runtime::read_plane::class::fetch_read_class;
use oxy_custom_apps_runtime::read_plane::class::read_class;
use oxy_custom_apps_runtime::read_plane::recorder::READ_ONLY_FUNCTION;

/// `Err` when a `readOnly` function's `call` (op `op`) would write or send.
pub(super) fn refuse_side_effect(
    call: &HostCall,
    op: HostOp,
    host: &dyn FunctionHost,
) -> Result<(), HostError> {
    if !host.capabilities().is_read_only() {
        return Ok(());
    }
    match class_of(call, op) {
        ReadClass::SideEffect => Err(read_only_refusal(call)),
        class => {
            if let Some(recorder) = host.read_recorder() {
                recorder.note_class(class);
            }
            Ok(())
        }
    }
}

/// What `call` is to a read-only function: its op's class, refined by the
/// method for a `fetch`.
fn class_of(call: &HostCall, op: HostOp) -> ReadClass {
    match call {
        HostCall::Fetch { init, .. } => match fetch_method(init) {
            Some(method) => fetch_read_class(method),
            None => ReadClass::SideEffect,
        },
        _ => read_class(op),
    }
}

/// A `fetch`'s method as the host reads it (`GET` when absent); `None` when
/// it is not a string.
fn fetch_method(init: &serde_json::Value) -> Option<&str> {
    match init.get("method") {
        None | Some(serde_json::Value::Null) => Some("GET"),
        Some(method) => method.as_str(),
    }
}

/// The refusal a `readOnly` function sees for a write or a send. The isolate
/// puts the op's name in front (`ops::reply_json`).
fn read_only_refusal(call: &HostCall) -> HostError {
    let what = match call {
        HostCall::Fetch { init, .. } => format!(
            "a fetch with method {}",
            fetch_method(init).unwrap_or("(not a string)")
        ),
        _ => "this call".to_string(),
    };
    HostError::backend(format!(
        "{READ_ONLY_FUNCTION}: {what} is not allowed in a function that declares \
         \"readOnly\": true in oxy-app.json, which may only read. Move the write or \
         send to a function that is not readOnly"
    ))
}
