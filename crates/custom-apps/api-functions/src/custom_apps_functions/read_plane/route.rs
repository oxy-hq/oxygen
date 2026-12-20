//! H3: the read plane at the route door. A call with `x-oxy-fn-mode: query`
//! to a `readOnly` + `reactive` function is looked up here, after
//! `authenticate_and_authorize`, `pipeline::admit` and the rate limit, and
//! before an invocation row is written (rules 1, 5):
//!
//! - **off**: the call runs as every route call does.
//! - **observe**: it runs and answers fresh; what the cache would have
//!   answered is compared by etag, and only the etag is kept.
//! - **serve**: a stored result answers (`304` on a matching
//!   `if-none-match`), without running and without a row; a miss runs and is
//!   stored. Only while the fan-out's listener is attached
//!   ([`local::serving_allowed`]); before that, serve is observe.
//!
//! `?refresh` skips the lookup and still stores (rule 16). A query-mode call
//! to a function that is not `readOnly` is refused `409`, whatever the mode,
//! and every query-mode run sees `content-type` alone of the request's
//! headers (rule 6). What a run is given of the request (function, body,
//! method, that header, the caller and their credential) is all in the key
//! ([`viewer_facts::Who`]), so its answer does not depend on what the key
//! leaves out.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use oxy_shared::read_plane::{ReadSet, Uncacheable};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use super::super::manifest_entry::{FunctionManifestEntry, ManifestEntryExt};
use super::super::pipeline::{Admitted, Recorded};
use super::super::{RouteRequest, json_error, sse_response, success_sse_body, wants_refresh};
use super::cache::MAX_BODY_BYTES;
use super::etag::{deps_header, etag_of, matches_if_none_match};
use super::key::{FnCacheEntry, FnCacheKey, body_digest};
use super::local::{self, Flight, LeadGuard};
use super::observe;
use super::viewer_facts::{self, Sent, ViewerFacts};
use oxy_custom_apps::authenticate::AuthOutcome;
use oxy_custom_apps_runtime::env_policy::EnvPolicy;
use oxy_custom_apps_runtime::read_plane::ReadPlaneMode;
use oxy_custom_apps_runtime::read_plane::wire::{self, CacheStatus};

/// What the read plane does around one query-mode run.
pub(in crate::custom_apps_functions) struct QueryRun {
    /// The `mode` label of the lookup metric; `None` for a function the plane
    /// never looks up.
    mode: Option<ReadPlaneMode>,
    plan: Plan,
    /// Resolved for the lookup, handed to the run ([`Self::run_input`]).
    facts: Option<ViewerFacts>,
}

enum Plan {
    /// Run and keep nothing; answer with this status.
    Plain(CacheStatus),
    /// Run, then keep the result as the step says.
    Keyed(Lookup, Step),
}

/// What a keyed call is looked up and kept under.
struct Lookup {
    key: FnCacheKey,
    /// The org whose tag key names the result's dependencies
    /// ([`deps_header`]).
    org_id: Uuid,
    /// The function's `maxAgeSeconds`.
    max_age: Duration,
    /// Whether this process has known the build, and the `fn_read_plane`
    /// flag as it stands, long enough for its result to be kept
    /// ([`local::build_settled`], [`local::flag_settled`]).
    settled: bool,
}

impl Lookup {
    /// The `x-oxy-fn-deps` value of a result that read `read_set`.
    fn deps(&self, read_set: &ReadSet) -> String {
        deps_header(self.org_id, self.key.app_id, &self.key.env, read_set)
    }
}

enum Step {
    /// Serve: store under the guard. The status is what the call did when its
    /// result may be kept (`Miss`, or `Bypass` for `?refresh`).
    Store(LeadGuard, CacheStatus),
    /// Serve: the leader of the key stored nothing; run and keep nothing.
    Run,
    /// Observe: compare with what was stored, unless refreshing, and keep
    /// the etag.
    Observe {
        guard: LeadGuard,
        stored: Option<Arc<FnCacheEntry>>,
        refresh: bool,
    },
}

/// What a query-mode run is handed.
pub(in crate::custom_apps_functions) struct RunInput {
    /// The facts the lookup resolved, so the run does not read them again.
    pub(in crate::custom_apps_functions) facts: Option<ViewerFacts>,
}

impl QueryRun {
    fn plain(mode: Option<ReadPlaneMode>, status: CacheStatus) -> Self {
        Self {
            mode,
            plan: Plan::Plain(status),
            facts: None,
        }
    }

