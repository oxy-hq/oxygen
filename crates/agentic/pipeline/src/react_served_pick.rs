//! Which runtime a served analytics start runs on, decided once before the
//! run row is written, and the `runtime` stamp that records it.

use agentic_analytics::config::AgentConfig;
use sea_orm::DatabaseConnection;
use serde_json::Value;

use super::{FSM, REACT, RUNTIME_KEY};
use crate::PipelineError;
use crate::fsm_fallback::{self, Entry, Fallback, Site};
use crate::platform::PlatformContext;
use crate::react_resume::{
    PriorLog, RecordedRuntime, holds_react, no_person_stamp, prior_log, react_stamp, read_log,
    runtime_of,
};

/// What [`decide`] reads.
pub(crate) struct PickInput<'a> {
    pub platform: &'a dyn PlatformContext,
    pub db: &'a DatabaseConnection,
    pub agent_id: &'a str,
    pub run_id: &'a str,
    /// Whether the run can put a question to a person (no injected human
    /// input). `false` for an auto-accept chat, a delegation child (an
    /// automation step) and a scheduled or backfill agent run: they run on
    /// react too, with no `ask_user`, and the stamp records it.
    pub can_ask: bool,
    /// The automation step asked for SQL back (`output: { mode: sql }`,
    /// `PipelineBuilder::analytics_sql_mode`): only the FSM returns SQL
    /// without running it, so the run stays on the FSM.
    pub sql_mode: bool,
    /// Whether the run row exists already (`skip_db_insert`).
    pub existing_run: bool,
    pub recorded: &'a RecordedRuntime,
}

/// What a served start runs on.
pub(crate) struct Pick {
    pub react: bool,
    /// The `runtime` stamp for a row this start inserts
    /// ([`stamp_runtime`]); an existing row already has it merged.
    pub runtime_patch: Option<Value>,
    /// The run's log, read only for a run recorded `react`.
    pub log: Option<PriorLog>,
    /// The log holds a react attempt: the run continues on react whatever
    /// the flag or the agent's databases say now.
    pub continued: bool,
    /// Where the run started, for the `fsm_fallback` count
    /// ([`Entry::of_start`]).
    pub entry: Entry,
}

/// Decided before the insert: a react run's row says so from its first
/// moment (`runtime: react`, and `can_ask: false` for a run no person can
/// answer), which is what a resume routes on and rebuilds with. A re-driven
/// run whose log holds a react attempt stays on react, whatever the flag or
/// the agent's key now say, a run no person can answer included (a
/// re-claimed automation step). On an existing row the stamp is merged here:
/// a `react` stamp that fails fails the start (a resume routes on it); an
/// `fsm` one is logged and the start goes on.
pub(crate) async fn decide(input: PickInput<'_>) -> Result<Pick, PipelineError> {
    let PickInput {
        platform,
        db,
        agent_id,
        run_id,
        can_ask,
        sql_mode,
        existing_run,
        recorded,
    } = input;
    let recorded = match existing_run {
        true => runtime_of(db, run_id, recorded).await,
        false => None,
    };
    let log = prior_log(recorded.as_deref(), || read_log(db, run_id)).await;
    let continued = log.as_ref().is_some_and(holds_react);
    let entry = Entry::of_start(existing_run, can_ask);
    let react = continued || served_or_count(platform, (entry, agent_id, run_id), sql_mode).await;
    let patch = match continued {
        true => Some(react_stamp()),
        false => runtime_patch(react, existing_run),
    };
    let patch = no_person_stamp(patch, react, can_ask);
    if existing_run && let Some(patch) = patch.clone() {
        stamp_existing_run(db, run_id, patch, react).await?;
    }
    Ok(Pick {
        react,
        runtime_patch: patch,
        log,
        continued,
        entry,
    })
}

/// [`picks_served`] for a served start, counting the run when it is not
/// picked (`fsm_fallback`).
async fn served_or_count(
    platform: &dyn PlatformContext,
    (entry, agent, run_id): (Entry, &str, &str),
    sql_mode: bool,
) -> bool {
    let Some(fallback) = served_fallback(platform, agent, sql_mode).await else {
        return true;
    };
    let site = Site {
        entry,
        agent,
        run_id: Some(run_id),
    };
    fsm_fallback::emit(platform, site, &fallback);
    false
}

/// Whether this served run goes to the react runtime: the org's
/// `react_runtime` flag is on, and the run does not want SQL back
/// (`sql_mode`: an automation step with `output: { mode: sql }`, which only
/// the FSM can answer without running the SQL). A run no person can answer
/// (an auto-accept chat, a delegation child, a scheduled or backfill run)
/// goes to react as a chat does, built with no `ask_user`
/// ([`crate::react_run::build_react_run_for`]): its parent reads only the
/// answer text, which react returns as the FSM does. The flag is the only
/// switch: an agent's `runtime:` key is read by `oxy test` alone, so turning
/// react off never needs a pull request. An agent react cannot serve falls
/// back to the FSM once its connectors are built ([`serves_react`]).
pub(crate) async fn picks_served(
    platform: &dyn PlatformContext,
    agent_id: &str,
    sql_mode: bool,
) -> bool {
    served_fallback(platform, agent_id, sql_mode)
        .await
        .is_none()
}

