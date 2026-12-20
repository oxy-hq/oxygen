//! A sink's filter that is asked again for every event and span.
//!
//! tracing-subscriber keeps each per-layer filter's verdict in a thread-local
//! between the question (`enabled`) and the event it was asked about, and the
//! event clears it. A question that no event follows leaves the verdict
//! behind. The `log` crate's bridge asks exactly that way (`log_enabled!`),
//! and sqlx asks it after every statement while statement logging is on, which
//! it is whenever any layer accepts `debug` (the trace store's default).
//!
//! The next event on that thread then met the old "no". A callsite every
//! filter accepts is cached as `Interest::always` and skips the question, so
//! nothing replaced the verdict and each sink dropped the event. Only `warn!`
//! and `error!` are accepted by every filter (Sentry's stops at `WARN`), so
//! the lines lost were the ones logged straight after a statement to say it
//! went wrong. Found on a box, 2026-12-19: the queue's "database is reachable
//! again" warning reached neither stderr nor the log file on 0 of 7 recoveries.
//!
//! [`FreshVerdict`] answers `sometimes` where its filter would answer
//! `always`. One such filter in the stack makes the combined interest
//! `sometimes`, so every event and span asks first and every filter's verdict
//! is written fresh. `never` stays `never`: a callsite nobody wants still
//! costs nothing. What it costs: one pass over the filters per `warn!`,
//! `error!` and span that every sink accepts; everything below `WARN` paid
//! that already.

use tracing::level_filters::LevelFilter;
use tracing::subscriber::Interest;
use tracing::{Event, Metadata, span};
use tracing_subscriber::layer::{Context, Filter};

/// `F`, asked again for every event and span (see the module).
pub struct FreshVerdict<F>(F);

impl<F> FreshVerdict<F> {
    pub fn new(filter: F) -> Self {
        Self(filter)
    }
}

impl<S, F: Filter<S>> Filter<S> for FreshVerdict<F> {
    fn enabled(&self, meta: &Metadata<'_>, cx: &Context<'_, S>) -> bool {
        self.0.enabled(meta, cx)
    }

    fn callsite_enabled(&self, meta: &'static Metadata<'static>) -> Interest {
        let interest = self.0.callsite_enabled(meta);
        if interest.is_always() {
            Interest::sometimes()
        } else {
            interest
        }
    }

    fn event_enabled(&self, event: &Event<'_>, cx: &Context<'_, S>) -> bool {
        self.0.event_enabled(event, cx)
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        self.0.max_level_hint()
    }

    fn on_new_span(&self, attrs: &span::Attributes<'_>, id: &span::Id, ctx: Context<'_, S>) {
        self.0.on_new_span(attrs, id, ctx);
    }

    fn on_record(&self, id: &span::Id, values: &span::Record<'_>, ctx: Context<'_, S>) {
        self.0.on_record(id, values, ctx);
    }

    fn on_enter(&self, id: &span::Id, ctx: Context<'_, S>) {
        self.0.on_enter(id, ctx);
    }

    fn on_exit(&self, id: &span::Id, ctx: Context<'_, S>) {
        self.0.on_exit(id, ctx);
    }

    fn on_close(&self, id: span::Id, ctx: Context<'_, S>) {
        self.0.on_close(id, ctx);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tracing::callsite::{Callsite, Identifier};
    use tracing::field::FieldSet;
    use tracing::metadata::Kind;
    use tracing::{Level, Subscriber};
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::{EnvFilter, Layer, Registry};

    use super::*;

    #[derive(Clone, Default)]
    struct Seen(Arc<Mutex<Vec<String>>>);

    impl Seen {
        fn lines(&self) -> Vec<String> {
            self.0.lock().unwrap().clone()
        }
    }

    impl<S: Subscriber> Layer<S> for Seen {
        fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
            let meta = event.metadata();
            self.0
                .lock()
                .unwrap()
                .push(format!("{}:{}", meta.target(), meta.level()));
        }
    }

