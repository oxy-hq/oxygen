//! A page of runs with their effective state and event logs, in one read of
//! the event table: what opening a chat thread shows of each of its runs.

use sea_orm::{DatabaseConnection, DbErr};

use crate::lifecycle::crud::events::{EventRow, get_all_events_for_runs};
use crate::lifecycle::entity::run;

use super::effective_run_state;

/// What a thread shows of one run: its effective state, as
/// [`super::get_effective_run_state`] gives it, and its whole event log in
/// `seq` order, as [`crate::lifecycle::crud::events::get_all_events`] gives it.
pub struct RunLog {
    pub status: String,
    pub error_message: Option<String>,
    pub events: Vec<EventRow>,
}

impl RunLog {
    /// The log of a run whose events could not be read: the state its row
    /// alone gives (an answered run is `done`; any other has its stored
    /// status and error), and no events.
    pub fn unread(run: &run::Model) -> Self {
        let (status, error_message) = effective_run_state(run, None);
        Self {
            status,
            error_message,
            events: Vec::new(),
        }
    }
}

/// [`super::get_effective_run_state`] and `get_all_events` for every run in
/// `runs`, from one read of the event table ([`get_all_events_for_runs`])
/// instead of two reads per run.
///
/// One [`RunLog`] per run, in the order of `runs`. Each run's state is derived
/// from the last of its events, the event `get_effective_run_state` reads
/// (`(run_id, seq)` is unique, so "last" is one row).
pub async fn get_run_logs(
    db: &DatabaseConnection,
    runs: &[run::Model],
) -> Result<Vec<RunLog>, DbErr> {
    let run_ids: Vec<String> = runs.iter().map(|r| r.id.clone()).collect();
    let mut events_by_run = get_all_events_for_runs(db, &run_ids).await?;
    Ok(runs
        .iter()
        .map(|run| {
            let events: Vec<EventRow> = events_by_run
                .remove(&run.id)
                .unwrap_or_default()
                .into_iter()
                .map(EventRow::from)
                .collect();
            let last = events.last().map(|e| (e.event_type.as_str(), &e.payload));
            let (status, error_message) = effective_run_state(run, last);
            RunLog {
                status,
                error_message,
                events,
            }
        })
        .collect())
}
