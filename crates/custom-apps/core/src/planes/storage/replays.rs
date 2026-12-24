//! Where session-replay recordings live: the platform's own prefix in the
//! asset bucket, `custom-app-replays/`, never an app's silo.
//!
//! ## Why not the app's silo
//!
//! `ctx.storage` can list and read everything under
//! `customer-app-storage/<app_id>/`, and a function runs as whichever member
//! invoked it. A recording is a copy of another person's screen; filing it where
//! any member's function call can list it would turn "only the app's admins can
//! watch a session" into "anyone who can call a function can". So the bytes sit
//! beside the silos, in the same bucket and through the same S3 and filesystem
//! backends, under a prefix no `ctx.storage` key can name
//! (`validate_in` confines every caller key to `customer-app-storage/`).
//!
//! ## Why the date comes first
//!
//! `custom-app-replays/<yyyy-mm-dd>/<app_id>/<environment>/<recording>/<seq>.json.gz`
//!
//! Retention is 30 days, and with the date first, expiring a day is one prefix
//! delete: no listing of apps, no per-object age check, and the same code works
//! on the filesystem fallback, which has no lifecycle engine. The date is the day
//! the chunk was *written* (server clock), so a recording that crosses midnight
//! spans two prefixes. Nothing reads a recording by walking prefixes; the
//! session index stores every chunk's full key, so the reader never has to
//! reconstruct one.
//!
//! Every segment is chosen by the server: a date it formatted, two uuids and an
//! environment name the serve path resolved, a sequence number it parsed. No
//! caller string reaches the key.

use chrono::{Duration as ChronoDuration, NaiveDate, Utc};
use uuid::Uuid;

use super::{StorageError, bucket, local, s3};

/// Every recording sits under this root.
pub const REPLAY_ROOT: &str = "custom-app-replays/";

/// How long a recording is kept. The same 30 days as client errors: a recording
/// carries screen content, and shorter retention is part of what makes keeping
/// it acceptable.
pub const RETENTION_DAYS: i64 = 30;

/// How many days past the retention edge one sweep looks back. A sweep that
/// missed days (a fleet with no worker for a week) catches up on its next run
/// instead of leaving those days forever.
const SWEEP_LOOKBACK_DAYS: i64 = 14;

/// The object key for one chunk.
pub fn chunk_key(
    day: NaiveDate,
    app_id: Uuid,
    environment: &str,
    recording_id: Uuid,
    seq: u32,
) -> String {
    format!(
        "{REPLAY_ROOT}{}/{app_id}/{}/{recording_id}/{seq:05}.json.gz",
        day.format("%Y-%m-%d"),
        safe_environment(environment),
    )
}

/// An environment name as a key segment. The serve path only ever hands over
/// `production`, `staging` or `dev-<handle>`; anything outside `[a-z0-9-]` is
/// mapped to `_` so a future spelling cannot climb out of its directory.
fn safe_environment(environment: &str) -> String {
    let cleaned: String = environment
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "production".to_string()
    } else {
        cleaned
    }
}

/// The prefix of one day.
fn day_prefix(day: NaiveDate) -> String {
    format!("{REPLAY_ROOT}{}/", day.format("%Y-%m-%d"))
}

/// Is `key` a replay chunk key? The reader checks every key the index hands it,
/// so a row that somehow named another object is refused rather than fetched.
pub fn is_chunk_key(key: &str) -> bool {
    key.starts_with(REPLAY_ROOT) && !key.contains("..") && key.ends_with(".json.gz")
}

/// Store one gzipped chunk. Overwrites: a client that retries a chunk it
/// already sent writes the same bytes to the same key, which is what makes the
/// retry harmless.
pub async fn put_chunk(key: &str, gzipped: Vec<u8>) -> Result<(), StorageError> {
    if !is_chunk_key(key) {
        return Err(StorageError::Invalid(format!("not a replay key: {key}")));
    }
    match bucket() {
        Some(bucket) => {
            let opts = super::PutOptions {
                allow_overwrite: true,
                ..Default::default()
            };
            s3::put(&bucket, key, gzipped, "application/gzip", &opts, None).await
        }
        None => local::put(key, gzipped, true, None).await,
    }
}

