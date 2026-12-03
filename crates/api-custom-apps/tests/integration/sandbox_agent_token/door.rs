//! The production `AppAccess` door and a sandbox agent token (DOMAIN-DESIGN
//! §20.6 option 1, decided 2026-12-03): the token skips the door at one named
//! place (`resolve::sandbox_agent_skips_app_access`) and is asked
//! `Action::AppNonProduction` of its own sandboxes instead, while `AppAccess`
//! is `existing && allows(..)` for every caller.
//!
//! What the token is still refused everywhere outside its own sandbox, through
//! the routers production mounts, is `refusals`; that every other caller's
//! `AppAccess` answer is the shipped gate's is the ring's differential
//! (`oxy_server_authz::differential`, `app_access_ring_matches_*`).

use axum::http::StatusCode;
use oxy_api_custom_apps::custom_apps_auth::user_can_access_app;
use oxy_auth::types::AuthenticatedUser;
use oxy_auth::user::LOCAL_GUEST_EMAIL;
use serde_json::json;

use super::fixture::{agent, credential};

const OWN: &str = "dev-door";

fn minter(t: &crate::custom_app_functions_fixture::Tenant) -> AuthenticatedUser {
    AuthenticatedUser {
        id: t.guest_id,
        email: Some(LOCAL_GUEST_EMAIL.to_string()),
        name: "Guest".to_string(),
        picture: None,
        status: entity::users::UserStatus::Active,
        credential: None,
    }
}

#[tokio::test]
async fn the_token_is_refused_app_access_and_still_runs_only_in_its_own_sandbox() {
    let agent = agent().await;
    let session = minter(&agent.t);
    let mut on_token = minter(&agent.t);
    on_token.credential = Some(credential(&agent.t, agent.token_id, &agent.app));

    // The door's answer for every other caller is unchanged: the minter's own
    // session opens the app it published.
    let person = oxy_server_authz::Caller::from_user(&session);
    assert!(
        user_can_access_app(&agent.t.db, &person, &agent.app)
            .await
            .expect("the minter's access"),
        "the minter's session opens its app"
    );
    // `AppAccess` refuses the token: it holds no tenant standing.
    let token = oxy_server_authz::Caller::from_user(&on_token);
    assert!(
        !user_can_access_app(&agent.t.db, &token, &agent.app)
            .await
            .expect("the token's access"),
        "AppAccess gives a sandbox agent token nothing"
    );

    // So the serve resolver skips the door for it: its own sandbox still runs,
    // and production still answers as an unknown function.
    let (status, created) = agent.create(OWN).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let (status, body) = agent
        .publish("door", &[("build_id", "door-1"), ("environment", OWN)])
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let own = agent.call(Some(OWN), "whoami", json!({})).await;
    assert_eq!(own.status, StatusCode::OK, "its own sandbox: {}", own.raw);
    let production = agent.call(None, "whoami", json!({})).await;
    assert_eq!(
        production.status,
        StatusCode::NOT_FOUND,
        "production: {}",
        production.raw
    );
}
