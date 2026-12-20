use std::sync::{Arc, Mutex};

use opentelemetry::KeyValue;
use opentelemetry::metrics::MeterProvider as _;
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::metrics::SdkMeterProvider;
use tracing::field::{Field, Visit};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::{Context, SubscriberExt};

use super::*;
use crate::metrics::{Instruments, SharedManualReader, exposition, provider_builder};

#[test]
fn a_label_budget_admits_up_to_its_cap_and_never_evicts() {
    let budget = LabelBudget::new("app", 2);
    assert!(budget.admit("a"));
    assert!(budget.admit("b"));
    assert!(!budget.admit("c"), "past the cap a NEW value must fold");
    // An admitted value stays admitted, so its series never flips between
    // its own label and __other__ inside one process lifetime.
    assert!(budget.admit("a"));
    assert!(budget.admit("b"));
    assert!(!budget.admit("c"), "and a folded value stays folded");
    assert_eq!(budget.used(), 2);
}

/// The whole point of replacing the watchlist: an app is labelled by its id
/// with nothing configured. The watchlist's default was "fold everything",
/// which left every per-app panel empty in every environment.
#[test]
fn apps_and_functions_are_labelled_by_default() {
    let app = "0f8fad5b-d9cb-469f-a165-70867728950e";
    assert_eq!(app_label(app), app);
    assert_eq!(function_label(app, "handler"), "handler");
}

#[test]
fn the_function_budget_is_per_app_function_pair() {
    // Two apps that both export `handler` are two sets of series, so they
    // must cost two slots — and must not collide into one key.
    assert_ne!(
        function_key("app-a", "handler"),
        function_key("app-b", "handler")
    );
    assert_ne!(function_key("ab", "c"), function_key("a", "bc"));
}

#[test]
fn the_budgets_are_what_prod_needs() {
    // 79 apps had traffic across pods on 2026-12-20: the budget is above it
    // with room, and a function budget is at least twice the app budget.
    assert_eq!(MAX_LABELLED_APPS, 256);
    assert_eq!(MAX_LABELLED_FUNCTIONS, 512);
}

/// Collects every WARN event's fields as `name=value` text.
#[derive(Clone, Default)]
struct Warnings(Arc<Mutex<Vec<String>>>);

struct Fields(String);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.push_str(&format!("{}={value:?} ", field.name()));
    }
}

impl<S: tracing::Subscriber> Layer<S> for Warnings {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        if *event.metadata().level() == tracing::Level::WARN {
            let mut fields = Fields(String::new());
            event.record(&mut fields);
            self.0.lock().unwrap().push(fields.0);
        }
    }
}

#[test]
fn the_first_fold_of_each_axis_warns_once() {
    let warnings = Warnings::default();
    let subscriber = tracing_subscriber::registry().with(warnings.clone());
    tracing::subscriber::with_default(subscriber, || {
        let apps = LabelBudget::new("app", 1);
        let functions = LabelBudget::new("function", 1);
        assert!(apps.admit("a"));
        assert!(functions.admit("f"));
        assert!(
            warnings.0.lock().unwrap().is_empty(),
            "no warning while the budget holds"
        );
        for value in ["b", "c", "d"] {
            assert!(!apps.admit(value));
        }
        assert_eq!(
            warnings.0.lock().unwrap().len(),
            1,
            "one warning, not one per fold"
        );
        assert!(!functions.admit("g"));
        assert!(!functions.admit("h"));
    });
    let seen = warnings.0.lock().unwrap();
    assert_eq!(seen.len(), 2, "one per axis: {seen:?}");
    assert!(
        seen[0].contains("axis=\"app\"") && seen[0].contains("first_folded=\"b\""),
        "{seen:?}"
    );
    assert!(seen[1].contains("axis=\"function\""), "{seen:?}");
}

fn resource() -> Resource {
    Resource::builder_empty()
        .with_attributes([KeyValue::new("service.name", "oxy-serve")])
        .build()
}

/// The value of the one series of `metric` carrying `axis`.
fn gauge(body: &str, metric: &str, axis: &str) -> Option<u64> {
    let want = format!("axis=\"{axis}\"");
    body.lines()
        .filter(|l| l.starts_with(metric) && l.contains(&want))
        .find_map(|l| l.rsplit(' ').next()?.parse().ok())
}