    /// What the run takes from the lookup.
    pub(in crate::custom_apps_functions) fn run_input(&mut self) -> RunInput {
        RunInput {
            facts: self.facts.take(),
        }
    }
}

/// Whether the call asks for query mode.
fn is_query(headers: &HeaderMap) -> bool {
    headers
        .get(wire::MODE_HEADER)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case(wire::MODE_QUERY))
}

fn content_type(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
}

/// What a query-mode run reads from the request itself: its method, and of
/// its headers what [`run_headers`] gives it.
fn sent<'a>(request: &RouteRequest<'a>) -> Sent<'a> {
    Sent {
        method: request.method.as_str(),
        content_type: content_type(request.headers),
    }
}

/// `409 FunctionNotReadOnly` for a query-mode call to a function that does
/// not declare `readOnly: true`, before any cache answers it.
pub(in crate::custom_apps_functions) fn refuse_writer(
    request: &RouteRequest<'_>,
    manifest: &FunctionManifestEntry,
) -> Result<(), Response> {
    if !is_query(request.headers) || manifest.read_only() {
        return Ok(());
    }
    Err(json_error(
        StatusCode::CONFLICT,
        wire::NOT_READ_ONLY_ERROR,
        &format!(
            "function '{}' is not readOnly; a query-mode call needs `\"readOnly\": true` in its \
             manifest entry",
            request.function_name
        ),
    ))
}

/// The request headers a run sees: `content-type` alone in query mode
/// (rule 6), otherwise every header a route function may see.
pub(in crate::custom_apps_functions) fn run_headers(
    query: bool,
    headers: &HeaderMap,
) -> std::collections::BTreeMap<String, String> {
    if !query {
        return super::super::sanitize_request_headers(headers);
    }
    content_type(headers)
        .map(|v| [(header::CONTENT_TYPE.as_str().to_string(), v.to_string())].into())
        .unwrap_or_default()
}

/// How long a result of this function may be kept here, when the plane
/// looks it up at all: a `reactive` function, outside a dev sandbox (rule 4),
/// with no write destination (publish refuses one beside `readOnly`).
fn reactive_max_age(manifest: &FunctionManifestEntry, env: &AppEnvironment) -> Option<Duration> {
    if matches!(env, AppEnvironment::Dev { .. }) || !manifest.write_destinations().is_empty() {
        return None;
    }
    manifest.reactive_max_age()
}

/// Look a query-mode call up. `Ok(None)`: not query mode, the route as it
/// always ran. `Err`: the answer, from the cache; nothing runs and no
/// invocation row is written.
pub(in crate::custom_apps_functions) async fn open(
    db: &DatabaseConnection,
    outcome: &AuthOutcome,
    admitted: &Admitted,
    policy: &EnvPolicy,
    request: &RouteRequest<'_>,
) -> Result<Option<QueryRun>, Response> {
    if !is_query(request.headers) {
        return Ok(None);
    }
    let environment = &admitted.resolved.environment;
    let Some(max_age) = reactive_max_age(&admitted.manifest, environment) else {
        return Ok(Some(QueryRun::plain(None, CacheStatus::Bypass)));
    };
    let flag = oxy_feature_flags::variant(
        oxy_feature_flags::FN_READ_PLANE,
        &oxy_feature_flags::FlagContext::org(outcome.app.org_id),
    );
    let flagged = ReadPlaneMode::from_variant(flag);
    if flagged == ReadPlaneMode::Off {
        return Ok(Some(QueryRun::plain(Some(flagged), CacheStatus::Off)));
    }
    // The route admitted the header (`as_role::requested`) before this runs, so
    // a refusal cannot reach here; read it the same way rather than carry a flag.
    let as_member = super::super::as_role::requested(request.headers, environment).unwrap_or(false);
    let (facts, viewer) =
        viewer_facts::of_route_caller(db, outcome, policy, sent(request), as_member).await;
    let key = FnCacheKey {
        project_id: outcome.app.project_id,
        app_id: outcome.app.id,
        env: environment.name(),
        pin_scope: oxy_shared::pin_scope::scope_for(policy.semantic_pin()),
        build_id: admitted.build_id,
        function: request.function_name.to_string(),
        viewer,
        body: body_digest(request.body),
    };
    let lookup = Lookup {
        settled: local::build_settled(key.build_id) && local::flag_settled(),
        key,
        org_id: outcome.app.org_id,
        max_age,
    };
    let refresh = wants_refresh(request.uri);
    let (mode, step) = if flagged == ReadPlaneMode::Serve && local::serving_allowed() {
        let if_none_match = request
            .headers
            .get(header::IF_NONE_MATCH)
            .and_then(|v| v.to_str().ok());
        (
            ReadPlaneMode::Serve,
            serve(&lookup, refresh, if_none_match).await?,
        )
    } else {
        (ReadPlaneMode::Observe, observing(&lookup.key, refresh))
    };
    Ok(Some(QueryRun {
        mode: Some(mode),
        plan: Plan::Keyed(lookup, step),
        facts: Some(facts),
    }))
}

