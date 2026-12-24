//! Why an agent cannot run, decided before any model work: no database,
//! `semantic_only` with nothing to query, or a database that cannot be opened
//! read-only. The refusal's text is the run's error, so a person reads it: in
//! the chat, in Slack, in the Workspace Health probe and on an automation step.

use std::path::Path;
use std::time::Duration;

use agentic_analytics::config::{AgentConfig, BuildContext, ConfigError};
use agentic_connector::{ConnectorError, DatabaseConnector};

use crate::react_context;
use crate::react_mode::RunMode;

/// Why a `semantic_only` agent with no semantic model is refused.
pub(crate) const NO_VIEWS: &str = "semantic_only: true needs a semantic model, and this agent has no \
                        views; add views to its context or drop semantic_only";

/// What to do about a database that gave no answer.
const CHECK_SETTINGS: &str = "Try again, and check the connection's settings if it keeps failing.";

/// How long a readiness check that got no answer waits before its one retry.
const RETRY_AFTER: Duration = Duration::from_millis(250);

/// Why [`refusal`] refuses an agent. A key react ignores is no refusal
/// (`react_config::ignored_keys`).
#[derive(Debug)]
pub(crate) enum Refusal {
    /// No database for the agent.
    NoDatabases,
    /// The agent names databases and none of them could be opened.
    NoneOpened { names: Vec<String> },
    /// `semantic_only` with no semantic view ([`require_views`]).
    NoViews,
    /// `name` has no read-only path.
    NoReadOnly { name: String, product: String },
    /// `name`'s read-only path refused this connection, with its verdict.
    NotReady { name: String, verdict: String },
    /// `name` could not be asked. `cause` is for the log alone: it can quote a
    /// host, a role or the check's own SQL.
    NoAnswer { name: String, cause: String },
}

impl Refusal {
    /// The case as a closed value, for the log.
    pub(crate) fn reason(&self) -> &'static str {
        match self {
            Self::NoDatabases => "no_databases",
            Self::NoneOpened { .. } => "no_database_opened",
            Self::NoViews => "no_semantic_views",
            Self::NoReadOnly { .. } => "no_read_only_connection",
            Self::NotReady { .. } => "read_only_not_ready",
            Self::NoAnswer { .. } => "read_only_no_answer",
        }
    }

    /// What the log says beside [`Self::reason`]: the database's kind, the
    /// verdict, or the cause the person is not shown (its credentials are
    /// already redacted by the connector error's `Display`).
    fn detail(&self) -> String {
        match self {
            Self::NoDatabases | Self::NoViews => String::new(),
            Self::NoneOpened { names } => names.join(", "),
            Self::NoReadOnly { name, product } => format!("{name}: {product}"),
            Self::NotReady { name, verdict } => format!("{name}: {verdict}"),
            Self::NoAnswer { name, cause } => format!("{name}: {cause}"),
        }
    }

    /// Logs the refusal. `info`: a misconfigured agent refuses every question
    /// it is asked, which is no fault of the server's.
    pub(crate) fn log(&self, workspace_id: uuid::Uuid, agent: Option<&str>) {
        tracing::info!(
            %workspace_id,
            agent,
            reason = self.reason(),
            detail = self.detail(),
            "agent refused"
        );
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoDatabases => write!(
                f,
                "failed to build agentic solver: {}",
                ConfigError::NoDatabases
            ),
            Self::NoneOpened { names } => {
                write!(
                    f,
                    "Oxygen couldn't connect to {}. {CHECK_SETTINGS}",
                    names.join(", ")
                )
            }
            Self::NoViews => f.write_str(NO_VIEWS),
            Self::NoReadOnly { name, product } => write!(
                f,
                "This agent uses {name} ({product}). Oxygen can only answer questions over a \
                 database it can open read-only, and {product} isn't supported yet."
            ),
            Self::NotReady { name, verdict } => write!(
                f,
                "Oxygen couldn't confirm that {name} is read-only: {verdict}"
            ),
            Self::NoAnswer { name, .. } => {
                write!(f, "Oxygen couldn't connect to {name}. {CHECK_SETTINGS}")
            }
        }
    }
}

