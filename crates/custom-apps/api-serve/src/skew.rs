//! Skew protection: a lazy chunk of a build an open tab still runs.
//!
//! A tab keeps the build it loaded and requests that build's content-hashed
//! chunks later. Files resolve against the build the environment serves *now*,
//! so once a publish or promote moves the pointer, such a chunk is a 404 and
//! the runtime reloads the page, discarding what the person was doing. Builds
//! are immutable prefixes and the last several are retained, so the bytes
//! still exist. On a miss in the live build, for a non-navigation request for
//! a content-hashed asset, [`serve_earlier_build`] looks for the path in the
//! newest [`FALLBACK_BUILDS`] builds **this environment's pointer served
//! before** (`app_environment_events`: the same fact `sandbox_retention` reads
//! to keep a rollback target). A build the environment never served is never a
//! candidate, so a guessed file name cannot fetch unreleased code.
//!
//! Cost: nothing on a hit in the live build (this runs only on a miss). The
//! candidate list is one bounded query over
//! `idx_app_environment_events_app_env_at (app_id, environment, at DESC)`,
//! memoised per (app, environment, live build) for [`CANDIDATE_TTL`]; the live
//! build is in the key, so a publish, promote or rollback is a new key and
//! needs no invalidation hook. Object reads go through the bundle cache, which
//! remembers absences: a path that exists nowhere costs at most
//! `2 * FALLBACK_BUILDS` store lookups once, then none.

use std::future::Future;
use std::path::Path as StdPath;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::http::HeaderMap;
use axum::response::Response;
use bytes::Bytes;
use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, Statement};
use uuid::Uuid;

use oxy_custom_apps::build_store::{self, BuildStoreError};
use oxy_custom_apps::precompress;
use oxy_shared::ttl_lru::TtlLru;

use super::bundle_cache::get_or_fetch_with;
use super::headers::{
    VersionPin, cache_control_for, cache_control_in, guess_content_type, is_hashed_asset,
    no_store_404,
};
use super::sources::asset_response;

/// How many earlier builds are searched, newest first.
pub(super) const FALLBACK_BUILDS: usize = 5;

/// How long a candidate list is trusted.
const CANDIDATE_TTL: Duration = Duration::from_secs(30);
const CANDIDATE_CAPACITY: usize = 1024;

type CandidateKey = (Uuid, String, Uuid);

fn candidate_cache() -> &'static TtlLru<CandidateKey, Arc<Vec<String>>> {
    static CACHE: OnceLock<TtlLru<CandidateKey, Arc<Vec<String>>>> = OnceLock::new();
    CACHE.get_or_init(|| TtlLru::new(CANDIDATE_CAPACITY, CANDIDATE_TTL))
}

/// What the miss arm of `serve_from_s3_build` hands over.
pub(super) struct SkewRequest<'a> {
    pub db: &'a sea_orm::DatabaseConnection,
    pub app_id: Uuid,
    /// The build the environment serves now (it already missed).
    pub live: &'a entity::app_builds::Model,
    pub environment: &'a str,
    /// The object key that missed.
    pub requested: &'a str,
    pub headers: &'a HeaderMap,
}

/// The answer for a non-navigation miss in the live build: the asset from an
/// earlier build this environment served, or the plain 404.
pub(super) async fn serve_earlier_build(req: SkewRequest<'_>) -> Response {
    if !qualifies(req.requested) {
        return no_store_404();
    }
    let candidates = match candidates(&req).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(
                "app {}: skew candidate lookup failed ({e}); answering 404",
                req.app_id
            );
            return no_store_404();
        }
    };
    let cache = cache_control_in(
        req.environment,
        cache_control_for(
            req.requested,
            StdPath::new(req.requested),
            VersionPin {
                requested: None,
                served: None,
            },
        ),
    );
    let app_id = req.app_id;
    let hit = respond(
        Lookup {
            app_id,
            candidates: &candidates,
            requested: req.requested,
            headers: req.headers,
        },
        cache,
        |build_id, path| async move { build_store::get_object(app_id, &build_id, &path).await },
    )
    .await;
    // Only a qualifying path reaches here, so `miss` means "a hashed asset no
    // candidate had".
    oxy_telemetry::metrics::skew_instruments::record_skew_fallback(hit.is_some());
    match hit {
        Some((response, served_from)) => {
            tracing::debug!(
                app = %app_id, live_build = %req.live.build_id, %served_from,
                path = req.requested,
                "served a hashed asset from an earlier build the environment served"
            );
            response
        }
        None => no_store_404(),
    }
}

