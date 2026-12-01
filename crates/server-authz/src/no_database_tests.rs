//! The two sites that used to **defer** when the platform database could not be
//! opened, [`crate::enforce_guard`] (through `request_facts`) and
//! [`crate::assume::block_admin_while_acting`], now **refuse** on it (domain
//! phase, wave D, S4). The port is a required value, so a failed connect is an
//! outage, never a missing wire, and an outage must not widen what a guard lets
//! through. These pin it, against a port whose every connect fails.

use axum::Router;
use axum::body::Body;
use axum::extract::FromRequestParts;
use axum::http::{Request, StatusCode};
use axum::middleware::from_fn_with_state;
use axum::routing::get;
use contracts_authz::Enforce;
use contracts_authz::org_context::OrgContext;
use oxy_auth::types::AuthenticatedUser;
use tower::ServiceExt;
use uuid::Uuid;

use crate::platform_db::test_support::no_database;
use crate::role_guards::OrgOwner;

fn user() -> AuthenticatedUser {
    AuthenticatedUser {
        id: Uuid::from_u128(1),
        email: Some("owner@example.com".into()),
        name: "Owner".into(),
        picture: None,
        status: entity::users::UserStatus::Active,
        credential: None,
    }
}

fn owner_context(user_id: Uuid) -> OrgContext {
    let now = chrono::Utc::now().fixed_offset();
    let org_id = Uuid::from_u128(7);
    OrgContext {
        org: entity::organizations::Model {
            id: org_id,
            name: "Org".into(),
            slug: "org".into(),
            logo: None,
            logo_content_type: None,
            created_at: now,
            updated_at: now,
        },
        membership: entity::org_members::Model {
            id: Uuid::from_u128(9),
            org_id,
            user_id,
            role: entity::org_members::OrgRole::Owner,
            created_at: now,
            updated_at: now,
        },
        is_global_override: false,
    }
}

/// An authenticated request with no facts loaded yet: the guard has to open the
/// database to read them.
fn authenticated_parts() -> axum::http::request::Parts {
    let user = user();
    let mut request = Request::builder().body(Body::empty()).unwrap();
    request.extensions_mut().insert(owner_context(user.id));
    oxy_auth::attach_user(request.extensions_mut(), user, None);
    request.into_parts().0
}

#[tokio::test]
async fn a_guard_refuses_when_the_platform_database_cannot_be_opened() {
    let mut parts = authenticated_parts();
    let allowed = crate::enforce_guard(
        &mut parts,
        &*no_database(),
        Enforce {
            label: "test.no_database",
            action: crate::Action::OrgOwnerManage,
            resource: crate::Resource::org(Uuid::from_u128(7)),
            existing_allow: true,
        },
    )
    .await;
    assert!(
        !allowed,
        "a shipped check that admits must not carry the request through an outage: \
         with no connection the guard refuses, it does not defer"
    );
}

#[tokio::test]
async fn request_facts_reports_the_outage_rather_than_unknown_facts() {
    let mut parts = authenticated_parts();
    let read = crate::request_facts(&mut parts, &*no_database()).await;
    assert!(
        read.is_err(),
        "no connection is an error the guard refuses on, not the unknown it defers on"
    );
}

#[tokio::test]
async fn the_org_owner_extractor_refuses_an_owner_during_an_outage() {
    let mut parts = authenticated_parts();
    let err = OrgOwner::from_request_parts(&mut parts, &no_database())
        .await
        .unwrap_err();
    assert_eq!(err, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn acting_cannot_be_ruled_out_without_the_database_so_the_admin_surface_refuses() {
    let app = Router::new()
        .route("/admin/thing", get(|| async { "reached" }))
        .layer(from_fn_with_state(
            no_database(),
            crate::assume::block_admin_while_acting,
        ));
    let mut request = Request::builder()
        .uri("/admin/thing")
        .body(Body::empty())
        .unwrap();
    oxy_auth::attach_user(request.extensions_mut(), user(), None);
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(
        response.status(),
        StatusCode::INTERNAL_SERVER_ERROR,
        "with no database the admin surface must refuse, not let a possibly-acting \
         actor through"
    );
}
