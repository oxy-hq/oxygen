//! Which runtime a served analytics start runs on, decided once before the
//! run row is written, and the `runtime` stamp that records it.

use sea_orm::DatabaseConnection;
use serde_json::Value;

use super::{FSM, REACT, RUNTIME_KEY};
use crate::PipelineError;
use crate::fsm_fallback::{self, Entry, Site};
use crate::platform::PlatformContext;
use crate::react_mode::sql_stamp;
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
    /// `PipelineBuilder::analytics_sql_mode`). Recorded on the row, so a
    /// resume still returns SQL.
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
    let react = continued || served_or_count(platform, (entry, agent_id, run_id)).await;
    let patch = match continued {
        true => Some(react_stamp()),
        false => runtime_patch(react, existing_run),
    };
    let patch = no_person_stamp(patch, react, can_ask);
    let patch = sql_stamp(patch, react, sql_mode);
    if existing_run && let Some(patch) = patch.clone() {
        stamp_existing_run(db, run_id, patch, react).await?;
    }
    Ok(Pick {
        react,
        runtime_patch: patch,
        log,
    })
}

/// [`picks_served`] for a served start, counting the run when it is not
/// picked (`fsm_fallback`).
async fn served_or_count(
    platform: &dyn PlatformContext,
    (entry, agent, run_id): (Entry, &str, &str),
) -> bool {
    let react = picks_served(platform).await;
    if !react {
        let site = Site {
            entry,
            agent,
            run_id: Some(run_id),
        };
        fsm_fallback::emit(platform, site);
    }
    react
}

/// Whether this served run goes to the react runtime: the org's
/// `react_runtime` flag is on, which is the only switch. A run no person can
/// answer (an auto-accept chat, a delegation child, a scheduled or backfill
/// run) is built with no `ask_user`, and one that wants SQL back ends through
/// `submit_sql` ([`crate::react_mode::RunMode`]). An agent react cannot serve
/// fails with the reason ([`crate::react_refusal`]).
pub(crate) async fn picks_served(platform: &dyn PlatformContext) -> bool {
    platform.react_runtime_enabled().await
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