/// Only a content-hashed asset falls back: the predicate that earns
/// `immutable` in `cache_control_for`. Navigations never reach here (the
/// caller's arm excludes them), and HTML, `manifest.json` and every other
/// unfingerprinted path fail it.
pub(super) fn qualifies(requested: &str) -> bool {
    is_hashed_asset(requested, StdPath::new(requested))
}

/// The build ids to search, newest served first, from rows already ordered
/// that way: the live build is excluded, then at most [`FALLBACK_BUILDS`].
pub(super) fn pick_candidates(newest_first: Vec<(Uuid, String)>, live: Uuid) -> Vec<String> {
    newest_first
        .into_iter()
        .filter(|(pk, _)| *pk != live)
        .map(|(_, build_id)| build_id)
        .take(FALLBACK_BUILDS)
        .collect()
}

async fn candidates(req: &SkewRequest<'_>) -> Result<Arc<Vec<String>>, DbErr> {
    let key = (req.app_id, req.environment.to_string(), req.live.id);
    if let Some(hit) = candidate_cache().get(&key) {
        return Ok(hit);
    }
    let picked = Arc::new(served_before(req.db, req.app_id, req.environment, req.live.id).await?);
    candidate_cache().insert(key, picked.clone());
    Ok(picked)
}

/// The build ids `environment` of `app_id` served before `live_pk`, newest
/// served first, at most [`FALLBACK_BUILDS`]. Only builds of this app that a
/// pointer event of this environment names: a build another environment alone
/// served, another app's build, and one never served are never in it. Public
/// (and hidden) so the database test in `oxy-server`'s group can reach the one
/// query the security rule lives in.
#[doc(hidden)]
pub async fn served_before<C: ConnectionTrait>(
    db: &C,
    app_id: Uuid,
    environment: &str,
    live_pk: Uuid,
) -> Result<Vec<String>, DbErr> {
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            // One more than the cap, so excluding the live build still leaves
            // FALLBACK_BUILDS. `b.app_id = $1` keeps it to this app's builds.
            "SELECT b.id AS id, b.build_id AS build_id FROM app_builds b \
               JOIN (SELECT build_id, MAX(at) AS last_at FROM app_environment_events \
                      WHERE app_id = $1 AND environment = $2 AND build_id IS NOT NULL \
                      GROUP BY build_id) e ON e.build_id = b.id \
              WHERE b.app_id = $1 \
              ORDER BY e.last_at DESC LIMIT $3",
            [
                app_id.into(),
                environment.into(),
                ((FALLBACK_BUILDS + 1) as i64).into(),
            ],
        ))
        .await?;
    let mut newest_first = Vec::with_capacity(rows.len());
    for row in rows {
        newest_first.push((
            row.try_get::<Uuid>("", "id")?,
            row.try_get::<String>("", "build_id")?,
        ));
    }
    Ok(pick_candidates(newest_first, live_pk))
}

/// One fallback lookup: whose builds, which of them, and what was asked for.
struct Lookup<'a> {
    app_id: Uuid,
    /// Build ids to search, newest served first.
    candidates: &'a [String],
    requested: &'a str,
    headers: &'a HeaderMap,
}