/// Why [`picks_served`] does not pick react, or `None` when it does.
async fn served_fallback(
    platform: &dyn PlatformContext,
    agent_id: &str,
    sql_mode: bool,
) -> Option<Fallback> {
    let flag = platform.react_runtime_enabled().await;
    if flag && sql_mode {
        tracing::info!(
            agent_id,
            "react_runtime is on; this run asks for SQL back (output: sql), which only the \
             fsm returns without running it, so it uses the fsm"
        );
    }
    Fallback::unpicked(flag, sql_mode)
}

/// The `runtime` key for this attempt: `react` when it was picked. A row
/// that existed before this start (a re-driven run) is stamped `fsm` when it
/// was not, so the key names the latest attempt's runtime even if an earlier
/// one was stamped `react`. A fresh FSM run carries no key.
pub(crate) fn runtime_patch(picked: bool, existing_run: bool) -> Option<Value> {
    match (picked, existing_run) {
        (true, _) => Some(serde_json::json!({ RUNTIME_KEY: REACT })),
        (false, true) => Some(serde_json::json!({ RUNTIME_KEY: FSM })),
        (false, false) => None,
    }
}

/// What [`serves_react`] checks an agent against: the inputs the react
/// build would get.
pub(crate) struct ServeCheck<'a> {
    pub platform: &'a dyn PlatformContext,
    pub config: &'a AgentConfig,
    pub inputs: super::ServedInputs,
    /// The directory the agent's `context:` globs resolve under, as the
    /// build's.
    pub base_dir: &'a std::path::Path,
}

/// After the connectors are built: whether a picked run stays on react, and
/// on what inputs (`None`: the FSM). A run continuing a react attempt always
/// does, on the inputs as given. A fresh one falls back to the FSM, with its
/// row re-stamped `fsm` and the reason logged and counted (`fsm_fallback`),
/// when the react build would refuse the agent ([`checked`]); otherwise it
/// runs on the inputs that check passed, marked
/// [`super::ServedInputs::preflighted`], so its build does not run the same
/// check again. With the flag the only switch, an org's other agents keep
/// answering.
pub(crate) async fn serves_react(
    db: &DatabaseConnection,
    run_id: &str,
    pick: &Pick,
    check: ServeCheck<'_>,
) -> Option<super::ServedInputs> {
    if !pick.react || pick.continued {
        return pick.react.then_some(check.inputs);
    }
    let (platform, agent) = (check.platform, check.inputs.agent_id.clone());
    let why = match checked(check).await {
        Ok(inputs) => return Some(inputs),
        Err(why) => why,
    };
    tracing::info!(run_id, reason = %why, "react_runtime is on; this agent runs on the fsm");
    let site = Site {
        entry: pick.entry,
        agent: &agent,
        run_id: Some(run_id),
    };
    fsm_fallback::emit(platform, site, &Fallback::refused_on(platform, &why));
    let fsm = serde_json::json!({ RUNTIME_KEY: FSM });
    let _ = stamp_existing_run(db, run_id, fsm, false).await;
    None
}

/// [`checked`]'s refusal as its text, for the tests.
#[cfg(test)]
pub(crate) async fn cannot_serve(check: ServeCheck<'_>) -> Option<String> {
    checked(check).await.err().map(String::from)
}

/// The inputs with their read-only connectors
/// ([`super::read_only_inputs`]), marked preflighted, or why the react build
/// would refuse the agent: the build's own [`crate::react_run::refusal`], on
/// the context the build would get ([`super::build_context`], with the
/// thinking and model overrides). A key react ignores is no reason: the
/// agent is served without it (`react_config::ignored_keys`).
async fn checked(check: ServeCheck<'_>) -> Result<super::ServedInputs, fsm_fallback::Refusal> {
    let mut inputs = super::read_only_inputs(check.platform, check.inputs).await;
    let ctx = super::build_context(check.platform, check.config, inputs.clone());
    crate::react_run::refusal(check.config, &ctx, check.base_dir).await?;
    inputs.preflighted = true;
    Ok(inputs)
}

/// Merges `patch` (from [`runtime_patch`]) into run metadata being inserted.
pub(crate) fn stamp_runtime(metadata: &mut Value, patch: &Value) {
    if let (Some(map), Some(keys)) = (metadata.as_object_mut(), patch.as_object()) {
        map.extend(keys.clone());
    }
}

/// Merges `patch` into a run row someone else inserted (the queued chat's
/// handler, a re-driven attempt), keeping its other metadata. A failed
/// `react` stamp is an error; a failed `fsm` stamp only leaves the key of an
/// earlier attempt, so it is logged.
async fn stamp_existing_run(
    db: &DatabaseConnection,
    run_id: &str,
    patch: Value,
    react: bool,
) -> Result<(), PipelineError> {
    let merged = agentic_runtime::crud::merge_run_metadata(db, run_id, patch).await;
    match merged {
        Ok(_) => Ok(()),
        Err(e) if react => Err(e.into()),
        Err(e) => {
            tracing::warn!(run_id, error = %e, "react: runtime: fsm stamp not written");
            Ok(())
        }
    }
}
