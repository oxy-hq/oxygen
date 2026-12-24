//! Held inbound mail: messages the intake would not deliver (`internal-docs/2026-12-11-document-intake-design.md`
//! §5.3), kept for a person to release or discard.
//!
//! **Outside the app's silo, on purpose.** A held message sits under
//! `customer-app-mail-held/<app_id>~<env>/<id>/` in the same bucket (or the same
//! filesystem fallback) as the asset store, but not under
//! `customer-app-storage/`, the root every [`Silo`](super::Silo) key must sit
//! under (`validate_in`). So no `ctx.storage` call can name, list or read it, and
//! the app's own functions never see mail the platform has not let through.
//!
//! One message is two objects: `raw` (the message exactly as it arrived) and
//! `meta.json` (what a person needs to decide: sender, subject, reason, sizes).
//! Environments are told apart by the `~<env>` in the prefix, production's as
//! `~production`, so a sandbox's held mail is never production's.

use futures::{StreamExt, TryStreamExt};
use oxy_shared::custom_app_environment::AppEnvironment;
use uuid::Uuid;

use super::{PutOptions, StorageError, bucket, local, ops, s3};

/// Every app's held mail lives under this root, beside `customer-app-storage/`.
pub const HELD_ROOT: &str = "customer-app-mail-held/";

/// The largest message that is held: a test delivery takes 30 MiB, and a
/// receiving service hands over at most 40.
pub const MAX_HELD_BYTES: usize = 40 * 1024 * 1024;

/// The most held messages one listing returns.
const MAX_LISTED: usize = MAX_HELD_PER_ENVIRONMENT;

/// How many held messages' metas are read at once.
const READS: usize = 16;

/// Keys asked of the store per page.
const PAGE_SIZE: usize = 1000;

/// A listing stops after this many pages (50,000 objects, some 25,000 messages).
const MAX_PAGES: usize = 50;

/// The most held messages one app environment keeps. The next hold is refused
/// ([`Held::Full`]) and the intake drops that message, audited `held_full`:
/// outside mail is unbounded, and what it leaves here waits for a person.
pub const MAX_HELD_PER_ENVIRONMENT: usize = 500;

/// Held mail older than this is deleted by the reader's sweep.
pub const MAX_HELD_AGE: chrono::Duration = chrono::Duration::days(30);

/// What a hold came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Stored,
    /// The environment already holds [`MAX_HELD_PER_ENVIRONMENT`] other messages.
    Full,
}

const RAW: &str = "raw";
const META: &str = "meta.json";

/// The prefix of one app environment's held mail, with its trailing slash.
pub fn prefix(app_id: Uuid, environment: &AppEnvironment) -> String {
    format!("{HELD_ROOT}{app_id}~{}/", environment.name())
}

/// Whether `id` is a mail id (`m_` and alphanumerics), the only shape a key is
/// built from: an id that came off a request path cannot climb out of the
/// prefix.
pub fn is_mail_id(id: &str) -> bool {
    id.len() > 2
        && id.len() <= 64
        && id.starts_with("m_")
        && id[2..].bytes().all(|b| b.is_ascii_alphanumeric())
}

fn key(
    app_id: Uuid,
    environment: &AppEnvironment,
    id: &str,
    file: &str,
) -> Result<String, StorageError> {
    if !is_mail_id(id) {
        return Err(StorageError::Invalid(format!("'{id}' is not a mail id")));
    }
    Ok(format!("{}{id}/{file}", prefix(app_id, environment)))
}

