//! What reaches Sentry when an `OxyError` leaves a handler, asserted through
//! the REAL pieces: `oxy_shared`'s `From<OxyError> for StatusCode` (what every
//! handler's `?` and `oxy_authn::middleware` call), the layer `oxy-server`'s
//! `logging` installs (`sentry_tracing_layer()` bounded at `WARN`), and the
//! client options `init_sentry` uses, `before_send` included.
//!
//! Moved here from `oxy_shared::errors` when that kernel crate stopped calling
//! `sentry::capture_error` and began reporting through `tracing`: the old test
//! read the direct capture with no layer installed, so it could no longer see
//! the report at all. Here it sees what production sends, which is the claim.
//!
//! A fault files TWO events, as it always has in production: the
//! `Error occurred` `error!` line (a message issue, grouped per call site) and
//! the exception issue that used to be the direct capture. The old test counted
//! one because, with no layer installed, the first never reached its client.

use http::StatusCode;
use oxy_shared::errors::OxyError;
use oxy_shared::semantic_error::SemanticLayerError;
use sentry::protocol::{Context, Event};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::Layer;
use tracing_subscriber::layer::SubscriberExt;

use super::{TRACING_FIELDS_CONTEXT, client_options};
use crate::sentry_filter::sentry_tracing_layer;
use crate::sentry_filter::{Disposition, sentry_disposition};

/// Run `f` under the shipped Sentry layer and client options; return what the
/// client would have sent.
fn captured(f: impl FnOnce()) -> Vec<Event<'static>> {
    sentry::test::with_captured_events_options(
        || {
            let layer = sentry_tracing_layer().with_filter(LevelFilter::WARN);
            let subscriber = tracing_subscriber::registry().with(layer);
            tracing::subscriber::with_default(subscriber, f);
        },
        client_options("test".to_string(), "oxy@test".to_string()),
    )
}

