//! The route door (`read_plane::route`), called the way a browser calls a
//! function: a query-mode call is refused for a function that may write,
//! looked up only after the caller is admitted and rate limited, answered
//! from the cache (or `304`) without a run or an invocation row, and keyed
//! so another viewer never reads it.

use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, Request, StatusCode};
use chrono::Utc;
use entity::org_members;
use oxy_api_custom_apps::custom_apps_auth::authenticate_and_authorize;
use oxy_custom_apps_runtime::env_policy::EnvPolicy;
use oxy_custom_apps_runtime::read_plane::wire;
use oxy_server::custom_apps_functions_door::custom_apps_functions::read_plane::viewer_facts::{
    self, Sent,
};
use oxy_server::custom_apps_functions_door::custom_apps_functions::read_plane::{
    self as plane, FnCacheEntry, FnCacheKey, body_digest,
};
use oxy_shared::read_plane::{Plane, ReadSet, RelationKey};
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::common::demo_workspace_id;
use crate::custom_app_functions_fixture::{
    FnCall, FunctionSpec, Tenant, call_function_with, invocations, publish_app, seeded_tenant,
    serve_router,
};
use tower::ServiceExt;

const APP: &str = "fn-read-plane";
const ORDERS: &str = "orders";
const WRITER: &str = "record-order";

const ORDERS_JS: &str = r#"
export default async (req, ctx) =>
  Response.json({ orders: [1, 2], orgRole: ctx.user.orgRole, headers: Object.keys(req.headers ?? {}) });
"#;

const WRITER_JS: &str = r#"
export default async () => Response.json({ ok: true });
"#;

fn functions() -> Vec<FunctionSpec> {
    vec![
        FunctionSpec {
            name: ORDERS,
            manifest: json!({
                "route": true,
                "readOnly": true,
                "reactive": { "maxAgeSeconds": 120 },
            }),
            js: ORDERS_JS,
        },
        FunctionSpec {
            name: WRITER,
            manifest: json!({ "route": true }),
            js: WRITER_JS,
        },
    ]
}

/// The tenant with the app published, and its id.
async fn published() -> (Tenant, Uuid) {
    let t = seeded_tenant().await;
    let app = publish_app(&t, APP, demo_workspace_id(), &functions()).await;
    (t, app.app_id)
}

/// The org's `fn_read_plane` variant, as an admin's org override sets it.
pub(super) async fn set_mode(t: &Tenant, variant: &str) {
    let key = oxy_feature_flags::FN_READ_PLANE.to_string();
    let row = entity::feature_flag::ActiveModel {
        key: Set(key.clone()),
        enabled: Set(false),
        updated_at: Set(Utc::now().fixed_offset()),
        targeting: Set(Some(json!({
            "enabled": true,
            "orgs": { t.org_id.to_string(): variant },
            "fallthrough": { "type": "variant", "variant": "off" },
        }))),
    };
    let exists = entity::feature_flag::Entity::find_by_id(key)
        .one(&t.db)
        .await
        .expect("read the flag row")
        .is_some();
    if exists {
        row.update(&t.db).await.map(|_| ())
    } else {
        row.insert(&t.db).await.map(|_| ())
    }
    .expect("write the fn_read_plane override");
    oxy_feature_flags::cache::load_once(crate::promote_checks_fixture::flag_db(&t.db))
        .await
        .expect("load the flag cache");
}

fn body() -> Value {
    json!({ "page": 1 })
}

async fn query(t: &Tenant, extra: &[(&str, &str)]) -> FnCall {
    query_at(t, ORDERS, extra).await
}

async fn query_at(t: &Tenant, function: &str, extra: &[(&str, &str)]) -> FnCall {
    let mut headers = vec![(wire::MODE_HEADER, wire::MODE_QUERY)];
    headers.extend_from_slice(extra);
    call_function_with(&t.org_slug, APP, function, body(), &headers).await
}

pub(super) fn header<'a>(call: &'a FnCall, name: &str) -> Option<&'a str> {
    call.headers.get(name).and_then(|v| v.to_str().ok())
}

