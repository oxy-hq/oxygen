//! The metric-tree tools: `explain_metric`, `find_opportunities`,
//! `metric_sensitivity` and `predict_impact`, each one running its op
//! ([`execute_metric_tree_tool`]) behind the react `Tool` trait.
//!
//! Offered only when the host gives a [`MetricTreeRunner`]
//! ([`crate::react::run::ReactAnalytics::with_metric_tree`]).
//! The runner loads the workspace's whole compiled semantic model and runs the
//! SQL airlayer generates on the platform's connectors; the model writes no
//! SQL here, and no file text comes back, only the op's numbers.

use std::sync::Arc;

use agentic_core::react::{Effect, Tool, ToolCx, ToolFailure, ToolReply};
use agentic_core::tools::{ToolDef, ToolError};
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::exec::{execute_metric_tree_tool, metric_tree_tools};
use crate::metric_tree_runner::MetricTreeRunner;

/// Characters of a result the model reads before the reply says it was cut.
pub const MAX_TREE_REPLY_CHARS: usize = 20_000;

/// One metric-tree tool over the host's runner.
pub struct MetricTreeTool {
    def: ToolDef,
    runner: Arc<dyn MetricTreeRunner>,
}

impl MetricTreeTool {
    /// The four tools, sharing `runner`.
    pub fn all(runner: Arc<dyn MetricTreeRunner>) -> Vec<Arc<dyn Tool>> {
        metric_tree_tools()
            .into_iter()
            .map(|def| {
                Arc::new(Self {
                    def,
                    runner: runner.clone(),
                }) as Arc<dyn Tool>
            })
            .collect()
    }
}

#[async_trait]
impl Tool for MetricTreeTool {
    fn def(&self) -> ToolDef {
        self.def.clone()
    }

    fn effect(&self) -> Effect {
        Effect::Read
    }

    async fn call(&self, args: Value, _cx: &ToolCx) -> Result<ToolReply, ToolFailure> {
        let name = self.def.name;
        let value = execute_metric_tree_tool(name, args, self.runner.clone())
            .await
            .map_err(|e| failure(name, e))?;
        Ok(tree_reply(value))
    }
}

/// The op's result as compact JSON, cut at [`MAX_TREE_REPLY_CHARS`] with the
/// cut stated. `value` keeps no rows: the tree's numbers are in the text.
pub(crate) fn tree_reply(value: Value) -> ToolReply {
    let full = value.to_string();
    let total = full.chars().count();
    let text = if total > MAX_TREE_REPLY_CHARS {
        let head: String = full.chars().take(MAX_TREE_REPLY_CHARS).collect();
        format!("{head}\n… result cut at {MAX_TREE_REPLY_CHARS} of {total} characters")
    } else {
        full
    };
    ToolReply::new(text, json!({"truncated": total > MAX_TREE_REPLY_CHARS}))
}

/// A failed op, with what to try next.
fn failure(name: &str, e: ToolError) -> ToolFailure {
    let hint = match &e {
        // `predict_impact`'s lever-conflict refusal: the arguments are
        // well formed, so the schema is not what to fix.
        ToolError::BadParams(msg) if msg.contains("ambiguous scenario") => {
            "change either a measure or the measure upstream of it, not both, then call \
             again"
                .to_string()
        }
        ToolError::BadParams(_) => format!(
            "fix what the error names, then call again; check the arguments against the \
             `{name}` schema, and use `view.member` ids from the view files for measures \
             and time dimensions"
        ),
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