pub(super) async fn put_key(
    key: &str,
    body: Vec<u8>,
    content_type: &str,
) -> Result<(), StorageError> {
    if body.len() > MAX_HELD_BYTES {
        return Err(StorageError::TooLarge(format!(
            "a held message is capped at {MAX_HELD_BYTES} bytes"
        )));
    }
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

/// Hold message `id`: its raw bytes, then its `meta.json`, so a listing (which
/// reads the meta) never names a message whose raw is missing. Overwrites, so a
/// redelivery of the same id leaves one held message.
pub async fn put(
    app_id: Uuid,
    environment: &AppEnvironment,
    id: &str,
    (raw, meta): (Vec<u8>, Vec<u8>),
) -> Result<(), StorageError> {
    put_key(&key(app_id, environment, id, RAW)?, raw, "message/rfc822").await?;
    put_key(
        &key(app_id, environment, id, META)?,
        meta,
        "application/json",
    )
    .await
}

/// [`put`], unless the environment already holds [`MAX_HELD_PER_ENVIRONMENT`]
/// other messages. Holding an id that is already held (a redelivery, or a
/// message held again for another reason) replaces it and never counts twice.
/// Two holds at the same instant may overshoot the ceiling by one each; the
/// next hold still sees the count and refuses.
pub async fn put_within_ceiling(
    app_id: Uuid,
    environment: &AppEnvironment,
    id: &str,
    message: (Vec<u8>, Vec<u8>),
) -> Result<Held, StorageError> {
    let ids = held_ids(app_id, environment, MAX_HELD_PER_ENVIRONMENT + 1).await?;
    if ids.len() >= MAX_HELD_PER_ENVIRONMENT && !ids.iter().any(|held| held == id) {
        return Ok(Held::Full);
    }
    put(app_id, environment, id, message).await?;
    Ok(Held::Stored)
}

/// How many messages the environment holds, counted to at most
/// `MAX_HELD_PER_ENVIRONMENT + 1` (one past the ceiling says "over").
pub async fn count(app_id: Uuid, environment: &AppEnvironment) -> Result<usize, StorageError> {
    Ok(held_ids(app_id, environment, MAX_HELD_PER_ENVIRONMENT + 1)
        .await?
        .len())
}

/// The ids held in the environment, at most `limit`: the listing stops once it
/// has that many, so a full environment costs one or two pages.
async fn held_ids(
    app_id: Uuid,
    environment: &AppEnvironment,
    limit: usize,
) -> Result<Vec<String>, StorageError> {
    let prefix = prefix(app_id, environment);
    let meta_suffix = format!("/{META}");
    let mut ids = Vec::new();
    let mut cursor = None;
    for _ in 0..MAX_PAGES {
        let page = ops::list_raw(&prefix, PAGE_SIZE, cursor).await?;
        ids.extend(page.objects.iter().filter_map(|o| {
            let rest = o.key.strip_prefix(&prefix)?;
            rest.strip_suffix(&meta_suffix).map(str::to_string)
        }));
        match page.cursor {
            Some(next) if page.has_more && ids.len() < limit => cursor = Some(next),
            _ => break,
        }
    }
    ids.truncate(limit);
    Ok(ids)
}

/// The raw message held under `id`, or `None`.
pub async fn get_raw(
    app_id: Uuid,
    environment: &AppEnvironment,
    id: &str,
) -> Result<Option<Vec<u8>>, StorageError> {
    let key = key(app_id, environment, id, RAW)?;
    Ok(ops::get_key(&key).await?.map(|(bytes, _)| bytes))
}

/// The `meta.json` held under `id`, or `None`.
pub async fn get_meta(
    app_id: Uuid,
    environment: &AppEnvironment,
    id: &str,
) -> Result<Option<Vec<u8>>, StorageError> {
    let key = key(app_id, environment, id, META)?;
    Ok(ops::get_key(&key).await?.map(|(bytes, _)| bytes))
}

/// The `meta.json` of every held message of the environment, newest first
/// (ids sort by the time they were made), at most [`MAX_LISTED`]. The bytes
/// are returned as stored: the caller reads them as `HeldMail`.
///
/// A listing is ascending (oldest first), so the newest message is on the last
/// page: it pages until the store says there is no more, then sorts and cuts.
/// A hard stop of [`MAX_PAGES`] pages bounds a runaway listing (and is logged);
/// past it the newest messages beyond the stop are not seen.
pub async fn list_meta(
    app_id: Uuid,
    environment: &AppEnvironment,
) -> Result<Vec<Vec<u8>>, StorageError> {
    list_meta_paged(app_id, environment, PAGE_SIZE, MAX_LISTED).await
}

async fn list_meta_paged(
    app_id: Uuid,
    environment: &AppEnvironment,
    page_size: usize,
    max_listed: usize,
) -> Result<Vec<Vec<u8>>, StorageError> {
    let prefix = prefix(app_id, environment);
    let meta_suffix = format!("/{META}");
    let mut keys: Vec<String> = Vec::new();
    let mut cursor = None;
    let mut pages = 0usize;
    loop {
        let page = ops::list_raw(&prefix, page_size, cursor).await?;
        pages += 1;
        keys.extend(
            page.objects
                .into_iter()
                .map(|o| o.key)
                .filter(|k| k.ends_with(&meta_suffix)),
        );
        match page.cursor {
            Some(next) if page.has_more => {
                if pages >= MAX_PAGES {
                    tracing::warn!(
                        %app_id,
                        pages,
                        "held mail listing hit its page limit; the newest messages may be missing"
                    );
                    break;
                }
                cursor = Some(next);
            }
            _ => break,
        }
    }
    keys.sort_unstable_by(|a, b| b.cmp(a));
    keys.truncate(max_listed);
    // One that was released since it was listed is `None`.
    let metas: Vec<Option<_>> = futures::stream::iter(keys)
        .map(|key| async move { ops::get_key(&key).await })
        .buffered(READS)
        .try_collect()
        .await?;
    Ok(metas
        .into_iter()
        .flatten()
        .map(|(bytes, _)| bytes)
        .collect())
}

/// Remove message `id` (both objects). Idempotent.
pub async fn delete(
    app_id: Uuid,
    environment: &AppEnvironment,
    id: &str,
) -> Result<(), StorageError> {
    // Validated through `key`, so the prefix names exactly one message.
    let meta = key(app_id, environment, id, META)?;
    let message = meta.trim_end_matches(META).to_string();
    match bucket() {
        Some(bucket) => s3::delete_prefix(&bucket, &message).await,
        None => local::delete_prefix(&message).await,
    }
}

/// What one pass of [`sweep_expired`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SweepPass {
    /// Messages deleted for age.
    pub deleted: usize,
    /// Where the next pass resumes; `None` once the listing reached its end.
    pub next: Option<String>,
}