/// The key the route looks this caller's call up by, resolved the way the
/// route resolves it: the same authentication, facts and digest.
async fn key_of(t: &Tenant, live: &FnCall) -> FnCacheKey {
    let mut headers = HeaderMap::new();
    headers.insert("content-type", HeaderValue::from_static("application/json"));
    let outcome = authenticate_and_authorize(
        &headers,
        &t.org_slug,
        APP,
        oxy_authn::token::SandboxAgent::Admit,
    )
    .await
    .expect("the guest is admitted");
    let (_, viewer) = viewer_facts::of_route_caller(
        &t.db,
        &outcome,
        &EnvPolicy::production(),
        Sent {
            method: "POST",
            content_type: Some("application/json"),
        },
        false,
    )
    .await;
    let build = header(live, "x-oxy-live-build").expect("every answer names its build");
    FnCacheKey {
        project_id: outcome.app.project_id,
        app_id: outcome.app.id,
        env: "production".into(),
        pin_scope: String::new(),
        build_id: build.parse().expect("a build id"),
        function: ORDERS.into(),
        viewer,
        body: body_digest(body().to_string().as_bytes()),
    }
}

/// Store `body` under `key`, as a cacheable run of the function would have.
fn seed(key: &FnCacheKey, body: &str, etag: &str, keep_body: bool) {
    let now = Instant::now();
    let entry = FnCacheEntry {
        body: Bytes::from(body.to_string()),
        http_status: 200,
        etag: etag.into(),
        read_set: ReadSet {
            relations: [RelationKey::new(
                Plane::Oltp,
                "production",
                Some("app"),
                Some("orders"),
            )]
            .into_iter()
            .collect(),
            ..ReadSet::default()
        },
        stored_at: now,
        expires_at: now + Duration::from_secs(120),
    };
    let guard = plane::lead(key);
    if keep_body {
        plane::put(guard, entry);
    } else {
        plane::put_etag(guard, entry);
    }
    assert!(plane::peek(key).is_some(), "the seed is kept");
}

const CACHED: &str = r#"{"orders":["from the cache"]}"#;

#[tokio::test]
async fn a_query_call_to_a_function_that_may_write_is_refused() {
    let (t, _) = published().await;
    let refused = query_at(&t, WRITER, &[]).await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.raw);
    assert!(
        refused.raw.contains(wire::NOT_READ_ONLY_ERROR),
        "{}",
        refused.raw
    );
    let plain = call_function_with(&t.org_slug, APP, WRITER, body(), &[]).await;
    assert_eq!(plain.status, StatusCode::OK, "a plain call runs as before");
}

#[tokio::test]
async fn with_the_flag_off_a_query_call_runs_and_says_so() {
    let (t, app_id) = published().await;
    let call = query(&t, &[]).await;
    assert_eq!(call.status, StatusCode::OK, "{}", call.raw);
    assert_eq!(header(&call, wire::CACHE_HEADER), Some("off"));
    assert_eq!(header(&call, "cache-control"), Some(wire::CACHE_CONTROL));
    assert_eq!(invocations(&t.db, app_id, ORDERS).await.len(), 1);
    // Rule 6: a query-mode run sees `content-type` alone.
    assert_eq!(
        call.frame("data").expect("a result")["headers"],
        json!(["content-type"])
    );
}

