//! What a react run gives back: an answer, or SQL for another step to run.

use std::collections::HashMap;

use agentic_analytics::config::BuildContext;
use agentic_analytics::react::run::SqlOnly;
use agentic_analytics::react::tools::Unverified;
use serde_json::Value;

use crate::react_refusal::read_only;

/// How a run is built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RunMode {
    /// A person can answer `ask_user`. `false`: the toolset has none, so the
    /// run never suspends, and the prompt says to state the reading it chose.
    pub can_ask: bool,
    /// The caller wants the SQL, not an answer (an automation step with
    /// `output: { mode: sql }`): the run ends only through `submit_sql`.
    pub sql_only: bool,
}

impl RunMode {
    /// A run that answers.
    pub(crate) fn answers(can_ask: bool) -> Self {
        Self {
            can_ask,
            sql_only: false,
        }
    }
}

/// The run metadata key and value that record a run that returns SQL, stamped
/// beside `runtime: react`. A resume rebuilds the run from it: without it, an
/// interrupted step would hand prose to a step that expects SQL.
const OUTPUT_MODE_KEY: &str = "output_mode";
const SQL: &str = "sql";

/// `patch` (a `runtime` stamp) with the output mode added when the run is on
/// react and returns SQL.
pub(crate) fn sql_stamp(patch: Option<Value>, react: bool, sql_only: bool) -> Option<Value> {
    match (patch, react && sql_only) {
        (Some(Value::Object(mut keys)), true) => {
            keys.insert(OUTPUT_MODE_KEY.into(), SQL.into());
            Some(Value::Object(keys))
        }
        (patch, _) => patch,
    }
}

/// Whether the run's metadata records [`sql_stamp`].
pub(crate) fn recorded_sql_only(metadata: Option<&Value>) -> bool {
    let recorded = metadata.and_then(|m| m.get(OUTPUT_MODE_KEY)?.as_str());
    recorded == Some(SQL)
}

/// Moves the databases a SQL-only run may not open out of `ctx`, each with
/// why. They were in it so the semantic model compiled with their dialects.
pub(crate) async fn set_aside_unverified(ctx: &mut BuildContext) -> SqlOnly {
    let checks = ctx.extra_connectors.iter().map(|(name, c)| async move {
        let problem = read_only(name, c.as_ref()).await.err()?;
        Some((name.clone(), problem.to_string()))
    });
    let problems = futures::future::join_all(checks).await;
    let mut unverified = HashMap::new();
    for (name, why) in problems.into_iter().flatten() {
        if let Some(connector) = ctx.extra_connectors.remove(&name) {
            unverified.insert(name, Unverified { connector, why });
        }
    }
    SqlOnly { unverified }
}

/// Why a SQL-only run could submit nothing: no database checks raw SQL, and
/// the agent has no semantic model or verified query to submit instead.
pub(crate) fn nothing_to_submit(
    ctx: &BuildContext,
    sql: &SqlOnly,
    has_queries: bool,
) -> Option<String> {
    if has_queries || !ctx.extra_connectors.is_empty() {
        return None;
    }
    let first = sql.unverified.iter().min_by_key(|(name, _)| *name)?;
    Some(first.1.why.clone())
}

#[cfg(test)]
#[path = "react_mode_tests.rs"]
mod tests;
