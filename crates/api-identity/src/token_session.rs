//! The login response of a **token session** — the browser session a personal
//! access token opens with a ticket (`oxy_auth::token::browser_session`; the
//! routes are `oxy-api-identity`'s `user_tokens::browser_session`).
//!
//! It answers in the shape every login does, so the web app stores it the way
//! it stores any session. Two things differ, and both are the point:
//!
//! - the payload is what the **token** reaches — its orgs, its platform flags
//!   — not what its owner does;
//! - the JWT is never re-minted here. A login's cookie hydrates into a fresh
//!   thirty-day session (`get_session`); a token session's hydrates as itself,
//!   or a narrow, twelve-hour credential would trade up to its owner's login.
//!
//! Up from `oxy-app-core`'s `session::token_session` in Q1 P3: this crate is
//! its one consumer, and it authenticates through `oxy-auth`'s token
//! mechanics, which a surface (T3) may name and app-core (T2) may not.

use axum::Json;
use axum::http::{HeaderMap, StatusCode, header::SET_COOKIE};
use entity::prelude::Users;
use entity::users::{self, UserStatus};
use oxy_auth::ports::{AuthDb, AuthPlatform};
use oxy_auth::token::CredentialContext;
use sea_orm::{DatabaseConnection, EntityTrait};

use oxy_app_core::session::{
    AuthResponse, build_session_cookie_with_max_age, is_request_secure, session_payload,
};

/// Builds the authorization caller a token session is, from its user and
/// credential. The sign-in routes pass `oxy_server_authz::Caller::of(..)`
/// projected onto the port (`.into()`): this crate does not depend on
/// `oxy-server-authz`, and does not build a caller from parts itself.
pub(crate) type CallerOf = fn(&users::Model, &CredentialContext) -> contracts_authz::Caller;

/// A token session's JWT and how its cookie is set: `cookie_max_age_secs`
/// sets the `oxy_session` cookie to lapse with the JWT; `None` leaves the
/// cookie alone, for a browser that already holds it.
pub(crate) struct SessionJwt {
    pub(crate) jwt: String,
    pub(crate) cookie_max_age_secs: Option<i64>,
}

/// The response that hands `session`'s JWT to a browser as `user`'s session,
/// as `caller` (the user under the session's credential, built by the route).
pub(crate) async fn token_session_response(
    request_headers: &HeaderMap,
    user: &users::Model,
    caller: &contracts_authz::Caller,
    session: SessionJwt,
    connection: &DatabaseConnection,
) -> Result<(HeaderMap, Json<AuthResponse>), StatusCode> {
    let SessionJwt {
        jwt,
        cookie_max_age_secs,
    } = session;
    let (user_info, orgs) = session_payload(user, caller, connection).await?;

    let mut response_headers = HeaderMap::new();
    if let Some(max_age_secs) = cookie_max_age_secs {
        let cookie = build_session_cookie_with_max_age(
            &jwt,
            is_request_secure(request_headers),
            max_age_secs,
        );
        match cookie.parse() {
            Ok(value) => {
                response_headers.insert(SET_COOKIE, value);
            }
            Err(_) => tracing::error!("Failed to build session cookie header value"),
        }
    }
    Ok((
        response_headers,
        Json(AuthResponse {
            token: jwt,
            user: user_info,
            orgs,
        }),
    ))
}

/// `GET /auth/session` for a cookie that holds a token session: the same JWT
/// back, with the token's payload, once the session has authenticated as any
/// request of its would. `401` when it no longer does — the token was revoked
/// or expired, or the session lapsed.
///
/// `caller_of` builds the session's caller from the user and credential it
/// authenticated as ([`CallerOf`]).
pub(crate) async fn hydrate(
    platform: &AuthPlatform,
    request_headers: &HeaderMap,
    jwt: String,
    caller_of: CallerOf,
) -> Result<(HeaderMap, Json<AuthResponse>), StatusCode> {
    let (_, credential) = oxy_auth::token::authenticate_browser_session(platform, &jwt)
        .await
        .map_err(|e| {
            tracing::debug!("session hydrate: token session rejected: {e}");
            StatusCode::UNAUTHORIZED
        })?;
    let connection = AuthDb::connect(platform).await.map_err(|e| {
        tracing::error!("session hydrate: db connect failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let user = Users::find_by_id(credential.principal_user_id)
        .one(&connection)
        .await
        .map_err(|e| {
            tracing::error!("session hydrate: user lookup failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .filter(|u| u.status == UserStatus::Active)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let caller = caller_of(&user, &credential);
    let session = SessionJwt {
        jwt,
        cookie_max_age_secs: None,
    };
    token_session_response(request_headers, &user, &caller, session, &connection).await
}
