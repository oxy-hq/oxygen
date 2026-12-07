//! The failure classification against the runtime's own text: the cases that
//! name [`RuntimeError`], which stayed with the V8 runtime when the
//! classification went down to `oxy_custom_apps_runtime::{failure_signal,
//! host_error}` (custom-apps split C8-prep).

use oxy_custom_apps_runtime::failure_signal::Failure;
use oxy_custom_apps_runtime::host_error::HostError;

use super::RuntimeError;
use super::error_kind_of;

/// Load shedding is the platform working as designed. Through the generic
/// `error` path it raised a `Failure`, which marks the invocation span
/// ERROR, writes a WARN on `oxy::app_function` and **pages** — reporting a
/// capacity decision as the app failing, precisely when the fleet is
/// busiest and a page storm is least welcome.
#[test]
fn a_shed_invocation_raises_no_failure_signal() {
    assert_eq!(
        Failure::of(
            "shed",
            0,
            Some(&RuntimeError::Overloaded.to_string()),
            None,
            None,
        ),
        None,
        "a shed must not page, mark the span ERROR, or dent the app's rate"
    );
}

/// The heap ceiling exists to make a tenant's runaway allocation
/// *attributable*. Falling through to the `platform` default inverted that
/// — on-call would see an Oxy fault for the one failure that is squarely
/// the app's.
///
/// Driven from the real `Display` string rather than a copy of it: the
/// prefix match is coupled to that text, and a reworded error would
/// otherwise silently reclassify to `platform` with every test still green.
#[test]
fn an_out_of_memory_error_is_attributed_to_the_app() {
    let message = RuntimeError::OutOfMemory.to_string();
    let failure = Failure::of("error", 0, Some(&message), None, None).expect("an OOM is a failure");
    assert_eq!(
        failure.kind, "exceeded_memory",
        "a heap breach must not read as a platform fault"
    );
}

/// The kind a run outcome carries for a [`RuntimeError`] is the one the
/// text of that error parses to, for every variant recorded as an `error`
/// — and there is none for the three told by their status.
#[test]
fn the_kind_a_runtime_error_carries_matches_its_text() {
    for error in [
        RuntimeError::Js("TypeError: x".into()),
        RuntimeError::Internal("bootstrap failed".into()),
        RuntimeError::OutOfMemory,
    ] {
        let typed = error_kind_of(&error).expect("an error status carries a kind");
        assert_eq!(typed, HostError::from(error.to_string()).kind, "{error}");
    }
    for error in [
        RuntimeError::Cancelled,
        RuntimeError::Timeout,
        RuntimeError::Overloaded,
    ] {
        assert_eq!(error_kind_of(&error), None, "{error}");
    }
}

/// The runtime's own `Display` is the same sentence (`RuntimeError`'s
/// `#[error(..)]` strings), so the two owners cannot drift apart.
#[test]
fn the_invocation_kinds_render_what_the_runtime_error_renders() {
    assert_eq!(
        HostError::threw("TypeError: x is undefined").to_string(),
        RuntimeError::Js("TypeError: x is undefined".into()).to_string()
    );
    assert_eq!(
        HostError::internal("isolate thread vanished").to_string(),
        RuntimeError::Internal("isolate thread vanished".into()).to_string()
    );
    assert_eq!(
        HostError::memory_limit().to_string(),
        RuntimeError::OutOfMemory.to_string()
    );
}
