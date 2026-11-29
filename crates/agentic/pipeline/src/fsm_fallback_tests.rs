//! The `fsm_fallback` count: the refusal → reason mapping, one case per
//! variant, and what one event carries. The pick sites' exactly-once tests
//! sit beside their sites (`react_served_tests`, `headless_flag_tests`,
//! `react_run_tests`, `react_resume_tests`) and capture with [`capture`].

use std::collections::BTreeMap;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};

use tracing::field::{Field, Visit};
use tracing::span;

use super::*;
use crate::executor::preview_hold_tests::{PreviewAirwayPlatform, preview_scope};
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
fn no_database_is_no_databases() {
    let fallback = Fallback::refused(&Refusal::NoDatabases);
    assert_eq!(fallback, Fallback::because(Reason::NoDatabases));
}

#[test]
fn semantic_only_with_no_views_is_no_semantic_views() {
    let fallback = Fallback::refused(&Refusal::NoViews);
    assert_eq!(fallback, Fallback::because(Reason::NoSemanticViews));
}

#[test]
fn no_read_only_path_names_the_kind_not_the_database() {
    let refusal = Refusal::NoReadOnly {
        name: "finance_wh".into(),
        dialect: "Snowflake".into(),
    };
    let fallback = Fallback::refused(&refusal);
    assert_eq!(fallback.reason, Reason::NoReadOnlyConnection);
    assert_eq!(fallback.db_type.as_deref(), Some("snowflake"));
}

#[test]
fn a_refused_read_only_path_names_the_kind_and_drops_the_error() {
    let refusal = Refusal::NotReady {
        name: "pg".into(),
        dialect: "PostgreSQL".into(),
        error: "role alice may read server files".into(),
    };
    let fallback = Fallback::refused(&refusal);
    assert_eq!(fallback.reason, Reason::ReadOnlyNotReady);
    assert_eq!(fallback.db_type.as_deref(), Some("postgresql"));
}

/// The text a refusal has always had: the harness and the logs show it.
#[test]
fn a_refusal_reads_as_it_did() {
    assert_eq!(
        Refusal::NoDatabases.to_string(),
        "failed to build agentic solver: no databases configured"
    );
    assert_eq!(
        Refusal::NoViews.to_string(),
        "semantic_only: true needs a semantic model, and this agent has no views; add views \
         to its context or drop semantic_only"
    );
    let none = Refusal::NoReadOnly {
        name: "wh".into(),
        dialect: "Snowflake".into(),
    };
    assert_eq!(
        String::from(none),
        "runtime: react needs a read-only connection; wh (Snowflake) has none yet"
    );
    let refused = Refusal::NotReady {
        name: "pg".into(),
        dialect: "PostgreSQL".into(),
        error: "no".into(),
    };
    assert_eq!(
        refused.to_string(),
        "runtime: react cannot use pg (PostgreSQL): no"
    );
}

#[test]
fn every_reason_and_entry_has_a_distinct_name() {
    let reasons = [
        Reason::FlagOff,
        Reason::SqlMode,
        Reason::NoDatabases,
        Reason::NoSemanticViews,
        Reason::NoReadOnlyConnection,
        Reason::ReadOnlyNotReady,
        Reason::FsmResume,
        Reason::Preview,
        Reason::AgentRuntimeFsm,
    ];
    let names: std::collections::BTreeSet<_> = reasons.iter().map(|r| r.as_str()).collect();
    assert_eq!(names.len(), reasons.len());
    let entries = [
        Entry::ServedStart,
        Entry::AgentTask,
        Entry::ServedResume,
        Entry::Slack,
        Entry::Health,
        Entry::Harness,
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

/// SQL back is the reason whatever the flag; flag on alone picks react; an
/// off flag is `flag_off` on every host, a staff dry run's included: the
/// preview platform reads the previewed org's flag.
#[test]
fn an_unpicked_run_says_why() {
    let reason = |flag, sql| Fallback::unpicked(flag, sql).map(|f| f.reason);
    assert_eq!(reason(true, false), None);
    assert_eq!(reason(false, false), Some(Reason::FlagOff));
    assert_eq!(reason(true, true), Some(Reason::SqlMode));
    assert_eq!(reason(false, true), Some(Reason::SqlMode));
}

fn preview_platform(dry_run: bool) -> PreviewAirwayPlatform {
    PreviewAirwayPlatform {
        scope: dry_run.then(preview_scope),
        request_preview: !dry_run,
        yaml_reads: AtomicUsize::new(0),
    }
}

/// In a staff dry run a database with no read-only path is `preview`, kind
/// kept. A refused readiness (the managed Airhouse withholding the
/// `read_only` claim) keeps its own reason. Every other refusal there, and
/// the same refusal on any other host (a request pinned to a preview, held
/// like a staging ask, included), reads as it does anywhere.
#[test]
fn a_dry_run_with_no_read_only_path_says_preview() {
    let none = Refusal::NoReadOnly {
        name: "airhouse".into(),
        dialect: "DuckDB".into(),
    };
    let dry_run = preview_platform(true);
    let fallback = Fallback::refused_on(&dry_run, &none);
    assert_eq!(fallback.reason, Reason::Preview);
    assert_eq!(fallback.db_type.as_deref(), Some("duckdb"));
    assert_eq!(
        Fallback::refused_on(&dry_run, &Refusal::NoViews),
        Fallback::because(Reason::NoSemanticViews),
        "a refusal the dry run does not cause keeps its reason"
    );
    // The preview's Airhouse has a read-only path now; an Airhouse that
    // withholds the claim fails its readiness, which keeps its own reason.
    let withheld = Refusal::NotReady {
        name: "airhouse".into(),
        dialect: "DuckDB".into(),
        error: "this Airhouse does not mint read-only credentials".into(),
    };
    let fallback = Fallback::refused_on(&dry_run, &withheld);
    assert_eq!(fallback.reason, Reason::ReadOnlyNotReady);
    assert_eq!(fallback.db_type.as_deref(), Some("duckdb"));
    for other in [
        &preview_platform(false) as &dyn PlatformContext,
        &NoPlatform,
    ] {
        let fallback = Fallback::refused_on(other, &none);
        assert_eq!(fallback.reason, Reason::NoReadOnlyConnection);
        assert_eq!(fallback.db_type.as_deref(), Some("duckdb"));
    }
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
    let refused = Refusal::NotReady {
        name: "finance_wh".into(),
        dialect: "Snowflake".into(),
        error: "password authentication failed".into(),
    };
    emit(&NoPlatform, site, &Fallback::refused(&refused));
    let event = captured.one();
    let expected: Fields = [
        ("message", "fsm_fallback"),
        ("entry", "slack"),
        ("reason", "read_only_not_ready"),
        ("db_type", "snowflake"),
        ("workspace_id", "00000000-0000-0000-0000-000000000000"),
        ("agent", "agents/sales.agentic.yml"),
        ("run_id", "run-9"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    assert_eq!(event, expected);
}
