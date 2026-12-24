//! The anomaly tools: `list_anomalies`, `detect_anomalies` and
//! `explain_anomaly`, each one running its executor
//! ([`execute_anomaly_tool`]) behind the react `Tool` trait.
//!
//! Offered only when the host gives both an [`AnomalyStore`] and a
//! [`MetricTreeRunner`]
//! ([`crate::react::run::ReactAnalytics::with_anomalies`]): `detect_anomalies`
//! reads its series and `explain_anomaly` runs its explain through the runner.
//! Every read and write is scoped to the platform's workspace.

use std::sync::Arc;

use agentic_core::react::{Effect, Tool, ToolCx, ToolFailure, ToolReply};
use agentic_core::tools::{ToolDef, ToolError};
use async_trait::async_trait;
use serde_json::Value;
use uuid::Uuid;

use super::metric_tree::tree_reply;
use crate::anomaly_store::AnomalyStore;
use crate::exec::{AnomalyToolContext, anomaly_tools, execute_anomaly_tool};
use crate::metric_tree_runner::MetricTreeRunner;

/// What a write to the anomaly store does to the loop. `list_anomalies` only
/// reads. `detect_anomalies` upserts inbox rows and `explain_anomaly` writes
/// its explain cache, so both are writes: they run alone, and a crash that
/// leaves one with no recorded result refuses the resume rather than run it
/// twice.
fn effect_of(name: &str) -> Effect {
    match name {
        "list_anomalies" => Effect::Read,
        _ => Effect::Write,
    }
}

/// The ports every anomaly tool shares.
#[derive(Clone)]
pub struct AnomalyPorts {
    pub store: Arc<dyn AnomalyStore>,
    pub runner: Arc<dyn MetricTreeRunner>,
    /// Scopes every read and write (`PlatformContext::workspace_id`).
    pub workspace_id: Uuid,
}

/// One anomaly tool over the host's store and runner.
pub struct AnomalyTool {
    def: ToolDef,
    ports: AnomalyPorts,
}

impl AnomalyTool {
    /// The three tools, sharing `ports`.
    pub fn all(ports: AnomalyPorts) -> Vec<Arc<dyn Tool>> {
        anomaly_tools()
            .into_iter()
            .map(|def| {
                Arc::new(Self {
                    def,
                    ports: ports.clone(),
                }) as Arc<dyn Tool>
            })
            .collect()
    }
}

#[async_trait]
impl Tool for AnomalyTool {
    fn def(&self) -> ToolDef {
        self.def.clone()
    }

    fn effect(&self) -> Effect {
        effect_of(self.def.name)
    }

    async fn call(&self, args: Value, _cx: &ToolCx) -> Result<ToolReply, ToolFailure> {
        let name = self.def.name;
        let ctx = AnomalyToolContext {
            workspace_id: self.ports.workspace_id,
            store: self.ports.store.as_ref(),
            runner: self.ports.runner.as_ref(),
        };
        let value = execute_anomaly_tool(name, args, &ctx)
            .await
            .map_err(|e| failure(name, e))?;
        Ok(tree_reply(value))
    }
}

/// A failed call, with what to try next.
fn failure(name: &str, e: ToolError) -> ToolFailure {
    let hint = match (&e, name) {
        (ToolError::BadParams(_), "explain_anomaly") => {
            "pass as `anomaly_id` the `id` of an anomaly that `list_anomalies` or `detect_anomalies` returned"
                .to_string()
        }
        (ToolError::BadParams(_), _) => format!(
            "fix what the error names, then call again; check the arguments against the \
             `{name}` schema, and use `view.member` ids from the view files for the measure \
             and time dimension"
        ),
        (_, "explain_anomaly") => "call `list_anomalies` for a current `id`, or explain the \
             change with `explain_metric` over the anomaly's period"
            .to_string(),
        _ => "check that the measure and time dimension exist in the view files (use \
              `search`), or answer with `query` instead"
            .to_string(),
    };
    ToolFailure {
        error: format!("{name} failed: {e}"),
        hint: Some(hint),
        candidates: Vec::new(),
    }
}