async fn serve(
    lookup: &Lookup,
    refresh: bool,
    if_none_match: Option<&str>,
) -> Result<Step, Response> {
    let key = &lookup.key;
    if refresh {
        return Ok(Step::Store(local::lead(key), CacheStatus::Bypass));
    }
    if !lookup.settled {
        // This run will not be stored: answer what is, or run without
        // leading the key, so no caller waits on it.
        return match local::hit(key) {
            Some(entry) => Err(answer_hit(lookup, &entry, if_none_match)),
            None => Ok(Step::Run),
        };
    }
    match local::begin(key).await {
        Flight::Hit(entry) => Err(answer_hit(lookup, &entry, if_none_match)),
        Flight::Lead(guard) => Ok(Step::Store(guard, CacheStatus::Miss)),
        Flight::Run => Ok(Step::Run),
    }
}

fn observing(key: &FnCacheKey, refresh: bool) -> Step {
    Step::Observe {
        stored: if refresh { None } else { local::peek(key) },
        guard: local::lead(key),
        refresh,
    }
}

/// The answer from the cache: the stored result framed as a fresh run's, or
/// `304` when the caller already holds it.
fn answer_hit(lookup: &Lookup, entry: &FnCacheEntry, if_none_match: Option<&str>) -> Response {
    let revalidated = if_none_match.is_some_and(|h| matches_if_none_match(h, &entry.etag));
    let (status, mut response) = if revalidated {
        (
            CacheStatus::Revalidated,
            StatusCode::NOT_MODIFIED.into_response(),
        )
    } else {
        let body = String::from_utf8_lossy(&entry.body);
        let framed = success_sse_body(&body, entry.http_status);
        (CacheStatus::Hit, sse_response(framed))
    };
    record_lookup(ReadPlaneMode::Serve, status);
    let left = entry.expires_at.saturating_duration_since(Instant::now());
    Stamp {
        status,
        etag: Some(entry.etag.clone()),
        deps: Some(lookup.deps(&entry.read_set)),
        max_age: Some(left.as_secs()),
    }
    .apply(response.headers_mut());
    response
}

/// The run's answer, with what the read plane did to it stamped on, after
/// keeping the result as the call's plan says.
pub(in crate::custom_apps_functions) fn answer(
    query: Option<QueryRun>,
    recorded: Recorded,
    respond: impl FnOnce(Recorded) -> Response,
) -> Response {
    let Some(query) = query else {
        return respond(recorded);
    };
    let stamp = match query.plan {
        Plan::Plain(status) => Stamp::only(status),
        Plan::Keyed(lookup, step) => keep(&lookup, step, &recorded),
    };
    if let Some(mode) = query.mode {
        record_lookup(mode, stamp.status);
    }
    let mut response = respond(recorded);
    stamp.apply(response.headers_mut());
    response
}

/// Keep what may be kept of a run and say what the call did. A guard not
/// stored under drops here, and the callers waiting on it run themselves.
fn keep(lookup: &Lookup, step: Step, recorded: &Recorded) -> Stamp {
    let kept = classify(recorded).map(|read_set| Kept::new(lookup.max_age, read_set));
    keep_classified(lookup, step, recorded, kept)
}

/// [`keep`], given what [`classify`] said of the run. A result of a build
/// that has not settled ([`Lookup::settled`]) is not kept, and its answer
/// carries no dependencies or max age for the browser to hold it by.
fn keep_classified(
    lookup: &Lookup,
    step: Step,
    recorded: &Recorded,
    kept: Result<Kept, Uncacheable>,
) -> Stamp {
    let etag = etag_of(recorded.http_status, recorded.body.as_bytes());
    let keepable = kept.as_ref().ok().filter(|_| lookup.settled);
    let status = match (&kept, store(lookup, step, recorded, keepable, &etag)) {
        (Err(reason), CacheStatus::Miss | CacheStatus::Bypass) => CacheStatus::Uncacheable(*reason),
        (_, status) => status,
    };
    if let Err(reason) = &kept {
        oxy_telemetry::metrics::record::read_plane_uncacheable(reason.code());
    }
    Stamp {
        status,
        etag: is_success(recorded).then_some(etag),
        deps: keepable.map(|k| lookup.deps(&k.read_set)),
        max_age: keepable.map(|k| k.ttl.as_secs()),
    }
}

