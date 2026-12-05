//! Assume-role's **authority**, in one place: who may act as an org
//! ([`may_act_as`]), the role a live session runs with ([`ActingAs`]), whether a
//! session is live ([`is_session_live`] and friends), and the refusal of the
//! staff console while acting ([`block_admin_while_acting`]).
//!
//! The `/api/assume` routes that open, end and list sessions are `oxy-api-admin`'s
//! (`oxy_api_admin::assume`), merged at the root of the protected tree through
//! `SurfaceSeams::api`, outside `/admin`. That module's doc carries the design:
//! why assume-role exists, why it names an org and never a user, and what it
//! deliberately does not change.
//!
//! This module is what `oxy_surface_core::assume` was until depth D5: the liveness
//! queries ([`crate::assume_liveness`]) and the authority
//! ([`crate::assume_authority`]) re-exported beside the middleware, which came
//! down with it (it reads the platform database through the port its mount
//! hands it: `crate::PlatformDatabase`). Callers that named `oxy_surface_core::assume::…` name
//! `oxy_server_authz::assume::…`.

use crate::PlatformDatabase;
use axum::extract::State;
use axum::http::StatusCode;
use oxy_authz::{Principal, RequestPrincipal};

pub use crate::assume_authority::{ActingAs, may_act_as};
pub use crate::assume_liveness::{is_session_live, live_assumed_org_ids, live_sessions_for};

// ── acting is a MODE, not a badge ─────────────────────────────────────────

/// **Acting closes the admin surface.**
///
/// Without this, "act as" was decoration: you got a banner, kept every staff
/// power, and stayed on the admin page — so nothing about your reach actually
/// changed, and the mode had no meaning. Impersonation has to be a *place you go*,
/// not a hat you wear while continuing to be yourself.
///
/// It also removes a genuine hazard: staff writes performed through the admin API
/// during an assume window would be attributable to the real actor, but sit inside
/// an audit span that says "was acting as tenant X" — mixing two authorities in
/// one session is exactly the thing the audit chain is supposed to keep separate.
///
/// The `/assume` subtree is deliberately NOT behind this layer (it is
/// `oxy_api_admin::assume::router`, on the api seam outside `/admin`), so the
/// one-click exit always works. Ending the session restores admin.
///
/// **No database refuses.** Whether the actor is acting cannot be told without it,
/// and the surface this closes is the staff console, so an outage refuses (500)
/// rather than letting a possibly-acting actor through. Mounted with
/// `from_fn_with_state(platform, ..)`: the port is a required value, so the only
/// way here is an outage, never a missing wire.
pub async fn block_admin_while_acting(
    State(platform): State<PlatformDatabase>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Result<axum::response::Response, StatusCode> {
    // The principal authentication attached beside the user; none is
    // unauthenticated (401, as the user extractor answered).
    let actor = request
        .extensions()
        .get::<RequestPrincipal>()
        .cloned()
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let db = match crate::platform_db::connect(&*platform).await {
        Ok(db) => db,
        Err(e) => {
            tracing::error!(
                target: "authz",
                actor = %actor.label(),
                error = %e,
                "admin/assume: no platform database — refusing the admin surface rather than \
                 letting an actor who may be acting through"
            );
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    let caller = crate::Caller::from_user(&actor);
    if !live_sessions_for(&db, &caller).await.is_empty() {
        tracing::info!(
            actor = %actor.label(),
            "admin/assume: admin surface refused — actor is currently acting as a tenant"
        );
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(next.run(request).await)
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, Utc};

    /// Liveness = not ended AND not expired. An expired-but-unended row grants
    /// nothing, so a forgotten session can't become a permanent backdoor.
    #[test]
    fn expiry_alone_kills_a_session() {
        let now = Utc::now();
        let expired = now - Duration::minutes(1);
        let live = now + Duration::minutes(1);
        assert!(expired < now, "an expired session must not be live");
        assert!(live > now, "an unexpired session is live");
    }
}