/// The one event carrying an exception, which is the report itself.
fn the_report(events: &[Event<'static>]) -> Event<'static> {
    let reports: Vec<_> = events
        .iter()
        .filter(|event| !event.exception.values.is_empty())
        .collect();
    assert_eq!(reports.len(), 1, "exactly one exception event: {events:?}");
    reports[0].clone()
}

fn tracing_field<'a>(event: &'a Event<'static>, key: &str) -> Option<&'a serde_json::Value> {
    match event.contexts.get(TRACING_FIELDS_CONTEXT) {
        Some(Context::Other(fields)) => fields.get(key),
        _ => None,
    }
}

/// A 401 the caller asked for files no issue, while a fault of ours still
/// does — with its message, its category tag and its level.
///
/// Asserted through the real conversion rather than a predicate. The
/// conversion is what every handler and `oxy_authn::middleware` actually call,
/// and the failure this pins is a predicate that agrees while the call site
/// reports anyway.
#[test]
fn an_authentication_failure_files_no_issue_and_a_server_fault_still_does() {
    let refusals = captured(|| {
        for message in [
            "Invalid API key",
            "No API key found in headers",
            "Missing or invalid authentication header",
        ] {
            assert_eq!(
                StatusCode::from(OxyError::AuthenticationError(message.to_string())),
                StatusCode::UNAUTHORIZED,
                "{message}"
            );
        }
    });
    assert!(refusals.is_empty(), "{refusals:?}");

    // Not a restatement: the same conversion still reports what IS ours.
    let ours = captured(|| {
        assert_eq!(
            StatusCode::from(OxyError::DBError("pool timed out".to_string())),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    });
    assert_eq!(ours.len(), 2, "the log line and the report: {ours:?}");

    let line = ours
        .iter()
        .find(|event| event.exception.values.is_empty())
        .expect("the `Error occurred` line is an issue too, as before");
    assert_eq!(
        line.message.as_deref(),
        Some("Error occurred: pool timed out")
    );
    assert_eq!(line.level, sentry::Level::Error);

    let report = the_report(&ours);
    assert_eq!(report.level, sentry::Level::Error);
    assert_eq!(
        report.tags.get("error_category").map(String::as_str),
        Some("database")
    );
    let exceptions = &report.exception.values;
    assert_eq!(exceptions.len(), 1, "{exceptions:?}");
    assert_eq!(exceptions[0].ty, "DBError");
    assert_eq!(exceptions[0].value.as_deref(), Some("pool timed out"));
    // No message beside the chain, so sentry-tracing adds no synthetic
    // wrapper: the issue is titled by the error, as `capture_error`'s was.
    assert!(report.message.is_none(), "{report:?}");
    assert!(
        tracing_field(&report, "oxy.sentry_level").is_none(),
        "before_send consumes the level field: {report:?}"
    );
}

/// A client-side error is still an issue, filed at `warning` as the direct
/// capture filed it, and its source chain arrives whole.
#[test]
fn a_client_side_error_files_a_warning_issue_with_its_chain() {
    let events = captured(|| {
        assert_eq!(
            StatusCode::from(OxyError::SemanticLayerError(
                SemanticLayerError::ValidationError("bad measure".to_string())
            )),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    });
    let report = the_report(&events);
    assert_eq!(report.level, sentry::Level::Warning);
    assert_eq!(
        report.tags.get("error_category").map(String::as_str),
        Some("semantic_validation")
    );
    let chain: Vec<_> = report
        .exception
        .values
        .iter()
        .map(|exception| exception.ty.as_str())
        .collect();
    assert_eq!(chain, ["ValidationError", "SemanticLayerError"]);

    let events = captured(|| {
        assert_eq!(
            StatusCode::from(OxyError::ValidationError("bad input".to_string())),
            StatusCode::BAD_REQUEST
        );
    });
    let report = the_report(&events);
    assert_eq!(report.level, sentry::Level::Warning);
    assert_eq!(
        report.tags.get("error_category").map(String::as_str),
        Some("validation")
    );
}

/// A value only the issue's extras ever carried, so it can be looked for on
/// every other surface.
const PARAM: &str = "{\"sql\":\"select ssn from tenant_people\"}";

fn tool_call_error() -> OxyError {
    OxyError::ToolCallError {
        call_id: "call-1".to_string(),
        handle: "execute_sql".to_string(),
        param: PARAM.to_string(),
        msg: "boom".to_string(),
    }
}

/// The context the direct capture put in `extra` still travels with the issue.
#[test]
fn a_tool_call_failure_carries_its_call() {
    let events = captured(|| {
        assert_eq!(
            StatusCode::from(tool_call_error()),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    });
    let report = the_report(&events);
    let chain: Vec<_> = report
        .exception
        .values
        .iter()
        .map(|exception| (exception.ty.as_str(), exception.value.as_deref()))
        .collect();
    assert_eq!(
        chain,
        [(
            "ToolCallError",
            Some("Error when calling execute_sql:\nboom")
        )]
    );
    assert_eq!(report.level, sentry::Level::Error);
    assert_eq!(
        report.tags.get("error_category").map(String::as_str),
        Some("tool_call")
    );
    for (key, value) in [
        ("call_id", "call-1"),
        ("handle", "execute_sql"),
        ("param", PARAM),
    ] {
        assert_eq!(
            tracing_field(&report, key).and_then(|v| v.as_str()),
            Some(value),
            "{key}: {report:?}"
        );
    }
    assert!(tracing_field(&report, "filter_name").is_none());
}

/// The report is an issue and nothing else on Sentry: no breadcrumb, no Logs
/// copy. Its extras were only ever an issue's, and a Log carries no scope tag,
/// so on a custom-app request barrier 2 could not have held a Logs copy back.
#[test]
fn the_report_is_an_issue_only() {
    let report_target = oxy_shared::errors::SENTRY_REPORT_TARGET;
    assert_eq!(
        sentry_disposition(report_target, &tracing::Level::ERROR),
        Disposition::EventOnly
    );
    let surfaces = Disposition::EventOnly.surfaces();
    assert!(surfaces.event && !surfaces.log && !surfaces.breadcrumb);
    // Only `error!` is ever emitted there; anything else is not a report.
    assert_eq!(
        sentry_disposition(report_target, &tracing::Level::WARN),
        Disposition::Drop
    );
}

/// End to end on the Logs surface: the `Error occurred` line still reaches
/// Sentry Logs (the positive control, so the absence below is not vacuous),
/// and no Log carries the tool call's `param`.
#[test]
fn sentry_logs_never_see_the_reports_extras() {
    use sentry::protocol::{EnvelopeItem, ItemContainer};

    let envelopes = sentry::test::with_captured_envelopes_options(
        || {
            let layer = sentry_tracing_layer().with_filter(LevelFilter::WARN);
            let subscriber = tracing_subscriber::registry().with(layer);
            tracing::subscriber::with_default(subscriber, || {
                assert_eq!(
                    StatusCode::from(tool_call_error()),
                    StatusCode::INTERNAL_SERVER_ERROR
                );
            });
        },
        client_options("test".to_string(), "oxy@test".to_string()),
    );
    let logs: Vec<&sentry::protocol::Log> = envelopes
        .iter()
        .flat_map(|envelope| envelope.items())
        .filter_map(|item| match item {
            EnvelopeItem::ItemContainer(ItemContainer::Logs(logs)) => Some(logs.iter()),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(logs.len(), 1, "only the `Error occurred` line: {logs:?}");
    assert!(logs[0].body.starts_with("Error occurred: "), "{logs:?}");
    let sent = serde_json::to_string(&logs).expect("logs serialize");
    assert!(!sent.contains("tenant_people"), "{sent}");
    assert!(!sent.contains("call-1"), "{sent}");
}

/// Records the target of every event a filter lets through.
#[derive(Clone, Default)]
struct Seen(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

impl<S: tracing::Subscriber> Layer<S> for Seen {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        self.0
            .lock()
            .unwrap()
            .push(event.metadata().target().to_string());
    }
}

/// The filter every non-Sentry sink is built through (stderr, the log file,
/// JSON, OTLP traces and logs) keeps the report out, even when the operator's
/// own directives ask for everything, and keeps the `Error occurred` line.
#[test]
fn no_other_sink_sees_the_report() {
    for directives in [
        crate::directives_for_level("warn"),
        "trace".to_string(),
        "oxy_shared=trace,oxy_shared::errors=trace".to_string(),
    ] {
        let seen = Seen::default();
        let filter = crate::sink_filter(&directives);
        let subscriber = tracing_subscriber::registry().with(seen.clone().with_filter(filter));
        tracing::subscriber::with_default(subscriber, || {
            assert_eq!(
                StatusCode::from(tool_call_error()),
                StatusCode::INTERNAL_SERVER_ERROR
            );
        });
        assert_eq!(
            seen.0.lock().unwrap().clone(),
            vec!["oxy_shared::errors".to_string()],
            "{directives}"
        );
    }
}
