//! Finding messages in the mail log: newest first, by state and by a word of the
//! sender or subject, a bounded look at a time.
//!
//! The log is objects, not rows, so a search reads records. One request looks at
//! [`LOOKS`] messages at most and answers how far back it got: the caller asks
//! again from there. A state is read off the key and the run's row, so a filter
//! opens only what it shows.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use futures::StreamExt;
use oxy_custom_apps::storage::held_mail::{self, MAX_HELD_AGE};
use oxy_custom_apps::storage::mail_log::{self, LogEntry, LogState};
use oxy_custom_apps_runtime::mail_intake::HeldMail;
use oxy_custom_apps_runtime::mail_record::MailRecord;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::runs::{self, MailRun};
use crate::environment_scope::ScopeError;

/// The most messages one request looks at.
const LOOKS: usize = 500;
/// The messages listed at a time.
const CHUNK: usize = 100;
/// Records read at once.
const READS: usize = 16;

/// What became of a message, as the page shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Handed to the function, which has not finished.
    Running,
    Delivered,
    /// The function failed on it, and no try is left.
    Failed,
    Held,
    Rejected,
    Discarded,
    /// Held for as long as held mail is kept, and nobody released it.
    Expired,
}

/// The states a person filters by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    Held,
    Failed,
    Rejected,
    Delivered,
}

impl Filter {
    fn takes(self, state: State) -> bool {
        match self {
            Self::Held => state == State::Held,
            Self::Failed => state == State::Failed,
            Self::Rejected => state == State::Rejected,
            Self::Delivered => matches!(state, State::Delivered | State::Running),
        }
    }
}

/// One message of the list.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MailMessage {
    pub id: String,
    pub from: Option<String>,
    pub from_name: Option<String>,
    pub subject: String,
    pub received_at: DateTime<Utc>,
    pub state: State,
    /// Why it was held or rejected.
    pub reason: Option<String>,
    pub test: bool,
    pub size: u64,
    pub attachment_count: usize,
    /// The last run it started.
    pub run_id: Option<String>,
}

impl MailMessage {
    pub(super) fn of(record: &MailRecord, state: State) -> Self {
        // Why it once was held says nothing of mail a person released.
        let says_why = matches!(state, State::Held | State::Rejected | State::Expired);
        Self {
            id: record.id.clone(),
            from: record.from.clone(),
            from_name: record.from_name.clone(),
            subject: record.subject.clone(),
            received_at: record.received_at,
            state,
            reason: record.reason.clone().filter(|_| says_why),
            test: record.test,
            size: record.size,
            attachment_count: record.attachment_count,
            run_id: record.run_ids.last().cloned(),
        }
    }
}

/// What to look for, from where.
#[derive(Debug, Default)]
pub(super) struct Wanted {
    pub filter: Option<Filter>,
    /// Lower-case, or empty for every message.
    pub words: String,
    /// Look past this message.
    pub after: Option<String>,
    pub limit: usize,
}

impl Wanted {
    fn names(&self, record: &MailRecord) -> bool {
        self.words.is_empty()
            || [
                &record.from,
                &record.from_name,
                &Some(record.subject.clone()),
            ]
            .into_iter()
            .flatten()
            .any(|field| field.to_lowercase().contains(&self.words))
    }
}

/// The body of `POST /{id}/mail/messages/search`'s answer.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Found {
    pub messages: Vec<MailMessage>,
    /// Ask again with this as `cursor`; `null` when nothing older is left.
    pub next: Option<String>,
    /// How far back this answer looked, when something older is left.
    pub searched_to: Option<DateTime<Utc>>,
}

impl Found {
    fn stopping_at(mut self, id: &str, at: DateTime<Utc>) -> Self {
        self.next = Some(id.to_string());
        self.searched_to = Some(at);
        self
    }
}

pub(super) type Target<'a> = (Uuid, &'a AppEnvironment);

pub(super) async fn find(
    db: &DatabaseConnection,
    target: Target<'_>,
    wanted: &Wanted,
) -> Result<Found, ScopeError> {
    if wanted.filter == Some(Filter::Held) {
        return find_held(target, wanted).await;
    }
    let mut found = Found::default();
    let mut after = wanted.after.clone();
    let mut looked = 0;
    loop {
        let page = mail_log::page(target.0, target.1, after.as_deref(), CHUNK)
            .await
            .map_err(unread)?;
        let Some(last) = page.entries.last().cloned() else {
            return Ok(found);
        };
        let states = states_of(db, &page.entries, Utc::now()).await?;
        if let Some(at) = take_from(&mut found, (&page.entries, &states), wanted).await? {
            let is_end = !page.more && at.id == last.id;
            return Ok(match is_end {
                true => found,
                false => found.stopping_at(&at.id, arrived(&at)),
            });
        }
        if !page.more {
            return Ok(found);
        }
        looked += page.entries.len();
        if looked >= LOOKS {
            return Ok(found.stopping_at(&last.id, arrived(&last)));
        }
        after = Some(last.id);
    }
}