#[test]
fn the_budget_gauges_say_how_much_is_spent_and_what_the_limit_is() {
    // Spend one slot on each axis in this process's own budget.
    let app = format!("gauge-test-{}", uuid_like());
    app_label(&app);
    function_label(&app, "tick");

    let reader = SharedManualReader::new();
    let provider = provider_builder(resource())
        .with_reader(reader.clone())
        .build();
    let _handles = observables(&provider.meter("test"));
    let body = exposition::render(&reader);

    assert_eq!(
        gauge(&body, "oxy_custom_app_label_budget_limit", "app"),
        Some(256),
        "{body}"
    );
    assert_eq!(
        gauge(&body, "oxy_custom_app_label_budget_limit", "function"),
        Some(512),
        "{body}"
    );
    let used_apps = gauge(&body, "oxy_custom_app_label_budget_used", "app").expect(&body);
    let used_functions = gauge(&body, "oxy_custom_app_label_budget_used", "function").expect(&body);
    assert!((1..=256).contains(&used_apps), "{used_apps}");
    assert!((1..=512).contains(&used_functions), "{used_functions}");
}

fn uuid_like() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

/// Record `sets` distinct request attribute sets, as the serve plane would for
/// that many apps, and render.
fn render_after_recording(
    provider: SdkMeterProvider,
    reader: &SharedManualReader,
    sets: usize,
) -> String {
    let instruments = Instruments::new(&provider.meter("test"));
    for i in 0..sets {
        instruments.custom_app_request_duration.record(
            0.01,
            &[
                KeyValue::new("oxy.org", "org"),
                KeyValue::new("oxy.app", format!("app-{i}")),
                KeyValue::new("oxy.kind", "html"),
                KeyValue::new("http.response.status_code", 200_i64),
            ],
        );
    }
    exposition::render(reader)
}

/// More than the SDK's default 2,000 attribute sets on one custom-app
/// instrument, through the provider setup production uses: none is folded into
/// the overflow series, and the histogram keeps its own buckets.
#[test]
fn a_custom_app_instrument_holds_more_than_the_sdk_default_without_overflow() {
    let sets = 3_000;
    assert!(sets > 2_000 && sets <= CUSTOM_APP_CARDINALITY_LIMIT);
    let reader = SharedManualReader::new();
    let provider = provider_builder(resource())
        .with_reader(reader.clone())
        .build();
    let body = render_after_recording(provider, &reader, sets);
    assert!(
        !body.contains("otel_metric_overflow"),
        "an attribute set was folded into the overflow series"
    );
    let counts = body
        .lines()
        .filter(|l| l.starts_with("oxy_custom_app_request_duration_seconds_count"))
        .count();
    assert_eq!(counts, sets, "one series per distinct set");
    assert!(
        body.contains("oxy_custom_app_request_duration_seconds_bucket{")
            && body.contains("le=\"0.005\""),
        "the view must not replace the histogram's buckets"
    );
}

/// The control: without the view the same recording overflows, so the test
/// above fails when the limit is not raised.
#[test]
fn without_the_view_the_same_recording_overflows() {
    let reader = SharedManualReader::new();
    let provider = SdkMeterProvider::builder()
        .with_resource(resource())
        .with_reader(reader.clone())
        .build();
    let body = render_after_recording(provider, &reader, 3_000);
    assert!(
        body.contains("otel_metric_overflow"),
        "{}",
        &body[..body.len().min(400)]
    );
}

#[test]
fn the_view_leaves_every_other_instrument_alone() {
    let reader = SharedManualReader::new();
    let provider = provider_builder(resource())
        .with_reader(reader.clone())
        .build();
    let counter = provider
        .meter("test")
        .u64_counter("oxy.other.thing")
        .build();
    for i in 0..2_500 {
        counter.add(1, &[KeyValue::new("n", i as i64)]);
    }
    let body = exposition::render(&reader);
    assert!(
        body.contains("otel_metric_overflow"),
        "other instruments keep the SDK default"
    );
}