/// Messages looked at per pass: a bound, so a pass is short however much is
/// held. The pass names where it stopped, and the loop resumes there.
const SWEEP_PAGES: usize = 20;

/// Delete the held messages made before `now - MAX_HELD_AGE`, across every app
/// environment, looking at no more than [`SWEEP_PAGES`] pages from `resume`.
///
/// A message's age is its id's leading millisecond time ([`id_millis`]), else
/// its `meta.json`'s `received_at`; never the order of the listing. A message
/// with neither stays.
pub async fn sweep_expired(
    now: chrono::DateTime<chrono::Utc>,
    resume: Option<String>,
) -> Result<SweepPass, StorageError> {
    sweep_root(HELD_ROOT, now - MAX_HELD_AGE, resume).await
}

/// [`sweep_expired`] over any root laid out as held mail is
/// (`<root><app>~<env>/<mail id>/<file>`): the mail receipts' too, and the
/// log's, whose folders put a time before the id (`<time>-<mail id>`).
pub(super) async fn sweep_root(
    root: &str,
    cutoff: chrono::DateTime<chrono::Utc>,
    resume: Option<String>,
) -> Result<SweepPass, StorageError> {
    let mut pass = SweepPass::default();
    let mut cursor = resume;
    for _ in 0..SWEEP_PAGES {
        let page = ops::list_raw(root, PAGE_SIZE, cursor.take()).await?;
        for message in message_prefixes(root, &page.objects) {
            if is_expired(&message, cutoff).await? {
                delete_message(&message).await?;
                pass.deleted += 1;
            }
        }
        match page.cursor {
            Some(next) if page.has_more => cursor = Some(next),
            _ => return Ok(pass),
        }
    }
    pass.next = cursor;
    Ok(pass)
}

