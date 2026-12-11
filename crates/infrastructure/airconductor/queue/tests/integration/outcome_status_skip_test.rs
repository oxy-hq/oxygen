//! `TaskStore::outcomes_for_parent` skips an outcome row whose status no
//! `OutcomeStatus` names, with a warning, and returns the rest.
//!
//! The skip used to sit in the coordinator's recovery, which read the rows
//! itself; since domain AC1e-0b the adapter does it, so a stray row still
//! leaves that child live instead of failing the parent's rebuild. Pinned here
//! after #4967's review found it had no test (domain AC1e-0c-1).
//!
//!   cargo nextest run -p oxy-airconductor --test integration -E 'test(outcome_status_skip_test)'

use std::sync::{Arc, Mutex};

use agentic_core::task_queue::{OutcomeStatus, TaskStore};
use agentic_runtime::crud as run_crud;
use oxy_airconductor::crud;
use oxy_airconductor::task_queue::DurableTaskQueue;
use sea_orm::DatabaseConnection;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::{Context, SubscriberExt};

use super::eviction_safety_test::test_db;

/// One captured event: its level, target and fields, `message` included.
type Seen = (Level, String, Vec<(String, String)>);

#[derive(Default, Clone)]
struct Capture(Arc<Mutex<Vec<Seen>>>);

struct Fields(Vec<(String, String)>);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0
            .push((field.name().to_string(), format!("{value:?}")));
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.push((field.name().to_string(), value.to_string()));
    }
}

impl<S: Subscriber> Layer<S> for Capture {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let mut fields = Fields(Vec::new());
        event.record(&mut fields);
        let meta = event.metadata();
        self.0
            .lock()
            .unwrap()
            .push((*meta.level(), meta.target().to_string(), fields.0));
    }
}

async fn child(db: &DatabaseConnection, parent: &str, n: u32) -> String {
    let id = format!("{parent}.{n}");
    run_crud::insert_child_run(db, &id, parent, "c", "analytics", 0, None)
        .await
        .expect("insert child run");
    id
}

fn field<'a>(fields: &'a [(String, String)], name: &str) -> Option<&'a str> {
    fields
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// Current-thread runtime on purpose: `set_default` is thread-local, so the
/// read must run on the thread that installed the capture.
#[tokio::test(flavor = "current_thread")]
async fn an_unknown_outcome_status_is_skipped_with_a_warning() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let parent = uuid::Uuid::new_v4().to_string();
    run_crud::insert_run(
        &db,
        &parent,
        "q",
        None,
        "analytics",
        None,
        uuid::Uuid::nil(),
    )
    .await
    .expect("insert parent run");
    let done = child(&db, &parent, 1).await;
    let stray = child(&db, &parent, 2).await;
    crud::insert_task_outcome(&db, &done, &parent, "done", Some("42"))
        .await
        .unwrap();
    crud::insert_task_outcome(&db, &stray, &parent, "running", None)
        .await
        .unwrap();

    let capture = Capture::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(capture.clone()));
    let outcomes = DurableTaskQueue
        .outcomes_for_parent(&db, &parent)
        .await
        .expect("a stray row does not fail the read");

    assert_eq!(outcomes.len(), 1, "only the known row: {outcomes:?}");
    assert_eq!(outcomes[0].child_id, done);
    assert_eq!(outcomes[0].status, OutcomeStatus::Done);
    assert_eq!(outcomes[0].answer.as_deref(), Some("42"));

    let seen = capture.0.lock().unwrap();
    let warnings: Vec<_> = seen
        .iter()
        .filter(|(level, target, _)| *level == Level::WARN && target == "coordinator")
        .collect();
    assert_eq!(
        warnings.len(),
        1,
        "one warning, for the stray row: {seen:?}"
    );
    let fields = &warnings[0].2;
    assert_eq!(
        field(fields, "message"),
        Some("outcome with a non-terminal status ignored; child stays live")
    );
    assert_eq!(field(fields, "child_id"), Some(stray.as_str()));
    assert_eq!(field(fields, "status"), Some("running"));
    assert_eq!(field(fields, "parent_id"), Some(parent.as_str()));
}