#[tokio::test]
async fn serve_answers_a_hit_without_a_run_and_304s_a_held_etag() {
    let (t, app_id) = published().await;
    set_mode(&t, "serve").await;
    plane::set_listener_attached(true);

    // A new build's first run is a miss that is not kept yet (its build
    // has not settled); the seed below stands in for a settled run's result.
    let first = query(&t, &[]).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.raw);
    assert_eq!(header(&first, wire::CACHE_HEADER), Some("miss"));
    assert!(
        header(&first, "etag").is_some(),
        "a success carries its etag"
    );
    let rows = invocations(&t.db, app_id, ORDERS).await.len();

    let key = key_of(&t, &first).await;
    seed(&key, CACHED, "\"seeded\"", true);

    let hit = query(&t, &[]).await;
    assert_eq!(header(&hit, wire::CACHE_HEADER), Some("hit"), "{}", hit.raw);
    assert_eq!(
        hit.frame("data"),
        Some(&json!({ "orders": ["from the cache"] }))
    );
    assert_eq!(header(&hit, "etag"), Some("\"seeded\""));
    assert_eq!(header(&hit, "cache-control"), Some(wire::CACHE_CONTROL));
    assert!(header(&hit, wire::DEPS_HEADER).is_some_and(|d| d.len() == 16));
    assert!(header(&hit, wire::MAX_AGE_HEADER).is_some());

    let revalidated = query(&t, &[("if-none-match", "\"seeded\"")]).await;
    assert_eq!(revalidated.status, StatusCode::NOT_MODIFIED);
    assert_eq!(
        header(&revalidated, wire::CACHE_HEADER),
        Some("revalidated")
    );
    assert!(revalidated.raw.is_empty());
    assert_eq!(
        invocations(&t.db, app_id, ORDERS).await.len(),
        rows,
        "a hit and a 304 run nothing and write no invocation row"
    );

    // `?refresh` skips the lookup and runs.
    let refreshed = call_function_with(
        &t.org_slug,
        APP,
        &format!("{ORDERS}?refresh"),
        body(),
        &[(wire::MODE_HEADER, wire::MODE_QUERY)],
    )
    .await;
    assert_eq!(refreshed.status, StatusCode::OK, "{}", refreshed.raw);
    assert_ne!(header(&refreshed, wire::CACHE_HEADER), Some("hit"));
    assert_eq!(
        refreshed.frame("data").expect("a fresh result")["orders"],
        json!([1, 2])
    );
    assert_eq!(invocations(&t.db, app_id, ORDERS).await.len(), rows + 1);
}

/// Rule 1: the lookup is after the gate, so a caller who is refused never
/// learns what is cached, not even by a `304`.
#[tokio::test]
async fn a_refused_caller_never_gets_a_hit_or_a_304() {
    let (t, app_id) = published().await;
    set_mode(&t, "serve").await;
    plane::set_listener_attached(true);
    let first = query(&t, &[]).await;
    let key = key_of(&t, &first).await;
    seed(&key, CACHED, "\"seeded\"", true);
    assert_eq!(
        header(&query(&t, &[]).await, wire::CACHE_HEADER),
        Some("hit")
    );

    org_members::Entity::delete_many()
        .filter(org_members::Column::UserId.eq(t.guest_id))
        .filter(org_members::Column::OrgId.eq(t.org_id))
        .exec(&t.db)
        .await
        .expect("revoke the guest's membership");
    oxy_custom_apps::auth::invalidate_access_cache();
    oxy_custom_apps::cache::invalidate_app_resolution_cache_for_app(app_id);

    let refused = query(&t, &[("if-none-match", "\"seeded\"")]).await;
    assert!(
        refused.status.is_client_error() && refused.status != StatusCode::NOT_MODIFIED,
        "the revoked caller is refused: {} {}",
        refused.status,
        refused.raw
    );
    assert!(header(&refused, wire::CACHE_HEADER).is_none());
    assert!(!refused.raw.contains("from the cache"));
}

/// Rule 2: a role change is another viewer, so it misses.
#[tokio::test]
async fn a_role_change_misses() {
    let (t, _) = published().await;
    set_mode(&t, "serve").await;
    plane::set_listener_attached(true);
    let first = query(&t, &[]).await;
    let key = key_of(&t, &first).await;
    seed(&key, CACHED, "\"seeded\"", true);
    assert_eq!(
        header(&query(&t, &[]).await, wire::CACHE_HEADER),
        Some("hit")
    );

    let membership = org_members::Entity::find()
        .filter(org_members::Column::UserId.eq(t.guest_id))
        .filter(org_members::Column::OrgId.eq(t.org_id))
        .one(&t.db)
        .await
        .expect("read the membership")
        .expect("the guest is a member");
    let mut changed: org_members::ActiveModel = membership.into();
    changed.role = Set(org_members::OrgRole::Admin);
    changed
        .update(&t.db)
        .await
        .expect("make the guest an Admin");
    oxy_custom_apps::auth::invalidate_access_cache();

    let after = query(&t, &[]).await;
    assert_eq!(after.status, StatusCode::OK, "{}", after.raw);
    assert_ne!(header(&after, wire::CACHE_HEADER), Some("hit"));
    assert_eq!(
        after.frame("data").expect("a fresh result")["orgRole"],
        json!("admin")
    );
    assert_ne!(key_of(&t, &after).await.viewer, key.viewer);
}

