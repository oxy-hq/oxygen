//! `query`'s report of which measures and dimensions a run touched: the
//! agent's Metrics tab, through the host's [`AnalyticsMetricSink`], as the
//! FSM's executing stage reports them.
//!
//! The FSM's rule, kept as it is: one record per **successful semantic**
//! query, naming its `measures` and `dimensions` (not its time dimensions)
//! and the warehouse SQL it compiled to, also when a rollup answered. Raw
//! `sql`, a `verified` query and a query that failed record nothing. The
//! record carries the agent's id (the `source_ref` the tab reads) and the
//! run's question.
//!
//! A host attaches the sink after the run is built ([`UsageRecorder::attach`]),
//! because the question is known only then. A run with none attached (a
//! headless run, a test) records nothing, as a headless FSM run does. The
//! sink reads `trace_id` from the current span, so a host that attaches one
//! must also drive the loop inside the run's root span.

use std::sync::{Arc, Mutex};

use crate::metric_sink::SharedMetricSink;

/// Who a record is attributed to: the sink, the agent, and the question.
#[derive(Clone)]
struct Attribution {
    sink: SharedMetricSink,
    agent_id: String,
    question: String,
}

/// Shared between a run's `query` tool and its host. Empty until a host
/// attaches a sink; empty, it records nothing.
#[derive(Default)]
pub struct UsageRecorder {
    attached: Mutex<Option<Attribution>>,
}

impl UsageRecorder {
    /// Records every later semantic query to `sink`, as `agent_id`'s use for
    /// `question`. A second call replaces the first.
    pub fn attach(&self, sink: SharedMetricSink, agent_id: &str, question: &str) {
        *self.lock() = Some(Attribution {
            sink,
            agent_id: agent_id.to_string(),
            question: question.to_string(),
        });
    }

    /// Whether a host attached a sink: a served run's is, a headless run's
    /// is not.
    pub fn is_attached(&self) -> bool {
        self.lock().is_some()
    }

    /// One successful semantic query: its members and its warehouse SQL.
    pub(super) fn record(&self, members: &SemanticMembers, sql: &str) {
        let Some(a) = self.lock().clone() else {
            return;
        };
        a.sink.record_analytics_query(
            &a.agent_id,
            &a.question,
            &members.measures,
            &members.dimensions,
            sql,
        );
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Attribution>> {
        // A panic while holding this lock leaves only an attribution behind.
        self.attached.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// What a semantic query named, as the FSM's `QueryRequestItem` records it.
pub(super) struct SemanticMembers {
    pub measures: Vec<String>,
    pub dimensions: Vec<String>,
}

/// A fresh recorder, for a `query` tool built with none.
pub(super) fn unattached() -> Arc<UsageRecorder> {
    Arc::new(UsageRecorder::default())
}
