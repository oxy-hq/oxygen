//! What a task was given stays out of the platform's logs.

use std::fmt::Debug;
use std::sync::{Arc, Mutex};

use agentic_core::delegation::TaskSpec;
use agentic_core::transport::{CoordinatorTransport, WorkerTransport};
use async_trait::async_trait;
use oxy_airconductor::transport::LocalTransport;
use serde_json::json;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::{Context, SubscriberExt};

use super::*;

/// Every field of every event and span, one line each, at every level.
#[derive(Default, Clone)]
struct Lines(Arc<Mutex<Vec<String>>>);

impl Lines {
    fn add(&self, record: impl FnOnce(&mut Line)) {
        let mut line = Line::default();
        record(&mut line);
        self.0.lock().unwrap().push(line.0);
    }
}

#[derive(Default)]
struct Line(String);

impl Visit for Line {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0.push_str(&format!("{}={value:?} ", field.name()));
    }
}

impl<S: Subscriber> Layer<S> for Lines {
    fn on_new_span(&self, attrs: &Attributes<'_>, _: &Id, _: Context<'_, S>) {
        self.add(|line| attrs.record(line));
    }
    fn on_record(&self, _: &Id, values: &Record<'_>, _: Context<'_, S>) {
        self.add(|line| values.record(line));
    }
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        self.add(|line| event.record(line));
    }
}

struct Refuses;

#[async_trait]
impl TaskExecutor for Refuses {
    async fn execute(&self, _: TaskAssignment) -> Result<ExecutingTask, String> {
        Err("not run".into())
    }
}

/// A run's input is the org's own data: a mail's sender and subject, a person's
/// question. A log line may say what a task is, never what it was given.
///
/// Current-thread on purpose: `set_default` is thread-local, and the worker
/// spawns each task.
#[tokio::test(flavor = "current_thread")]
async fn a_tasks_log_lines_name_its_kind_and_never_its_input() {
    let lines = Lines::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(lines.clone()));
    let given = [
        TaskSpec::Custom {
            kind: "app_function".into(),
            payload: json!({"input": {"mail": {"from": "PRIVATE@vendor.test"}}}),
        },
        TaskSpec::Agent {
            agent_id: "a".into(),
            question: "PRIVATE question".into(),
            extra: Some(json!({"note": "PRIVATE"})),
        },
    ];
    let transport = LocalTransport::with_defaults();
    let worker = Worker::new(
        transport.clone() as Arc<dyn WorkerTransport>,
        Arc::new(Refuses),
    );
    tokio::spawn(async move { worker.run().await });
    let coordinator: &dyn CoordinatorTransport = transport.as_ref();
    for (n, spec) in given.into_iter().enumerate() {
        let kind = spec.source_type();
        coordinator
            .assign(TaskAssignment {
                task_id: format!("t{n}"),
                parent_task_id: None,
                run_id: format!("r{n}"),
                spec,
                policy: None,
                claim_epoch: agentic_core::NO_CLAIM,
            })
            .await
            .unwrap();
        while !matches!(
            coordinator.recv().await.expect("the task reports"),
            WorkerMessage::Outcome { .. }
        ) {}
        let received = lines.0.lock().unwrap().iter().any(|line| {
            line.contains("received task assignment")
                && line.contains(&format!("spec_type={kind} "))
        });
        assert!(received, "no line says a task of kind {kind} was received");
    }
    for line in lines.0.lock().unwrap().iter() {
        assert!(!line.contains("PRIVATE"), "{line}");
    }
}