/// Writes are announced only while an org's `fn_read_plane` is on, so what
/// was stored before the flag changed is never answered after it.
#[tokio::test]
async fn a_flag_change_drops_what_was_stored_before_it() {
    let (t, _) = published().await;
    set_mode(&t, "serve").await;
    plane::set_listener_attached(true);
    let first = query(&t, &[]).await;
    let key = key_of(&t, &first).await;
    seed(&key, CACHED, "\"seeded\"", true);
    assert_eq!(
        header(&query(&t, &[]).await, wire::CACHE_HEADER),
        Some("hit")
    );

    set_mode(&t, "observe").await;
    set_mode(&t, "serve").await;
    let after = query(&t, &[]).await;
    assert_eq!(after.status, StatusCode::OK, "{}", after.raw);
    assert_ne!(header(&after, wire::CACHE_HEADER), Some("hit"));
    assert!(!after.raw.contains("from the cache"));
    assert!(plane::peek(&key).is_none(), "dropped at the change");
}

/// Rule 6: a run sees `req.method`, and the route admits `POST` alone, so a
/// query-mode call with another method is refused before any lookup and is
/// never answered from what a `POST` stored.
#[tokio::test]
async fn another_method_is_refused_before_the_lookup() {
    let (t, _) = published().await;
    set_mode(&t, "serve").await;
    plane::set_listener_attached(true);
    let first = query(&t, &[]).await;
    let key = key_of(&t, &first).await;
    seed(&key, CACHED, "\"seeded\"", true);
    assert_eq!(
        header(&query(&t, &[]).await, wire::CACHE_HEADER),
        Some("hit")
    );

    let request = Request::builder()
        .method("GET")
        .uri(format!("/customer-apps/{}/{APP}/fn/{ORDERS}", t.org_slug))
        .header("content-type", "application/json")
        .header(wire::MODE_HEADER, wire::MODE_QUERY)
        .body(Body::from(body().to_string()))
        .expect("request");
    let got = serve_router().oneshot(request).await.expect("oneshot");
    assert_eq!(got.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert!(got.headers().get(wire::CACHE_HEADER).is_none());
    let raw = axum::body::to_bytes(got.into_body(), 1 << 20)
        .await
        .expect("read body");
    assert!(!String::from_utf8_lossy(&raw).contains("from the cache"));
}

/// Rule 13 and observe mode: with serve flagged and no listener attached
/// the call is observed, so it runs and answers fresh, and the verdict of
/// the stored etag is what it says.
#[tokio::test]
async fn without_a_listener_serve_observes_fresh_and_records_the_verdict() {
    let (t, app_id) = published().await;
    set_mode(&t, "serve").await;
    assert!(!plane::serving_allowed());

    let first = query(&t, &[]).await;
    let fresh_etag = header(&first, "etag")
        .expect("a success carries its etag")
        .to_string();
    let key = key_of(&t, &first).await;

    seed(&key, CACHED, &fresh_etag, false);
    let matched = query(&t, &[]).await;
    assert_eq!(header(&matched, wire::CACHE_HEADER), Some("observe-match"));
    assert_eq!(
        matched.frame("data").expect("fresh")["orders"],
        json!([1, 2])
    );

    // A stored result, body and all, is still not answered.
    seed(&key, CACHED, "\"stale\"", true);
    let mismatched = query(&t, &[("if-none-match", "\"stale\"")]).await;
    assert_eq!(mismatched.status, StatusCode::OK);
    assert_eq!(
        header(&mismatched, wire::CACHE_HEADER),
        Some("observe-mismatch")
    );
    assert_eq!(
        mismatched.frame("data").expect("fresh")["orders"],
        json!([1, 2])
    );
    assert_eq!(
        invocations(&t.db, app_id, ORDERS).await.len(),
        3,
        "every call ran"
    );
}