    type Boxed = Box<dyn Layer<Registry> + Send + Sync>;

    /// The server's stack, by filter: Sentry at `WARN`, a sink at the default
    /// `warn` directives, the trace store at `debug` with the framework quiet.
    fn stack(sentry: Seen, sink: Seen, store: Seen) -> impl Subscriber {
        let layers: Vec<Boxed> = vec![
            Box::new(sentry.with_filter(LevelFilter::WARN)),
            Box::new(sink.with_filter(crate::sink_filter(&crate::directives_for_level("warn")))),
            Box::new(store.with_filter(EnvFilter::new("debug,sqlx=warn"))),
        ];
        tracing_subscriber::registry().with(layers)
    }

    struct LogRecord;
    static LOG_RECORD: LogRecord = LogRecord;
    static STATEMENT: Metadata<'static> = Metadata::new(
        "log record",
        "sqlx::query",
        Level::INFO,
        None,
        None,
        None,
        FieldSet::new(&[], Identifier(&LOG_RECORD)),
        Kind::EVENT,
    );
    impl Callsite for LogRecord {
        fn set_interest(&self, _: Interest) {}
        fn metadata(&self) -> &Metadata<'_> {
            &STATEMENT
        }
    }

    /// What `log::log_enabled!(target: "sqlx::query", Level::Info)` does
    /// through tracing-log's `LogTracer`: asks the subscriber, logs nothing.
    fn ask_like_sqlx_after_a_statement() {
        tracing::dispatcher::get_default(|dispatch| dispatch.enabled(&STATEMENT));
    }

    #[test]
    fn a_warning_logged_straight_after_a_statement_reaches_every_sink() {
        let (sentry, sink, store) = (Seen::default(), Seen::default(), Seen::default());
        let _guard =
            tracing::subscriber::set_default(stack(sentry.clone(), sink.clone(), store.clone()));

        ask_like_sqlx_after_a_statement();
        tracing::warn!(target: "background", "the database is reachable again");

        let want = vec!["background:WARN".to_string()];
        assert_eq!(sink.lines(), want, "the log sink");
        assert_eq!(sentry.lines(), want, "Sentry");
        assert_eq!(store.lines(), want, "the trace store");
    }

    #[test]
    fn a_question_only_some_filters_accept_does_not_cost_the_others_the_next_line() {
        let (sentry, sink, store) = (Seen::default(), Seen::default(), Seen::default());
        let _guard =
            tracing::subscriber::set_default(stack(sentry.clone(), sink.clone(), store.clone()));

        // Only the trace store accepts `info`, and no event follows.
        let _ = tracing::enabled!(target: "oxy::somewhere", Level::INFO);
        tracing::error!(target: "oxy::somewhere", "it failed");

        let want = vec!["oxy::somewhere:ERROR".to_string()];
        assert_eq!(sink.lines(), want, "the log sink");
        assert_eq!(sentry.lines(), want, "Sentry");
        assert_eq!(store.lines(), want, "the trace store");
    }

    #[test]
    fn a_callsite_nobody_wants_is_still_never_asked_about() {
        struct Counting(Arc<Mutex<usize>>);
        impl<S> Filter<S> for Counting {
            fn enabled(&self, _: &Metadata<'_>, _: &Context<'_, S>) -> bool {
                *self.0.lock().unwrap() += 1;
                false
            }
            fn callsite_enabled(&self, _: &'static Metadata<'static>) -> Interest {
                Interest::never()
            }
        }
        let asked = Arc::new(Mutex::new(0));
        let layers: Vec<Boxed> = vec![Box::new(
            Seen::default().with_filter(FreshVerdict::new(Counting(asked.clone()))),
        )];
        let _guard = tracing::subscriber::set_default(tracing_subscriber::registry().with(layers));

        for _ in 0..3 {
            tracing::debug!(target: "oxy::hot_path", "nobody reads this");
        }

        assert_eq!(*asked.lock().unwrap(), 0);
    }
}
