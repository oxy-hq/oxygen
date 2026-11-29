//! The count of analytics runs that go to the FSM rather than react, with the
//! reason: one `fsm_fallback` event per run, so platform telemetry says who
//! would stop running if the FSM were deleted (Phase 5 step 5 of
//! `internal-docs/agent-engine-runtime.md`, "Counting FSM fallbacks").
//!
//! It is a `tracing` event, not an OTel counter. The question is per
//! workspace and per agent, and neither may be a Prometheus label (the label
//! budget in `internal-docs/platform-metrics.md`); this crate also takes no
//! platform crate (`oxy-telemetry`) in `src/`. A log line carries both, and
//! the platform log store counts it.
//!
//! Nothing here changes which runtime is picked: every function only reports
//! a decision already made. The fields are closed values, the agent's
//! workspace ref and ids. Never a question, a prompt, notes, SQL, a database
//! name or an error text (a connector's error can quote a role or a host).

use agentic_analytics::config::ConfigError;

use crate::platform::PlatformContext;

/// The event's target: filter on it, not on the message.
pub(crate) const TARGET: &str = "oxy::analytics::runtime_pick";

/// Where the run started. A closed set, written as the event's `entry`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    /// A `PipelineBuilder` start a person can answer: a chat (queued or
    /// not), a custom-app ask.
    ServedStart,
    /// A queued agent task the coordinator drives (`TaskSpec::Agent`): an
    /// automation's agent step, a scheduled or backfill agent run. Its row
    /// exists before the start and no person can answer it.
    AgentTask,
    /// A resume (an answer to a question, or a crash recovery).
    ServedResume,
    /// Slack (`run_agentic_streaming`).
    Slack,
    /// The Workspace Health agent probe (`run_agentic_eval`).
    Health,
    /// `oxy test` and the eval route (`run_agentic_streaming_with_states`).
    Harness,
}

impl Entry {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::ServedStart => "served_start",
            Self::AgentTask => "agent_task",
            Self::ServedResume => "served_resume",
            Self::Slack => "slack",
            Self::Health => "health",
            Self::Harness => "harness",
        }
    }

    /// A served start's entry from what [`crate::react_served::decide`]
    /// reads: a row someone else inserted, for a run no person can answer, is
    /// a queued agent task. The executor's `execute_agent` is the only caller
    /// that sets both (`existing_run` and a no-clarification provider); a
    /// queued chat and a custom-app ask name an existing row with a person to
    /// ask, and an auto-accept chat inserts its own row.
    pub(crate) fn of_start(existing_run: bool, can_ask: bool) -> Self {
        match existing_run && !can_ask {
            true => Self::AgentTask,
            false => Self::ServedStart,
        }
    }
}

/// Why the run is on the FSM. A closed set, written as the event's `reason`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reason {
    /// The org's `react_runtime` flag is off.
    FlagOff,
    /// An automation step asked for SQL back (`output: { mode: sql }`).
    SqlMode,
    /// React gets no database for the agent.
    NoDatabases,
    /// A `semantic_only` agent reaches no semantic view.
    NoSemanticViews,
    /// A database has no read-only path (`db_type` names its kind).
    NoReadOnlyConnection,
    /// A read-only path refused this connection (`db_type` names its kind).
    ReadOnlyNotReady,
    /// A resume of a run that started on the FSM.
    FsmResume,
    /// A staff dry run (a platform with a preview scope) where a database
    /// has no read-only path (`db_type` names its kind). The managed Airhouse
    /// has one there (its preview connector's read-only scope); a kind still
    /// counted here (a mirrored DuckDB, a static Airhouse, Snowflake, …) has
    /// none anywhere. A managed Airhouse that withholds the `read_only` claim
    /// is `read_only_not_ready`, not this.
    Preview,
    /// The harness, for an agent that says `runtime: fsm`. An agent with no
    /// key runs react there, and falls back only for a preflight refusal.
    AgentRuntimeFsm,
}

impl Reason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::FlagOff => "flag_off",
            Self::SqlMode => "sql_mode",
            Self::NoDatabases => "no_databases",
            Self::NoSemanticViews => "no_semantic_views",
            Self::NoReadOnlyConnection => "no_read_only_connection",
            Self::ReadOnlyNotReady => "read_only_not_ready",
            Self::FsmResume => "fsm_resume",
            Self::Preview => "preview",
            Self::AgentRuntimeFsm => "agent_runtime_fsm",
        }
    }
}

