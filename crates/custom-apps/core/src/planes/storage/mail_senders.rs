//! Senders a person allowed to mail an app's environment, beside the ones its
//! manifest lists in `mail.allowFrom`
//! (`internal-docs/2026-12-11-document-intake-design.md` §5.3).
//!
//! **Outside the app's silo, on purpose**, as [`held_mail`](super::held_mail)
//! is: entries sit under `customer-app-mail-senders/<app_id>/<env>/`, not under
//! `customer-app-storage/`, so no `ctx.storage` call can name, read or write
//! them. An app must never be able to widen who may start its function.
//!
//! One object per entry, named by an id derived from the pattern: adding and
//! removing are single writes, so two people at once cannot lose a removal, and
//! the intake finds the entries that match a sender with two reads.

use chrono::{DateTime, Utc};
use oxy_shared::custom_app_environment::AppEnvironment;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{PutOptions, StorageError, bucket, local, ops, s3};

/// Every app's allowed senders live under this root.
pub const SENDERS_ROOT: &str = "customer-app-mail-senders/";

/// The most senders one app environment lists.
pub const MAX_SENDERS_PER_ENVIRONMENT: usize = 200;

/// The longest address or pattern taken.
const MAX_PATTERN_CHARS: usize = 254;

/// Mailbox providers anyone may sign up to: a whole-domain entry for one would
/// allow any stranger.
const PUBLIC_PROVIDERS: [&str; 11] = [
    "gmail.com",
    "googlemail.com",
    "outlook.com",
    "hotmail.com",
    "live.com",
    "yahoo.com",
    "icloud.com",
    "me.com",
    "aol.com",
    "proton.me",
    "protonmail.com",
];

/// One allowed sender, as stored and as the routes answer it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailSender {
    pub id: Uuid,
    /// An exact address, or `*@domain`; lower-case.
    pub pattern: String,
    pub added_by: Uuid,
    pub added_at: DateTime<Utc>,
}

/// Why a pattern is not taken. The message is shown to the person who typed it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PatternRefusal {
    #[error("enter an address like name@vendor.com, or *@vendor.com for a whole domain")]
    Malformed,
    #[error(
        "anyone can get an address at {0}, so the whole domain cannot be allowed: \
         allow the exact address instead"
    )]
    PublicProvider(String),
}

/// What [`add`] came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Added {
    Stored(MailSender),
    /// The pattern is already listed.
    Unchanged,
    /// The environment already lists [`MAX_SENDERS_PER_ENVIRONMENT`].
    Full,
}

/// `raw` as a pattern that may be stored: trimmed and lower-case, an exact
/// address or `*@domain`.
pub fn parse_pattern(raw: &str) -> Result<String, PatternRefusal> {
    let pattern = raw.trim().to_lowercase();
    let (local, domain) = pattern.split_once('@').ok_or(PatternRefusal::Malformed)?;
    let whole_domain = local == "*";
    if pattern.len() > MAX_PATTERN_CHARS
        || !is_domain(domain)
        || !(whole_domain || is_local_part(local))
    {
        return Err(PatternRefusal::Malformed);
    }
    if whole_domain && PUBLIC_PROVIDERS.contains(&domain) {
        return Err(PatternRefusal::PublicProvider(domain.to_string()));
    }
    Ok(pattern)
}

fn is_local_part(local: &str) -> bool {
    !local.is_empty()
        && local
            .chars()
            .all(|c| !c.is_whitespace() && !c.is_control() && !"*@<>()[],;:\"\\".contains(c))
}

/// Two or more labels of letters, digits and hyphens.
fn is_domain(domain: &str) -> bool {
    domain.contains('.')
        && domain.split('.').all(|label| {
            !label.is_empty() && label.chars().all(|c| c.is_alphanumeric() || c == '-')
        })
}

/// The prefix of one app's allowed senders, across its environments.
fn app_root(app_id: Uuid) -> String {
    format!("{SENDERS_ROOT}{app_id}/")
}

/// The prefix of one app environment's allowed senders.
pub fn prefix(app_id: Uuid, environment: &AppEnvironment) -> String {
    format!("{}{}/", app_root(app_id), environment.name())
}

/// The id of `pattern`'s entry: the same pattern is always the same object.
pub fn sender_id(pattern: &str) -> Uuid {
    Uuid::new_v5(&Uuid::NAMESPACE_URL, pattern.as_bytes())
}

fn key(app_id: Uuid, environment: &AppEnvironment, id: Uuid) -> String {
    format!("{}{id}.json", prefix(app_id, environment))
}