/// Read one gzipped chunk back. `Ok(None)` when it is gone (expired, or deleted
/// by a privacy request after the index row was read).
pub async fn get_chunk(key: &str) -> Result<Option<Vec<u8>>, StorageError> {
    if !is_chunk_key(key) {
        return Err(StorageError::Invalid(format!("not a replay key: {key}")));
    }
    let found = match bucket() {
        Some(bucket) => s3::get(&bucket, key).await?,
        None => local::get(key).await?,
    };
    Ok(found.map(|(bytes, _)| bytes))
}

/// Delete chunks by key: a privacy request, which the index resolved to keys.
/// Keys that are not replay keys are skipped, never deleted.
pub async fn delete_chunks(keys: &[String]) -> Result<usize, StorageError> {
    let keys: Vec<String> = keys.iter().filter(|k| is_chunk_key(k)).cloned().collect();
    let mut deleted = 0;
    for part in keys.chunks(1000) {
        deleted += match bucket() {
            Some(bucket) => s3::delete(&bucket, part).await?,
            None => local::delete(part).await?,
        };
    }
    Ok(deleted)
}

/// The days a sweep at `today` deletes: from the retention edge back
/// [`SWEEP_LOOKBACK_DAYS`]. Pure, so the edge is testable without a store.
pub fn expired_days(today: NaiveDate) -> Vec<NaiveDate> {
    (0..SWEEP_LOOKBACK_DAYS)
        .map(|back| today - ChronoDuration::days(RETENTION_DAYS + 1 + back))
        .collect()
}

/// Delete every day past retention. Idempotent: deleting a day that is already
/// gone costs one empty listing. Returns the number of days swept.
pub async fn sweep_expired() -> Result<usize, StorageError> {
    let days = expired_days(Utc::now().date_naive());
    for day in &days {
        delete_prefix(&day_prefix(*day)).await?;
    }
    Ok(days.len())
}

/// Delete every recording of one app, within retention: the app was deleted, so
/// its recordings must not outlive it.
pub async fn delete_app_recordings(app_id: Uuid) -> Result<(), StorageError> {
    let today = Utc::now().date_naive();
    for back in 0..=RETENTION_DAYS + 1 {
        let day = today - ChronoDuration::days(back);
        delete_prefix(&format!("{}{app_id}/", day_prefix(day))).await?;
    }
    Ok(())
}

/// `(app/environment/recording, recording)` of a chunk key, or `None` for a key
/// that is not one.
fn recording_of(key: &str) -> Option<(String, String)> {
    let rest = key.strip_prefix(REPLAY_ROOT)?;
    let parts: Vec<&str> = rest.split('/').collect();
    match parts.as_slice() {
        [_day, app, env, rid, _seq] if is_chunk_key(key) && Uuid::parse_str(rid).is_ok() => {
            Some((format!("{app}/{env}/{rid}/"), (*rid).to_string()))
        }
        _ => None,
    }
}

/// The recordings `keys` belong to, each once.
pub fn recording_ids(keys: &[String]) -> Vec<String> {
    let mut ids: Vec<String> = keys
        .iter()
        .filter_map(|k| recording_of(k))
        .map(|(_, rid)| rid)
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// The directories of the recordings `keys` belong to: under each day a key
/// names, and under `today`, where a chunk of the same recording written after
/// the keys were read (a tab still open) lands.
pub fn recording_dirs(keys: &[String], today: NaiveDate) -> Vec<String> {
    let mut dirs: Vec<String> = Vec::new();
    for key in keys {
        let Some((tail, _)) = recording_of(key) else {
            continue;
        };
        let day = &key[REPLAY_ROOT.len()..REPLAY_ROOT.len() + 10];
        dirs.push(format!("{REPLAY_ROOT}{day}/{tail}"));
        dirs.push(format!("{}{tail}", day_prefix(today)));
    }
    dirs.sort();
    dirs.dedup();
    dirs
}

/// Delete whole recordings by directory (from [`recording_dirs`]): what a
/// privacy delete does after the index rows are gone, so a chunk that landed
/// between reading the keys and dropping the rows does not survive unindexed.
pub async fn delete_recording_dirs(dirs: &[String]) -> Result<(), StorageError> {
    for dir in dirs {
        if dir.starts_with(REPLAY_ROOT) && dir.ends_with('/') && !dir.contains("..") {
            delete_prefix(dir).await?;
        }
    }
    Ok(())
}

/// The `fleet_job_claims` row the periodic sweep claims each interval.
pub const SWEEP_JOB: &str = "custom_app_replay_sweeper";

/// Days expire at midnight UTC; a few sweeps a day keep the lag under a
/// quarter of one, and each costs a handful of empty listings.
const SWEEP_INTERVAL: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);