/// Why [`crate::react_run::preflight`] refuses an agent, typed so the
/// fallback's reason is read from the case and never from the text. Its
/// `Display` is the text the refusal has always had, which the harness and
/// the logs show. A key react ignores is no refusal
/// (`react_config::ignored_keys`).
#[derive(Debug)]
pub(crate) enum Refusal {
    /// No database for the agent.
    NoDatabases,
    /// `semantic_only` with no semantic view (`react_run::require_views`).
    NoViews,
    /// `name` has no read-only path.
    NoReadOnly { name: String, dialect: String },
    /// `name`'s read-only path refused this connection with `error`.
    NotReady {
        name: String,
        dialect: String,
        error: String,
    },
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoDatabases => write!(
                f,
                "failed to build agentic solver: {}",
                ConfigError::NoDatabases
            ),
            Self::NoViews => f.write_str(crate::react_run::NO_VIEWS),
            Self::NoReadOnly { name, dialect } => write!(
                f,
                "runtime: react needs a read-only connection; {name} ({dialect}) has none yet"
            ),
            Self::NotReady {
                name,
                dialect,
                error,
            } => write!(f, "runtime: react cannot use {name} ({dialect}): {error}"),
        }
    }
}

impl From<Refusal> for String {
    fn from(refusal: Refusal) -> Self {
        refusal.to_string()
    }
}

/// One fallback's reason and the one detail it may carry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Fallback {
    pub reason: Reason,
    /// The database's kind, lowercased (`snowflake`), never its name.
    pub db_type: Option<String>,
}

impl Fallback {
    pub(crate) fn because(reason: Reason) -> Self {
        Self {
            reason,
            db_type: None,
        }
    }

    /// The one place a preflight refusal becomes a reason.
    pub(crate) fn refused(refusal: &Refusal) -> Self {
        let typed = |reason, dialect: &String| Self {
            reason,
            db_type: Some(dialect.to_ascii_lowercase()),
        };
        match refusal {
            Refusal::NoDatabases => Self::because(Reason::NoDatabases),
            Refusal::NoViews => Self::because(Reason::NoSemanticViews),
            Refusal::NoReadOnly { dialect, .. } => typed(Reason::NoReadOnlyConnection, dialect),
            Refusal::NotReady { dialect, .. } => typed(Reason::ReadOnlyNotReady, dialect),
        }
    }

    /// [`Self::refused`] on `platform`: a database with no read-only path in
    /// a staff dry run (a [`PlatformContext::preview_scope`]) is `preview`,
    /// with its kind, so a dry run's count reads apart from a served chat's.
    /// The managed Airhouse is no longer one of them: its preview connector
    /// has a read-only path, and a refused readiness keeps its own reason. Every
    /// other refusal, and every refusal on any other host (a preview-pinned
    /// request and a staging ask included, which get the managed Airhouse's
    /// read-only connection held), reads as it does anywhere.
    pub(crate) fn refused_on(platform: &dyn PlatformContext, refusal: &Refusal) -> Self {
        let fallback = Self::refused(refusal);
        match fallback.reason {
            Reason::NoReadOnlyConnection if platform.preview_scope().is_some() => Self {
                reason: Reason::Preview,
                ..fallback
            },
            _ => fallback,
        }
    }

    /// Why a run that did not ask for react is not on it, with the flag
    /// read: `None` is a run that goes to react. A run that wants SQL back
    /// says so whatever the flag says, since only the FSM can answer it and
    /// deleting the FSM breaks it either way. A staff preview reads the
    /// previewed org's flag, so its off flag is `flag_off` too.
    pub(crate) fn unpicked(flag: bool, sql: bool) -> Option<Self> {
        match (sql, flag) {
            (true, _) => Some(Self::because(Reason::SqlMode)),
            (false, true) => None,
            (false, false) => Some(Self::because(Reason::FlagOff)),
        }
    }
}

/// Which run fell back: its entry, the agent's workspace ref, and the run's
/// id where it has one (a headless run has none).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Site<'a> {
    pub entry: Entry,
    pub agent: &'a str,
    pub run_id: Option<&'a str>,
}

/// Emits the one `fsm_fallback` event for a run. Each pick site calls it
/// exactly once, on the branch that sends the run to the FSM.
pub(crate) fn emit(platform: &dyn PlatformContext, site: Site<'_>, fallback: &Fallback) {
    let workspace_id = platform.workspace_id();
    tracing::info!(
        target: TARGET,
        entry = site.entry.as_str(),
        reason = fallback.reason.as_str(),
        db_type = fallback.db_type.as_deref(),
        workspace_id = %workspace_id,
        agent = site.agent,
        run_id = site.run_id,
        "fsm_fallback"
    );
}

#[cfg(test)]
#[path = "fsm_fallback_tests.rs"]
pub(crate) mod tests;
