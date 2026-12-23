//! What became of every message sent to an app environment: the console's list.
//!
//! One small JSON object per message, the caller's record (`MailRecord`, in
//! `oxy-custom-apps-runtime`: this store reads none of it). A sender and a
//! subject are the org's data, so this is object storage and not a table of
//! Oxy's, and it sits beside the held mail, **outside the app's silo**: an app
//! can neither read who else wrote to it nor edit what is said to have happened.
//!
//! **The key answers the list's questions.** `<root><app>~<env>/<inverted
//! time>-<mail id>/<state>.json`: a listing is newest first, and the state (with
//! the run, once a function was started) is read off the key, so counting a week
//! or finding the failed messages opens no object.
//!
//! A message changes state by writing the new object, then deleting the old. A
//! crash between the two leaves both, and the later state wins ([`LogState`]).

use oxy_shared::custom_app_environment::AppEnvironment;
use uuid::Uuid;

use super::held_mail::{SweepPass, id_millis, put_key, sweep_root};
use super::{StorageError, ops};

/// Every app's mail log lives under this root, one folder per environment.
pub const LOG_ROOT: &str = "customer-app-mail-log/";

/// How long a message stays listed: twice as long as a held one is kept, so a
/// person sees what expired.
pub const MAX_LOG_AGE: chrono::Duration = chrono::Duration::days(60);

/// One more than the 13 digits a millisecond time has until the year 2286.
const TIME_CEILING: i64 = 10_000_000_000_000;

/// What became of a message, in the order one replaces another.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogState {
    /// Waiting for a person.
    Held,
    /// Refused by the platform; nothing was kept.
    Rejected,
    /// Discarded by a person.
    Discarded,
    /// Handed to the function: the last run it started, and which one that is
    /// (1 for the first). Run ids are random, so the number says which is later.
    Delivered { nth: usize, run_id: String },
}

const DELIVERED: &str = "delivered~";

impl LogState {
    fn file(&self) -> Result<String, StorageError> {
        Ok(match self {
            Self::Held => "held.json".to_string(),
            Self::Rejected => "rejected.json".to_string(),
            Self::Discarded => "discarded.json".to_string(),
            Self::Delivered { nth, run_id } if is_run_id(run_id) => {
                format!("{DELIVERED}{nth}~{run_id}.json")
            }
            Self::Delivered { .. } => return Err(StorageError::Invalid("not a run id".into())),
        })
    }

    fn of_file(file: &str) -> Option<Self> {
        match file.strip_suffix(".json")? {
            "held" => Some(Self::Held),
            "rejected" => Some(Self::Rejected),
            "discarded" => Some(Self::Discarded),
            other => {
                let (nth, run_id) = other.strip_prefix(DELIVERED)?.split_once('~')?;
                Some(Self::Delivered {
                    nth: nth.parse().ok()?,
                    run_id: run_id.to_string(),
                })
            }
        }
    }
}

fn is_run_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// One listed message, as its key says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub id: String,
    pub state: LogState,
    key: String,
}

impl LogEntry {
    /// The millisecond time the message arrived.
    pub fn millis(&self) -> i64 {
        id_millis(&self.id).unwrap_or_default()
    }

    /// The record itself; `None` when the message changed state since it was
    /// listed.
    pub async fn read(&self) -> Result<Option<Vec<u8>>, StorageError> {
        Ok(ops::get_key(&self.key).await?.map(|(bytes, _)| bytes))
    }
}

/// One listing, newest first.
#[derive(Debug, Default)]
pub struct LogPage {
    pub entries: Vec<LogEntry>,
    /// Older messages remain past the last entry.
    pub more: bool,
}

/// The prefix of one app environment's log, with its trailing slash.
pub fn prefix(app_id: Uuid, environment: &AppEnvironment) -> String {
    format!("{LOG_ROOT}{app_id}~{}/", environment.name())
}

