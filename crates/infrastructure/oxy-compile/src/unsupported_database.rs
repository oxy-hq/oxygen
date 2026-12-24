//! Warns, at compile time, about an agent on a database Oxygen cannot answer
//! questions over.
//!
//! A chat runs model-written SQL only where the database itself refuses a
//! write, so an agent on any other kind fails when it is asked something
//! (`agentic-pipeline`'s `react_refusal`). This says so on the channel the
//! classic-agent warning uses ([`crate::classic_agents`]): a `tracing::warn!`
//! with a stable `event` field. A warning is not a failure, so nothing is
//! stored on the revision. It reads `databases:` only: a database an agent
//! reaches just through its `context:` views gets no warning here.

use std::collections::BTreeMap;

use serde_json::Value;
use tracing::warn;

use crate::compile::CompiledRow;

/// The `event` field every warning here carries, for telemetry queries.
const EVENT: &str = "agent_database_unsupported";

/// The `config.yml` database types with no read-only path
/// (`internal-docs/agent-engine-runtime.md`, "which databases react serves").
/// A file `duckdb` is left out: a directory one is served, and cloud compiles
/// already refuse the other.
const UNSUPPORTED: [&str; 7] = [
    "airhouse",
    "bigquery",
    "domo",
    "motherduck",
    "mysql",
    "redshift",
    "snowflake",
];

/// One agent and its unsupported databases, `(name, type)`.
#[derive(Debug, PartialEq, Eq)]
struct Unsupported<'a> {
    path: &'a str,
    databases: Vec<(&'a str, &'a str)>,
}

/// Logs one warning per agent in `rows` that names such a database.
pub(crate) fn warn_unsupported(rows: &[CompiledRow]) {
    for agent in unsupported(rows) {
        let named = agent
            .databases
            .iter()
            .map(|(n, kind)| format!("{n} ({kind})"));
        let named = named.collect::<Vec<_>>().join(", ");
        warn!(
            path = %agent.path,
            event = EVENT,
            "this agent cannot answer questions: {named} cannot be opened read-only"
        );
    }
}

fn unsupported(rows: &[CompiledRow]) -> Vec<Unsupported<'_>> {
    let kinds = database_kinds(rows);
    let mut out = Vec::new();
    for row in rows {
        let CompiledRow::Agent(agent) = row else {
            continue;
        };
        let named = agent.definition.get("databases").and_then(Value::as_array);
        let named = named.into_iter().flatten().filter_map(Value::as_str);
        let databases: Vec<_> = named
            .filter_map(|name| Some((name, *kinds.get(name)?)))
            .filter(|(_, kind)| UNSUPPORTED.contains(kind))
            .collect();
        if !databases.is_empty() {
            out.push(Unsupported {
                path: &agent.file_path,
                databases,
            });
        }
    }
    out
}

/// Every database of the workspace's `config.yml`, by name, with its type.
fn database_kinds(rows: &[CompiledRow]) -> BTreeMap<&str, &str> {
    let databases = rows.iter().filter_map(|row| match row {
        CompiledRow::Config(config) => config.databases.as_array(),
        _ => None,
    });
    databases
        .flatten()
        .filter_map(|db| Some((db.get("name")?.as_str()?, db.get("type")?.as_str()?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::compile::{AutomationRefusals, compile_files};
    use crate::walker::discover;

    /// One warning per agent, naming only its unsupported databases; an agent
    /// on supported ones, or on a name the config lacks, gets none. Nothing
    /// fails.
    #[tokio::test]
    async fn an_agent_on_an_unsupported_database_is_warned_about_once() {
        let dir = tempfile::TempDir::new().unwrap();
        let config = "databases:\n  - {name: pg, type: postgres}\n  - {name: sf, type: snowflake}\n  \
                      - {name: bq, type: bigquery}\n";
        fs::write(dir.path().join("config.yml"), config).unwrap();
        let agent = |name: &str, databases: &str| {
            let body = format!("instructions: hi\ndatabases: {databases}\n");
            fs::write(dir.path().join(format!("{name}.agentic.yml")), body).unwrap();
        };
        agent("fine", "[pg]");
        agent("gone", "[nowhere]");
        agent("mixed", "[pg, sf, bq]");
        let refusals = AutomationRefusals {
            retired_steps: false,
            workspace_writes: true,
            classic_agents: false,
        };
        let batch = compile_files(&discover(dir.path()).unwrap(), refusals).await;
        assert!(batch.failures.is_empty(), "{:?}", batch.failures);
        let expected = Unsupported {
            path: "mixed.agentic.yml",
            databases: vec![("sf", "snowflake"), ("bq", "bigquery")],
        };
        assert_eq!(unsupported(&batch.rows), vec![expected]);
    }
}
