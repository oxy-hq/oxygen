//! `submit_sql`: how a run that must return SQL ends.
//!
//! It takes the statement `query` takes, checks it, and gives its text back as
//! the run's answer ([`Effect::Finish`]). A `semantic` query is always compiled
//! for its warehouse: a rollup's SQL reads local files, which the step that
//! consumes this answer cannot.

use std::collections::HashMap;
use std::sync::Arc;

use agentic_core::connector::DatabaseConnector;
use agentic_core::react::{Effect, Tool, ToolCx, ToolFailure, ToolReply};
use agentic_core::tools::ToolDef;
use async_trait::async_trait;
use serde_json::{Value, json};

use super::query::{QueryDeps, QueryTool};
use crate::QuerySource;

/// The tool's name, which the prompt and the reminder use.
pub const SUBMIT_SQL: &str = "submit_sql";

/// A database this run may name but never opens: it has no usable read-only
/// path.
pub struct Unverified {
    pub connector: Arc<dyn DatabaseConnector>,
    /// Why, as the model and the person are told.
    pub why: String,
}

pub struct SubmitSqlTool {
    /// Prepares the statement. Holds every database, with no rollups; nothing
    /// is run through it.
    statements: QueryTool,
    unverified: HashMap<String, Unverified>,
    /// Some database can check raw `sql`, so the schema offers it.
    offers_sql: bool,
}

impl SubmitSqlTool {
    /// `deps` as `query` gets them, over the databases that can be opened
    /// read-only; `unverified` are the others.
    pub fn new(mut deps: QueryDeps, unverified: HashMap<String, Unverified>) -> Self {
        let offers_sql = !deps.connectors.is_empty();
        let others = unverified.iter();
        deps.connectors
            .extend(others.map(|(name, u)| (name.clone(), u.connector.clone())));
        deps.rollups = None;
        Self {
            statements: QueryTool::new(deps),
            unverified,
            offers_sql,
        }
    }

    /// Why `connector` is never opened, or `None` when it can be.
    fn refused(&self, connector: &Arc<dyn DatabaseConnector>) -> Option<&str> {
        let same = |u: &&Unverified| Arc::ptr_eq(&u.connector, connector);
        self.unverified.values().find(same).map(|u| u.why.as_str())
    }
}

/// Has the warehouse parse and plan model-written `sql` without reading rows.
/// The newlines keep a trailing `--` comment from swallowing the wrapper.
async fn smoke_check(sql: &str, connector: &dyn DatabaseConnector) -> Result<(), ToolFailure> {
    let sql = sql.trim().trim_end_matches(';');
    let wrapped = format!("SELECT * FROM (\n{sql}\n) AS __oxy_smoke LIMIT 0");
    let checked = connector.execute_query_read_only(&wrapped, 1).await;
    checked.map(|_| ()).map_err(|e| ToolFailure {
        error: format!("the database rejected this SQL: {e}"),
        hint: Some("fix the SQL and submit it again".into()),
        candidates: Vec::new(),
    })
}

#[async_trait]
impl Tool for SubmitSqlTool {
    fn def(&self) -> ToolDef {
        let mut properties = self.statements.statement_parameters();
        if !self.offers_sql {
            properties.as_object_mut().map(|p| p.remove("sql"));
        }
        ToolDef {
            name: SUBMIT_SQL,
            description: "Submit the one read-only query that answers the question, and end the \
                run. The query is checked first; an error means it was not accepted. The caller \
                gets its SQL and nothing else.",
            parameters: json!({"type": "object", "properties": properties}),
            strict: false,
        }
    }

    fn effect(&self) -> Effect {
        Effect::Finish
    }

    async fn call(&self, args: Value, _: &ToolCx) -> Result<ToolReply, ToolFailure> {
        let (prepared, connector) = self.statements.resolve(&args)?;
        // Compiled and hand-written SQL is trusted; the model's is checked.
        if prepared.source == QuerySource::Llm {
            if let Some(why) = self.refused(connector) {
                return Err(ToolFailure {
                    error: why.to_string(),
                    hint: Some("submit a `semantic` or `verified` query instead of `sql`".into()),
                    candidates: Vec::new(),
                });
            }
            smoke_check(&prepared.sql, connector.as_ref()).await?;
        }
        Ok(ToolReply::new(prepared.sql, Value::Null))
    }
}
