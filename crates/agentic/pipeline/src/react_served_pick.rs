//! What a served analytics start stamps on its row, and the log it continues,
//! both settled before the run row is written.

use sea_orm::DatabaseConnection;
use serde_json::Value;

use crate::PipelineError;
use crate::react_mode::sql_stamp;
use crate::react_resume::{
    PriorLog, RecordedRuntime, no_person_stamp, prior_log, react_stamp, read_log, runtime_of,
};

/// What [`decide`] reads.
pub(crate) struct PickInput<'a> {
    pub db: &'a DatabaseConnection,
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

/// What a served start stamps and continues.
pub(crate) struct Pick {
    /// The stamp for a row this start inserts ([`stamp_runtime`]); an existing
    /// row already has it merged.
    pub runtime_patch: Value,
    /// The run's log, read only for a run recorded `react`.
    pub log: Option<PriorLog>,
}

/// Decided before the insert: the row says `runtime: react` from its first
/// moment, with `can_ask: false` for a run no person can answer and
/// `output_mode: sql` for one that returns SQL. A resume routes on it and
/// rebuilds with it, so on an existing row a stamp that fails fails the start.
pub(crate) async fn decide(input: PickInput<'_>) -> Result<Pick, PipelineError> {
    let PickInput {
        db,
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
    let runtime_patch = sql_stamp(no_person_stamp(react_stamp(), can_ask), sql_mode);
    if existing_run {
        agentic_runtime::crud::merge_run_metadata(db, run_id, runtime_patch.clone()).await?;
    }
    Ok(Pick { runtime_patch, log })
}

/// Merges `patch` into run metadata being inserted.
pub(crate) fn stamp_runtime(metadata: &mut Value, patch: &Value) {
    if let (Some(map), Some(keys)) = (metadata.as_object_mut(), patch.as_object()) {
        map.extend(keys.clone());
    }
}