/// The candidates searched in order, the pre-compressed sibling first for a
/// brotli client; the first build holding the path answers, with its id.
/// `fetch` reads one object of one build (production: the build store).
async fn respond<F, Fut>(
    lookup: Lookup<'_>,
    cache: &'static str,
    fetch: F,
) -> Option<(Response, String)>
where
    F: Fn(String, String) -> Fut,
    Fut: Future<Output = Result<Option<Bytes>, BuildStoreError>>,
{
    let Lookup {
        app_id,
        candidates,
        requested,
        headers,
    } = lookup;
    let br = precompress::accepts_brotli(headers)
        && precompress::is_precompressible_extension(requested);
    let br_path = format!("{requested}{}", precompress::PRECOMPRESSED_SUFFIX);
    for build_id in candidates {
        let found = if br {
            match probe(app_id, build_id, &br_path, &fetch).await {
                Some(bytes) => Some((bytes, Some("br"))),
                None => probe(app_id, build_id, requested, &fetch)
                    .await
                    .map(|bytes| (bytes, None)),
            }
        } else {
            probe(app_id, build_id, requested, &fetch)
                .await
                .map(|bytes| (bytes, None))
        };
        if let Some((bytes, encoding)) = found {
            let response = asset_response(
                bytes,
                guess_content_type(StdPath::new(requested)),
                cache,
                encoding,
            );
            return Some((response, build_id.clone()));
        }
    }
    None
}