/// Run [`sweep_expired`] once per interval across the fleet until shutdown,
/// one replica per interval by the fleet's claim
/// ([`FleetClaims`](super::fleet_claims::FleetClaims)).
///
/// Unlike the usage sweeper this runs with no bucket too: the filesystem
/// fallback has no lifecycle engine, so on a dev box this loop is the only
/// thing that expires a recording.
pub fn spawn_periodic_sweep(
    (db, shutdown): (
        sea_orm::DatabaseConnection,
        tokio_util::sync::CancellationToken,
    ),
    claims: std::sync::Arc<dyn super::fleet_claims::FleetClaims>,
) {
    tokio::spawn(async move {
        claims
            .run_claimed(
                (db, shutdown),
                SWEEP_JOB,
                SWEEP_INTERVAL,
                Box::new(|| -> super::fleet_claims::Pass {
                    Box::pin(async {
                        if let Err(e) = sweep_expired().await {
                            tracing::warn!(error = %e, "session replay sweep failed");
                        }
                    })
                }),
            )
            .await;
    });
}

async fn delete_prefix(prefix: &str) -> Result<(), StorageError> {
    match bucket() {
        Some(bucket) => s3::delete_prefix(&bucket, prefix).await,
        None => local::delete_prefix(prefix).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn a_chunk_key_is_date_first_and_zero_padded() {
        let app = Uuid::nil();
        let rec = Uuid::from_u128(7);
        let key = chunk_key(day("2026-11-30"), app, "production", rec, 3);
        assert_eq!(
            key,
            format!("custom-app-replays/2026-11-30/{app}/production/{rec}/00003.json.gz")
        );
        assert!(is_chunk_key(&key));
    }

    #[test]
    fn an_environment_cannot_climb_out_of_its_directory() {
        let key = chunk_key(day("2026-11-30"), Uuid::nil(), "../x/Y", Uuid::nil(), 0);
        assert!(key.contains("/___x_y/"), "{key}");
        assert!(!key.contains(".."));
    }

    #[test]
    fn only_replay_keys_are_read_or_deleted() {
        assert!(!is_chunk_key("customer-app-storage/a/uploads/x.json.gz"));
        assert!(!is_chunk_key(
            "custom-app-replays/../customer-app-storage/a.json.gz"
        ));
        assert!(!is_chunk_key(
            "custom-app-replays/2026-11-30/a/b/c/00001.json"
        ));
    }

    #[test]
    fn the_sweep_starts_the_day_after_retention_ends() {
        let days = expired_days(day("2026-11-30"));
        // Day 30 back (31 Oct) is still kept; day 31 back is the first deleted.
        assert_eq!(days.first(), Some(&day("2026-10-30")));
        assert!(!days.contains(&day("2026-10-31")));
        assert_eq!(days.len() as i64, SWEEP_LOOKBACK_DAYS);
    }

    /// A privacy delete names whole recordings, under the days their keys name
    /// and under today, and only ever keys of the replay root.
    #[test]
    fn a_privacy_delete_takes_whole_recordings_and_their_late_chunks() {
        let rid = "0b7a1c2e-5d3f-4a6b-8c9d-0e1f2a3b4c5d";
        let app = "11111111-2222-4333-8444-555555555555";
        let keys = vec![
            format!("{REPLAY_ROOT}2026-11-30/{app}/production/{rid}/00000.json.gz"),
            format!("{REPLAY_ROOT}2026-11-30/{app}/production/{rid}/00001.json.gz"),
            "customer-app-storage/x/y.json.gz".to_string(),
        ];
        let today = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        assert_eq!(
            recording_dirs(&keys, today),
            vec![
                format!("{REPLAY_ROOT}2026-11-30/{app}/production/{rid}/"),
                format!("{REPLAY_ROOT}2026-12-01/{app}/production/{rid}/"),
            ]
        );
        assert_eq!(recording_ids(&keys), vec![rid.to_string()]);
    }
}