/// The prefix (`<root><app>~<env>/<id>/`) of each message in a page of keys.
fn message_prefixes(root: &str, objects: &[super::StoredObject]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for o in objects {
        let Some(rest) = o.key.strip_prefix(root) else {
            continue;
        };
        let mut parts = rest.splitn(3, '/');
        let (Some(env), Some(id), Some(_file)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let message = format!("{root}{env}/{id}/");
        if is_mail_id(mail_id_of(id)) && seen.last() != Some(&message) {
            seen.push(message);
        }
    }
    seen
}

/// The mail id a message's folder names: all of it, or what follows the time.
fn mail_id_of(folder: &str) -> &str {
    folder.rsplit('-').next().unwrap_or(folder)
}

async fn is_expired(
    message: &str,
    cutoff: chrono::DateTime<chrono::Utc>,
) -> Result<bool, StorageError> {
    let id = message
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("");
    if let Some(millis) = id_millis(mail_id_of(id)) {
        return Ok(millis < cutoff.timestamp_millis());
    }
    let Some((meta, _)) = ops::get_key(&format!("{message}{META}")).await? else {
        return Ok(false);
    };
    let received = serde_json::from_slice::<serde_json::Value>(&meta)
        .ok()
        .and_then(|m| m.get("received_at")?.as_str().map(str::to_string))
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok());
    Ok(received.is_some_and(|t| t.timestamp_millis() < cutoff.timestamp_millis()))
}

async fn delete_message(message: &str) -> Result<(), StorageError> {
    match bucket() {
        Some(bucket) => s3::delete_prefix(&bucket, message).await,
        None => local::delete_prefix(message).await,
    }
}

