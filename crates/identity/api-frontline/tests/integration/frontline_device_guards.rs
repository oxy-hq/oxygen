//! The kiosk update and leave routes stand behind the same door their siblings
//! do.
//!
//! `update_device` is a write on the tenant's kiosks: it changes the label an
//! admin reads in the settings list and the number a tablet arms its sign-out
//! timer with. `leave_kiosk` revokes the kiosk the browser itself is — "Leave
//! kiosk mode" on `/kiosk` — so it is a revoke by another road. Create, revoke
//! and reissue all take `OrgAdmin`, and a plain org Member must not be able to
//! reach past any of them.
//!
//! Asserted through a router rather than by reading the handler's signature,
//! for the reason `thread_role_guards` gives: axum runs extractors in
//! declaration order and short-circuits on the first rejection, so mounting the
//! handler and sending a request is what proves the guard is *first* — a source
//! scan would pass just as happily on a handler that took `OrgAdmin` after the
//! body it should never have parsed.
//!
//! Nothing here opens a database. The Member never gets past the guard, and the
//! Admin is stopped by `AuthenticatedUserExtractor` (there is no authenticated
//! user on a hand-built request), which is an extension read. Both rejections
//! happen before either handler reaches the database.

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{patch, post, put};
use oxy_api_frontline::frontline_device_sync::put_device_apps;
use oxy_api_frontline::frontline_devices::{reenrol_device, update_device};
use oxy_api_frontline::frontline_kiosk_mode::leave_kiosk;
use oxy_authz::OrgRole;
use oxy_authz::org_context::OrgContext;
use tower::ServiceExt;
use uuid::Uuid;

const DEVICE: &str = "33333333-3333-3333-3333-333333333333";

fn org_context(org_id: Uuid, role: OrgRole) -> OrgContext {
    let now = chrono::Utc::now().fixed_offset();
    OrgContext {
        org: oxy_authz::OrgRow {
            id: org_id,
            name: "Poke House".into(),
            slug: "poke-house".into(),
            logo: None,
            logo_content_type: None,
            created_at: now,
            updated_at: now,
        },
        membership: oxy_authz::OrgMembership {
            id: Uuid::new_v4(),
            org_id,
            user_id: Uuid::new_v4(),
            role,
            created_at: now,
            updated_at: now,
        },
        // A real membership, not the cross-tenant operator fallback — the
        // question here is what a tenant's own Member may do.
        is_global_override: false,
    }
}

/// Stands in for `org_middleware`, which is what populates this extension on
/// the real router.
fn inject_org(
    org_id: Uuid,
    role: OrgRole,
) -> impl Clone + Fn(Request<Body>, Next) -> futures::future::BoxFuture<'static, Response> {
    move |mut req: Request<Body>, next: Next| {
        let ctx = org_context(org_id, role.clone());
        Box::pin(async move {
            req.extensions_mut().insert(ctx);
            next.run(req).await
        })
    }
}

/// The platform database port the `OrgAdmin` guard is handed from state.
fn platform() -> oxy_access::PlatformDatabase {
    std::sync::Arc::new(oxy_platform::ProcessPlatformDb) as oxy_access::PlatformDatabase
}