/// The refusals a react build makes before any model work: no database,
/// `semantic_only` with no semantic model under `base_dir`
/// ([`require_views`]), or a database that cannot be opened read-only. A key
/// react does not honor is not refused: the build ignores it and logs it
/// (`react_config::ignored_keys`). A run that returns SQL
/// ([`RunMode::sql_only`]) needs no read-only path: it never opens a database
/// that has none (`react_mode::set_aside_unverified`).
pub(crate) async fn refusal(
    config: &AgentConfig,
    ctx: &BuildContext,
    base_dir: &Path,
    mode: RunMode,
) -> Result<(), Refusal> {
    if ctx.extra_connectors.is_empty() {
        return Err(match config.databases.is_empty() {
            true => Refusal::NoDatabases,
            false => Refusal::NoneOpened {
                names: config.databases.clone(),
            },
        });
    }
    require_views(config, ctx, base_dir)?;
    match mode.sql_only {
        true => Ok(()),
        false => require_read_only(ctx).await,
    }
}

/// A `semantic_only` agent must reach a semantic file: with none, its query
/// tool could answer nothing. The rule is [`react_context::catalog_of`]'s
/// `None` (no semantic file), read without compiling; a `context:` that does
/// not resolve is left to the build to report.
fn require_views(config: &AgentConfig, ctx: &BuildContext, base_dir: &Path) -> Result<(), Refusal> {
    if !config.semantic_only {
        return Ok(());
    }
    match react_context::resolved(config, ctx, base_dir) {
        Ok(resolved) if resolved.semantic_files.is_empty() => Err(Refusal::NoViews),
        _ => Ok(()),
    }
}

/// Every database the agent reaches must run its queries behind a
/// database-level read-only guarantee: the `query` tool's gate is the fast
/// refusal, not the guarantee. One with no such path is refused before any is
/// asked. The checks then run at once, each a round trip to its own database.
/// Either way the refusal names the first database in name order, so it is
/// the same one every time.
async fn require_read_only(ctx: &BuildContext) -> Result<(), Refusal> {
    let mut dbs: Vec<_> = ctx.extra_connectors.iter().collect();
    dbs.sort_unstable_by_key(|(name, _)| *name);
    for (name, connector) in &dbs {
        has_read_only_path(name, connector.as_ref())?;
    }
    let checks = dbs.iter().map(|(name, c)| read_only(name, c.as_ref()));
    let answers = futures::future::join_all(checks).await;
    answers.into_iter().collect()
}

fn has_read_only_path(name: &str, connector: &dyn DatabaseConnector) -> Result<(), Refusal> {
    if connector.supports_read_only() {
        return Ok(());
    }
    Err(Refusal::NoReadOnly {
        name: name.into(),
        product: connector.product_name().into(),
    })
}

/// Whether `connector` can be opened read-only: it has such a path, and the
/// path accepts this connection (`DatabaseConnector::read_only_ready`; a
/// Postgres login role that can reach server files would have every query
/// refused).
pub(crate) async fn read_only(
    name: &str,
    connector: &dyn DatabaseConnector,
) -> Result<(), Refusal> {
    has_read_only_path(name, connector)?;
    let mut answer = connector.read_only_ready().await;
    if answer.as_ref().is_err_and(no_answer) {
        tokio::time::sleep(RETRY_AFTER).await;
        answer = connector.read_only_ready().await;
    }
    answer.map_err(|e| {
        let (name, said) = (name.to_string(), e.to_string());
        match no_answer(&e) {
            true => Refusal::NoAnswer { name, cause: said },
            false => Refusal::NotReady {
                name,
                verdict: said,
            },
        }
    })
}

/// Whether the check failed to ask rather than being told no. A connector
/// reports its own verdict ("this role can write") as `Other`; a dropped
/// connection arrives as a connection error or a failed statement.
fn no_answer(error: &ConnectorError) -> bool {
    !matches!(error, ConnectorError::Other(_))
}

#[cfg(test)]
#[path = "react_refusal_tests.rs"]
mod tests;
