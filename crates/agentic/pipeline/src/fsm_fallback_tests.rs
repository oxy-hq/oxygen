//! The `fsm_fallback` count: what one event carries. The pick sites' exactly-once tests
//! sit beside their sites (`react_served_tests`, `headless_flag_tests`,
//! `react_run_tests`, `react_resume_tests`) and capture with [`capture`].

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use tracing::field::{Field, Visit};
use tracing::span;

use super::*;
use crate::react_run::tests::NoPlatform;

/// One captured `fsm_fallback` event: its fields, as text.
pub(crate) type Fields = BTreeMap<String, String>;

/// Every event under [`TARGET`], in order. Nothing else is enabled, so the
/// capture never sees a span or another module's line.
#[derive(Clone, Default)]
pub(crate) struct Captured(Arc<Mutex<Vec<Fields>>>);

impl Captured {
    pub(crate) fn events(&self) -> Vec<Fields> {
        self.0.lock().unwrap().clone()
    }

    /// The one event captured, failing on none or more than one.
    pub(crate) fn one(&self) -> Fields {
        let events = self.events();
        assert_eq!(events.len(), 1, "exactly one fsm_fallback: {events:?}");
        events.into_iter().next().unwrap()
    }
}

struct Collect<'a>(&'a mut Fields);

impl Visit for Collect<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl tracing::Subscriber for Captured {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.target() == TARGET
    }
    fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }
    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields::new();
        event.record(&mut Collect(&mut fields));
        self.0.lock().unwrap().push(fields);
    }
    fn enter(&self, _: &span::Id) {}
    fn exit(&self, _: &span::Id) {}
}

/// Captures this thread's `fsm_fallback` events until the guard drops. A
/// `#[tokio::test]` runs on one thread, its spawned tasks included.
pub(crate) fn capture() -> (Captured, tracing::subscriber::DefaultGuard) {
    let captured = Captured::default();
    let guard = tracing::subscriber::set_default(captured.clone());
    (captured, guard)
}

#[test]
fn every_entry_has_a_distinct_name() {
    let entries = [
        Entry::ServedStart,
        Entry::AgentTask,
        Entry::Slack,
        Entry::Health,
    ];
    let names: std::collections::BTreeSet<_> = entries.iter().map(|e| e.as_str()).collect();
    assert_eq!(names.len(), entries.len());
}

/// Only an existing row with no person to ask is a queued agent task.
#[test]
fn a_start_is_an_agent_task_only_on_an_existing_row_no_person_can_answer() {
    assert_eq!(Entry::of_start(true, false), Entry::AgentTask);
    assert_eq!(Entry::of_start(true, true), Entry::ServedStart);
    assert_eq!(Entry::of_start(false, false), Entry::ServedStart);
    assert_eq!(Entry::of_start(false, true), Entry::ServedStart);
}

/// The event's fields, and nothing a question, a database or an error said.
#[test]
fn the_event_carries_closed_fields_only() {
    let (captured, _guard) = capture();
    let site = Site {
        entry: Entry::Slack,
        agent: "agents/sales.agentic.yml",
        run_id: Some("run-9"),
    };
    emit(&NoPlatform, site);
    let event = captured.one();
    let expected: Fields = [
        ("message", "fsm_fallback"),
        ("entry", "slack"),
        ("reason", "flag_off"),
        ("workspace_id", "00000000-0000-0000-0000-000000000000"),
        ("agent", "agents/sales.agentic.yml"),
        ("run_id", "run-9"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    assert_eq!(event, expected);
}