/// Store what the step says, when the result may be kept, and say what the
/// call did.
fn store(
    lookup: &Lookup,
    step: Step,
    recorded: &Recorded,
    keepable: Option<&Kept>,
    etag: &str,
) -> CacheStatus {
    match step {
        Step::Store(guard, status) => {
            if let Some(k) = keepable {
                local::put(guard, k.entry(recorded, etag, true));
            }
            status
        }
        Step::Run => CacheStatus::Miss,
        // A stored result is compared whatever the fresh run's class: serve
        // would have answered it without running.
        Step::Observe {
            guard,
            stored,
            refresh,
        } => {
            if let Some(k) = keepable {
                local::put_etag(guard, k.entry(recorded, etag, false));
            }
            if refresh {
                CacheStatus::Bypass
            } else {
                observe::verdict(&lookup.key, stored.as_deref(), etag)
            }
        }
    }
}

/// A result that may be kept, and for how long: the function's `maxAge`,
/// capped by what the run read (a clock, a warehouse).
struct Kept {
    read_set: ReadSet,
    ttl: Duration,
}

impl Kept {
    fn new(max_age: Duration, read_set: ReadSet) -> Self {
        let ttl = read_set
            .ttl_cap_secs
            .map_or(max_age, |cap| max_age.min(Duration::from_secs(cap.into())));
        Self { read_set, ttl }
    }

    fn entry(&self, recorded: &Recorded, etag: &str, body_kept: bool) -> FnCacheEntry {
        let now = Instant::now();
        FnCacheEntry {
            body: if body_kept {
                Bytes::from(recorded.body.clone())
            } else {
                Bytes::new()
            },
            http_status: recorded.http_status,
            etag: etag.to_string(),
            read_set: self.read_set.clone(),
            stored_at: now,
            expires_at: now + self.ttl,
        }
    }
}

fn is_success(recorded: &Recorded) -> bool {
    recorded.status == "success" && (200..300).contains(&recorded.http_status)
}

/// Whether a run's result may be kept, and what it read (rule 15).
fn classify(recorded: &Recorded) -> Result<ReadSet, Uncacheable> {
    if !is_success(recorded) {
        return Err(Uncacheable::NonSuccess);
    }
    if recorded.body.len() >= MAX_BODY_BYTES {
        return Err(Uncacheable::TooLarge);
    }
    let read_set = read_set_of(recorded).ok_or(Uncacheable::UnclassifiedOp)?;
    match read_set.uncacheable {
        Some(reason) => Err(reason),
        None => Ok(read_set),
    }
}

/// The relations the run read, as its host recorded them: `Some` exactly when
/// the function declares `readOnly` and the run reached the isolate. `None`
/// means the reads are not known, and nothing is kept.
fn read_set_of(recorded: &Recorded) -> Option<ReadSet> {
    recorded.read_set.clone()
}

fn record_lookup(mode: ReadPlaneMode, status: CacheStatus) {
    oxy_telemetry::metrics::record::read_plane_lookup(mode.code(), status.code());
}

/// The read plane's response headers.
struct Stamp {
    status: CacheStatus,
    etag: Option<String>,
    deps: Option<String>,
    max_age: Option<u64>,
}

impl Stamp {
    fn only(status: CacheStatus) -> Self {
        Self {
            status,
            etag: None,
            deps: None,
            max_age: None,
        }
    }

    fn apply(self, headers: &mut HeaderMap) {
        let mut set = |name: HeaderName, value: &str| {
            if let Ok(value) = HeaderValue::from_str(value) {
                headers.insert(name, value);
            }
        };
        set(
            HeaderName::from_static(wire::CACHE_HEADER),
            &self.status.header_value(),
        );
        set(header::CACHE_CONTROL, wire::CACHE_CONTROL);
        if let Some(etag) = &self.etag {
            set(header::ETAG, etag);
        }
        if let Some(deps) = self.deps.as_deref().filter(|d| !d.is_empty()) {
            set(HeaderName::from_static(wire::DEPS_HEADER), deps);
        }
        if let Some(secs) = self.max_age {
            set(
                HeaderName::from_static(wire::MAX_AGE_HEADER),
                &secs.to_string(),
            );
        }
    }
}

#[cfg(test)]
#[path = "route_tests.rs"]
mod tests;