/// One object of one build through the bundle cache (absences remembered). A
/// store error is a miss for this build and is not cached.
async fn probe<F, Fut>(app_id: Uuid, build_id: &str, path: &str, fetch: &F) -> Option<Bytes>
where
    F: Fn(String, String) -> Fut,
    Fut: Future<Output = Result<Option<Bytes>, BuildStoreError>>,
{
    match get_or_fetch_with(app_id, build_id, path, || {
        fetch(build_id.to_string(), path.to_string())
    })
    .await
    {
        Ok(found) => found,
        Err(e) => {
            tracing::warn!("app {app_id}: skew read {build_id}/{path} failed: {e}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderValue, header};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const IMMUTABLE: &str = "public, max-age=31536000, immutable";

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    #[test]
    fn only_hashed_assets_qualify() {
        assert!(qualifies("assets/Checklist-a1b2c3d4.js"));
        assert!(qualifies("_next/static/chunks/main-abc.js"));
        assert!(!qualifies("index.html"));
        assert!(!qualifies("assets/page.html"));
        assert!(!qualifies("manifest.json"));
        assert!(!qualifies("icon.svg"));
        assert!(!qualifies("__oxy/asset-manifest.json"));
        assert!(!qualifies("functions/top.js"));
    }

    #[test]
    fn qualifying_agrees_with_the_immutable_policy() {
        let none = VersionPin {
            requested: None,
            served: None,
        };
        for p in [
            "assets/a-1.js",
            "_next/static/a.css",
            "index.html",
            "icon.svg",
            "__oxy/asset-manifest.json",
            "assets/x.html",
        ] {
            assert_eq!(
                qualifies(p),
                cache_control_for(p, StdPath::new(p), none) == IMMUTABLE,
                "{p}"
            );
        }
    }

    #[test]
    fn candidates_exclude_the_live_build_and_cap_at_five() {
        let rows: Vec<(Uuid, String)> = (1..=8).rev().map(|n| (id(n), format!("b{n}"))).collect();
        // Live is the newest: the next five follow, in order.
        assert_eq!(
            pick_candidates(rows.clone(), id(8)),
            ["b7", "b6", "b5", "b4", "b3"]
        );
        // Live in the middle (a rollback): skipped, still five.
        assert_eq!(
            pick_candidates(rows.clone(), id(6)),
            ["b8", "b7", "b5", "b4", "b3"]
        );
        // Nothing earlier.
        assert!(pick_candidates(vec![(id(1), "b1".into())], id(1)).is_empty());
        assert!(pick_candidates(vec![], id(1)).is_empty());
    }

    fn headers(accept_encoding: Option<&str>) -> HeaderMap {
        let mut h = HeaderMap::new();
        if let Some(v) = accept_encoding {
            h.insert(header::ACCEPT_ENCODING, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    /// A fake store: `(build, path)` -> bytes, counting every read.
    fn store(
        files: &[(&str, &str, &'static [u8])],
        reads: Arc<AtomicUsize>,
    ) -> impl Fn(String, String) -> std::future::Ready<Result<Option<Bytes>, BuildStoreError>> {
        let map: HashMap<(String, String), &'static [u8]> = files
            .iter()
            .map(|(b, p, d)| ((b.to_string(), p.to_string()), *d))
            .collect();
        move |b, p| {
            reads.fetch_add(1, Ordering::SeqCst);
            std::future::ready(Ok(map.get(&(b, p)).map(|d| Bytes::from_static(d))))
        }
    }

    fn cands(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[tokio::test]
    async fn newest_build_holding_the_asset_answers_with_the_immutable_policy() {
        let app = Uuid::new_v4();
        let reads = Arc::new(AtomicUsize::new(0));
        let fetch = store(
            &[
                ("b2", "assets/x-1.js", b"new"),
                ("b1", "assets/x-1.js", b"old"),
            ],
            reads,
        );
        let r = respond(
            Lookup {
                app_id: app,
                candidates: &cands(&["b3", "b2", "b1"]),
                requested: "assets/x-1.js",
                headers: &headers(None),
            },
            IMMUTABLE,
            fetch,
        )
        .await
        .expect("hit")
        .0;
        assert_eq!(r.headers().get(header::CACHE_CONTROL).unwrap(), IMMUTABLE);
        assert_eq!(
            r.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/javascript; charset=utf-8"
        );
        let body = axum::body::to_bytes(r.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"new");
    }

    #[tokio::test]
    async fn a_brotli_client_gets_the_precompressed_sibling() {
        let app = Uuid::new_v4();
        let fetch = store(
            &[
                ("b1", "assets/x-1.js", b"plain"),
                ("b1", "assets/x-1.js.br", b"brotli"),
            ],
            Arc::new(AtomicUsize::new(0)),
        );
        let r = respond(
            Lookup {
                app_id: app,
                candidates: &cands(&["b1"]),
                requested: "assets/x-1.js",
                headers: &headers(Some("br, gzip")),
            },
            IMMUTABLE,
            fetch,
        )
        .await
        .expect("hit")
        .0;
        assert_eq!(r.headers().get(header::CONTENT_ENCODING).unwrap(), "br");
        assert_eq!(r.headers().get(header::VARY).unwrap(), "accept-encoding");
    }

    #[tokio::test]
    async fn a_build_without_a_br_sibling_answers_with_identity() {
        let app = Uuid::new_v4();
        let fetch = store(
            &[("b1", "assets/x-1.js", b"plain")],
            Arc::new(AtomicUsize::new(0)),
        );
        let r = respond(
            Lookup {
                app_id: app,
                candidates: &cands(&["b1"]),
                requested: "assets/x-1.js",
                headers: &headers(Some("br")),
            },
            IMMUTABLE,
            fetch,
        )
        .await
        .expect("hit")
        .0;
        assert!(r.headers().get(header::CONTENT_ENCODING).is_none());
    }

    #[tokio::test]
    async fn a_path_found_nowhere_is_a_miss_and_the_second_ask_reads_nothing() {
        let app = Uuid::new_v4();
        let reads = Arc::new(AtomicUsize::new(0));
        let c = cands(&["b3", "b2", "b1"]);
        let first = respond(
            Lookup {
                app_id: app,
                candidates: &c,
                requested: "assets/gone-9.js",
                headers: &headers(None),
            },
            IMMUTABLE,
            store(&[], reads.clone()),
        )
        .await;
        assert!(first.is_none());
        assert_eq!(reads.load(Ordering::SeqCst), 3);
        let second = respond(
            Lookup {
                app_id: app,
                candidates: &c,
                requested: "assets/gone-9.js",
                headers: &headers(None),
            },
            IMMUTABLE,
            store(&[], reads.clone()),
        )
        .await;
        assert!(second.is_none());
        assert_eq!(reads.load(Ordering::SeqCst), 3, "absences are remembered");
    }

    #[tokio::test]
    async fn no_candidates_reads_nothing() {
        let reads = Arc::new(AtomicUsize::new(0));
        let r = respond(
            Lookup {
                app_id: Uuid::new_v4(),
                candidates: &[],
                requested: "assets/x-1.js",
                headers: &headers(None),
            },
            IMMUTABLE,
            store(&[("b1", "assets/x-1.js", b"x")], reads.clone()),
        )
        .await;
        assert!(r.is_none());
        assert_eq!(reads.load(Ordering::SeqCst), 0);
    }
}