/// Add the wanted ones of `entries` to `found`, in order; the entry it stopped at
/// when the answer is full.
async fn take_from(
    found: &mut Found,
    (entries, states): (&[LogEntry], &[State]),
    wanted: &Wanted,
) -> Result<Option<LogEntry>, ScopeError> {
    let candidates: Vec<(LogEntry, State)> = entries
        .iter()
        .cloned()
        .zip(states.iter().copied())
        .filter(|(_, state)| wanted.filter.is_none_or(|filter| filter.takes(*state)))
        .collect();
    let mut records = futures::stream::iter(candidates)
        .map(|(entry, state)| async move {
            let record = read(&entry).await;
            (entry, state, record)
        })
        .buffered(READS);
    while let Some((entry, state, record)) = records.next().await {
        let Some(record) = record?.filter(|record| wanted.names(record)) else {
            continue;
        };
        found.messages.push(MailMessage::of(&record, state));
        if found.messages.len() >= wanted.limit {
            return Ok(Some(entry));
        }
    }
    Ok(None)
}

/// The held messages, from the held store and not the log: mail held before
/// there was a log is there too, and it is what a person has to act on.
async fn find_held((app, environment): Target<'_>, wanted: &Wanted) -> Result<Found, ScopeError> {
    let metas = held_mail::list_meta(app, environment)
        .await
        .map_err(unread)?;
    let mut held: Vec<MailMessage> = metas
        .iter()
        .filter_map(|bytes| serde_json::from_slice::<HeldMail>(bytes).ok())
        .filter(|held| wanted.after.as_ref().is_none_or(|after| held.id < *after))
        .map(MailRecord::of_held)
        .filter(|record| wanted.names(record))
        .map(|record| MailMessage::of(&record, State::Held))
        .collect();
    let more = held.len() > wanted.limit;
    held.truncate(wanted.limit);
    let last = held.last().map(|m| (m.id.clone(), m.received_at));
    let found = Found {
        messages: held,
        ..Found::default()
    };
    Ok(match last.filter(|_| more) {
        Some((id, at)) => found.stopping_at(&id, at),
        None => found,
    })
}

fn arrived(entry: &LogEntry) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(entry.millis()).unwrap_or_default()
}

/// The entry's record; `None` for one that changed state since it was listed, or
/// that this version cannot read.
pub(super) async fn read(entry: &LogEntry) -> Result<Option<MailRecord>, ScopeError> {
    let bytes = entry.read().await.map_err(unread)?;
    Ok(bytes.and_then(|bytes| serde_json::from_slice(&bytes).ok()))
}

pub(super) fn unread(e: impl std::fmt::Display) -> ScopeError {
    ScopeError::internal("reading the mail log failed", e)
}

/// The state of each entry, at `now`.
pub(super) async fn states_of(
    db: &DatabaseConnection,
    entries: &[LogEntry],
    now: DateTime<Utc>,
) -> Result<Vec<State>, ScopeError> {
    let ids: Vec<String> = entries
        .iter()
        .filter_map(|e| match &e.state {
            LogState::Delivered { run_id, .. } => Some(run_id.clone()),
            _ => None,
        })
        .collect();
    let runs = runs::read(db, &ids)
        .await
        .map_err(|e| ScopeError::internal("reading mail runs failed", e))?;
    Ok(entries.iter().map(|e| state(e, &runs, now)).collect())
}

fn state(entry: &LogEntry, runs: &HashMap<String, MailRun>, now: DateTime<Utc>) -> State {
    match &entry.state {
        LogState::Held if now - arrived(entry) > MAX_HELD_AGE => State::Expired,
        LogState::Held => State::Held,
        LogState::Rejected => State::Rejected,
        LogState::Discarded => State::Discarded,
        // A run whose row is gone was long finished.
        LogState::Delivered { run_id, .. } => match runs.get(run_id) {
            Some(run) if run.is_failed() => State::Failed,
            Some(run) if !run.is_done() => State::Running,
            _ => State::Delivered,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filter_takes_its_own_states() {
        let all = [
            State::Running,
            State::Delivered,
            State::Failed,
            State::Held,
            State::Rejected,
            State::Discarded,
            State::Expired,
        ];
        let taken = |filter: Filter| -> Vec<State> {
            all.into_iter().filter(|s| filter.takes(*s)).collect()
        };
        assert_eq!(taken(Filter::Held), [State::Held]);
        assert_eq!(taken(Filter::Failed), [State::Failed]);
        assert_eq!(taken(Filter::Rejected), [State::Rejected]);
        assert_eq!(taken(Filter::Delivered), [State::Running, State::Delivered]);
    }
}
