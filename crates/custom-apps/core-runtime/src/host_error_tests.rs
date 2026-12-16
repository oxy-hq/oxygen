//! One test per kind: the rendered text is the literal the SDK contract and
//! the classifiers pin, and the constructor's kind is the kind that text
//! parses to — the typed route and the prefix fallback agree.

use super::*;

/// The kind the string's head names, as an untyped string would get it.
fn parsed(error: &HostError) -> HostErrorKind {
    HostError::from(error.to_string()).kind
}

#[test]
fn capability_missing_renders_the_hosts_words_for_every_labelled_area() {
    for (area, label) in [
        (CapabilityArea::Email, "EmailCapabilityMissing"),
        (CapabilityArea::Notify, "NotifyCapabilityMissing"),
        (CapabilityArea::Org, "OrgCapabilityMissing"),
        (CapabilityArea::Platform, "PlatformCapabilityMissing"),
        (CapabilityArea::Storage, "StorageCapabilityMissing"),
        (CapabilityArea::Oltp, "OltpCapabilityMissing"),
        (CapabilityArea::Airhouse, "AirhouseCapabilityMissing"),
        (CapabilityArea::Events, "EventsCapabilityMissing"),
        (CapabilityArea::Apps, "AppsCapabilityMissing"),
        (CapabilityArea::Llm, "LlmCapabilityMissing"),
    ] {
        let text = format!("{label}: this function has not declared the `x` capability");
        let error = HostError::capability_missing(area, text.clone());
        assert_eq!(error.to_string(), text, "{area:?}");
        assert!(error.to_string().starts_with(&format!("{label}: ")));
        assert_eq!(parsed(&error), error.kind, "{area:?}");
        assert_eq!(
            area.label().map(|a| format!("{a}CapabilityMissing")),
            Some(label.to_string())
        );
    }
}

#[test]
fn the_secrets_gate_has_no_label_and_still_parses_to_its_kind() {
    let error = HostError::capability_missing(
        CapabilityArea::Secrets,
        "ctx.secrets.set: this function has not declared the `secrets.write` \
         capability (add it to oxy-app.json to permit writes)",
    );
    assert_eq!(CapabilityArea::Secrets.label(), None);
    assert_eq!(parsed(&error), error.kind);
}

#[test]
fn held_renders_the_environments_label_and_words() {
    let text = "HeldInStaging: ctx.warehouse.insert was not performed.";
    let error = HostError::held(text);
    assert_eq!(error, text);
    assert_eq!(error.kind, HostErrorKind::Held);
    assert_eq!(parsed(&error), HostErrorKind::Held);
}

#[test]
fn refused_renders_the_environments_label_and_words() {
    let text = "EnvironmentRefused: ctx.fetch is refused in the staging environment: x.";
    let error = HostError::refused(text);
    assert_eq!(error, text);
    assert_eq!(error.kind, HostErrorKind::Refused);
    assert_eq!(parsed(&error), HostErrorKind::Refused);
}

#[test]
fn backend_keeps_the_text_and_is_what_an_unlabelled_string_parses_to() {
    let error = HostError::backend("unknown op 'rename'");
    assert_eq!(error, "unknown op 'rename'");
    assert_eq!(error.kind, HostErrorKind::Backend);
    assert_eq!(parsed(&error), HostErrorKind::Backend);
    assert_eq!(
        HostError::from("no colon here").kind,
        HostErrorKind::Backend
    );
}

#[test]
fn threw_renders_function_threw() {
    let error = HostError::threw("TypeError: x is undefined");
    assert_eq!(error, "function threw: TypeError: x is undefined");
    assert_eq!(parsed(&error), HostErrorKind::Threw);
}

#[test]
fn internal_renders_internal_runtime_error() {
    let error = HostError::internal("isolate thread vanished");
    assert_eq!(error, "internal runtime error: isolate thread vanished");
    assert_eq!(parsed(&error), HostErrorKind::Internal);
}

#[test]
fn memory_limit_renders_its_whole_text() {
    let error = HostError::memory_limit();
    assert_eq!(error, "function exceeded its memory limit");
    assert_eq!(parsed(&error), HostErrorKind::MemoryLimit);
}

#[test]
fn a_label_inside_a_thrown_message_does_not_retype_it() {
    // The function threw an error that quotes a host refusal: still `Threw`.
    let error = HostError::from("function threw: HeldInStaging: ctx.fetch was not performed.");
    assert_eq!(error.kind, HostErrorKind::Threw);
}

#[test]
fn a_string_converts_without_changing_a_byte() {
    for text in [
        "HeldInStaging: x",
        "EnvironmentRefused: x",
        "OltpCapabilityMissing: x",
        "StorageCapabilityMissing: x",
        "ctx.org.people is not available in this host",
        "",
    ] {
        assert_eq!(HostError::from(text).to_string(), text);
        assert_eq!(HostError::from(text.to_string()).as_str(), text);
    }
}

/// A sandbox child's end reads back as its own kind from the text a run row
/// stores, and records as its own `error.type`, not as `internal`.
#[test]
fn a_sandbox_crash_and_a_protocol_break_are_their_own_kinds() {
    use crate::failure_signal::label_of_kind;
    use crate::function_ctx::RuntimeError;
    for (error, kind, label) in [
        (
            RuntimeError::SandboxCrashed("killed by signal 11".into()),
            HostErrorKind::SandboxCrashed,
            "sandbox_crashed",
        ),
        (
            RuntimeError::SandboxProtocol("an unknown call id".into()),
            HostErrorKind::SandboxProtocol,
            "sandbox_protocol",
        ),
    ] {
        let parsed = HostError::from(error.to_string()).kind;
        assert_eq!(parsed, kind, "{error}");
        assert_eq!(label_of_kind(parsed), label);
        let failure =
            crate::failure_signal::seeded_error_kind("error", 0, Some(&error.to_string()));
        assert_eq!(failure, Some(label), "{error}");
    }
}
