//! Copying files from one app's silo to another's for `ctx.apps.call` and
//! `ctx.apps.send` (`{ files }`). Server side: the bytes never enter an
//! isolate, and neither app can name the other's objects. Where the copies go
//! is the kernel's (`oxy_shared::custom_apps_planes::storage::handoff`); who may
//! hand files to whom, and the callee's quota, are the caller's
//! (`custom_apps_functions::handoff`).
//!
//! Two steps, so every refusal comes before the first write: [`plan`] reads the
//! sources' sizes and holds the limits, [`carry_out`] copies.

use futures::StreamExt;
use oxy_shared::custom_apps_planes::storage::handoff::{
    HandedFile, Handoff, MAX_CONTENT_TYPE_CHARS, MAX_HANDED_BYTES, MAX_HANDED_FILES, shown_name,
};

use super::ops::{delete_raw, head_key, list_raw};
use super::{
    RetentionPolicy, Silo, StorageError, StoredObject, bucket, guess_content_type, head, local,
    retention_tag_in, s3,
};

/// Object store requests in flight for one handoff.
const PARALLEL: usize = 5;

/// One file of a [`Plan`]: what the callee will be told, and the object to copy
/// it from (`None`: a send of the same `key` copied it already).
#[derive(Debug, Clone)]
struct Planned {
    file: HandedFile,
    from: Option<String>,
}

/// A handoff whose files all exist and fit its limits. Nothing is written yet.
#[derive(Debug, Clone)]
pub struct Plan {
    files: Vec<Planned>,
}

impl Plan {
    /// What the copies will add to the callee's storage.
    pub fn bytes_to_copy(&self) -> u64 {
        let new = self.files.iter().filter(|p| p.from.is_some());
        new.map(|p| p.file.size).sum()
    }

    /// The keys [`carry_out`] writes: what a handoff that does not go through
    /// is cleaned of.
    pub fn keys_to_write(&self) -> Vec<String> {
        let new = self.files.iter().filter(|p| p.from.is_some());
        new.map(|p| p.file.key.clone()).collect()
    }
}

/// Look up `keys` as `ctx.storage.get` does for the sender (`source`: outside
/// production, production's same key when the environment has none) and place
/// each under `to`. Refused, with nothing written: more than
/// [`MAX_HANDED_FILES`], more than [`MAX_HANDED_BYTES`] together, a key outside
/// the sender's storage and a key that holds nothing.
///
/// `repeats` is for a send with a `key`, whose handoff may exist already: a
/// copy that is there is used as it is, whether or not its source still is, and
/// a prefix holding anything but these files is a different send under the same
/// key, which is refused.
pub async fn plan(
    source: &Silo,
    keys: &[String],
    to: &Handoff,
    repeats: bool,
) -> Result<Plan, StorageError> {
    if keys.len() > MAX_HANDED_FILES {
        return Err(StorageError::TooLarge(format!(
            "{} files; at most {MAX_HANDED_FILES} files go with one call",
            keys.len()
        )));
    }
    if repeats {
        refuse_other_files(keys, to).await?;
    }
    // Owned items, here and in `carry_out`: a stream that borrows them is not
    // `Send` for every lifetime, and these run inside spawned tasks.
    let numbered: Vec<(usize, String)> = (1..).zip(keys.iter().cloned()).collect();
    let found: Vec<Result<Planned, StorageError>> = futures::stream::iter(numbered)
        .map(|(n, key)| place(source, key, to, (n, repeats)))
        .buffered(PARALLEL)
        .collect()
        .await;
    let files = found.into_iter().collect::<Result<Vec<_>, _>>()?;
    let total: u64 = files.iter().map(|p| p.file.size).sum();
    if total > MAX_HANDED_BYTES {
        return Err(StorageError::TooLarge(format!(
            "{total} bytes of files; at most {MAX_HANDED_BYTES} bytes (50 MiB) go with one call"
        )));
    }
    Ok(Plan { files })
}

/// File `n` of the handoff: the copy a send of the same key made, else the
/// sender's object.
async fn place(
    source: &Silo,
    key: String,
    to: &Handoff,
    (n, repeats): (usize, bool),
) -> Result<Planned, StorageError> {
    let target = to.key(n, &key);
    if repeats && let Some(copy) = head_key(&target).await? {
        return Ok(Planned {
            file: handed(target, &key, &copy),
            from: None,
        });
    }
    let found = head(source, &key)
        .await?
        .ok_or_else(|| StorageError::NotFound(format!("'{key}' is not in this app's storage")))?;
    Ok(Planned {
        file: handed(target, &key, &found),
        from: Some(found.key),
    })
}

/// `object` as the callee is told about it, at `key`.
fn handed(key: String, source_key: &str, object: &StoredObject) -> HandedFile {
    let content_type = object
        .content_type
        .clone()
        .filter(|t| !t.trim().is_empty() && t.chars().count() <= MAX_CONTENT_TYPE_CHARS)
        .unwrap_or_else(|| guess_content_type(&key).to_string());
    HandedFile {
        key,
        name: shown_name(object.name.as_deref().unwrap_or(source_key)),
        content_type,
        size: u64::try_from(object.size).unwrap_or(0),
    }
}

/// A repeat may only add to the copies its own list names.
async fn refuse_other_files(keys: &[String], to: &Handoff) -> Result<(), StorageError> {
    let planned: Vec<String> = (1..).zip(keys).map(|(n, key)| to.key(n, key)).collect();
    let there = list_raw(&to.prefix(), MAX_HANDED_FILES + 1, None).await?;
    if there.objects.iter().all(|o| planned.contains(&o.key)) {
        return Ok(());
    }
    Err(StorageError::AlreadyExists(
        "this `key` was already used to send other files; give a different send its own `key`"
            .to_string(),
    ))
}

/// Make `plan`'s copies in `to`'s silo, each tagged with the callee's own
/// `retention`, and answer what the callee is told. Every copy is waited for
/// even when one fails, so whoever cleans up after an error races none.
pub async fn carry_out(
    plan: &Plan,
    to: &Handoff,
    retention: &RetentionPolicy,
) -> Result<Vec<HandedFile>, StorageError> {
    let made: Vec<Result<HandedFile, StorageError>> = futures::stream::iter(plan.files.clone())
        .map(|planned| copy_one(planned, to.silo(), retention))
        .buffered(PARALLEL)
        .collect()
        .await;
    made.into_iter().collect()
}

async fn copy_one(
    planned: Planned,
    silo: &Silo,
    retention: &RetentionPolicy,
) -> Result<HandedFile, StorageError> {
    let Planned { file, from } = planned;
    let Some(from) = &from else {
        return Ok(file);
    };
    match bucket() {
        Some(bucket) => {
            let tag = retention_tag_in(silo, &file.key, retention);
            s3::copy_into_silo(&bucket, from, &file.key, tag.as_deref()).await?
        }
        None => local::copy(from, &file.key, true).await?,
    }
    // The limits were held against the size read before the copy.
    let size = head_key(&file.key)
        .await?
        .and_then(|copy| u64::try_from(copy.size).ok());
    if size != Some(file.size) {
        return Err(StorageError::Invalid(format!(
            "'{}' changed while it was being handed over; try again",
            file.name
        )));
    }
    Ok(file)
}

/// Delete the copies of a handoff that did not go through.
pub async fn discard(keys: &[String]) -> Result<(), StorageError> {
    delete_raw(keys).await.map(|_| ())
}

#[cfg(test)]
#[path = "handoff_tests.rs"]
mod tests;