async fn read(key: &str) -> Result<Option<MailSender>, StorageError> {
    let Some((bytes, _)) = ops::get_key(key).await? else {
        return Ok(None);
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|e| StorageError::Io(format!("unreadable allowed sender {key}: {e}")))
}

async fn keys(app_id: Uuid, environment: &AppEnvironment) -> Result<Vec<String>, StorageError> {
    // One page holds them all: the ceiling is well under a page.
    let page = ops::list_raw(&prefix(app_id, environment), 1000, None).await?;
    Ok(page.objects.into_iter().map(|o| o.key).collect())
}

/// Allow `pattern` (from [`parse_pattern`]) in the environment. Two adds at the
/// same instant may overshoot the ceiling by one each.
pub async fn add(
    app_id: Uuid,
    environment: &AppEnvironment,
    pattern: &str,
    added_by: Uuid,
) -> Result<Added, StorageError> {
    let id = sender_id(pattern);
    let key = key(app_id, environment, id);
    if ops::get_key(&key).await?.is_some() {
        return Ok(Added::Unchanged);
    }
    if keys(app_id, environment).await?.len() >= MAX_SENDERS_PER_ENVIRONMENT {
        return Ok(Added::Full);
    }
    let sender = MailSender {
        id,
        pattern: pattern.to_string(),
        added_by,
        added_at: Utc::now(),
    };
    let body = serde_json::to_vec(&sender).map_err(|e| StorageError::Io(e.to_string()))?;
    write(&key, body).await?;
    Ok(Added::Stored(sender))
}

async fn write(key: &str, body: Vec<u8>) -> Result<(), StorageError> {
    let content_type = "application/json";
    let opts = PutOptions {
        content_type: Some(content_type.to_string()),
        allow_overwrite: true,
        ..PutOptions::default()
    };
    match bucket() {
        Some(bucket) => s3::put(&bucket, key, body, content_type, &opts, None).await,
        None => local::put(key, body, true, None).await,
    }
}

/// The environment's allowed senders, oldest first.
pub async fn list(
    app_id: Uuid,
    environment: &AppEnvironment,
) -> Result<Vec<MailSender>, StorageError> {
    let keys = keys(app_id, environment).await?;
    let read_all = keys.iter().map(|key| read(key));
    let mut senders: Vec<MailSender> = futures::future::try_join_all(read_all)
        .await?
        .into_iter()
        .flatten()
        .collect();
    senders.sort_by(|a, b| (a.added_at, &a.pattern).cmp(&(b.added_at, &b.pattern)));
    Ok(senders)
}

/// The listed patterns that match the address `from`: the address itself and
/// its whole domain.
pub async fn matching(
    app_id: Uuid,
    environment: &AppEnvironment,
    from: &str,
) -> Result<Vec<String>, StorageError> {
    let from = from.trim().to_lowercase();
    let Some((_, domain)) = from.rsplit_once('@') else {
        return Ok(Vec::new());
    };
    let mut patterns = Vec::new();
    for candidate in [from.clone(), format!("*@{domain}")] {
        let key = key(app_id, environment, sender_id(&candidate));
        patterns.extend(read(&key).await?.map(|sender| sender.pattern));
    }
    Ok(patterns)
}

/// Remove entry `id`; `None` when there is none.
pub async fn remove(
    app_id: Uuid,
    environment: &AppEnvironment,
    id: Uuid,
) -> Result<Option<MailSender>, StorageError> {
    let key = key(app_id, environment, id);
    let Some(sender) = read(&key).await? else {
        return Ok(None);
    };
    match bucket() {
        Some(bucket) => s3::delete_prefix(&bucket, &key).await?,
        None => {
            local::delete(std::slice::from_ref(&key)).await?;
        }
    }
    Ok(Some(sender))
}

/// Drop every entry of the app, in every environment (the app is being deleted).
pub async fn delete_app(app_id: Uuid) -> Result<(), StorageError> {
    delete_under(&app_root(app_id)).await
}

/// Drop one environment's entries (a sandbox is being torn down).
pub async fn delete_environment(
    app_id: Uuid,
    environment: &AppEnvironment,
) -> Result<(), StorageError> {
    delete_under(&prefix(app_id, environment)).await
}

async fn delete_under(prefix: &str) -> Result<(), StorageError> {
    match bucket() {
        Some(bucket) => s3::delete_prefix(&bucket, prefix).await,
        None => local::delete_prefix(prefix).await,
    }
}

#[cfg(test)]
#[path = "mail_senders_tests.rs"]
mod tests;