async fn patch_kiosk_as(role: OrgRole) -> StatusCode {
    let org_id = Uuid::new_v4();
    let router = Router::new()
        .route(
            "/orgs/{org_id}/frontline/devices/{id}",
            patch(update_device),
        )
        .layer(middleware::from_fn(inject_org(org_id, role)))
        // The platform database port the guard reads facts through; it never
        // opens it here (no authenticated user, so the facts are unknown).
        .with_state(platform());
    let req = Request::builder()
        .method("PATCH")
        .uri(format!("/orgs/{org_id}/frontline/devices/{DEVICE}"))
        .header("content-type", "application/json")
        .body(Body::from(r#"{"idle_timeout_seconds":900}"#))
        .unwrap();
    router.oneshot(req).await.expect("oneshot").status()
}

#[tokio::test]
async fn a_plain_member_cannot_change_a_kiosk() {
    assert_eq!(
        patch_kiosk_as(OrgRole::Member).await,
        StatusCode::FORBIDDEN,
        "changing a kiosk's sign-out is an OrgAdmin act, like enrolling and revoking one"
    );
}

#[tokio::test]
async fn an_owner_and_an_admin_are_not_turned_away_by_the_guard() {
    // They fail further down — there is no authenticated user on a hand-built
    // request — but the failure must not be 403, which would mean the ring
    // rejected the very people who enrol these tablets.
    for role in [OrgRole::Owner, OrgRole::Admin] {
        let status = patch_kiosk_as(role.clone()).await;
        assert_ne!(
            status,
            StatusCode::FORBIDDEN,
            "{role:?} must pass OrgAdmin on update_device, got {status}"
        );
    }
}

/// "Leave kiosk mode" as `role`, from a browser carrying a kiosk cookie — the
/// cookie is irrelevant to the guard, and present so a guard that let the
/// request through would be the only reason it failed differently.
async fn leave_kiosk_as(role: OrgRole) -> StatusCode {
    let org_id = Uuid::new_v4();
    let router = Router::new()
        .route("/orgs/{org_id}/frontline/device/leave", post(leave_kiosk))
        .layer(middleware::from_fn(inject_org(org_id, role)))
        .with_state(platform());
    let req = Request::builder()
        .method("POST")
        .uri(format!("/orgs/{org_id}/frontline/device/leave"))
        .header("cookie", format!("oxy_kiosk={DEVICE}.secret"))
        .body(Body::empty())
        .unwrap();
    router.oneshot(req).await.expect("oneshot").status()
}

#[tokio::test]
async fn a_plain_member_cannot_take_a_tablet_out_of_kiosk_mode() {
    assert_eq!(
        leave_kiosk_as(OrgRole::Member).await,
        StatusCode::FORBIDDEN,
        "leaving kiosk mode revokes the kiosk — an OrgAdmin act, like revoking it from Settings"
    );
}

#[tokio::test]
async fn an_owner_and_an_admin_may_take_a_tablet_out_of_kiosk_mode() {
    for role in [OrgRole::Owner, OrgRole::Admin] {
        let status = leave_kiosk_as(role.clone()).await;
        assert_ne!(
            status,
            StatusCode::FORBIDDEN,
            "{role:?} must pass OrgAdmin on leave_kiosk, got {status}"
        );
    }
}

/// Granting a device apps — what its own token may then call — as `role`.
async fn grant_device_apps_as(role: OrgRole) -> StatusCode {
    let org_id = Uuid::new_v4();
    let router = Router::new()
        .route(
            "/orgs/{org_id}/frontline/devices/{id}/apps",
            put(put_device_apps),
        )
        .layer(middleware::from_fn(inject_org(org_id, role)))
        .with_state(platform());
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/orgs/{org_id}/frontline/devices/{DEVICE}/apps"))
        .header("content-type", "application/json")
        .body(Body::from(r#"{"apps":[]}"#))
        .unwrap();
    router.oneshot(req).await.expect("oneshot").status()
}

#[tokio::test]
async fn a_plain_member_cannot_grant_a_device_apps() {
    assert_eq!(
        grant_device_apps_as(OrgRole::Member).await,
        StatusCode::FORBIDDEN,
        "what a till may call is an OrgAdmin decision, like enrolling it"
    );
}

#[tokio::test]
async fn an_owner_and_an_admin_may_grant_a_device_apps() {
    for role in [OrgRole::Owner, OrgRole::Admin] {
        let status = grant_device_apps_as(role.clone()).await;
        assert_ne!(
            status,
            StatusCode::FORBIDDEN,
            "{role:?} must pass OrgAdmin on put_device_apps, got {status}"
        );
    }
}

/// A re-enrol link as `role`. It takes a kiosk over from the tablet holding it,
/// so it stands behind the same OrgAdmin door as enrolling and revoking.
async fn reenrol_kiosk_as(role: OrgRole) -> StatusCode {
    let org_id = Uuid::new_v4();
    let router = Router::new()
        .route(
            "/orgs/{org_id}/frontline/devices/{id}/re-enrol",
            post(reenrol_device),
        )
        .layer(middleware::from_fn(inject_org(org_id, role)))
        .with_state(platform());
    let req = Request::builder()
        .method("POST")
        .uri(format!(
            "/orgs/{org_id}/frontline/devices/{DEVICE}/re-enrol"
        ))
        .body(Body::empty())
        .unwrap();
    router.oneshot(req).await.expect("oneshot").status()
}

#[tokio::test]
async fn a_plain_member_cannot_re_enrol_a_kiosk() {
    assert_eq!(
        reenrol_kiosk_as(OrgRole::Member).await,
        StatusCode::FORBIDDEN,
        "a re-enrol link takes a kiosk over — an OrgAdmin act, like enrolling one"
    );
}

#[tokio::test]
async fn an_owner_and_an_admin_may_re_enrol_a_kiosk() {
    for role in [OrgRole::Owner, OrgRole::Admin] {
        let status = reenrol_kiosk_as(role.clone()).await;
        assert_ne!(
            status,
            StatusCode::FORBIDDEN,
            "{role:?} must pass OrgAdmin on reenrol_device, got {status}"
        );
    }
}