/// The millisecond time a mail id was made at: the id's 26 characters after
/// `m_` are 130 bits of Crockford base32, of which the top 48 (after two zero
/// bits) are the time and the low 80 are entropy. `None` for any other shape.
pub fn id_millis(id: &str) -> Option<i64> {
    const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let body = id.strip_prefix("m_")?;
    if body.len() != 26 {
        return None;
    }
    let mut n: u128 = 0;
    for b in body.bytes() {
        let digit = CROCKFORD.iter().position(|c| *c == b)? as u128;
        n = (n << 5) | digit;
    }
    i64::try_from(n >> 80).ok()
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn held_mail_sits_outside_every_silo_of_the_app() {
        let app = Uuid::from_u128(9);
        for environment in [
            AppEnvironment::Production,
            AppEnvironment::Staging,
            AppEnvironment::Dev {
                handle: "a1".into(),
            },
        ] {
            let held = prefix(app, &environment);
            assert!(held.starts_with("customer-app-mail-held/"), "{held}");
            let silo =
                oxy_shared::custom_apps_planes::storage::Silo::for_environment(app, &environment);
            // The one check every ctx.storage key passes through refuses it.
            let refused = oxy_shared::custom_apps_planes::storage::validate_in(
                &silo,
                &format!("{held}m_01HX/raw"),
            );
            assert!(refused.is_err(), "{held} must not be a silo key");
            assert_eq!(silo.relative(&format!("{held}m_01HX/raw")), None);
        }
    }

    #[test]
    fn each_environment_has_its_own_held_prefix() {
        let app = Uuid::from_u128(9);
        let production = prefix(app, &AppEnvironment::Production);
        let staging = prefix(app, &AppEnvironment::Staging);
        assert_eq!(
            production,
            format!("customer-app-mail-held/{app}~production/")
        );
        assert_eq!(staging, format!("customer-app-mail-held/{app}~staging/"));
        assert!(!staging.starts_with(&production));
    }

    #[test]
    fn only_a_mail_id_builds_a_key() {
        assert!(is_mail_id("m_01HXABCDEF0123456789ABCDEF"));
        for bad in [
            "",
            "m_",
            "x_01",
            "m_01/../x",
            "m_01 x",
            "m_01.",
            "../m_01",
            "m_é",
        ] {
            assert!(!is_mail_id(bad), "{bad:?}");
            assert!(
                key(Uuid::nil(), &AppEnvironment::Staging, bad, RAW).is_err(),
                "{bad:?}"
            );
        }
    }

    /// The filesystem fallback is the same code a bucket-less dev box runs:
    /// hold, list, read back, release.
    #[tokio::test]
    async fn a_held_message_round_trips_through_the_store_and_is_removed() {
        let _state = super::super::tests::use_temp_state_dir();
        let app = Uuid::new_v4();
        let env = AppEnvironment::Staging;
        put(
            app,
            &env,
            "m_AAA",
            (b"raw one".to_vec(), br#"{"id":"m_AAA"}"#.to_vec()),
        )
        .await
        .unwrap();
        put(
            app,
            &env,
            "m_BBB",
            (b"raw two".to_vec(), br#"{"id":"m_BBB"}"#.to_vec()),
        )
        .await
        .unwrap();
        let metas = list_meta(app, &env).await.unwrap();
        assert_eq!(
            metas,
            vec![br#"{"id":"m_BBB"}"#.to_vec(), br#"{"id":"m_AAA"}"#.to_vec()]
        );
        assert_eq!(
            get_raw(app, &env, "m_AAA").await.unwrap(),
            Some(b"raw one".to_vec())
        );
        assert_eq!(
            list_meta(app, &AppEnvironment::Production).await.unwrap(),
            Vec::<Vec<u8>>::new(),
            "another environment's held mail is not this one's"
        );
        delete(app, &env, "m_AAA").await.unwrap();
        assert_eq!(get_raw(app, &env, "m_AAA").await.unwrap(), None);
        assert_eq!(list_meta(app, &env).await.unwrap().len(), 1);
        delete(app, &env, "m_AAA").await.unwrap();
    }

    /// More held messages than one page or one listing holds: the newest still
    /// come back, newest first (a listing is oldest first).
    #[tokio::test]
    async fn a_listing_longer_than_a_page_returns_the_newest() {
        let _state = super::super::tests::use_temp_state_dir();
        let app = Uuid::new_v4();
        let env = AppEnvironment::Staging;
        for n in 0..12 {
            let id = format!("m_{n:04}");
            let meta = format!(r#"{{"id":"{id}"}}"#).into_bytes();
            put(app, &env, &id, (b"raw".to_vec(), meta)).await.unwrap();
        }
        let metas = list_meta_paged(app, &env, 4, 5).await.unwrap();
        let ids: Vec<String> = metas
            .iter()
            .map(|m| String::from_utf8(m.clone()).unwrap())
            .collect();
        let expected: Vec<String> = (7..12)
            .rev()
            .map(|n| format!(r#"{{"id":"m_{n:04}"}}"#))
            .collect();
        assert_eq!(ids, expected);
    }

    async fn hold_one(app: Uuid, env: &AppEnvironment, id: &str) -> Held {
        let meta = format!(r#"{{"id":"{id}"}}"#).into_bytes();
        put_within_ceiling(app, env, id, (b"raw".to_vec(), meta))
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn the_501st_hold_in_an_environment_is_refused_and_nothing_is_stored() {
        let _state = super::super::tests::use_temp_state_dir();
        let app = Uuid::new_v4();
        let env = AppEnvironment::Staging;
        for n in 0..MAX_HELD_PER_ENVIRONMENT {
            assert_eq!(
                hold_one(app, &env, &format!("m_{n:04}")).await,
                Held::Stored
            );
        }
        assert_eq!(hold_one(app, &env, "m_over").await, Held::Full);
        assert_eq!(get_raw(app, &env, "m_over").await.unwrap(), None);
        assert_eq!(count(app, &env).await.unwrap(), MAX_HELD_PER_ENVIRONMENT);
        // A message already held is replaced, not counted again.
        assert_eq!(hold_one(app, &env, "m_0007").await, Held::Stored);
        // The ceiling is per environment: another's room is its own.
        assert_eq!(
            hold_one(app, &AppEnvironment::Production, "m_over").await,
            Held::Stored
        );
        // A discard makes room.
        delete(app, &env, "m_0001").await.unwrap();
        assert_eq!(hold_one(app, &env, "m_over").await, Held::Stored);
    }

    /// A mail id made at `millis`, as the intake makes one: `m_` and 26
    /// Crockford characters of `millis << 80 | tail`.
    pub(in super::super) fn id_at(millis: i64, tail: u64) -> String {
        const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
        let n = ((millis as u128) << 80) | u128::from(tail);
        let body: String = (0..26)
            .rev()
            .map(|i| char::from(CROCKFORD[((n >> (5 * i)) & 31) as usize]))
            .collect();
        format!("m_{body}")
    }

    fn now() -> chrono::DateTime<chrono::Utc> {
        "2026-12-22T12:00:00Z".parse().unwrap()
    }

    #[test]
    fn an_id_says_when_it_was_made() {
        let at = now().timestamp_millis();
        assert_eq!(id_millis(&id_at(at, 0xDEAD_BEEF)), Some(at));
        assert_eq!(id_millis(&id_at(0, 1)), Some(0));
        for not_ours in [
            "m_AAA",
            "m_",
            "x_01",
            "m_0000000000000000000000000U",
            &"m_".repeat(14),
        ] {
            assert_eq!(id_millis(not_ours), None, "{not_ours}");
        }
    }

    #[tokio::test]
    async fn the_sweep_deletes_what_is_past_thirty_days_and_keeps_the_rest() {
        let _state = super::super::tests::use_temp_state_dir();
        let (app, other) = (Uuid::new_v4(), Uuid::new_v4());
        let days = chrono::Duration::days;
        let ago = |d: chrono::Duration| (now() - d).timestamp_millis();
        let old = id_at(ago(days(31)), 1);
        let edge = id_at(ago(days(29)), 2);
        let fresh = id_at(ago(chrono::Duration::hours(1)), 3);
        let other_old = id_at(ago(days(90)), 4);
        for (a, env, id) in [
            (app, AppEnvironment::Staging, &old),
            (app, AppEnvironment::Staging, &edge),
            (app, AppEnvironment::Production, &fresh),
            (other, AppEnvironment::Staging, &other_old),
        ] {
            let meta = format!(r#"{{"id":"{id}"}}"#).into_bytes();
            put(a, &env, id, (b"raw".to_vec(), meta)).await.unwrap();
        }
        let pass = sweep_expired(now(), None).await.unwrap();
        assert_eq!(
            pass,
            SweepPass {
                deleted: 2,
                next: None
            }
        );
        let staging = AppEnvironment::Staging;
        assert_eq!(get_raw(app, &staging, &old).await.unwrap(), None);
        assert_eq!(get_meta(app, &staging, &old).await.unwrap(), None);
        assert_eq!(get_raw(other, &staging, &other_old).await.unwrap(), None);
        assert!(get_raw(app, &staging, &edge).await.unwrap().is_some());
        assert!(
            get_raw(app, &AppEnvironment::Production, &fresh)
                .await
                .unwrap()
                .is_some()
        );
        // Run again: nothing left to delete.
        assert_eq!(sweep_expired(now(), None).await.unwrap().deleted, 0);
    }

    #[tokio::test]
    async fn an_id_that_carries_no_time_is_aged_by_its_meta_and_kept_without_one() {
        let _state = super::super::tests::use_temp_state_dir();
        let app = Uuid::new_v4();
        let env = AppEnvironment::Staging;
        let old = (now() - chrono::Duration::days(40)).to_rfc3339();
        let new = (now() - chrono::Duration::days(2)).to_rfc3339();
        for (id, meta) in [
            ("m_OLD", format!(r#"{{"received_at":"{old}"}}"#)),
            ("m_NEW", format!(r#"{{"received_at":"{new}"}}"#)),
            ("m_ODD", "not json".to_string()),
        ] {
            put(app, &env, id, (b"raw".to_vec(), meta.into_bytes()))
                .await
                .unwrap();
        }
        assert_eq!(sweep_expired(now(), None).await.unwrap().deleted, 1);
        assert_eq!(get_raw(app, &env, "m_OLD").await.unwrap(), None);
        assert!(get_raw(app, &env, "m_NEW").await.unwrap().is_some());
        assert!(get_raw(app, &env, "m_ODD").await.unwrap().is_some());
    }
}