/// The prefix of message `id`, without its trailing slash. Only an id that says
/// when it was made has one, so no request path climbs out of the log.
fn message(app_id: Uuid, environment: &AppEnvironment, id: &str) -> Result<String, StorageError> {
    let millis = id_millis(id)
        .filter(|millis| (0..TIME_CEILING).contains(millis))
        .ok_or_else(|| StorageError::Invalid(format!("'{id}' is not a mail id")))?;
    let inverted = TIME_CEILING - millis;
    Ok(format!(
        "{}{inverted:014}-{id}",
        prefix(app_id, environment)
    ))
}

/// The entry `key` names under `prefix`.
fn entry(prefix: &str, key: &str) -> Option<LogEntry> {
    let (folder, file) = key.strip_prefix(prefix)?.split_once('/')?;
    let (_, id) = folder.split_once('-')?;
    id_millis(id)?;
    Some(LogEntry {
        id: id.to_string(),
        state: LogState::of_file(file)?,
        key: key.to_string(),
    })
}

/// Say that message `id` is now `state`, replacing whatever was said before.
pub async fn put(
    app_id: Uuid,
    environment: &AppEnvironment,
    id: &str,
    (state, record): (&LogState, Vec<u8>),
) -> Result<(), StorageError> {
    let folder = format!("{}/", message(app_id, environment, id)?);
    let key = format!("{folder}{}", state.file()?);
    put_key(&key, record, "application/json").await?;
    let before: Vec<String> = ops::list_raw(&folder, 100, None)
        .await?
        .objects
        .into_iter()
        .map(|o| o.key)
        .filter(|other| *other != key)
        .collect();
    ops::delete_raw(&before).await?;
    Ok(())
}

/// Say that a message already listed is now `state`, its record as it was. A
/// message nothing was said of (held before there was a log) stays unlisted.
pub async fn set_state(
    app_id: Uuid,
    environment: &AppEnvironment,
    id: &str,
    state: &LogState,
) -> Result<(), StorageError> {
    let Some(entry) = find(app_id, environment, id).await? else {
        return Ok(());
    };
    match entry.read().await? {
        Some(record) => put(app_id, environment, id, (state, record)).await,
        None => Ok(()),
    }
}

/// What is said of message `id`, or `None`.
pub async fn find(
    app_id: Uuid,
    environment: &AppEnvironment,
    id: &str,
) -> Result<Option<LogEntry>, StorageError> {
    let Ok(folder) = message(app_id, environment, id) else {
        return Ok(None);
    };
    let page = ops::list_raw(&format!("{folder}/"), 100, None).await?;
    Ok(entries(&prefix(app_id, environment), &page.objects).pop())
}

/// Up to `limit` messages older than `after` (a mail id; `None` for the newest).
pub async fn page(
    app_id: Uuid,
    environment: &AppEnvironment,
    after: Option<&str>,
    limit: usize,
) -> Result<LogPage, StorageError> {
    let prefix = prefix(app_id, environment);
    let start = match after {
        // `0` follows `/`: past every object of that message.
        Some(id) => Some(format!("{}0", message(app_id, environment, id)?)),
        None => None,
    };
    let page = ops::list_after(&prefix, limit, start).await?;
    Ok(LogPage {
        entries: entries(&prefix, &page.objects),
        more: page.has_more,
    })
}

/// One entry per message of a listing, the later state where two are there.
fn entries(prefix: &str, objects: &[super::StoredObject]) -> Vec<LogEntry> {
    let mut entries: Vec<LogEntry> = Vec::new();
    for found in objects.iter().filter_map(|o| entry(prefix, &o.key)) {
        match entries.last_mut().filter(|last| last.id == found.id) {
            Some(last) if last.state < found.state => *last = found,
            Some(_) => {}
            None => entries.push(found),
        }
    }
    entries
}

/// Delete what is said of messages older than [`MAX_LOG_AGE`], a bounded pass at
/// a time.
pub async fn sweep_expired(
    now: chrono::DateTime<chrono::Utc>,
    resume: Option<String>,
) -> Result<SweepPass, StorageError> {
    sweep_root(LOG_ROOT, now - MAX_LOG_AGE, resume).await
}

#[cfg(test)]
#[path = "mail_log_tests.rs"]
mod tests;
