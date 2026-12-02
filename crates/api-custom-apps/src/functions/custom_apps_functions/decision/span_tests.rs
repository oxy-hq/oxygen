//! A loader's `ctx.log` lands under the span that opened the isolate (the decision run's),
//! not on a bare thread where the span collector drops it.

use std::sync::{Arc, Mutex};

use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::registry::LookupSpan;

use super::ctx_tests::ReadsHost;
use super::tests::open_with;
use super::{IsolateOpts, ReadCtx};

/// Every `function_log` event: its message and the name of the span it was emitted in.
#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<(String, Option<String>)>>>);

struct Message(String);

impl Visit for Message {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

impl<S: tracing::Subscriber + for<'a> LookupSpan<'a>> tracing_subscriber::Layer<S> for Logs {
    fn on_event(&self, event: &tracing::Event<'_>, ctx: Context<'_, S>) {
        if event.metadata().target() != "custom_app_function" {
            return;
        }
        let mut m = Message(String::new());
        event.record(&mut m);
        let span = ctx.event_span(event).map(|s| s.name().to_string());
        self.0.lock().unwrap().push((m.0, span));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_loader_log_lands_in_the_opening_span() {
    let logs = Logs::default();
    // Global: the isolate logs from a thread of its own. Nextest runs each test in its
    // own process, so nothing else shares this subscriber.
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(logs.clone()))
        .expect("the test's subscriber");
    let host = Arc::new(ReadsHost::default());
    let opts = IsolateOpts {
        seed: 3,
        heap_mb: 256,
        read_ctx: Some(ReadCtx::serving(host)),
    };
    let src =
        "export function currentParameters(ctx) { ctx.log('read the settings'); return null; }";
    let iso = tracing::info_span!("decision_run").in_scope(|| open_with(src, opts));
    iso.call_json("currentParameters", "[]".into())
        .expect("it answers");
    let seen = logs.0.lock().unwrap().clone();
    assert_eq!(
        seen,
        [(
            "read the settings".to_string(),
            Some("decision_run".to_string())
        )]
    );
}
