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

use oxy_shared::custom_app_environment::AppEnvironment;
use uuid::Uuid;

use super::{PutOptions, StorageError, bucket, local, ops, s3};

/// Every app's held mail lives under this root, beside `customer-app-storage/`.
pub const HELD_ROOT: &str = "customer-app-mail-held/";

/// The largest message that is held: a test delivery takes 30 MiB, and a
/// receiving service hands over at most 40.
pub const MAX_HELD_BYTES: usize = 40 * 1024 * 1024;

/// The most held messages one listing returns.
const MAX_LISTED: usize = 200;

/// Keys asked of the store per page.
const PAGE_SIZE: usize = 1000;

/// A listing stops after this many pages (50,000 objects, some 25,000 messages).
const MAX_PAGES: usize = 50;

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

async fn put_key(key: &str, body: Vec<u8>, content_type: &str) -> Result<(), StorageError> {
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
        None => local::put(key, body, true).await,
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
    let mut metas = Vec::with_capacity(keys.len());
    for key in keys {
        if let Some((bytes, _)) = ops::get_key(&key).await? {
            metas.push(bytes);
        }
    }
    Ok(metas)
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

#[cfg(test)]
mod tests {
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
}
